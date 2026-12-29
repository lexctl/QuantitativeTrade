//! Runs the real server binary against temporary data directories, on free
//! loopback ports.

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(20);

/// A data directory that goes away with the test.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("hc-server-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

struct Running(Child);

impl Running {
    fn spawn(data: &Path, env: &[(&str, String)]) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_QuantitativeTradeServer"));
        // The test machine's own settings must not leak into the server.
        for name in [
            "HC_TOKEN",
            "HC_BIND",
            "HC_AI_BASE_URL",
            "HC_AI_MODEL",
            "HC_AI_KEY",
            "HC_LOG",
        ] {
            command.env_remove(name);
        }
        command
            .env("HC_DATA", data)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (name, value) in env {
            command.env(name, value);
        }
        Self(command.spawn().expect("hc-server starts"))
    }

    fn wait_exit(&mut self, wait: Duration) -> Option<ExitStatus> {
        let start = Instant::now();
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return Some(status);
            }
            if start.elapsed() > wait {
                return None;
            }
            thread::sleep(Duration::from_millis(30));
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A minimal HTTP GET; `None` when nothing answers.
fn get(port: u16, path: &str, token: &str) -> Option<(u16, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    let (head, body) = response.split_once("\r\n\r\n")?;
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    Some((status, body.to_owned()))
}

fn wait_health(port: u16, token: &str, server: &mut Running) -> (u16, String) {
    let start = Instant::now();
    loop {
        if let Some(answer) = get(port, "/api/v1/health", token) {
            return answer;
        }
        if let Some(status) = server.wait_exit(Duration::from_millis(0)) {
            panic!("the server exited before answering: {status}");
        }
        assert!(
            start.elapsed() < WAIT,
            "no answer on port {port} within {WAIT:?}"
        );
        thread::sleep(Duration::from_millis(40));
    }
}

fn wait_file(path: &Path) -> String {
    let start = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        assert!(start.elapsed() < WAIT, "{} never appeared", path.display());
        thread::sleep(Duration::from_millis(40));
    }
}

#[test]
fn a_fresh_data_directory_is_prepared_and_served() {
    let dir = Dir::new("fresh");
    let port = free_port();
    let mut server = Running::spawn(dir.path(), &[("HC_BIND", format!("127.0.0.1:{port}"))]);

    // No token and no config were prepared: the server makes both.
    let token = wait_file(&dir.path().join("token.txt"));
    let token = token.trim();
    assert_eq!(token.len(), 64, "{token}");
    assert!(token.chars().all(|c| c.is_ascii_hexdigit()));

    let (status, body) = wait_health(port, token, &mut server);
    assert_eq!(status, 200, "{body}");
    let health: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["service"], "hc-server");
    assert_eq!(health["model"], Value::Null);
    assert!(!body.contains(token));

    let config: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(
        config,
        json!({ "port": 8787, "ai": { "protocol":"responses", "base_url": "", "model": "", "key": "" } })
    );

    // The pid file names the process that was started.
    let pid = fs::read_to_string(dir.path().join("server.pid")).unwrap();
    assert_eq!(pid.trim(), server.0.id().to_string());

    // The token guards the API.
    let (status, _) = get(port, "/api/v1/health", "wrong").unwrap();
    assert_eq!(status, 401);
}

#[test]
fn an_existing_config_is_left_alone_and_overrides_are_not_saved() {
    let dir = Dir::new("existing");
    let token = "file-token-0123456789abcdefghijklmnopqrstuvwxyz";
    fs::write(dir.path().join("token.txt"), token).unwrap();
    let saved = "{\n  \"port\": 8787,\n  \"ai\": {\n    \"base_url\": \"http://saved.example/v1\",\n    \"model\": \"saved-model\",\n    \"key\": \"saved-key-0123\"\n  },\n  \"note\": \"kept\"\n}\n";
    fs::write(dir.path().join("config.json"), saved).unwrap();

    // Environment variables win for this run.
    let port = free_port();
    let mut server = Running::spawn(
        dir.path(),
        &[
            ("HC_BIND", format!("127.0.0.1:{port}")),
            ("HC_AI_BASE_URL", "http://127.0.0.1:9/v1".into()),
            ("HC_AI_MODEL", "env-model".into()),
            ("HC_AI_KEY", "env-key-0123456".into()),
        ],
    );
    let (status, body) = wait_health(port, token, &mut server);
    assert_eq!(status, 200, "{body}");
    let health: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["model"], "env-model");
    assert!(!body.contains("env-key-0123456"), "{body}");
    assert!(!body.contains("saved-key-0123"), "{body}");
    assert_eq!(
        fs::read_to_string(dir.path().join("config.json")).unwrap(),
        saved
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("token.txt")).unwrap(),
        token
    );
    drop(server);

    // Without overrides the saved file is what the server uses, key and all,
    // and the key still stays out of the health answer.
    let port = free_port();
    let mut server = Running::spawn(dir.path(), &[("HC_BIND", format!("127.0.0.1:{port}"))]);
    let (status, body) = wait_health(port, token, &mut server);
    assert_eq!(status, 200, "{body}");
    let health: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(health["model"], "saved-model");
    assert_eq!(health["protocol"], "responses");
    assert!(!body.contains("saved-key-0123"), "{body}");
    assert_eq!(
        fs::read_to_string(dir.path().join("config.json")).unwrap(),
        saved
    );
    drop(server);

    // HC_TOKEN overrides token.txt without changing it.
    let port = free_port();
    let env_token = "env-token-fedcba9876543210fedcba9876543210";
    let mut server = Running::spawn(
        dir.path(),
        &[
            ("HC_BIND", format!("127.0.0.1:{port}")),
            ("HC_TOKEN", env_token.into()),
        ],
    );
    let (status, _) = wait_health(port, env_token, &mut server);
    assert_eq!(status, 200);
    let (status, _) = get(port, "/api/v1/health", token).unwrap();
    assert_eq!(status, 401);
    assert_eq!(
        fs::read_to_string(dir.path().join("token.txt")).unwrap(),
        token
    );
}

#[test]
fn a_malformed_config_is_refused_and_left_as_it_is() {
    let dir = Dir::new("malformed");
    let port = free_port();
    let broken = "{ \"port\": }";
    fs::write(dir.path().join("config.json"), broken).unwrap();
    let log = dir.path().join("logs").join("server.log");

    let mut server = Running::spawn(
        dir.path(),
        &[
            ("HC_BIND", format!("127.0.0.1:{port}")),
            ("HC_LOG", log.to_string_lossy().into_owned()),
        ],
    );
    let status = server.wait_exit(WAIT).expect("the server exits");
    assert!(!status.success());
    assert_eq!(
        fs::read_to_string(dir.path().join("config.json")).unwrap(),
        broken
    );
    assert!(!dir.path().join("server.pid").exists());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    // The reason is readable, and HC_LOG captured it.
    let log = fs::read_to_string(&log).unwrap();
    assert!(log.contains("config.json"), "{log}");
    assert!(log.contains("not valid"), "{log}");
}
