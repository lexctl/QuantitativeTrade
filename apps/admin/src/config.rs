//! `config.json` and `token.txt` in the data directory, read and written the
//! way the server reads them.

use std::{
    env, fmt, fs, io,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const DEFAULT_PORT: u16 = 8787;
/// Where a local Ollama listens.
pub const OLLAMA_URL: &str = "http://127.0.0.1:11434/v1";

const MAX_LINE_CHARS: usize = 160;
const LOG_TAIL_BYTES: u64 = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub ai: Ai,
    /// Fields this app does not know, written back as they were found.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            ai: Ai::default(),
            extra: Map::new(),
        }
    }
}

fn default_port() -> u16 {
    DEFAULT_PORT
}

/// The AI model's settings. A non-empty key is a secret: it is never shown,
/// printed or logged.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Ai {
    #[serde(default)]
    pub protocol: hc_ai::Protocol,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub key: String,
    /// Fields this app does not know, written back as they were found.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Ai {
    fn default() -> Self {
        Self {
            protocol: hc_ai::Protocol::default(),
            base_url: String::new(),
            model: String::new(),
            key: String::new(),
            extra: Map::new(),
        }
    }
}

impl fmt::Debug for Ai {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ai")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("key", &if self.key.is_empty() { "none" } else { "set" })
            .finish()
    }
}

/// The configuration card's values, checked and trimmed.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub protocol: hc_ai::Protocol,
    pub port: u16,
    pub base_url: String,
    pub model: String,
}

/// The file as it is on disk: `None` when there is none yet, an error when
/// its contents are not valid.
pub fn load(data: &Path) -> Result<Option<Config>, String> {
    let path = data.join("config.json");
    match fs::read_to_string(&path) {
        Ok(text) => {
            let config: Config = serde_json::from_str(&text)
                .map_err(|error| format!("config.json 格式不正确：{error}"))?;
            validate(&config).map_err(|error| format!("config.json 配置有误：{error}"))?;
            Ok(Some(config))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("读取 config.json 失败：{error}")),
    }
}

pub fn validate(config: &Config) -> Result<(), String> {
    if config.port == 0 {
        return Err(port_message());
    }
    check_ai(&config.ai.base_url, &config.ai.model)
}

pub fn parse_form(port: &str, base_url: &str, model: &str) -> Result<Settings, String> {
    let text = port.trim();
    let port: u16 = match text.parse::<u16>() {
        Ok(port) if port != 0 && port.to_string() == text => port,
        _ => return Err(port_message()),
    };
    let (base_url, model) = (base_url.trim(), model.trim());
    check_ai(base_url, model)?;
    Ok(Settings {
        protocol: hc_ai::Protocol::default(),
        port,
        base_url: base_url.to_owned(),
        model: model.to_owned(),
    })
}

fn port_message() -> String {
    "端口应为 1 到 65535 之间的整数".to_owned()
}

pub fn check_ai(base_url: &str, model: &str) -> Result<(), String> {
    match (base_url.is_empty(), model.is_empty()) {
        (true, true) => Ok(()),
        (false, false) => {
            if !is_http_url(base_url) {
                return Err("AI 地址应以 http:// 或 https:// 开头，并包含主机名".to_owned());
            }
            if model.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err("模型名称不能包含空格".to_owned());
            }
            Ok(())
        }
        _ => Err("AI 地址和模型名称要么都填，要么都留空".to_owned()),
    }
}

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

/// Writes the form's values over the file, keeping the stored key and any
/// fields this app does not know. A malformed file is replaced, since saving
/// is how it gets repaired.
pub fn save_form(data: &Path, settings: &Settings) -> Result<Config, String> {
    let mut config = load(data).ok().flatten().unwrap_or_default();
    config.port = settings.port;
    config.ai.protocol = settings.protocol;
    config.ai.base_url = settings.base_url.clone();
    config.ai.model = settings.model.clone();
    validate(&config)?;
    save(data, &config)?;
    Ok(config)
}

/// Changes the stored settings in place, keeping unknown fields. A malformed
/// file is an error here rather than being overwritten.
pub fn update(data: &Path, change: impl FnOnce(&mut Config)) -> Result<Config, String> {
    let mut config = load(data)?.unwrap_or_default();
    change(&mut config);
    validate(&config)?;
    save(data, &config)?;
    Ok(config)
}

/// Writes `config.json` through a temporary file and a rename, so a crash
/// leaves the old file or the new one, never half of each.
pub fn save(data: &Path, config: &Config) -> Result<(), String> {
    let text = serde_json::to_string_pretty(config).map_err(|error| error.to_string())? + "\n";
    write_atomic(&data.join("config.json"), text.as_bytes())
}

pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), String> {
    use std::io::Write;

    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|error| format!("创建数据目录失败：{error}"))?;
    }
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
        return Err(format!("写入失败：{error}"));
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(format!("写入失败：{error}"));
    }
    Ok(())
}

/// `token.txt` as written, trimmed; `None` when the server has not made it
/// yet.
pub fn read_token(data: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(data.join("token.txt")) {
        Ok(text) => Ok(Some(text.trim().to_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("读取 token.txt 失败：{error}")),
    }
}

/// The token for the admin's own health check: `HC_TOKEN` when set, as the
/// server sees it, else `token.txt`.
pub fn client_token(data: &Path) -> Option<String> {
    env::var("HC_TOKEN")
        .ok()
        .filter(|token| !token.is_empty())
        .or_else(|| {
            read_token(data)
                .ok()
                .flatten()
                .filter(|token| !token.is_empty())
        })
}

pub fn write_token(data: &Path, token: &str) -> Result<(), String> {
    write_atomic(&data.join("token.txt"), token.as_bytes())
}

/// 32 random bytes as 64 hex characters.
pub fn new_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| format!("无法生成随机数：{error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// What the admin shows of a token: just enough to tell two apart.
pub fn masked(token: &str) -> String {
    let count = token.chars().count();
    let head: String = token.chars().take(4).collect();
    let tail: String = token.chars().skip(count.saturating_sub(4)).collect();
    format!("{head}••••••••{tail}")
}

/// The last `count` lines of `logs/server.log`, read from the end of the file.
pub fn log_tail(data: &Path, count: usize) -> Result<Vec<String>, String> {
    let path = data.join("logs").join("server.log");
    let mut file = match fs::File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取日志失败：{error}")),
    };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let start = len.saturating_sub(LOG_TAIL_BYTES);
    let mut bytes = Vec::new();
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .and_then(|_| file.read_to_end(&mut bytes))
            .map_err(|error| format!("读取日志失败：{error}"))?;
    } else {
        file.read_to_end(&mut bytes)
            .map_err(|error| format!("读取日志失败：{error}"))?;
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    // The first line may be the rest of one that started before `start`.
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let lines: Vec<String> = lines
        .into_iter()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .map(|line| {
            if line.chars().count() > MAX_LINE_CHARS {
                let cut: String = line.chars().take(MAX_LINE_CHARS).collect();
                format!("{cut}…")
            } else {
                line.to_owned()
            }
        })
        .collect();
    Ok(lines[lines.len().saturating_sub(count)..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hc-admin-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_the_servers_config_and_keeps_unknown_fields() {
        let dir = temp_dir("config");
        let text = "{\n  \"port\": 9001,\n  \"ai\": {\n    \"base_url\": \"http://127.0.0.1:11434/v1\",\n    \"model\": \"qwen2.5:7b\",\n    \"key\": \"sk-abc\",\n    \"temperature\": 0.2\n  },\n  \"note\": \"kept\"\n}\n";
        fs::write(dir.join("config.json"), text).unwrap();
        let config = load(&dir).unwrap().unwrap();
        assert_eq!(config.port, 9001);
        assert_eq!(config.ai.model, "qwen2.5:7b");
        assert_eq!(config.ai.key, "sk-abc");
        assert!(!format!("{config:?}").contains("sk-abc"));

        let settings = parse_form("9002", "http://127.0.0.1:11434/v1", " qwen2.5:14b ").unwrap();
        let saved = save_form(&dir, &settings).unwrap();
        assert_eq!(saved.port, 9002);
        assert_eq!(saved.ai.model, "qwen2.5:14b");
        assert_eq!(saved.ai.key, "sk-abc");
        let written: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("config.json")).unwrap()).unwrap();
        assert_eq!(written["note"], "kept");
        assert_eq!(written["ai"]["temperature"], 0.2);
        assert_eq!(written["ai"]["protocol"], "responses");
        let mut chat = settings;
        chat.protocol = hc_ai::Protocol::ChatCompletions;
        save_form(&dir, &chat).unwrap();
        assert_eq!(load(&dir).unwrap().unwrap().ai.protocol, chat.protocol);
        assert_eq!(written["ai"]["model"], "qwen2.5:14b");
        assert_eq!(written["ai"]["key"], "sk-abc");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_or_malformed_config_is_reported() {
        let dir = temp_dir("config-bad");
        assert_eq!(load(&dir).unwrap(), None);
        for text in [
            "{ nope",
            "{\"port\": \"x\"}",
            "{\"port\": 0}",
            "{\"ai\": {\"model\": \"m\"}}",
        ] {
            fs::write(dir.join("config.json"), text).unwrap();
            let error = load(&dir).unwrap_err();
            assert!(error.contains("config.json"), "{error}");
            // Saving the form repairs it.
            let settings = parse_form("8787", "", "").unwrap();
            assert!(save_form(&dir, &settings).is_ok());
            assert_eq!(load(&dir).unwrap().unwrap().port, 8787);
        }
        // The key is only changed on a readable file.
        fs::write(dir.join("config.json"), "{ nope").unwrap();
        assert!(update(&dir, |config| config.ai.key = "x".into()).is_err());
        assert_eq!(
            fs::read_to_string(dir.join("config.json")).unwrap(),
            "{ nope"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_form_is_checked_before_anything_is_saved() {
        assert!(parse_form("8787", "", "").is_ok());
        assert!(parse_form(" 18787 ", OLLAMA_URL, "qwen2.5:7b").is_ok());
        assert!(parse_form("8787", "https://api.example.com/v1", "gpt-4o-mini").is_ok());
        for (port, url, model) in [
            ("", "", ""),
            ("abc", "", ""),
            ("0", "", ""),
            ("70000", "", ""),
            ("+80", "", ""),
            ("8787", "http://127.0.0.1:11434/v1", ""),
            ("8787", "", "qwen2.5:7b"),
            ("8787", "127.0.0.1:11434", "m"),
            ("8787", "http://", "m"),
            ("8787", "http://x/v1", "two words"),
        ] {
            assert!(
                parse_form(port, url, model).is_err(),
                "{port:?} {url:?} {model:?}"
            );
        }
    }

    #[test]
    fn saving_updates_the_file_atomically() {
        let dir = temp_dir("atomic");
        let config = Config::default();
        save(&dir, &config).unwrap();
        let text = fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(text.starts_with("{\n  \"port\": 8787,"));
        assert!(text.ends_with("}\n"));
        // No temporary file is left behind.
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["config.json"]);
        assert!(serde_json::from_str::<Value>(&text).unwrap()["extra"].is_null());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tokens_are_generated_written_and_masked() {
        let dir = temp_dir("token");
        assert_eq!(read_token(&dir).unwrap(), None);
        let token = new_token().unwrap();
        assert_eq!(token.len(), 64);
        assert!(token.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(token, new_token().unwrap());
        write_token(&dir, &token).unwrap();
        assert_eq!(read_token(&dir).unwrap(), Some(token.clone()));
        let shown = masked(&token);
        assert!(shown.starts_with(&token[..4]));
        assert!(shown.ends_with(&token[token.len() - 4..]));
        assert!(!shown.contains(&token[4..60]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_log_tail_keeps_the_last_lines() {
        let dir = temp_dir("log");
        assert_eq!(log_tail(&dir, 5).unwrap(), Vec::<String>::new());
        let logs = dir.join("logs");
        fs::create_dir_all(&logs).unwrap();
        let text: String = (1..=30).map(|i| format!("line {i}\n")).collect();
        fs::write(logs.join("server.log"), text).unwrap();
        let tail = log_tail(&dir, 3).unwrap();
        assert_eq!(tail, ["line 28", "line 29", "line 30"]);

        // A long file is read from its end, a huge line is cut and the
        // partial line at the start of the tail is dropped.
        let filler: String = (0..3000).map(|i| format!("filler {i}\n")).collect();
        let long = format!("{filler}{}\nlast line\n", "x".repeat(300));
        fs::write(logs.join("server.log"), long).unwrap();
        let tail = log_tail(&dir, 2).unwrap();
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[1], "last line");
        assert_eq!(tail[0].chars().count(), MAX_LINE_CHARS + 1);
        assert!(tail[0].ends_with('…'));
        fs::remove_dir_all(dir).unwrap();
    }
}
