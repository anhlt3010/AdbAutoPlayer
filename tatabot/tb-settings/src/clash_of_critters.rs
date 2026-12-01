//! Clash of Critters settings. Titles, descriptions, defaults and ranges are
//! copied from `games/clash_of_critters/settings.py`.

use crate::{check_float, check_int, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Settings for the Tự Động Chiến Đấu task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AutoBattle {
    #[schemars(
        title = "Poll Interval (seconds)",
        description = "How often the screen is checked.",
        range(min = 1, max = 60)
    )]
    pub poll_interval_seconds: u32,
    #[schemars(
        title = "Startup Wait (seconds)",
        description = "How long to wait for the game to load after restarting it.",
        range(min = 5, max = 300)
    )]
    pub startup_wait_seconds: u32,
    #[schemars(
        title = "Idle Limit (seconds)",
        description = "Stop when no known screen was seen for this long. A fight counts as an unknown screen, so this must be longer than the longest fight.",
        range(min = 30, max = 900)
    )]
    pub idle_limit_seconds: u32,
    #[schemars(
        title = "Max Fights Per Formation",
        description = "How many times a stage is fought with Quick Deploy and with each of its prepared formations before moving on to the next one. The auto battle stops once the last one was lost this many times.",
        range(min = 1, max = 20)
    )]
    pub max_formation_attempts: u32,
    #[schemars(
        title = "Keep Formation After A Win",
        description = "After a win with a prepared formation (a boss), leave the field as it is for the next normal stages instead of pressing Quick Deploy."
    )]
    pub keep_formation_after_win: bool,
    #[schemars(
        title = "Tray Settle Check Interval (seconds)",
        description = "After swiping the tray, how often it is checked for having stopped moving. A slow emulator may need a longer interval.",
        range(min = 0.1, max = 5.0)
    )]
    pub tray_settle_poll_seconds: f64,
    #[schemars(
        title = "Card Teaching Wait (seconds)",
        description = "When the tray has cards the bot does not recognize, the formation window opens and the bot waits this long for you to teach them. After that the formation is dropped for the next one.",
        range(min = 10, max = 3600)
    )]
    pub card_teaching_wait_seconds: u32,
}

impl Default for AutoBattle {
    fn default() -> Self {
        Self {
            poll_interval_seconds: 2,
            startup_wait_seconds: 30,
            idle_limit_seconds: 300,
            max_formation_attempts: 3,
            keep_formation_after_win: false,
            tray_settle_poll_seconds: 0.5,
            card_teaching_wait_seconds: 180,
        }
    }
}

impl AutoBattle {
    fn validate(&self) -> Result<()> {
        let p = "auto_battle";
        let int =
            |name: &str, v: u32, min, max| check_int(&format!("{p}.{name}"), v.into(), min, max);
        int("poll_interval_seconds", self.poll_interval_seconds, 1, 60)?;
        int("startup_wait_seconds", self.startup_wait_seconds, 5, 300)?;
        int("idle_limit_seconds", self.idle_limit_seconds, 30, 900)?;
        int("max_formation_attempts", self.max_formation_attempts, 1, 20)?;
        check_float(
            &format!("{p}.tray_settle_poll_seconds"),
            self.tray_settle_poll_seconds,
            0.1,
            5.0,
        )?;
        int(
            "card_teaching_wait_seconds",
            self.card_teaching_wait_seconds,
            10,
            3600,
        )
    }
}

/// Settings for the Phiêu Lưu Cổ Vật task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ArtifactAdventure {
    #[schemars(
        title = "Min Win Rate (%)",
        description = "On a fight-or-retreat choice, fight only if the win rate shown on screen (base + bonus) is at least this value; otherwise retreat. Retreat is also chosen when the win rate cannot be read.",
        range(min = 0, max = 100)
    )]
    pub min_win_rate_percent: u32,
    #[schemars(
        title = "Limited Run: Advances",
        description = "Phiêu Lưu Cổ Vật Giới Hạn stops after pressing Tiến Lên this many times.",
        range(min = 1, max = 1000)
    )]
    pub limited_advance_count: u32,
}

impl Default for ArtifactAdventure {
    fn default() -> Self {
        Self {
            min_win_rate_percent: 10,
            limited_advance_count: 100,
        }
    }
}

impl ArtifactAdventure {
    fn validate(&self) -> Result<()> {
        let p = "artifact_adventure";
        let int =
            |name: &str, v: u32, min, max| check_int(&format!("{p}.{name}"), v.into(), min, max);
        int("min_win_rate_percent", self.min_win_rate_percent, 0, 100)?;
        int("limited_advance_count", self.limited_advance_count, 1, 1000)
    }
}

/// Settings for the Cuộc Thi Câu Cá task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FishingContest {
    #[schemars(
        title = "Tap Lead (seconds)",
        description = "Seconds between the tap command and the game seeing the tap. Raise it if taps on the yellow zone land late, lower it if they land early.",
        range(min = 0.0, max = 0.5)
    )]
    pub tap_lead_seconds: f64,
}

impl Default for FishingContest {
    fn default() -> Self {
        Self {
            tap_lead_seconds: 0.2,
        }
    }
}

impl FishingContest {
    fn validate(&self) -> Result<()> {
        check_float(
            "fishing_contest.tap_lead_seconds",
            self.tap_lead_seconds,
            0.0,
            0.5,
        )
    }
}

/// Settings for the Tự Động Tổng Tấn Công task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Rally {
    #[schemars(
        title = "Poll Interval (seconds)",
        description = "How often the bot looks for the megaphone while it waits.",
        range(min = 1, max = 60)
    )]
    pub poll_seconds: u32,
    #[schemars(
        title = "Rejoin Cooldown (seconds)",
        description = "Minimum time between two visits of the hunt map. The rally just joined can still show as waiting, so without a pause the bot would open it again and again.",
        range(min = 0, max = 3600)
    )]
    pub rejoin_cooldown_seconds: u32,
    #[schemars(
        title = "Screen Timeout (seconds)",
        description = "How long the bot waits for a screen (the map, the join screen) before it goes back.",
        range(min = 5, max = 120)
    )]
    pub screen_timeout_seconds: u32,
    #[schemars(
        title = "Idle Limit (seconds)",
        description = "Stop when no known screen was seen for this long.",
        range(min = 30, max = 900)
    )]
    pub idle_limit_seconds: u32,
    #[schemars(
        title = "Max Map Scrolls",
        description = "When no open rally is on the visible part of the map, the bot swipes the map in a spiral around the start up to this many times to find one. 0 = do not scroll.",
        range(min = 0, max = 30)
    )]
    pub max_scroll_steps: u32,
}

impl Default for Rally {
    fn default() -> Self {
        Self {
            poll_seconds: 2,
            rejoin_cooldown_seconds: 60,
            screen_timeout_seconds: 15,
            idle_limit_seconds: 300,
            max_scroll_steps: 8,
        }
    }
}

impl Rally {
    fn validate(&self) -> Result<()> {
        let p = "rally";
        let int =
            |name: &str, v: u32, min, max| check_int(&format!("{p}.{name}"), v.into(), min, max);
        int("poll_seconds", self.poll_seconds, 1, 60)?;
        int(
            "rejoin_cooldown_seconds",
            self.rejoin_cooldown_seconds,
            0,
            3600,
        )?;
        int(
            "screen_timeout_seconds",
            self.screen_timeout_seconds,
            5,
            120,
        )?;
        int("idle_limit_seconds", self.idle_limit_seconds, 30, 900)?;
        int("max_scroll_steps", self.max_scroll_steps, 0, 30)
    }
}

/// Clash of Critters Settings model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CocSettings {
    #[schemars(title = "Tự Động Chiến Đấu")]
    pub auto_battle: AutoBattle,
    #[schemars(title = "Phiêu Lưu Cổ Vật")]
    pub artifact_adventure: ArtifactAdventure,
    #[schemars(title = "Cuộc Thi Câu Cá")]
    pub fishing_contest: FishingContest,
    #[schemars(title = "Tự động tham gia Tổng Tấn Công")]
    pub rally: Rally,
}

impl CocSettings {
    /// Parse TOML text. Missing keys take defaults, unknown keys are ignored
    /// (pydantic `extra="ignore"`), out-of-range values name the field.
    pub fn from_toml_str(text: &str) -> Result<Self> {
        let s: Self = crate::parse_toml(text)?;
        s.validate()?;
        Ok(s)
    }

    /// Check every field against its range.
    pub fn validate(&self) -> Result<()> {
        self.auto_battle.validate()?;
        self.artifact_adventure.validate()?;
        self.fishing_contest.validate()?;
        self.rally.validate()
    }
}
