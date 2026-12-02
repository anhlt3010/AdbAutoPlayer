use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tb_core::{Result, TbError};

use crate::pyval::{py_int, py_str};

pub const ELEMENTS: [&str; 5] = ["fire", "water", "grass", "rock", "lightning"];
pub const DB_FILE: &str = "tatari_db.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sprite {
    pub evolution_id: String,
    pub tatari_id: String,
    pub element: String,
    pub tier: i64,
    pub glitter: bool,
    pub image_path: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct TatariDb {
    sprites: Vec<Sprite>,
    by_id: HashMap<String, usize>,
}

fn bad(what: &str) -> TbError {
    TbError::InvalidInput(format!("tatari database: {what}"))
}

impl TatariDb {
    pub fn new(sprites: Vec<Sprite>) -> Self {
        let mut by_id = HashMap::new();
        for (index, sprite) in sprites.iter().enumerate() {
            by_id.insert(sprite.evolution_id.clone(), index);
        }
        Self { sprites, by_id }
    }

    pub fn from_value(data: &Value, root: &Path) -> Result<Self> {
        let tataris = data
            .get("tataris")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("missing tataris"))?;
        let mut sprites = Vec::new();
        for tatari in tataris {
            let tatari_id = py_str(tatari.get("tatari_id").ok_or_else(|| bad("tatari_id"))?);
            let element = py_str(tatari.get("type").ok_or_else(|| bad("type"))?).to_lowercase();
            let evolutions = tatari
                .get("evolutions")
                .and_then(Value::as_array)
                .ok_or_else(|| bad("evolutions"))?;
            for evolution in evolutions {
                let tier = evolution
                    .get("stage")
                    .and_then(py_int)
                    .ok_or_else(|| bad("stage"))?;
                for (key, glitter) in [("normal", false), ("glitter", true)] {
                    let Some(entry) = evolution.get(key).filter(|v| !v.is_null()) else {
                        continue;
                    };
                    let id = py_str(entry.get("id").ok_or_else(|| bad("id"))?);
                    let image = py_str(entry.get("image").ok_or_else(|| bad("image"))?);
                    sprites.push(Sprite {
                        evolution_id: id,
                        tatari_id: tatari_id.clone(),
                        element: element.clone(),
                        tier,
                        glitter,
                        image_path: root.join(image),
                    });
                }
            }
        }
        Ok(Self::new(sprites))
    }

    pub fn load(root: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(root.join(DB_FILE))
            .map_err(|e| bad(&format!("cannot read {DB_FILE}: {e}")))?;
        let data: Value =
            serde_json::from_str(&text).map_err(|e| bad(&format!("invalid {DB_FILE}: {e}")))?;
        Self::from_value(&data, root)
    }

    pub fn sprites_for_element(&self, element: &str) -> Vec<Sprite> {
        self.sprites
            .iter()
            .filter(|s| s.element == element)
            .cloned()
            .collect()
    }

    pub fn get(&self, evolution_id: &str) -> Option<&Sprite> {
        self.by_id.get(evolution_id).map(|&i| &self.sprites[i])
    }
}
