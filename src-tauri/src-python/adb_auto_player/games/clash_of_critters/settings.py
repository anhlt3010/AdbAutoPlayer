"""Clash of Critters Settings Module."""

from typing import Annotated

from adb_auto_player.models.pydantic import TomlSettings
from pydantic import BaseModel, Field

PollIntervalSeconds = Annotated[int, Field(ge=1, le=60)]
StartupWaitSeconds = Annotated[int, Field(ge=5, le=300)]
IdleLimitSeconds = Annotated[int, Field(ge=30, le=900)]
FormationAttempts = Annotated[int, Field(ge=1, le=20)]
WinRatePercent = Annotated[int, Field(ge=0, le=100)]
AdvanceCount = Annotated[int, Field(ge=1, le=1000)]
TrayPollSeconds = Annotated[float, Field(ge=0.1, le=5)]
CardTeachingWaitSeconds = Annotated[int, Field(ge=10, le=3600)]
TapLeadSeconds = Annotated[float, Field(ge=0.0, le=0.5)]
BlockedLosses = Annotated[int, Field(ge=1, le=20)]
LaunchBi = Annotated[int, Field(ge=0, le=100_000)]
TatariLevel = Annotated[int, Field(ge=1, le=200)]


class AutoBattleSettings(BaseModel):
    """Settings for the Tự Động Chiến Đấu task."""

    poll_interval_seconds: PollIntervalSeconds = Field(
        default=2,
        title="Poll Interval (seconds)",
        description="How often the screen is checked.",
    )
    startup_wait_seconds: StartupWaitSeconds = Field(
        default=30,
        title="Startup Wait (seconds)",
        description="How long to wait for the game to load after restarting it.",
    )
    idle_limit_seconds: IdleLimitSeconds = Field(
        default=300,
        title="Idle Limit (seconds)",
        description=(
            "Stop when no known screen was seen for this long. A fight counts as an "
            "unknown screen, so this must be longer than the longest fight."
        ),
    )
    max_formation_attempts: FormationAttempts = Field(
        default=3,
        title="Max Fights Per Formation",
        description=(
            "How many times a stage is fought with Quick Deploy and with each of "
            "its prepared formations before moving on to the next one. The auto "
            "battle stops once the last one was lost this many times."
        ),
    )
    keep_formation_after_win: bool = Field(
        default=False,
        title="Keep Formation After A Win",
        description=(
            "After a win with a prepared formation (a boss), leave the field as it "
            "is for the next normal stages instead of pressing Quick Deploy."
        ),
    )
    tray_settle_poll_seconds: TrayPollSeconds = Field(
        default=0.5,
        title="Tray Settle Check Interval (seconds)",
        description=(
            "After swiping the tray, how often it is checked for having stopped "
            "moving. A slow emulator may need a longer interval."
        ),
    )
    card_teaching_wait_seconds: CardTeachingWaitSeconds = Field(
        default=180,
        title="Card Teaching Wait (seconds)",
        description=(
            "When the tray has cards the bot does not recognize, the formation "
            "window opens and the bot waits this long for you to teach them. "
            "After that the formation is dropped for the next one."
        ),
    )


class ArtifactAdventureSettings(BaseModel):
    """Settings for the Phiêu Lưu Cổ Vật task."""

    min_win_rate_percent: WinRatePercent = Field(
        default=10,
        title="Min Win Rate (%)",
        description=(
            "On a fight-or-retreat choice, fight only if the win rate shown on "
            "screen (base + bonus) is at least this value; otherwise retreat. "
            "Retreat is also chosen when the win rate cannot be read."
        ),
    )
    limited_advance_count: AdvanceCount = Field(
        default=100,
        title="Limited Run: Advances",
        description=(
            "Phiêu Lưu Cổ Vật Giới Hạn stops after pressing Tiến Lên this many times."
        ),
    )


class FishingContestSettings(BaseModel):
    """Settings for the Cuộc Thi Câu Cá task."""

    tap_lead_seconds: TapLeadSeconds = Field(
        default=0.2,
        title="Tap Lead (seconds)",
        description=(
            "Seconds between the tap command and the game seeing the tap. Raise it "
            "if taps on the yellow zone land late, lower it if they land early."
        ),
    )


class CloneFarmingSettings(BaseModel):
    """Settings for the Clone Farming task."""

    blocked_stage_losses: BlockedLosses = Field(
        default=3,
        title="Losses Before Upgrading",
        description=(
            "After this many losses in a row on a stage, stop retrying it and "
            "launch pinball for candies (tatari levels), then fight again."
        ),
    )
    max_launch_bi_per_block: LaunchBi = Field(
        default=20_000,
        title="Max Bi Per Upgrade",
        description="Most bi spent on pinball launches for one blocked stage.",
    )
    max_launch_bi_per_run: LaunchBi = Field(
        default=20_000,
        title="Max Bi Per Run",
        description=(
            "Most bi spent on pinball launches in one run. When a stage is still "
            "blocked after that, the run stops."
        ),
    )
    min_bi_balance: LaunchBi = Field(
        default=0,
        title="Min Bi Balance",
        description="Launches never take the bi balance below this.",
    )
    target_tatari_level: TatariLevel = Field(
        default=70,
        title="Target Tatari Level",
        description=(
            "An upgrade launches pinball until the shared tatari level reaches "
            "this (or the bi budget is used)."
        ),
    )


class Settings(TomlSettings):
    """Clash of Critters Settings model."""

    auto_battle: AutoBattleSettings = Field(
        default_factory=AutoBattleSettings, title="Tự Động Chiến Đấu"
    )
    artifact_adventure: ArtifactAdventureSettings = Field(
        default_factory=ArtifactAdventureSettings, title="Phiêu Lưu Cổ Vật"
    )
    fishing_contest: FishingContestSettings = Field(
        default_factory=FishingContestSettings, title="Cuộc Thi Câu Cá"
    )
    clone_farming: CloneFarmingSettings = Field(
        default_factory=CloneFarmingSettings, title="Clone Farming"
    )
