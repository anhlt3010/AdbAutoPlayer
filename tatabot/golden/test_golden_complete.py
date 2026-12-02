"""Checks that the golden data of the Python bot is complete and consistent."""

import json
import re
import tomllib
from pathlib import Path

import pytest

GOLDEN = Path(__file__).resolve().parent
DATA = GOLDEN / "data"
MODES = ("auto_battle", "deploy", "rally")
MIN_CASES_PER_MODE = 5
SAME_CARD_SCORE = 0.8
COUNTER_TEXT = re.compile(r"\d+\s*/\s*15")
STAGE_TEXT = re.compile(r"\d{1,2}-\d{1,3}")
TEMPLATE_KEYS = {
    "id",
    "mode",
    "screenshot",
    "template",
    "kind",
    "match_mode",
    "grayscale",
    "threshold",
    "found",
    "x",
    "y",
    "confidence",
    "best_confidence",
}
OCR_KEYS = {"id", "kind", "screenshot", "box", "crop_png", "text", "parsed"}
FILL_ROUNDS = 5
LOGIC_GROUPS = {
    "parse_stage",
    "plan_deployment",
    "load_formations",
    "plan_for",
    "rally",
    "battle_layout",
}


def _load(name: str):
    return json.loads((DATA / name).read_text(encoding="utf-8"))


@pytest.fixture(scope="module")
def templates() -> list[dict]:
    """Template cases."""
    return _load("templates.json")


@pytest.fixture(scope="module")
def ocr() -> list[dict]:
    """OCR cases."""
    return _load("ocr.json")


@pytest.fixture(scope="module")
def logic() -> dict[str, list[dict]]:
    """Logic cases."""
    return _load("logic.json")


def test_every_mode_has_cases(templates: list[dict], ocr: list[dict]) -> None:
    """Every mode has cases."""
    for mode in MODES:
        count = sum(1 for case in templates if case["mode"] == mode)
        assert count >= MIN_CASES_PER_MODE, f"{mode} has {count} template cases"
    stage_crops = [
        c for c in ocr if c["kind"] in ("stage_label", "view_stage") and c["parsed"]
    ]
    assert stage_crops, "no readable stage crop"
    assert all(STAGE_TEXT.search(c["text"]) for c in stage_crops)
    counters = [c for c in ocr if c["kind"] == "counter"]
    assert any(COUNTER_TEXT.search(c["text"]) for c in counters), "no n/15 counter"


def test_manifest_modes_match_the_recorded_modes(templates: list[dict]) -> None:
    """Manifest modes match the recorded modes."""
    manifest = tomllib.loads((GOLDEN / "manifest.toml").read_text(encoding="utf-8"))
    assert set(manifest["modes"]) == set(MODES)
    for mode, spec in manifest["modes"].items():
        recorded = {c["template"] for c in templates if c["mode"] == mode}
        assert recorded == set(spec["templates"])
        screens = {c["screenshot"] for c in templates if c["mode"] == mode}
        assert screens == set(spec["screens"])


def test_template_cases_have_matches_and_misses_and_modes(
    templates: list[dict],
) -> None:
    """Template cases have matches and misses and modes."""
    assert all(TEMPLATE_KEYS <= set(case) for case in templates)
    for mode in MODES:
        cases = [c for c in templates if c["mode"] == mode]
        assert any(c["found"] for c in cases), f"{mode} has no match"
        assert any(not c["found"] for c in cases), f"{mode} has no miss"
        assert {c["grayscale"] for c in cases} == {True, False}
    assert {c["match_mode"] for c in templates} >= {"best", "top_left"}
    assert any(c["kind"] == "all" for c in templates)


def test_found_cases_carry_a_position_and_a_confident_score(
    templates: list[dict],
) -> None:
    """Found cases carry a position and a confident score."""
    for case in templates:
        if case["found"]:
            assert case["x"] is not None and case["y"] is not None, case["id"]
            assert case["confidence"] >= case["threshold"], case["id"]
        else:
            assert case["x"] is None and case["confidence"] is None, case["id"]


def test_the_confirm_popup_uses_its_lower_threshold(templates: list[dict]) -> None:
    """The confirm popup uses its lower threshold."""
    thresholds = {
        c["threshold"] for c in templates if c["template"] == "rally_confirm_button.png"
    }
    assert thresholds == {0.6}


def test_case_ids_are_unique(
    templates: list[dict], ocr: list[dict], logic: dict[str, list[dict]]
) -> None:
    """Case ids are unique."""
    for name, cases in (
        ("templates", templates),
        ("ocr", ocr),
        *((f"logic/{k}", v) for k, v in logic.items()),
    ):
        ids = [case["id"] for case in cases]
        assert len(ids) == len(set(ids)), f"duplicate ids in {name}"


def test_referenced_screens_and_crops_exist(
    templates: list[dict],
    ocr: list[dict],
    logic: dict[str, list[dict]],
    deploy_cases: dict,
) -> None:
    """Referenced screens and crops exist."""
    screens = {case["screenshot"] for case in templates + ocr}
    screens |= {
        case["screenshot"]
        for cases in logic.values()
        for case in cases
        if "screenshot" in case
    }
    screens |= {
        case["screen"]
        for case in deploy_cases["tray_element"] + deploy_cases["dojo_labels"]
    }
    for screen in screens:
        assert (DATA / "screens" / screen).is_file(), screen
    for case in ocr:
        assert (DATA / case["crop_png"]).is_file(), case["crop_png"]
    on_disk = {p.name for p in (DATA / "screens").glob("*.png")}
    assert on_disk == screens, "screens folder holds files no case uses"


def test_ocr_cases_have_the_schema(ocr: list[dict]) -> None:
    """Ocr cases have the schema."""
    assert all(OCR_KEYS <= set(case) for case in ocr)
    assert {c["kind"] for c in ocr} == {"stage_label", "view_stage", "counter"}
    for case in ocr:
        left, top, right, bottom = case["box"]
        assert left < right and top < bottom, case["id"]


def test_logic_has_every_group_with_cases(logic: dict[str, list[dict]]) -> None:
    """Logic has every group with cases."""
    assert set(logic) == LOGIC_GROUPS
    for name, cases in logic.items():
        assert cases, name
    parse_inputs = {case["input"] for case in logic["parse_stage"]}
    assert {"15-50", "15" + chr(0x2013) + "50", "1550"} <= parse_inputs


def test_rally_logic_covers_every_rally_screen(logic: dict[str, list[dict]]) -> None:
    """Rally logic covers every rally screen."""
    titles = {
        c["screenshot"]: c["count"]
        for c in logic["rally"]
        if c["id"].startswith("find_card_titles/")
    }
    assert set(titles) == {f"rally-{n}.png" for n in range(1, 12)}
    confirm = {
        c["screenshot"]: c["output"]
        for c in logic["rally"]
        if c["id"].startswith("confirm_button_shown/")
    }
    assert confirm["rally-10.png"] is True


@pytest.fixture(scope="module")
def cards() -> dict:
    """Card recognizer cases."""
    return _load("cards.json")


def test_card_cases_reference_existing_inputs(cards: dict) -> None:
    """Card cases reference existing inputs and the offline sprites."""
    db = DATA / cards["db"]
    sprites = json.loads((db / "tatari_db.json").read_text(encoding="utf-8"))
    elements = {str(t["type"]).lower() for t in sprites["tataris"]}
    assert elements == set(cards["sprite_elements"])
    for tatari in sprites["tataris"]:
        for evolution in tatari["evolutions"]:
            for key in ("normal", "glitter"):
                if evolution.get(key):
                    assert (db / evolution[key]["image"]).is_file()
    for source in cards["cards"].values():
        path = source.get("file") or f"screens/{source['screenshot']}"
        assert (DATA / path).is_file(), path
    for group in ("recognition", "art_match", "unrecognized_names", "store"):
        ids = [case["id"] for case in cards[group]]
        assert ids and len(ids) == len(set(ids)), group


def test_card_cases_cover_every_outcome(cards: dict) -> None:
    """Recognized, unrecognized, deployed and glitter outcomes are all recorded."""
    cases = cards["recognition"]
    assert any(c["result"] for c in cases)
    assert any(c["result"] is None and c["candidates"] for c in cases)
    assert any(c["deployed"] for c in cases)
    assert any(c["result"] and c["result"].endswith("g") for c in cases)
    assert any(c["element_arg"] for c in cases)
    scores = [c["score"] for c in cards["art_match"]]
    assert min(scores) < SAME_CARD_SCORE <= max(scores)


QUICK_SCENARIOS = {
    "battle_0_52_through_parent",
    "dojo_0_51_apk_version",
    "unsupported_build_then_restart",
    "no_su",
    "su_fallback_syntax",
    "write_does_not_stick",
    "state_file_reused",
}


@pytest.fixture(scope="module")
def quick() -> dict:
    """Quick deploy cases."""
    return _load("quick_formation.json")


def test_quick_deploy_cases_reference_their_images(quick: dict) -> None:
    """Every quick deploy image exists and has the recorded size."""
    paths = {
        case["image"]
        for case in quick["scenarios"] + quick["hosted_scenarios"] + quick["structures"]
    }
    for path in paths:
        assert (DATA / path).stat().st_size == quick["image_size"], path
    on_disk = {
        f"quick_formation/{p.name}" for p in (DATA / "quick_formation").iterdir()
    }
    assert on_disk == paths


def test_quick_deploy_cases_cover_every_outcome(quick: dict) -> None:
    """Writes, refusals and the version paths are all recorded."""
    ids = {case["id"] for case in quick["scenarios"]}
    assert QUICK_SCENARIOS <= ids
    steps = [step for case in quick["scenarios"] for step in case["steps"]]
    assert any(step["writes"] for step in steps)
    assert any(
        step["error"] and step["error"]["class"] == "UnsupportedBuild" for step in steps
    )
    assert any(
        step["error"] and step["error"]["class"] == "RootUnavailable" for step in steps
    )
    assert all(
        not step["writes"]
        for step in steps
        if step["error"] and step["error"]["class"] == "UnsupportedBuild"
    )
    assert quick["pure"]["verified_versions"] == ["0.51.1", "0.52.1", "0.53.1"]


def test_quick_deploy_hosted_cases_cover_the_0_53_1_paths(quick: dict) -> None:
    """The host path, its refusal and its restore are recorded."""
    cases = {case["id"]: case for case in quick["hosted_scenarios"]}
    assert cases["hosted_0_53_1"]["final_diff"] == []
    assert all(step["writes"] for step in cases["hosted_0_53_1"]["steps"])
    refused = cases["hosted_no_function_long_enough"]["steps"]
    assert all(not step["writes"] for step in refused)
    assert all(step["error"]["class"] == "UnsupportedBuild" for step in refused)
    assert cases["hosted_already_patched_without_state"]["final_diff"]


@pytest.fixture(scope="module")
def deploy_cases() -> dict:
    """Deployment cases."""
    return _load("deploy.json")


def test_deploy_cases_cover_every_path(deploy_cases: dict) -> None:
    """Fill rounds, teaching, blocking and both layouts are recorded."""
    sequences = {case["name"]: case for case in deploy_cases["sequences"]}
    assert sequences["teaching_timeout"]["result"]["blocked"] is True
    assert sequences["teaching_second_pass"]["events"] == ["battle"]
    assert sequences["dojo_teaching"]["events"] == ["dojo"]
    fills = [
        line
        for line in sequences["never_registers"]["logs"]
        if line[1].startswith("Bù quân lần")
    ]
    assert len(fills) == FILL_ROUNDS
    assert {case["layout"] for case in deploy_cases["sequences"]} == {"battle", "dojo"}
    for case in deploy_cases["tray_element"] + deploy_cases["dojo_labels"]:
        assert (DATA / "screens" / case["screen"]).is_file()
    elements = {case["element"] for case in deploy_cases["tray_element"]}
    assert None in elements
    assert len(elements) > 1


AUTO_BATTLE_STOPS = (
    "Still on the same screen (",
    "No known screen for a long time, stopping.",
    "Unreadable stage was lost ",
    "was lost with every prepared formation.",
    "không còn đội hình khác, dừng.",
    "không đội hình nào xếp đủ quân",
    "No tatari could be deployed, stopping.",
)


@pytest.fixture(scope="module")
def auto_battle_cases() -> dict:
    """Auto battle cases."""
    return _load("auto_battle.json")


def test_auto_battle_cases_cover_every_stop(auto_battle_cases: dict) -> None:
    """Every way the loop stops is recorded, and every run ends with the stop line."""
    runs = auto_battle_cases["scripted"] + auto_battle_cases["golden"]
    for run in runs:
        assert run["logs"][-1] == ["INFO", "Auto battle stopped."], run["name"]
        assert run["steps"] >= 1, run["name"]
    texts = [line[1] for run in runs for line in run["logs"]]
    for stop in AUTO_BATTLE_STOPS:
        assert any(stop in text for text in texts), stop
    names = {run["name"] for run in runs}
    assert len(names) == len(runs)


def test_auto_battle_screens_exist(auto_battle_cases: dict) -> None:
    """The golden runs and lookups use screens of the screens folder."""
    screens = {s for run in auto_battle_cases["golden"] for s in run["screens"]}
    screens |= {case["screen"] for case in auto_battle_cases["lookups"]}
    for screen in screens:
        assert (DATA / "screens" / screen).is_file(), screen
    ids = [case["id"] for case in auto_battle_cases["lookups"]]
    assert len(ids) == len(set(ids))
    assert any(case["found"] for case in auto_battle_cases["lookups"])
