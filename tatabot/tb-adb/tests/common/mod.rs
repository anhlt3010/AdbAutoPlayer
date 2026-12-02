#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use tb_adb::{AdbClient, AdbConfig};

#[derive(Clone)]
pub enum Reply {
    Bytes(Vec<u8>),
    Hold(Vec<u8>),
    Fail(String),
    Garbage,
    Silent,
    CloseImmediately,
    Paced(Vec<(Duration, Vec<u8>)>),
}

#[derive(Default)]
struct State {
    devices: Vec<(String, String)>,
    replies: Vec<(String, Reply)>,
    sequences: HashMap<String, Vec<Reply>>,
    commands: Vec<String>,
}

#[derive(Clone)]
pub struct FakeAdb {
    pub addr: String,
    state: Arc<Mutex<State>>,
}

impl FakeAdb {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { continue };
                let shared = Arc::clone(&shared);
                thread::spawn(move || serve(conn, &shared));
            }
        });
        Self { addr, state }
    }

    pub fn with_device(self, serial: &str, state: &str) -> Self {
        self.state
            .lock()
            .unwrap()
            .devices
            .push((serial.into(), state.into()));
        self
    }

    pub fn reply(&self, prefix: &str, reply: Reply) {
        self.state
            .lock()
            .unwrap()
            .replies
            .push((prefix.into(), reply));
    }

    pub fn reply_sequence(&self, prefix: &str, replies: Vec<Reply>) {
        self.state
            .lock()
            .unwrap()
            .sequences
            .insert(prefix.into(), replies);
    }

    pub fn commands(&self) -> Vec<String> {
        self.state.lock().unwrap().commands.clone()
    }

    pub fn services(&self) -> Vec<String> {
        self.commands()
            .into_iter()
            .filter(|c| c.starts_with("shell:") || c.starts_with("exec:"))
            .collect()
    }

    pub fn client(&self) -> AdbClient {
        AdbClient::connect_with(self.config()).unwrap()
    }

    pub fn config(&self) -> AdbConfig {
        let mut config = AdbConfig::new(&self.addr);
        config.timeout = Duration::from_millis(500);
        config.bin_dir = std::env::temp_dir().join("tb-adb-no-adb-here");
        config
    }
}

fn read_request(conn: &mut TcpStream) -> Option<String> {
    let mut len = [0u8; 4];
    conn.read_exact(&mut len).ok()?;
    let len = usize::from_str_radix(std::str::from_utf8(&len).ok()?, 16).ok()?;
    let mut body = vec![0u8; len];
    conn.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

fn okay_block(conn: &mut TcpStream, payload: &str) {
    let _ = conn.write_all(format!("OKAY{:04x}{payload}", payload.len()).as_bytes());
}

fn fail(conn: &mut TcpStream, message: &str) {
    let _ = conn.write_all(format!("FAIL{:04x}{message}", message.len()).as_bytes());
}

fn serve(mut conn: TcpStream, state: &Arc<Mutex<State>>) {
    let Some(request) = read_request(&mut conn) else {
        return;
    };
    state.lock().unwrap().commands.push(request.clone());
    match request.as_str() {
        "host:version" => okay_block(&mut conn, "0029"),
        "host:devices" => {
            let list: String = state
                .lock()
                .unwrap()
                .devices
                .iter()
                .map(|(s, st)| format!("{s}\t{st}\n"))
                .collect();
            okay_block(&mut conn, &list);
        }
        r if r.starts_with("host:connect:") => {
            let id = &r["host:connect:".len()..];
            okay_block(&mut conn, &format!("connected to {id}"));
        }
        r if r.starts_with("host:transport:") => {
            let serial = &r["host:transport:".len()..];
            let found = state
                .lock()
                .unwrap()
                .devices
                .iter()
                .find(|(s, _)| s == serial)
                .map(|(_, st)| st.clone());
            match found.as_deref() {
                Some("device") => {
                    let _ = conn.write_all(b"OKAY");
                    serve_service(conn, state);
                }
                Some("offline") => fail(&mut conn, "device offline"),
                _ => fail(&mut conn, &format!("device '{serial}' not found")),
            }
        }
        other => fail(&mut conn, &format!("unknown host service {other}")),
    }
}

fn pick_reply(state: &Arc<Mutex<State>>, service: &str) -> Reply {
    let mut s = state.lock().unwrap();
    let command = service
        .strip_prefix("shell:")
        .or_else(|| service.strip_prefix("exec:"))
        .unwrap_or(service)
        .to_string();
    let seq_key = s
        .sequences
        .keys()
        .find(|k| command.starts_with(k.as_str()))
        .cloned();
    if let Some(key) = seq_key {
        let seq = s.sequences.get_mut(&key).unwrap();
        if seq.len() > 1 {
            return seq.remove(0);
        }
        if let Some(last) = seq.first() {
            return last.clone();
        }
    }
    s.replies
        .iter()
        .rev()
        .find(|(prefix, _)| command.starts_with(prefix.as_str()))
        .map(|(_, r)| r.clone())
        .unwrap_or(Reply::Bytes(Vec::new()))
}

fn serve_service(mut conn: TcpStream, state: &Arc<Mutex<State>>) {
    let Some(service) = read_request(&mut conn) else {
        return;
    };
    state.lock().unwrap().commands.push(service.clone());
    match pick_reply(state, &service) {
        Reply::Bytes(bytes) => {
            let _ = conn.write_all(b"OKAY");
            let _ = conn.write_all(&bytes);
            let _ = conn.shutdown(Shutdown::Both);
        }
        Reply::Paced(chunks) => {
            let _ = conn.write_all(b"OKAY");
            for (delay, bytes) in chunks {
                thread::sleep(delay);
                if conn.write_all(&bytes).is_err() {
                    return;
                }
            }
            let mut sink = [0u8; 64];
            loop {
                match conn.read(&mut sink) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        }
        Reply::Hold(bytes) => {
            let _ = conn.write_all(b"OKAY");
            let _ = conn.write_all(&bytes);
            let mut sink = [0u8; 64];
            loop {
                match conn.read(&mut sink) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        }
        Reply::Fail(message) => fail(&mut conn, &message),
        Reply::Garbage => {
            let _ = conn.write_all(b"WHAT");
        }
        Reply::Silent => thread::sleep(Duration::from_secs(5)),
        Reply::CloseImmediately => {
            let _ = conn.shutdown(Shutdown::Both);
        }
    }
}

pub fn png_bytes(
    width: u32,
    height: u32,
    rgba: bool,
    pixel: impl Fn(u32, u32) -> [u8; 3],
) -> Vec<u8> {
    let mut out = Vec::new();
    if rgba {
        let img = image::RgbaImage::from_fn(width, height, |x, y| {
            let [r, g, b] = pixel(x, y);
            image::Rgba([r, g, b, 200])
        });
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
    } else {
        let img = image::RgbImage::from_fn(width, height, |x, y| image::Rgb(pixel(x, y)));
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
    }
    out
}

pub fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let mse = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| {
            let d = f64::from(x) - f64::from(y);
            d * d
        })
        .sum::<f64>()
        / a.len() as f64;
    if mse == 0.0 {
        return f64::INFINITY;
    }
    10.0 * (255.0f64 * 255.0 / mse).log10()
}
