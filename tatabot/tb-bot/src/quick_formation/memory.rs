use std::collections::{BTreeSet, HashMap};

use super::{py_repr_str, Fault, PyClass, QuickDeployError, RootShell};

pub const PACKAGE: &str = "com.farlightgames.pgame.gp.vn";
pub const DEFAULT_SU: &str = "su -c";
pub const SU_FALLBACKS: [&str; 2] = ["su 0 sh -c", "su root -c"];
pub const PAGE: u64 = 4096;
pub const MAX_READ: u64 = 1 << 24;
pub const MAX_WRITE: usize = 1 << 16;
const ANSWER_CHARS: usize = 120;
const READ_AHEAD: u64 = 3;
const RUNS_PER_CALL: usize = 30;
const PAGES_PER_CALL: u64 = 32;
const WRITE_CHUNK: usize = 96;
const WORD: u64 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapEntry {
    pub start: u64,
    pub end: u64,
    pub offset: u64,
    pub perms: String,
    pub path: String,
}

fn parse_maps(maps: &str, out: &mut Vec<MapEntry>) -> Result<(), Fault> {
    for line in py_splitlines(maps) {
        let parts = py_split(line);
        if parts.len() < 3 || !parts[0].contains('-') {
            continue;
        }
        let bounds: Vec<&str> = parts[0].split('-').collect();
        if bounds.len() != 2 {
            return Err(Fault::value("too many values to unpack (expected 2)"));
        }
        let start = parse_hex_int(bounds[0])?;
        let end = parse_hex_int(bounds[1])?;
        let offset = parse_hex_int(parts[2])?;
        out.push(MapEntry {
            start,
            end,
            offset,
            perms: parts[1].to_string(),
            path: parts.get(5).copied().unwrap_or_default().to_string(),
        });
    }
    Ok(())
}

pub struct DeviceMemory<'a> {
    shell: Box<dyn RootShell + 'a>,
    pub package: String,
    su: String,
    pub pid: u64,
    maps: Vec<MapEntry>,
    pages: HashMap<u64, Vec<u8>>,
}

pub fn text(out: &[u8]) -> String {
    String::from_utf8_lossy(out).into_owned()
}

fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r'
            | '\x0b'
            | '\x0c'
            | '\x1c'
            | '\x1d'
            | '\x1e'
            | '\u{85}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

pub fn py_splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if is_line_break(c) {
            lines.push(&text[start..at]);
            let mut next = at + c.len_utf8();
            if c == '\r' {
                if let Some(&(lf, '\n')) = chars.peek() {
                    chars.next();
                    next = lf + 1;
                }
            }
            start = next;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

pub fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

pub fn py_split(text: &str) -> Vec<&str> {
    text.split(is_py_space).filter(|s| !s.is_empty()).collect()
}

fn looks_like_maps(text: &str) -> bool {
    text.split('\n').any(|line| {
        let Some((start, rest)) = line.split_once('-') else {
            return false;
        };
        let hex = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        let end_len = rest
            .bytes()
            .take_while(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
            .count();
        hex(start) && end_len > 0 && rest[end_len..].starts_with(' ')
    })
}

pub fn parse_hex_int(text: &str) -> Result<u64, Fault> {
    u64::from_str_radix(text, 16).map_err(|_| {
        Fault::value(format!(
            "invalid literal for int() with base 16: {}",
            py_repr_str(text)
        ))
    })
}

pub fn from_hex(text: &str) -> Result<Vec<u8>, Fault> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(Fault::value(
            "non-hexadecimal number found in fromhex() arg",
        ));
    }
    bytes
        .chunks(2)
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|s| u8::from_str_radix(s, 16).ok())
                .ok_or_else(|| Fault::value("non-hexadecimal number found in fromhex() arg"))
        })
        .collect()
}

pub fn to_hex(data: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len() * 2);
    for byte in data {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 15) as usize] as char);
    }
    out
}

pub fn b64encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn checked_add(addr: u64, offset: u64) -> Result<u64, Fault> {
    addr.checked_add(offset)
        .ok_or_else(|| Fault::runtime(format!("unreadable memory at {addr:#x}")))
}

impl<'a> DeviceMemory<'a> {
    pub fn new(shell: impl RootShell + 'a, package: &str, su: &str) -> Self {
        Self {
            shell: Box::new(shell),
            package: package.to_string(),
            su: su.to_string(),
            pid: 0,
            maps: Vec::new(),
            pages: HashMap::new(),
        }
    }

    pub fn su(&self) -> &str {
        &self.su
    }

    pub fn set_su(&mut self, su: &str) {
        self.su = su.to_string();
    }

    pub fn maps(&self) -> &[MapEntry] {
        &self.maps
    }

    fn call(&self, command: &str) -> Result<String, Fault> {
        self.shell
            .shell(command)
            .map(|out| text(&out))
            .map_err(|error| Fault::Device(error.to_string()))
    }

    fn root(&self, command: &str) -> Result<String, Fault> {
        self.call(&format!("{} \"{command}\"", self.su))
    }

    fn read_maps(&mut self, pid: u64) -> Result<String, Fault> {
        let mut forms: Vec<String> = Vec::new();
        for su in std::iter::once(self.su.as_str()).chain(SU_FALLBACKS) {
            if !forms.iter().any(|f| f == su) {
                forms.push(su.to_string());
            }
        }
        let mut answers = Vec::new();
        for su in forms {
            let maps = self.call(&format!("{su} \"cat /proc/{pid}/maps\""))?;
            if looks_like_maps(&maps) {
                self.su = su;
                return Ok(maps);
            }
            let stripped: String = maps
                .trim_matches(is_py_space)
                .chars()
                .take(ANSWER_CHARS)
                .collect();
            let shown = if stripped.is_empty() {
                "(empty)".to_string()
            } else {
                stripped
            };
            answers.push(format!("{} -> {shown}", py_repr_str(&su)));
        }
        Err(Fault::Quick(QuickDeployError::RootUnavailable(format!(
            "cannot read /proc/<pid>/maps as root (is su available?): {}",
            answers.join("; ")
        ))))
    }

    pub fn run_root(&self, command: &str) -> Result<String, Fault> {
        self.root(command)
    }

    pub fn attach(&mut self) -> Result<u64, Fault> {
        let out = self.call(&format!("pidof {}", self.package))?;
        let Some(first) = py_split(out.trim_matches(is_py_space)).first().copied() else {
            return Err(Fault::Quick(QuickDeployError::GameNotRunning(format!(
                "{} is not running",
                self.package
            ))));
        };
        let pid: u64 = first.parse().map_err(|_| {
            Fault::value(format!(
                "invalid literal for int() with base 10: {}",
                py_repr_str(first)
            ))
        })?;
        if pid == self.pid && !self.maps.is_empty() {
            return Ok(pid);
        }
        let maps = self.read_maps(pid)?;
        self.pages.clear();
        self.pid = pid;
        self.maps.clear();
        parse_maps(&maps, &mut self.maps)?;
        Ok(pid)
    }

    pub fn module_base(&self, name: &str) -> Result<u64, Fault> {
        let suffix = format!("/{name}");
        let size = |m: &MapEntry| i128::from(m.end) - i128::from(m.start);
        let mut best: Option<&MapEntry> = None;
        for entry in &self.maps {
            if entry.path.ends_with(&suffix)
                && entry.offset == 0
                && best.is_none_or(|b| size(entry) < size(b))
            {
                best = Some(entry);
            }
        }
        best.map(|entry| entry.start).ok_or_else(|| {
            Fault::Quick(QuickDeployError::GameNotRunning(format!(
                "{name} is not mapped"
            )))
        })
    }

    fn fetch_pages(&mut self, pages: impl IntoIterator<Item = u64>) -> Result<(), Fault> {
        let missing: BTreeSet<u64> = pages
            .into_iter()
            .filter(|p| !self.pages.contains_key(p))
            .collect();
        let mut runs: Vec<(u64, u64)> = Vec::new();
        for page in missing {
            match runs.last_mut() {
                Some((start, count)) if Some(page) == start.checked_add(*count * PAGE) => {
                    *count += 1;
                }
                _ => runs.push((page, 1)),
            }
        }
        let mut batches: Vec<Vec<(u64, u64)>> = Vec::new();
        let mut pages_in_batch = 0;
        for run in runs {
            let full = batches.last().is_none_or(|b| {
                pages_in_batch + run.1 > PAGES_PER_CALL || b.len() >= RUNS_PER_CALL
            });
            if full {
                batches.push(Vec::new());
                pages_in_batch = 0;
            }
            if let Some(batch) = batches.last_mut() {
                batch.push(run);
            }
            pages_in_batch += run.1;
        }
        for batch in batches {
            let command = batch
                .iter()
                .map(|(base, count)| {
                    format!(
                        "echo @{base:x}; dd if=/proc/{}/mem bs={PAGE} skip={} count={count} \
                         2>/dev/null | od -An -v -tx1",
                        self.pid,
                        base / PAGE
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            let answer = self.root(&command)?;
            let mut current: Option<u64> = None;
            let mut chunks: HashMap<u64, String> = HashMap::new();
            for line in py_splitlines(&answer) {
                if let Some(marker) = line.strip_prefix('@') {
                    let at = parse_hex_int(marker)?;
                    current = Some(at);
                    chunks.insert(at, String::new());
                } else if let Some(at) = current {
                    let entry = chunks.entry(at).or_default();
                    entry.extend(line.chars().filter(|c| !is_py_space(*c)));
                }
            }
            for (base, count) in batch {
                let data = from_hex(chunks.get(&base).map_or("", String::as_str))?;
                for k in 0..count {
                    let from = (k * PAGE) as usize;
                    let to = from + PAGE as usize;
                    if to <= data.len() {
                        self.pages.insert(base + k * PAGE, data[from..to].to_vec());
                    }
                }
            }
        }
        Ok(())
    }

    pub fn prefetch(&mut self, ranges: &[(u64, i64)]) -> Result<(), Fault> {
        let mut pages = BTreeSet::new();
        for &(addr, size) in ranges {
            let size = u64::try_from(size.max(1)).unwrap_or(1);
            if size > MAX_READ {
                return Err(Fault::runtime(format!(
                    "read of {size} bytes at {addr:#x} is too large"
                )));
            }
            let end = checked_add(addr, size)?;
            let mut page = Some(addr - addr % PAGE);
            while let Some(current) = page.filter(|p| *p < end) {
                pages.insert(current);
                page = current.checked_add(PAGE);
            }
        }
        self.fetch_pages(pages)
    }

    pub fn read(&mut self, addr: u64, size: i64) -> Result<Vec<u8>, Fault> {
        let mut size = u64::try_from(size).unwrap_or(0);
        if size > MAX_READ {
            return Err(Fault::runtime(format!(
                "read of {size} bytes at {addr:#x} is too large"
            )));
        }
        checked_add(addr, size)?;
        let mut addr = addr;
        let mut out = Vec::with_capacity(size as usize);
        while size > 0 {
            let page = addr - addr % PAGE;
            if !self.pages.contains_key(&page) {
                let ahead: Vec<u64> = (0..=READ_AHEAD)
                    .filter_map(|i| page.checked_add(i * PAGE))
                    .collect();
                self.fetch_pages(ahead)?;
                if !self.pages.contains_key(&page) {
                    self.fetch_pages([page])?;
                }
            }
            let Some(data) = self.pages.get(&page) else {
                return Err(Fault::runtime(format!("unreadable memory at {addr:#x}")));
            };
            let offset = addr - page;
            let take = size.min(PAGE - offset);
            out.extend_from_slice(&data[offset as usize..(offset + take) as usize]);
            addr += take;
            size -= take;
        }
        Ok(out)
    }

    pub fn u64(&mut self, addr: u64) -> Result<u64, Fault> {
        let raw = self.read(addr, 8)?;
        Ok(u64::from_le_bytes(
            raw.try_into().map_err(|_| Fault::structure("short read"))?,
        ))
    }

    fn mapped(&self, addr: u64, len: u64) -> bool {
        let Some(end) = addr.checked_add(len) else {
            return false;
        };
        self.maps.iter().any(|m| addr >= m.start && end <= m.end)
    }

    fn refresh_maps(&mut self) -> bool {
        let Ok(maps) = self.read_maps(self.pid) else {
            return false;
        };
        let mut fresh = Vec::new();
        if parse_maps(&maps, &mut fresh).is_err() {
            return false;
        }
        self.maps = fresh;
        true
    }

    fn mapped_after_refresh(&mut self, addr: u64, len: u64) -> bool {
        self.mapped(addr, len) || (self.refresh_maps() && self.mapped(addr, len))
    }

    pub fn write(&mut self, addr: u64, data: &[u8]) -> Result<(), Fault> {
        if !addr.is_multiple_of(WORD) || !(data.len() as u64).is_multiple_of(WORD) {
            return Err(Fault::value("writes must be 4-byte aligned"));
        }
        if data.len() > MAX_WRITE || !self.mapped_after_refresh(addr, data.len() as u64) {
            return Err(Fault::unexpected(
                PyClass::RuntimeError,
                format!(
                    "refusing to write {} bytes at {addr:#x} outside the mapped memory",
                    data.len()
                ),
            ));
        }
        for (i, chunk) in data.chunks(WRITE_CHUNK).enumerate() {
            let at = addr + (i * WRITE_CHUNK) as u64;
            self.root(&format!(
                "echo {} | base64 -d | dd of=/proc/{}/mem bs=4 seek={} conv=notrunc 2>/dev/null",
                b64encode(chunk),
                self.pid,
                at / WORD
            ))?;
        }
        let end = checked_add(addr, data.len() as u64)?;
        let mut page = Some(addr - addr % PAGE);
        while let Some(current) = page.filter(|p| *p < end) {
            self.pages.remove(&current);
            page = current.checked_add(PAGE);
        }
        if self.read(addr, data.len() as i64)? != data {
            return Err(Fault::runtime(format!(
                "memory write at {addr:#x} did not stick"
            )));
        }
        Ok(())
    }
}
