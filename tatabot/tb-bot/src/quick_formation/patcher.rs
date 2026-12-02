use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use tracing::info;

use super::luabc as bc;
use super::luastate::{
    closure_proto, code, find_function, proto_at, value, LuaState, LuaTable, LuaValue, Proto,
};
use super::memory::{checked_add, from_hex, to_hex, DeviceMemory};
use super::{Fault, PyClass, QuickDeployError};

pub const MODULE: &str = "Src.UI.Battle.View.StageBattlePrepareView";
pub const MAX_CELLS: usize = 15;
pub const AUTO_LINEUP: &str = "AutoLineup";
pub const STATE_FILE: &str = "quick_formation_state.json";
const CLEAR: &str = "OnClickClearAllUnit";
const PETS: &str = "GetAutoPetList";
const TID: &str = "tid";
const ADD: &str = "AddUnitToGrid";
const DONORS: [&str; 3] = ["PresetLineup", "BuildAutoLineupGSDict", "AutoLineupAddUnit"];
const TVALUE: u64 = 16;
const K_CLEAR: i64 = 1;
const K_PETS: i64 = 5;
const K_TID: i64 = 15;
const K_ADD: i64 = 16;
const MAX_TID: i64 = 255;

pub fn build_code(
    cells: &[(i64, i64, i64)],
    k_clear: i64,
    k_pets: i64,
    k_tid: i64,
    k_add: i64,
) -> Result<Vec<u64>, Fault> {
    let mut code = vec![
        bc::abc("SELF", 4, 0, k_clear, 1),
        bc::abc("CALL", 4, 2, 1, 0),
        bc::abc("SELF", 1, 0, k_pets, 1),
        bc::abc("CALL", 1, 2, 2, 0),
        bc::abc("NEWTABLE", 2, 0, 0, 0),
        bc::op("EXTRAARG"),
        bc::abc("NEWTABLE", 3, 0, 0, 0),
        bc::op("EXTRAARG"),
    ];
    for &(tid, x, y) in cells {
        if !(1..=MAX_TID).contains(&tid) {
            return Err(Fault::value(format!(
                "tid {tid} does not fit a SETI immediate"
            )));
        }
        code.extend([
            bc::asbx("LOADI", 4, x),
            bc::abc("SETI", 2, tid, 4, 0),
            bc::asbx("LOADI", 4, y),
            bc::abc("SETI", 3, tid, 4, 0),
        ]);
    }
    let lp = code.len();
    code.extend([
        bc::asbx("LOADI", 5, 1),
        bc::abc("LEN", 6, 1, 0, 0),
        bc::asbx("LOADI", 7, 1),
        0,
    ]);
    let body = code.len();
    code.extend([
        bc::abc("GETTABLE", 9, 1, 8, 0),
        bc::abc("GETFIELD", 10, 9, k_tid, 0),
        bc::abc("GETTABLE", 11, 2, 10, 0),
        bc::abc("TEST", 11, 0, 0, 0),
        0,
        bc::abc("GETFIELD", 12, 0, k_add, 0),
        bc::abc("MOVE", 13, 0, 0, 0),
        bc::abc("MOVE", 14, 9, 0, 0),
        bc::abc("MOVE", 15, 11, 0, 0),
        bc::abc("GETTABLE", 16, 3, 10, 0),
        bc::abc("LOADTRUE", 17, 0, 0, 0),
        bc::abc("LOADFALSE", 18, 0, 0, 0),
        bc::abc("CALL", 12, 7, 1, 0),
    ]);
    let jmp = body + 4;
    let end = code.len();
    code.extend([0, bc::abc("RETURN0", 0, 0, 0, 0)]);
    code[lp + 3] = bc::abx("FORPREP", 5, (end - (lp + 3) - 1) as i64);
    code[jmp] = bc::sj("JMP", (end - (jmp + 1)) as i64);
    code[end] = bc::abx("FORLOOP", 5, (end + 1 - body) as i64);
    Ok(code)
}

pub fn build_default_code(cells: &[(i64, i64, i64)]) -> Result<Vec<u64>, Fault> {
    build_code(cells, K_CLEAR, K_PETS, K_TID, K_ADD)
}

pub fn looks_patched(words: &[u32]) -> bool {
    let op = |w: u32| u64::from(w & 127);
    let a = |w: u32| (w >> 7) & 255;
    words.len() >= 3
        && op(words[0]) == bc::op("SELF")
        && a(words[0]) == 4
        && op(words[1]) == bc::op("CALL")
        && a(words[1]) == 4
        && op(words[2]) == bc::op("SELF")
        && a(words[2]) == 1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub k_clear: i64,
    pub k_pets: i64,
    pub slot_tid: i64,
    pub slot_add: i64,
}

impl Plan {
    pub fn slots(&self) -> [i64; 2] {
        [self.slot_tid, self.slot_add]
    }
}

pub fn make_plan(auto: &Proto) -> Result<Plan, QuickDeployError> {
    let missing: Vec<&str> = [CLEAR, PETS]
        .into_iter()
        .filter(|name| auto.index_of(name).is_none())
        .collect();
    let (Some(k_clear), Some(k_pets)) = (auto.index_of(CLEAR), auto.index_of(PETS)) else {
        return Err(QuickDeployError::UnsupportedBuild(format!(
            "AutoLineup của game không còn gọi {}",
            missing.join(", ")
        )));
    };
    let (k_clear, k_pets) = (k_clear as i64, k_pets as i64);
    let free: Vec<i64> = (1..auto.k_size)
        .rev()
        .filter(|i| *i != k_clear && *i != k_pets)
        .take(2)
        .collect();
    if free.len() < 2 {
        return Err(QuickDeployError::UnsupportedBuild(
            "AutoLineup của game có quá ít hằng số".to_string(),
        ));
    }
    let full: Vec<(i64, i64, i64)> = (0..MAX_CELLS as i64).map(|i| (i + 1, 1, 1)).collect();
    let needed = build_default_code(&full).map_or(0, |c| c.len()) as i64;
    if auto.code_size < needed {
        return Err(QuickDeployError::UnsupportedBuild(format!(
            "AutoLineup của game quá ngắn ({} < {needed} lệnh)",
            auto.code_size
        )));
    }
    Ok(Plan {
        k_clear,
        k_pets,
        slot_tid: free[0],
        slot_add: free[1],
    })
}

fn pack(words: &[u64]) -> Result<Vec<u8>, Fault> {
    let mut out = Vec::with_capacity(words.len() * 4);
    for &word in words {
        let word = u32::try_from(word).map_err(|_| Fault::structure("argument out of range"))?;
        out.extend_from_slice(&word.to_le_bytes());
    }
    Ok(out)
}

pub fn find_donors(
    mem: &mut DeviceMemory<'_>,
    module: &LuaTable,
) -> Result<Vec<(String, Vec<u8>)>, Fault> {
    let wanted = [TID, ADD];
    let mut found: Vec<(String, Vec<u8>)> = Vec::new();
    for name in DONORS {
        let Some(function) = find_function(mem, module, name)? else {
            continue;
        };
        let at = function.address().unwrap_or_default();
        let proto = closure_proto(mem, at)?;
        for constant in wanted {
            if found.iter().any(|(n, _)| n == constant) {
                continue;
            }
            if let Some(index) = proto.index_of(constant) {
                let at = checked_add(proto.k_address, index as u64 * TVALUE)?;
                let tvalue = mem.read(at, TVALUE as i64)?;
                found.push((constant.to_string(), tvalue));
            }
        }
        if found.len() == wanted.len() {
            found.sort_by_key(|(n, _)| wanted.iter().position(|w| w == n));
            return Ok(found);
        }
    }
    let mut missing: Vec<&str> = wanted
        .into_iter()
        .filter(|w| !found.iter().any(|(n, _)| n == w))
        .collect();
    missing.sort_unstable();
    Err(Fault::unsupported(format!(
        "không tìm thấy hằng số {} trong màn xếp đội hình",
        missing.join(", ")
    )))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderedHex(pub Vec<(String, String)>);

impl<'de> Deserialize<'de> for OrderedHex {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OrderedVisitor;
        impl<'de> Visitor<'de> for OrderedVisitor {
            type Value = OrderedHex;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object of hex strings")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<OrderedHex, A::Error> {
                let mut entries: Vec<(String, String)> = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, String>()? {
                    match entries.iter_mut().find(|(k, _)| *k == key) {
                        Some(entry) => entry.1 = value,
                        None => entries.push((key, value)),
                    }
                }
                Ok(OrderedHex(entries))
            }
        }
        deserializer.deserialize_map(OrderedVisitor)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Pristine {
    pub code: String,
    pub k: OrderedHex,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PatchState {
    #[serde(default)]
    pub pid: Option<Value>,
    #[serde(default)]
    pub auto: Option<u64>,
    #[serde(default)]
    pub donors: Option<OrderedHex>,
    #[serde(default)]
    pub pristine: Option<Pristine>,
}

fn json_string(text: &str) -> String {
    Value::String(text.to_string()).to_string()
}

fn json_object(entries: &[(String, String)]) -> String {
    let inner: Vec<String> = entries
        .iter()
        .map(|(k, v)| format!("{}: {}", json_string(k), json_string(v)))
        .collect();
    format!("{{{}}}", inner.join(", "))
}

impl PatchState {
    fn fresh(pid: u64) -> Self {
        Self {
            pid: Some(Value::from(pid)),
            ..Self::default()
        }
    }

    fn to_json_text(&self) -> String {
        let mut parts = Vec::new();
        if let Some(pid) = &self.pid {
            parts.push(format!("\"pid\": {pid}"));
        }
        if let Some(auto) = self.auto {
            parts.push(format!("\"auto\": {auto}"));
        }
        if let Some(donors) = &self.donors {
            parts.push(format!("\"donors\": {}", json_object(&donors.0)));
        }
        if let Some(pristine) = &self.pristine {
            parts.push(format!(
                "\"pristine\": {{\"code\": {}, \"k\": {}}}",
                json_string(&pristine.code),
                json_object(&pristine.k.0)
            ));
        }
        format!("{{{}}}", parts.join(", "))
    }
}

type Remembered = (Proto, Plan, Vec<(String, Vec<u8>)>);

pub struct FormationPatcher<'a> {
    pub mem: DeviceMemory<'a>,
    state_file: Option<PathBuf>,
    pid: u64,
    auto: Option<Proto>,
    plan: Option<Plan>,
    donors: Vec<(String, Vec<u8>)>,
    pristine: Option<Pristine>,
}

fn reuse_failure(fault: &Fault) -> bool {
    fault.is_unsupported()
        || fault.is_class(&[
            PyClass::KeyError,
            PyClass::RuntimeError,
            PyClass::ValueError,
            PyClass::StructError,
        ])
}

impl<'a> FormationPatcher<'a> {
    pub fn new(mem: DeviceMemory<'a>, state_dir: Option<&Path>) -> Self {
        Self {
            mem,
            state_file: state_dir.map(|dir| dir.join(STATE_FILE)),
            pid: 0,
            auto: None,
            plan: None,
            donors: Vec::new(),
            pristine: None,
        }
    }

    pub fn set_state_dir(&mut self, state_dir: Option<&Path>) {
        self.state_file = state_dir.map(|dir| dir.join(STATE_FILE));
    }

    pub fn auto(&self) -> Option<&Proto> {
        self.auto.as_ref()
    }

    pub fn plan(&self) -> Option<Plan> {
        self.plan
    }

    fn load_state(&self) -> PatchState {
        if let Some(file) = &self.state_file {
            if file.exists() {
                if let Some(state) = std::fs::read_to_string(file)
                    .ok()
                    .and_then(|text| serde_json::from_str::<PatchState>(&text).ok())
                {
                    if state.pid.as_ref().and_then(Value::as_u64) == Some(self.pid) {
                        return state;
                    }
                }
            }
        }
        PatchState::fresh(self.pid)
    }

    fn save_state(&self, state: &PatchState) -> Result<(), Fault> {
        if let Some(file) = &self.state_file {
            std::fs::write(file, state.to_json_text())
                .map_err(|e| Fault::unexpected(PyClass::OsError, e.to_string()))?;
        }
        Ok(())
    }

    fn donors_ok(&mut self, donors: &[(String, Vec<u8>)]) -> Result<bool, Fault> {
        for (name, tvalue) in donors {
            if tvalue.len() != TVALUE as usize {
                return Ok(false);
            }
            let data = u64::from_le_bytes(tvalue[..8].try_into().unwrap_or_default());
            if value(&mut self.mem, data, tvalue[8])? != LuaValue::Str(name.clone()) {
                return Ok(false);
            }
        }
        let mut names: Vec<&str> = donors.iter().map(|(n, _)| n.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        Ok(names == [ADD, TID])
    }

    fn reuse(&mut self, state: &PatchState) -> Result<bool, Fault> {
        let attempt = (|| -> Result<Option<Remembered>, Fault> {
            let auto_addr = state.auto.ok_or_else(|| Fault::key("auto"))?;
            let auto = proto_at(&mut self.mem, auto_addr)?;
            let plan = make_plan(&auto)?;
            let mut donors = Vec::new();
            for (name, text) in &state.donors.as_ref().ok_or_else(|| Fault::key("donors"))?.0 {
                donors.push((name.clone(), from_hex(text)?));
            }
            if !self.donors_ok(&donors)? {
                return Ok(None);
            }
            Ok(Some((auto, plan, donors)))
        })();
        match attempt {
            Ok(Some((auto, plan, donors))) => {
                self.auto = Some(auto);
                self.plan = Some(plan);
                self.donors = donors;
                info!("Quick deploy: dùng lại vị trí hàm xếp đội hình đã nhớ.");
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(fault) if reuse_failure(&fault) => Ok(false),
            Err(fault) => Err(fault),
        }
    }

    fn search(&mut self, state: &mut PatchState) -> Result<(), Fault> {
        info!(
            "Quick deploy: đang tìm hàm xếp đội hình trong bộ nhớ game (lần đầu sau khi mở game \
             mất khoảng 30 giây, bot vẫn đang chạy)..."
        );
        let started = Instant::now();
        let lua = LuaState::new(&mut self.mem)?;
        let module = lua.module(&mut self.mem, MODULE)?;
        let Some(function) = find_function(&mut self.mem, &module, AUTO_LINEUP)? else {
            return Err(Fault::unsupported(
                "game không còn hàm AutoLineup ở màn xếp đội hình",
            ));
        };
        let auto = closure_proto(&mut self.mem, function.address().unwrap_or_default())?;
        let plan = make_plan(&auto)?;
        let donors = find_donors(&mut self.mem, &module)?;
        state.auto = Some(auto.address);
        state.donors = Some(OrderedHex(
            donors.iter().map(|(n, t)| (n.clone(), to_hex(t))).collect(),
        ));
        self.auto = Some(auto);
        self.plan = Some(plan);
        self.donors = donors;
        info!(
            "Quick deploy: đã tìm thấy hàm xếp đội hình ({:.0} giây).",
            started.elapsed().as_secs_f64()
        );
        Ok(())
    }

    fn resolve(&mut self) -> Result<(Proto, Plan), Fault> {
        let pid = self.mem.attach()?;
        if let (Some(auto), Some(plan)) = (&self.auto, self.plan) {
            if pid == self.pid {
                return Ok((auto.clone(), plan));
            }
        }
        self.pid = pid;
        self.auto = None;
        self.plan = None;
        self.donors.clear();
        let mut state = self.load_state();
        let remembered = state.auto.is_some_and(|a| a != 0)
            && state.donors.as_ref().is_some_and(|d| !d.0.is_empty());
        if !(remembered && self.reuse(&state)?) {
            self.search(&mut state)?;
        }
        let (Some(auto), Some(plan)) = (self.auto.clone(), self.plan) else {
            return Err(Fault::runtime("AutoLineup was not resolved"));
        };
        let words = code(&mut self.mem, &auto)?;
        if !looks_patched(&words) {
            let packed: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let mut k = Vec::new();
            for slot in plan.slots() {
                let at = checked_add(auto.k_address, slot as u64 * TVALUE)?;
                k.push((slot.to_string(), to_hex(&self.mem.read(at, TVALUE as i64)?)));
            }
            state.pristine = Some(Pristine {
                code: to_hex(&packed),
                k: OrderedHex(k),
            });
        }
        self.pristine = state.pristine.clone();
        self.save_state(&state)?;
        Ok((auto, plan))
    }

    fn donor(&self, name: &str) -> Result<Vec<u8>, Fault> {
        self.donors
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, t)| t.clone())
            .ok_or_else(|| Fault::key(name))
    }

    pub fn install(&mut self, cells: &[(i64, i64, i64)]) -> Result<usize, Fault> {
        if cells.len() > MAX_CELLS {
            return Err(Fault::value(format!("at most {MAX_CELLS} cells")));
        }
        let (auto, plan) = self.resolve()?;
        let words = build_code(
            cells,
            plan.k_clear,
            plan.k_pets,
            plan.slot_tid,
            plan.slot_add,
        )?;
        if words.len() as i64 > auto.code_size {
            return Err(Fault::unsupported(
                "the formation does not fit in AutoLineup",
            ));
        }
        let packed = pack(&words)?;
        let tid = self.donor(TID)?;
        let add = self.donor(ADD)?;
        let tid_at = checked_add(auto.k_address, plan.slot_tid as u64 * TVALUE)?;
        let add_at = checked_add(auto.k_address, plan.slot_add as u64 * TVALUE)?;
        self.mem.write(tid_at, &tid)?;
        self.mem.write(add_at, &add)?;
        self.mem.write(auto.code_address, &packed)?;
        Ok(words.len())
    }

    pub fn restore(&mut self) -> Result<bool, Fault> {
        let (auto, _) = self.resolve()?;
        let Some(pristine) = self.pristine.clone() else {
            return Ok(false);
        };
        let code_bytes = from_hex(&pristine.code)?;
        let code_limit = u64::try_from(auto.code_size).unwrap_or(0) * 4;
        if code_bytes.len() as u64 > code_limit {
            return Err(Fault::value(
                "the remembered AutoLineup code does not fit the function",
            ));
        }
        let mut slots = Vec::new();
        for (slot, text) in &pristine.k.0 {
            let index: i64 = slot.trim().parse().map_err(|_| {
                Fault::value(format!(
                    "invalid literal for int() with base 10: {}",
                    super::py_repr_str(slot)
                ))
            })?;
            let tvalue = from_hex(text)?;
            if !(0..auto.k_size).contains(&index) || tvalue.len() != TVALUE as usize {
                return Err(Fault::value(
                    "the remembered AutoLineup constant does not fit",
                ));
            }
            slots.push((checked_add(auto.k_address, index as u64 * TVALUE)?, tvalue));
        }
        self.mem.write(auto.code_address, &code_bytes)?;
        for (at, tvalue) in slots {
            self.mem.write(at, &tvalue)?;
        }
        Ok(true)
    }

    pub fn is_original(&mut self) -> Result<bool, Fault> {
        let (auto, _) = self.resolve()?;
        Ok(!looks_patched(&code(&mut self.mem, &auto)?))
    }
}
