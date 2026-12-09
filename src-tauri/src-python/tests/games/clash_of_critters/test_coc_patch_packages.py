"""The patch zip selection carries the packages the game imports."""

import importlib.util
from pathlib import Path
from types import ModuleType

import pytest

REPO = Path(__file__).resolve().parents[5]
GAME_DIR = "src-tauri/src-python/adb_auto_player/games/clash_of_critters"
DEST = "Lib/site-packages/adb_auto_player/games/clash_of_critters"
ZOBO_FILES = ("__init__", "__main__", "state", "decision", "reader", "watcher")


@pytest.fixture(scope="module")
def build() -> ModuleType:
    """Load scripts/build_coc_patch.py by path (importing it builds nothing)."""
    spec = importlib.util.spec_from_file_location(
        "build_coc_patch", REPO / "scripts" / "build_coc_patch.py"
    )
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_the_repo_layout_matches_the_script(build: ModuleType) -> None:
    assert build.GAME_DIR == GAME_DIR
    assert (REPO / GAME_DIR / "zobo_room" / "reader.py").is_file()


@pytest.mark.parametrize("name", ZOBO_FILES)
def test_zobo_room_modules_go_into_the_patch(build: ModuleType, name: str) -> None:
    mapped = build._map_path(f"{GAME_DIR}/zobo_room/{name}.py")
    assert mapped == f"{DEST}/zobo_room/{name}.py"


def test_every_python_file_of_zobo_room_is_selected(build: ModuleType) -> None:
    on_disk = sorted(p.name for p in (REPO / GAME_DIR / "zobo_room").glob("*.py"))
    selected = sorted(
        Path(dest).name
        for p in on_disk
        if (dest := build._map_path(f"{GAME_DIR}/zobo_room/{p}")) is not None
    )
    assert selected == on_disk


@pytest.mark.parametrize(
    "rel",
    ["zobo_room/README.md", "zobo_room/__pycache__/state.cpython-312.pyc"],
)
def test_zobo_room_readme_and_bytecode_stay_out(build: ModuleType, rel: str) -> None:
    assert build._map_path(f"{GAME_DIR}/{rel}") is None


def test_quick_formation_is_still_packaged(build: ModuleType) -> None:
    path = f"{GAME_DIR}/quick_formation/memory.py"
    assert build._map_path(path) == f"{DEST}/quick_formation/memory.py"
