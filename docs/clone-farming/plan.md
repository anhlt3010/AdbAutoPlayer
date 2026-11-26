# Clone Farming plan: 17,000 bi held in 3 to 5 days (F2P)

Sources: `research-game.md` (emulator, 2026-11-26), `research-web.md` (guides dated
June to September 2026, low confidence). Numbers marked **(web)** are unverified.

## The core trade-off

- The target is the **balance held** (user decision). Every pinball launch costs
  1 bi and in 31 launches **none gave bi back**. Launches give candies (shared tatari
  exp, about 28 per launch), new tatari from the "?" bin, and screws for the
  "Xây Lại" event.
- Stages need stronger tatari, which need candies, which need launches. So bi is
  **spent early to unlock one-time rewards** that pay far more than they cost, then
  **banked** at the end.
- Spending rule for the bot: a launch is allowed only while the next unlock it buys
  pays back more bi than it costs (table below), and **never** in the banking phase.

## Bi sources

| Source | Bi | Kind | Status |
| --- | --- | --- | --- |
| Chapter completion reward (stage x-10) | 240 per chapter | one-time | seen (chapter 1) |
| Badge Dojo milestones | 400 to 450 each **(web)** | one-time | dojo command exists; needs evolved tatari |
| Event chests (Treasure Hunt type) | 500 / 1,000 / 2,500 **(web)** | event | only when live |
| Achievements | 30 to 50+ each **(web)** | one-time, claimed by hand | not unlocked yet |
| Card album sets | "hundreds" per set **(web)** | one-time | not unlocked yet |
| Xây Lại event grand prize | 200 (milestone 8/8) | event, ends in ~2 days | screws come only from launches: net loss unless candies are needed anyway |
| Stage goal popup ("Vượt Ải 1-10") | 45 + 1 tatari | timed (60 min) | seen; missed on this account |
| Camp dig spot | 30 per shovel | repeatable? | seen once |
| Free Mall gift | ~60 per day **(web)** | daily | shop not unlocked yet |
| Daily quests | ~10 each **(web)** | daily | not unlocked yet |
| Pinball Trees | passive, maybe every 8 h **(web)** | daily | not seen yet |
| Pinball Tree(s) in the camp | ? per harvest | passive, must be collected | **the only passive source** (user); bi does not refill on its own |
| Gift codes `hellotatari`, `welcomegift`, `weeklygift` | 100 / 100 / 50 **(web)** | one-time | probably expired; entry: Settings > "Mã Đổi Quà" |
| First name change | 30 | one-time | skipped (changes the profile) |

## Feasibility estimate

Without a live big event, the known sources add up to roughly 4,000 to 9,000 bi
over 5 days (chapters ~5 x 240, dojo milestones, achievements, albums, dailies).
**17,000 held is only reachable if one of these holds**, so the first job is to
check them:

1. The Pinball Tree(s) yield a lot once upgraded (the only passive income; bi does
   not refill on its own, per the user).
2. Later chapters or dojo tiers pay more than chapter 1.
3. A big event (Treasure Hunt type) is live during the run.

If none holds, the plan still maximises the balance, and the tracker records the
reached number honestly.

## Phases

| Phase | When | Goal | Bi policy |
| --- | --- | --- | --- |
| A. Rush | day 1 | tutorial, stages to chapter 2-3, unlock quests/shop/dojo/events | spend on launches only to pass a blocking stage |
| B. Unlock | days 1-3 | farm every one-time source as it unlocks: chapters, dojo milestones, achievements, albums, codes | spend only when the next unlock pays back more |
| C. Collect | every 2-4 h | dailies, Mall gift, trees, dig spots, mail, events | no spending |
| D. Bank | last 1-2 days | idle collection only, stop at 17,000 | **never spend** |

## Bot work items (one commit each, each live-tested)

| # | Item | Notes |
| --- | --- | --- |
| 3a | Pinball Tree collector | find the tree(s) in the camp, timer, yield, upgrades; collect every visit |
| 3b | Read the bi balance | OCR under the launch button (540, 1530) on the pinball screen; the stop condition |
| 4 | Pinball launcher with a budget | hold (540, 1530) ~1 launch/s, stop at N launches or the budget; handle tatari reveal (tap (540, 200)) and the catch machine |
| 5 | Tatari upgrades | spend candies on level-ups and evolutions (the catch machine duplicates); needed to pass 1-9 |
| 6 | Reward collectors | chapter reward, goal popup, dig spots (done), mail, achievements, Mall gift, daily quests, gift codes |
| 7 | Progress loop | auto battle with formations by element counter (fire beats grass), retry policy, field drags at ~1.5 s |
| 8 | Dojo and events | reuse `badge_dojo`, `artifact_adventure`, `zobo_hunt`, `fishing_contest` once unlocked |
| 9 | Orchestrator | phases A-D, spending rule, schedule every 2-4 h, stop at 17,000 held, write the balance to the log |

## Open questions (for the next investigation)

- Pinball Tree: where, yield per harvest, timer, upgrade cost? What is the "/180"
  in "150/180" (a tree storage cap?) and can the balance go above it?
- At which stage do quests, shop, dojo, events, achievements and albums unlock?
- Does chapter 2+ also pay 240, more, or less?
- Is a big event live now?
