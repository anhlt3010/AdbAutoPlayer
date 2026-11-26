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
| 3 | Investigate game features and pinball sources (web + emulator) | 🔄 in progress |
| 4 | Write the farming scenario (`plan.md`) | ⏳ |
| 5+ | Implement the scenario step by step (one commit per step, each live-tested) | ⏳ |

## Known facts

- Live account on `emulator-5554` (MuMu, 1080x1920): stage 1-6, stuck (two level-1
  tatari, Clucky and Zapup, lose to level-2 Zobo). One camp dig spot dug (gave the
  Pinball machine on the camp, bubble showed 30 bi).
- Pinball rewards seen: goal popup "Giai Đoạn Vượt Ải 1-10" (45 bi + 1 tatari, 60 min
  timer), chapter 1 completion reward (240 bi + others), camp dig spot (30 bi, costs
  1 shovel; stage wins give shovels).
- The top-right counter during a fight ("100", "118") is not the bi count (unknown).

## Next action

Run the investigations (step 3), then write `plan.md`.

## Log

- 2026-11-26: steps 1 and 2 done and committed. Tracker created.
