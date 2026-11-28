"""Tests for the quick deploy of the formation shown in the viewer."""

from unittest.mock import MagicMock, patch

import numpy as np
import pytest
from adb_auto_player.games.clash_of_critters import formation_deploy
from adb_auto_player.games.clash_of_critters.formation_deploy import (
    QuickDeployUnit,
    quick_deploy_formation,
    read_deployed_counter,
)
from adb_auto_player.games.clash_of_critters.quick_formation import (
    DeployResult,
    GameNotRunning,
    RootUnavailable,
    UnknownTatari,
    UnsupportedBuild,
    UnsupportedLayout,
)

UNITS = [
    QuickDeployUnit(row=1, col=2, tatari_id="grass-4"),
    QuickDeployUnit(row=3, col=4, tatari_id="fire-2"),
]


def _grab() -> np.ndarray:
    return np.zeros((1920, 1080, 3), np.uint8)


def _ocr_reading(text: str):
    ocr = MagicMock()
    ocr.extract_text.return_value = text
    return patch.object(formation_deploy, "_ocr", return_value=ocr)


def _run(deploy_result=None, deploy_error=None, text="3/15", grab=_grab):
    deployer = MagicMock()
    if deploy_error is not None:
        deployer.deploy.side_effect = deploy_error
    else:
        deployer.deploy.return_value = deploy_result
    make_deployer = MagicMock(return_value=deployer)
    with _ocr_reading(text):
        response = quick_deploy_formation(UNITS, grab=grab, make_deployer=make_deployer)
    return response, deployer, make_deployer


def test_counter_unreadable_does_nothing():
    response, deployer, make_deployer = _run(DeployResult(2, 2), text="")

    assert response.status == "not_on_preparation"
    make_deployer.assert_not_called()
    deployer.deploy.assert_not_called()


def test_no_device():
    def broken_grab() -> np.ndarray:
        raise RuntimeError("no device")

    response, _, make_deployer = _run(DeployResult(2, 2), grab=broken_grab)

    assert response.status == "no_device"
    make_deployer.assert_not_called()


def test_ok():
    response, _, _ = _run(DeployResult(5, 5))

    assert (response.status, response.count, response.needed) == ("ok", 5, 5)


def test_partial():
    response, _, _ = _run(DeployResult(3, 5))

    assert (response.status, response.count, response.needed) == ("partial", 3, 5)


def test_unverified():
    response, _, _ = _run(DeployResult(0, 5, verified=False))

    assert response.status == "unverified"
    assert response.needed == 5


@pytest.mark.parametrize("error", [UnsupportedBuild("x"), UnsupportedLayout("x")])
def test_unsupported_build_and_layout(error):
    response, _, _ = _run(deploy_error=error)

    assert response.status == "unsupported"
    assert response.message is not None
    assert "x" in response.message


@pytest.mark.parametrize(
    ("error", "text"),
    [
        (UnknownTatari("t"), "t"),
        (GameNotRunning("g"), "g"),
        (RootUnavailable("r"), "r"),
        (OSError("boom"), "boom"),
    ],
)
def test_other_errors_fail_with_a_message(error, text):
    response, _, _ = _run(deploy_error=error)

    assert response.status == "failed"
    assert response.message is not None
    assert text in response.message


def test_units_reach_the_deployer():
    _, deployer, _ = _run(DeployResult(2, 2))

    deployer.deploy.assert_called_once()
    sent = deployer.deploy.call_args.args[0]
    assert [(u.row, u.col, u.tatari_id) for u in sent] == [
        (1, 2, "grass-4"),
        (3, 4, "fire-2"),
    ]


def test_default_deployer_targets_the_game_display_before_tapping():
    controller = MagicMock()
    with (
        patch.object(formation_deploy, "AdbController", return_value=controller),
        patch.object(formation_deploy, "QuickDeployer") as deployer_class,
        patch.object(formation_deploy.SettingsLoader, "get_app_config_dir"),
        patch.object(
            formation_deploy._InputMixin,
            "_apply_vertical_offset",
            side_effect=lambda point: point,
        ),
    ):
        formation_deploy._default_make_deployer(lambda: 3)
        press = deployer_class.call_args.kwargs["press_quick_deploy"]
        press()

    controller.resolve_display_targeting.assert_called_once_with(
        formation_deploy._PACKAGE_NAME_PREFIXES
    )
    names = [call[0] for call in controller.method_calls]
    assert names.index("resolve_display_targeting") < names.index("tap")


def test_read_deployed_counter():
    with _ocr_reading("Đã triển khai: 7/15"):
        assert read_deployed_counter(_grab()) == 7
    with _ocr_reading("abc"):
        assert read_deployed_counter(_grab()) is None
