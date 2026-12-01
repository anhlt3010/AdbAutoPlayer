//! Per-profile storage: `{config_dir}/{profile}/ClashOfCritters.toml` and `ADB.toml`,
//! the layout the Rust app writes today.

use crate::{AdbSettings, CocSettings, Result, SettingsError};
use std::fs;
use std::path::{Path, PathBuf};

const COC_FILE: &str = "ClashOfCritters.toml";
const ADB_FILE: &str = "ADB.toml";
const COC_TEMPLATE: &str = include_str!("../defaults/ClashOfCritters.toml");
const ADB_TEMPLATE: &str = include_str!("../defaults/ADB.toml");

/// All settings of one profile.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProfileSettings {
    pub coc: CocSettings,
    pub adb: AdbSettings,
}

/// Reads and writes profile settings below an app config directory.
#[derive(Debug, Clone)]
pub struct ProfileStore {
    config_dir: PathBuf,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> SettingsError + '_ {
    move |source| SettingsError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text).map_err(io(&tmp))?;
    fs::rename(&tmp, path).map_err(io(path))
}

impl ProfileStore {
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config_dir: config_dir.into(),
        }
    }

    fn profile_dir(&self, profile: u32) -> PathBuf {
        self.config_dir.join(profile.to_string())
    }

    /// Load a profile. Missing files are seeded from the bundled templates;
    /// existing files are never overwritten.
    pub fn load(&self, profile: u32) -> Result<ProfileSettings> {
        let dir = self.profile_dir(profile);
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        let mut texts = Vec::new();
        for (name, template) in [(COC_FILE, COC_TEMPLATE), (ADB_FILE, ADB_TEMPLATE)] {
            let path = dir.join(name);
            if !path.exists() {
                write_atomic(&path, template)?;
            }
            texts.push(fs::read_to_string(&path).map_err(io(&path))?);
        }
        Ok(ProfileSettings {
            coc: CocSettings::from_toml_str(&texts[0])?,
            adb: AdbSettings::from_toml_str(&texts[1])?,
        })
    }

    /// Validate and write both files of a profile.
    pub fn save(&self, profile: u32, settings: &ProfileSettings) -> Result<()> {
        settings.coc.validate()?;
        settings.adb.validate()?;
        let dir = self.profile_dir(profile);
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        write_atomic(&dir.join(COC_FILE), &toml::to_string_pretty(&settings.coc)?)?;
        write_atomic(&dir.join(ADB_FILE), &toml::to_string_pretty(&settings.adb)?)
    }

    /// JSON Schema of the Clash of Critters settings form.
    pub fn schema(&self) -> serde_json::Value {
        serde_json::to_value(schemars::schema_for!(CocSettings)).expect("schema is valid json")
    }

    /// JSON Schema of the ADB settings form.
    pub fn adb_schema(&self) -> serde_json::Value {
        serde_json::to_value(schemars::schema_for!(AdbSettings)).expect("schema is valid json")
    }
}
