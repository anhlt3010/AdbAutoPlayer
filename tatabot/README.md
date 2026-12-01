# Tatabot

Tatabot is a Rust rewrite of the Clash of Critters bot. It is a Cargo workspace
(`tb-core`, `tb-vision`, `tb-ocr`, `tb-adb`, `tb-settings`, `tb-bot`,
`tb-update`, `tb-app`) that is independent of the Python/Tauri app at the repo root.

Run the tests from the repo root:

```bash
cargo test --manifest-path tatabot/Cargo.toml
```
