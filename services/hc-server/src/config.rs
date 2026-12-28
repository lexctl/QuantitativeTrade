//! Where the server's settings come from: `config.json` and `token.txt` in the
//! data directory, with environment variables overriding them for one run.

use std::{
    env, fmt, fs, io,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::auth::MIN_TOKEN_LEN;

pub const DEFAULT_PORT: u16 = 8787;
const CONFIG_FILE: &str = "config.json";
const TOKEN_FILE: &str = "token.txt";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub ai: Ai,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            ai: Ai::default(),
        }
    }
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

/// An OpenAI-compatible model. Empty fields mean no model is set up; the key
/// is optional (a local Ollama needs none).
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ai {
    #[serde(default, skip_serializing_if = "hc_ai::Protocol::is_chat")]
    pub protocol: hc_ai::Protocol,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub key: String,
}

// Never print the key, not even by accident in a log line.
impl fmt::Debug for Ai {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = if self.key.is_empty() { "none" } else { "set" };
        f.debug_struct("Ai")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("key", &key)
            .finish()
    }
}

impl Config {
    /// Reads `config.json`, writing one with the defaults when it is missing.
    /// An existing file is never overwritten, malformed or not.
    pub fn load_or_create(data: &Path) -> Result<Self, String> {
        let path = data.join(CONFIG_FILE);
        match fs::read(&path) {
            Ok(bytes) => {
                let config: Config = serde_json::from_slice(&bytes)
                    .map_err(|error| format!("{} is not valid: {error}", path.display()))?;
                config
                    .validate()
                    .map_err(|error| format!("{} is not valid: {error}", path.display()))?;
                Ok(config)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let config = Config::default();
                let text = serde_json::to_string_pretty(&config).expect("a config serializes");
                write_atomic(&path, format!("{text}\n").as_bytes())
                    .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
                println!("created {} with the default settings", path.display());
                Ok(config)
            }
            Err(error) => Err(format!("cannot read {}: {error}", path.display())),
        }
    }

    fn validate(&self) -> Result<(), String> {
        if self.port == 0 {
            return Err("port must be between 1 and 65535".to_owned());
        }
        let (base_url, model) = (self.ai.base_url.trim(), self.ai.model.trim());
        match (base_url.is_empty(), model.is_empty()) {
            (true, true) => Ok(()),
            (false, false) if is_http_url(base_url) => Ok(()),
            (false, false) => {
                Err("ai.base_url must start with http:// or https:// and name a host".to_owned())
            }
            _ => Err("set both ai.base_url and ai.model, or leave both empty".to_owned()),
        }
    }
}

/// An `http://` or `https://` address with a host and no whitespace.
pub fn is_http_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !host.is_empty() && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Replaces `path` through a temporary file in the same directory, so a crash
/// leaves either the old file or the new one, never half of each.
pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    use std::io::Write;

    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let temp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let written = (|| {
        let mut file = fs::File::create(&temp)?;
        file.write_all(contents)?;
        file.sync_all()
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

/// What the environment says on top of `config.json`; empty variables count
/// as unset.
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub token: Option<String>,
    pub bind: Option<String>,
    pub ai_base_url: Option<String>,
    pub ai_model: Option<String>,
    pub ai_key: Option<String>,
}

impl Overrides {
    pub fn from_env() -> Self {
        let get = |name: &str| env::var(name).ok().filter(|value| !value.is_empty());
        Self {
            token: get("HC_TOKEN"),
            bind: get("HC_BIND"),
            ai_base_url: get("HC_AI_BASE_URL"),
            ai_model: get("HC_AI_MODEL"),
            ai_key: get("HC_AI_KEY"),
        }
    }
}

/// Everything `main` needs, with the environment applied on top of the files.
pub struct Resolved {
    pub bind: SocketAddr,
    pub token: String,
    /// Base URL, model name and key (empty when none), when a model is set up.
    pub ai: Option<(String, String, String)>,
}

pub fn resolve(data: &Path, config: &Config, overrides: &Overrides) -> Result<Resolved, String> {
    let bind = bind(config, overrides.bind.as_deref())?;
    let token = token(data, overrides.token.as_deref())?;
    let pick =
        |over: &Option<String>, saved: &str| over.as_deref().unwrap_or(saved).trim().to_owned();
    let base_url = pick(&overrides.ai_base_url, &config.ai.base_url);
    let model = pick(&overrides.ai_model, &config.ai.model);
    let key = overrides
        .ai_key
        .clone()
        .unwrap_or_else(|| config.ai.key.trim().to_owned());
    let ai = match (base_url.is_empty(), model.is_empty()) {
        (true, true) => None,
        (false, false) if is_http_url(&base_url) => Some((base_url, model, key)),
        (false, false) => {
            return Err("the AI base URL must start with http:// or https://".to_owned());
        }
        _ => {
            return Err(
                "set both the AI base URL and model (in config.json or HC_AI_BASE_URL and HC_AI_MODEL)"
                    .to_owned(),
            );
        }
    };
    Ok(Resolved { bind, token, ai })
}

/// The address to listen on: `HC_BIND`, else the configured port on loopback.
/// Anything but loopback is refused, because nginx serves HTTPS in front.
pub fn bind(config: &Config, override_bind: Option<&str>) -> Result<SocketAddr, String> {
    let bind = match override_bind {
        Some(text) => text
            .parse::<SocketAddr>()
            .map_err(|error| format!("HC_BIND is not an address: {error}"))?,
        None => SocketAddr::from(([127, 0, 0, 1], config.port)),
    };
    if !bind.ip().is_loopback() {
        return Err("refusing to listen outside loopback: nginx serves HTTPS".to_owned());
    }
    Ok(bind)
}

/// `HC_TOKEN`, else the contents of `token.txt`; a missing `token.txt` is
/// written with a random token, so a fresh data directory just works.
pub fn token(data: &Path, override_token: Option<&str>) -> Result<String, String> {
    if let Some(token) = override_token {
        return Ok(token.to_owned());
    }
    let path = data.join(TOKEN_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => {
            let token = text.trim();
            if token.len() < MIN_TOKEN_LEN {
                return Err(format!(
                    "{} must hold at least {MIN_TOKEN_LEN} characters",
                    path.display()
                ));
            }
            Ok(token.to_owned())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let token =
                random_token().map_err(|error| format!("cannot generate a token: {error}"))?;
            write_atomic(&path, token.as_bytes())
                .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
            println!("created {} with a new access token", path.display());
            Ok(token)
        }
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

/// 32 random bytes as 64 hex characters.
pub fn random_token() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The pid file in the data directory while this process owns it.
pub struct PidFile {
    path: PathBuf,
}

impl PidFile {
    pub fn write(path: PathBuf) -> Result<Self, String> {
        fs::write(&path, format!("{}\n", std::process::id()))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        Ok(Self { path })
    }
}

// Only a graceful exit removes it; a terminated process leaves it for the
// admin app to clean up.
impl Drop for PidFile {
    fn drop(&mut self) {
        if read_pid(&self.path) == Some(std::process::id()) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn read_pid(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hc-server-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_missing_config_is_generated_with_defaults() {
        let dir = temp_dir("config-missing");
        let config = Config::load_or_create(&dir).unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.port, DEFAULT_PORT);
        let text = fs::read_to_string(dir.join("config.json")).unwrap();
        assert_eq!(
            text,
            "{\n  \"port\": 8787,\n  \"ai\": {\n    \"base_url\": \"\",\n    \"model\": \"\",\n    \"key\": \"\"\n  }\n}\n"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_existing_config_is_read_as_it_is() {
        let dir = temp_dir("config-existing");
        let text = "{\n  \"port\": 9001,\n  \"ai\": { \"base_url\": \"http://127.0.0.1:11434/v1\", \"model\": \"qwen2.5:7b\", \"key\": \"sk-test\" },\n  \"note\": \"kept\"\n}\n";
        fs::write(dir.join("config.json"), text).unwrap();
        let config = Config::load_or_create(&dir).unwrap();
        assert_eq!(config.port, 9001);
        assert_eq!(config.ai.base_url, "http://127.0.0.1:11434/v1");
        assert_eq!(config.ai.model, "qwen2.5:7b");
        assert_eq!(config.ai.key, "sk-test");
        assert_eq!(fs::read_to_string(dir.join("config.json")).unwrap(), text);
        // Debug output must not carry the key either.
        assert!(!format!("{config:?}").contains("sk-test"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let dir = temp_dir("config-partial");
        fs::write(dir.join("config.json"), "{\"port\": 9001}").unwrap();
        assert_eq!(Config::load_or_create(&dir).unwrap().port, 9001);
        fs::write(dir.join("config.json"), "{}").unwrap();
        assert_eq!(Config::load_or_create(&dir).unwrap(), Config::default());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_malformed_config_is_refused_and_left_alone() {
        let dir = temp_dir("config-malformed");
        for text in [
            "{ not json",
            "{\"port\": \"abc\"}",
            "{\"port\": 0}",
            "{\"ai\": {\"base_url\": \"http://x/v1\"}}",
            "{\"ai\": {\"base_url\": \"ftp://x\", \"model\": \"m\"}}",
        ] {
            fs::write(dir.join("config.json"), text).unwrap();
            let error = Config::load_or_create(&dir).unwrap_err();
            assert!(error.contains("config.json"), "{error}");
            assert_eq!(fs::read_to_string(dir.join("config.json")).unwrap(), text);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn environment_overrides_win_without_touching_the_file() {
        let dir = temp_dir("config-overrides");
        fs::write(
            dir.join("config.json"),
            "{\"port\": 9001, \"ai\": {\"base_url\": \"http://saved/v1\", \"model\": \"saved\", \"key\": \"saved-key\"}}",
        )
        .unwrap();
        let saved = fs::read(dir.join("config.json")).unwrap();
        let config = Config::load_or_create(&dir).unwrap();
        let overrides = Overrides {
            token: Some("a-token-long-enough-to-pass-the-check-1234".into()),
            bind: Some("127.0.0.1:18787".into()),
            ai_base_url: Some("http://env/v1".into()),
            ai_model: Some("env-model".into()),
            ai_key: Some("env-key".into()),
        };
        let resolved = resolve(&dir, &config, &overrides).unwrap();
        assert_eq!(resolved.bind.to_string(), "127.0.0.1:18787");
        assert_eq!(resolved.token, "a-token-long-enough-to-pass-the-check-1234");
        assert_eq!(
            resolved.ai,
            Some(("http://env/v1".into(), "env-model".into(), "env-key".into()))
        );
        assert_eq!(fs::read(dir.join("config.json")).unwrap(), saved);
        assert!(!dir.join("token.txt").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_saved_config_is_used_when_nothing_overrides_it() {
        let dir = temp_dir("config-saved");
        fs::write(
            dir.join("config.json"),
            "{\"port\": 9001, \"ai\": {\"base_url\": \"http://127.0.0.1:11434/v1\", \"model\": \"m\", \"key\": \"k\"}}",
        )
        .unwrap();
        let config = Config::load_or_create(&dir).unwrap();
        let resolved = resolve(&dir, &config, &Overrides::default()).unwrap();
        assert_eq!(resolved.bind.to_string(), "127.0.0.1:9001");
        assert_eq!(
            resolved.ai,
            Some(("http://127.0.0.1:11434/v1".into(), "m".into(), "k".into()))
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_token_file_is_created_once_and_kept() {
        let dir = temp_dir("token");
        let first = token(&dir, None).unwrap();
        assert_eq!(first.len(), 64);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(fs::read_to_string(dir.join("token.txt")).unwrap(), first);
        assert_eq!(token(&dir, None).unwrap(), first);
        // An override leaves the file alone.
        assert_eq!(token(&dir, Some("from-env")).unwrap(), "from-env");
        assert_eq!(fs::read_to_string(dir.join("token.txt")).unwrap(), first);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_short_token_file_is_an_error() {
        let dir = temp_dir("token-short");
        fs::write(dir.join("token.txt"), "short").unwrap();
        let error = token(&dir, None).unwrap_err();
        assert!(error.contains("token.txt"), "{error}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_loopback_addresses_are_accepted() {
        let config = Config::default();
        assert_eq!(bind(&config, None).unwrap().to_string(), "127.0.0.1:8787");
        assert!(bind(&config, Some("0.0.0.0:8787")).is_err());
        assert!(bind(&config, Some("192.168.1.5:8787")).is_err());
        assert!(bind(&config, Some("nonsense")).is_err());
        assert_eq!(
            bind(&config, Some("127.0.0.1:18787")).unwrap().to_string(),
            "127.0.0.1:18787"
        );
    }

    #[test]
    fn the_pid_file_goes_on_a_clean_exit() {
        let dir = temp_dir("pid");
        let path = dir.join("server.pid");
        {
            let _pid = PidFile::write(path.clone()).unwrap();
            assert_eq!(read_pid(&path), Some(std::process::id()));
        }
        assert!(!path.exists());
        // A pid file that now holds another process is left for that process.
        fs::write(&path, "1234\n").unwrap();
        {
            let _pid = PidFile::write(path.clone()).unwrap();
            fs::write(&path, "9999\n").unwrap();
        }
        assert_eq!(read_pid(&path), Some(9999));
        fs::remove_dir_all(dir).unwrap();
    }
}
