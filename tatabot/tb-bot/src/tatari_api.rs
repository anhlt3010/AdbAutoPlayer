use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;
use tb_core::{Result, TbError};
use tracing::warn;

use crate::cancel::{Clock, SystemClock};
use crate::formation::{FormationSource, StageId};
use crate::tatari_db::{TatariDb, DB_FILE};

pub const DEFAULT_BASE_URL: &str = "https://coc.lta90.site";
pub const BASE_URL_ENV: &str = "COC_API_URL";
pub const CACHE_DIR_NAME: &str = "clash_of_critters_api";
pub const MEMO_SECONDS: u64 = 30;
pub const TIMEOUT_SECONDS: u64 = 15;
pub const OVERALL_CAP_SECONDS: u64 = 300;
pub const IMAGE_WORKERS: usize = 8;

const DB_FOLDER: &str = "tatari_db";
const JSON_FOLDER: &str = "json";
const IMAGE_PREFIX: &str = "images/";
const USER_AGENT: &str = "AdbAutoPlayer";
const ETAG_SUFFIX: &str = ".etag";
const NOT_FOUND: u16 = 404;
const NOT_MODIFIED: u16 = 304;
const HTTP_ERROR_FROM: u16 = 400;
const BODY_LIMIT: u64 = 256 * 1024 * 1024;
const RENAME_ATTEMPTS: u32 = 20;
const RENAME_RETRY_DELAY: Duration = Duration::from_millis(15);
const READ_ATTEMPTS: u32 = 60;
const READ_RETRY_DELAY: Duration = Duration::from_millis(15);
const BODY_CHUNK: usize = 64 * 1024;
const DB_PATH: &str = "api/tatari";

pub fn resolve_base_url(explicit: Option<&str>, env: Option<String>) -> String {
    let url = explicit
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .or_else(|| env.filter(|u| !u.is_empty()))
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
    url.trim_end_matches('/').to_string()
}

pub fn read_file_retrying(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut attempt = 0;
    loop {
        match std::fs::read(path) {
            Ok(bytes) => return Ok(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(error),
            Err(error) => {
                attempt += 1;
                if attempt >= READ_ATTEMPTS {
                    return Err(error);
                }
                std::thread::sleep(READ_RETRY_DELAY);
            }
        }
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let mut name = OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(format!(
        ".{}.{}.part",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = parent.join(name);
    let written = std::fs::File::create(&temp).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    });
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    let mut attempt = 0;
    loop {
        match std::fs::rename(&temp, path) {
            Ok(()) => return Ok(()),
            Err(error) => {
                attempt += 1;
                if attempt >= RENAME_ATTEMPTS {
                    let _ = std::fs::remove_file(&temp);
                    return Err(error);
                }
                std::thread::sleep(RENAME_RETRY_DELAY);
            }
        }
    }
}

enum Reply {
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
    NotModified,
    NotFound,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn build_agent(idle: Duration) -> ureq::Agent {
    let timeout = Some(idle);
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .timeout_resolve(timeout)
        .timeout_connect(timeout)
        .timeout_send_request(timeout)
        .timeout_recv_response(timeout)
        .timeout_global(Some(Duration::from_secs(OVERALL_CAP_SECONDS)))
        .build();
    ureq::Agent::new_with_config(config)
}

pub struct TatariApi {
    base_url: String,
    cache_dir: PathBuf,
    agent: ureq::Agent,
    idle: Duration,
    clock: Arc<dyn Clock>,
    memo: Mutex<HashMap<String, (Instant, Option<Value>)>>,
    db: Mutex<Option<Arc<TatariDb>>>,
}

impl TatariApi {
    pub fn new(base_url: Option<&str>, cache_dir: impl Into<PathBuf>) -> Self {
        Self::with_clock(base_url, cache_dir, Arc::new(SystemClock))
    }

    pub fn with_clock(
        base_url: Option<&str>,
        cache_dir: impl Into<PathBuf>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self::with_idle_timeout(
            base_url,
            cache_dir,
            clock,
            Duration::from_secs(TIMEOUT_SECONDS),
        )
    }

    pub fn with_idle_timeout(
        base_url: Option<&str>,
        cache_dir: impl Into<PathBuf>,
        clock: Arc<dyn Clock>,
        idle: Duration,
    ) -> Self {
        Self {
            base_url: resolve_base_url(base_url, std::env::var(BASE_URL_ENV).ok()),
            cache_dir: cache_dir.into(),
            agent: build_agent(idle),
            idle,
            clock,
            memo: Mutex::new(HashMap::new()),
            db: Mutex::new(None),
        }
    }

    pub fn in_config_dir(config_dir: &Path) -> Self {
        Self::new(None, config_dir.join(CACHE_DIR_NAME))
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn db_root(&self) -> PathBuf {
        self.cache_dir.join(DB_FOLDER)
    }

    pub fn forget_memo(&self) {
        lock(&self.memo).clear();
    }

    pub fn get_json(&self, path: &str, refresh: bool) -> Result<Option<Value>> {
        if !refresh {
            if let Some((at, data)) = lock(&self.memo).get(path) {
                let age = self.clock.now().saturating_duration_since(*at);
                if age < Duration::from_secs(MEMO_SECONDS) {
                    return Ok(data.clone());
                }
            }
        }
        let file = self
            .cache_dir
            .join(JSON_FOLDER)
            .join(format!("{}.json", path.replace('/', "__")));
        let mut etag_name = file.file_name().unwrap_or_default().to_os_string();
        etag_name.push(ETAG_SUFFIX);
        let etag_file = file.with_file_name(etag_name);
        let stored_etag = read_etag(&etag_file);
        let cached = read_cache(&file);
        let etag = if cached.is_some() { stored_etag } else { None };
        let url = format!("{}/{}", self.base_url, path);
        let fetched = self
            .fetch(&url, etag.as_deref())
            .and_then(|reply| match reply {
                Reply::NotModified if cached.is_some() => Ok((None, None, true)),
                Reply::NotModified | Reply::NotFound => Ok((None, None, false)),
                Reply::Body { bytes, etag } => serde_json::from_slice::<Value>(&bytes)
                    .map(|data| (Some(data), etag, false))
                    .map_err(|e| e.to_string()),
            });
        let (data, new_etag) = match fetched {
            Ok((_, _, true)) => {
                self.remember(path, cached.clone());
                return Ok(cached);
            }
            Ok((data, new_etag, false)) => (data, new_etag),
            Err(error) => {
                warn!("API {path} failed ({error}); using the cached copy.");
                self.remember(path, cached.clone());
                return Ok(cached);
            }
        };
        let Some(data) = data.filter(Value::is_object) else {
            let _ = std::fs::remove_file(&file);
            let _ = std::fs::remove_file(&etag_file);
            self.remember(path, None);
            return Ok(None);
        };
        match serde_json::to_vec(&data) {
            Ok(bytes) => {
                if let Err(error) = write_atomic(&file, &bytes) {
                    warn!("Cannot cache {}: {error}", file.display());
                } else {
                    match new_etag.filter(|e| !e.is_empty()) {
                        Some(etag) => {
                            if let Err(error) = write_atomic(&etag_file, etag.as_bytes()) {
                                warn!("Cannot cache {}: {error}", etag_file.display());
                            }
                        }
                        None => {
                            let _ = std::fs::remove_file(&etag_file);
                        }
                    }
                }
            }
            Err(error) => warn!("Cannot serialise {path}: {error}"),
        }
        self.remember(path, Some(data.clone()));
        Ok(Some(data))
    }

    pub fn db(&self) -> Result<Arc<TatariDb>> {
        if let Some(db) = lock(&self.db).as_ref() {
            return Ok(db.clone());
        }
        let Some(data) = self.get_json(DB_PATH, false)? else {
            return Err(TbError::InvalidInput(
                "The tatari database is not available.".into(),
            ));
        };
        let root = self.db_root();
        let bytes = serde_json::to_vec(&data)
            .map_err(|e| TbError::InvalidInput(format!("tatari database: {e}")))?;
        write_atomic(&root.join(DB_FILE), &bytes)
            .map_err(|e| TbError::InvalidInput(format!("cannot cache the tatari database: {e}")))?;
        self.download_images(&root, &data);
        let db = Arc::new(TatariDb::load(&root)?);
        *lock(&self.db) = Some(db.clone());
        Ok(db)
    }

    fn remember(&self, path: &str, data: Option<Value>) {
        lock(&self.memo).insert(path.to_string(), (self.clock.now(), data));
    }

    fn fetch(&self, url: &str, etag: Option<&str>) -> std::result::Result<Reply, String> {
        let mut request = self.agent.get(url).header("User-Agent", USER_AGENT);
        if let Some(etag) = etag.filter(|e| !e.is_empty()) {
            request = request.header("If-None-Match", etag);
        }
        let response = request.call().map_err(|e| format!("{url}: {e}"))?;
        let status = response.status().as_u16();
        if status == NOT_MODIFIED {
            return Ok(Reply::NotModified);
        }
        if status == NOT_FOUND {
            return Ok(Reply::NotFound);
        }
        if status >= HTTP_ERROR_FROM {
            return Err(format!("{url}: HTTP {status}"));
        }
        let etag = response
            .headers()
            .get("ETag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let bytes = self.read_body(response, url)?;
        Ok(Reply::Body { bytes, etag })
    }

    fn read_body(
        &self,
        response: ureq::http::Response<ureq::Body>,
        url: &str,
    ) -> std::result::Result<Vec<u8>, String> {
        let (sender, receiver) = std::sync::mpsc::channel::<std::result::Result<Vec<u8>, String>>();
        std::thread::spawn(move || {
            let mut reader = response
                .into_body()
                .into_with_config()
                .limit(BODY_LIMIT)
                .reader();
            let mut chunk = vec![0u8; BODY_CHUNK];
            loop {
                let message = match reader.read(&mut chunk) {
                    Ok(0) => Ok(Vec::new()),
                    Ok(n) => Ok(chunk[..n].to_vec()),
                    Err(error) => Err(error.to_string()),
                };
                let last = !matches!(&message, Ok(bytes) if !bytes.is_empty());
                if sender.send(message).is_err() || last {
                    return;
                }
            }
        });
        let mut bytes = Vec::new();
        loop {
            match receiver.recv_timeout(self.idle) {
                Ok(Ok(part)) if part.is_empty() => return Ok(bytes),
                Ok(Ok(part)) => bytes.extend_from_slice(&part),
                Ok(Err(error)) => return Err(format!("{url}: {error}")),
                Err(_) => {
                    return Err(format!(
                        "{url}: no data for {} ms while reading the body",
                        self.idle.as_millis()
                    ))
                }
            }
        }
    }

    fn download_images(&self, root: &Path, data: &Value) {
        let missing: Vec<String> = image_names(data)
            .into_iter()
            .filter(|name| !root.join(name).exists())
            .collect();
        if missing.is_empty() {
            return;
        }
        let next = AtomicUsize::new(0);
        let workers = IMAGE_WORKERS.min(missing.len());
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let index = next.fetch_add(1, Ordering::SeqCst);
                    let Some(name) = missing.get(index) else {
                        return;
                    };
                    self.download_image(root, name);
                });
            }
        });
    }

    fn download_image(&self, root: &Path, name: &str) {
        let url = format!("{}/{}", self.base_url, name);
        match self.fetch(&url, None) {
            Ok(Reply::Body { bytes, .. }) if !bytes.is_empty() => {
                if let Err(error) = write_atomic(&root.join(name), &bytes) {
                    warn!("Sprite {name} not saved: {error}");
                }
            }
            Ok(_) => {}
            Err(error) => warn!("Sprite {name} not downloaded: {error}"),
        }
    }
}

impl FormationSource for TatariApi {
    fn stage(&self, stage: StageId) -> Option<Value> {
        let path = format!("api/stages/{stage}");
        self.get_json(&path, false).unwrap_or_else(|error| {
            warn!("API {path} failed: {error}");
            None
        })
    }

    fn dojo_stage(&self, element: &str, stage: StageId) -> Option<Value> {
        let path = format!("api/dojo/{element}/{stage}");
        self.get_json(&path, false).unwrap_or_else(|error| {
            warn!("API {path} failed: {error}");
            None
        })
    }
}

fn read_etag(file: &Path) -> Option<String> {
    let text = String::from_utf8(read_file_retrying(file).ok()?).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn read_cache(file: &Path) -> Option<Value> {
    let bytes = read_file_retrying(file).ok()?;
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(Value::is_object)
}

fn is_plain_file_name(rest: &str) -> bool {
    !rest.is_empty() && rest != "." && rest != ".." && !rest.contains('/') && !rest.contains('\\')
}

fn image_names(data: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let tataris = data
        .get("tataris")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for tatari in tataris {
        let evolutions = tatari
            .get("evolutions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for evolution in evolutions {
            for key in ["normal", "glitter"] {
                let name = evolution
                    .get(key)
                    .and_then(|entry| entry.get("image"))
                    .and_then(Value::as_str);
                if let Some(name) = name {
                    let valid = name
                        .strip_prefix(IMAGE_PREFIX)
                        .is_some_and(is_plain_file_name);
                    if valid && !names.iter().any(|n| n == name) {
                        names.push(name.to_string());
                    }
                }
            }
        }
    }
    names
}
