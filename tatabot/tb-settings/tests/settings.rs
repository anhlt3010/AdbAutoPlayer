use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use tb_settings::{AdbSettings, CocSettings, ProfileSettings, ProfileStore, SettingsError};

fn repo_file(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

#[test]
fn defaults_match_python() {
    let s = CocSettings::default();
    assert_eq!(s.auto_battle.poll_interval_seconds, 2);
    assert_eq!(s.auto_battle.startup_wait_seconds, 30);
    assert_eq!(s.auto_battle.idle_limit_seconds, 300);
    assert_eq!(s.auto_battle.max_formation_attempts, 3);
    assert!(!s.auto_battle.keep_formation_after_win);
    assert_eq!(s.auto_battle.tray_settle_poll_seconds, 0.5);
    assert_eq!(s.auto_battle.card_teaching_wait_seconds, 180);
    assert_eq!(s.rally.poll_seconds, 2);
    assert_eq!(s.rally.rejoin_cooldown_seconds, 60);
    assert_eq!(s.rally.screen_timeout_seconds, 15);
    assert_eq!(s.rally.idle_limit_seconds, 300);
    assert_eq!(s.rally.max_scroll_steps, 8);
    assert_eq!(s.artifact_adventure.min_win_rate_percent, 10);
    assert_eq!(s.artifact_adventure.limited_advance_count, 100);
    assert_eq!(s.fishing_contest.tap_lead_seconds, 0.2);
    let a = AdbSettings::default();
    assert!(a.device.streaming);
    assert_eq!(a.device.streaming_fps, 30);
    assert_eq!(a.device.id, "127.0.0.1:5555");
}

#[test]
fn missing_keys_take_defaults() {
    let s = CocSettings::from_toml_str("[rally]\npoll_seconds = 5\n").unwrap();
    assert_eq!(s.rally.poll_seconds, 5);
    assert_eq!(s.rally.max_scroll_steps, 8);
    assert_eq!(s.auto_battle, CocSettings::default().auto_battle);
    assert_eq!(
        CocSettings::from_toml_str("").unwrap(),
        CocSettings::default()
    );
}

#[test]
fn unknown_keys_are_ignored_like_pydantic_extra_ignore() {
    let s = CocSettings::from_toml_str(
        "[rally]\npoll_seconds = 5\nfuture_key = 1\n[brand_new_section]\nx = 2\n",
    )
    .unwrap();
    assert_eq!(s.rally.poll_seconds, 5);
}

#[test]
fn out_of_range_is_rejected_with_field_name() {
    let e = CocSettings::from_toml_str("[rally]\npoll_seconds = 61\n").unwrap_err();
    assert!(e.to_string().contains("rally.poll_seconds"), "{e}");
    let e = CocSettings::from_toml_str("[auto_battle]\npoll_interval_seconds = 0\n").unwrap_err();
    assert!(
        e.to_string().contains("auto_battle.poll_interval_seconds"),
        "{e}"
    );
    let e = CocSettings::from_toml_str("[fishing_contest]\ntap_lead_seconds = 0.6\n").unwrap_err();
    assert!(
        e.to_string().contains("fishing_contest.tap_lead_seconds"),
        "{e}"
    );
    let e = AdbSettings::from_toml_str("[device]\nstreaming_fps = 61\n").unwrap_err();
    assert!(e.to_string().contains("device.streaming_fps"), "{e}");
    // boundaries are inclusive
    assert!(CocSettings::from_toml_str("[rally]\npoll_seconds = 60\n").is_ok());
    assert!(CocSettings::from_toml_str("[rally]\npoll_seconds = 1\n").is_ok());
}

fn resolve<'a>(root: &'a Value, node: &'a Value) -> &'a Value {
    match node.get("$ref").and_then(Value::as_str) {
        Some(r) => {
            let name = r.rsplit('/').next().unwrap();
            &root["$defs"][name]
        }
        None => node,
    }
}

/// Leaf properties as (dotted path, leaf node, group node).
fn leaves(schema: &Value) -> Vec<(String, Value, Value)> {
    let mut out = Vec::new();
    for (group, gnode) in schema["properties"].as_object().unwrap() {
        let gdef = resolve(schema, gnode);
        for (field, fnode) in gdef["properties"].as_object().unwrap() {
            out.push((format!("{group}.{field}"), fnode.clone(), gnode.clone()));
        }
    }
    out
}

#[test]
fn schema_carries_min_max_and_titles() {
    let dir = tempfile::tempdir().unwrap();
    let schema = ProfileStore::new(dir.path()).schema();
    let all = leaves(&schema);
    let (_, poll, _) = all
        .iter()
        .find(|(p, _, _)| p == "rally.poll_seconds")
        .unwrap();
    assert_eq!(poll["minimum"].as_f64(), Some(1.0));
    assert_eq!(poll["maximum"].as_f64(), Some(60.0));
    assert_eq!(poll["title"], "Poll Interval (seconds)");
    assert_eq!(poll["default"].as_f64(), Some(2.0));
    assert_eq!(
        schema["properties"]["auto_battle"]["title"],
        "Tự Động Chiến Đấu"
    );
}

#[test]
fn schema_parity_with_python() {
    let py: Value = serde_json::from_str(
        &fs::read_to_string(repo_file(
            "tatabot/tb-settings/tests/data/coc_schema_python.json",
        ))
        .unwrap(),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let rs = ProfileStore::new(dir.path()).schema();
    let py_leaves = leaves(&py);
    let rs_leaves = leaves(&rs);
    let paths = |l: &Vec<(String, Value, Value)>| {
        let mut p: Vec<_> = l.iter().map(|x| x.0.clone()).collect();
        p.sort();
        p
    };
    assert_eq!(paths(&py_leaves), paths(&rs_leaves));
    for (path, pnode, pgroup) in &py_leaves {
        let (_, rnode, rgroup) = rs_leaves.iter().find(|x| &x.0 == path).unwrap();
        for key in ["title", "description", "default", "minimum", "maximum"] {
            let (a, b) = (pnode.get(key), rnode.get(key));
            match (a.and_then(Value::as_f64), b.and_then(Value::as_f64)) {
                (Some(x), Some(y)) => assert_eq!(x, y, "{path}.{key}"),
                _ => assert_eq!(a, b, "{path}.{key}"),
            }
        }
        assert_eq!(
            pgroup.get("title"),
            rgroup.get("title"),
            "{path} group title"
        );
    }
}

#[test]
fn profiles_are_isolated_on_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProfileStore::new(tmp.path().join("Tên Người Dùng"));
    let mut p0 = store.load(0).unwrap();
    let mut p1 = store.load(1).unwrap();
    assert_eq!(p0, p1);
    p0.coc.rally.poll_seconds = 7;
    p1.coc.rally.poll_seconds = 9;
    p1.adb.device.streaming = false;
    store.save(0, &p0).unwrap();
    store.save(1, &p1).unwrap();
    assert_eq!(store.load(0).unwrap().coc.rally.poll_seconds, 7);
    assert_eq!(store.load(1).unwrap().coc.rally.poll_seconds, 9);
    assert!(store.load(0).unwrap().adb.device.streaming);
    assert!(!store.load(1).unwrap().adb.device.streaming);
    assert!(tmp
        .path()
        .join("Tên Người Dùng/0/ClashOfCritters.toml")
        .exists());
    assert!(tmp.path().join("Tên Người Dùng/1/ADB.toml").exists());
}

#[test]
fn load_seeds_missing_files_and_never_overwrites() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProfileStore::new(tmp.path());
    let dir = tmp.path().join("0");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("ClashOfCritters.toml"),
        "[rally]\npoll_seconds = 11\n",
    )
    .unwrap();
    let p = store.load(0).unwrap();
    assert_eq!(p.coc.rally.poll_seconds, 11);
    assert!(dir.join("ADB.toml").exists(), "missing ADB.toml is seeded");
    assert_eq!(
        fs::read_to_string(dir.join("ClashOfCritters.toml")).unwrap(),
        "[rally]\npoll_seconds = 11\n"
    );
}

#[test]
fn real_python_default_files_load() {
    let coc = fs::read_to_string(repo_file("src-tauri/settings/ClashOfCritters.toml")).unwrap();
    let s = CocSettings::from_toml_str(&coc).unwrap();
    assert_eq!(s.rally.max_scroll_steps, 8);
    assert_eq!(s.artifact_adventure.min_win_rate_percent, 40);
    let adb = fs::read_to_string(repo_file("src-tauri/settings/ADB.toml")).unwrap();
    let a = AdbSettings::from_toml_str(&adb).unwrap();
    assert!(a.device.streaming);
    assert_eq!(a.advanced.adb_port, 5037);
    assert!(a.advanced.auto_resolve_device, "absent key takes default");
}

#[test]
fn old_style_profile_file_with_subset_of_keys_loads() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("2");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("ClashOfCritters.toml"),
        "[auto_battle]\npoll_interval_seconds = 3\nmax_formation_attempts = 5\n\n[fishing_contest]\ntap_lead_seconds = 0.15\n",
    )
    .unwrap();
    fs::write(
        dir.join("ADB.toml"),
        "[device]\nid = \"127.0.0.1:7555\"\nstreaming = false\n",
    )
    .unwrap();
    let p: ProfileSettings = ProfileStore::new(tmp.path()).load(2).unwrap();
    assert_eq!(p.coc.auto_battle.poll_interval_seconds, 3);
    assert_eq!(p.coc.auto_battle.max_formation_attempts, 5);
    assert_eq!(p.coc.auto_battle.idle_limit_seconds, 300);
    assert_eq!(p.coc.fishing_contest.tap_lead_seconds, 0.15);
    assert_eq!(p.adb.device.id, "127.0.0.1:7555");
    assert!(!p.adb.device.streaming);
    assert_eq!(p.adb.device.streaming_fps, 30);
}

fn coc_err(text: &str) -> String {
    CocSettings::from_toml_str(text).unwrap_err().to_string()
}

fn parse_field(text: &str) -> Option<String> {
    match CocSettings::from_toml_str(text).unwrap_err() {
        SettingsError::Parse { field, .. } => field,
        other => panic!("expected Parse error, got {other}"),
    }
}

#[test]
fn string_for_int_field_is_a_parse_error_naming_the_field() {
    let text = "[rally]\npoll_seconds = \"x\"\n";
    assert_eq!(parse_field(text).as_deref(), Some("rally.poll_seconds"));
    assert!(coc_err(text).contains("rally.poll_seconds"));
    assert!(coc_err(text).contains("expected u32"));
}

#[test]
fn float_for_int_field_is_rejected_unlike_pydantic_lax_mode() {
    // Pydantic lax mode accepts 2.0 for an int field; serde does not. The app
    // writes integers for these fields, so the difference is documented here.
    for v in ["2.5", "2.0"] {
        let text = format!("[rally]\npoll_seconds = {v}\n");
        assert_eq!(parse_field(&text).as_deref(), Some("rally.poll_seconds"));
    }
}

#[test]
fn negative_for_unsigned_field_is_rejected_naming_the_field() {
    let text = "[auto_battle]\nidle_limit_seconds = -1\n";
    assert_eq!(
        parse_field(text).as_deref(),
        Some("auto_battle.idle_limit_seconds")
    );
}

#[test]
fn wrong_type_in_adb_file_names_the_field() {
    let e = AdbSettings::from_toml_str("[device]\nstreaming = \"yes\"\n").unwrap_err();
    assert!(e.to_string().contains("device.streaming"), "{e}");
}

#[test]
fn malformed_toml_is_a_parse_error_not_defaults() {
    for text in [
        "[rally\npoll_seconds = 2\n",
        "[rally]\npoll_seconds = \n",
        "= = =",
    ] {
        assert!(
            matches!(
                CocSettings::from_toml_str(text),
                Err(SettingsError::Parse { .. })
            ),
            "{text:?}"
        );
    }
    // a syntax error on a line without a key names no field
    assert_eq!(parse_field("[rally\npoll_seconds = 2\n"), None);
}

#[test]
fn every_int_field_is_rejected_just_outside_and_accepted_at_its_bounds() {
    // (section, key, min, max)
    let ints = [
        ("auto_battle", "poll_interval_seconds", 1, 60),
        ("auto_battle", "startup_wait_seconds", 5, 300),
        ("auto_battle", "idle_limit_seconds", 30, 900),
        ("auto_battle", "max_formation_attempts", 1, 20),
        ("auto_battle", "card_teaching_wait_seconds", 10, 3600),
        ("artifact_adventure", "min_win_rate_percent", 0, 100),
        ("artifact_adventure", "limited_advance_count", 1, 1000),
        ("rally", "poll_seconds", 1, 60),
        ("rally", "rejoin_cooldown_seconds", 0, 3600),
        ("rally", "screen_timeout_seconds", 5, 120),
        ("rally", "idle_limit_seconds", 30, 900),
        ("rally", "max_scroll_steps", 0, 30),
    ];
    for (sec, key, min, max) in ints {
        let toml = |v: i64| format!("[{sec}]\n{key} = {v}\n");
        assert!(
            CocSettings::from_toml_str(&toml(min)).is_ok(),
            "{sec}.{key} min"
        );
        assert!(
            CocSettings::from_toml_str(&toml(max)).is_ok(),
            "{sec}.{key} max"
        );
        for bad in [min - 1, max + 1] {
            let err = CocSettings::from_toml_str(&toml(bad)).unwrap_err();
            // below zero an unsigned field fails at parse; both name the field
            assert!(
                err.to_string().contains(&format!("{sec}.{key}")),
                "{sec}.{key} = {bad}: {err}"
            );
        }
    }
}

#[test]
fn float_fields_bounds_and_just_outside() {
    let floats = [
        ("auto_battle", "tray_settle_poll_seconds", 0.1, 5.0),
        ("fishing_contest", "tap_lead_seconds", 0.0, 0.5),
    ];
    for (sec, key, min, max) in floats {
        let toml = |v: f64| format!("[{sec}]\n{key} = {v:?}\n");
        assert!(
            CocSettings::from_toml_str(&toml(min)).is_ok(),
            "{sec}.{key} min"
        );
        assert!(
            CocSettings::from_toml_str(&toml(max)).is_ok(),
            "{sec}.{key} max"
        );
        for bad in [min - 0.01, max + 0.01] {
            let e = CocSettings::from_toml_str(&toml(bad))
                .unwrap_err()
                .to_string();
            assert!(e.contains(&format!("{sec}.{key}")), "{e}");
        }
    }
}

#[test]
fn adb_signed_and_port_bounds() {
    let cases = [
        ("device", "vertical_offset", -500, 500),
        ("device", "streaming_fps", 1, 60),
        ("advanced", "adb_port", 1024, 65535),
    ];
    for (sec, key, min, max) in cases {
        let toml = |v: i64| format!("[{sec}]\n{key} = {v}\n");
        assert!(AdbSettings::from_toml_str(&toml(min)).is_ok(), "{key} min");
        assert!(AdbSettings::from_toml_str(&toml(max)).is_ok(), "{key} max");
        for bad in [min - 1, max + 1] {
            let msg = AdbSettings::from_toml_str(&toml(bad))
                .unwrap_err()
                .to_string();
            assert!(msg.contains(&format!("{sec}.{key}")), "{msg}");
        }
    }
}

#[test]
fn save_rejects_invalid_settings_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProfileStore::new(tmp.path());
    let mut p = store.load(0).unwrap();
    let coc_path = tmp.path().join("0/ClashOfCritters.toml");
    let before = fs::read_to_string(&coc_path).unwrap();
    p.coc.rally.poll_seconds = 61;
    let e = store.save(0, &p).unwrap_err().to_string();
    assert!(e.contains("rally.poll_seconds"), "{e}");
    assert_eq!(fs::read_to_string(&coc_path).unwrap(), before);
    assert_eq!(fs::read_dir(tmp.path().join("0")).unwrap().count(), 2);

    // invalid ADB settings are rejected before the (valid) CoC file is touched
    let mut q = store.load(0).unwrap();
    q.coc.rally.poll_seconds = 9;
    q.adb.device.streaming_fps = 0;
    let e = store.save(0, &q).unwrap_err().to_string();
    assert!(e.contains("device.streaming_fps"), "{e}");
    assert_eq!(fs::read_to_string(&coc_path).unwrap(), before);

    // a profile that was never loaded gets no directory
    assert!(store.save(5, &p).is_err());
    assert!(!tmp.path().join("5").exists());
}

#[test]
fn floats_and_strings_round_trip_through_save_and_load() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProfileStore::new(tmp.path());
    let mut p = store.load(0).unwrap();
    p.coc.auto_battle.tray_settle_poll_seconds = 0.1;
    p.coc.fishing_contest.tap_lead_seconds = 0.15;
    p.coc.auto_battle.keep_formation_after_win = true;
    p.adb.device.vertical_offset = -123;
    p.adb.device.id = "127.0.0.1:7555".into();
    p.adb.wireless_debugging.pairing_code = "123456".into();
    store.save(0, &p).unwrap();
    assert_eq!(store.load(0).unwrap(), p);
    // and the extreme float bounds
    p.coc.auto_battle.tray_settle_poll_seconds = 5.0;
    p.coc.fishing_contest.tap_lead_seconds = 0.0;
    store.save(0, &p).unwrap();
    assert_eq!(store.load(0).unwrap(), p);
}
