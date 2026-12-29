//! The machine behind the window: where `QuantitativeTradeServer.exe` and its data live,
//! how it is started without a console window, and the checks that keep the
//! admin from ending a process that merely reused an old pid.

use std::{
    env, fs, io,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

/// The image name a pid from `server.pid` must have before it is ended.
const SERVER_IMAGE: &str = "QuantitativeTradeServer.exe";
/// How long `start` waits for either a pid file or an early exit.
const START_WAIT: Duration = Duration::from_secs(5);
/// How long a stop waits for the process to go away.
const STOP_WAIT_MS: u32 = 5000;

/// Where the server and its data directory are.
#[derive(Debug, Clone, PartialEq)]
pub struct Paths {
    /// `QuantitativeTradeAdmin.exe`'s directory in a release layout, the repository root
    /// in a debug build.
    pub home: PathBuf,
    pub server_exe: PathBuf,
    pub data: PathBuf,
}

impl Paths {
    /// A release layout has `QuantitativeTradeAdmin.exe`, `QuantitativeTradeServer.exe` and `data\` side
    /// by side; a debug build uses the repository root and its debug server.
    /// `HC_DATA` moves the data directory, as it does for the server.
    pub fn find() -> Self {
        let exe = env::current_exe().unwrap_or_default();
        let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
        let (home, server_exe) = if cfg!(debug_assertions) {
            let root = dir
                .parent()
                .and_then(Path::parent)
                .and_then(Path::parent)
                .map(Path::to_path_buf)
                .unwrap_or_else(|| dir.clone());
            let server = root.join("target").join("debug").join("QuantitativeTradeServer.exe");
            (root, server)
        } else {
            (dir.clone(), dir.join("QuantitativeTradeServer.exe"))
        };
        let data = env::var_os("HC_DATA")
            .map(PathBuf::from)
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| home.join("data"));
        Self {
            home,
            server_exe,
            data,
        }
    }

    pub fn config(&self) -> PathBuf {
        self.data.join("config.json")
    }

    pub fn token(&self) -> PathBuf {
        self.data.join("token.txt")
    }

    pub fn pid(&self) -> PathBuf {
        self.data.join("server.pid")
    }

    pub fn log(&self) -> PathBuf {
        self.data.join("logs").join("server.log")
    }
}

/// What the admin needs from the machine. The real one is [`Host`]; tests
/// swap in a scripted one through the engine context.
pub trait System: Send + Sync + 'static {
    fn paths(&self) -> &Paths;
    /// The pid in `server.pid`, when that process still is `QuantitativeTradeServer.exe`.
    fn probe(&self) -> Result<Option<u32>, String>;
    /// Starts the server on `port`; fails when it cannot start at all.
    fn start(&self, port: u16) -> Result<(), String>;
    fn stop(&self) -> Result<(), String>;
    /// A start that has not answered health checks within this is not
    /// responding.
    fn start_timeout(&self) -> Duration {
        Duration::from_secs(12)
    }
}

pub struct Host {
    paths: Paths,
}

impl Host {
    pub fn new() -> Self {
        Self {
            paths: Paths::find(),
        }
    }
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

impl System for Host {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn probe(&self) -> Result<Option<u32>, String> {
        let Some(pid) = read_pid(&self.paths.pid()) else {
            return Ok(None);
        };
        let ours = process_image(pid).is_some_and(|path| is_server_image(&path));
        Ok(ours.then_some(pid))
    }

    fn start(&self, port: u16) -> Result<(), String> {
        let paths = &self.paths;
        if let Some(pid) = self.probe()? {
            return Err(format!("服务已在运行（进程 {pid}）"));
        }
        if !paths.server_exe.is_file() {
            return Err(format!("找不到服务程序：{}", paths.server_exe.display()));
        }
        fs::create_dir_all(paths.log().parent().expect("the log has a directory"))
            .map_err(|error| format!("创建日志目录失败：{error}"))?;
        // The bind the server is about to make tells whether another program
        // holds the port.
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => drop(listener),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                return Err(format!("端口 {port} 已被其他程序占用"));
            }
            Err(error) => return Err(format!("无法使用端口 {port}：{error}")),
        }
        let log = paths.log();
        let before = fs::metadata(&log).map(|meta| meta.len()).unwrap_or(0);
        // A pid file left by a dead or reused process must not block the start.
        let _ = fs::remove_file(paths.pid());

        let mut command = Command::new(&paths.server_exe);
        command
            .current_dir(&paths.home)
            .env("HC_DATA", &paths.data)
            .env("HC_LOG", &log)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("无法启动服务：{error}"))?;
        // It writes its pid file once it listens; exiting instead means it
        // failed, usually with the reason as the last line of the log.
        let deadline = Instant::now() + START_WAIT;
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                let reason = new_log_line(&log, before)
                    .unwrap_or_else(|| format!("退出码 {}", status.code().unwrap_or(-1)));
                return Err(format!("服务启动失败：{reason}"));
            }
            if self.probe()?.is_some() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                // Still booting: health checks decide from here.
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn stop(&self) -> Result<(), String> {
        if let Some(pid) = self.probe()? {
            end_process(pid)?;
        }
        // A terminated server leaves its pid file behind.
        let _ = fs::remove_file(self.paths.pid());
        Ok(())
    }
}

/// The pid in the file, if it holds one.
pub fn read_pid(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Whether `path` names `QuantitativeTradeServer.exe`, whatever directory it is in.
pub fn is_server_image(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(SERVER_IMAGE))
}

/// What the failed start wrote to the log after `before` bytes, as the one
/// line worth showing.
fn new_log_line(log: &Path, before: u64) -> Option<String> {
    let bytes = fs::read(log).ok()?;
    let fresh = bytes
        .get(usize::try_from(before).ok()?..)
        .unwrap_or_default();
    let text = String::from_utf8_lossy(fresh);
    let line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    // The server prints its errors as `hc-server: <reason>`.
    Some(line.strip_prefix("hc-server: ").unwrap_or(line).to_owned())
}

#[cfg(windows)]
fn process_image(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let name = image_name(handle);
        CloseHandle(handle);
        name
    }
}

/// The full path of the image behind an open process handle.
#[cfg(windows)]
fn image_name(handle: windows_sys::Win32::Foundation::HANDLE) -> Option<String> {
    use windows_sys::Win32::System::Threading::QueryFullProcessImageNameW;
    let mut buffer = [0u16; 1024];
    let mut len = buffer.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
}

#[cfg(windows)]
fn end_process(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        TerminateProcess, WaitForSingleObject,
    };
    unsafe {
        let access = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        let handle = OpenProcess(access, 0, pid);
        if handle.is_null() {
            return Err(format!("无法打开进程 {pid}：{}", os_error(GetLastError())));
        }
        // The pid may have been reused since the pid file was written.
        if !image_name(handle).is_some_and(|path| is_server_image(&path)) {
            CloseHandle(handle);
            return Err(format!("进程 {pid} 不是 QuantitativeTradeServer.exe，已取消"));
        }
        let terminated = TerminateProcess(handle, 1);
        let failure = if terminated == 0 {
            Some(GetLastError())
        } else {
            None
        };
        let waited = WaitForSingleObject(handle, STOP_WAIT_MS);
        CloseHandle(handle);
        if let Some(code) = failure {
            return Err(format!("无法结束进程 {pid}：{}", os_error(code)));
        }
        if waited != WAIT_OBJECT_0 {
            return Err(format!("等待进程 {pid} 退出超时"));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn os_error(code: u32) -> String {
    io::Error::from_raw_os_error(code as i32).to_string()
}

#[cfg(not(windows))]
fn process_image(_pid: u32) -> Option<String> {
    None
}

#[cfg(not(windows))]
fn end_process(pid: u32) -> Result<(), String> {
    Err(format!("cannot stop process {pid} on this system"))
}

/// A scripted [`System`] for the headless UI tests: no process is started or
/// ended, and every call is remembered.
pub struct FakeSystem {
    paths: Paths,
    state: Mutex<FakeState>,
}

#[derive(Default)]
struct FakeState {
    pid: Option<u32>,
    next_pid: u32,
    timeout: Option<Duration>,
    start_error: Option<String>,
    stop_error: Option<String>,
    calls: Vec<String>,
}

impl FakeSystem {
    pub fn new(paths: Paths) -> Self {
        Self {
            paths,
            state: Mutex::new(FakeState {
                next_pid: 4242,
                ..FakeState::default()
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Makes `probe` report `pid` as the running server (`None`: stopped).
    pub fn set_pid(&self, pid: Option<u32>) {
        self.state().pid = pid;
    }

    /// How long a start stays "starting" without a health answer (the
    /// default is the real one, twelve seconds).
    pub fn set_start_timeout(&self, timeout: Duration) {
        self.state().timeout = Some(timeout);
    }

    pub fn fail_start(&self, error: &str) {
        self.state().start_error = Some(error.to_owned());
    }

    pub fn fail_stop(&self, error: &str) {
        self.state().stop_error = Some(error.to_owned());
    }

    /// What was asked of the machine, in order, e.g. `"start 18787"`.
    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }
}

impl System for FakeSystem {
    fn paths(&self) -> &Paths {
        &self.paths
    }

    fn probe(&self) -> Result<Option<u32>, String> {
        Ok(self.state().pid)
    }

    fn start(&self, port: u16) -> Result<(), String> {
        let mut state = self.state();
        state.calls.push(format!("start {port}"));
        if let Some(error) = state.start_error.clone() {
            return Err(error);
        }
        // A fresh pid each time, so a restart looks like a new process.
        state.next_pid += 1;
        state.pid = Some(state.next_pid);
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        let mut state = self.state();
        state.calls.push("stop".to_owned());
        if let Some(error) = state.stop_error.clone() {
            return Err(error);
        }
        state.pid = None;
        Ok(())
    }

    fn start_timeout(&self) -> Duration {
        self.state()
            .timeout
            .unwrap_or_else(|| Duration::from_secs(12))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hc-admin-system-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn host(data: &Path, server_exe: &Path) -> Host {
        Host {
            paths: Paths {
                home: data.to_path_buf(),
                server_exe: server_exe.to_path_buf(),
                data: data.to_path_buf(),
            },
        }
    }

    #[test]
    fn only_hc_server_images_are_counted() {
        assert!(is_server_image(r"C:\hcapp\QuantitativeTradeServer.exe"));
        assert!(is_server_image("QuantitativeTradeServer.exe"));
        assert!(is_server_image(r"D:\build\QUANTITATIVETRADESERVER.EXE"));
        assert!(!is_server_image(r"C:\hcapp\QuantitativeTradeServer.exe.bak"));
        assert!(!is_server_image(r"C:\hcapp\QuantitativeTradeAdmin.exe"));
        assert!(!is_server_image(""));
    }

    #[test]
    fn a_stale_pid_is_not_the_server() {
        let dir = temp_dir("stale");
        let host = host(&dir, &dir.join("QuantitativeTradeServer.exe"));
        // No pid file at all.
        assert_eq!(host.probe().unwrap(), None);
        // Our own test process is alive but is not QuantitativeTradeServer.exe.
        fs::write(dir.join("server.pid"), format!("{}\n", std::process::id())).unwrap();
        assert_eq!(host.probe().unwrap(), None);
        // Garbage and dead processes count for nothing either.
        fs::write(dir.join("server.pid"), "not a pid").unwrap();
        assert_eq!(host.probe().unwrap(), None);
        fs::write(dir.join("server.pid"), "999999\n").unwrap();
        assert_eq!(host.probe().unwrap(), None);
        // Stopping cleans the stale file up without touching any process.
        host.stop().unwrap();
        assert!(!dir.join("server.pid").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_server_program_is_named() {
        let dir = temp_dir("missing");
        let missing = dir.join("QuantitativeTradeServer.exe");
        let error = host(&dir, &missing).start(18787).unwrap_err();
        assert!(error.contains("找不到服务程序"), "{error}");
        assert!(error.contains("QuantitativeTradeServer.exe"), "{error}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_busy_port_is_reported_before_anything_starts() {
        let dir = temp_dir("busy");
        let exe = dir.join("QuantitativeTradeServer.exe");
        fs::write(&exe, b"").unwrap();
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        let error = host(&dir, &exe).start(port).unwrap_err();
        assert!(error.contains("已被其他程序占用"), "{error}");
        assert!(error.contains(&port.to_string()), "{error}");
        drop(held);
        fs::remove_dir_all(dir).unwrap();
    }
}
