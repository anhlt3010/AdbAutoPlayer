# Auto battle: confirm the "missing tatari" popup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The auto battle presses "Xác Nhận" on the popup "Bạn có thể triển khai thêm N Tatari. Tiếp tục chứ?" and goes on.

**Architecture:** A new helper `_confirm_missing_tatari_popup()` in `AutoBattleMixin`, modelled on `_close_pinball_reward_screen()`. It needs the popup title template, then taps the popup's own confirm button template. It runs at the start of every `_auto_battle_step`.

**Tech Stack:** Python 3.12, OpenCV template matching through `find_any_template`, pytest.

**Spec:** `docs/superpowers/specs/2026-12-10-coc-auto-battle-missing-tatari-popup-design.md`

## Global Constraints

- Screen size 1080x1920; templates are cut from a real capture of that size (a downscaled crop does not match).
- Ruff line length 88, Google docstrings, `X | None` typing; no bare literals in comparisons.
- Never tap "Xác Nhận" without the popup title ("Xác Nhận" shows on the pinball and rally screens).
- No new setting; Võ Đường Huy Hiệu is out of scope.
- Run only the targeted test files (never the full suite), from `src-tauri/`.

## Review Focus

- The popup text with another number ("thêm 3 Tatari"): the title template excludes the number, so it must still match.
- The pinball "Xác Nhận" popup or its title on screen: nothing tapped by the new helper.
- Popup title seen but the button not found (animation): nothing tapped, no exception, the loop goes on.
- The popup on screen for several polls in a row: each poll taps again and the stuck-screen counter is reset, so the run does not stop.
- A common button or the pinball reward screen shown together with the popup: the helper is not reached before them (order of the checks) and nothing breaks.

---

### Task 1: Confirm the missing-tatari popup

**Files:**
- Create: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/templates/missing_tatari_title.png`
- Create: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/templates/missing_tatari_confirm.png`
- Create: `src-tauri/src-python/tests/games/clash_of_critters/data/missing-tatari-popup.png`
- Modify: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/auto_battle.py` (constants near line 52, `_auto_battle_step` line 140, new method after `_close_pinball_reward_screen`)
- Modify: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/CLAUDE.md` (Auto Battle section, patch-zip needs nothing: the whole `templates/` folder is bundled)
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_auto_battle_flow.py`

**Interfaces:**
- Consumes: `AutoBattleMixin.find_any_template(list[str]) -> match | None`, `self.tap(match, log=False)`.
- Produces: constants `MISSING_TATARI_TITLE = "missing_tatari_title.png"`, `MISSING_TATARI_CONFIRM = "missing_tatari_confirm.png"`; method `_confirm_missing_tatari_popup(self) -> bool` (True when it tapped).

- [ ] **Step 1: Make the templates and the test capture.** Copy the live capture `C:/Users/anhlt/AppData/Local/Temp/claude/s/393495817891/scratchpad/scr.png` to `tests/games/clash_of_critters/data/missing-tatari-popup.png` (1080x1920). With a small Python/PIL script kept outside the repo, crop `missing_tatari_title.png` from the line "Tiếp tục chứ?" (about x 360-720, y 925-985; exclude the line above, its number changes) and `missing_tatari_confirm.png` from the green "Xác Nhận" button (about x 610-980, y 1042-1182). Look at both crops with Read and adjust the boxes until each shows only its element.

- [ ] **Step 2: Write the failing tests** in `test_auto_battle_flow.py`, after `test_the_confirm_button_alone_is_not_tapped`; import the two new constants:
  - `test_the_missing_tatari_templates_exist`: both files are in the `templates` folder.
  - `test_the_missing_tatari_popup_is_confirmed`: `_show(bot, MISSING_TATARI_TITLE, MISSING_TATARI_CONFIRM)`; `_auto_battle_step()` is True; `_tapped(bot) == [MISSING_TATARI_CONFIRM]`.
  - `test_the_missing_tatari_button_alone_is_not_tapped`: `_show(bot, MISSING_TATARI_CONFIRM)`; no tap.
  - `test_the_pinball_confirm_button_is_not_taken_for_the_missing_tatari_one`: `_show(bot, PINBALL_REWARD_CONFIRM)`; no tap.
  - `test_the_missing_tatari_title_without_the_button_taps_nothing`: `_show(bot, MISSING_TATARI_TITLE)`; step True, no tap.
  - `test_the_missing_tatari_popup_does_not_count_as_a_stuck_screen`: show the popup `IDLE_LIMIT` times with `_same_screen_polls` already high; every `_auto_battle_step()` stays True.
  - `test_a_common_button_comes_before_the_missing_tatari_popup`: `bot._tap_common_button` returns True with the popup shown; no tap of the confirm button.
  - `test_the_missing_tatari_templates_match_the_live_capture`: load `data/missing-tatari-popup.png` and run the repo's real template matcher (use the same helper the other real-image tests of this folder use, e.g. in `test_rally*.py`) for both templates; both match at the default threshold, and the confirm match's centre is inside x 610-980, y 1042-1182.

- [ ] **Step 3: Run them to verify they fail**

Run (from `src-tauri/`): `uv run pytest src-python/tests/games/clash_of_critters/test_auto_battle_flow.py -q -k missing_tatari`
Expected: FAIL with an ImportError on `MISSING_TATARI_TITLE`.

- [ ] **Step 4: Implement** in `auto_battle.py`: the two constants (with a comment: "Popup "Bạn có thể triển khai thêm N Tatari. Tiếp tục chứ?" after Chiến Đấu with a short field; the title line is the one without the number; the button is only tapped together with the title"), `_confirm_missing_tatari_popup(self) -> bool` (title not found -> False; button not found -> False; else log "Đội hình thiếu Tatari, xác nhận.", `self.tap(confirm, log=False)`, True), and call it in `_auto_battle_step` in the existing `if` on line 140 **after** `_tap_common_button()` and `_close_pinball_reward_screen()` (so the existing resets of `_idle_since` and `_same_screen` apply).

- [ ] **Step 5: Run the targeted test file to verify it passes**

Run (from `src-tauri/`): `uv run pytest src-python/tests/games/clash_of_critters/test_auto_battle_flow.py -q`
Expected: all pass (show the pass count).

- [ ] **Step 6: Update the docs.** In the game `CLAUDE.md`, Auto Battle section, after the pinball reward bullet, add a bullet: the popup, the two templates, that the button is only tapped with the title, and that Võ Đường does not use it yet. Add the two template names to the design doc only if it lists templates (it does not).

- [ ] **Step 7: Lint**

Run (from the repo root): `uvx ruff check --fix` then `uvx ruff format`
Expected: no remaining errors.

- [ ] **Step 8: Commit**

```bash
git add src-tauri/src-python/adb_auto_player/games/clash_of_critters/auto_battle.py src-tauri/src-python/adb_auto_player/games/clash_of_critters/templates/missing_tatari_title.png src-tauri/src-python/adb_auto_player/games/clash_of_critters/templates/missing_tatari_confirm.png src-tauri/src-python/adb_auto_player/games/clash_of_critters/CLAUDE.md src-tauri/src-python/tests/games/clash_of_critters/test_auto_battle_flow.py src-tauri/src-python/tests/games/clash_of_critters/data/missing-tatari-popup.png docs/superpowers/specs/2026-12-10-coc-auto-battle-missing-tatari-popup-design.md docs/superpowers/plans/2026-12-10-coc-auto-battle-missing-tatari-popup.md
git commit -m "feat: auto battle confirms the missing tatari popup"
```

The working tree holds unrelated changes: add only the files above.
