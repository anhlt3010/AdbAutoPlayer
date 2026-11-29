"""Instant formation deploy for Clash of Critters (see README.md)."""

from .deployer import BATTLE, DOJO, DeployResult, QuickDeployer, cell_for
from .errors import (
    GameNotRunning,
    QuickDeployError,
    RootUnavailable,
    UnknownTatari,
    UnsupportedBuild,
    UnsupportedLayout,
)
from .gameinfo import VERIFIED_VERSIONS, GameVersion, detect_game_version
from .mapping import TatariMap

__all__ = [
    "BATTLE",
    "DOJO",
    "VERIFIED_VERSIONS",
    "DeployResult",
    "GameNotRunning",
    "GameVersion",
    "QuickDeployError",
    "QuickDeployer",
    "RootUnavailable",
    "TatariMap",
    "UnknownTatari",
    "UnsupportedBuild",
    "UnsupportedLayout",
    "cell_for",
    "detect_game_version",
]
