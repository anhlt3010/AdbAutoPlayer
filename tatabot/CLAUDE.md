# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

This guide covers the `tatabot/` folder only. The repo root `CLAUDE.md` and its Python, Svelte and Tauri rules do not apply here, except where this file says so.

## Hard Rules

- **No comments in code.** Never add any comment to code in `tatabot/`: no `//`, `/* */`, `///` or `//!` in Rust, no `#` comment in Python (a linter pragma such as `# noqa:` and a shebang are the only exceptions). Explanations go in `docs/` or in a task report, never in the code. Remove a comment you find in code you touch.
- **Parity with the Python bot is the requirement.** The reference is the Python bot in `src-tauri/src-python/adb_auto_player/` (Clash of Critters in `games/clash_of_critters/`, with its own `CLAUDE.md`). Golden data recorded from that bot is the truth; never weaken a tolerance or special-case an input to make a test pass.
- **No system-wide installs** (no cmake, LLVM, OpenCV). Everything must build with `cargo` and the MSVC Build Tools already present (VS2019 14.29).
- **Never run anything that taps or patches the game on a device** without the owner's approval. Read-only checks (`adb devices`, status commands) are fine.
- `tatabot/` is excluded from the root Cargo workspace (own `[workspace]`); keep it self-contained.

## Commands

Run from `tatabot/` (or add `--manifest-path tatabot/Cargo.toml` from the repo root):

```bash
cargo test                                        # all crates
cargo test -p tb-vision --test template_golden    # one test file
cargo test -p tb-ocr --test ocr_golden -- every_crop_matches_exactly
cargo fmt --all
cargo clippy --all-targets -- -D warnings
```

- OCR models and the ONNX Runtime DLL are not in git (about 49 MB). Run `scripts/fetch_ocr_models.py` once; it copies them from the repo venv into the git-ignored `tb-ocr/models/`. `tb-ocr` tests fail with a message when they are missing.
- Golden data and Python-generated fixtures come from the Python bot, so regenerate them from `src-tauri/` with `uv run`: `uv run python ../tatabot/golden/record_templates.py` (also `record_ocr.py`, `record_logic.py`), `uv run pytest ../tatabot/golden` for the completeness test, and the `tests/data/make_*_fixture.py` / `gen_python_schema.py` scripts next to the Rust tests that use them.
- Python files here follow the root Ruff setup: `uvx ruff check --fix` and `uvx ruff format` from the repo root.
- The golden template test takes about 90 seconds; run only the crates you changed.

## Architecture

Cargo workspace rewriting the Clash of Critters bot (auto battle, quick deploy, rally first) in Rust, with the Svelte UI reused later through Tauri. Design: `docs/superpowers/specs/2026-12-02-coc-bot-rust-rewrite-design.md`; the task list being executed is `docs/superpowers/plans/2026-12-02-tatabot-phase1.md`. Crates `tb-adb`, `tb-bot`, `tb-update`, `tb-app` are still empty stubs.

- `tb-core`: `Point`, `BoxRegion`, `Confidence`, `TbError`, shared by every crate.
- `tb-vision`: owned BGR8 `Image`, bit-exact `resize_bilinear`, and a pure-Rust `TM_CCOEFF_NORMED` matcher (f64 tiled FFT, no OpenCV) that must stay within 1e-4 of `cv2.matchTemplate`.
- `tb-ocr`: port of rapidocr's default pipeline (det, cls, rec, DB post-processing, OpenCV-equivalent geometry in `cv.rs`) on `ort` with `load-dynamic`; the DLL is loaded from the models folder, not from the current directory. Text must equal the Python bot's text exactly.
- `tb-settings`: serde models identical to the Pydantic models of the Python bot (keys, defaults, ranges, titles), JSON Schema for the UI, per-profile TOML at `{config_dir}/{profile_index}/*.toml`.
- `golden/`: Python recorders that call the real bot code and write `golden/data/` (template matches, OCR crops with expected text, pure-logic cases). Rust tests load this data.

## Gotchas

- The workspace sets `unsafe_code = "forbid"` and builds dependencies with `opt-level = 3` even in dev, because template matching and OCR are too slow unoptimised.
- A static `ort` link fails with VS2019; hence `load-dynamic` and the DLL fetched next to the models.
- The Python bot uses OpenCV 5.0: its grayscale conversion is `(3735*B + 19235*G + 9798*R + 16384) >> 15`. Golden template `x`/`y` are box centres, not top-left corners.
- `parse_stage` returns `None` for an en dash; typed stages are normalised before parsing. The counter text carries extra words ("hai: 1 15/15"): take the first `(\d+)\s*/\s*\d+` match.
- Existing profiles written by the Python app must load unchanged: keep TOML keys, names, defaults and ranges identical.
