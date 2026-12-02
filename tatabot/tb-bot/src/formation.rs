use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::{debug, warn};

use crate::pyval::{py_int, py_str, py_truthy};

const BOSS_EVERY: u32 = 10;
const MAX_SHARE_HOPS: usize = 5;
const FIELD_SIZE: i64 = 5;
const MAX_CHAPTER_DIGITS: usize = 2;
const MAX_NUMBER_DIGITS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StageId {
    pub chapter: u32,
    pub number: u32,
}

impl fmt::Display for StageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.chapter, self.number)
    }
}

fn digits_from(chars: &[char], start: usize) -> usize {
    chars[start..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count()
}

fn skip_space(chars: &[char], mut at: usize) -> usize {
    while at < chars.len() && chars[at].is_whitespace() {
        at += 1;
    }
    at
}

fn number_of(chars: &[char]) -> u32 {
    chars
        .iter()
        .fold(0, |acc, c| acc * 10 + c.to_digit(10).unwrap_or(0))
}

fn stage_at(chars: &[char], start: usize) -> Option<StageId> {
    let run = digits_from(chars, start);
    for first in (1..=run.min(MAX_CHAPTER_DIGITS)).rev() {
        let mut at = skip_space(chars, start + first);
        if chars.get(at) != Some(&'-') {
            continue;
        }
        at = skip_space(chars, at + 1);
        let second_run = digits_from(chars, at);
        for second in (1..=second_run.min(MAX_NUMBER_DIGITS)).rev() {
            let end = at + second;
            let glued = chars
                .get(end)
                .is_some_and(|c| c.is_ascii_digit() || c.is_ascii_alphabetic());
            if glued {
                continue;
            }
            return Some(StageId {
                chapter: number_of(&chars[start..start + first]),
                number: number_of(&chars[at..end]),
            });
        }
    }
    None
}

impl StageId {
    pub fn parse(text: &str) -> Option<Self> {
        let chars: Vec<char> = text.chars().collect();
        (0..chars.len()).find_map(|start| {
            if start > 0 && chars[start - 1].is_ascii_digit() {
                return None;
            }
            stage_at(&chars, start)
        })
    }
}

pub fn is_boss_stage(stage: StageId) -> bool {
    stage.number.is_multiple_of(BOSS_EVERY)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unit {
    pub row: u32,
    pub col: u32,
    pub tatari_id: String,
    pub evolution_id: String,
    pub tier: i64,
    pub glitter: bool,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Formation {
    pub stage: StageId,
    pub units: Vec<Unit>,
    pub index: usize,
    pub level: Option<i64>,
}

pub trait FormationSource {
    fn stage(&self, stage: StageId) -> Option<Value>;
    fn dojo_stage(&self, element: &str, stage: StageId) -> Option<Value>;
}

fn parse_unit(raw: &Value) -> Result<Unit, String> {
    let object = raw.as_object().ok_or("unit is not an object")?;
    let field = |key: &str| object.get(key).ok_or_else(|| format!("missing {key}"));
    let int = |key: &str| -> Result<i64, String> {
        py_int(field(key)?).ok_or_else(|| format!("{key} is not an integer"))
    };
    let row = int("row")?;
    let col = int("col")?;
    let tatari_id = py_str(field("tatari_id")?);
    let evolution_id = py_str(field("evolution_id")?);
    let tier = int("tier")?;
    let glitter = object.get("glitter").is_some_and(py_truthy);
    let name = object.get("name").map(py_str).unwrap_or_default();
    if !((1..=FIELD_SIZE).contains(&row) && (1..=FIELD_SIZE).contains(&col)) {
        return Err(format!("Cell ({row}, {col}) is outside the field."));
    }
    Ok(Unit {
        row: row as u32,
        col: col as u32,
        tatari_id,
        evolution_id,
        tier,
        glitter,
        name,
    })
}

fn parse_formation(raw: &Value) -> Result<(Vec<Unit>, Option<i64>), String> {
    let object = raw.as_object().ok_or("formation is not an object")?;
    let units = object
        .get("units")
        .ok_or("missing units")?
        .as_array()
        .ok_or("units is not a list")?
        .iter()
        .map(parse_unit)
        .collect::<Result<Vec<_>, _>>()?;
    let level = object.get("level").and_then(|v| match v {
        Value::Number(n) => n.as_i64(),
        _ => None,
    });
    Ok((units, level))
}

fn parse_formations(raw: &[Value], stage: StageId, current: StageId) -> Vec<Formation> {
    let mut result: Vec<Formation> = Vec::new();
    for item in raw {
        match parse_formation(item) {
            Err(error) => warn!("A formation of stage {current} is malformed: {error}"),
            Ok((units, _)) if units.is_empty() => {}
            Ok((units, level)) => {
                let index = result.len();
                result.push(Formation {
                    stage,
                    units,
                    index,
                    level,
                });
            }
        }
    }
    result
}

fn load_shared(read: &dyn Fn(StageId) -> Option<Value>, stage: StageId) -> Vec<Formation> {
    let mut current = stage;
    for _ in 0..=MAX_SHARE_HOPS {
        let Some(data) = read(current) else {
            debug!("No formation file for stage {current}.");
            return Vec::new();
        };
        match data.get("formations") {
            Some(Value::Array(list)) if !list.is_empty() => {
                return parse_formations(list, stage, current);
            }
            Some(other) if py_truthy(other) && !other.is_array() => return Vec::new(),
            _ => {}
        }
        let shared = data.get("shared_with").map(py_str).unwrap_or_default();
        match StageId::parse(&shared) {
            Some(target) if target != current => current = target,
            _ => return Vec::new(),
        }
    }
    Vec::new()
}

pub fn load_formations(source: &dyn FormationSource, stage: StageId) -> Vec<Formation> {
    load_shared(&|current| source.stage(current), stage)
}

pub fn load_dojo_formations(
    source: &dyn FormationSource,
    element: &str,
    stage: StageId,
) -> Vec<Formation> {
    load_shared(&|current| source.dojo_stage(element, current), stage)
}
