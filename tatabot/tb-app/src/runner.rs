use std::collections::HashMap;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::paths::RuntimePaths;
use crate::protocol::{parse_line, LogLevel, LogLine, WorkerMessage, STOP_COMMAND};
use crate::worker::STOPPED;

pub const MAX_CRASH_RETRIES: u32 = 2;
pub const ACCESS_VIOLATION_CODES: [i64; 2] = [0xC000_0005, 0xC000_0005 - (1_i64 << 32)];
pub const ALREADY_RUNNING: &str = "Task is already running!";
pub const STOPPING: &str = "Stopping Task";
const POLL: Duration = Duration::from_millis(20);
const STDERR_LIMIT: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct RunnerConfig {
    pub exe: PathBuf,
    pub paths: RuntimePaths,
    pub grace: Duration,
    pub kill_wait: Duration,
    pub drain: Duration,
    pub stop_drain: Duration,
    pub max_crash_retries: u32,
}

impl RunnerConfig {
    pub fn new(exe: impl Into<PathBuf>, paths: RuntimePaths) -> Self {
        Self {
            exe: exe.into(),
            paths,
            grace: Duration::from_millis(1000),
            kill_wait: Duration::from_millis(800),
            drain: Duration::from_millis(2000),
            stop_drain: Duration::from_millis(200),
            max_crash_retries: MAX_CRASH_RETRIES,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RunnerEvent {
    Log {
        profile: u32,
        line: LogLine,
    },
    Event {
        profile: u32,
        name: String,
        payload: Value,
    },
    Completed {
        profile: u32,
        ok: bool,
        error: Option<String>,
        exit_code: Option<i32>,
    },
    AllCompleted,
}

#[derive(Debug)]
pub enum RunnerError {
    AlreadyRunning(u32),
    Spawn(io::Error),
}

impl fmt::Display for RunnerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRunning(profile) => write!(f, "{ALREADY_RUNNING} (profile {profile})"),
            Self::Spawn(e) => write!(f, "cannot start the task process: {e}"),
        }
    }
}

impl std::error::Error for RunnerError {}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Done {
    flag: Mutex<bool>,
    cond: Condvar,
}

impl Done {
    fn set(&self) {
        *lock(&self.flag) = true;
        self.cond.notify_all();
    }

    fn wait(&self, timeout: Duration) -> bool {
        let guard = lock(&self.flag);
        let (guard, _) = self
            .cond
            .wait_timeout_while(guard, timeout, |done| !*done)
            .unwrap_or_else(|e| e.into_inner());
        *guard
    }
}

struct Slot {
    child: Arc<Mutex<Child>>,
    stdin: Option<std::process::ChildStdin>,
    stopping: bool,
    done: Arc<Done>,
}

struct Attempt {
    child: Arc<Mutex<Child>>,
    stdout: Option<ChildStdout>,
    stderr: Option<ChildStderr>,
}

struct AttemptResult {
    status: Option<ExitStatus>,
    completed: Option<(bool, Option<String>)>,
    stderr: String,
}

impl AttemptResult {
    fn code(&self) -> Option<i32> {
        self.status.and_then(|s| s.code())
    }

    fn crashed(&self) -> bool {
        self.code()
            .is_some_and(|c| ACCESS_VIOLATION_CODES.contains(&i64::from(c)))
    }
}

struct Finish {
    ok: bool,
    error: Option<String>,
    exit_code: Option<i32>,
    stopped: bool,
}

struct Shared {
    config: RunnerConfig,
    slots: Mutex<HashMap<u32, Slot>>,
    events: Mutex<Sender<RunnerEvent>>,
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_command: &mut Command) {}

fn wait_child(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(Some(_)) | Err(_) = child.try_wait() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(POLL);
    }
}

#[cfg(windows)]
fn kill_descendants(pid: u32, wait: Duration) {
    let taskkill = std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("taskkill.exe"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("taskkill"));
    let mut command = Command::new(taskkill);
    command
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_window(&mut command);
    if let Ok(mut taskkill) = command.spawn() {
        if !wait_child(&mut taskkill, wait) {
            let _ = taskkill.kill();
            let _ = taskkill.wait();
        }
    }
}

#[cfg(not(windows))]
fn kill_descendants(_pid: u32, _wait: Duration) {}

fn kill_tree(child: &Mutex<Child>, wait: Duration) {
    let pid = {
        let mut child = lock(child);
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        child.id()
    };
    kill_descendants(pid, wait);
    let _ = lock(child).kill();
}

fn read_stderr(mut stderr: ChildStderr) -> String {
    let mut kept = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        match stderr.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = STDERR_LIMIT.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..n.min(room)]);
            }
        }
    }
    String::from_utf8_lossy(&kept).trim().to_string()
}

impl Shared {
    fn emit(&self, event: RunnerEvent) {
        let _ = lock(&self.events).send(event);
    }

    fn log(&self, profile: u32, level: LogLevel, message: impl Into<String>) {
        self.emit(RunnerEvent::Log {
            profile,
            line: LogLine::now(level, message),
        });
    }

    fn spawn(
        &self,
        profile: u32,
        task: &str,
    ) -> io::Result<(Attempt, Option<std::process::ChildStdin>)> {
        let mut command = Command::new(&self.config.exe);
        command
            .arg("--worker")
            .arg("--profile")
            .arg(profile.to_string())
            .arg("--task")
            .arg(task)
            .args(self.config.paths.worker_args())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = self.config.exe.parent().filter(|d| d.is_dir()) {
            command.current_dir(dir);
        }
        hide_window(&mut command);
        let mut child = command.spawn()?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        Ok((
            Attempt {
                child: Arc::new(Mutex::new(child)),
                stdout,
                stderr,
            },
            stdin,
        ))
    }

    fn respawn(&self, profile: u32, task: &str) -> io::Result<Option<Attempt>> {
        let mut slots = lock(&self.slots);
        let Some(slot) = slots.get_mut(&profile) else {
            return Ok(None);
        };
        if slot.stopping {
            return Ok(None);
        }
        let (attempt, stdin) = self.spawn(profile, task)?;
        slot.child = Arc::clone(&attempt.child);
        slot.stdin = stdin;
        Ok(Some(attempt))
    }

    fn drain_for(&self, profile: u32) -> Duration {
        if self.is_stopping(profile) {
            self.config.stop_drain
        } else {
            self.config.drain
        }
    }

    fn is_stopping(&self, profile: u32) -> bool {
        lock(&self.slots).get(&profile).is_some_and(|s| s.stopping)
    }

    fn handle_line(
        &self,
        profile: u32,
        bytes: &[u8],
        completed: &mut Option<(bool, Option<String>)>,
    ) {
        let text = String::from_utf8_lossy(bytes);
        let text = text.trim_end_matches(['\r', '\n']);
        if text.trim().is_empty() {
            return;
        }
        match parse_line(text) {
            Ok(WorkerMessage::Log(line)) => self.emit(RunnerEvent::Log { profile, line }),
            Ok(WorkerMessage::Event { name, payload }) => self.emit(RunnerEvent::Event {
                profile,
                name,
                payload,
            }),
            Ok(WorkerMessage::Completed { ok, error }) => *completed = Some((ok, error)),
            Err(_) => self.log(
                profile,
                LogLevel::Warning,
                format!("Ignored a malformed line from the task process: {text}"),
            ),
        }
    }

    fn watch(&self, profile: u32, attempt: Attempt) -> AttemptResult {
        let (tx, rx) = channel::<Option<Vec<u8>>>();
        match attempt.stdout {
            Some(stdout) => {
                thread::spawn(move || {
                    let mut reader = BufReader::new(stdout);
                    loop {
                        let mut line = Vec::new();
                        match reader.read_until(b'\n', &mut line) {
                            Ok(0) | Err(_) => {
                                let _ = tx.send(None);
                                break;
                            }
                            Ok(_) => {
                                if tx.send(Some(line)).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
            None => {
                let _ = tx.send(None);
            }
        }
        let (err_tx, err_rx) = channel::<String>();
        if let Some(stderr) = attempt.stderr {
            thread::spawn(move || {
                let _ = err_tx.send(read_stderr(stderr));
            });
        }
        let mut completed = None;
        let mut eof = false;
        let mut status = None;
        let mut exited = false;
        let mut last_activity = Instant::now();
        loop {
            if eof {
                thread::sleep(POLL);
            } else {
                match rx.recv_timeout(POLL) {
                    Ok(Some(bytes)) => {
                        self.handle_line(profile, &bytes, &mut completed);
                        last_activity = Instant::now();
                    }
                    Ok(None) | Err(RecvTimeoutError::Disconnected) => eof = true,
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
            if !exited {
                match lock(&attempt.child).try_wait() {
                    Ok(Some(exit)) => {
                        status = Some(exit);
                        exited = true;
                        last_activity = Instant::now();
                    }
                    Ok(None) => {}
                    Err(_) => exited = true,
                }
            }
            if exited
                && (eof
                    || completed.is_some()
                    || last_activity.elapsed() >= self.drain_for(profile))
            {
                break;
            }
        }
        while let Ok(Some(bytes)) = rx.try_recv() {
            self.handle_line(profile, &bytes, &mut completed);
        }
        let stderr_wait = if completed.is_some() {
            self.config.stop_drain
        } else {
            self.drain_for(profile)
        };
        let stderr = err_rx.recv_timeout(stderr_wait).unwrap_or_default();
        AttemptResult {
            status,
            completed,
            stderr,
        }
    }

    fn finish(&self, profile: u32, result: &AttemptResult, attempts: u32) -> Finish {
        let exit_code = result.code();
        if result.crashed() {
            let message = format!(
                "Task process crashed with STATUS_ACCESS_VIOLATION (0xC0000005) {attempts} \
                 times, giving up."
            );
            self.log(profile, LogLevel::Error, message.clone());
            return Finish {
                ok: false,
                error: Some(message),
                exit_code,
                stopped: false,
            };
        }
        if let Some((ok, error)) = result.completed.clone() {
            return Finish {
                ok: ok && exit_code == Some(0),
                error: error.or_else(|| (exit_code != Some(0)).then(|| exit_text(exit_code))),
                exit_code,
                stopped: false,
            };
        }
        if exit_code == Some(0) {
            return Finish {
                ok: true,
                error: None,
                exit_code,
                stopped: false,
            };
        }
        let mut message = exit_text(exit_code);
        if !result.stderr.is_empty() {
            message = format!("{message}: {}", result.stderr);
        }
        self.log(profile, LogLevel::Error, message.clone());
        Finish {
            ok: false,
            error: Some(message),
            exit_code,
            stopped: false,
        }
    }

    fn supervise(&self, profile: u32, task: &str, first: Attempt, done: &Done) {
        let max = self.config.max_crash_retries;
        let mut attempt = first;
        let mut retries = 0;
        let finish = loop {
            let result = self.watch(profile, attempt);
            if self.is_stopping(profile) {
                break Finish {
                    ok: false,
                    error: Some(STOPPED.to_string()),
                    exit_code: result.code(),
                    stopped: true,
                };
            }
            if result.crashed() && retries < max {
                retries += 1;
                self.log(
                    profile,
                    LogLevel::Warning,
                    format!(
                        "Task process crashed with STATUS_ACCESS_VIOLATION (0xC0000005) - this \
                         is usually a transient GPU/driver init race. Retrying ({}/{})...",
                        retries + 1,
                        max + 1
                    ),
                );
                match self.respawn(profile, task) {
                    Ok(Some(next)) => {
                        attempt = next;
                        continue;
                    }
                    Ok(None) => {
                        break Finish {
                            ok: false,
                            error: Some(STOPPED.to_string()),
                            exit_code: result.code(),
                            stopped: true,
                        }
                    }
                    Err(e) => {
                        let message = format!("cannot start the task process: {e}");
                        self.log(profile, LogLevel::Error, message.clone());
                        break Finish {
                            ok: false,
                            error: Some(message),
                            exit_code: result.code(),
                            stopped: false,
                        };
                    }
                }
            }
            break self.finish(profile, &result, retries + 1);
        };
        let idle = {
            let mut slots = lock(&self.slots);
            slots.remove(&profile);
            slots.is_empty()
        };
        self.emit(RunnerEvent::Completed {
            profile,
            ok: finish.ok,
            error: finish.error,
            exit_code: finish.exit_code,
        });
        if !finish.stopped && idle {
            self.emit(RunnerEvent::AllCompleted);
        }
        done.set();
    }
}

fn exit_text(code: Option<i32>) -> String {
    match code {
        Some(code) => format!("Task process failed with exit code {code}"),
        None => "Task process was terminated".to_string(),
    }
}

pub struct Runner {
    shared: Arc<Shared>,
    receiver: Mutex<Option<Receiver<RunnerEvent>>>,
}

impl Runner {
    pub fn new(config: RunnerConfig) -> Self {
        let (tx, rx) = channel();
        Self {
            shared: Arc::new(Shared {
                config,
                slots: Mutex::new(HashMap::new()),
                events: Mutex::new(tx),
            }),
            receiver: Mutex::new(Some(rx)),
        }
    }

    pub fn config(&self) -> &RunnerConfig {
        &self.shared.config
    }

    pub fn events(&self) -> Option<Receiver<RunnerEvent>> {
        lock(&self.receiver).take()
    }

    pub fn start(&self, profile: u32, task: &str) -> Result<(), RunnerError> {
        let mut slots = lock(&self.shared.slots);
        if slots.contains_key(&profile) {
            drop(slots);
            self.shared.log(profile, LogLevel::Warning, ALREADY_RUNNING);
            return Err(RunnerError::AlreadyRunning(profile));
        }
        let (attempt, stdin) = self
            .shared
            .spawn(profile, task)
            .map_err(RunnerError::Spawn)?;
        let done = Arc::new(Done::default());
        slots.insert(
            profile,
            Slot {
                child: Arc::clone(&attempt.child),
                stdin,
                stopping: false,
                done: Arc::clone(&done),
            },
        );
        drop(slots);
        let shared = Arc::clone(&self.shared);
        let task = task.to_string();
        thread::spawn(move || shared.supervise(profile, &task, attempt, &done));
        Ok(())
    }

    pub fn is_running(&self, profile: u32) -> bool {
        lock(&self.shared.slots).contains_key(&profile)
    }

    pub fn running(&self) -> Vec<u32> {
        lock(&self.shared.slots).keys().copied().collect()
    }

    pub fn stop(&self, profile: u32) -> bool {
        let (done, child) = {
            let mut slots = lock(&self.shared.slots);
            let Some(slot) = slots.get_mut(&profile) else {
                return false;
            };
            slot.stopping = true;
            if let Some(mut stdin) = slot.stdin.take() {
                let _ = stdin
                    .write_all(format!("{STOP_COMMAND}\n").as_bytes())
                    .and_then(|()| stdin.flush());
            }
            (Arc::clone(&slot.done), Arc::clone(&slot.child))
        };
        self.shared.log(profile, LogLevel::Info, STOPPING);
        let config = &self.shared.config;
        if !done.wait(config.grace) {
            kill_tree(&child, config.kill_wait);
            done.wait(config.kill_wait + config.stop_drain * 2);
        }
        true
    }

    pub fn stop_all(&self) {
        let profiles = self.running();
        thread::scope(|scope| {
            for profile in profiles {
                scope.spawn(move || self.stop(profile));
            }
        });
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop_all();
    }
}
