use super::luastate::Const;

pub const OPS: [&str; 83] = [
    "MOVE",
    "LOADI",
    "LOADF",
    "LOADK",
    "LOADKX",
    "LOADFALSE",
    "LFALSESKIP",
    "LOADTRUE",
    "LOADNIL",
    "GETUPVAL",
    "SETUPVAL",
    "GETTABUP",
    "GETTABLE",
    "GETI",
    "GETFIELD",
    "SETTABUP",
    "SETTABLE",
    "SETI",
    "SETFIELD",
    "NEWTABLE",
    "SELF",
    "ADDI",
    "ADDK",
    "SUBK",
    "MULK",
    "MODK",
    "POWK",
    "DIVK",
    "IDIVK",
    "BANDK",
    "BORK",
    "BXORK",
    "SHRI",
    "SHLI",
    "ADD",
    "SUB",
    "MUL",
    "MOD",
    "POW",
    "DIV",
    "IDIV",
    "BAND",
    "BOR",
    "BXOR",
    "SHL",
    "SHR",
    "MMBIN",
    "MMBINI",
    "MMBINK",
    "UNM",
    "BNOT",
    "NOT",
    "LEN",
    "CONCAT",
    "CLOSE",
    "TBC",
    "JMP",
    "EQ",
    "LT",
    "LE",
    "EQK",
    "EQI",
    "LTI",
    "LEI",
    "GTI",
    "GEI",
    "TEST",
    "TESTSET",
    "CALL",
    "TAILCALL",
    "RETURN",
    "RETURN0",
    "RETURN1",
    "FORLOOP",
    "FORPREP",
    "TFORPREP",
    "TFORCALL",
    "TFORLOOP",
    "SETLIST",
    "CLOSURE",
    "VARARG",
    "VARARGPREP",
    "EXTRAARG",
];

const SBX: i64 = 65535;
const SJ: i64 = (1 << 24) - 1;

pub fn op(name: &str) -> u64 {
    OPS.iter()
        .position(|candidate| *candidate == name)
        .unwrap_or_else(|| panic!("unknown Lua opcode {name}")) as u64
}

fn field(value: i64) -> u64 {
    value as u64
}

pub fn abc(name: &str, a: i64, b: i64, c: i64, k: i64) -> u64 {
    op(name) | (field(a) << 7) | (field(k) << 15) | (field(b) << 16) | (field(c) << 24)
}

pub fn abx(name: &str, a: i64, bx: i64) -> u64 {
    op(name) | (field(a) << 7) | (field(bx) << 15)
}

pub fn asbx(name: &str, a: i64, sbx: i64) -> u64 {
    op(name) | (field(a) << 7) | (field(sbx + SBX) << 15)
}

pub fn sj(name: &str, offset: i64) -> u64 {
    op(name) | (field(offset + SJ) << 7)
}

fn repr(consts: &[Const], index: u64) -> Option<String> {
    usize::try_from(index)
        .ok()
        .and_then(|i| consts.get(i))
        .map(Const::repr)
}

pub fn disassemble(words: &[u64], consts: &[Const]) -> Vec<String> {
    words
        .iter()
        .enumerate()
        .map(|(i, &w)| {
            let o = w & 127;
            let a = (w >> 7) & 255;
            let k = (w >> 15) & 1;
            let b = (w >> 16) & 255;
            let c = (w >> 24) & 255;
            let bx = w >> 15;
            let name = OPS
                .get(o as usize)
                .map_or_else(|| format!("OP{o}"), |n| (*n).to_string());
            let extra = match name.as_str() {
                "LOADK" => repr(consts, bx).unwrap_or_default(),
                "GETFIELD" | "GETTABUP" => repr(consts, c).unwrap_or_default(),
                "SELF" if k != 0 => repr(consts, c).unwrap_or_default(),
                "LOADI" => (bx as i64 - SBX).to_string(),
                "JMP" => format!("-> {}", i as i64 + 1 + (w >> 7) as i64 - SJ),
                _ => String::new(),
            };
            format!("{i:>3} {name:<9} A={a:<3} B={b:<3} C={c:<3} k={k} {extra}")
        })
        .collect()
}
