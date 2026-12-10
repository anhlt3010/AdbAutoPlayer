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
RejoinCooldownSeconds = Annotated[int, Field(ge=0, le=3600)]
ScreenTimeoutSeconds = Annotated[int, Field(ge=5, le=120)]
ScrollSteps = Annotated[int, Field(ge=0, le=30)]
RoomReadyTimeoutSeconds = Annotated[float, Field(ge=1, le=60)]
MaxStateAgeSeconds = Annotated[float, Field(ge=2, le=60)]
HoldSeconds = Annotated[float, Field(ge=0.5, le=5)]
MaxShotsPerRoom = Annotated[int, Field(ge=1, le=1000)]
UnitSettleSeconds = Annotated[float, Field(ge=0.5, le=10)]
BossWaitMaxSeconds = Annotated[float, Field(ge=2, le=30)]
WaitForLockEnd = Annotated[bool, Field()]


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


class RallySettings(BaseModel):
    """Settings for the Tự Động Tổng Tấn Công task."""

    poll_seconds: PollIntervalSeconds = Field(
        default=2,
        title="Poll Interval (seconds)",
        description="How often the bot looks for the megaphone while it waits.",
    )
    rejoin_cooldown_seconds: RejoinCooldownSeconds = Field(
        default=60,
        title="Rejoin Cooldown (seconds)",
        description=(
            "Minimum time between two visits of the hunt map. The rally just "
            "joined can still show as waiting, so without a pause the bot would "
            "open it again and again."
        ),
    )
    screen_timeout_seconds: ScreenTimeoutSeconds = Field(
        default=15,
        title="Screen Timeout (seconds)",
        description=(
            "How long the bot waits for a screen (the map, the join screen) "
            "before it goes back."
        ),
    )
    idle_limit_seconds: IdleLimitSeconds = Field(
        default=300,
        title="Idle Limit (seconds)",
        description="Stop when no known screen was seen for this long.",
    )
    max_scroll_steps: ScrollSteps = Field(
        default=8,
        title="Max Map Scrolls",
        description=(
            "When no open rally is on the visible part of the map, the bot swipes "
            "the map in a spiral around the start up to this many times to find "
            "one. 0 = do not scroll."
        ),
    )


class FormationServerSettings(BaseModel):
    """Settings of the formations server (tab "Đọc RAM" of the formation viewer)."""

    password: str = Field(
        default="",
        title="Mật khẩu server đội hình",
        description=(
            'Mật khẩu dùng cho nút "Đăng ký đội hình" trong cửa sổ Đội hình mẫu. '
            "Được lưu dạng chữ thường trong cài đặt của profile."
        ),
    )


class ZoboHuntSettings(BaseModel):
    """Settings for the Săn Bắn Zobo task."""

    room_ready_timeout_seconds: RoomReadyTimeoutSeconds = Field(
        default=8,
        title="Room Ready Timeout (seconds)",
        description=(
            "After entering a room, how long to wait for the bot to read a "
            "usable room state from the game before it counts as unreadable. "
            "Raise it on a slow emulator."
        ),
    )
    max_state_age_seconds: MaxStateAgeSeconds = Field(
        default=8,
        title="Max State Age (seconds)",
        description=(
            "A room state read longer ago than this is not trusted, and the "
            "bot waits for a fresh read before it acts."
        ),
    )
    hold_seconds: HoldSeconds = Field(
        default=1,
        title="Hold Time (seconds)",
        description="How long the fire point is held for each burst of shots.",
    )
    max_shots_per_room: MaxShotsPerRoom = Field(
        default=6,
        title="Số phát bắn tối đa mỗi phòng",
        description=(
            "Sau ngần này phát bắn mà boss lớn nhất vẫn còn, bot rời phòng và "
            "vào phòng mới. Số phát tính từ số đạn trong game nên có thể vượt "
            "vài phát (mỗi lần quét phòng mất khoảng 2,5 giây)."
        ),
    )
    unit_settle_seconds: UnitSettleSeconds = Field(
        default=2.0,
        title="Chờ danh sách quái ổn định (giây)",
        description=(
            "Khi vào phòng, danh sách quái được game nạp dần. Bot chỉ kết luận "
            "'không có boss lớn nhất' sau khi danh sách không đổi trong ngần này "
            "giây. Thấy boss lớn nhất là bot đánh ngay."
        ),
    )
    boss_wait_max_seconds: BossWaitMaxSeconds = Field(
        default=10.0,
        title="Chờ boss tối đa (giây)",
        description=(
            "Dù danh sách quái vẫn đổi, sau ngần này giây kể từ lần đọc đầu "
            "tiên của phòng bot kết luận 'không có boss' và rời phòng."
        ),
    )
    wait_for_lock_end: WaitForLockEnd = Field(
        default=True,
        title="Chờ hết buff Khóa Mục Tiêu trước khi vào phòng mới",
        description=(
            "Buff Khóa Mục Tiêu còn chạy sẽ tiếp tục bắn sang phòng kế tiếp và "
            "tiêu đạn ở đấu trường mới. Bật: bot chờ buff kết thúc (tối đa 20 "
            "giây) rồi mới bấm Bắt Đầu Ngay."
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
    rally: RallySettings = Field(
        default_factory=RallySettings, title="Tự động tham gia Tổng Tấn Công"
    )
    formation_server: FormationServerSettings = Field(
        default_factory=FormationServerSettings, title="Server đội hình"
    )
    zobo_hunt: ZoboHuntSettings = Field(
        default_factory=ZoboHuntSettings, title="Săn Bắn Zobo"
    )
