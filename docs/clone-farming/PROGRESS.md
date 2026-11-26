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
| 5+ | Implement the scenario step by step (one commit per step, each live-tested) | ⏳ |

## Decisions

- 2026-11-26 (user): **17k is the balance held** at the end, not the total earned.
  The bot must not spend bi on pinball launches beyond what pays back more bi, and
  must stop spending once near the target.

- 2026-11-26 (user): **bi does not refill over time**. The only passive source is the
  **Pinball Tree(s) in the camp**, which must be collected. The regen measurement
  (plan item 3a) is dropped.

## Known facts

- Live account on `emulator-5554` (MuMu, 1080x1920): stage 1-9 (lost, enemy level 6),
  **150 bi** ("150/180" on the pinball screen), 6 tatari, level 1 (860/1800 candies).
- Pinball rewards seen: goal popup "Giai Đoạn Vượt Ải 1-10" (45 bi + 1 tatari, 60 min
  timer), chapter 1 completion reward (240 bi + others), camp dig spot (30 bi, costs
  1 shovel; stage wins give shovels).
- The top-right counter during a fight ("100", "118") is not the bi count (unknown).

## Next action

`plan.md` item 3b + Pinball Tree: read the bi balance by OCR, find the camp Pinball
Tree(s) (location, timer, yield, upgrade) and collect them in `_clone_step`.

## Log

- 2026-11-26: steps 1 and 2 done and committed. Tracker created.
- 2026-11-26: web + emulator investigations done; stage 1-6 to 1-8 passed by hand
  (catch machine of the Xây Lại event, evolutions, fire vs grass); 31 launches gave
  no bi back. `plan.md` written.
