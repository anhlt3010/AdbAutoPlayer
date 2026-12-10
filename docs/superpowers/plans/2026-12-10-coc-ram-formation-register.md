# Read the formation from RAM and register it Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A third tab "Đọc RAM" in the `formation-viewer` window that reads the stage and the field formation of the normal story preparation screen from the game's RAM, shows them, and registers them on the formations server.

**Architecture:** `formation_ram.py` walks the Lua heap read-only (reusing `DeviceMemory`/`LuaState`) into a raw lineup, then a pure function converts it to the server's unit shape. `formation_register.py` logs in and POSTs with an injectable HTTP layer. Two PyTauri commands in `__main__.py` expose them; a Svelte component renders the tab. The password comes from the profile settings inside the command.

**Tech Stack:** Python 3.12 (pydantic, urllib, pytest), PyTauri, SvelteKit 3 + TypeScript.

**Spec:** `docs/superpowers/specs/2026-12-10-coc-ram-formation-register-design.md` (approved). RAM paths: memory note `lineup-ram-findings`.

## Global Constraints

- Stage only (no Võ Đường); one stage per registration; reading never sends input and never patches the game.
- Lua paths (all under `_G.ed` unless noted): `StageBattleController.params.viewType == 'BattlePrepare'`; stage id `StageController.stageModel._stageID`; label `_G.config.StageTable[stageID]` column 4 (`DisplayName`), boss flag column 6; field `StageBattleController.battleUnitSystem.unitList` (1..15), per unit `camp` (1 = ours), `tid`, `petData.evoTID`, `petData.showShiny`, `level`, `ai.gridX` (1..5), `ai.gridY`; deploy limit `StageBattleController.waveConfig.CanDeployNum`. Never use `StageBattleController.chapterID` (stale).
- Cell: `col = gridX`, `row = 6 - gridY`. Evolution id: `<tatari_id>-<evoTID>` plus `g` when `showShiny`; `tatari_id` from the inverse of `TatariMap` (`quick_formation/mapping.py`, `tatari_to_tid.json` plus override); the id must exist in `TatariDb`.
- `level` sent = highest `level` of the read units.
- Server: `POST /api/login {password}` sets cookie `tata_session`; `POST /api/stages/<stage>/formations {units:[{row,col,evolution_id}], level}`; answer 200 `{"results": {"<stage>": "added"|"duplicate"}}`; 401 wrong password, 429 locked, 422/400 `{"error": reason}`. Base URL: `COC_API_URL` or `https://coc.lta90.site` (same as `tatari_api.py`).
- Password never logged, never in a response, never in the request body from the UI. Stage must match `^\d+-\d+$`.
- Ruff (88 cols, Google docstrings outside `games/` and `tests/`, no bare literals in comparisons, `X | None`), `time.monotonic` not `time.time`. Run only the targeted tests from `src-tauri/`: `uv run pytest src-python/tests/games/clash_of_critters/<file> -q`. Lint with `uvx ruff check --fix` / `uvx ruff format` from the repo root.
- `Point` equality is always true here: compare `(x, y)`.
- Tab, commands in `src/client/*` (edited by hand) and the new setting need a full app build; a patch zip carries only Python.
- Commit steps below only happen when the user asks for commits (project rule); otherwise skip them.

## Review Focus

- Unit with a `tid` or evolution missing from the maps/db: `unmapped_unit`, nothing guessed (Task 2 test).
- Two units with the same `tatari_id` on the field: shown, and registering answers `rejected` locally without calling the server (Tasks 2, 3).
- Enemy or other-camp units in `unitList`: ignored (Task 2 test).
- Empty password, or server unreachable / slow: `no_password` with no request, `unreachable` with no traceback and no password in the text (Task 3 tests).
- Game not on the preparation screen, or label not `\d+-\d+`: `not_on_preparation` / `unsupported_stage`, no units returned (Task 2 tests).

---

### Task 1: Settings field for the server password

**Files:**
- Modify: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/settings.py`
- Modify: `src-tauri/settings/ClashOfCritters.toml`
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_formation_server_settings.py`

**Interfaces:**
- Produces: `FormationServerSettings(BaseModel)` with `password: str = ""`, and `Settings.formation_server: FormationServerSettings` (title "Server đội hình").

- [ ] **Step 1: Write the failing tests** in the new file: `test_password_defaults_to_empty` (`Settings().formation_server.password == ""`), `test_password_loads_from_toml` (write a TOML with `[formation_server]\npassword = "abc"` to `tmp_path`, `Settings.from_toml(path).formation_server.password == "abc"`).
- [ ] **Step 2: Run** `uv run pytest src-python/tests/games/clash_of_critters/test_formation_server_settings.py -q`. Expected: FAIL (no attribute).
- [ ] **Step 3: Add `FormationServerSettings`** with `Field(default="", title="Mật khẩu server đội hình", description=...)` (Vietnamese: the password used by "Đăng ký đội hình" in the formation viewer, stored as plain text in the profile settings) and the `formation_server` group on `Settings`; add `[formation_server]` / `password = ""` to `ClashOfCritters.toml`. If the settings form supports a password/format hint in `json_schema_extra`, use it; otherwise leave it plain.
- [ ] **Step 4: Run the test file again.** Expected: 2 passed.
- [ ] **Step 5: Commit** (only if the user asked): `feat: server password setting for formation register`.

### Task 2: RAM reader and conversion (`formation_ram.py`)

**Files:**
- Create: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/formation_ram.py`
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_formation_ram.py`

**Interfaces:**
- Consumes: `LuaState`/`DeviceMemory` (`quick_formation/luastate.py`, `memory.py`: `LuaState.table(address, arrays=True) -> dict`, reference values come back as `{"type": 5, "address": int}`), `TatariMap` (`quick_formation/mapping.py`), `TatariDb.get(evolution_id) -> Sprite | None` (`tatari_db.py`), `ViewUnit` and `sprite_data_uri` (`formation_view.py`), `get_api()` (`tatari_api.py`).
- Produces:
  - `RamFormationStatus = Literal["ok","no_device","no_root","game_not_running","not_on_preparation","empty_field","unmapped_unit","unsupported_stage","unsupported","error"]`
  - `RawUnit` dataclass `(camp:int, tid:int, evo_tid:int, shiny:bool, level:int, grid_x:int, grid_y:int)`; `RawLineup` dataclass `(view_type:str|None, stage_id:int|None, stage_label:str|None, is_boss:bool, deploy_limit:int|None, units:list[RawUnit])`
  - `read_raw_lineup(lua: LuaState) -> RawLineup` (never raises for a missing path: it yields `view_type=None` or empty `units`)
  - `RamFormationResponse(BaseModel)`: `status`, `message: str | None = None`, `stage: str | None = None`, `stage_id: int | None = None`, `is_boss: bool = False`, `level: int | None = None`, `deploy_limit: int | None = None`, `units: list[ViewUnit] = []`, `sprites: dict[str, str] = {}`
  - `convert_lineup(raw: RawLineup, tatari_map: TatariMap, db: TatariDb) -> RamFormationResponse` (pure, no sprites)
  - `read_ram_formation(make_lua: Callable[[], LuaState] | None = None, api: TatariApi | None = None) -> RamFormationResponse` (default builds the device connection like `formation_deploy._default_make_deployer`: `AdbController()`, `resolve_display_targeting(_PACKAGE_NAME_PREFIXES)`, `DeviceMemory(shell=lambda c: controller.d.shell(c, encoding=None))`, `attach()`, `LuaState(mem)`; adds sprites through `sprite_data_uri`)

- [ ] **Step 1: Write the failing tests** (pure, no device):
  - `test_cell_conversion`: unit `gridX=3, gridY=1` -> `col == 3, row == 5`; `gridX=1, gridY=4` -> `row == 2`.
  - `test_evolution_id_plain_and_glitter`: `tid` of `water-13`, `evo_tid=2`, shiny False -> `water-13-2`; shiny True -> `water-13-2g` (use a tiny fake `TatariDb` holding those ids and a `TatariMap` with the override dict).
  - `test_other_camp_ignored`: a `camp=2` unit is absent from `units`.
  - `test_unmapped_tid`: unknown `tid` -> `status == "unmapped_unit"`, `units == []`, message names the tid.
  - `test_unknown_evolution`: id not in the db -> `unmapped_unit`.
  - `test_not_on_preparation`: `view_type != "BattlePrepare"` or `None` -> `not_on_preparation`, no units.
  - `test_bad_stage_label`: label `"X-1"` or `None` -> `unsupported_stage`.
  - `test_empty_field`: no `camp == 1` unit -> `empty_field`.
  - `test_level_is_max_and_boss_flag`: levels 570/573 -> `level == 573`; `is_boss` copied; `deploy_limit` copied.
  - `test_duplicate_tatari_is_kept`: two units of the same tatari are both returned with `status == "ok"` (rejection happens at register time).
  - `test_read_raw_lineup_with_fake_lua`: a `FakeLua` whose `.table(address)` serves nested dicts (globals -> `ed` -> `StageBattleController` ... and `config.StageTable`) returns the expected `RawLineup` for stage id 2330 -> label `"30-10"`, `is_boss True`; and a `FakeLua` missing `unitList` returns empty `units` without raising.
- [ ] **Step 2: Run** `uv run pytest src-python/tests/games/clash_of_critters/test_formation_ram.py -q`. Expected: FAIL (module missing).
- [ ] **Step 3: Implement `read_raw_lineup`, `convert_lineup`, `read_ram_formation`.** `tatari_id` lookup = inverse of `TatariMap` (add a small `tatari_for_tid(tid) -> str | None` helper in this module using the map's base+override dicts). Statuses for the device layer: no device -> `no_device`; `su` unavailable -> `no_root`; no game pid -> `game_not_running`; `UnsupportedBuild` or a missing path -> `unsupported`; any other exception -> `error` (log at warning without the heap content). Decode only the tables on the path (the full `ed` decode costs ~20-30 s); use `LuaState.table` on the specific addresses and prefetch via `mem.prefetch` for `unitList` entries.
- [ ] **Step 4: Run the test file.** Expected: all pass.
- [ ] **Step 5: Lint** `uvx ruff check --fix && uvx ruff format` from the repo root. Commit only if asked: `feat: read the lineup and stage from game RAM`.

### Task 3: Register client (`formation_register.py`)

**Files:**
- Create: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/formation_register.py`
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_formation_register.py`

**Interfaces:**
- Consumes: `DEFAULT_BASE_URL`, `BASE_URL_ENV`, `_TIMEOUT_SECONDS` conventions from `tatari_api.py`.
- Produces:
  - `RegisterStatus = Literal["added","duplicate","no_password","wrong_password","locked","rejected","unreachable","error"]`
  - `RegisterUnit(BaseModel)`: `row:int`, `col:int`, `evolution_id:str`
  - `RegisterResponse(BaseModel)`: `status`, `message: str | None = None`
  - `HttpReply` dataclass `(status:int, body:dict, cookie:str | None)`; `Transport = Callable[[str, dict, str | None], HttpReply]` (url, JSON payload, cookie to send -> reply; raises `OSError` when unreachable)
  - `urllib_transport(url, payload, cookie) -> HttpReply`
  - `load_server_password(settings_dir: Path) -> str` (reads `<settings_dir>/ClashOfCritters.toml` through `Settings.from_toml`; `""` when the file or the group is missing; confirm the file name against how `ClashOfCritters` loads its settings in `games/clash_of_critters/main.py`, near `Settings.from_toml(self.settings_file_path)`)
  - `register_formation(stage: str, units: list[RegisterUnit], level: int | None, password: str, base_url: str | None = None, transport: Transport = urllib_transport) -> RegisterResponse`

- [ ] **Step 1: Write the failing tests** with a fake transport recording calls:
  - `test_empty_password_sends_nothing` -> `no_password`, zero calls.
  - `test_login_then_post_with_cookie`: first call to `<base>/api/login` with `{"password": "pw"}` returning cookie `tata_session=T`; second call to `<base>/api/stages/30-10/formations` with the cookie `tata_session=T` and payload `{"units":[{"row":1,"col":2,"evolution_id":"grass-4-3"}],"level":570}`; answer `{"results":{"30-10":"added"}}` -> `added`.
  - `test_duplicate`: results `duplicate` -> `duplicate`.
  - `test_wrong_password` (login 401), `test_locked` (login 429), `test_rejected_with_reason` (POST 422 `{"error":"duplicate tatari_id ..."}` -> `rejected`, message contains the reason).
  - `test_unreachable`: transport raises `OSError("boom")` -> `unreachable`, no exception.
  - `test_local_validation_rejects_without_calls`: duplicate cell, row 6, empty units, duplicate `tatari_id` (evolution ids `grass-4-3` and `grass-4-4`), stage `"x"` -> `rejected`, zero calls.
  - `test_password_never_in_message_or_log`: with `caplog`, run a wrong-password and an unreachable case with password `"s3cret"`; assert it appears in no `message` and no log record.
  - `test_load_server_password_missing_file` (`""`) and `test_load_server_password_value` (tmp TOML with `[formation_server]\npassword = "pw"` -> `"pw"`).
  - `test_base_url_from_env`: with `COC_API_URL=http://127.0.0.1:8000/` the calls use `http://127.0.0.1:8000/api/login`.
- [ ] **Step 2: Run** `uv run pytest src-python/tests/games/clash_of_critters/test_formation_register.py -q`. Expected: FAIL.
- [ ] **Step 3: Implement.** Local validation: stage `^\d+-\d+$`, non-empty units, rows/cols 1..5, no repeated cell, no repeated tatari (the tatari is `evolution_id.rsplit("-", 1)[0]`). Cookie: take the `tata_session=...` pair from the login reply's `Set-Cookie` and send it as `Cookie`. `urllib_transport` uses the same timeout and `User-Agent: AdbAutoPlayer` as `tatari_api.py`, returns 4xx/5xx as an `HttpReply` (not an exception), and raises `OSError` only for network errors.
- [ ] **Step 4: Run the test file.** Expected: all pass.
- [ ] **Step 5: Lint.** Commit only if asked: `feat: register a formation on the formations server`.

### Task 4: PyTauri commands and the hand-edited client

**Files:**
- Modify: `src-tauri/src-python/adb_auto_player/__main__.py` (next to `quick_deploy_formation`, around line 638-660)
- Modify: `src/client/apiClient.ts`, `src/client/_apiTypes.d.ts` (by hand, same style as `get_formation_view`)
- Modify: `src/lib/formation/types.ts`
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_ram_commands.py`

**Interfaces:**
- Consumes: Task 2 `read_ram_formation`, `RamFormationResponse`; Task 3 `register_formation`, `RegisterUnit`, `RegisterResponse`; Task 1 `Settings.formation_server.password`.
- Produces: commands `read_ram_formation(body: ProfileContext) -> RamFormationResponse` and `register_formation(body: RegisterFormationBody) -> RegisterResponse` with `RegisterFormationBody(ProfileContext)`: `stage: str`, `units: list[RegisterUnit]`, `level: int | None = None`; TS functions `readRamFormation` and `registerFormation`; type aliases `RamFormation` and `RamUnit` in `types.ts`.

- [ ] **Step 1: Write the failing test** in `test_ram_commands.py`: `test_register_body_has_no_password_field` (`"password" not in RegisterFormationBody.model_fields`) and `test_register_body_fields` (`stage`, `units`, `level` present).
- [ ] **Step 2: Run** `uv run pytest src-python/tests/games/clash_of_critters/test_ram_commands.py -q`. Expected: FAIL (class missing).
- [ ] **Step 3: Implement** the two commands with the same `copy_context` + `_executor` pattern as `quick_deploy_formation`, with docstrings (read: "never sends input"; register: "sends the formation to the server"). `register_formation` calls `load_server_password(SettingsLoader.settings_dir())` (Task 3) and passes it to `register_formation`. Register the commands wherever `get_formation_view` is registered (follow its references), then add the TS client entries and aliases.
- [ ] **Step 4: Run** the test file plus `pnpm check` (from the repo root). Expected: tests pass, no new type errors.
- [ ] **Step 5: Lint.** Commit only if asked: `feat: commands to read and register a RAM formation`.

### Task 5: The "Đọc RAM" tab

**Files:**
- Create: `src/lib/components/formation/RamRegister.svelte`
- Modify: `src/routes/formation-viewer/+page.svelte` (tab type, tab button, panel; the stage bar and formation view only for `tab === "formation"`; the new tab is hidden while `mode === "dojo"`)
- Modify: `src/lib/i18n/vn.json` (and `en.json` if it exists) for the new texts

**Interfaces:**
- Consumes: `readRamFormation`, `registerFormation` (Task 4), `FormationGrid` (props `units`, `sprites`, `rows`, `columns`), `$t` for texts.
- Produces: `RamRegister.svelte` with prop `profileIndex: number`.

- [ ] **Step 1: Implement the component.** State: `ram: RamFormation | null`, `reading`, `registering`, `message`. Button "Đọc từ RAM" calls `readRamFormation({ profile_index })` (disabled while reading; shows "Đang đọc…", the first read can take ~30 s). On `ok`: show `stage` with a boss badge when `is_boss`, `Lv {level}`, `{units.length}/{deploy_limit}` (marked when fewer), and `FormationGrid` with the sprites. Other statuses show a Vietnamese message (`not_on_preparation`: "Hãy mở màn hình chuẩn bị trận (stage chính)"; `no_root`, `no_device`, `game_not_running`, `empty_field`, `unmapped_unit` with the server message, `unsupported_stage`, `unsupported`, `error`) and clear any previous read. Button "Đăng ký đội hình" is enabled only when `ram.status === "ok"` and nothing is running; clicking asks a confirm line "Đăng ký đội hình hiện tại cho stage {stage}?" (inline Yes/No, no browser `confirm()`), then calls `registerFormation({ profile_index, stage, units: ram.units.map(({row,col,evolution_id}) => ...), level })`. Show a message per status (`added`, `duplicate`, `no_password`: "Hãy nhập mật khẩu trong Cài đặt", `wrong_password`, `locked`, `rejected` with reason, `unreachable`, `error`). A new read clears the register message and disables the register button until it finishes.
- [ ] **Step 2: Wire it into the page** following the existing "cards" tab pattern (extra tab button after the cards one; the panel mounted with `class:hidden`).
- [ ] **Step 3: Run** `pnpm check` and `pnpm prettier-write` from the repo root. Expected: no errors.
- [ ] **Step 4: Commit** only if asked: `feat: RAM tab in the formation viewer`.

### Task 6: Manual acceptance on a local server

**Files:** none (a short result note may go in the spec's end).

- [ ] **Step 1: Start the local server** from `N:\00_PersonalProject\AdbAuto-CoC\GIT\tataformations`: `TATA_PASSWORD=test python server/server.py` (port 8000); set `COC_API_URL=http://127.0.0.1:8000` for the app and `password = "test"` in the profile settings. Never point acceptance at `coc.lta90.site`.
- [ ] **Step 2: On MuMu at the story preparation screen** press "Đọc từ RAM": the stage must equal the on-screen label, the grid must match the field (cells and sprites), the count must match "Đã triển khai".
- [ ] **Step 3: Staleness checks** (not measured yet): drag one unit to another cell and read again (grid must follow); leave the preparation screen and read (must answer `not_on_preparation`, no stale units). If either fails, stop and report: a second check is needed before this is declared done.
- [ ] **Step 4: Register** and check the answer `added`, the file under the local server's `tatari_formations/.../manual`, a second press `duplicate`, a wrong password `wrong_password`, the server stopped `unreachable`.
- [ ] **Step 5: Run the targeted Python test files** (Tasks 1-4) once more and report the pass counts.
