# Tatabot (CoC bot, Rust rewrite) — Design

Date: 2026-12-02. Status: draft, awaiting approval.

Location (owner's decision, to make migration easy): Tatabot lives **inside the current repo** `AdbAutoPlayer`, in the top-level folder `tatabot/` (branch `game/coc-vn`), not in a separate repo. The Python bot next to it is the behavioural reference for golden tests and stays untouched until Tatabot replaces it. `tatabot/` is self-contained (own Cargo workspace, own `docs/`), so it can be lifted into its own repo later with its history by `git subtree split`.

## Intent and why

The owner wants a separate, minimal source tree for the Clash of Critters (CoC) bot, rewritten from the current AdbAutoPlayer fork. Reasons, in the owner's words: the source and the build must be as small as possible, keep only the bot and auto-update, performance equal or better, technology may change, several profiles for several emulators must still work, and the window UI stays (used to edit settings and pick which mode to run).

Measured today (installed build): 592 MB on disk (Python `Lib` 407 MB, `binaries` 90 MB, `games` 41 MB, Tauri exe 22 MB); setup about 160 MB. The CoC-specific Python is about 7,200 lines plus 2.4 MB of templates. Most of the weight is the generic engine and its libraries (opencv, onnxruntime, rapidocr, av, pytesseract, pillow, numpy, pytauri, other games).

Overriding requirement: **behaviour must stay the same as the old bot**, working as well as before. Size and speed are secondary to that.

## Goals

- One small portable Windows app: Rust core, Tauri window with the existing Svelte UI (system WebView2, no bundled browser).
- Same behaviour as the Python bot for the modes in scope, same template thresholds, same OCR results.
- Multiple profiles, each with its own settings folder and its own device, running at the same time (one worker per profile).
- Self-update that downloads only what changed.
- Estimated size (not yet measured): exe 20-30 MB (static OpenCV), onnxruntime about 12 MB, OCR models about 15 MB, openh264 about 1 MB; about 50-60 MB on disk, about 25-35 MB zipped.

## Non-goals

- No other games (AFK Journey, Blue Protocol, Guitar Girl are dropped).
- No Tesseract, Qwen2-VL OCR backends, no pytauri, no Python at runtime.
- No new features. Behaviour changes are bugs.
- No installer (NSIS). Portable only.

## Anti-goals (failure even if it "works")

- Template scores that differ from `cv2.matchTemplate`, which would silently change every tuned threshold.
- OCR that reads stage numbers, win rate or counters differently from rapidocr.
- Slower reaction than the Python bot (fishing polls the button colour every 0.2 s and needs fast frames).
- Losing settings of existing profiles or breaking multi-profile isolation.

## Constraints

- Windows 10/11 x64 is the only target. Emulators reached through adb (MuMuPlayer multi-display must keep working: screencap targets the right display id).
- Quick deploy needs root on the adb shell (`su`) and works by reading game memory and patching Lua bytecode. It must be ported faithfully (`quick_formation/*`: `luabc`, `luastate`, `memory`, `patcher`, `deployer`, `gameinfo`, `mapping`, data `tatari_to_tid.json`).
- Settings UI is generated from JSON Schema produced by Pydantic models today; the Rust side must produce an equivalent schema (`serde` + `schemars`) so the Svelte forms keep working.
- Repo rules of the current repo (ruff, CLAUDE.md, pre-commit Python hooks) do not apply to `tatabot/`; it follows `cargo fmt` and `clippy`. The root `Cargo.toml` is a workspace for `src-tauri`; `tatabot/` must not join it (own `[workspace]`, listed in the root `exclude`), and the root CI/pre-commit must not break because of it.
- Shared root files stay as they are: `tatabot/` carries its own `README`, and the root `LICENSE` (MIT) covers it.

## Approaches considered

1. **A. Slim the current stack (Tauri + pytauri + Python).** Lowest risk, drop other games and unused libs. About 150-200 MB; Python embed stays. Rejected: not small enough.
2. **B. Full rewrite in Rust, keep Svelte UI.** Smallest result, highest risk (rewrite of logic, no regression tests today). **Chosen by the owner.**
3. **C. Hybrid: Tauri shell plus slim Python sidecar over stdio.** About 40-70 MB zipped, same speed as today, low risk. Not chosen; remains the fallback if a part of B proves too costly.

Sub-decisions inside B (builder's calls, marked as such):

- OCR: onnxruntime (`ort`) with the same PP-OCR models rapidocr uses, CPU. Alternative of replacing OCR with digit template matching was offered and **declined** by the owner.
- H264: `openh264` software decoding first (the Python code already falls back to software `h264`); Media Foundation hardware decoding later only if measurements justify it.
- Template matching: OpenCV statically linked with only `core`, `imgproc`, `imgcodecs`, for identical scores.
- Repo: same repository, folder `tatabot/` (owner's decision, easier migration). A new repository was considered first and dropped.

## Scope by phase

**Phase 1 (owner uses these most):** auto battle, quick deploy, rally, plus everything they share:

- adb client (screencap, input tap/swipe/keyevent, multi-display), device discovery, per-profile device settings
- screenshot path including H264 stream with fallback to `screencap -p`
- template loading and matching (confidence scoring like `template_matcher.py`)
- OCR (stage like "15-50", win rate, "x/y" counter) — used by auto battle, deploy, formation
- card recognition, battle layout, deployment plan, formation view/deploy/page, tatari API/db, card teaching (as required by these modes)
- settings: TOML per profile at `{config_dir}/{profile_index}/*.toml`, defaults seeded from templates, schema for the UI
- task runner: each task in its own OS process or thread per profile, log streaming to the UI, stop button
- UI: reuse the Svelte app, trimmed to CoC; profile switcher kept
- portable packaging and auto-update

**Phase 2:** fishing contest (needs the stream at full speed: `BobberClock`, `TensionBarStats`, `fishing_button_state`), badge dojo, pinball, zobo hunt, artifact adventure, remaining commands in `main.py`.

## Behaviour parity plan

- Before porting, record golden data from the Python bot: screenshots, crops and expected results (template match score/position, OCR text, decisions such as which card is picked, deployment plans).
- Each ported module has tests that load the golden data and compare with a tolerance (scores to a small epsilon, OCR text exact).
- Quick deploy: unit-test the Lua bytecode parser/patcher on saved bytecode; live test only with the owner approving anything that taps or patches the game.

## Calls made after the builder check (author's calls, not the owner's)

- **Acceptance bar:** Phase 1 is done when (a) golden tests pass (template score within 1e-4 of `cv2.matchTemplate`, OCR text exact, same decisions/deploy plans) on a set of recorded screenshots covering each of the three modes, and (b) the owner runs each mode live on a real emulator and accepts it. Until (b), releases go out as a beta/pre-release channel.
- **OCR first:** milestone 0 is an OCR spike (`ort` + PP-OCR models vs rapidocr on the recorded crops). Go/no-go gate: exact text match on all golden crops (stage ids, win rates, counters). If it fails, OCR alone falls back to a small Python sidecar (Approach C for that part only) and the owner is told before continuing.
- **Phase 1 cut-line:** whatever auto battle, quick deploy and rally import (deploy, formation view/deploy/page, card recognition, battle layout, deployment plan, tatari API/db). Card teaching ships only if one of those imports it. Other `main.py` commands are Phase 2.
- **Tatari API:** plain HTTPS GET to `https://coc.lta90.site` with ETag caching, no credentials. Needs a small HTTP client (rustls). Behaviour on network errors must match `tatari_api.py`.
- **Settings:** TOML keys, names, defaults and validation ranges stay identical to the current Pydantic models, so existing profile files load unchanged. First run may import from `%APPDATA%\com.anhlt3010.CocAutoPlayer`. The new app uses its own identifier so it can coexist with the old install.
- **UI contract:** the Svelte code may be edited. Replace the pytauri calls with plain Tauri commands/events through a thin adapter; keep the rest verbatim. Log, task-completed and stop events keep today's shapes.
- **Plan scope:** the plan covers Phase 1 only. The frame pipeline is still built as a shared "latest frame" buffer so fishing can use it in Phase 2 without redesign; a benchmark milestone measures capture-to-decision latency against the Python bot.
- **Licence/provenance:** the root MIT `LICENSE` and the attribution to the upstream authors stay as they are. Templates are screenshots of the game; OCR model licences are checked when they are bundled. History is kept (same repo).
- **Isolation:** one OS process per running profile (a crash in OpenCV/ort must not take other profiles down); ort sessions are not shared across processes.

## Owner's answers (design approved 2026-12-02)

- Typical load is **3-4 profiles at the same time**. Plan the memory budget for four OCR sessions (one per process) and keep OCR models loaded lazily.
- The app has **many users**, so settings of existing profiles must carry over and the first release must not strand them.
- Author's call (the owner did not say whether old installs auto-upgrade): ship one **bridge release** in the format the current `CocAutoPlayer` updater accepts (same signing key, `latest.json`), so existing installs can move to Tatabot with the update button; after that Tatabot uses its own layered updater. If the owner prefers a manual reinstall, this item is dropped.

## What the builder must still decide

- Crate layout inside `tatabot/`.
- Exact OCR pipeline port (detection post-processing and recognition decoding) and which rapidocr config the Python code really uses.
- Process vs thread model per profile (Python uses a process per task; keep isolation if cheap).
- Update mechanism details: layered download (app, resources/templates, runtime), signing, GitHub release layout. Must be portable (zip, self-replace on restart), no admin rights.
- Where the old repo's settings folder (`%APPDATA%\com.anhlt3010.CocAutoPlayer`) is migrated or ignored.
