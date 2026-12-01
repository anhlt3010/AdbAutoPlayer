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
    #[error("cannot parse settings{}: {source}", field.as_deref().map(|f| format!(" ({f})")).unwrap_or_default())]
    Parse {
        /// Dotted path of the offending key (`rally.poll_seconds`), when known.
        field: Option<String>,
        source: toml::de::Error,
    },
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

/// Dotted path (`section.key`) of the key the parse error points at.
fn field_at(text: &str, error: &toml::de::Error) -> Option<String> {
    let start = error.span()?.start;
    let before = text.get(..start)?;
    let line_no = before
        .lines()
        .count()
        .saturating_sub(usize::from(!before.ends_with('\n')));
    let lines: Vec<&str> = text.lines().collect();
    let key = lines.get(line_no)?.split('=').next()?.trim();
    if key.is_empty() || !lines.get(line_no)?.contains('=') {
        return None;
    }
    let section = lines[..line_no].iter().rev().find_map(|l| {
        let l = l.trim();
        l.strip_prefix('[')
            .and_then(|r| r.strip_suffix(']'))
            .filter(|r| !r.starts_with('['))
            .map(str::trim)
    });
    Some(match section {
        Some(s) => format!("{s}.{key}"),
        None => key.to_string(),
    })
}

pub(crate) fn parse_toml<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    toml::from_str(text).map_err(|source| SettingsError::Parse {
        field: field_at(text, &source),
        source,
    })
}
