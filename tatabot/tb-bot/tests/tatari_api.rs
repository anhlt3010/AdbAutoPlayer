use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{json, Value};
use tb_bot::tatari_api::{
    read_file_retrying, resolve_base_url, write_atomic, TatariApi, DEFAULT_BASE_URL,
};
use tb_bot::testing::ManualClock;
use tb_bot::{SystemClock, MEMO_SECONDS};

#[derive(Clone)]
struct Reply {
    status: u16,
    body: Vec<u8>,
    etag: Option<String>,
}

impl Reply {
    fn ok(body: &Value, etag: &str) -> Self {
        Self {
            status: 200,
            body: serde_json::to_vec(body).unwrap(),
            etag: Some(etag.into()),
        }
    }

    fn status(status: u16) -> Self {
        Self {
            status,
            body: Vec::new(),
            etag: None,
        }
    }

    fn raw(body: &[u8]) -> Self {
        Self {
            status: 200,
            body: body.to_vec(),
            etag: None,
        }
    }
}

#[derive(Clone, Debug)]
struct Seen {
    path: String,
    if_none_match: Option<String>,
    user_agent: Option<String>,
}

struct Mock {
    base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Mock {
    fn start(handler: impl Fn(&Seen) -> Reply + Send + 'static) -> Self {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (seen_t, stop_t) = (seen.clone(), stop.clone());
        let handle = std::thread::spawn(move || {
            while !stop_t.load(Ordering::SeqCst) {
                let Ok(Some(request)) = server.recv_timeout(Duration::from_millis(20)) else {
                    continue;
                };
                let header = |name: &str| {
                    request
                        .headers()
                        .iter()
                        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
                        .map(|h| h.value.to_string())
                };
                let entry = Seen {
                    path: request.url().to_string(),
                    if_none_match: header("If-None-Match"),
                    user_agent: header("User-Agent"),
                };
                let reply = handler(&entry);
                seen_t.lock().unwrap().push(entry);
                let mut response =
                    tiny_http::Response::from_data(reply.body).with_status_code(reply.status);
                if let Some(etag) = reply.etag {
                    response.add_header(
                        tiny_http::Header::from_bytes(&b"ETag"[..], etag.as_bytes()).unwrap(),
                    );
                }
                let _ = request.respond(response);
            }
        });
        Self {
            base: format!("http://127.0.0.1:{port}"),
            seen,
            stop,
            handle: Some(handle),
        }
    }

    fn requests(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn dead_base() -> String {
    "http://127.0.0.1:1".to_string()
}

const STAGE: &str = "api/stages/15-50";

fn json_file(cache: &Path) -> PathBuf {
    cache.join("json").join("api__stages__15-50.json")
}

fn etag_file(cache: &Path) -> PathBuf {
    cache.join("json").join("api__stages__15-50.json.etag")
}

fn seed(cache: &Path, body: &str, etag: Option<&str>) {
    std::fs::create_dir_all(cache.join("json")).unwrap();
    std::fs::write(json_file(cache), body).unwrap();
    if let Some(etag) = etag {
        std::fs::write(etag_file(cache), etag).unwrap();
    }
}

fn cache_json(cache: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(json_file(cache)).unwrap()).unwrap()
}

fn api(base: &str, cache: &Path) -> TatariApi {
    TatariApi::new(Some(base), cache)
}

#[test]
fn etag_304_keeps_cache() {
    let mock = Mock::start(|seen| match seen.if_none_match.as_deref() {
        Some("\"v1\"") => Reply::status(304),
        _ => Reply::ok(&json!({"wrong": true}), "\"v9\""),
    });
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, Some("\"v1\""));
    let got = api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    assert_eq!(got, Some(json!({"formations": [1]})));
    let seen = mock.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path, "/api/stages/15-50");
    assert_eq!(seen[0].if_none_match.as_deref(), Some("\"v1\""));
    assert_eq!(seen[0].user_agent.as_deref(), Some("AdbAutoPlayer"));
    assert_eq!(cache_json(dir.path()), json!({"formations": [1]}));
    assert_eq!(
        std::fs::read_to_string(etag_file(dir.path())).unwrap(),
        "\"v1\""
    );
}

#[test]
fn status_200_replaces_cache_and_etag() {
    let mock = Mock::start(|_| Reply::ok(&json!({"formations": [2]}), "\"v2\""));
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, Some("\"v1\""));
    let got = api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    assert_eq!(got, Some(json!({"formations": [2]})));
    assert_eq!(cache_json(dir.path()), json!({"formations": [2]}));
    assert_eq!(
        std::fs::read_to_string(etag_file(dir.path())).unwrap(),
        "\"v2\""
    );
}

#[test]
fn status_200_without_etag_removes_stored_etag() {
    let mock = Mock::start(|_| Reply::raw(b"{\"formations\":[3]}"));
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, Some("\"v1\""));
    api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    assert_eq!(cache_json(dir.path()), json!({"formations": [3]}));
    assert!(!etag_file(dir.path()).exists());
}

#[test]
fn status_404_means_no_formation() {
    let mock = Mock::start(|_| Reply::status(404));
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, Some("\"v1\""));
    let got = api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    assert_eq!(got, None);
    assert!(!json_file(dir.path()).exists());
    assert!(!etag_file(dir.path()).exists());
}

#[test]
fn unreachable_with_cache_uses_cache() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, Some("\"v1\""));
    let got = api(&dead_base(), dir.path())
        .get_json(STAGE, false)
        .unwrap();
    assert_eq!(got, Some(json!({"formations": [1]})));
    assert_eq!(cache_json(dir.path()), json!({"formations": [1]}));
}

#[test]
fn unreachable_without_cache_is_no_formation_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let got = api(&dead_base(), dir.path())
        .get_json(STAGE, false)
        .unwrap();
    assert_eq!(got, None);
    assert!(!json_file(dir.path()).exists());
}

#[test]
fn server_error_uses_cache() {
    let mock = Mock::start(|_| Reply::status(500));
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, Some("\"v1\""));
    let got = api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    assert_eq!(got, Some(json!({"formations": [1]})));
}

#[test]
fn invalid_json_body_uses_cache() {
    let mock = Mock::start(|_| Reply {
        status: 200,
        body: b"<html>".to_vec(),
        etag: Some("\"v2\"".into()),
    });
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, Some("\"v1\""));
    let got = api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    assert_eq!(got, Some(json!({"formations": [1]})));
    assert_eq!(cache_json(dir.path()), json!({"formations": [1]}));
}

#[test]
fn non_object_body_is_no_formation_and_clears_cache() {
    let mock = Mock::start(|_| Reply::ok(&json!([1, 2]), "\"v2\""));
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, Some("\"v1\""));
    let got = api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    assert_eq!(got, None);
    assert!(!json_file(dir.path()).exists());
    assert!(!etag_file(dir.path()).exists());
}

#[test]
fn corrupt_cache_is_ignored_and_sends_no_etag() {
    let mock = Mock::start(|_| Reply::ok(&json!({"formations": [2]}), "\"v2\""));
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), "{not json", Some("\"v1\""));
    let got = api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    assert_eq!(got, Some(json!({"formations": [2]})));
    assert_eq!(mock.requests()[0].if_none_match, None);
    assert_eq!(cache_json(dir.path()), json!({"formations": [2]}));
}

#[test]
fn corrupt_cache_and_unreachable_is_no_formation() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), "[1,2]", Some("\"v1\""));
    let got = api(&dead_base(), dir.path())
        .get_json(STAGE, false)
        .unwrap();
    assert_eq!(got, None);
}

fn with_clock(base: &str, cache: &Path) -> (TatariApi, ManualClock) {
    let clock = ManualClock::new();
    let api = TatariApi::with_clock(Some(base), cache, Arc::new(clock.clone()));
    (api, clock)
}

#[test]
fn memo_answers_within_thirty_seconds_then_asks_again_with_etag() {
    assert_eq!(MEMO_SECONDS, 30);
    let mock = Mock::start(|seen| match seen.if_none_match.as_deref() {
        Some("\"v1\"") => Reply::status(304),
        _ => Reply::ok(&json!({"formations": [1]}), "\"v1\""),
    });
    let dir = tempfile::tempdir().unwrap();
    let (api, clock) = with_clock(&mock.base, dir.path());
    let first = api.get_json(STAGE, false).unwrap();
    assert_eq!(mock.requests().len(), 1);
    assert_eq!(mock.requests()[0].if_none_match, None);

    clock.advance(Duration::from_secs(29));
    assert_eq!(api.get_json(STAGE, false).unwrap(), first);
    assert_eq!(mock.requests().len(), 1);

    clock.advance(Duration::from_secs(1));
    assert_eq!(api.get_json(STAGE, false).unwrap(), first);
    let seen = mock.requests();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].if_none_match.as_deref(), Some("\"v1\""));

    clock.advance(Duration::from_secs(29));
    api.get_json(STAGE, false).unwrap();
    assert_eq!(mock.requests().len(), 2);
}

#[test]
fn memo_also_remembers_no_formation() {
    let mock = Mock::start(|_| Reply::status(404));
    let dir = tempfile::tempdir().unwrap();
    let (api, _clock) = with_clock(&mock.base, dir.path());
    assert_eq!(api.get_json(STAGE, false).unwrap(), None);
    assert_eq!(api.get_json(STAGE, false).unwrap(), None);
    assert_eq!(mock.requests().len(), 1);
}

#[test]
fn forget_memo_forces_a_request() {
    let mock = Mock::start(|seen| match seen.if_none_match.as_deref() {
        Some(_) => Reply::status(304),
        None => Reply::ok(&json!({"formations": [1]}), "\"v1\""),
    });
    let dir = tempfile::tempdir().unwrap();
    let (api, _clock) = with_clock(&mock.base, dir.path());
    api.get_json(STAGE, false).unwrap();
    api.get_json(STAGE, false).unwrap();
    assert_eq!(mock.requests().len(), 1);
    api.forget_memo();
    let got = api.get_json(STAGE, false).unwrap();
    assert_eq!(got, Some(json!({"formations": [1]})));
    let seen = mock.requests();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].if_none_match.as_deref(), Some("\"v1\""));
}

#[test]
fn refresh_flag_bypasses_the_memo() {
    let mock = Mock::start(|_| Reply::ok(&json!({"formations": [1]}), "\"v1\""));
    let dir = tempfile::tempdir().unwrap();
    let (api, _clock) = with_clock(&mock.base, dir.path());
    api.get_json(STAGE, false).unwrap();
    api.get_json(STAGE, true).unwrap();
    assert_eq!(mock.requests().len(), 2);
}

#[test]
fn unreachable_answer_is_memoised_too() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, None);
    let (api, clock) = with_clock(&dead_base(), dir.path());
    assert_eq!(
        api.get_json(STAGE, false).unwrap(),
        Some(json!({"formations": [1]}))
    );
    std::fs::remove_file(json_file(dir.path())).unwrap();
    assert_eq!(
        api.get_json(STAGE, false).unwrap(),
        Some(json!({"formations": [1]}))
    );
    clock.advance(Duration::from_secs(31));
    assert_eq!(api.get_json(STAGE, false).unwrap(), None);
}

#[test]
fn cache_directory_with_non_ascii_characters_works() {
    let mock = Mock::start(|_| Reply::ok(&json!({"formations": [1]}), "\"v1\""));
    let dir = tempfile::tempdir().unwrap();
    let cache = dir
        .path()
        .join("Bộ nhớ đệm - コーヒー")
        .join("clash_of_critters_api");
    let got = api(&mock.base, &cache).get_json(STAGE, false).unwrap();
    assert_eq!(got, Some(json!({"formations": [1]})));
    assert_eq!(cache_json(&cache), json!({"formations": [1]}));
    let offline = api(&dead_base(), &cache).get_json(STAGE, false).unwrap();
    assert_eq!(offline, Some(json!({"formations": [1]})));
}

#[test]
fn cache_files_are_written_through_a_temp_file_and_renamed() {
    let mock = Mock::start(|_| Reply::ok(&json!({"formations": [1]}), "\"v1\""));
    let dir = tempfile::tempdir().unwrap();
    api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    let mut names: Vec<String> = std::fs::read_dir(dir.path().join("json"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["api__stages__15-50.json", "api__stages__15-50.json.etag"]
    );
}

#[test]
fn concurrent_writers_never_expose_a_partial_file() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("shared").join("file.json");
    let contents: Vec<Vec<u8>> = (0..4u8)
        .map(|n| {
            let mut v = vec![b'a' + n; 400_000];
            v.push(b'\n');
            v
        })
        .collect();
    write_atomic(&target, &contents[0]).unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let reader = {
        let (target, done, contents) = (target.clone(), done.clone(), contents.clone());
        std::thread::spawn(move || {
            let mut reads = 0;
            while !done.load(Ordering::SeqCst) {
                let data = read_file_retrying(&target).unwrap();
                assert!(
                    contents.contains(&data),
                    "partial file of {} bytes",
                    data.len()
                );
                reads += 1;
            }
            reads
        })
    };
    let writers: Vec<_> = (0..4)
        .map(|n| {
            let (target, data) = (target.clone(), contents[n].clone());
            std::thread::spawn(move || {
                for _ in 0..40 {
                    write_atomic(&target, &data).unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    done.store(true, Ordering::SeqCst);
    assert!(reader.join().unwrap() > 0);
    let left: Vec<_> = std::fs::read_dir(target.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 1);
}

#[test]
fn base_url_resolution_matches_python() {
    assert_eq!(DEFAULT_BASE_URL, "https://coc.lta90.site");
    assert_eq!(resolve_base_url(None, None), "https://coc.lta90.site");
    assert_eq!(
        resolve_base_url(None, Some("http://x:1/".into())),
        "http://x:1"
    );
    assert_eq!(
        resolve_base_url(Some("http://a/"), Some("http://b".into())),
        "http://a"
    );
    assert_eq!(
        resolve_base_url(Some(""), Some("".into())),
        DEFAULT_BASE_URL
    );
}

fn tatari_db_json() -> Value {
    json!({"tataris": [
        {"tatari_id": "water-3", "type": "Water", "evolutions": [
            {"stage": 1, "normal": {"id": "water-3-1", "image": "images/w31.png"},
             "glitter": {"id": "water-3-1g", "image": "images/w31g.png"}},
            {"stage": "2", "normal": {"id": "water-3-2", "image": "images/../evil.png"}},
        ]},
        {"tatari_id": "fire-1", "type": "FIRE", "evolutions": [
            {"stage": 1, "normal": {"id": "fire-1-1", "image": "images/f11.png"}},
        ]},
    ]})
}

#[test]
fn db_downloads_missing_sprites_once() {
    let mock = Mock::start(|seen| match seen.path.as_str() {
        "/api/tatari" => Reply::ok(&tatari_db_json(), "\"d1\""),
        "/images/f11.png" => Reply::raw(b"png-f11"),
        "/images/w31.png" => Reply::raw(b"png-w31"),
        _ => Reply::status(404),
    });
    let dir = tempfile::tempdir().unwrap();
    let api = api(&mock.base, dir.path());
    let db = api.db().unwrap();
    let root = api.db_root();
    assert_eq!(
        std::fs::read(root.join("images/f11.png")).unwrap(),
        b"png-f11"
    );
    assert!(!root.join("images/w31g.png").exists());
    assert!(!dir.path().join("tatari_db/evil.png").exists());
    assert_eq!(db.sprites_for_element("water").len(), 3);
    assert_eq!(db.sprites_for_element("fire").len(), 1);
    let sprite = db.get("water-3-1g").unwrap();
    assert!(sprite.glitter);
    assert_eq!(sprite.tier, 1);
    assert_eq!(sprite.tatari_id, "water-3");
    assert_eq!(sprite.image_path, root.join("images/w31g.png"));
    assert!(db.get("nope").is_none());
    let sprite_requests = |m: &Mock| {
        m.requests()
            .iter()
            .filter(|s| s.path.starts_with("/images/"))
            .count()
    };
    assert_eq!(sprite_requests(&mock), 3);
    api.db().unwrap();
    assert_eq!(sprite_requests(&mock), 3);
    let second = TatariApi::new(Some(&mock.base), dir.path());
    second.db().unwrap();
    assert_eq!(sprite_requests(&mock), 4);
}

#[test]
fn db_is_an_error_when_nothing_is_available() {
    let dir = tempfile::tempdir().unwrap();
    assert!(api(&dead_base(), dir.path()).db().is_err());
}

fn drip_server(pieces: Vec<(Vec<u8>, Duration)>, declared_length: usize) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut seen = Vec::new();
        let mut byte = [0u8; 1];
        while !seen.ends_with(b"\r\n\r\n") {
            if stream.read(&mut byte).unwrap_or(0) == 0 {
                return;
            }
            seen.push(byte[0]);
        }
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {declared_length}\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.flush();
        for (data, pause) in pieces {
            std::thread::sleep(pause);
            if stream.write_all(&data).is_err() || stream.flush().is_err() {
                return;
            }
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn idle_api(base: &str, cache: &Path, idle: Duration) -> TatariApi {
    TatariApi::with_idle_timeout(Some(base), cache, Arc::new(SystemClock), idle)
}

#[test]
fn slow_body_that_never_idles_past_the_timeout_downloads() {
    let body = br#"{"formations":[1]}"#;
    let pieces: Vec<(Vec<u8>, Duration)> = body
        .chunks(2)
        .map(|c| (c.to_vec(), Duration::from_millis(150)))
        .collect();
    let base = drip_server(pieces, body.len());
    let dir = tempfile::tempdir().unwrap();
    let started = std::time::Instant::now();
    let got = idle_api(&base, dir.path(), Duration::from_millis(400))
        .get_json(STAGE, false)
        .unwrap();
    assert!(started.elapsed() > Duration::from_millis(1200));
    assert_eq!(got, Some(json!({"formations": [1]})));
    assert_eq!(cache_json(dir.path()), json!({"formations": [1]}));
}

#[test]
fn body_stalling_longer_than_the_idle_timeout_is_an_error_using_cache() {
    let body = br#"{"formations":[2]}"#;
    let pieces = vec![
        (body[..6].to_vec(), Duration::from_millis(10)),
        (body[6..].to_vec(), Duration::from_millis(1500)),
    ];
    let base = drip_server(pieces, body.len());
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, None);
    let started = std::time::Instant::now();
    let got = idle_api(&base, dir.path(), Duration::from_millis(400))
        .get_json(STAGE, false)
        .unwrap();
    assert!(started.elapsed() < Duration::from_millis(1400));
    assert_eq!(got, Some(json!({"formations": [1]})));
    assert_eq!(cache_json(dir.path()), json!({"formations": [1]}));
}

#[test]
fn cache_without_etag_file_is_fetched_in_full() {
    let mock = Mock::start(|_| Reply::ok(&json!({"formations": [2]}), "\"v2\""));
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, None);
    assert!(!etag_file(dir.path()).exists());
    let got = api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    assert_eq!(got, Some(json!({"formations": [2]})));
    let seen = mock.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].if_none_match, None);
    assert_eq!(cache_json(dir.path()), json!({"formations": [2]}));
    assert_eq!(
        std::fs::read_to_string(etag_file(dir.path())).unwrap(),
        "\"v2\""
    );
}

#[cfg(windows)]
#[test]
fn cache_locked_while_being_replaced_is_still_read() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, None);
    let target = json_file(dir.path());
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&target)
        .unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(lock);
    });
    let got = api(&dead_base(), dir.path())
        .get_json(STAGE, false)
        .unwrap();
    release.join().unwrap();
    assert_eq!(got, Some(json!({"formations": [1]})));
}

#[test]
fn etag_is_read_before_the_json_so_a_pair_is_never_newer_in_the_etag() {
    let mock = Mock::start(|seen| match seen.if_none_match.as_deref() {
        Some("\"v1\"") => Reply::status(304),
        _ => Reply::ok(&json!({"wrong": true}), "\"v9\""),
    });
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), r#"{"formations":[1]}"#, Some("\"v1\""));
    api(&mock.base, dir.path()).get_json(STAGE, false).unwrap();
    assert_eq!(mock.requests()[0].if_none_match.as_deref(), Some("\"v1\""));
}
