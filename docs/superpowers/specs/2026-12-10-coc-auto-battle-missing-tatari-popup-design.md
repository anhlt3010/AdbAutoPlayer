# Auto battle: confirm the "missing tatari" popup

## Intent

In "Tự Động Chiến Đấu" a formation sometimes has fewer units than the field can
hold. Pressing "Chiến Đấu" then opens a popup: "Bạn có thể triển khai thêm N Tatari.
Tiếp tục chứ?" with "Hủy" and "Xác Nhận". The user wants the bot to press "Xác Nhận"
at once, so the fight starts.

## Goals / non-goals

- Goal: the auto battle confirms that popup and goes on.
- Non-goal: Võ Đường Huy Hiệu (it shares `_tap_fight`, so it can call the same helper later).
- Non-goal: a setting to turn it off (the user wants it always confirmed).
- Anti-goal: tapping any other "Xác Nhận" button ("Xác Nhận" shows on the pinball and rally screens).

## Approaches

- A (chosen): a helper in `AutoBattleMixin`, like `_close_pinball_reward_screen()`,
  run at the start of every step. It needs the popup title and then taps the button.
- B: tap "Xác Nhận" inside `_tap_fight` right after Fight. Rejected: the popup can
  still be on screen at a later poll, and the stuck-screen check would stop the run first.
- C: add it to `_tap_common_button`. Rejected: that one is shared by every command
  and the button text is not unique.

## Design

- Templates (cut from a live 1080x1920 capture): `missing_tatari_title.png` (the line
  "Tiếp tục chứ?", the number on the line above changes so it is excluded) and
  `missing_tatari_confirm.png` (the green "Xác Nhận" button of this popup).
- `_confirm_missing_tatari_popup() -> bool`: title not found -> False; title found and
  button found -> tap, log "Đội hình thiếu Tatari, xác nhận.", True. Called in
  `_auto_battle_step` together with `_tap_common_button` / `_close_pinball_reward_screen`,
  resetting `_idle_since` and `_same_screen` like them.
- Tests: the live capture as data; title+button tapped at the button centre; no title
  (e.g. a pinball "Xác Nhận" screen) -> no tap.
- Docs: Auto Battle section of the game `CLAUDE.md`.

## Left to the builder

Exact crop boxes of the two templates and the template thresholds (use the repo defaults
unless the capture scores low).
