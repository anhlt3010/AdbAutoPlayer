mod support;

use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tb_bot::quick_formation::gameinfo::{
    parse_apk_version, parse_resource_version, GameVersion, VERIFIED_VERSIONS,
};
use tb_bot::quick_formation::luabc;
use tb_bot::quick_formation::luastate::Proto;
use tb_bot::quick_formation::luastate::{
    closure_proto, code, exported_address, find_function, locate_lua_state, proto_at, table, Const,
    LuaState,
};
use tb_bot::quick_formation::mapping::{build_rank_mapping, TatariMap};
use tb_bot::quick_formation::memory::DeviceMemory;
use tb_bot::quick_formation::patcher::{
    build_code, find_donors, find_host, looks_patched, make_plan, max_code_size, Plan, AUTO_LINEUP,
    MODULE,
};
use tb_bot::quick_formation::{
    cell_for, cell_for_layout, FallbackNotices, Fault, QuickDeployError, QuickDeployer,
    QuickLayout, RootShell, PACKAGE,
};
use tb_bot::{Layout, Unit, BATTLE_LAYOUT, DOJO_LAYOUT};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

use support::golden_dir;

const MAX_CODE: usize = 87;

fn host_json(proto: &Proto) -> Value {
    json!({
        "address": proto.address,
        "code_address": proto.code_address,
        "code_size": proto.code_size,
    })
}

fn plan_json(plan: &Plan) -> Value {
    let mut out = vec![plan.k_clear, plan.k_pets, plan.slot_tid, plan.slot_add];
    if plan.hosted() {
        out.extend([plan.host_code as i64, plan.host_size]);
    }
    json!(out)
}

fn host_plan_and_donors(
    mem: &mut DeviceMemory<'_>,
    module: &tb_bot::quick_formation::luastate::LuaTable,
    proto: &Proto,
) -> (Option<Value>, Value, Value) {
    let mut host = None;
    let mut host_value = None;
    if proto.code_size < max_code_size() as i64 {
        host = find_host(mem, module, proto).unwrap();
        host_value = Some(host.as_ref().map_or(Value::Null, host_json));
    }
    let plan = match make_plan(proto, host.as_ref()) {
        Ok(plan) => plan_json(&plan),
        Err(error) => error_json(&error),
    };
    let donors = match find_donors(mem, module) {
        Ok(donors) => {
            let mut map = serde_json::Map::new();
            for (name, tvalue) in donors {
                map.insert(name, json!(hex(&tvalue)));
            }
            Value::Object(map)
        }
        Err(fault) => fault_json(&fault),
    };
    (host_value, plan, donors)
}

const PVP_LAYOUT: Layout = Layout {
    max_deployed: 7,
    ..BATTLE_LAYOUT
};

fn golden() -> &'static Value {
    static CACHE: OnceLock<Value> = OnceLock::new();
    CACHE.get_or_init(|| {
        let text = std::fs::read_to_string(golden_dir().join("quick_formation.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    })
}

fn base() -> u64 {
    golden()["base"].as_u64().unwrap()
}

fn image(path: &str) -> Vec<u8> {
    std::fs::read(golden_dir().join(path)).unwrap()
}

fn variant_of(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn b64decode(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0;
    for byte in text.bytes() {
        if byte == b'=' {
            break;
        }
        let value = ALPHABET.iter().position(|&c| c == byte).unwrap() as u32;
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

fn hex(data: &[u8]) -> String {
    data.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

struct FakeGame {
    memory: RefCell<Vec<u8>>,
    pid: RefCell<String>,
    su_ok: Vec<String>,
    su_denied: String,
    dumpsys: String,
    listing: String,
    writable: bool,
    readable: bool,
    garbage_reads: bool,
    maps_answers: RefCell<Vec<String>>,
    commands: RefCell<Vec<String>>,
}

impl FakeGame {
    fn new(memory: Vec<u8>, fake: &Value) -> Self {
        let text = |key: &str, default: &str| {
            fake.get(key)
                .and_then(Value::as_str)
                .unwrap_or(default)
                .to_string()
        };
        let flag = |key: &str| fake.get(key).and_then(Value::as_bool).unwrap_or(true);
        let su_ok = match fake.get("su_ok") {
            Some(Value::Array(list)) => list
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect(),
            _ => vec!["su -c".to_string()],
        };
        Self {
            memory: RefCell::new(memory),
            pid: RefCell::new(text("pid", golden()["pid"].as_str().unwrap())),
            su_ok,
            su_denied: text("su_denied", golden()["su_denied_default"].as_str().unwrap()),
            dumpsys: text("dumpsys", ""),
            listing: text("listing", ""),
            writable: flag("writable"),
            readable: flag("readable"),
            garbage_reads: false,
            maps_answers: RefCell::new(Vec::new()),
            commands: RefCell::new(Vec::new()),
        }
    }

    fn answer(&self, command: &str) -> String {
        if command.starts_with("pidof ") {
            let pid = self.pid.borrow();
            return if pid.is_empty() {
                String::new()
            } else {
                format!("{pid}\n")
            };
        }
        for form in ["su -c", "su 0 sh -c", "su root -c"] {
            let prefix = format!("{form} \"");
            if let Some(rest) = command.strip_prefix(&prefix) {
                if let Some(inner) = rest.strip_suffix('"') {
                    if !self.su_ok.iter().any(|ok| ok == form) {
                        return self.su_denied.clone();
                    }
                    return self.root(inner);
                }
            }
        }
        "/system/bin/sh: unknown command\n".to_string()
    }

    fn root(&self, inner: &str) -> String {
        let base = base() as usize;
        if let Some(pid) = inner
            .strip_prefix("cat /proc/")
            .and_then(|r| r.strip_suffix("/maps"))
        {
            if !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()) {
                let mut queued = self.maps_answers.borrow_mut();
                if !queued.is_empty() {
                    return queued.remove(0);
                }
                return format!("{}\n", golden()["maps"].as_str().unwrap());
            }
        }
        if inner == format!("dumpsys package {PACKAGE} | grep versionName") {
            return self.dumpsys.clone();
        }
        if inner == format!("ls /data/data/{PACKAGE}/files") {
            return self.listing.clone();
        }
        if inner.contains("base64 -d") {
            let tokens: Vec<&str> = inner.split_whitespace().collect();
            assert_eq!(tokens[0], "echo");
            assert_eq!(tokens[2], "|");
            let data = b64decode(tokens[1]);
            let seek: usize = tokens
                .iter()
                .find_map(|t| t.strip_prefix("seek="))
                .unwrap()
                .parse()
                .unwrap();
            let mut memory = self.memory.borrow_mut();
            let start = (seek * 4).checked_sub(base);
            if let Some(start) = start {
                if self.writable && start + data.len() <= memory.len() {
                    memory[start..start + data.len()].copy_from_slice(&data);
                }
            }
            return String::new();
        }
        if let Some(rest) = inner.strip_prefix("echo @") {
            let mut parts = Vec::new();
            let full = format!("echo @{rest}");
            let mut remaining = full.as_str();
            while let Some(at) = remaining[1..].find("; echo @") {
                parts.push(remaining[..at + 1].to_string());
                remaining = &remaining[at + 3..];
            }
            parts.push(remaining.to_string());
            let memory = self.memory.borrow();
            let mut out = Vec::new();
            for part in parts {
                let marker: String = part["echo @".len()..]
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                let number = |key: &str| -> usize {
                    let at = part.find(key).unwrap() + key.len();
                    part[at..]
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect::<String>()
                        .parse()
                        .unwrap()
                };
                let skip = number("skip=");
                let count = number("count=");
                out.push(format!("@{marker}"));
                let Some(start) = (skip * 4096).checked_sub(base) else {
                    continue;
                };
                if !self.readable {
                    continue;
                }
                let end = (start + count * 4096).min(memory.len());
                let chunk = if start < memory.len() {
                    &memory[start..end]
                } else {
                    &[][..]
                };
                for line in chunk.chunks(16) {
                    let mut text = String::new();
                    for byte in line {
                        let _ = write!(text, " {byte:02x}");
                    }
                    if self.garbage_reads {
                        text.push_str(" zz");
                    }
                    out.push(text);
                }
            }
            return out.join("\n") + "\n";
        }
        String::new()
    }
}

impl RootShell for FakeGame {
    fn shell(&self, cmd: &str) -> tb_core::Result<Vec<u8>> {
        self.commands.borrow_mut().push(cmd.to_string());
        Ok(self.answer(cmd).into_bytes())
    }
}

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<(String, String)>>>);

struct MessageVisitor(String);

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.0 = value.to_string();
        }
    }
}

impl Subscriber for Logs {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut visitor = MessageVisitor(String::new());
        event.record(&mut visitor);
        let level = match *event.metadata().level() {
            Level::ERROR => "ERROR",
            Level::WARN => "WARNING",
            Level::INFO => "INFO",
            _ => "DEBUG",
        };
        self.0
            .lock()
            .unwrap()
            .push((level.to_string(), normalize(&visitor.0)));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn replace_number_run(text: &str, before: &str, after: &str, replacement: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(before) {
        let tail = &rest[at + before.len()..];
        let digits = tail
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(tail.len());
        if digits > 0 && tail[digits..].starts_with(after) {
            out.push_str(&rest[..at]);
            out.push_str(replacement);
            rest = &tail[digits + after.len()..];
        } else {
            out.push_str(&rest[..at + before.len()]);
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

fn normalize(message: &str) -> String {
    let once = replace_number_run(message, "(", " giây)", "(N giây)");
    replace_number_run(&once, " in ", " s,", " in N s,")
}

fn with_logs<T>(f: impl FnOnce() -> T) -> (T, Vec<(String, String)>) {
    let logs = Logs::default();
    let result = tracing::subscriber::with_default(logs.clone(), f);
    let records = logs.0.lock().unwrap().clone();
    (result, records)
}

fn logs_json(records: &[(String, String)]) -> Value {
    Value::Array(
        records
            .iter()
            .map(|(level, message)| json!([level, message]))
            .collect(),
    )
}

fn unit(value: &Value) -> Unit {
    Unit {
        row: value["row"].as_u64().unwrap() as u32,
        col: value["col"].as_u64().unwrap() as u32,
        tatari_id: value["tatari_id"].as_str().unwrap().to_string(),
        evolution_id: String::new(),
        tier: 0,
        glitter: false,
        name: String::new(),
    }
}

fn layout_named(name: &str) -> &'static Layout {
    match name {
        "battle" => &BATTLE_LAYOUT,
        "dojo" => &DOJO_LAYOUT,
        _ => &PVP_LAYOUT,
    }
}

fn error_json(error: &QuickDeployError) -> Value {
    json!({"class": error.python_class(), "message": error.to_string()})
}

fn writes_of(commands: &[String]) -> Value {
    Value::Array(
        commands
            .iter()
            .filter(|c| c.contains("| base64 -d"))
            .map(|c| {
                let tokens: Vec<&str> = c.split_whitespace().collect();
                let seek: u64 = tokens
                    .iter()
                    .find_map(|t| t.strip_prefix("seek="))
                    .unwrap()
                    .parse()
                    .unwrap();
                let echo = tokens.iter().position(|t| t.ends_with("echo")).unwrap();
                json!({"addr": seek * 4, "hex": hex(&b64decode(tokens[echo + 1]))})
            })
            .collect(),
    )
}

fn diff_of(before: &[u8], after: &[u8]) -> Value {
    let mut out = Vec::new();
    let mut i = 0;
    while i < before.len() {
        if before[i] == after[i] {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < before.len() && before[j] != after[j] {
            j += 1;
        }
        out.push(json!({"addr": base() + i as u64, "hex": hex(&after[i..j])}));
        i = j;
    }
    Value::Array(out)
}

struct StepRun {
    outcome: Value,
    error: Value,
    commands: Vec<String>,
    logs: Vec<(String, String)>,
    installed: Value,
    state: Option<Value>,
}

struct ScenarioRun {
    steps: Vec<StepRun>,
    final_diff: Value,
}

fn run_scenario(case: &Value) -> ScenarioRun {
    let image_path = case["image"].as_str().unwrap();
    let original = image(image_path);
    let info = &golden()["images"][variant_of(image_path)];
    let game = FakeGame::new(original.clone(), &case["fake"]);
    let steps = case["steps"].as_array().unwrap();
    let use_state = steps.iter().any(|s| s["new_deployer"].as_bool().unwrap());
    let state_dir = tempfile::tempdir().unwrap();
    let mut deployer: Option<QuickDeployer<'_>> = None;
    let mut runs = Vec::new();
    for step in steps {
        *game.pid.borrow_mut() = step["pid"].as_str().unwrap().to_string();
        let new_deployer = step["new_deployer"].as_bool().unwrap();
        if deployer.is_none() || new_deployer {
            let mapping = TatariMap::with_override_file(state_dir.path().join("none.json"));
            let mut built = QuickDeployer::new(&game)
                .with_mapping(mapping)
                .with_settle(Duration::ZERO);
            if use_state {
                built = built.with_state_dir(state_dir.path());
            }
            deployer = Some(built);
        }
        let active = deployer.as_mut().unwrap();
        let installed: Rc<RefCell<Option<Value>>> = Rc::new(RefCell::new(None));
        let snapshot = installed.clone();
        let code_at = (info["auto_code"].as_u64().unwrap() - base()) as usize;
        let code_len = info["auto_code_size"].as_u64().unwrap() as usize * 4;
        let k_at = (info["auto_k"].as_u64().unwrap() - base()) as usize;
        let k_len = info["auto_k_size"].as_u64().unwrap() as usize * 16;
        let proto_at_image = info
            .get("auto_proto")
            .and_then(Value::as_u64)
            .map(|p| (p - base()) as usize);
        let mut press = || -> tb_core::Result<()> {
            let memory = game.memory.borrow();
            snapshot.borrow_mut().get_or_insert_with(|| {
                let mut taken = json!({
                    "code": hex(&memory[code_at..code_at + code_len]),
                    "k": hex(&memory[k_at..k_at + k_len]),
                });
                if let Some(proto) = proto_at_image {
                    let header = &memory[proto..proto + 128];
                    let pointer = u64::from_le_bytes(header[64..72].try_into().unwrap());
                    let running = (pointer - base()) as usize;
                    taken["proto"] = json!(hex(header));
                    taken["running"] = json!(hex(&memory[running..running + MAX_CODE * 4]));
                }
                taken
            });
            Ok(())
        };
        let counter_value = step["counter"].clone();
        let mut counter =
            || -> tb_core::Result<Option<u32>> { Ok(counter_value.as_u64().map(|n| n as u32)) };
        let units: Vec<Unit> = step["units"].as_array().unwrap().iter().map(unit).collect();
        let layout = layout_named(step["layout"].as_str().unwrap());
        let start = game.commands.borrow().len();
        let (result, logs) = with_logs(|| {
            if counter_value.as_str() == Some("absent") {
                active.deploy_with(&units, layout, &mut press, None)
            } else {
                active.deploy_with(&units, layout, &mut press, Some(&mut counter))
            }
        });
        let commands = game.commands.borrow()[start..].to_vec();
        let (outcome, error) = match result {
            Ok(outcome) => (
                json!({
                    "count": outcome.count,
                    "needed": outcome.needed,
                    "verified": outcome.verified,
                    "complete": outcome.complete(),
                }),
                Value::Null,
            ),
            Err(error) => (Value::Null, error_json(&error)),
        };
        let state = use_state.then(|| {
            let file = state_dir.path().join("quick_formation_state.json");
            if file.exists() {
                serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
            } else {
                Value::Null
            }
        });
        let installed_value = installed.borrow().clone().unwrap_or(Value::Null);
        runs.push(StepRun {
            outcome,
            error,
            commands,
            logs,
            installed: installed_value,
            state,
        });
    }
    let final_diff = diff_of(&original, &game.memory.borrow());
    ScenarioRun {
        steps: runs,
        final_diff,
    }
}

fn all_scenarios() -> impl Iterator<Item = &'static Value> {
    golden()["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .chain(golden()["hosted_scenarios"].as_array().unwrap())
}

fn scenario(id: &str) -> &'static Value {
    all_scenarios()
        .find(|case| case["id"] == id)
        .unwrap_or_else(|| panic!("no scenario {id}"))
}

fn assert_error_matches(expected: &Value, actual: &Value, context: &str) {
    if expected["class"] == "UnsupportedLayout" {
        assert_eq!(actual["class"], expected["class"], "{context}");
    } else {
        assert_eq!(actual, expected, "{context}");
    }
}

fn assert_scenario(id: &str) -> ScenarioRun {
    let case = scenario(id);
    let run = run_scenario(case);
    for (i, (expected, actual)) in case["steps"]
        .as_array()
        .unwrap()
        .iter()
        .zip(&run.steps)
        .enumerate()
    {
        let context = format!("{id} step {i}");
        let expected_commands: Vec<String> = expected["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_string())
            .collect();
        assert_eq!(actual.commands, expected_commands, "{context} commands");
        assert_eq!(actual.outcome, expected["outcome"], "{context} outcome");
        assert_error_matches(&expected["error"], &actual.error, &context);
        assert_eq!(logs_json(&actual.logs), expected["logs"], "{context} logs");
        assert_eq!(
            writes_of(&actual.commands),
            expected["writes"],
            "{context} writes"
        );
        assert_eq!(
            actual.installed, expected["installed"],
            "{context} installed"
        );
        if let Some(state) = &actual.state {
            assert_eq!(state, &expected["state"], "{context} state");
        }
    }
    assert_eq!(run.steps.len(), case["steps"].as_array().unwrap().len());
    assert_eq!(run.final_diff, case["final_diff"], "{id} final image");
    run
}

fn structure(id: &str) -> &'static Value {
    golden()["structures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == id)
        .unwrap()
}

fn fault_json(fault: &Fault) -> Value {
    match fault {
        Fault::Quick(error) => error_json(error),
        other => json!({"class": "unexpected", "message": format!("{other:?}")}),
    }
}

fn consts_json(consts: &[Const]) -> Value {
    Value::Array(consts.iter().map(Const::to_json).collect())
}

#[test]
fn parses_saved_bytecode_like_python() {
    for case in golden()["structures"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let game = FakeGame::new(image(case["image"].as_str().unwrap()), &json!({}));
        let mut mem = DeviceMemory::new(&game, PACKAGE, "su -c");
        mem.attach().unwrap();
        let module_base = mem.module_base("libigame.so").unwrap();
        assert_eq!(json!(module_base), case["module_base"], "{id}");
        let export = exported_address(&mut mem, module_base, "igame_getLuaState").unwrap();
        assert_eq!(json!(export), case["export"], "{id}");
        assert_eq!(
            json!(locate_lua_state(&mut mem).unwrap()),
            case["lua_state"]
        );
        let lua = match LuaState::new(&mut mem) {
            Ok(lua) => lua,
            Err(fault) => {
                assert_eq!(fault_json(&fault), case["error"], "{id}");
                continue;
            }
        };
        assert!(case.get("error").is_none(), "{id}");
        assert_eq!(json!(lua.globals_addr), case["globals"], "{id}");
        let globals = table(&mut mem, lua.globals_addr, false).unwrap();
        assert_eq!(globals.to_json(), case["globals_table"], "{id}");
        let module = lua.module(&mut mem, MODULE).unwrap();
        assert_eq!(module.to_json(), case["module"], "{id}");
        if let Some(expected) = case.get("auto_lineup") {
            let function = find_function(&mut mem, &module, AUTO_LINEUP)
                .unwrap()
                .unwrap();
            let proto = closure_proto(&mut mem, function.address().unwrap()).unwrap();
            assert_eq!(json!(proto.address), expected["address"], "{id}");
            assert_eq!(json!(proto.code_address), expected["code_address"]);
            assert_eq!(json!(proto.code_size), expected["code_size"]);
            assert_eq!(json!(proto.k_address), expected["k_address"]);
            assert_eq!(json!(proto.k_size), expected["k_size"]);
            assert_eq!(consts_json(&proto.consts), expected["consts"], "{id}");
            assert_eq!(json!(proto.max_stack), expected["max_stack"], "{id}");
            let words = code(&mut mem, &proto).unwrap();
            assert_eq!(json!(words), expected["code"], "{id}");
            let wide: Vec<u64> = words.iter().map(|&w| u64::from(w)).collect();
            assert_eq!(
                json!(luabc::disassemble(&wide, &proto.consts)),
                expected["disassembly"],
                "{id}"
            );
            assert_eq!(json!(looks_patched(&words)), case["looks_patched"]);
            let again = proto_at(&mut mem, proto.address).unwrap();
            assert_eq!(again, proto);
            let (host, plan, donors) = host_plan_and_donors(&mut mem, &module, &proto);
            assert_eq!(host.as_ref(), case.get("host"), "{id} host");
            assert_eq!(plan, case["plan"], "{id} plan");
            assert_eq!(donors, case["donors"], "{id} donors");
        }
        assert_eq!(
            json!(game.commands.borrow().len()),
            case["commands"],
            "{id} commands"
        );
    }
}

#[test]
fn finds_autolineup_by_name_through_parent_classes() {
    for id in [
        "v052",
        "v051",
        "no_autolineup",
        "missing_const",
        "no_donor",
        "v053",
        "v053_donor_host",
        "v053_busy_only",
        "v053_no_host",
    ] {
        let case = structure(id);
        let game = FakeGame::new(image(case["image"].as_str().unwrap()), &json!({}));
        let mut mem = DeviceMemory::new(&game, PACKAGE, "su -c");
        mem.attach().unwrap();
        let lua = LuaState::new(&mut mem).unwrap();
        let module = lua.module(&mut mem, MODULE).unwrap();
        for (name, expected) in case["find_function"].as_object().unwrap() {
            let found = find_function(&mut mem, &module, name).unwrap();
            let actual = found.map_or(Value::Null, |v| v.to_json());
            assert_eq!(&actual, expected, "{id} {name}");
        }
        if let Some(function) = find_function(&mut mem, &module, AUTO_LINEUP).unwrap() {
            let proto = closure_proto(&mut mem, function.address().unwrap()).unwrap();
            let (host, plan, donors) = host_plan_and_donors(&mut mem, &module, &proto);
            assert_eq!(host.as_ref(), case.get("host"), "{id} host");
            assert_eq!(plan, case["plan"], "{id} plan");
            assert_eq!(donors, case["donors"], "{id} donors");
        } else {
            assert!(case.get("auto_lineup").is_none());
        }
    }
    let v052 = structure("v052");
    assert!(!v052["module"].to_string().contains("AutoLineup"));
    assert!(v052["find_function"]["AutoLineup"].is_object());
}

#[test]
fn patch_bytes_equal_python_patch() {
    for id in [
        "battle_0_52_through_parent",
        "dojo_0_51_apk_version",
        "su_fallback_syntax",
    ] {
        let run = assert_scenario(id);
        assert!(run.steps.iter().all(|s| !s.installed.is_null()), "{id}");
    }
    for case in golden()["pure"]["build_code"].as_array().unwrap() {
        let cells: Vec<(i64, i64, i64)> = case["cells"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c[0].as_i64().unwrap(),
                    c[1].as_i64().unwrap(),
                    c[2].as_i64().unwrap(),
                )
            })
            .collect();
        let plan: Vec<i64> = case["plan"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        let words = build_code(&cells, plan[0], plan[1], plan[2], plan[3]).unwrap();
        assert_eq!(json!(words), case["words"]);
        assert_eq!(json!(luabc::disassemble(&words, &[])), case["disassembly"]);
        let narrow: Vec<u32> = words.iter().map(|&w| w as u32).collect();
        assert_eq!(json!(looks_patched(&narrow)), case["looks_patched"]);
    }
    for case in golden()["pure"]["build_code_errors"].as_array().unwrap() {
        let tid = case["tid"].as_i64().unwrap();
        let error = build_code(&[(tid, 1, 1)], 1, 5, 15, 16).unwrap_err();
        assert!(
            format!("{error:?}").contains(case["error"]["message"].as_str().unwrap()),
            "{error:?}"
        );
    }
}

#[test]
fn unsupported_build_writes_nothing() {
    for id in [
        "unsupported_build_then_restart",
        "missing_constant",
        "lua_5_3",
        "no_donor_constants",
    ] {
        let run = assert_scenario(id);
        for step in &run.steps {
            assert!(step.commands.iter().all(|c| !c.contains("base64")), "{id}");
            assert!(step.installed.is_null());
        }
        assert_eq!(run.final_diff, json!([]));
    }
    let run = assert_scenario("unsupported_build_then_restart");
    assert_eq!(
        run.steps[1].commands,
        vec![format!("pidof {PACKAGE}")],
        "an unsupported build is not searched again"
    );
    assert!(run.steps[1].logs.is_empty());
}

#[test]
fn no_su_logs_how_to_get_root() {
    let run = assert_scenario("no_su");
    let error = run.steps[0].error.clone();
    assert_eq!(error["class"], "RootUnavailable");
    let message = error["message"].as_str().unwrap();
    for form in ["'su -c'", "'su 0 sh -c'", "'su root -c'"] {
        assert!(message.contains(form), "{message}");
    }
    let root = QuickDeployError::RootUnavailable(message.to_string());
    let mut notices = FallbackNotices::default();
    let ((), first) = with_logs(|| {
        notices.report(&root);
    });
    let ((), second) = with_logs(|| {
        notices.report(&root);
    });
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].0, "WARNING");
    assert!(first[0]
        .1
        .contains("KernelSU > Superuser > Shell (com.android.shell)"));
    assert!(first[0].1.contains(message));
    assert_eq!(second[0].0, "DEBUG");
    assert_eq!(first[0].1, second[0].1);
}

#[test]
fn fallback_notices_log_like_python() {
    let mut notices = FallbackNotices::default();
    for case in golden()["notices"].as_array().unwrap() {
        let message = case["message"].as_str().unwrap_or_default().to_string();
        let ((), logs) = with_logs(|| match case["kind"].as_str().unwrap() {
            "unsupported" => {
                notices.report(&QuickDeployError::UnsupportedBuild(message.clone()));
            }
            "root" => {
                notices.report(&QuickDeployError::RootUnavailable(message.clone()));
            }
            "other" => {
                notices.report(&QuickDeployError::General(message.clone()));
            }
            _ => notices.report_unverified(),
        });
        assert_eq!(logs_json(&logs), case["logs"], "{}", case["kind"]);
    }
}

#[test]
fn every_scenario_matches_python() {
    for case in all_scenarios() {
        assert_scenario(case["id"].as_str().unwrap());
    }
}

#[test]
fn su_command_lines_equal_python() {
    let run = assert_scenario("su_fallback_syntax");
    let commands = &run.steps[0].commands;
    assert!(commands[1].starts_with("su -c \"cat /proc/"));
    assert!(commands[2].starts_with("su 0 sh -c \"cat /proc/"));
    assert!(commands[3..]
        .iter()
        .all(|c| c.starts_with("pidof ") || c.starts_with("su 0 sh -c \"")));
    let battle = assert_scenario("battle_0_52_through_parent");
    assert_eq!(battle.steps[0].commands[0], format!("pidof {PACKAGE}"));
    assert_eq!(
        battle.steps[0].commands[2],
        format!("su -c \"dumpsys package {PACKAGE} | grep versionName\"")
    );
    assert_eq!(
        battle.steps[0].commands[3],
        format!("su -c \"ls /data/data/{PACKAGE}/files\"")
    );
}

#[test]
fn game_version_from_catalog_and_apk() {
    let pure = &golden()["pure"];
    for case in pure["apk_version"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        assert_eq!(json!(parse_apk_version(input)), case["output"], "{input:?}");
    }
    for case in pure["resource_version"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        let actual = parse_resource_version(input).map(|(v, b)| json!([v, b]));
        assert_eq!(actual.unwrap_or(Value::Null), case["output"], "{input:?}");
    }
    for case in pure["game_version"].as_array().unwrap() {
        let text = |key: &str| case[key].as_str().map(str::to_string);
        let version = GameVersion {
            apk: text("apk"),
            resource: text("resource"),
            build: text("build"),
        };
        assert_eq!(json!(version.name()), case["name"]);
        assert_eq!(json!(version.verified()), case["verified"]);
        assert_eq!(json!(version.describe()), case["describe"]);
    }
    assert_eq!(json!(VERIFIED_VERSIONS), pure["verified_versions"]);
    assert_eq!(VERIFIED_VERSIONS, ["0.51.1", "0.52.1", "0.53.1"]);
    let catalog = assert_scenario("battle_0_52_through_parent");
    assert!(catalog.steps[0].logs[0]
        .1
        .contains("0.52.1 (APK 0.51.1, bản tài nguyên 179122)"));
    let apk = assert_scenario("dojo_0_51_apk_version");
    assert!(apk.steps[0].logs[0]
        .1
        .contains("game phiên bản 0.51.1 đã được kiểm chứng"));
}

#[test]
fn verified_versions_are_logged_once_per_game_process() {
    let run = assert_scenario("battle_0_52_through_parent");
    let announced = |step: &StepRun| {
        step.logs
            .iter()
            .filter(|(_, m)| m.contains("đã được kiểm chứng (các bản"))
            .count()
    };
    assert_eq!(announced(&run.steps[0]), 1);
    assert_eq!(announced(&run.steps[1]), 0);
    let restart = assert_scenario("unsupported_build_then_restart");
    let unverified = |step: &StepRun| {
        step.logs
            .iter()
            .filter(|(_, m)| m.contains("chưa được kiểm chứng"))
            .count()
    };
    assert_eq!(unverified(&restart.steps[0]), 1);
    assert_eq!(unverified(&restart.steps[1]), 0);
    assert_eq!(unverified(&restart.steps[2]), 1);
}

#[test]
fn unlisted_version_is_still_tried() {
    let run = assert_scenario("unverified_version_still_tried");
    assert!(run.steps.iter().all(|s| s.error.is_null()));
    let worked: usize = run
        .steps
        .iter()
        .map(|s| {
            s.logs
                .iter()
                .filter(|(_, m)| m.contains("hoạt động với game phiên bản 0.60.0"))
                .count()
        })
        .sum();
    assert_eq!(worked, 1);
}

#[test]
fn a_game_restart_clears_the_unsupported_memory() {
    let run = assert_scenario("unsupported_build_then_restart");
    assert!(run.steps[2].commands.len() > 1);
    assert!(run.steps[2].commands[1].contains("cat /proc/5151/maps"));
}

#[test]
fn dojo_layout_maps_cells_like_python() {
    assert_eq!(cell_for(1, 1, QuickLayout::Dojo).unwrap(), (2, 4));
    assert_eq!(cell_for(4, 3, QuickLayout::Dojo).unwrap(), (4, 1));
    assert_eq!(cell_for(2, 2, QuickLayout::Dojo).unwrap(), (3, 3));
    assert_eq!(cell_for(1, 5, QuickLayout::Battle).unwrap(), (5, 5));
    assert_eq!(
        QuickLayout::from_layout(&DOJO_LAYOUT),
        Some(QuickLayout::Dojo)
    );
    assert_eq!(
        QuickLayout::from_layout(&BATTLE_LAYOUT),
        Some(QuickLayout::Battle)
    );
    assert_eq!(QuickLayout::from_layout(&PVP_LAYOUT), None);
    for case in golden()["pure"]["cell_for"].as_array().unwrap() {
        let row = case["row"].as_i64().unwrap();
        let col = case["col"].as_i64().unwrap();
        let layout = layout_named(case["layout"].as_str().unwrap());
        let (output, error) = match cell_for_layout(row, col, layout) {
            Ok((x, y)) => (json!([x, y]), Value::Null),
            Err(error) => (Value::Null, error_json(&error)),
        };
        assert_eq!(output, case["output"], "{case}");
        assert_error_matches(&case["error"], &error, &case.to_string());
    }
    assert_scenario("dojo_0_51_apk_version");
}

#[test]
fn quick_deploy_error_paths() {
    for id in [
        "game_not_running",
        "unreadable_memory",
        "write_does_not_stick",
        "formation_errors",
        "counter_unreadable",
        "already_patched_without_state",
        "state_file_reused",
    ] {
        assert_scenario(id);
    }
    let fallback = [
        QuickDeployError::General(String::new()),
        QuickDeployError::GameNotRunning(String::new()),
        QuickDeployError::RootUnavailable(String::new()),
        QuickDeployError::UnsupportedBuild(String::new()),
        QuickDeployError::UnsupportedLayout(String::new()),
        QuickDeployError::UnknownTatari(String::new()),
    ];
    assert!(fallback.iter().all(QuickDeployError::is_fallback));
    assert!(!QuickDeployError::CellOutsideField(String::new()).is_fallback());
    assert!(!QuickDeployError::Interaction(String::new()).is_fallback());
}

#[test]
fn every_write_is_read_back() {
    for id in ["battle_0_52_through_parent", "write_does_not_stick"] {
        let run = assert_scenario(id);
        for step in &run.steps {
            for (i, command) in step.commands.iter().enumerate() {
                if command.contains("| base64 -d") {
                    let next = step.commands.get(i + 1).expect("a read after the write");
                    assert!(
                        next.contains("| base64 -d") || next.contains("echo @"),
                        "{next}"
                    );
                }
            }
            let last_write = step.commands.iter().rposition(|c| c.contains("base64"));
            if let Some(at) = last_write {
                assert!(step.commands[at + 1].contains("echo @"));
            }
        }
    }
}

#[test]
fn make_plan_and_looks_patched_like_python() {
    for case in golden()["pure"]["make_plan"].as_array().unwrap() {
        let consts: Vec<Const> = case["consts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| match v {
                Value::Null => Const::Nil,
                Value::String(s) => Const::Str(s.clone()),
                other => panic!("{other}"),
            })
            .collect();
        let proto = Proto {
            address: 1,
            code_address: 2,
            code_size: case["code_size"].as_i64().unwrap(),
            k_address: 3,
            k_size: consts.len() as i64,
            consts,
            max_stack: 0,
        };
        match make_plan(&proto, None) {
            Ok(plan) => assert_eq!(
                json!([plan.k_clear, plan.k_pets, plan.slot_tid, plan.slot_add]),
                case["output"],
                "{}",
                case["id"]
            ),
            Err(error) => assert_eq!(error_json(&error), case["error"], "{}", case["id"]),
        }
    }
    for case in golden()["pure"]["looks_patched"].as_array().unwrap() {
        let words: Vec<u32> = case["words"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_u64().unwrap() as u32)
            .collect();
        assert_eq!(json!(looks_patched(&words)), case["output"]);
    }
}

#[test]
fn mapping_matches_python() {
    let expected = &golden()["pure"]["mapping"];
    let dir = tempfile::tempdir().unwrap();
    let mut mapping = TatariMap::with_override_file(dir.path().join("o.json"));
    let items = mapping.items();
    let actual: serde_json::Map<String, Value> =
        items.into_iter().map(|(k, v)| (k, json!(v))).collect();
    assert_eq!(Value::Object(actual), expected["items"]);
    for case in expected["lookups"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        match mapping.tid(input) {
            Ok(tid) => assert_eq!(json!(tid), case["output"]),
            Err(error) => assert_eq!(error_json(&error), case["error"], "{input}"),
        }
    }
    mapping.set_override("fire-9", 99).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("o.json")).unwrap(),
        expected["override_text"].as_str().unwrap()
    );
    assert_eq!(
        TatariMap::with_override_file(dir.path().join("o.json"))
            .tid("fire-9")
            .unwrap(),
        99
    );
    mapping.clear_override("fire-9").unwrap();
    assert_eq!(mapping.tid("fire-9").unwrap(), 42);
    let rank = build_rank_mapping(&[(30, 2), (5, 3), (1, 2), (7, 6), (2, 5), (9, 4)]);
    let rank: serde_json::Map<String, Value> =
        rank.into_iter().map(|(k, v)| (k, json!(v))).collect();
    assert_eq!(Value::Object(rank), expected["rank"]);
}

fn assert_no_panic_on(memory: Vec<u8>, fake: &Value) -> Vec<String> {
    let game = FakeGame::new(memory, fake);
    let mut deployer = QuickDeployer::new(&game).with_settle(Duration::ZERO);
    let units = vec![unit(&json!({"row": 1, "col": 1, "tatari_id": "rock-5"}))];
    let mut press = || Ok(());
    let mut counter = || Ok(Some(1));
    let _ = deployer.deploy_with(&units, &BATTLE_LAYOUT, &mut press, Some(&mut counter));
    let commands = game.commands.borrow().clone();
    commands
}

fn assert_writes_inside_autolineup(commands: &[String], info: &Value) {
    let code = info["auto_code"].as_u64().unwrap();
    let code_end = code + info["auto_code_size"].as_u64().unwrap() * 4;
    let k = info["auto_k"].as_u64().unwrap();
    let k_end = k + info["auto_k_size"].as_u64().unwrap() * 16;
    let writes = writes_of(commands);
    for write in writes.as_array().unwrap() {
        let addr = write["addr"].as_u64().unwrap();
        let end = addr + write["hex"].as_str().unwrap().len() as u64 / 2;
        let in_code = addr >= code && end <= code_end;
        let in_k = addr >= k && end <= k_end;
        assert!(
            in_code || in_k,
            "write {addr:#x}..{end:#x} outside AutoLineup"
        );
    }
}

#[test]
fn malformed_bytecode_or_truncated_memory_gives_err() {
    let original = image("quick_formation/v052.bin");
    let info = &golden()["images"]["v052"];
    let fake = json!({"dumpsys": "versionName=0.52.1\n", "listing": ""});
    for cut in (0..original.len()).step_by(512) {
        let commands = assert_no_panic_on(original[..cut].to_vec(), &fake);
        assert_writes_inside_autolineup(&commands, info);
    }
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    for round in 0..300 {
        let mut corrupted = original.clone();
        for _ in 0..(1 + round % 8) {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let at = (state as usize) % corrupted.len();
            corrupted[at] = (state >> 32) as u8;
        }
        assert_no_panic_on(corrupted, &fake);
    }
    let mut garbage = FakeGame::new(original.clone(), &fake);
    garbage.garbage_reads = true;
    let mut mem = DeviceMemory::new(&garbage, PACKAGE, "su -c");
    mem.attach().unwrap();
    assert!(mem.read(base(), 8).is_err());
    let game = FakeGame::new(original.clone(), &fake);
    let mut mem = DeviceMemory::new(&game, PACKAGE, "su -c");
    mem.attach().unwrap();
    assert!(mem.read(base() + 0x10_0000, 4).is_err());
    assert!(mem.read(u64::MAX - 2, 8).is_err());
    assert!(mem.write(base() + 0x2001, b"1234").is_err());
    assert!(mem.write(0x40_0000, b"1234").is_err());
    assert!(table(&mut mem, base(), true).is_err());
    let mut negative = original.clone();
    let proto = structure("v052")["auto_lineup"]["address"]
        .as_u64()
        .unwrap();
    let at = (proto - base()) as usize;
    negative[at + 20..at + 24].copy_from_slice(&(-5i32).to_le_bytes());
    negative[at + 24..at + 28].copy_from_slice(&(-7i32).to_le_bytes());
    let game = FakeGame::new(negative, &fake);
    let mut mem = DeviceMemory::new(&game, PACKAGE, "su -c");
    mem.attach().unwrap();
    let parsed = proto_at(&mut mem, proto).unwrap();
    assert!(parsed.consts.is_empty());
    assert!(code(&mut mem, &parsed).is_err());
    assert!(make_plan(&parsed, None).is_err());
}

#[test]
fn press_error_restores_and_is_not_a_fallback() {
    let original = image("quick_formation/v052.bin");
    let game = FakeGame::new(
        original.clone(),
        &json!({"dumpsys": "versionName=0.52.1\n", "listing": ""}),
    );
    let mut deployer = QuickDeployer::new(&game).with_settle(Duration::ZERO);
    let units = vec![unit(&json!({"row": 1, "col": 1, "tatari_id": "rock-5"}))];
    let mut press = || Err(tb_core::TbError::Adb("tap failed".into()));
    let error = deployer
        .deploy_with(&units, &BATTLE_LAYOUT, &mut press, None)
        .unwrap_err();
    assert!(!error.is_fallback());
    assert_eq!(&*game.memory.borrow(), &original);
    assert!(deployer.is_original().unwrap());
}

#[test]
fn deploy_uses_the_builder_hooks() {
    let original = image("quick_formation/v052.bin");
    let game = FakeGame::new(
        original.clone(),
        &json!({"dumpsys": "versionName=0.52.1\n", "listing": ""}),
    );
    let pressed = Rc::new(RefCell::new(0));
    let seen = pressed.clone();
    let mut deployer = QuickDeployer::new(&game)
        .with_settle(Duration::ZERO)
        .with_press(Box::new(move || {
            *seen.borrow_mut() += 1;
            Ok(())
        }))
        .with_counter(Box::new(|| Ok(Some(1))));
    let units = vec![unit(&json!({"row": 1, "col": 1, "tatari_id": "rock-5"}))];
    let outcome = deployer.deploy(&units, &BATTLE_LAYOUT).unwrap();
    assert!(outcome.complete());
    assert_eq!(*pressed.borrow(), 1);
    assert_eq!(&*game.memory.borrow(), &original);
    let version = deployer.game_version().unwrap().unwrap();
    assert!(version.verified());
}

#[test]
fn device_is_a_root_shell() {
    fn assert_root_shell<T: RootShell>() {}
    assert_root_shell::<tb_adb::Device>();
    assert_root_shell::<&tb_adb::Device>();
}

fn maps_without_heap() -> String {
    let lines: Vec<&str> = golden()["maps"]
        .as_str()
        .unwrap()
        .lines()
        .filter(|line| !line.contains("rw-p"))
        .collect();
    format!("{}\n", lines.join("\n"))
}

fn maps_command() -> String {
    format!(
        "su -c \"cat /proc/{}/maps\"",
        golden()["pid"].as_str().unwrap()
    )
}

#[test]
fn a_write_into_a_region_mapped_later_refreshes_the_maps_once() {
    let original = image("quick_formation/v052.bin");
    let game = FakeGame::new(original, &json!({}));
    let full = format!("{}\n", golden()["maps"].as_str().unwrap());
    *game.maps_answers.borrow_mut() = vec![maps_without_heap(), full];
    let mut mem = DeviceMemory::new(&game, PACKAGE, "su -c");
    mem.attach().unwrap();
    let addr = base() + 0x2740;
    let before = game.commands.borrow().len();
    mem.write(addr, &[1, 2, 3, 4]).unwrap();
    let extra = game.commands.borrow()[before..].to_vec();
    assert_eq!(extra[0], maps_command());
    assert_eq!(
        extra[1],
        format!(
            "su -c \"echo AQIDBA== | base64 -d | dd of=/proc/4242/mem bs=4 seek={} conv=notrunc 2>/dev/null\"",
            addr / 4
        )
    );
    assert!(extra.len() > 2);
    assert!(extra[2..].iter().all(|c| c.contains("echo @")));
    assert_eq!(extra.iter().filter(|c| c.contains("/maps")).count(), 1);
    assert_eq!(extra.iter().filter(|c| c.contains("base64 -d")).count(), 1);
    let at = (addr - base()) as usize;
    assert_eq!(&game.memory.borrow()[at..at + 4], &[1, 2, 3, 4]);
}

#[test]
fn a_write_outside_every_mapping_fails_after_one_refresh() {
    let original = image("quick_formation/v052.bin");
    let game = FakeGame::new(original.clone(), &json!({}));
    let mut mem = DeviceMemory::new(&game, PACKAGE, "su -c");
    mem.attach().unwrap();
    let before = game.commands.borrow().len();
    assert!(mem.write(0x40_0000, &[1, 2, 3, 4]).is_err());
    let extra = game.commands.borrow()[before..].to_vec();
    assert_eq!(extra, vec![maps_command()]);
    assert_eq!(&*game.memory.borrow(), &original);
}

fn hosted_info(variant: &str) -> &'static Value {
    &golden()["images"][variant]
}

fn hosted_case(variant: &str) -> &'static Value {
    structure(variant)
}

#[test]
fn hosted_plan_like_python() {
    assert_eq!(json!(max_code_size()), golden()["pure"]["max_code_size"]);
    let consts: Vec<Const> = golden()["pure"]["make_plan"][0]["consts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().map_or(Const::Nil, |s| Const::Str(s.to_string())))
        .collect();
    let proto_of = |value: &Value, consts: Vec<Const>| Proto {
        address: value["address"].as_u64().unwrap(),
        code_address: value["code_address"].as_u64().unwrap(),
        code_size: value["code_size"].as_i64().unwrap(),
        k_address: 3,
        k_size: consts.len() as i64,
        consts,
        max_stack: 0,
    };
    for case in golden()["pure"]["make_plan_hosted"].as_array().unwrap() {
        let auto = proto_of(&case["auto"], consts.clone());
        let host = (!case["host"].is_null()).then(|| proto_of(&case["host"], vec![]));
        match make_plan(&auto, host.as_ref()) {
            Ok(plan) => assert_eq!(
                json!([
                    plan.k_clear,
                    plan.k_pets,
                    plan.slot_tid,
                    plan.slot_add,
                    plan.host_code,
                    plan.host_size,
                    plan.hosted()
                ]),
                case["output"],
                "{}",
                case["id"]
            ),
            Err(error) => assert_eq!(error_json(&error), case["error"], "{}", case["id"]),
        }
    }
}

#[test]
fn a_0_53_1_formation_is_deployed_through_the_host_and_restored() {
    let run = assert_scenario("hosted_0_53_1");
    assert_eq!(run.steps.len(), 3);
    assert!(run.steps.iter().all(|s| s.error.is_null()));
    assert_eq!(run.final_diff, json!([]));
    let info = hosted_info("v053");
    let host = hosted_case("v053")["host"]["code_address"]
        .as_u64()
        .unwrap();
    assert_eq!(host, info["hosts"]["InitUIRef"].as_u64().unwrap());
    for step in &run.steps {
        let header = &step.installed["proto"];
        let header = header.as_str().unwrap();
        let pointer = u64::from_str_radix(
            &header.as_bytes()[128..144]
                .chunks(2)
                .rev()
                .map(|c| std::str::from_utf8(c).unwrap())
                .collect::<String>(),
            16,
        )
        .unwrap();
        assert_eq!(pointer, host);
        assert_eq!(&header[28..30], "14");
        assert!(step
            .logs
            .iter()
            .all(|(_, m)| !m.contains("Could not restore")));
    }
}

#[test]
fn hosted_writes_stay_inside_the_host_and_autolineup() {
    for (id, variant) in [
        ("hosted_0_53_1", "v053"),
        ("hosted_state_file_reused", "v053"),
        ("hosted_in_a_donor", "v053_donor_host"),
        ("hosted_in_a_busy_function", "v053_busy_only"),
    ] {
        let run = assert_scenario(id);
        let info = hosted_info(variant);
        let host = &hosted_case(variant)["host"];
        let host_start = host["code_address"].as_u64().unwrap();
        let host_end = host_start + host["code_size"].as_u64().unwrap() * 4;
        let proto = info["auto_proto"].as_u64().unwrap();
        let k = info["auto_k"].as_u64().unwrap();
        let k_end = k + info["auto_k_size"].as_u64().unwrap() * 16;
        for step in &run.steps {
            for write in writes_of(&step.commands).as_array().unwrap() {
                let addr = write["addr"].as_u64().unwrap();
                let end = addr + write["hex"].as_str().unwrap().len() as u64 / 2;
                let inside = (addr >= host_start && end <= host_end)
                    || (addr >= k && end <= k_end)
                    || (addr >= proto && end <= proto + 128);
                assert!(inside, "{id}: write {addr:#x}..{end:#x}");
            }
        }
    }
}

#[test]
fn no_host_long_enough_is_unsupported_and_writes_nothing() {
    let run = assert_scenario("hosted_no_function_long_enough");
    for step in &run.steps {
        assert_eq!(step.error["class"], "UnsupportedBuild");
        assert!(step.error["message"]
            .as_str()
            .unwrap()
            .contains("không có hàm nào khác đủ dài để chứa code"));
        assert!(step.commands.iter().all(|c| !c.contains("base64")));
    }
    assert_eq!(run.steps[1].commands, vec![format!("pidof {PACKAGE}")]);
    assert_eq!(run.final_diff, json!([]));
}

#[test]
fn an_already_hosted_patch_without_state_is_not_restored() {
    let run = assert_scenario("hosted_already_patched_without_state");
    assert!(run.steps[0].error.is_null());
    assert_ne!(run.final_diff, json!([]));
}

#[test]
fn a_hosted_deploy_restores_through_the_builder_api() {
    let original = image("quick_formation/v053.bin");
    let game = FakeGame::new(
        original.clone(),
        &json!({"dumpsys": "versionName=0.53.1\n", "listing": ""}),
    );
    let mut deployer = QuickDeployer::new(&game)
        .with_settle(Duration::ZERO)
        .with_counter(Box::new(|| Ok(Some(1))));
    let units = vec![unit(&json!({"row": 1, "col": 1, "tatari_id": "rock-5"}))];
    for _ in 0..2 {
        let outcome = deployer.deploy(&units, &BATTLE_LAYOUT).unwrap();
        assert!(outcome.complete());
        assert_eq!(&*game.memory.borrow(), &original);
        assert!(deployer.is_original().unwrap());
    }
    assert!(deployer.restore().unwrap());
    assert_eq!(&*game.memory.borrow(), &original);
}
