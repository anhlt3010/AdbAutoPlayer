# Clash of Critters: features seen on the emulator (new F2P account)

Session 2026-11-26, `emulator-5554` (MuMu, 1080x1920), account UID 48074045, starting at
stage 1-6 with 181 bi. All coordinates are real 1080x1920 pixels. Screenshots are in
`screens/`.

**Main finding: on this new account almost nothing gives bi yet.** Only a few menus are
unlocked (camp, pinball, Tatari, profile/friends, settings, mail, stage map). No quests,
shop, battle pass, rankings or "Chế Độ" button exist at this point. Stage wins 1-6, 1-7
and 1-8 gave **0 bi**.

## Bi (pinball balls): how they are shown and spent

- Shown only on the pinball screen, under the big yellow launch button: `150/180`
  (box ~x 370-710, y 1625-1680). It read `181/180` at the start, so the count can go over
  the `/180`. The `/180` looks like a regeneration cap, but in ~20 minutes the count did
  not move from 150, so no visible time regeneration (not confirmed either way).
- The top-right number during a fight (`115`, `55`) is the **fight countdown in seconds**,
  not bi.

## Pinball (tab "Pinball" on the camp, (970, 1860))

- Screen: `pinball_main.png`. Back to camp: "Trại" (970, 1860). "Tatari" (750, 1860),
  "Chiến Đấu" (110, 1860), profile/friends (1005, 1605).
- First visit runs a tutorial (`pinball_tutorial_first_push.png`): "Nhấn Đẩy" (tap the
  launch button (540, 1530)), then "Nhấn giữ" (hold it to launch continuously).
- **Each launch costs 1 bi.** Hold = 1 bi per ball, ~1 ball per second
  (`adb shell input swipe 540 1530 541 1531 15000` spent 15 bi).
- No multiplier selector was seen: every launch was x1 (the lowest; maybe a multiplier
  unlocks later).
- What a ball gives: it falls into bins at the bottom worth **20 / 40 / ? / 40 / 20
  candies**. Candies are the shared **Tatari level exp** (top bar `860/1800`, level 1;
  tap the level badge (75, 75) -> `tatari_level_candy.png`, "Tất cả cấp độ Tatari đều
  được chia sẻ", level up raises ATK / HP / DEF of all tatari). The "?" bin gave a new
  tatari (Zapuni) on the first launch (`new_tatari_card.png`, closed by a tap on the top
  area (540, 200), then "Xác Nhận" (540, 1710), `pinball_new_tatari_confirm.png`).
  Bumpers (star/shield) also drop screws for the "Xây Lại" event.
- Measured: 31 launches (181 -> 150 bi) gave 860 candies (~28 per launch), 1 tatari,
  ~44 screws (Xây Lại 0 -> 40 -> 4/30).
- **No launch outcome gave bi back.** Launches never return more bi than they cost: the
  return is candies, tatari and event screws. The only bi link is indirect, through the
  Xây Lại grand prize (200 bi, see below). For a 17k bi *balance* target, every launch is
  a pure cost; launch only when tatari levels are needed to pass a stage.

### Tatari catch machine (opened by the Xây Lại milestone)

- `tatari_drop_machine.png`. A claw drops "Bóng Bắt Tatari" (catch balls, count at the
  bottom, 30 here) through x3/x5/x20 bars onto tatari; each tatari shows the hits it
  still needs. Button (540, 1650), one ball per press, ~6 s per drop. "?" (980, 90) =
  rules (`tatari_drop_help.png`): each round gives as many balls as there are tatari;
  after the free balls you can **trade pinball for more balls (max 5 times)**; leftover
  balls are lost when all tatari are caught; catch rate blue 80 %, purple 20 %.
- 5 presses caught all 5 tatari -> "Đã Bắt Được! 5/5" (`tatari_drop_caught_all.png`),
  "OK" (540, 1770). Never trade bi here.

## Pinball Tree (2026-11-26, stage 1-9)

- **Not present on this account yet.** The whole camp was panned (up, down, left,
  right): it is one small clearing with the van, the tent, the campfire with 4 chairs,
  the pinball machine (`3880` sign) and wandering tatari, surrounded by forest. No
  tree, bubble or timer. Tapping the van or the tent does nothing; tapping the camp
  pinball machine or the balls on the ground next to it opens the pinball screen.
- The hammer (decoration) menu has tabs All / castle / house / lamp / plant / layers /
  fence; the plant tab is empty ("Hiện không có dữ liệu."), All has 2 floor tiles.
- Web guides say more trees unlock through story missions and the battle pass
  (`research-web.md`), so the tree likely comes with later stages or the pass. Yield,
  timer, storage cap and upgrade costs are still unknown.
- `150/180` under the launch button: tapping it shows nothing. The balance did not
  move from 150 since the last session (no regen, as the user said) and it was 181 earlier,
  so it is not a hard cap. Best guess: a cap of something that refills the balance
  (a tree storage or a future refill), not confirmed.
- The bot reads the balance by OCR on box (370, 1625, 710, 1680): RapidOCR gives
  `150/180` (`read_bi_balance`, test capture `tests/.../clone_farming/pinball.png`).

## Tatari level-up (2026-11-26, stage 1-9)

- **Level-ups are automatic**: candies fill the shared exp bar at the top of the
  pinball screen ("940/2300") and the level badge goes up by itself, several levels at
  once (no button, no popup). The top-right arrow (1010, 75) only opens the "Cấp Tatari"
  info popup (close X (540, 1820)); its three "TĂNG" element boosts were not touched.
- Exp needed: 1800 (lv1), 2300 (lv2), 3800 (lv5), 4000 (lv6).
- Launch speed: a 10 s hold spent 15 bi, a 3 s `input swipe` hold also 15 bi; the
  bot reads the balance after every short hold.
- "?" bin outcomes seen: "Thưởng Bất Ngờ!" card with **1500 candies** (closes on a tap
  of (540, 200)); a **raid** of another player's camp: dialog boxes (Tiến Sĩ Looney,
  "Nhấn vào Tatari để phát động một cuộc đột kích!"), then tap one of the ringed
  tatari -> "Đã Nhận Được 4000" candies -> "Quay lại" (540, 1810). The rings rotate, so
  the bot has no template for the target choice yet.
- 30 bi of launches (150 -> 120) took the account from level 1 (860/1800) to level 6:
  most of it came from the surprise card and the raid. Level 6 then won 1-9.
- No pinball tutorial started on this account when the launch button was used.
- Level 6 -> 11 took 135 bi of launches (~27 bi per level here); exp needed grows
  (4900 at lv10).
- Xây Lại milestone opens the **catch machine** ("Rương Tatari" label): 5 free catch
  balls (drop button (540, 1650), ~6 s each); out of balls it offers "Không đủ
  pinball! Đổi 5 quả để tiếp tục?" (trade 5 bi): "Bỏ cuộc" (285, 1232) refuses, then
  new-tatari cards (tap (540, 200)) and "Đã Bắt Được! 3/5" "OK" (540, 1770).
- A level-up opened the **Diệt Trừ Zobo** event (ranking by stage, new card under
  Xây Lại on the pinball screen, closed by the bottom X (540, 1845), not by Back).
  Its "Thưởng Vượt Lần Đầu" tab gives first-clear rewards per stage milestone
  (15 catch balls + 2200 to 5940 candies; "Nhận" claimed one by hand).
- Stage 1-10 (boss) prep: pressing Chiến Đấu with free slots shows "Bạn có thể triển
  khai thêm 3 Tatari. Tiếp tục chứ?" (Hủy (285, 1117) / Xác Nhận (795, 1117)). The
  bot presses Xác Nhận, so it fights with 3 units and loses.
- Evolution needs duplicates from the catch machine: the bot evolved Zapooch again
  (2 stars, next 0/3).
- Captures: `tests/.../clone_farming/` `pinball_level_6`, `surprise_reward`,
  `raid_dialog`, `raid_result`, `defeat`, `tatari_collection*`.

## Tatari menu (evolution)

- "Tatari" tab (750, 1860) -> `tatari_collection.png`. A card with `1/1` and a green
  arrow can evolve: tap it -> "Tiến hóa!" (540, 1765) (`tatari_evolve_button.png`) ->
  stats screen "Xác Nhận" (610, 1770) (`tatari_evolved_confirm.png`). Close X (540, 1845).
- Duplicates from the catch machine made Clucky and Zapup evolve (Zapup -> Zapooch,
  ATK 12 -> 29, HP 45 -> 113). Free, costs no bi.

## Stage progress (how 1-6 was passed)

- 1-6 had been lost twice with two level-1 tatari. What made it winnable: the catch
  machine gave 5 new tatari, the duplicates **evolved** Zapup and Clucky, and a 3rd unit
  fit the field (`Đã triển khai: 3/3`, `prep_screen_new_account.png`). Won 1-6 and 1-7.
- 1-8 (level 5 grass Zobo) lost with Zapuni, then **won after swapping in Sparkrow (fire
  beats grass)**: drag the tray card onto the unit on the field
  (`swipe 465 1470 540 740 1500`; a fast drag of 800 ms did not register, 1500 ms did).
  The defeat screen hints the same: "Ghép nguyên tố khắc chế", "Điều chỉnh vị trí Tatari".
- 1-9 (level 6) lost. Next step needs tatari level 2 (940 more candies, ~34 bi of
  launches) or better counters.
- Flow: stage map Chiến Đấu (540, 1690) -> prep Chiến Đấu (620, 1805) -> victory
  "Tiếp Tục" (845, 1785) goes straight to the next prep screen (`victory_screen.png`);
  defeat: "Thử Lại" (390, 1660), "Nâng Cấp" (845, 1660, opens the pinball screen),
  X (540, 1845) back to camp (`defeat_upgrade_button.png`). In a fight a tip asks to
  enable auto battle with the "A" gear (1000, 1700) (`fight_auto_battle_tip.png`).
- The mini fight window on the camp ("THẤT BẠI", (150, 1600)) opens the stage map.

## Bi sources found

| Source | Bi | Condition / cap | Automatable |
| --- | --- | --- | --- |
| Chapter 1 completion (stage map popup, `stage_map.png`) | 240 (+1 gem item, 1 shovel?, 3 dice) | once, clear 1-10 | yes (auto battle) |
| Xây Lại event grand prize (`event_xay_lai.png`) | 200 | milestones 1/8 done; needs screws from launches; ends in 2 d 17 h | only by spending bi (net loss) |
| Goal "Giai Đoạn Vượt Ải 1-10" (`goal_popup_stage_1_10.png`) | 45 (+1 tatari) | 60-min timer; it was at ~2 min left at 1-9, so likely missed | yes, if stages are fast |
| Camp dig spot (earlier session) | 30 | 1 shovel; none visible now | yes (`_dig_step`) |
| First name change (bubble on the profile name, `profile_name_edit_30bi.png`) | 30 | once | yes, but changes the profile name; skipped |
| Profile bubbles (`profile_friends.png`) | 10 (Cộng Đồng / social), 50 (Liên Kết Facebook) | once | no: external app / account linking, not done |
| Gói Đăng Ký (Messenger/WhatsApp subscribe, tab of the Cộng Đồng popup) | 5 catch balls, not bi | external account | no |
| Stage wins 1-6..1-8 | 0 | | |

Ranked by value for a balance target: chapter rewards (240 per chapter, if later chapters
also pay) > Xây Lại grand prize 200 (costs more bi than it returns unless screws come
cheap) > timed stage goals (45) > dig spots (30 each) > name change (30 once).

## Other menus

- Profile / friends (1005, 1605) -> `profile_friends.png`: UID, add friend by UID,
  suggested players "Áp Dụng", invite buttons, "Nhật ký", "Bạn Bè" tabs. No bi seen
  for friends yet. Avatar popup (260, 145).
- Settings: gear (838, 72) on the profile screen -> `settings_top.png`; scroll down
  (`swipe 540 1450 540 900`) -> `settings_gift_code_row.png`: "Mã Đổi Quà" (540, 1125)
  -> `gift_code_popup.png` (field (540, 935), "Xác Nhận" (790, 1255), "Hủy" (290, 1255)).
  **Gift code entry exists** (fill with `adb shell input text CODE`; codes come from
  the web research). Also "Tài Khoản", "Khôi Phục Dữ Liệu": never touch.
- Mail: icon (965, 80) on the profile screen -> `mailbox_empty.png` (empty).
- Hammer (85, 1400) on the camp -> `camp_decorate_menu.png`: camp decoration (floor
  tiles only), no rewards.
- Community "Cộng Đồng" (280, 585) -> `community_links.png` (Facebook, YouTube,
  Instagram, Discord "Đi" buttons, open external apps; no reward shown).
- Not present yet on this account: quests/missions, shop, events list, battle pass,
  rankings, "Chế Độ" (modes). They likely unlock with later stages.

## Full field and chapter 1-2 (2026-11-26, stages 1-10 to 1-24)

- The 1-10 prep field of the new account: columns 2-4 (x 420/540/660) x rows 1-5
  are grass, columns 1 and 5 are trees; counter "Đã triển khai: 3/9" (max 9 units).
  A free cell is plain grass (std of an 80 px square ~1), a unit or a tree > 12
  (`prep_1_10.png`). The popup counts the tray cards left ("thêm 5 Tatari" with 5
  undeployed cards).
- "Hủy" then 1.5 s steep drags of the 5 undeployed cards: 8/9 on the field, **1-10
  won at once**, then 1-11 to 1-23 won with the same field (it is kept). The
  chapter reward screen never showed; the bi went 0 -> 195 by 1-20 (60 of them from
  the free first step of the "Gói Zobo Lớn" pack, claimed by hand; the rest from
  camp dig spots and stage rewards), 285 after more dig spots.
- After 1-20 a stack of popups opens with the pinball screen: goal "Giai Đoạn Vượt
  Ải 1-30" (with an X), "Tham Gia Cùng Chúng Tôi!" (community links), "Gói Zobo
  Lớn" (free 60 bi, then 6000 candies the next time; the rest are paid), "Ưu Đãi
  Lần Mua Đầu!" (paid). All close with the round X top-right (y 87-192, the 18+
  overlay covers its left half): `clone_popup_close_x.png`. Captures in
  `tests/.../clone_farming/` (`community_popup`, `goal_popup_1_30`, `zobo_pack`,
  `first_purchase_offer`).
- A pinball launch can open a **raid target** screen (another player's camp,
  "Chuyển Trại" button, cyan rings around its tatari): a tap on a ring raids it
  ("Đã Nhận Được! 4000" candies, "Quay lại"). `raid_target.png`.
- The game asked for the Android **notification permission** on the pinball screen
  (system dialog, the bot saw "game closed" and restarted it three times); answered
  "Don't allow" by hand (`screens/notification_permission.png`).
- 1-20 got a "thêm 1 Tatari" popup (a new tatari from the 1-10 goal): the drop on
  (420, 730) did not register twice (cause not found), 1-20 was won with 8.
- **1-24 blocks** (Zobo Thực Vật = grass, level 16, the player level 13).
- Battle report (defeat screen, bottom-left icon (80, 1660), "Chi tiết trận
  chiến"): the stage, the enemy name with its element and level, and per tatari of
  the player only the damage dealt, damage taken and healing
  (`screens/battle_report_1_24*.png`). No lane data there; the enemy element
  (Thực Vật, ...) could pick counter elements. The lanes are in the other report,
  "Báo Cáo" of the preparation screen (see below).

## Lane report and raid boxes (2026-11-26, stage 1-24)

- After a loss the preparation screen shows "Báo Cáo" (`prep_report_icon.png`,
  (100, 990)). It opens "Báo Cáo Trận Đấu" (`battle_report_title.png` matches it
  at 0.93): the field again, one report column per lane (x 367 / 540 / 713, 173 px
  apart, rows y 585-1218), the units at their cells, dead units grey with a ghost,
  and **the lane the enemies broke through striped red** with a Zobo at its end
  (`tests/.../prep_report_1_24.png`). The X (540, 1845) closes it.
- 1-24 (lost ~10 times): the report showed the right lane (2 units) broken; moving
  the back unit of the middle lane (4 units) into it won 1-24 on the next fight.
- Raid box game (from a launch, "Lượt thử còn lại: 5"): 10 cardboard boxes at fixed
  places, a tap opens one (a tatari, or candies: 1500), 5 tries
  (`raid_boxes*.png`).
- Raid rings overlap and leave the screen edges (`raid_target_2.png`): the bot taps
  one ring radius (150 px) under the top of the biggest cyan shape. Once a raid
  froze on the zoomed target ("cool" emoji, `raid_zoom.png`), taps and Back did
  nothing; a game restart was needed (not automated).

## Blockers for automation

- The 18+ overlay (top-right, ~x 770-1020, y 100-200) sits over the top-right buttons
  (settings gear, popup X at (1012, 196)); tap slightly off-centre.
- New tatari card and story screens need a tap on the top area (540, 200), a tap on the
  text box does not close them.
- Field drags need >= ~1.5 s duration on this account.
- Progress beyond 1-9 needs tatari levels (candies), which only come from bi launches:
  bi spent on progress vs bi kept is the core trade-off for the plan.

## Current state (end of session)

- Stage: 1-8 cleared, at **1-9** (lost once).
- Bi: **150/180**. Tatari level 1 (860/1800 candies). 6 tatari (Zapooch, Clucky
  evolved, Zapuni, Sparkrow, blue cat, hermit crab). Xây Lại 1/8 milestones, 4/30 screws.
