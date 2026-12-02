use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tb_core::{Result, TbError};

use crate::device::Device;

pub const DEFAULT_ADDR: &str = "127.0.0.1:5037";
const ADB_EXE: &str = if cfg!(windows) { "adb.exe" } else { "adb" };
const SERVER_POLL: Duration = Duration::from_millis(100);
const MAX_REQUEST: usize = 0xffff;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbConfig {
    pub addr: String,
    pub timeout: Duration,
    pub bin_dir: PathBuf,
    pub server_start_timeout: Duration,
}

impl AdbConfig {
    pub fn new(addr: &str) -> Self {
        Self {
            addr: addr.to_string(),
            timeout: Duration::from_secs(10),
            bin_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("bin"),
            server_start_timeout: Duration::from_secs(20),
        }
    }

    pub fn from_host_port(host: &str, port: u32) -> Self {
        Self::new(&format!("{host}:{port}"))
    }

    pub fn adb_path(&self) -> PathBuf {
        self.bin_dir.join(ADB_EXE)
    }
}

impl Default for AdbConfig {
    fn default() -> Self {
        Self::new(DEFAULT_ADDR)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub serial: String,
    pub state: String,
}

#[derive(Debug, Clone)]
pub struct AdbClient {
    config: AdbConfig,
    addr: SocketAddr,
}

impl AdbClient {
    pub fn connect(addr: &str) -> Result<Self> {
        Self::connect_with(AdbConfig::new(addr))
    }

    pub fn connect_with(config: AdbConfig) -> Result<Self> {
        let addr = resolve(&config.addr)?;
        let client = Self { config, addr };
        if client.open().is_err() {
            client.start_server()?;
        }
        let version = client.server_version()?;
        tracing::debug!(
            "ADB Client address: {}, server_version: {version}",
            client.addr
        );
        Ok(client)
    }

    pub fn config(&self) -> &AdbConfig {
        &self.config
    }

    pub fn server_version(&self) -> Result<u32> {
        let mut conn = self.open()?;
        conn.send("host:version")?;
        conn.check_okay()?;
        let block = conn.read_block()?;
        u32::from_str_radix(block.trim(), 16)
            .map_err(|_| TbError::Adb(format!("invalid adb server version {block:?}")))
    }

    pub fn devices(&self) -> Result<Vec<DeviceInfo>> {
        let mut conn = self.open()?;
        conn.send("host:devices")?;
        conn.check_okay()?;
        let block = conn.read_block()?;
        Ok(block
            .lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let serial = parts.next()?;
                let state = parts.next()?;
                Some(DeviceInfo {
                    serial: serial.to_string(),
                    state: state.to_string(),
                })
            })
            .collect())
    }

    pub fn connect_device(&self, serial: &str) -> Result<String> {
        let mut conn = self.open()?;
        conn.send(&format!("host:connect:{serial}"))?;
        conn.check_okay()?;
        conn.read_block()
    }

    pub fn device(&self, serial: &str) -> Device {
        Device::new(self.clone(), serial)
    }

    pub(crate) fn open(&self) -> Result<Connection> {
        let stream = TcpStream::connect_timeout(&self.addr, self.config.timeout)
            .map_err(|e| io_error(&format!("connect to adb server {}", self.addr), &e))?;
        let conn = Connection { stream };
        conn.set_read_timeout(self.config.timeout)?;
        conn.stream
            .set_write_timeout(Some(self.config.timeout))
            .map_err(|e| io_error("set socket timeout", &e))?;
        Ok(conn)
    }

    pub(crate) fn open_service(&self, serial: &str, service: &str) -> Result<Connection> {
        let mut conn = self.open()?;
        conn.send(&format!("host:transport:{serial}"))?;
        conn.check_okay()?;
        conn.send(service)?;
        conn.check_okay()?;
        Ok(conn)
    }

    fn start_server(&self) -> Result<()> {
        let adb = self.config.adb_path();
        if !adb.is_file() {
            return Err(TbError::Adb(format!(
                "no adb server answers on {} and the adb binary is missing: {} \
                 (run tatabot/scripts/fetch_adb.py)",
                self.addr,
                adb.display()
            )));
        }
        tracing::debug!("starting adb server: {} start-server", adb.display());
        let mut command = Command::new(&adb);
        command
            .arg("-P")
            .arg(self.addr.port().to_string())
            .arg("start-server")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_window(&mut command);
        let mut child = command
            .spawn()
            .map_err(|e| TbError::Adb(format!("cannot run {}: {e}", adb.display())))?;
        let deadline = Instant::now() + self.config.server_start_timeout;
        loop {
            let exited = child
                .try_wait()
                .map_err(|e| TbError::Adb(format!("{} start-server: {e}", adb.display())))?;
            if exited.is_some() || Instant::now() >= deadline {
                break;
            }
            thread::sleep(SERVER_POLL);
        }
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
        loop {
            if self.open().is_ok() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(TbError::Adb(format!(
                    "adb server did not start on {} ({} start-server)",
                    self.addr,
                    adb.display()
                )));
            }
            thread::sleep(SERVER_POLL);
        }
    }
}

#[cfg(windows)]
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_command: &mut Command) {}

fn resolve(addr: &str) -> Result<SocketAddr> {
    addr.to_socket_addrs()
        .map_err(|e| TbError::Adb(format!("invalid adb server address {addr:?}: {e}")))?
        .next()
        .ok_or_else(|| TbError::Adb(format!("adb server address {addr:?} resolves to nothing")))
}

pub(crate) fn io_error(what: &str, e: &std::io::Error) -> TbError {
    match e.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => TbError::Adb(format!("{what} timed out")),
        ErrorKind::UnexpectedEof => {
            TbError::Adb(format!("{what}: connection closed by the adb server"))
        }
        _ => TbError::Adb(format!("{what}: {e}")),
    }
}

pub(crate) fn is_timeout(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock)
}

#[derive(Debug)]
pub(crate) struct Connection {
    stream: TcpStream,
}

impl Connection {
    pub(crate) fn send(&mut self, request: &str) -> Result<()> {
        let bytes = request.as_bytes();
        if bytes.len() > MAX_REQUEST {
            return Err(TbError::Adb(format!(
                "adb request of {} bytes is too long",
                bytes.len()
            )));
        }
        let mut message = format!("{:04x}", bytes.len()).into_bytes();
        message.extend_from_slice(bytes);
        self.stream
            .write_all(&message)
            .map_err(|e| io_error(&format!("send {request:?}"), &e))
    }

    fn read_exact(&mut self, n: usize, what: &str) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; n];
        self.stream
            .read_exact(&mut buf)
            .map_err(|e| io_error(what, &e))?;
        Ok(buf)
    }

    pub(crate) fn check_okay(&mut self) -> Result<()> {
        let status = self.read_exact(4, "read adb status")?;
        match status.as_slice() {
            b"OKAY" => Ok(()),
            b"FAIL" => {
                let message = self.read_block()?;
                Err(TbError::Adb(message))
            }
            other => Err(TbError::Adb(format!(
                "unknown data from adb server: {:?}",
                String::from_utf8_lossy(other)
            ))),
        }
    }

    pub(crate) fn read_block(&mut self) -> Result<String> {
        let len = self.read_exact(4, "read adb block length")?;
        let len = std::str::from_utf8(&len)
            .ok()
            .and_then(|s| usize::from_str_radix(s, 16).ok())
            .ok_or_else(|| {
                TbError::Adb(format!(
                    "invalid adb block length {:?}",
                    String::from_utf8_lossy(&len)
                ))
            })?;
        let body = self.read_exact(len, "read adb block")?;
        Ok(String::from_utf8_lossy(&body).into_owned())
    }

    pub(crate) fn read_to_end(&mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.stream
            .read_to_end(&mut out)
            .map_err(|e| io_error("read adb output", &e))?;
        Ok(out)
    }

    pub(crate) fn read_some(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.stream.read(buf)
    }

    pub(crate) fn set_read_timeout(&self, timeout: Duration) -> Result<()> {
        self.stream
            .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))
            .map_err(|e| io_error("set socket timeout", &e))
    }

    pub(crate) fn try_clone_socket(&self) -> Option<TcpStream> {
        self.stream.try_clone().ok()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Write);
    }
}
