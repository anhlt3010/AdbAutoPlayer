# Tatabot Phase 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A small portable Rust + Tauri app (`tatabot/`) that runs Clash of Critters auto battle, quick deploy and rally with the same behaviour as the Python bot, for 3-4 profiles at once, with self-update.

**Architecture:** Cargo workspace in `tatabot/` (own `[workspace]`). Library crates for vision, OCR, adb/stream, settings, bot logic; one Tauri app crate reusing the Svelte UI through a thin adapter; one OS process per running profile. Behaviour is pinned by golden data recorded from the Python bot (`tatabot/golden/`).

**Tech Stack:** Rust 2021, `image` (PNG) + `rustfft` (template matching, pure Rust), `ort` + PP-OCR ONNX models, `openh264`, `serde` + `schemars` + `toml`, `ureq` (rustls), Tauri 2, Svelte (existing), `cargo test`.

**Spec:** `tatabot/docs/superpowers/specs/2026-12-02-coc-bot-rust-rewrite-design.md`. Python reference: `src-tauri/src-python/adb_auto_player/` and its `games/clash_of_critters/CLAUDE.md` (read it for every bot task).

## Global Constraints

- Windows 10/11 x64 only; no Python at runtime; portable zip, no NSIS, no admin rights.
- Template scores within 1e-4 of `cv2.matchTemplate` (`TM_CCOEFF_NORMED`); OCR text exact on golden crops; same decisions and deploy plans as the Python bot.
- TOML keys, names, defaults and ranges identical to `games/clash_of_critters/settings.py`; settings at `{config_dir}/{profile_index}/*.toml`.
- One OS process per running profile; 3-4 profiles at once; OCR models loaded lazily.
- `tatabot/` is self-contained and must not join the root Cargo workspace (add `exclude = ["tatabot"]`); root CI and pre-commit keep passing. `cargo fmt` and `cargo clippy -- -D warnings` clean in `tatabot/`.
- No comments in code, ever (owner rule, 2026-12-02): no `//`, `/* */`, `///`, `//!` in Rust and no `#` comments in Python (only a linter pragma such as `# noqa:` and a shebang); explanations go in docs or task reports. Reviewers treat any added comment as an Important finding. `tatabot/CLAUDE.md` states the same rule.
- No system-wide installs (no cmake, LLVM or OpenCV): everything builds with `cargo` and the MSVC Build Tools already on the machine. If Task 3's 1e-4 gate cannot be met in pure Rust, stop and ask the owner before installing an OpenCV toolchain.
- Never run commands that tap or patch the game on a device without the owner's approval; read-only checks (`adb devices`, `status`) are fine.
- Commit only after the owner agrees (repo rule); the Commit step prepares the message and waits.

## Review Focus

- Screenshot is BGRA or not 1080x1920 (MuMu at another resolution): scaled or rejected with an error, never a wrong tap (Task 6).
- Template larger than the screenshot or empty crop: `Err`, not a panic (Task 3).
- Device goes offline or the H264 stream stalls mid-task: stream falls back to `screencap -p`, task ends with an error, other profiles unaffected (Tasks 6, 14).
- Profile settings file with missing new keys, unknown keys or out-of-range values: missing keys take defaults, out-of-range is rejected with the field name (Task 4).
- Tatari API unreachable and no cache: "no formation" behaviour of `tatari_api.py`, no crash (Task 8).

---

### Task 1: Workspace scaffold and root isolation

**Files:**
- Create: `tatabot/Cargo.toml` (`[workspace]`, members below), `tatabot/rust-toolchain.toml`, `tatabot/README.md`, crates `tb-core`, `tb-vision`, `tb-ocr`, `tb-adb`, `tb-settings`, `tb-bot`, `tb-update`, `tb-app` (empty `lib.rs`, each with one smoke test)
- Modify: root `Cargo.toml` (add `exclude = ["tatabot"]`)

**Interfaces:**
- Produces: workspace layout used by every later task; crate names above.

- [ ] **Step 1:** Write smoke test `workspace_builds` in `tb-core/tests/smoke.rs` (asserts `env!("CARGO_PKG_NAME") == "tb-core"`); run `cargo test --manifest-path tatabot/Cargo.toml` from the repo root, expect FAIL (no workspace).
- [ ] **Step 2:** Create the workspace and crates; add the root `exclude`.
- [ ] **Step 3:** Run `cargo test --manifest-path tatabot/Cargo.toml` (PASS) and `cargo metadata --manifest-path Cargo.toml` at the root (still succeeds, does not list tatabot).
- [ ] **Step 4:** Commit `chore: tatabot workspace` (after owner OK).

### Task 2: Golden-data recorder (Python)

**Files:**
- Create: `tatabot/golden/record_templates.py`, `record_ocr.py`, `record_logic.py`, `manifest.toml`, `tatabot/golden/data/` (JSON + crops)
- Test: `tatabot/golden/test_golden_complete.py`

**Interfaces:**
- Produces: `golden/data/templates.json` (list of `{screenshot, template, mode, grayscale, threshold, found, x, y, confidence}`), `golden/data/ocr.json` (`{crop_png, text}`), `golden/data/logic.json` (named cases: `parse_stage`, `plan_for`, `plan_deployment`, `load_formations` inputs and outputs). Screenshots come from `src-tauri/src-python/tests/games/clash_of_critters/data/*.png` (copy used ones into `golden/data/screens/`).

- [ ] **Step 1:** Write `test_golden_complete.py::test_every_mode_has_cases` asserting each of `auto_battle`, `deploy`, `rally` has >= 5 template cases and `ocr.json` has stage ("15-50" style), win-rate and counter ("n/15") crops; run with `uv run pytest ../tatabot/golden` from `src-tauri/`, expect FAIL.
- [ ] **Step 2:** Implement the three recorders using the Python bot itself (`TemplateMatcher.find_template_match`, `RapidOCRBackend().extract_text` on the crop boxes of `battle_layout`, `parse_stage`, `plan_deployment`); crop boxes and templates come from the bot's constants, never retyped.
- [ ] **Step 3:** Run the recorders, then the test (PASS).
- [ ] **Step 4:** Commit `test: golden data from the python bot` (after owner OK).

### Task 3: Core types and template matching (`tb-core`, `tb-vision`)

**Files:**
- Create: `tb-core/src/{geometry,confidence,error}.rs`, `tb-vision/src/{image,template}.rs`
- Test: `tb-vision/tests/template_golden.rs`

**Interfaces:**
- Produces:
  - `Point { x: i32, y: i32 }`, `BoxRegion { top_left: Point, width: i32, height: i32 }`, `Confidence(f32)` (`from_percent("90%")`), `TbError` (`thiserror`).
  - `Image` (owned BGR8 buffer `{ width, height, data: Vec<u8> }`, no OpenCV): `Image::from_png(&[u8]) -> Result<Image>`, `crop(BoxRegion) -> Result<Image>`. Colour and morphology helpers (HSV, dilation, resize) are added to `tb-vision` by the task that first needs them.
  - `enum MatchMode { Best, TopLeft, TopRight, BottomLeft, BottomRight, LeftTop, LeftBottom, RightTop, RightBottom }`.
  - `find_template(base:&Image, tpl:&Image, mode:MatchMode, threshold:Confidence, grayscale:bool) -> Result<Option<MatchResult>>`; `find_all(base, tpl, threshold, grayscale, min_distance:i32) -> Result<Vec<MatchResult>>` (score-descending, suppress within `min_distance` px, default 10); `MatchResult { region: BoxRegion, confidence: Confidence }`.

- [ ] **Step 1:** Write tests: `golden_scores_within_1e4` (every `templates.json` case: same found/x/y, `|confidence - golden| < 1e-4`), `template_larger_than_base_is_err`, `bgra_and_bgr_channels_are_normalised`, `find_all_suppresses_close_matches`; run, expect FAIL.
- [ ] **Step 2:** Implement in `template.rs` in pure Rust: `TM_CCOEFF_NORMED` through FFT cross-correlation (`rustfft`, f32, with an integral-image path for small templates if faster), same numerical definition as OpenCV; validate sizes first (`Err` when the template exceeds the base in any dimension); drop alpha when channel counts differ; mode ordering as `template_matcher.py` (`TopLeft` = min by `(y, x)`, `RightBottom` = min by `(-x, -y)`, etc.).
- [ ] **Step 3:** Run `cargo test -p tb-vision` (PASS).
- [ ] **Step 4:** Commit `feat: template matching with golden parity` (after owner OK).

### Task 4: Settings and schema (`tb-settings`)

**Files:**
- Create: `tb-settings/src/{lib,clash_of_critters,adb,profile}.rs`, `tb-settings/defaults/ClashOfCritters.toml` (copy of `src-tauri/settings/ClashOfCritters.toml`), `ADB.toml`, `App.toml`
- Test: `tb-settings/tests/settings.rs`

**Interfaces:**
- Produces: `CocSettings { auto_battle: AutoBattle, artifact_adventure: ArtifactAdventure, fishing_contest: FishingContest, rally: Rally }` with `Deserialize`/`Serialize`/`JsonSchema`; `AdbSettings` (keys used by Phase 1, including `device.streaming`); `ProfileStore::new(config_dir)`: `load(profile:u32) -> Result<ProfileSettings>`, `save(profile, &ProfileSettings)`, `schema() -> serde_json::Value`.

- [ ] **Step 1:** Write tests: `defaults_match_python` (`auto_battle`: poll 2, startup_wait 30, idle_limit 300, max_formation_attempts 3, keep_formation_after_win false, tray_settle_poll 0.5, card_teaching_wait 180; `rally`: poll 2, rejoin_cooldown 60, screen_timeout 15, idle_limit 300, max_scroll_steps 8; `artifact_adventure`: min_win_rate 10, limited_advance_count 100; `fishing_contest.tap_lead_seconds` 0.2), `missing_keys_take_defaults`, `out_of_range_is_rejected_with_field_name` (`rally.poll_seconds = 61`, `auto_battle.poll_interval_seconds = 0`), `schema_carries_min_max_and_titles`, `profiles_are_isolated_on_disk`; run, expect FAIL.
- [ ] **Step 2:** Implement with range checks equal to `settings.py` (`PollIntervalSeconds` 1-60, `IdleLimitSeconds` 30-900, `ScreenTimeoutSeconds` 5-120, ...); titles and descriptions copied from the Python models.
- [ ] **Step 3:** Run `cargo test -p tb-settings` (PASS).
- [ ] **Step 4:** Commit `feat: settings with schema` (after owner OK).

### Task 5: OCR spike and gate (`tb-ocr`) — milestone 0

**Files:**
- Create: `tb-ocr/src/{lib,det,rec,cls}.rs`, `tb-ocr/models/` (copy `PP-OCRv6_det_small.onnx`, `PP-OCRv6_rec_small.onnx`, `ch_ppocr_mobile_v2.0_cls_mobile.onnx` plus the recognition charset from the Python venv `rapidocr/models/`), `tb-ocr/tests/ocr_golden.rs`

**Interfaces:**
- Produces: `OcrEngine::new(models_dir:&Path) -> Result<OcrEngine>` (lazy session creation); `extract_text(&self, &Image) -> Result<String>` (text lines joined with `" "`, trimmed, `""` when nothing found, like `RapidOCRBackend.extract_text`); `recognize_line(&self, &Image) -> Result<String>`.

- [ ] **Step 1:** Write `ocr_golden.rs::every_crop_matches_exactly` over `ocr.json` and `engine_loads_lazily` (no session before the first call); run, expect FAIL.
- [ ] **Step 2:** Port rapidocr's default pipeline (detection resize and DB post-processing, angle classifier, CTC decode) reading the rapidocr config shipped in the venv for exact parameters.
- [ ] **Step 3:** Run `cargo test -p tb-ocr --release`. **Gate:** all golden crops exact. On failure stop and report to the owner (spec: OCR falls back to a Python sidecar).
- [ ] **Step 4:** Commit `feat: ocr engine` (after owner OK).

### Task 6: ADB client, screenshots and H264 stream (`tb-adb`)

**Files:**
- Create: `tb-adb/src/{client,device,screencap,input,stream}.rs`, `tb-adb/bin/` (adb.exe + AdbWinApi.dll + AdbWinUsbApi.dll from `src-tauri/src-python/adb_auto_player/binaries/`, without `tesseract`)
- Test: `tb-adb/tests/{wire,stream}.rs` (fake adb server on a local TCP port)

**Interfaces:**
- Produces: `AdbClient::connect(addr)`, `devices() -> Vec<DeviceInfo>`; `Device::shell(cmd) -> Result<Vec<u8>>`, `screencap(display_id: Option<u32>) -> Result<Image>` (`screencap -p` or `screencap -p -d <id>`), `tap(Point)`, `swipe(Point, Point, Duration)`, `key(u32)`, `su(cmd)`; `DeviceStream::start(&Device) -> Result<DeviceStream>`, `latest_frame() -> Option<Frame { image: Image, received: Instant }>`, `stop()`; `Screen::capture()` uses the stream when `device.streaming` is on and falls back to screencap on `StreamingNotSupported` or a stall longer than 5 s, logging the fallback once. Resolution check: a capture that is not 1080x1920 is scaled when the aspect ratio matches, otherwise `Err(TbError::Resolution)`. The struct is named `AdbScreen` (not `Screen`; Task 7 owns `trait Screen` in `tb-bot`, and `impl Screen for AdbScreen` lives there because `tb-adb` must not depend on `tb-bot`); its `capture`, `tap`, `swipe`, `key` methods wrap the above.

- [ ] **Step 1:** Write tests: `screencap_with_display_id_sends_dash_d`, `tap_swipe_key_wire_commands`, `offline_device_is_err_not_panic`, `stream_decodes_encoded_frames` (encode a known image with the `openh264` encoder, feed it through the fake server, PSNR > 35 dB), `stalled_stream_falls_back_to_screencap`, `bgra_capture_is_converted_to_bgr`, `wrong_aspect_ratio_is_err`; run, expect FAIL.
- [ ] **Step 2:** Implement the adb wire protocol directly (host:transport, shell, exec-out), start the bundled `adb.exe` server when none answers; port stream setup from `device/adb/device_stream.py` (same screenrecord arguments), software H264 only.
- [ ] **Step 3:** Run `cargo test -p tb-adb` (PASS).
- [ ] **Step 4:** Commit `feat: adb client and h264 stream` (after owner OK).

### Task 7: Game session helpers (`tb-bot`)

**Files:**
- Create: `tb-bot/src/session.rs`, `tb-bot/src/templates.rs`, `tb-bot/templates/` (copy of `games/clash_of_critters/templates/`)
- Test: `tb-bot/tests/session.rs` (fake `Screen` trait object)

**Interfaces:**
- Consumes: `Screen`, `Device`, `find_template`, `OcrEngine`.
- Produces: `trait Screen { fn capture(&mut self) -> Result<Image>; fn tap(&mut self, Point) -> Result<()>; fn swipe(...); fn key(...); }`; `Session { screen: Box<dyn Screen>, ocr: OcrHandle, settings: ProfileSettings, cancel: CancelToken }` with `find_any(&mut self, names:&[&str]) -> Result<Option<(String, MatchResult)>>`, `wait_for(name, timeout) -> Result<MatchResult>` (`TbError::Timeout` message like `GameTimeoutError`), `tap_template(name)`, `sleep_cancellable(Duration)`; `Templates::load(dir)` fails with the file name when a PNG is missing. Also owned here: `OcrHandle` (clonable lazy wrapper that calls `OcrEngine::new` on first use); `enum TaskEvent { OpenCardTeaching { viewer_mode: String } }` and `EventSink` (a field `events: EventSink` of `Session`; Task 14 maps events to the protocol); `open_eyes(&mut self, device_streaming: bool)` (starts the stream when allowed by `device.streaming`, checks the capture resolution) and `ensure_game_running(&mut self)` (package `com.farlightgames.pgame.gp.vn`; waits `auto_battle.startup_wait_seconds` after a start), ported from `game/_lifecycle_mixin.py` and `_screenshot_mixin.py`; `impl Screen for AdbScreen`; `tap_common_buttons(&mut self) -> Result<bool>` for `open_all_button`, `ok_button`, `more_group_button` (as `_tap_common_button`, used by Tasks 12 and 13).

- [ ] **Step 1:** Write tests: `wait_for_times_out_with_template_name`, `cancel_token_stops_sleep_within_100ms`, `missing_template_names_the_file`; run, expect FAIL.
- [ ] **Step 2:** Implement against the `Screen` trait only (no adb in this crate's tests).
- [ ] **Step 3:** Run `cargo test -p tb-bot session` (PASS).
- [ ] **Step 4:** Commit `feat: bot session helpers` (after owner OK).

### Task 8: Tatari API and formations (`tb-bot`)

**Files:**
- Create: `tb-bot/src/{tatari_api,tatari_db,formation,deployment_plan}.rs`, `tb-bot/data/tatari_to_tid.json` (copy from `quick_formation/data/`)
- Test: `tb-bot/tests/{tatari_api,formation}.rs` (mock HTTP server via `tiny_http`)

**Interfaces:**
- Produces: `TatariApi::new(base_url, cache_dir)` (base `https://coc.lta90.site`, env `COC_API_URL` overrides, cache `<config>/clash_of_critters_api/`, `MEMO_SECONDS = 30`), `get_json(path, refresh:bool) -> Result<Option<Value>>` (sends `If-None-Match`, 304 keeps cache, 200 replaces and stores `<file>.json.etag`, 404 -> `None`, network error -> cached copy if any else `Err`), `forget_memo()`; `StageId::parse("15-50")` (as `formation.parse_stage` in the golden data: `None` for an en dash or minus sign; digits must not touch other digits or letters; the typed-stage input of the viewer normalises en dashes before calling it, see Task 11); `load_formations(&dyn FormationSource, StageId) -> Vec<Formation>` (skips malformed, follows `shared_with` only when `formations` is empty); `plan_deployment(...)` as `deployment_plan.py`.

- [ ] **Step 1:** Write tests: `etag_304_keeps_cache`, `200_replaces_cache_and_etag`, `404_means_no_formation`, `unreachable_with_cache_uses_cache`, `unreachable_without_cache_is_no_formation_not_panic`, `stage_parse_matches_golden_cases` (en dash gives `None`, glued digits rejected), `shared_with_followed_only_when_formations_empty`, `plan_deployment_matches_golden` (`logic.json`); run, expect FAIL.
- [ ] **Step 2:** Implement; error behaviour copied from `tatari_api.py`.
- [ ] **Step 3:** Run `cargo test -p tb-bot --test tatari_api --test formation` (PASS).
- [ ] **Step 4:** Commit `feat: tatari api and formation loading` (after owner OK).

### Task 9: Card recognition and card store (`tb-bot`)

**Files:**
- Create: `tb-bot/src/{card_recognition,card_teaching,battle_layout}.rs`
- Test: `tb-bot/tests/cards.rs`

**Interfaces:**
- Produces: layout constants (`BATTLE_LAYOUT`, `DOJO_LAYOUT` boxes, `STAGE_LABEL_BOX`, clear button (1000, 880), counter box) copied from `battle_layout.py`; `CardTemplateStore::new(dir)` (PNGs in `<config>/clash_of_critters_cards/<element>/<evolution_id>.png`; re-reads an element folder when names or mtimes changed); `CardRecognizer::recognize(&Image, element: Option<Element>) -> Recognition`; unknown cards saved once to `<config>/clash_of_critters_unrecognized/` (a crop matching a saved one at 0.8 is not saved again); `find_card_lefts(&Image) -> Vec<i32>`; `plan_drag(...)` steep drags (|dx| <= 0.5 |dy|).

- [ ] **Step 1:** Write tests: `layout_constants_equal_python` (compare with `logic.json`), `recognition_matches_golden_cards`, `unknown_card_saved_once`, `store_rereads_changed_folder`, `drag_is_steep_for_every_cell_pair`; run, expect FAIL.
- [ ] **Step 2:** Port the three modules; element-from-icon colour rules from `card_recognition.py`.
- [ ] **Step 3:** Run `cargo test -p tb-bot --test cards` (PASS).
- [ ] **Step 4:** Commit `feat: card recognition` (after owner OK).

### Task 10: Quick deploy (`tb-bot::quick_formation`)

**Files:**
- Create: `tb-bot/src/quick_formation/{luabc,luastate,memory,patcher,deployer,gameinfo,mapping,mod}.rs`
- Test: `tb-bot/tests/quick_formation.rs` (fixtures the Python tests under `src-tauri/src-python/tests/games/clash_of_critters/` already use; if none, capture with the read-only `python -m quick_formation status` after owner approval)

**Interfaces:**
- Consumes: `Device::su`, `Device::shell`, `tatari_to_tid.json`.
- Produces: `QuickDeployer::new(&Device)`, `deploy(&[Unit], layout: Layout) -> Result<QuickDeployOutcome>`; `VERIFIED_VERSIONS = ["0.51.1", "0.52.1"]`; `Err(UnsupportedBuild)` writes nothing and is not retried until the game restarts; `QuickDeployError` makes `Deploy` fall back to drag and drop; game version = newest `CombineLpakCatalog.afkarena_v<ver>.<build>.bin` in `/data/data/<pkg>/files`, else APK `versionName` (package `com.farlightgames.pgame.gp.vn`).

- [ ] **Step 1:** Write tests: `parses_saved_bytecode_like_python`, `finds_autolineup_by_name_through_parent_classes`, `patch_bytes_equal_python_patch` (same input, same output bytes), `unsupported_build_writes_nothing`, `no_su_logs_how_to_get_root`; run, expect FAIL.
- [ ] **Step 2:** Port module by module, keeping function names; unit tests use the fixtures only, no live device.
- [ ] **Step 3:** Run `cargo test -p tb-bot --test quick_formation` (PASS).
- [ ] **Step 4:** Commit `feat: quick deploy` (after owner OK).

### Task 11: Deploy mixin (`tb-bot::deploy`)

**Files:**
- Create: `tb-bot/src/deploy.rs`, `tb-bot/src/formation_view.rs`
- Test: `tb-bot/tests/deploy.rs` (scripted fake `Screen`)

**Interfaces:**
- Produces: `Deployer::deploy_formation(&mut Session, &Formation) -> Result<DeployResult { count, needed, blocked }>`: clear the field, per element filter + scan the tray, steep drags, every drag checked against the "Đã triển khai: n/15" counter (OCR, regex on `x/y`) and repeated once; `_FILL_ATTEMPTS = 5` fill rounds without clearing; unrecognized cards block the formation: wait up to `auto_battle.card_teaching_wait_seconds` polling the crops folder every second, emitting `TaskEvent::OpenCardTeaching`; `read_stage(&Image) -> Option<StageId>` from `STAGE_LABEL_BOX`; `parse_typed_stage(&str) -> Option<StageId>` for the viewer's typed stage (en dashes normalised to `-` first, as `formation_view.py` does); the counter is the first `(\d+)\s*/\s*\d+` match in the OCR text (the OCR text carries extra words, e.g. "hai: 1 15/15").

- [ ] **Step 1:** Write tests: `drag_checked_against_counter_and_repeated_once`, `fill_rounds_stop_at_five`, `blocked_when_cards_wait_after_timeout`, `read_stage_from_golden_crop`, `counter_regex_reads_n_of_15`; run, expect FAIL.
- [ ] **Step 2:** Port `deploy.py`, `formation_deploy.py`, `formation_view.py` (stage read, tray element vote needs >= 2 agreeing cards).
- [ ] **Step 3:** Run `cargo test -p tb-bot --test deploy` (PASS).
- [ ] **Step 4:** Commit `feat: deploy` (after owner OK).

### Task 12: Auto battle loop (`tb-bot::auto_battle`)

**Files:**
- Create: `tb-bot/src/auto_battle.rs`
- Test: `tb-bot/tests/auto_battle.rs` (scripted screens from golden screenshots)

**Interfaces:**
- Consumes: `Session`, `Deployer`, `QuickDeployer`, `load_formations`.
- Produces: `run_auto_battle(&mut Session) -> Result<()>`; `plan_for(stage: StageId, formations: &[Formation]) -> Vec<Step>` where `Step = QuickDeploy | Formation(usize)`: normal stage `[QuickDeploy, F1, F2, ...]`, boss stage (stage number divisible by 10) `[F1, F2, ...]`, no formations `[QuickDeploy]`; a retry of the same step never deploys again (formation steps redeploy only when the counter reads 0); `max_formation_attempts` fights per step; a win clears the plan; unreadable stage -> Quick Deploy outside the plan, stop after more than `max_formation_attempts` lost visits; `keep_formation_after_win` as in `auto_battle.py`; stops after `idle_limit_seconds / poll_interval_seconds` identical known screens; pinball reward screen closed only with gem icon AND bottom X.

- [ ] **Step 1:** Write tests: `plan_for_normal_boss_and_empty`, `retry_does_not_deploy_again`, `plan_advances_after_max_attempts`, `win_clears_plan`, `unreadable_stage_stops_after_lost_visits`, `pinball_x_alone_is_never_tapped`, `idle_limit_stops_loop`; run, expect FAIL.
- [ ] **Step 2:** Port `auto_battle.py`; the step function is pure over `(screen state, plan state)` so it can be tested without time.
- [ ] **Step 3:** Run `cargo test -p tb-bot --test auto_battle` (PASS).
- [ ] **Step 4:** Commit `feat: auto battle` (after owner OK).

### Task 13: Rally (`tb-bot::rally`)

**Files:**
- Create: `tb-bot/src/rally.rs`
- Test: `tb-bot/tests/rally.rs` (golden `rally-1..11.png` scripts)

**Interfaces:**
- Produces: `run_auto_rally(&mut Session) -> Result<()>`; `find_card_titles(&Image) -> Vec<BoxRegion>` by colour (hue 85-100, saturation >= 170, value >= 230, blobs 140-200 x 80-120 px after a 25 px dilation, inside y 110-1780); `CardStatus { Full, Joined, Waiting, Open }`; `pick_candidate(&[RallyCard], skip) -> Option<RallyCard>` (topmost not full or joined, tap 35 px below the title); `RejoinGate` (megaphone shown AND `rejoin_cooldown_seconds` after the end of the previous visit); `confirm_button_shown(&Image) -> bool` (lime box y 1545-1655, x 340-740, >= 0.4 lime) with `RALLY_CONFIRM_THRESHOLD` 0.6 and point (540, 1600); constants `HUNT_TAB_POINT` (540, 1820), X (540, 1845), `_MAP_LOOK_SECONDS` 4, at most 3 cards per visit, 8 list presses, `_MAX_STARTUP_CLEARS` 12, `_STARTUP_MISSES` 2. Also owned here (rally imports them): `open_pinball_screen(&mut Session)` (stay on the pinball screen, tap the "Pinball" tab from camp; templates `pinball_tab`, `camp_tab`) and `more_group_reveal_shown(&Image) -> bool` ported from `badge_dojo.py` (only the helpers `rally.py` imports; the dojo mode itself is Phase 2).

- [ ] **Step 1:** Write tests: `titles_found_on_rally_1_to_11` (counts from `logic.json`), `confirm_found_with_confetti_rally_10`, `pick_candidate_skips_full_joined_and_tapped`, `rejoin_gate_waits_cooldown_after_visit_end`, `x_never_tapped_before_map_seen`, `list_screen_stops_at_8_presses`, `tap_is_safe_drops_hud_cards`; run, expect FAIL.
- [ ] **Step 2:** Port `rally.py`.
- [ ] **Step 3:** Run `cargo test -p tb-bot --test rally` (PASS).
- [ ] **Step 4:** Commit `feat: auto rally` (after owner OK).

### Task 14: Task runner, one process per profile (`tb-app`)

**Files:**
- Create: `tb-app/src/{runner,worker,protocol}.rs`
- Test: `tb-app/tests/runner.rs`

**Interfaces:**
- Produces: `tatabot --worker --profile <n> --task <name>` child process; JSON-lines protocol on stdout (`{"type":"log","level","message","extra"}`, `{"type":"completed","ok":bool}`); `Runner::start(profile, task)`, `stop(profile)` (kills the process tree within 2 s), `stop_all()`; a worker that dies with an access violation is restarted at most 2 times (as `_MAX_CRASH_RETRIES`); tasks `auto_battle`, `auto_rally`; two workers on different profiles never share files except the read-only template and model folders.

- [ ] **Step 1:** Write tests: `log_lines_roundtrip`, `stop_kills_worker_fast`, `crash_retried_twice_then_reported`, `four_profiles_run_concurrently_with_separate_settings`; run, expect FAIL.
- [ ] **Step 2:** Implement with `std::process::Command` and a reader thread per worker.
- [ ] **Step 3:** Run `cargo test -p tb-app --test runner` (PASS).
- [ ] **Step 4:** Commit `feat: process-per-profile runner` (after owner OK).

### Task 15: Tauri shell and UI adapter (`tb-app`, `tatabot/ui/`)

**Files:**
- Create: `tatabot/ui/` (copy of `src/` Svelte app, trimmed to CoC: remove other games, ADB scanner pages not needed), `tb-app/src/{main,commands}.rs`, `tb-app/tauri.conf.json`, `ui/src/lib/adapter.ts`
- Test: `tb-app/tests/commands.rs`, `ui` `pnpm check`

**Interfaces:**
- Produces: Tauri commands `start_task(profile, task)`, `stop_task(profile)`, `get_settings(profile)`, `save_settings(profile, settings)`, `get_schema()`, `get_formation_view(...)`, `quick_deploy_formation(...)`, `get_unrecognized_cards()`, `teach_card(...)`; events `log-message`, `task-completed`, `all-tasks-completed`, `formation-viewer:open-cards`, `formation-viewer:show-cards` with today's payload shapes; `adapter.ts` is the only file that calls Tauri (replaces the generated pytauri client in `src/client/`); second window `formation-viewer`; tray with the CoC name; app identifier `com.anhlt3010.Tatabot` (coexists with `com.anhlt3010.CocAutoPlayer`).

- [ ] **Step 1:** Write tests: `save_settings_rejects_out_of_range_with_field_name`, `get_schema_matches_tb_settings`, `start_task_unknown_task_is_error`; run, expect FAIL.
- [ ] **Step 2:** Implement commands over `Runner` and `ProfileStore`; port the UI by deleting what CoC does not use and routing every client call through `adapter.ts`.
- [ ] **Step 3:** Run `cargo test -p tb-app --test commands` (PASS) and `pnpm check` in `tatabot/ui` (0 errors).
- [ ] **Step 4:** Commit `feat: tauri shell and ui` (after owner OK).

### Task 16: Settings import from the old app (`tb-settings`)

**Files:**
- Create: `tb-settings/src/import_old.rs`
- Test: `tb-settings/tests/import_old.rs`

**Interfaces:**
- Produces: `import_from_old(old_dir: &Path, new_dir: &Path) -> Result<ImportReport>` copying `{n}/ClashOfCritters.toml`, `ADB.toml`, `App.toml` for each profile folder, never overwriting an existing new file; old dir default `%APPDATA%\com.anhlt3010.CocAutoPlayer`; runs once at first start and records a marker file.

- [ ] **Step 1:** Write tests: `copies_all_profiles`, `never_overwrites_new_files`, `old_file_with_unknown_keys_still_loads`, `missing_old_dir_is_ok`; run, expect FAIL.
- [ ] **Step 2:** Implement.
- [ ] **Step 3:** Run `cargo test -p tb-settings --test import_old` (PASS).
- [ ] **Step 4:** Commit `feat: import settings from the old app` (after owner OK).

### Task 17: Layered updater and bridge release (`tb-update`)

**Files:**
- Create: `tb-update/src/{manifest,download,apply}.rs`, `scripts/make_release.py` under `tatabot/`
- Test: `tb-update/tests/update.rs` (local HTTP server)

**Interfaces:**
- Produces: `Manifest { version, layers: [{ name: "app"|"resources"|"runtime", url, sha256, size }], notes }` signed (ed25519, public key embedded; the private key never enters the repo); `check(&Manifest, installed: &Versions) -> Vec<Layer>`; `apply(layers, install_dir)` downloads to a staging folder, verifies sha256 and signature, swaps files on next start (self-replace through a small helper exe), keeps the previous version for rollback; no admin rights. Bridge release: `make_release.py --bridge` builds the one NSIS-format installer and `latest.json` that the current `CocAutoPlayer` Tauri updater accepts (signed with the owner's existing key from `release-keys/coc.env`, never printed), installing Tatabot beside the old files.

- [ ] **Step 1:** Write tests: `only_changed_layers_are_downloaded`, `bad_sha256_is_rejected_and_nothing_swapped`, `bad_signature_is_rejected`, `interrupted_download_resumes_or_restarts_cleanly`, `rollback_restores_previous_version`; run, expect FAIL.
- [ ] **Step 2:** Implement; bridge script reuses the signing flow of `scripts/build_coc_setup.py` (read it, do not copy keys).
- [ ] **Step 3:** Run `cargo test -p tb-update` (PASS).
- [ ] **Step 4:** Commit `feat: layered updater` (after owner OK).

### Task 18: Portable packaging, size and latency benchmark

**Files:**
- Create: `tatabot/scripts/{package_portable.py,bench_latency.rs}`, `tatabot/docs/benchmarks.md`

**Interfaces:**
- Produces: `Tatabot_<version>_portable.zip` (exe, `models/`, `templates/`, `adb/`, resources); `bench_latency` measures capture-to-decision time (screenshot -> template match -> OCR) on golden screens and compares with Python timings it records itself (`TemplateMatcher.find_template_match` and `RapidOCRBackend.extract_text` on the golden screens/crops, run on an otherwise idle machine; Task 2 recorded no timings). Task 3 measured 34-200 ms per full 1080x1920 template match in Rust under CPU load (f64 tiled FFT), so the matcher is the expected hot spot if the gate fails.

- [ ] **Step 1:** Write `tests/package_layout.py::test_zip_has_required_files_and_no_python` (no `python*.dll`, no `*.pyc`, `models/` has the 3 onnx files, `templates/` count equals the source folder); run, expect FAIL.
- [ ] **Step 2:** Implement packaging and the benchmark; record real sizes (zip, extracted) and timings in `benchmarks.md` next to the spec estimate (25-35 MB zipped, 50-60 MB on disk).
- [ ] **Step 3:** Run the test (PASS) and the benchmark; **gate:** Rust per-step time <= Python's on every golden screen, otherwise report.
- [ ] **Step 4:** Commit `feat: portable package and benchmark` (after owner OK).

### Task 19: Live acceptance (owner)

**Files:**
- Create: `tatabot/docs/acceptance-phase1.md`

**Interfaces:**
- Produces: checklist the owner signs off, per mode.

- [ ] **Step 1:** Write the checklist: each of auto battle (normal stage, boss stage, loss then retry, unreadable stage), quick deploy (verified version, unsupported build message, no-root message), rally (map, list screen, confirm popup) on a real MuMu with 3-4 profiles at once, plus an update from the bridge release and a settings import.
- [ ] **Step 2:** Run it with the owner (anything that taps or patches the game only with their go-ahead); record the result per line.
- [ ] **Step 3:** Phase 1 is done only when every line passes; failures become new tasks.
- [ ] **Step 4:** Commit `docs: phase 1 acceptance` (after owner OK).
