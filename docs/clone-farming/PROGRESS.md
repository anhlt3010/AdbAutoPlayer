# Clone Farming: progress tracker

Goal: a fresh F2P Clash of Critters account reaches **17,000 pinball balls (bi)** in
**3 to 5 days**, fully botted by the `Clone Farming` command (category `Clones`,
`clash_of_critters.clone_farming`). Branch: `feat/coc-clone-farming`.

Update this file at the end of every work session: tick steps, add findings, write
the next action. Findings files from investigations live next to it.

## Files

| File | Content |
| --- | --- |
| `PROGRESS.md` | This tracker: status, next action, decisions |
| `research-web.md` | What public guides/wikis say about the game economy (pinball sources) |
| `research-game.md` | Features and modes seen on the emulator, with screenshots in `screens/` |
| `plan.md` | The farming scenario (daily schedule, sources, expected bi per day) |

## Status

| Step | What | State |
| --- | --- | --- |
| 1 | Start the game (`open_eyes`) | ✅ done, live-tested (commit `874cd540`) |
| 2 | New-account tutorial (stages 1-1 to 1-3), dialogs, goal popup, prep screens without Quick Deploy, camp dig spots with pinball | ✅ done, live-tested (commit `a1754086`) |
| 3 | Investigate game features and pinball sources (web + emulator) | ✅ done (`research-web.md`, `research-game.md`, 27 screens) |
| 4 | Write the farming scenario (`plan.md`) | ✅ done; bot work items 3a-9 listed there |
| 5 | Read the bi balance by OCR (`read_bi_balance`, logged once per run) | ✅ done, live-tested (`Bi balance: 150`) |
| 5b | Pinball Tree collector | ⛔ blocked: no tree in the camp at stage 1-9 (see `research-game.md`) |
| 6 | Blocked stage -> pinball launches for tatari levels (target 70) + evolutions, clean stop when out of bi; catch machine, raid result, surprise card, "deploy 3 more" popup | ✅ done, live-tested: 1-9 passed, lv 1 -> 11, stopped cleanly at 1-10 with 0 bi |
| 6+ | Implement the scenario step by step (one commit per step, each live-tested) | ⏳ |

## Decisions

- 2026-11-26 (user): **17k is the balance held** at the end, not the total earned.
  The bot must not spend bi on pinball launches beyond what pays back more bi, and
  must stop spending once near the target.

- 2026-11-26 (user): **bi does not refill over time**. The only passive source is the
  **Pinball Tree(s) in the camp**, which must be collected. The regen measurement
  (plan item 3a) is dropped.

- 2026-11-26 (user): **spend bi on pinball freely now; phase goal: level ~70**
  (taken as the shared tatari level, since candies level all tatari). The 17k-held
  target comes after this phase (plan phases C-D).

## Known facts

- Live account on `emulator-5554` (MuMu, 1080x1920): stage **1-10 boss** (lost 9
  times with 3 of 6 field slots used), **0 bi**, 8 tatari, shared level **11**,
  Zapooch evolved twice.
- Pinball rewards seen: goal popup "Giai Đoạn Vượt Ải 1-10" (45 bi + 1 tatari, 60 min
  timer), chapter 1 completion reward (240 bi + others), camp dig spot (30 bi, costs
  1 shovel; stage wins give shovels).
- The top-right counter during a fight ("100", "118") is not the bi count (unknown).

## Next action

Out of bi at 1-10. Fill the free field slots: the "Bạn có thể triển khai thêm 3
Tatari" popup is answered with "Xác Nhận" (fight with 3 units); press "Hủy" instead
and drag tray cards onto the empty slots (map the slots on the 1-10 prep screen).
Then find more bi (chapter 1 reward 240 at 1-10, Diệt Trừ Zobo first-clear rewards,
Pinball Tree when it unlocks).

## Log

- 2026-11-26: steps 1 and 2 done and committed. Tracker created.
- 2026-11-26: web + emulator investigations done; stage 1-6 to 1-8 passed by hand
  (catch machine of the Xây Lại event, evolutions, fire vs grass); 31 launches gave
  no bi back. `plan.md` written.
- 2026-11-26: bi balance OCR added and live-tested (150). Camp fully panned: no
  Pinball Tree yet at stage 1-9; tree step not built.
- 2026-11-26: blocked-stage upgrade added (settings `clone_farming.*`, target level
  70, floor 0). By hand 30 bi took level 1 -> 6 (surprise card 1500 candies + a raid
  4000); the bot then won 1-9 and was blocked at the 1-10 boss: 3 upgrades spent
  45 + 60 + 30 = 135 bi (120 -> 0 with a first-clear reward of the Diệt Trừ Zobo
  event claimed by hand), level 6 -> 11, one evolution done by the bot, catch machine
  played (5 free balls, the trade-5-bi offer refused). Run stopped cleanly:
  "Stage still blocked and the launch budget is used up". Total bi spent this session:
  150 -> 0.
