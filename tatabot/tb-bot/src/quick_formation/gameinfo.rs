use std::cmp::Ordering;

use tracing::debug;

use super::memory::{is_py_space, DeviceMemory};

type VersionTexts = (Option<String>, Option<(String, String)>);

pub const VERIFIED_VERSIONS: [&str; 3] = ["0.51.1", "0.52.1", "0.53.1"];
const UNKNOWN: &str = "không rõ";
const APK_KEY: &str = "versionName=";
const CATALOG: &str = "CombineLpakCatalog.";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GameVersion {
    pub apk: Option<String>,
    pub resource: Option<String>,
    pub build: Option<String>,
}

fn truthy(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|s| !s.is_empty())
}

impl GameVersion {
    pub fn name(&self) -> String {
        truthy(&self.resource)
            .or(truthy(&self.apk))
            .unwrap_or(UNKNOWN)
            .to_string()
    }

    pub fn verified(&self) -> bool {
        VERIFIED_VERSIONS.contains(&self.name().as_str())
    }

    pub fn describe(&self) -> String {
        let name = self.name();
        let mut extra = Vec::new();
        if let Some(apk) = truthy(&self.apk) {
            if apk != name {
                extra.push(format!("APK {apk}"));
            }
        }
        if let Some(build) = truthy(&self.build) {
            extra.push(format!("bản tài nguyên {build}"));
        }
        if extra.is_empty() {
            name
        } else {
            format!("{name} ({})", extra.join(", "))
        }
    }
}

pub fn verified_text() -> String {
    VERIFIED_VERSIONS.join(", ")
}

pub fn parse_apk_version(dumpsys_text: &str) -> Option<String> {
    let mut rest = dumpsys_text;
    while let Some(at) = rest.find(APK_KEY) {
        let tail = &rest[at + APK_KEY.len()..];
        let value: String = tail.chars().take_while(|c| !is_py_space(*c)).collect();
        if !value.is_empty() {
            return Some(value);
        }
        rest = tail;
    }
    None
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn version_tail(text: &str) -> Option<(String, String, usize)> {
    let mut tokens: Vec<&str> = Vec::new();
    let mut at = 0;
    loop {
        let digits = text[at..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len() - at);
        if digits == 0 {
            return None;
        }
        tokens.push(&text[at..at + digits]);
        at += digits;
        if text[at..].starts_with(".bin") && tokens.len() >= 2 {
            let build = tokens.pop().unwrap_or_default().to_string();
            return Some((tokens.join("."), build, at + ".bin".len()));
        }
        if !text[at..].starts_with('.') {
            return None;
        }
        at += 1;
    }
}

fn catalog_at(text: &str) -> Option<(String, String, usize)> {
    let after = text.strip_prefix(CATALOG)?;
    let offset = CATALOG.len();
    for (index, c) in after.char_indices() {
        if !is_word(c) {
            return None;
        }
        let end = index + c.len_utf8();
        if let Some((version, build, used)) = after[end..].strip_prefix("_v").and_then(version_tail)
        {
            return Some((version, build, offset + end + 2 + used));
        }
    }
    None
}

fn compare_numbers(a: &str, b: &str) -> Ordering {
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn compare_versions(a: &(String, String), b: &(String, String)) -> Ordering {
    let left: Vec<&str> = a.0.split('.').collect();
    let right: Vec<&str> = b.0.split('.').collect();
    for (x, y) in left.iter().zip(&right) {
        let order = compare_numbers(x, y);
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len()
        .cmp(&right.len())
        .then_with(|| compare_numbers(&a.1, &b.1))
}

pub fn parse_resource_version(listing: &str) -> Option<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while let Some(offset) = listing[at..].find(CATALOG) {
        let start = at + offset;
        match catalog_at(&listing[start..]) {
            Some((version, build, used)) => {
                found.push((version, build));
                at = start + used;
            }
            None => at = start + 1,
        }
    }
    let mut best: Option<(String, String)> = None;
    for item in found {
        if best
            .as_ref()
            .is_none_or(|b| compare_versions(&item, b) == Ordering::Greater)
        {
            best = Some(item);
        }
    }
    best
}

pub fn detect_game_version(memory: &DeviceMemory<'_>) -> Option<GameVersion> {
    let package = memory.package.clone();
    let read = || -> Result<VersionTexts, super::Fault> {
        let apk = parse_apk_version(
            &memory.run_root(&format!("dumpsys package {package} | grep versionName"))?,
        );
        let resource =
            parse_resource_version(&memory.run_root(&format!("ls /data/data/{package}/files"))?);
        Ok((apk, resource))
    };
    match read() {
        Err(fault) => {
            debug!(
                "Quick deploy: cannot read the game version ({}).",
                fault.repr()
            );
            None
        }
        Ok((None, None)) => None,
        Ok((apk, resource)) => {
            let (resource, build) = resource.map_or((None, None), |(v, b)| (Some(v), Some(b)));
            Some(GameVersion {
                apk,
                resource,
                build,
            })
        }
    }
}
