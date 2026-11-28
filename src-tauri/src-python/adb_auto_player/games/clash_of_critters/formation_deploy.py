"""Clash of Critters: quick deploy of the formation shown in the viewer window.

Unlike the rest of the viewer this sends input to the device: it patches the game's
Quick Deploy in RAM and taps the button. It only does so when the "Đã triển khai"
counter of the preparation screen can be read first.
"""

import logging
from collections.abc import Callable
from typing import Literal

import numpy as np
from adb_auto_player.device.adb import AdbController
from adb_auto_player.file_loader import SettingsLoader
from adb_auto_player.game._input_mixin import _InputMixin
from adb_auto_player.games.clash_of_critters.battle_layout import BATTLE_LAYOUT
from adb_auto_player.games.clash_of_critters.deploy import (
    _COUNTER_PATTERN,
    _QUICK_DEPLOY_POINT,
)
from adb_auto_player.games.clash_of_critters.formation_view import (
    _PACKAGE_NAME_PREFIXES,
    _ocr,
    _scaled,
    grab_screenshot,
)
from adb_auto_player.games.clash_of_critters.quick_formation import (
    DeployResult,
    QuickDeployer,
    QuickDeployError,
    UnsupportedBuild,
    UnsupportedLayout,
)
from pydantic import BaseModel

QuickDeployStatus = Literal[
    "ok",
    "partial",
    "unverified",
    "no_device",
    "not_on_preparation",
    "unsupported",
    "failed",
]


class QuickDeployUnit(BaseModel):
    """One cell of the formation to deploy."""

    row: int
    col: int
    tatari_id: str


class QuickDeployResponse(BaseModel):
    """Answer of the quick deploy command."""

    status: QuickDeployStatus
    count: int = 0
    needed: int = 0
    message: str | None = None


def read_deployed_counter(screenshot: np.ndarray) -> int | None:
    """Read n from the "Đã triển khai: n/15" counter of the preparation screen.

    Args:
        screenshot: BGR screenshot of any size (scaled to 1080x1920 first).

    Returns:
        The number of deployed units, or None if the counter is not readable.
    """
    left, top, right, bottom = BATTLE_LAYOUT.counter_box
    crop = _scaled(screenshot)[top:bottom, left:right]
    match = _COUNTER_PATTERN.search(_ocr().extract_text(crop))
    return int(match.group(1)) if match else None


def _default_make_deployer(
    read_counter: Callable[[], int | None],
) -> QuickDeployer:
    controller = AdbController()
    # On a multi-display emulator the tap must go to the display of the game.
    controller.resolve_display_targeting(_PACKAGE_NAME_PREFIXES)
    return QuickDeployer(
        shell=lambda command: controller.d.shell(command, encoding=None),
        press_quick_deploy=lambda: controller.tap(
            _InputMixin._apply_vertical_offset(_QUICK_DEPLOY_POINT)
        ),
        read_deployed_count=read_counter,
        state_dir=SettingsLoader.get_app_config_dir(),
    )


def _answer(result: DeployResult) -> QuickDeployResponse:
    if not result.verified:
        status: QuickDeployStatus = "unverified"
    elif result.complete:
        status = "ok"
    else:
        status = "partial"
    return QuickDeployResponse(status=status, count=result.count, needed=result.needed)


def quick_deploy_formation(
    units: list[QuickDeployUnit],
    grab: Callable[[], np.ndarray] = grab_screenshot,
    make_deployer: Callable[[Callable[[], int | None]], QuickDeployer] | None = None,
) -> QuickDeployResponse:
    """Put a formation on the field of the preparation screen with Quick Deploy.

    Args:
        units: The cells of the formation (row, col and tatari of each).
        grab: Takes one screenshot of the device.
        make_deployer: Builds the deployer from a function that reads the deployed
            counter. Defaults to one on the ADB device of the current profile.

    Returns:
        A status; "not_on_preparation" when the counter cannot be read (nothing is
        written or tapped then).
    """
    try:
        screenshot = grab()
    except Exception as error:
        logging.debug(f"Quick deploy could not take a screenshot: {error!r}")
        return QuickDeployResponse(status="no_device")
    if read_deployed_counter(screenshot) is None:
        return QuickDeployResponse(status="not_on_preparation")
    try:
        deployer = (make_deployer or _default_make_deployer)(
            lambda: read_deployed_counter(grab())
        )
        return _answer(deployer.deploy(units))
    except (UnsupportedBuild, UnsupportedLayout) as error:
        return QuickDeployResponse(status="unsupported", message=str(error))
    except QuickDeployError as error:
        return QuickDeployResponse(status="failed", message=str(error))
    except Exception as error:
        logging.warning(f"Quick deploy failed: {error!r}")
        return QuickDeployResponse(status="failed", message=str(error))
