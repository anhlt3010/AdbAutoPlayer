use std::collections::{BTreeMap, HashSet};

use serde_json::{json, Value};

use super::memory::{checked_add, DeviceMemory};
use super::{py_repr_float, py_repr_str, Fault, PyClass, READ_ERRORS};

pub const LUA_TTHREAD: u8 = 8;
pub const LUA_TTABLE: u8 = 5;
pub const LUA_TSTRING: u8 = 4;
pub const LUA_TNUMBER: u8 = 3;
pub const LUA_TFUNCTION: u8 = 6;
pub const LUA_VLCL: u8 = 6;
pub const LUA_TAG_MASK: u8 = 0x3F;
pub const PARENT_KEYS: [&str; 3] = ["super", "super1", "__index"];
pub const MAX_PARENT_DEPTH: usize = 6;
const MAX_STRING: u64 = 1_000_000;
const MAX_TABLE_LSIZE: u8 = 24;
const MAX_TABLE_ASIZE: u32 = 1_000_000;
const TVALUE: usize = 16;
const NODE: usize = 24;
const STRING_PREFETCH: i64 = 80;
const PT_DYNAMIC: u32 = 2;
const DT_HASH: u64 = 4;
const DT_STRTAB: u64 = 5;
const DT_SYMTAB: u64 = 6;
const DT_STRSZ: u64 = 10;
const SYMBOL: u64 = 24;
const PHDR: u64 = 56;

#[derive(Debug, Clone, PartialEq)]
pub enum LuaValue {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Ref { kind: u8, tag: u8, address: u64 },
}

impl LuaValue {
    pub fn address(&self) -> Option<u64> {
        match self {
            Self::Ref { address, .. } => Some(*address),
            _ => None,
        }
    }

    pub fn ref_kind(&self) -> Option<u8> {
        match self {
            Self::Ref { kind, .. } => Some(*kind),
            _ => None,
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::Nil => Value::Null,
            Self::Bool(b) => json!(b),
            Self::Int(n) => json!(n),
            Self::Float(x) => json!(x),
            Self::Str(s) => json!(s),
            Self::Ref { kind, tag, address } => {
                json!({"type": kind, "tag": tag, "address": address})
            }
        }
    }

    pub fn repr(&self) -> String {
        match self {
            Self::Nil => "None".to_string(),
            Self::Bool(true) => "True".to_string(),
            Self::Bool(false) => "False".to_string(),
            Self::Int(n) => n.to_string(),
            Self::Float(x) => py_repr_float(*x),
            Self::Str(s) => py_repr_str(s),
            Self::Ref { kind, tag, address } => {
                format!("{{'type': {kind}, 'tag': {tag}, 'address': {address}}}")
            }
        }
    }

    fn same_key(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => a == b,
            (Self::Int(a), Self::Float(b)) | (Self::Float(b), Self::Int(a)) => {
                (*a as f64) == *b && b.fract() == 0.0 && (*b as i64) == *a
            }
            (Self::Str(a), Self::Str(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LuaTable {
    pub entries: Vec<(LuaValue, LuaValue)>,
}

impl LuaTable {
    pub fn insert(&mut self, key: LuaValue, value: LuaValue) {
        match self.entries.iter_mut().find(|(k, _)| k.same_key(&key)) {
            Some(entry) => entry.1 = value,
            None => self.entries.push((key, value)),
        }
    }

    pub fn get(&self, name: &str) -> Option<&LuaValue> {
        self.entries
            .iter()
            .find(|(k, _)| matches!(k, LuaValue::Str(s) if s == name))
            .map(|(_, v)| v)
    }

    pub fn to_json(&self) -> Value {
        Value::Array(
            self.entries
                .iter()
                .map(|(k, v)| json!([k.to_json(), v.to_json()]))
                .collect(),
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Const {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Tag(u8),
}

impl Const {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Nil => Value::Null,
            Self::Bool(b) => json!(b),
            Self::Int(n) => json!(n),
            Self::Float(x) => json!(x),
            Self::Str(s) => json!(s),
            Self::Tag(t) => json!(format!("<t{t}>")),
        }
    }

    pub fn repr(&self) -> String {
        match self {
            Self::Nil => "None".to_string(),
            Self::Bool(true) => "True".to_string(),
            Self::Bool(false) => "False".to_string(),
            Self::Int(n) => n.to_string(),
            Self::Float(x) => py_repr_float(*x),
            Self::Str(s) => py_repr_str(s),
            Self::Tag(t) => py_repr_str(&format!("<t{t}>")),
        }
    }

    pub fn is_str(&self, name: &str) -> bool {
        matches!(self, Self::Str(s) if s == name)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Proto {
    pub address: u64,
    pub code_address: u64,
    pub code_size: i64,
    pub k_address: u64,
    pub k_size: i64,
    pub consts: Vec<Const>,
    pub max_stack: u8,
}

impl Proto {
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.consts.iter().position(|c| c.is_str(name))
    }
}

fn bytes_at<const N: usize>(buf: &[u8], offset: u64) -> Result<[u8; N], Fault> {
    usize::try_from(offset)
        .ok()
        .and_then(|start| buf.get(start..start.checked_add(N)?))
        .and_then(|slice| slice.try_into().ok())
        .ok_or_else(|| {
            Fault::structure(format!(
                "unpack_from requires a buffer of at least {} bytes at offset {offset} (actual buffer size is {})",
                N,
                buf.len()
            ))
        })
}

pub fn u16_at(buf: &[u8], offset: u64) -> Result<u16, Fault> {
    bytes_at::<2>(buf, offset).map(u16::from_le_bytes)
}

pub fn u32_at(buf: &[u8], offset: u64) -> Result<u32, Fault> {
    bytes_at::<4>(buf, offset).map(u32::from_le_bytes)
}

pub fn i32_at(buf: &[u8], offset: u64) -> Result<i32, Fault> {
    bytes_at::<4>(buf, offset).map(i32::from_le_bytes)
}

pub fn u64_at(buf: &[u8], offset: u64) -> Result<u64, Fault> {
    bytes_at::<8>(buf, offset).map(u64::from_le_bytes)
}

fn byte_at(buf: &[u8], offset: usize) -> Result<u8, Fault> {
    buf.get(offset)
        .copied()
        .ok_or_else(|| Fault::unexpected(PyClass::IndexError, "index out of range"))
}

fn address(value: i128) -> Result<u64, Fault> {
    u64::try_from(value).map_err(|_| Fault::runtime(format!("unreadable memory at {value:#x}")))
}

pub fn exported_address(mem: &mut DeviceMemory<'_>, base: u64, wanted: &str) -> Result<u64, Fault> {
    let head = mem.read(base, 4096)?;
    let phoff = u64_at(&head, 32)?;
    let entsize = u64::from(u16_at(&head, 54)?);
    let count = u64::from(u16_at(&head, 56)?);
    let mut phdrs = Vec::new();
    for i in 0..count {
        let at = phoff
            .checked_add(i * entsize)
            .ok_or_else(|| Fault::structure("offset out of range"))?;
        let phdr = bytes_at::<{ PHDR as usize }>(&head, at)?;
        let p_type = u32_at(&phdr, 0)?;
        let p_vaddr = u64_at(&phdr, 16)?;
        let p_memsz = u64_at(&phdr, 40)?;
        phdrs.push((p_type, p_vaddr, p_memsz));
    }
    let Some(&(_, vaddr, memsz)) = phdrs.iter().find(|p| p.0 == PT_DYNAMIC) else {
        return Err(Fault::unexpected(PyClass::StopIteration, ""));
    };
    let block = mem.read(
        checked_add(base, vaddr)?,
        i64::try_from(memsz).unwrap_or(i64::MAX),
    )?;
    let mut tags: BTreeMap<u64, u64> = BTreeMap::new();
    for pos in (0..block.len() as u64).step_by(16) {
        let tag = u64_at(&block, pos)?;
        let val = u64_at(&block, pos + 8)?;
        if tag == 0 {
            break;
        }
        tags.insert(tag, val);
    }
    let absolute = |value: u64| -> Result<u64, Fault> {
        if value >= base {
            Ok(value)
        } else {
            checked_add(base, value)
        }
    };
    let tag = |key: u64| -> Result<u64, Fault> {
        tags.get(&key).copied().ok_or_else(|| Fault::Unexpected {
            class: PyClass::KeyError,
            arg: key.to_string(),
        })
    };
    let hash = mem.read(absolute(tag(DT_HASH)?)?, 8)?;
    let nsyms = u64::from(u32_at(&hash, 4)?);
    let symtab = absolute(tag(DT_SYMTAB)?)?;
    let strtab = absolute(tag(DT_STRTAB)?)?;
    let strsz = i64::try_from(tag(DT_STRSZ)?).unwrap_or(i64::MAX);
    let symbols_size = i64::try_from(nsyms * SYMBOL).unwrap_or(i64::MAX);
    mem.prefetch(&[(symtab, symbols_size), (strtab, strsz)])?;
    let symbols = mem.read(symtab, symbols_size)?;
    let strings = mem.read(strtab, strsz)?;
    for i in 0..nsyms {
        let at = i * SYMBOL;
        let name_off = u64::from(u32_at(&symbols, at)?);
        let section = u16_at(&symbols, at + 6)?;
        let value = u64_at(&symbols, at + 8)?;
        u64_at(&symbols, at + 16)?;
        let name_off = name_off as usize;
        if section != 0 && name_off < strings.len() {
            let end = strings[name_off..]
                .iter()
                .position(|&b| b == 0)
                .map_or(strings.len() - 1, |p| name_off + p);
            let name = strings.get(name_off..end.max(name_off)).unwrap_or_default();
            if name == wanted.as_bytes() {
                return checked_add(base, value);
            }
        }
    }
    Err(Fault::unsupported(format!("export {wanted} not found")))
}

fn bl_target(word: u32, pc: i128) -> Option<i128> {
    if word >> 26 != 0b10_0101 {
        return None;
    }
    let mut imm = i128::from(word & 0x3FF_FFFF);
    if imm & 0x200_0000 != 0 {
        imm -= 0x400_0000;
    }
    Some(pc + imm * 4)
}

fn words_at(mem: &mut DeviceMemory<'_>, addr: u64, count: usize) -> Result<Vec<u32>, Fault> {
    let raw = mem.read(addr, (count * 4) as i64)?;
    Ok(raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect())
}

fn global_slot(mem: &mut DeviceMemory<'_>, getter: u64) -> Result<u64, Fault> {
    let words = words_at(mem, getter, 12)?;
    let mut page: BTreeMap<u32, i128> = BTreeMap::new();
    for (i, &w) in words.iter().enumerate() {
        let pc = i128::from(getter) + i as i128 * 4;
        if w & 0x9F00_0000 == 0x9000_0000 {
            let mut imm = i128::from(((w >> 5) & 0x7FFFF) << 2 | ((w >> 29) & 3));
            if imm & (1 << 20) != 0 {
                imm -= 1 << 21;
            }
            page.insert(w & 31, (pc & !0xFFF) + (imm << 12));
        } else if w & 0xFFC0_0000 == 0xF940_0000 {
            let rn = (w >> 5) & 31;
            if let Some(&base) = page.get(&rn) {
                return address(base + i128::from((w >> 10) & 0xFFF) * 8);
            }
        }
    }
    Err(Fault::unsupported("cannot decode the Lua state getter"))
}

pub fn locate_lua_state(mem: &mut DeviceMemory<'_>) -> Result<u64, Fault> {
    let base = mem.module_base("libigame.so")?;
    let function = exported_address(mem, base, "igame_getLuaState")?;
    let words = words_at(mem, function, 16)?;
    let calls: Vec<i128> = words
        .iter()
        .enumerate()
        .filter_map(|(i, &w)| bl_target(w, i128::from(function) + i as i128 * 4))
        .collect();
    if calls.len() < 2 {
        return Err(Fault::unsupported(
            "igame_getLuaState has an unexpected shape",
        ));
    }
    let slot = global_slot(mem, address(calls[1])?)?;
    let pointer = mem.u64(slot)?;
    let engine = mem.u64(pointer)?;
    let middle = mem.u64(checked_add(engine, 8)?)?;
    let state = mem.u64(checked_add(middle, 8)?)?;
    let tag = mem.read(checked_add(state, 8)?, 1)?;
    if byte_at(&tag, 0)? & 15 != LUA_TTHREAD {
        return Err(Fault::unsupported("the located Lua state is not a thread"));
    }
    Ok(state)
}

pub fn string(mem: &mut DeviceMemory<'_>, addr: u64) -> Result<String, Fault> {
    let head = mem.read(addr, 24)?;
    let size = if byte_at(&head, 8)? & 63 == LUA_TSTRING {
        u64::from(byte_at(&head, 11)?)
    } else {
        u64_at(&head, 16)?
    };
    if size > MAX_STRING {
        return Err(Fault::value("invalid string length"));
    }
    let raw = mem.read(checked_add(addr, 24)?, size as i64)?;
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

pub fn value(mem: &mut DeviceMemory<'_>, data: u64, tag: u8) -> Result<LuaValue, Fault> {
    Ok(match tag & 15 {
        0 => LuaValue::Nil,
        LUA_TSTRING => LuaValue::Str(string(mem, data)?),
        LUA_TNUMBER if tag & 16 != 0 => LuaValue::Float(f64::from_bits(data)),
        LUA_TNUMBER => LuaValue::Int(data as i64),
        1 => LuaValue::Bool(tag & 16 != 0),
        kind => LuaValue::Ref {
            kind,
            tag,
            address: data,
        },
    })
}

pub fn table(mem: &mut DeviceMemory<'_>, addr: u64, arrays: bool) -> Result<LuaTable, Fault> {
    let head = mem.read(addr, 56)?;
    if byte_at(&head, 8)? & 15 != LUA_TTABLE {
        return Err(Fault::value("not a table"));
    }
    let lsize = byte_at(&head, 11)?;
    let asize = u32_at(&head, 12)?;
    let array = u64_at(&head, 16)?;
    let node = u64_at(&head, 24)?;
    if lsize > MAX_TABLE_LSIZE || asize > MAX_TABLE_ASIZE {
        return Err(Fault::value("implausible table size"));
    }
    let mut out = LuaTable::default();
    if arrays && array != 0 && asize != 0 {
        let raw = mem.read(array, i64::from(asize) * TVALUE as i64)?;
        for i in 0..asize as usize {
            let tag = byte_at(&raw, i * TVALUE + 8)?;
            if tag & 15 != 0 {
                let data = u64_at(&raw, (i * TVALUE) as u64)?;
                let item = value(mem, data, tag)?;
                out.insert(LuaValue::Int(i as i64 + 1), item);
            }
        }
    }
    let nodes = 1usize << lsize;
    let raw = mem.read(node, (nodes * NODE) as i64)?;
    let mut strings = Vec::new();
    for i in 0..nodes {
        let o = i * NODE;
        let (vt, kt) = (byte_at(&raw, o + 8)?, byte_at(&raw, o + 9)?);
        if vt & 15 != 0 && kt & 15 == LUA_TSTRING {
            strings.push((u64_at(&raw, (o + 16) as u64)?, STRING_PREFETCH));
        }
        if vt & 15 == LUA_TSTRING {
            strings.push((u64_at(&raw, o as u64)?, STRING_PREFETCH));
        }
    }
    mem.prefetch(&strings)?;
    for i in 0..nodes {
        let o = i * NODE;
        let (vt, kt) = (byte_at(&raw, o + 8)?, byte_at(&raw, o + 9)?);
        if vt & 15 == 0 || !matches!(kt & 15, LUA_TNUMBER | LUA_TSTRING) {
            continue;
        }
        let key = value(mem, u64_at(&raw, (o + 16) as u64)?, kt);
        let entry = key.and_then(|key| Ok((key, value(mem, u64_at(&raw, o as u64)?, vt)?)));
        match entry {
            Ok((key, item)) => out.insert(key, item),
            Err(fault) if fault.is_class(&READ_ERRORS) => continue,
            Err(fault) => return Err(fault),
        }
    }
    Ok(out)
}

pub fn find_function(
    mem: &mut DeviceMemory<'_>,
    start: &LuaTable,
    name: &str,
) -> Result<Option<LuaValue>, Fault> {
    let mut seen: HashSet<u64> = HashSet::new();
    let mut level = vec![start.clone()];
    for _ in 0..MAX_PARENT_DEPTH {
        let mut parents = Vec::new();
        for current in &level {
            if let Some(found) = current.get(name) {
                if found.ref_kind() == Some(LUA_TFUNCTION) {
                    return Ok(Some(found.clone()));
                }
            }
            for key in PARENT_KEYS {
                let Some(parent) = current.get(key) else {
                    continue;
                };
                if parent.ref_kind() != Some(LUA_TTABLE) {
                    continue;
                }
                let Some(at) = parent.address() else {
                    continue;
                };
                if !seen.insert(at) {
                    continue;
                }
                match table(mem, at, true) {
                    Ok(parent_table) => parents.push(parent_table),
                    Err(fault) if fault.is_class(&READ_ERRORS) => continue,
                    Err(fault) => return Err(fault),
                }
            }
        }
        if parents.is_empty() {
            return Ok(None);
        }
        level = parents;
    }
    Ok(None)
}

pub fn proto_at(mem: &mut DeviceMemory<'_>, proto_addr: u64) -> Result<Proto, Fault> {
    let head = mem.read(proto_addr, 128)?;
    let nk = i32_at(&head, 20)?;
    let ncode = i32_at(&head, 24)?;
    let k_addr = u64_at(&head, 56)?;
    let code_addr = u64_at(&head, 64)?;
    let max_stack = byte_at(&head, 12)?;
    let raw = mem.read(k_addr, i64::from(nk) * TVALUE as i64)?;
    let count = usize::try_from(nk).unwrap_or(0);
    let mut strings = Vec::new();
    for i in 0..count {
        if byte_at(&raw, i * TVALUE + 8)? & 15 == LUA_TSTRING {
            strings.push((u64_at(&raw, (i * TVALUE) as u64)?, STRING_PREFETCH));
        }
    }
    mem.prefetch(&strings)?;
    let mut consts = Vec::with_capacity(count);
    for i in 0..count {
        let tag = byte_at(&raw, i * TVALUE + 8)?;
        let data = u64_at(&raw, (i * TVALUE) as u64)?;
        if matches!(tag & 15, 0 | 1 | LUA_TNUMBER | LUA_TSTRING) {
            match value(mem, data, tag) {
                Ok(item) => {
                    consts.push(match item {
                        LuaValue::Nil => Const::Nil,
                        LuaValue::Bool(b) => Const::Bool(b),
                        LuaValue::Int(n) => Const::Int(n),
                        LuaValue::Float(x) => Const::Float(x),
                        LuaValue::Str(s) => Const::Str(s),
                        LuaValue::Ref { .. } => Const::Tag(tag & 15),
                    });
                    continue;
                }
                Err(fault) if fault.is_class(&READ_ERRORS) => {}
                Err(fault) => return Err(fault),
            }
        }
        consts.push(Const::Tag(tag & 15));
    }
    Ok(Proto {
        address: proto_addr,
        code_address: code_addr,
        code_size: i64::from(ncode),
        k_address: k_addr,
        k_size: i64::from(nk),
        consts,
        max_stack,
    })
}

pub fn closure_proto(mem: &mut DeviceMemory<'_>, closure_address: u64) -> Result<Proto, Fault> {
    let raw = mem.read(closure_address, 40)?;
    proto_at(mem, u64_at(&raw, 24)?)
}

pub fn code(mem: &mut DeviceMemory<'_>, proto: &Proto) -> Result<Vec<u32>, Fault> {
    let size = usize::try_from(proto.code_size)
        .map_err(|_| Fault::structure("bad char in struct format"))?;
    words_at(mem, proto.code_address, size)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LuaState {
    pub l: u64,
    pub globals_addr: u64,
}

fn reference(value: Option<&LuaValue>, key: &str) -> Result<u64, Fault> {
    match value {
        None => Err(Fault::key(key)),
        Some(item) => item
            .address()
            .ok_or_else(|| Fault::type_error(format!("{} indices must be integers", item.repr()))),
    }
}

impl LuaState {
    pub fn new(mem: &mut DeviceMemory<'_>) -> Result<Self, Fault> {
        let l = locate_lua_state(mem)?;
        let g = mem.u64(checked_add(l, 24)?)?;
        let registry = mem.u64(checked_add(g, 64)?)?;
        let array = mem.u64(checked_add(registry, 16)?)?;
        let globals_addr = mem.u64(checked_add(array, 16)?)?;
        let globals = table(mem, globals_addr, false)?;
        let version = globals.get("_VERSION");
        match version {
            Some(LuaValue::Str(text)) if text.starts_with("Lua 5.4") => {}
            other => {
                let shown = other.map_or_else(|| "None".to_string(), LuaValue::repr);
                return Err(Fault::unsupported(format!(
                    "unexpected Lua version {shown}"
                )));
            }
        }
        Ok(Self { l, globals_addr })
    }

    pub fn module(&self, mem: &mut DeviceMemory<'_>, name: &str) -> Result<LuaTable, Fault> {
        let globals = table(mem, self.globals_addr, false)?;
        let package = reference(globals.get("package"), "package")?;
        let package_table = table(mem, package, false)?;
        let loaded = reference(package_table.get("loaded"), "loaded")?;
        let loaded_table = table(mem, loaded, false)?;
        let Some(module) = loaded_table.get(name) else {
            return Err(Fault::unsupported(format!(
                "Lua module {name} is not loaded"
            )));
        };
        let at = reference(Some(module), name)?;
        table(mem, at, true)
    }
}
