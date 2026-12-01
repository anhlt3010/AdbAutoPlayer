//! ADB settings (`ADB.toml`), ported from `models/pydantic/adb_settings.py`.

use crate::{check_int, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Advanced settings model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AdvancedSettings {
    #[schemars(title = "ADB Host")]
    pub adb_host: String,
    #[schemars(title = "ADB Port", range(min = 1024, max = 65535))]
    pub adb_port: u32,
    #[schemars(title = "Enable Hardware Decoding")]
    pub hardware_decoding: bool,
    #[schemars(title = "Automatically Select Available Device")]
    pub auto_resolve_device: bool,
}

impl Default for AdvancedSettings {
    fn default() -> Self {
        Self {
            adb_host: "127.0.0.1".into(),
            adb_port: 5037,
            hardware_decoding: false,
            auto_resolve_device: true,
        }
    }
}

/// ADB Device settings model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct DeviceSettings {
    #[schemars(title = "Device ID")]
    pub id: String,
    #[schemars(title = "Real-time Display Streaming")]
    pub streaming: bool,
    #[schemars(title = "Streaming FPS", range(min = 1, max = 60))]
    pub streaming_fps: u32,
    #[schemars(title = "Resize Display (Phone/Tablet)")]
    pub use_wm_resize: bool,
    #[schemars(title = "Vertical Screen Offset (px)", range(min = -500, max = 500))]
    pub vertical_offset: i32,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            id: "127.0.0.1:5555".into(),
            streaming: true,
            streaming_fps: 30,
            use_wm_resize: false,
            vertical_offset: 0,
        }
    }
}

/// Android 11+ Wireless Debugging settings model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WirelessDebuggingSettings {
    #[schemars(
        title = "Enable Wireless Debugging (Android 11+)",
        description = "When the Device ID cannot be reached, find the phone on the local network (its port changes on every reboot) and pair it if needed."
    )]
    pub enabled: bool,
    #[schemars(
        title = "Pairing Address (IP:Port)",
        description = "Shown under 'Pair device with pairing code'. Only needed the first time; can be cleared once paired."
    )]
    pub pairing_address: String,
    #[schemars(
        title = "Pairing Code",
        description = "6-digit code shown under 'Pair device with pairing code'."
    )]
    pub pairing_code: String,
}

/// Adb settings model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AdbSettings {
    #[schemars(title = "Device")]
    pub device: DeviceSettings,
    #[schemars(title = "Wireless Debugging")]
    pub wireless_debugging: WirelessDebuggingSettings,
    #[schemars(title = "Advanced")]
    pub advanced: AdvancedSettings,
}

impl AdbSettings {
    /// Parse TOML text (missing keys default, unknown keys ignored, ranges checked).
    pub fn from_toml_str(text: &str) -> Result<Self> {
        let s: Self = crate::parse_toml(text)?;
        s.validate()?;
        Ok(s)
    }

    /// Check every field against its range.
    pub fn validate(&self) -> Result<()> {
        check_int(
            "advanced.adb_port",
            self.advanced.adb_port.into(),
            1024,
            65535,
        )?;
        check_int(
            "device.streaming_fps",
            self.device.streaming_fps.into(),
            1,
            60,
        )?;
        check_int(
            "device.vertical_offset",
            self.device.vertical_offset.into(),
            -500,
            500,
        )
    }
}
