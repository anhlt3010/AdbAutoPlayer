//! Tatabot settings: typed models, range validation, JSON Schema for the
//! Svelte forms, and per-profile TOML storage compatible with the Python app.

mod adb;
mod clash_of_critters;
mod profile;

pub use adb::{AdbSettings, AdvancedSettings, DeviceSettings, WirelessDebuggingSettings};
pub use clash_of_critters::{ArtifactAdventure, AutoBattle, CocSettings, FishingContest, Rally};
pub use profile::{ProfileSettings, ProfileStore};

use std::path::PathBuf;

/// Errors of loading, validating and saving settings.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("{field} = {value} is out of range ({min} to {max})")]
    OutOfRange {
        field: String,
        value: String,
        min: String,
        max: String,
    },
    #[error("cannot parse settings: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("cannot serialize settings: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, SettingsError>;

pub(crate) fn check_int(field: &str, value: i64, min: i64, max: i64) -> Result<()> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(SettingsError::OutOfRange {
            field: field.to_string(),
            value: value.to_string(),
            min: min.to_string(),
            max: max.to_string(),
        })
    }
}

pub(crate) fn check_float(field: &str, value: f64, min: f64, max: f64) -> Result<()> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(SettingsError::OutOfRange {
            field: field.to_string(),
            value: value.to_string(),
            min: min.to_string(),
            max: max.to_string(),
        })
    }
}
