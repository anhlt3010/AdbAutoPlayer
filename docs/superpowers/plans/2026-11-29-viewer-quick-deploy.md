# Viewer Quick Deploy Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A "Triển khai nhanh" button in the "Đội Hình Mẫu" window that puts the formation on screen into the game with `QuickDeployer`.

**Architecture:** A new Python module `formation_deploy.py` checks the game is on the preparation screen (counter readable), runs `QuickDeployer.deploy`, and returns a status response. A new PyTauri command `quick_deploy_formation` exposes it. The Svelte viewer page calls it for the current formation (battle mode only) and shows the result.

**Tech Stack:** Python 3.12 + pydantic + PyTauri, SvelteKit 3 (Svelte 5 runes), pytest.

**Spec:** `docs/superpowers/specs/2026-11-29-viewer-quick-deploy-design.md`

## Global Constraints

- Battle mode only: `QuickDeployer.cell_for` supports layout `"battle"` (5x5) only; the button is hidden in dojo mode.
- No drag-and-drop fallback; no detection of a running auto battle.
- Nothing is written to RAM and nothing is tapped unless the "Đã triển khai" counter was read first (`not_on_preparation` otherwise).
- Quick deploy press point `(390, 1800)` plus `adb ... vertical_offset` (same as `deploy._get_quick_deployer`); counter read from `BATTLE_LAYOUT.counter_box` with `deploy._COUNTER_PATTERN`.
- Python: Google docstrings (not required under `games/`, but keep one-liners), no bare literals in comparisons, `time.monotonic`, ruff via `uvx ruff check --fix` / `uvx ruff format` from the repo root.
- Frontend: imports `#lib/...` / `#pytauri/...` with file extensions; never hand-edit `src/client/*` (regenerate).
- Run only the test files named in each task, never the full suite.
- Tests do not need a device; patch OCR and ADB.

## Review Focus

- Game not on the preparation screen (camp, fight, map): nothing is patched or tapped, status `not_on_preparation`. Tested in Task 1.
- No device or screenshot failure: `no_device`, no exception to the UI. Tested in Task 1.
- Formation with a species missing from the mapping (`UnknownTatari`) or no root: a readable `failed` message, not a crash. Tested in Task 1.
- Counter below the formation size after the press (a cell has no owned tatari): `partial` with `count`/`needed`. Tested in Task 1.
- A double click on the button: the second click is ignored while the first runs. Covered in Task 3 by the `deploying` guard.

---

### Task 1: `formation_deploy.py` (logic and tests)

**Files:**
- Create: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/formation_deploy.py`
- Create: `src-tauri/src-python/tests/games/clash_of_critters/test_formation_deploy.py`

**Interfaces:**
- Consumes: `QuickDeployer`, `DeployResult` (`quick_formation`, `deployer.py`), errors `UnsupportedBuild`, `UnsupportedLayout`, `QuickDeployError` (`quick_formation/errors.py`), `formation_view.grab_screenshot() -> np.ndarray`, `formation_view._ocr()`, `formation_view._scaled(np.ndarray) -> np.ndarray`, `battle_layout.BATTLE_LAYOUT.counter_box`, `deploy._COUNTER_PATTERN`, `deploy._QUICK_DEPLOY_POINT`.
- Produces (Task 2 relies on these exact names):
  - `QuickDeployStatus = Literal["ok", "partial", "unverified", "no_device", "not_on_preparation", "unsupported", "failed"]`
  - `class QuickDeployUnit(BaseModel)`: `row: int`, `col: int`, `tatari_id: str`
  - `class QuickDeployResponse(BaseModel)`: `status: QuickDeployStatus`, `count: int = 0`, `needed: int = 0`, `message: str | None = None`
  - `def read_deployed_counter(screenshot: np.ndarray) -> int | None`
  - `def quick_deploy_formation(units: list[QuickDeployUnit], grab: Callable[[], np.ndarray] = grab_screenshot, make_deployer: Callable[[Callable[[], int | None]], QuickDeployer] | None = None) -> QuickDeployResponse`

- [ ] **Step 1: Write the failing tests** in `test_formation_deploy.py`, all with a fake `grab` returning `np.zeros((1920, 1080, 3), np.uint8)`, `formation_view._ocr` patched to return an object whose `extract_text` gives `"3/15"` (or `""`), and a fake `make_deployer` returning a `MagicMock` whose `deploy` is set per test:
  - `test_counter_unreadable_does_nothing`: OCR text `""` → `status == "not_on_preparation"`, `make_deployer` never called.
  - `test_no_device`: `grab` raises `RuntimeError` → `status == "no_device"`, `make_deployer` never called.
  - `test_ok`: `deploy` returns `DeployResult(5, 5)` → `status == "ok"`, `count == 5`, `needed == 5`.
  - `test_partial`: `DeployResult(3, 5)` → `status == "partial"`, `count == 3`, `needed == 5`.
  - `test_unverified`: `DeployResult(0, 5, verified=False)` → `status == "unverified"`, `needed == 5`.
  - `test_unsupported_build_and_layout`: `deploy` raises `UnsupportedBuild("x")` then `UnsupportedLayout("x")` → `status == "unsupported"`, `message` contains `"x"`.
  - `test_other_quick_deploy_errors_fail`: `deploy` raises `UnknownTatari("t")`, `GameNotRunning("g")`, `RootUnavailable("r")` → `status == "failed"`, `message` contains the text.
  - `test_units_reach_the_deployer`: `deploy` is called once with the same `row`/`col`/`tatari_id` values passed in.
  - `test_read_deployed_counter`: OCR `"Đã triển khai: 7/15"` → `7`; `"abc"` → `None`.

- [ ] **Step 2: Run to verify they fail**

Run (from `src-tauri/`): `uv run pytest src-python/tests/games/clash_of_critters/test_formation_deploy.py -q`
Expected: FAIL (import error, module missing).

- [ ] **Step 3: Implement the module** with the signatures above. Behavior: `grab()` (exception → `no_device`); `read_deployed_counter(screenshot)` crops `BATTLE_LAYOUT.counter_box` from `_scaled(screenshot)` and applies `_COUNTER_PATTERN` to `_ocr().extract_text(crop)`; counter `None` → `not_on_preparation` before touching RAM; then `deployer = make_deployer(lambda: read_deployed_counter(grab()))` and `deployer.deploy(units)`; map `DeployResult` (`verified` False → `unverified`, `complete` → `ok`, else `partial`) and errors (`UnsupportedBuild`/`UnsupportedLayout` → `unsupported`, any other `QuickDeployError` → `failed`, message `str(error)`; any other `Exception` → `failed` with `repr`). The default `make_deployer` builds `AdbController()` once and returns `QuickDeployer(shell=lambda cmd: controller.d.shell(cmd, encoding=None), press_quick_deploy=<tap of _QUICK_DEPLOY_POINT with vertical_offset via controller.tap>, read_deployed_count=<the argument>, state_dir=SettingsLoader.get_app_config_dir())`; look at `AdbController.tap` (adb_controller.py:315) and `deploy._get_quick_deployer` for the exact coordinate types and offset handling.

- [ ] **Step 4: Run to verify they pass**

Run: `uv run pytest src-python/tests/games/clash_of_critters/test_formation_deploy.py -q`
Expected: all tests of the file pass (9 passed).

- [ ] **Step 5: Lint and commit**

Run from the repo root: `uvx ruff check --fix` and `uvx ruff format`.

```bash
git add src-tauri/src-python/adb_auto_player/games/clash_of_critters/formation_deploy.py src-tauri/src-python/tests/games/clash_of_critters/test_formation_deploy.py
git commit -m "feat: quick deploy the viewer formation into the game"
```

---

### Task 2: PyTauri command and regenerated client

**Files:**
- Modify: `src-tauri/src-python/adb_auto_player/__main__.py` (after `get_formation_view`, ~line 603; add the imports near line 67)
- Modify (regenerated, not by hand): `src/client/apiClient.ts`, `src/client/_apiTypes.d.ts`
- Test: `src-tauri/src-python/tests/test_tauri_queue_handler.py` is not involved; no new test file (the command is a thin wrapper, its logic is covered in Task 1).

**Interfaces:**
- Consumes: `QuickDeployUnit`, `QuickDeployResponse`, `quick_deploy_formation` (Task 1).
- Produces: command `quick_deploy_formation` with input `QuickDeployBody` (`ProfileContext` + `units: list[QuickDeployUnit]`) and output `QuickDeployResponse`; TS function `quickDeployFormation(body, options?)` in `apiClient.ts`.

- [ ] **Step 1: Add `class QuickDeployBody(ProfileContext)` with `units: list[QuickDeployUnit]`** and `async def quick_deploy_formation(app_handle: AppHandle, body: QuickDeployBody) -> QuickDeployResponse` decorated with `@tauri_profile_aware_command`, in the same shape as `get_formation_view` (`copy_context`, `run_in_executor(_executor, ...)`). Docstring: "Clash of Critters: put a formation on the field with the game's Quick Deploy. Sends input to the device." (it becomes the TS doc comment).

- [ ] **Step 2: Regenerate the client** with the project's generator (headers of both files name `pytauri-gen-ts` and `json-schema-to-typescript`; find how the repo runs them, e.g. the `scripts` in `package.json` or `src-tauri/`; `pnpm tauri dev` also regenerates it). Check `git diff src/client` shows only the new command, `QuickDeployBody`, `QuickDeployUnit`, `QuickDeployResponse` and `quickDeployFormation`.

- [ ] **Step 3: Verify** the Python module still imports: `uv run python -c "import adb_auto_player.__main__"` from `src-tauri/` (needs the PyTauri extension; if that fails for a missing extension module, run `uv run pytest src-python/tests/test_tauri_queue_handler.py -q` instead, it imports `__main__`). Expected: no error / tests pass.

- [ ] **Step 4: Lint and commit**

```bash
git add src-tauri/src-python/adb_auto_player/__main__.py src/client
git commit -m "feat: add the quick_deploy_formation command"
```

---

### Task 3: Viewer button and texts

**Files:**
- Modify: `src/routes/formation-viewer/+page.svelte` (import at line 4; state near line 39; nav at lines 275-302)
- Modify: `src/lib/i18n/vn.json` (new keys beside `"Previous formation"`, line 47)

**Interfaces:**
- Consumes: `quickDeployFormation(body)` from `#pytauri/apiClient.ts` and the `QuickDeployResponse` statuses (Task 2).
- Produces: nothing for later tasks.

- [ ] **Step 1: Add the call.** `let deploying = $state(false)` and `let deployMessage = $state<string | null>(null)`. `async function deploy()`: return if `deploying` or `!current`; set `deploying = true`, clear the message; call `quickDeployFormation({ profile_index: profileIndex, units: current.units.map(({ row, col, tatari_id }) => ({ row, col, tatari_id })) })`; set `deployMessage` from the status; a thrown error sets the `failed` text with the error; `finally` sets `deploying = false`. Clear `deployMessage` when `formationIndex` or `view` changes.

- [ ] **Step 2: Add the button** in the `<header class="bar">` before the refresh button, rendered only when `mode === "battle" && current`, `disabled={deploying}`, label `$t("Quick deploy")`, `title`/`aria-label` the same; show `{deployMessage}` in a `<p class="note">` under the header (reuse the `problem`/`note` classes).

- [ ] **Step 3: Texts.** Add these `vn.json` entries (English key → Vietnamese): `"Quick deploy"` → `"Triển khai nhanh"`; status messages, with `{{count}}`/`{{needed}}` placeholders where noted: ok `"Đã xếp {{count}}/{{needed}} quân."`; partial `"Chỉ xếp được {{count}}/{{needed}} quân."`; unverified `"Đã bấm Triển Khai Nhanh cho {{needed}} ô, hãy kiểm tra màn hình."`; no_device `"Không tìm thấy thiết bị."`; not_on_preparation `"Game chưa ở màn hình chuẩn bị chiến đấu."`; unsupported `"Phiên bản game chưa được hỗ trợ: {{message}}"`; failed `"Không triển khai nhanh được: {{message}}"`. Use the English sentence as the key like the existing entries.

- [ ] **Step 4: Verify** (from the repo root): `pnpm check` → 0 errors; `pnpm prettier-write`. Then a live check, since the button needs the full app: `pnpm tauri dev`, open the viewer on the preparation screen, press the button → counter rises and the message reads "Đã xếp n/N quân."; press it on the camp screen → "Game chưa ở màn hình chuẩn bị chiến đấu." and nothing is tapped. Per CLAUDE.md, check MuMu yourself (`Get-Process`, `adb devices`, `pidof com.farlightgames.pgame.gp.vn`), and ask the user before the first press that taps or patches the game.

- [ ] **Step 5: Commit**

```bash
git add src/routes/formation-viewer/+page.svelte src/lib/i18n/vn.json
git commit -m "feat: quick deploy button in the formation viewer"
```

- [ ] **Step 6: Update `games/clash_of_critters/CLAUDE.md`** (formation viewer paragraph): one sentence that the battle-mode viewer has a "Triển khai nhanh" button (`formation_deploy.quick_deploy_formation`, command `quick_deploy_formation`) that sends input, refuses when the counter is unreadable, and needs a full app build. Commit with `docs: note the viewer quick deploy button`.
