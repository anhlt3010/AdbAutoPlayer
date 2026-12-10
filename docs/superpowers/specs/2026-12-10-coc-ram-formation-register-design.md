# Clash of Critters: read the formation from RAM and register it on the server

Date: 2026-12-10. Status: draft for approval.

## Intent

The user finds good formations by playing. Today a formation reaches the public
server (`https://coc.lta90.site`, code in `N:\00_PersonalProject\AdbAuto-CoC\GIT\tataformations\server`)
only through the mapper tools. They want to put a formation on the field of the
game, press one button in the formation viewer window ("Đội hình mẫu"), see what
the game holds (stage and formation), and press a second button to register it
on the server so the auto battle and everybody else can use it.

## Goals

- A third tab in the `formation-viewer` window with a button "Đọc từ RAM" that,
  on press (never automatically), reads the stage and the formation of the
  **normal story battle preparation screen** from the game's RAM and shows them.
- A button "Đăng ký đội hình" that sends what was read to the server.
- The server password is typed by the user in the Clash of Critters settings and
  never travels through the UI of the tab.
- Reading only reads memory: no tap, no patch, no input to the game.

## Non-goals

- Võ Đường (dojo) formations: decided out of scope for this version (not
  researched in RAM; add later after its own spike).
- Registering one formation for several stages at once (the API's `stages`
  list): one read = one stage.
- Editing a read formation before sending, picking among formations, any
  automatic or periodic read.
- Works without root, or by screen recognition (see Approaches).

## Anti-goals

- A wrong formation on the public server is the worst outcome. Never send
  something the tab did not show, never send a read that is stale or not from the
  preparation screen, never send an empty or partial board.
- The password must not appear in logs, in the UI, in error texts or in the URL.

## Constraints

- Needs a rooted MuMu (same requirement as quick deploy); `DeviceMemory` /
  `LuaState` of `games/clash_of_critters/quick_formation/` are reused.
- The Lua heap layout is the game's own: it can change with a game update.
  Anything not found answers a status, never an exception, and never guesses.
- A patch zip carries only the Python part. The new tab, its two PyTauri
  commands in `src/client/` (edited by hand, as for the other viewer commands)
  and the new settings field need a **full app build**; a new setting field
  appears in an existing profile only after its settings are reset or edited.
- `Point` equality is always true in this repo: compare `(x, y)`.
- Repo rules: Ruff Google docstrings outside `games/` and `tests/`, no bare
  literals in comparisons, run only the targeted tests.

## What was measured in RAM (live, 2026-12-10, stage 30-10, 15/15 deployed)

Saved in the memory note `lineup-ram-findings`. Read-only walk of the Lua heap
(`_G.ed`):

- Screen kind: `StageBattleController.params.viewType == 'BattlePrepare'`.
- Stage: `StageController.stageModel._stageID` (global index, 2330). The label is
  `config.StageTable[stageID]` column 4 (`DisplayName`, "30-10"; header
  `StageHeaderTable` is 0-based, Lua columns 1-based). It matched the screen.
  `StageBattleController.chapterID` (27) was stale and must not be used.
- Formation: `StageBattleController.battleUnitSystem.unitList` (array 1..15).
  Per unit: `camp` (1 = ours), `tid` (species), `petData.evoTID` (evolution),
  `petData.showShiny` / `isShinyUnlocked` (glitter), `level`, cell in
  `ai.gridX` (1..5) and `ai.gridY` (1..4, y 5 = top row of the 5x5 field).
- Cell conversion, equal to `quick_formation.deployer.cell_for`: `col = gridX`,
  `row = 6 - gridY`. Checked against the screenshot (row sizes 2, 5, 4, 4 from
  bottom to top matched).
- `tid -> tatari_id` is the inverse of `quick_formation/data/tatari_to_tid.json`
  (70 species, plus the player's override file). Evolution id format of the
  server: `<tatari_id>-<evoTID>` and `g` appended for glitter
  (`water-13-2`, `water-13-2g`).

## Approaches considered

- **A. RAM only (chosen by the user).** Exact tiers and cells, no recognition
  errors. Cost: depends on the game's Lua layout and on root. Mitigated by
  strict checks and by showing the sprites of the read formation so the user can
  eyeball it before registering.
- B. Screen only (recognise the cards on the field, OCR the stage). No root, but
  recognition of evolved cards is known to fail; a wrong formation on a public
  server is the worst case. Rejected.
- C. RAM for the units, the existing OCR for the stage. Rejected: the stage is
  also exact in RAM, so OCR only adds an error source.

## Design

### Python: reading (`games/clash_of_critters/formation_ram.py`)

`read_ram_formation(shell, tatari_db, tatari_map) -> RamFormationResponse` with
a status and, on `ok`: `stage` ("30-10"), `stage_id`, `is_boss`, `level`, and
`units` as `{row, col, tatari_id, evolution_id, name, tier, glitter}` (the shape
of the server's formations, so the tab can reuse the formation grid and
sprites). Statuses: `ok`, `no_device`, `no_root`, `game_not_running`,
`not_on_preparation`, `empty_field`, `unmapped_unit` (a `tid` or evolution not
in the maps / the database; the response names it), `unsupported` (a path of the
list above is missing: game updated), `error`.

Rules: only `camp == 1` units; the evolution id must exist in `tatari_db`
(otherwise `unmapped_unit`, nothing guessed); two units of the same
`tatari_id` are reported as is (the server rejects them; see register). Read the
screen kind first and stop at `not_on_preparation`. The reader opens its own
`DeviceMemory` like the quick deployer and caches nothing between presses (a
press is rare; first-use decoding cost is accepted, measured ~20-30 s for the
whole `ed` table in the Zobo spike, so decode only the tables above and prefetch).

### Python: registering (`games/clash_of_critters/formation_register.py`)

`register_formation(stage, units, level, password, base_url)`: `POST /api/login`
`{password}` to get the `tata_session` cookie, then
`POST /api/stages/<stage>/formations` `{units: [{row, col, evolution_id}], level}`
with that cookie (the server fills the rest and sets `source: "manual"`). Result
statuses: `added`, `duplicate` (server answered `duplicate`), `no_password`
(setting empty, nothing sent), `wrong_password` (401 / 429 with its own text),
`rejected` (422/400 with the server's reason, for example duplicate
`tatari_id`), `unreachable`, `error`. Uses `urllib` like `tatari_api.py`, same
timeout and user agent, same base URL (`COC_API_URL` or the default). The
password is read from the settings inside the command, never from the request
body, and is never logged.

After `added`, call `TatariApi.forget_memo()` so the formations tab shows the new
formation at its next load.

### Settings

A new field `server_password: str` (default empty) on the Clash of Critters
`Settings` model (`settings.py`), with a Vietnamese label/description saying it is
the password to register formations. Stored in the profile TOML in plain text
(accepted: it is a hobby-server password, and the user asked for it in
settings). If the settings form can mask a field, mask it (builder to check).

### IPC and UI

- PyTauri commands in `__main__.py`, following `get_formation_view` /
  `quick_deploy_formation`: `read_ram_formation` (body `ProfileContext`) and
  `register_formation` (body `ProfileContext`, `stage`, `units`, `level`; the
  units are those the tab received). `src/client/*` edited by hand.
- A third tab "Đọc RAM" in `src/routes/formation-viewer/+page.svelte`:
  button "Đọc từ RAM" (disabled while reading, shows progress text), then the
  stage with a boss badge, the 5x5 `FormationGrid` with sprites and tiers,
  the level, and status messages (Vietnamese, i18n like the rest). Button
  "Đăng ký đội hình" is enabled only after an `ok` read and goes back to
  disabled when a new read starts or fails. Before sending, a confirmation line
  shows "Đăng ký đội hình cho stage 30-10?". Result messages per status above.
  A read does not touch the formation tab's state.
- The tab hides itself in dojo mode (the viewer's `mode == "dojo"`), because
  dojo is out of scope.

### Safety checks before sending

The tab only offers the button for the exact formation it displays (the units
are the ones returned by the read, resent unchanged). The Python command
validates again: 1..5 for row/col, no repeated cell, no repeated `tatari_id`,
non-empty, stage matches `^\d+-\d+$`; otherwise it answers `rejected` without
calling the server.

## Testing

- Pure functions (cell conversion, tid to tatari_id, evolution id with and
  without glitter, rejection of an unmapped unit) against a fake Lua reader.
- `register_formation` with a fake HTTP layer: login cookie sent on the POST,
  401, 429, 422 with reason, `duplicate`, timeout, empty password sends nothing,
  the password never appears in a log record.
- Settings model: the new field defaults to empty and survives load/save.
- No live test in CI; one manual acceptance on MuMu (read on stage 30-10, compare
  with the screen, register against a throwaway/own server).

## Left to the builder

- Exact decode order and prefetching to keep a press fast.
- Where the response model lives and the generated-type edits in `src/client`.
- Masking the password field if the schema form supports it.
- Wording of the Vietnamese texts.

## Answers added after the builder check

- **Boss flag:** `config.StageTable[stageID]` column 6 (`IsBossStage`, header
  index 5) read `True` for 30-10 and `False` for 30-9 / 30-11. Display only.
- **Staleness and partial boards:** the read is allowed only when
  `viewType == 'BattlePrepare'`, the stage label resolves in `StageTable`, and at
  least one `camp == 1` unit exists. The tab shows "N/`CanDeployNum`" (from
  `waveConfig.CanDeployNum`) and the sprites; a board with fewer units than the
  limit is allowed (the player may register a smaller formation) but is marked.
  Not yet measured: whether `unitList` follows units moved on the screen and
  whether `viewType` resets after leaving. The manual acceptance must check both
  (move a unit, read; leave the screen, read); if either fails, add a second
  check before the work is declared done.
- **Stage label:** a label that does not match `^\d+-\d+$`, or a stage id missing
  from `StageTable`, answers a new status `unsupported_stage` (nothing is sent).
  Only normal story stages are in scope.
- **Duplicates and wins:** a second press is harmless (`duplicate`). The tab does
  not check that the formation won; the confirmation line says it registers the
  formation shown, and the user is responsible for what they register.

- **Acceptance server (user's decision):** a local instance
  (`TATA_PASSWORD=... python server/server.py` in `tataformations`, port 8000),
  with `COC_API_URL=http://127.0.0.1:8000` for the app. The real server
  `coc.lta90.site` is not written to during development. No URL field in the
  settings: `COC_API_URL` already exists. The server has no delete/edit
  endpoint, so a mistaken registration on the real server is removed by hand.

## Calls I made (not agreed with the user)

- `level` sent to the server = the highest `level` among the read units (the
  field is an optional integer on the server and its meaning in existing data,
  570-619, looks like the unit level; not confirmed).
- Evolution tier = `evoTID` as is, glitter = `showShiny`. Checked only for
  consistency with the 15 live units (tiers 2-3, one glitter), not against the
  server's wiki for every species: the sprites in the tab let the user verify.
- Plain-text password in the profile TOML; reuse of the public API base URL.
- No automatic commit of this document.
