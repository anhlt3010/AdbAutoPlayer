use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tracing::warn;

use super::{py_repr_str, QuickDeployError};

pub const BASE_MAPPING: &str = include_str!("../../data/tatari_to_tid.json");
pub const OVERRIDE_FILE_NAME: &str = "tatari_to_tid.override.json";
pub const ELEMENTS: [(i64, &str); 5] = [
    (2, "water"),
    (3, "fire"),
    (4, "grass"),
    (5, "lightning"),
    (6, "rock"),
];

#[derive(Debug, Clone)]
pub struct TatariMap {
    base: BTreeMap<String, i64>,
    overrides: BTreeMap<String, i64>,
    override_file: Option<PathBuf>,
}

fn number(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

fn parse_mapping(text: &str) -> Result<BTreeMap<String, i64>, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let object = value.as_object().ok_or("the mapping is not an object")?;
    object
        .iter()
        .map(|(k, v)| {
            number(v)
                .map(|n| (k.clone(), n))
                .ok_or_else(|| format!("{k} is not a number"))
        })
        .collect()
}

impl Default for TatariMap {
    fn default() -> Self {
        Self::new()
    }
}

impl TatariMap {
    pub fn new() -> Self {
        Self {
            base: parse_mapping(BASE_MAPPING).unwrap_or_default(),
            overrides: BTreeMap::new(),
            override_file: None,
        }
    }

    pub fn with_override_file(path: impl Into<PathBuf>) -> Self {
        let mut map = Self::new();
        map.override_file = Some(path.into());
        map.reload();
        map
    }

    pub fn override_file(&self) -> Option<&Path> {
        self.override_file.as_deref()
    }

    pub fn reload(&mut self) {
        self.overrides.clear();
        let Some(path) = &self.override_file else {
            return;
        };
        if !path.exists() {
            return;
        }
        match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| parse_mapping(&text))
        {
            Ok(overrides) => self.overrides = overrides,
            Err(error) => warn!("Cannot read {}: {error}", path.display()),
        }
    }

    fn override_name(&self) -> String {
        self.override_file
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(
                || OVERRIDE_FILE_NAME.to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
    }

    pub fn tid(&self, tatari_id: &str) -> Result<i64, QuickDeployError> {
        self.overrides
            .get(tatari_id)
            .or_else(|| self.base.get(tatari_id))
            .copied()
            .ok_or_else(|| {
                QuickDeployError::UnknownTatari(format!(
                    "no game species id for {}; add it to {}",
                    py_repr_str(tatari_id),
                    self.override_name()
                ))
            })
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.override_file else {
            return Ok(());
        };
        let text = if self.overrides.is_empty() {
            "{}".to_string()
        } else {
            let lines: Vec<String> = self
                .overrides
                .iter()
                .map(|(k, v)| format!(" {}: {v}", Value::String(k.clone())))
                .collect();
            format!("{{\n{}\n}}", lines.join(",\n"))
        };
        std::fs::write(path, text)
    }

    pub fn set_override(&mut self, tatari_id: &str, tid: i64) -> std::io::Result<()> {
        self.overrides.insert(tatari_id.to_string(), tid);
        self.save()
    }

    pub fn clear_override(&mut self, tatari_id: &str) -> std::io::Result<()> {
        self.overrides.remove(tatari_id);
        self.save()
    }

    pub fn items(&self) -> BTreeMap<String, i64> {
        let mut out = self.base.clone();
        out.extend(self.overrides.iter().map(|(k, v)| (k.clone(), *v)));
        out
    }
}

pub fn build_rank_mapping(species: &[(i64, i64)]) -> BTreeMap<String, i64> {
    let mut sorted = species.to_vec();
    sorted.sort_unstable();
    let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (tid, element) in sorted {
        let Some((_, name)) = ELEMENTS.iter().find(|(code, _)| *code == element) else {
            continue;
        };
        let n = counts.entry(name).or_insert(0);
        *n += 1;
        out.insert(format!("{name}-{n}"), tid);
    }
    out
}
