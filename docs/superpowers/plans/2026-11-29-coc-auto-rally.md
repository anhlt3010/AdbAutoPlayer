# Tự Động Tham Gia Tổng Tấn Công Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Lệnh `auto_rally` cho Clash of Critters: đứng yên ở pinball, thấy chiếc loa trên nút Săn Vàng thì vào map, tham gia một ô Tổng Tấn Công còn chỗ rồi về lại, lặp tới khi người dùng dừng.

**Architecture:** Mixin mới `RallyMixin` trong `games/clash_of_critters/rally.py` (như `BadgeDojoMixin`). Quyết định thuần (chọn ô, cooldown) là hàm/class riêng, test không cần thiết bị. Phần màn hình dùng template 1080x1920: template cho màn và nút cố định; vị trí ô tìm bằng chữ "Tổng Tấn Công"; nhãn trạng thái là template nhỏ chỉ khớp trong vùng ngay dưới từng ô.

**Tech Stack:** Python 3.12, OpenCV template matching của `Game` (`find_any_template`, `find_all_template_matches`, `wait_for_any_template`), Pydantic settings, pytest.

**Spec:** `docs/superpowers/specs/2026-11-29-coc-auto-rally-design.md`. Ảnh tham chiếu: `docs/superpowers/rally/rally-1..6.png`.

## Global Constraints

- Độ phân giải cơ sở 1080x1920; template cắt từ ảnh thật cùng cỡ, không dùng ảnh thu nhỏ. Template chỉ chứa phần tĩnh (bỏ avatar, đồng hồ đếm, số).
- Lệnh thuộc category `Events`, nhãn `"Tự Động Tổng Tấn Công"`; bắt đầu bằng `self.open_eyes(device_streaming=False)` rồi `self._open_pinball_screen()` (một lần, đầu lệnh).
- Điểm tap cố định: X của map `Point(540, 1845)`, mũi tên quay lại `Point(85, 1800)`.
- Ô đủ điều kiện: không nhãn hoặc nhãn "Đang chờ"; bỏ qua "Đã đầy" và "Đã tham gia"; chọn ô cao nhất trên màn hình (y nhỏ nhất).
- Màn "Chờ chấp thuận": không tap nút, tap mũi tên quay lại rồi X.
- Settings `RallySettings`: `poll_seconds=2`, `rejoin_cooldown_seconds=60`, `screen_timeout_seconds=15`, `idle_limit_seconds=300`, `max_scroll_steps=8`.
- Cuộn map: khi màn hiện tại không có ứng viên, vuốt theo đường xoắn ốc (`spiral_moves`) tối đa `max_scroll_steps` lần, đọc lại ô sau mỗi lần vuốt, dừng ngay khi có ứng viên. Vuốt bằng `self.device.swipe(Point, Point, duration=)` (như `deploy.py`), trong vùng giữa màn hình.
- Ruff chạy từ gốc repo: `uvx ruff check --fix` và `uvx ruff format`. Cấm `time.time` (dùng `time.monotonic`). Không so sánh `Point` bằng `==` (luôn đúng trong repo này): so sánh `(p.x, p.y)`.
- Chỉ chạy các file test của phần đã đổi, từ `src-tauri/`: `uv run pytest src-python/tests/games/clash_of_critters/<file> -q`. Không chạy cả bộ test.
- Không làm: màn nhiều người cùng một ô, chọn đội hình.

## Review Focus

Các tình huống spec không nêu nhưng dễ xảy ra; mỗi dòng có test trong task chủ:

1. Loa hiện nhưng map không có ô "Tổng Tấn Công" nào (hoặc toàn "Đã đầy"/"Đã tham gia"): chỉ bấm X, không tap ô nào (Task 4).
2. Nhãn không nhận ra (không template nào khớp): ô coi là không nhãn (ứng viên); nếu thật ra đã tham gia thì màn "Chờ chấp thuận" xử lý bằng mũi tên quay lại, không lặp vô hạn (Task 4).
3. Màn sau khi tap ô không phải "Tham gia" cũng không phải "Chờ chấp thuận" (popup lạ): hết `screen_timeout_seconds` thì tap mũi tên rồi X, không kẹt (Task 4).
4. Loa vẫn hiện mãi sau khi đã vào map: bot không vào lại trước `rejoin_cooldown_seconds` (Task 2, 4).
5. Người dùng dừng lệnh giữa lúc đang ở map: lần chạy sau thấy X của map ngay đầu lệnh thì bấm X trước (Task 4).
6. `max_scroll_steps = 0`: không vuốt lần nào, chỉ đọc màn hiện tại (Task 4). Ứng viên xuất hiện ở lần vuốt giữa chừng: dừng vuốt ngay, không vuốt hết (Task 4).

---

### Task 1: RallySettings

**Files:**
- Modify: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/settings.py`
- Modify: `src-tauri/settings/ClashOfCritters.toml`
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_rally_settings.py`

**Interfaces:**
- Produces: `class RallySettings(BaseModel)` với năm field trong Global Constraints; `Settings.rally: RallySettings` (title `"Tự Động Tổng Tấn Công"`).

- [ ] **Step 1: Write the failing test** — `test_defaults`: `RallySettings()` có `poll_seconds == 2`, `rejoin_cooldown_seconds == 60`, `screen_timeout_seconds == 15`, `idle_limit_seconds == 300`. `test_bounds_rejected`: `RallySettings(poll_seconds=0)`, `RallySettings(rejoin_cooldown_seconds=-1)`, `RallySettings(screen_timeout_seconds=1)` và `RallySettings(idle_limit_seconds=10)`, `RallySettings(max_scroll_steps=-1)` và `RallySettings(max_scroll_steps=31)` đều ném `ValidationError`; `RallySettings(max_scroll_steps=0)` hợp lệ. `test_in_settings`: `"rally" in Settings.model_fields`.
- [ ] **Step 2: Run** `uv run pytest src-python/tests/games/clash_of_critters/test_rally_settings.py -q` → FAIL (import error).
- [ ] **Step 3: Implement** `RallySettings` trong `settings.py` theo kiểu các class kế bên (`Annotated[int, Field(ge=..., le=...)]`, `title`, `description` tiếng Anh): `poll_seconds` 1-60, `rejoin_cooldown_seconds` 0-3600, `screen_timeout_seconds` 5-120, `idle_limit_seconds` 30-900, `max_scroll_steps` 0-30. Thêm `rally` vào `Settings`, và section `[rally]` với năm giá trị mặc định vào `ClashOfCritters.toml`.
- [ ] **Step 4: Run** lệnh trên → PASS.
- [ ] **Step 5: Commit** `feat: settings of the auto rally command`.

### Task 2: Quyết định thuần (`pick_candidate`, `spiral_moves`, `RejoinGate`)

**Files:**
- Create: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/rally.py` (chỉ phần thuần ở task này)
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_rally_logic.py`

**Interfaces:**
- Produces:
  - `class CardStatus(StrEnum)`: `OPEN = "open"` (không nhãn), `WAITING = "waiting"`, `FULL = "full"`, `JOINED = "joined"`.
  - `@dataclass(frozen=True) class RallyCard`: `x: int`, `y: int`, `status: CardStatus` (tâm chữ "Tổng Tấn Công" của ô).
  - `def pick_candidate(cards: Sequence[RallyCard]) -> RallyCard | None`: bỏ `FULL` và `JOINED`; trả ô có `y` nhỏ nhất, hòa thì `x` nhỏ nhất; `None` khi không có.
  - `def spiral_moves(count: int) -> list[tuple[int, int]]`: `count` bước đi của khung nhìn trên map, mỗi bước là vector đơn vị `(dx, dy)` (dx > 0 là khung nhìn sang phải, dy > 0 là xuống). Xoắn ốc từ vị trí đầu: độ dài đoạn 1, 1, 2, 2, 3, 3, ... theo thứ tự phải, xuống, trái, lên, phải, ... (6 bước đầu: phải, xuống, trái, trái, lên, lên). `count <= 0` → `[]`.
  - `class RejoinGate`: `__init__(self, cooldown_seconds: float)`; `may_enter(self, megaphone_visible: bool, now: float) -> bool` (đúng khi loa hiện và chưa từng vào, hoặc `now - lần vào cuối >= cooldown`); `entered(self, now: float) -> None`.

- [ ] **Step 1: Write the failing tests** — `test_pick_candidate_skips_full_and_joined`, `test_pick_candidate_takes_topmost_open_or_waiting` (ô WAITING y=300 và OPEN y=900 → ô y=300), `test_pick_candidate_none_when_all_taken` và rỗng → `None`, `test_gate_first_entry_needs_megaphone` (loa tắt → False, hiện → True), `test_gate_blocks_until_cooldown` (`entered(100)`; `may_enter(True, 159)` False, `may_enter(True, 160)` True với cooldown 60), `test_gate_zero_cooldown`, `test_spiral_first_moves` (`spiral_moves(6) == [(1,0),(0,1),(-1,0),(-1,0),(0,-1),(0,-1)]`), `test_spiral_length_and_empty` (`len(spiral_moves(24)) == 24`, `spiral_moves(0) == []`), `test_spiral_never_revisits` (cộng dồn 24 bước từ (0,0): không vị trí nào lặp lại và vị trí đầu (0,0) không bị quay về).
- [ ] **Step 2: Run** `uv run pytest src-python/tests/games/clash_of_critters/test_rally_logic.py -q` → FAIL.
- [ ] **Step 3: Implement** theo chữ ký trên; docstring Google style (module `games/` được miễn D101-D103 nhưng nên có một dòng).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: card choice and rejoin gate of the auto rally`.

### Task 3: Template và ảnh mẫu

**Files:**
- Create: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/templates/` các file: `rally_megaphone.png`, `rally_map_close.png`, `rally_card_title.png`, `rally_status_full.png`, `rally_status_joined.png`, `rally_status_waiting.png`, `rally_join_button.png`, `rally_pending_button.png`
- Create: `src-tauri/src-python/tests/games/clash_of_critters/data/rally-1.png` … `rally-6.png` (sao chép từ `docs/superpowers/rally/`)
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_rally_templates.py`

**Interfaces:**
- Produces: các hằng tên file ở `rally.py` (khai báo ở Task 4) trùng đúng tên trên. Nguồn cắt: megaphone ← rally-1 (cắt riêng hình loa trong bong bóng trên nút Săn Vàng, khoảng (385-480, 1670-1760)); map_close ← rally-2 (X ở (540, 1845)); card_title ← rally-3 hoặc rally-2 (chữ xanh lơ "Tổng Tấn" của dòng đầu, không gồm avatar); status_full ← rally-3 ("Đã đầy"); status_joined ← rally-4 ("Đã tham gia"); status_waiting ← rally-4 ("Đang chờ"); join_button ← rally-5 (chữ "Tham gia"); pending_button ← rally-6 (chữ "Chờ chấp thuận"). Tọa độ cắt do người làm đo trên ảnh, theo cách `test_dojo_templates.py` đang làm.

- [ ] **Step 1: Write the failing test** — theo mẫu `test_dojo_templates.py`: mỗi template khớp ảnh nguồn của nó với độ tin cậy ≥ ngưỡng mặc định của `Game` (`default_threshold`); và các cặp phải phân biệt được: `rally_status_full` không khớp rally-4, `rally_status_joined` không khớp rally-3, `rally_join_button` không khớp rally-6, `rally_pending_button` không khớp rally-5, `rally_card_title` khớp đúng 2 chỗ trong rally-3 và 2 chỗ trong rally-4, `rally_megaphone` không khớp rally-2.
- [ ] **Step 2: Run** `uv run pytest src-python/tests/games/clash_of_critters/test_rally_templates.py -q` → FAIL (thiếu file).
- [ ] **Step 3: Cắt template bằng script ngoài repo** (ở scratchpad) từ ảnh 1080x1920 và lưu vào `templates/`; chỉnh vùng cắt tới khi test ở Step 1 qua. Ghi vùng cắt vào comment cạnh hằng tên ở Task 4 (như `main.py` đang làm).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: templates and sample screens of the auto rally`.

### Task 4: Vòng lặp `RallyMixin`

**Files:**
- Modify: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/rally.py`
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_rally_flow.py`

**Interfaces:**
- Consumes: `RallyCard`, `CardStatus`, `pick_candidate`, `spiral_moves`, `RejoinGate` (Task 2); các tên template (Task 3); `RallySettings` (Task 1); từ `main.py` (khai báo trong lớp bot): `_open_pinball_screen()`, `_tap_common_button() -> bool`; từ `Game`: `get_screenshot`, `find_any_template`, `find_all_template_matches`, `wait_for_any_template`, `tap`.
- Produces: hằng `RALLY_MEGAPHONE`, `RALLY_MAP_CLOSE`, `RALLY_CARD_TITLE`, `RALLY_STATUS_FULL`, `RALLY_STATUS_JOINED`, `RALLY_STATUS_WAITING`, `RALLY_JOIN_BUTTON`, `RALLY_PENDING_BUTTON` (tên file), `RALLY_MAP_CLOSE_POINT = Point(540, 1845)`, `RALLY_BACK_POINT = Point(85, 1800)`, `HUNT_TAB_POINT` (tâm nút Săn Vàng đo trên rally-1, khoảng (540, 1800)); `class RallyMixin` với:
  - `_auto_rally(self) -> None`: vòng lặp chính (đầu lệnh: mở pinball, bấm X nếu đang ở map; sau đó mỗi `poll_seconds` kiểm tra loa qua `RejoinGate.may_enter`; dừng với log cảnh báo khi không nhận ra màn nào quá `idle_limit_seconds`).
  - `_rally_visit(self) -> None`: một lần vào map: tap `HUNT_TAB_POINT`, chờ `RALLY_MAP_CLOSE` (timeout `screen_timeout_seconds`), `_find_rally_card()`, tap ô tìm được, xử lý màn tham gia, rồi luôn kết thúc bằng X và chờ về pinball.
  - `_find_rally_card(self) -> RallyCard | None`: đọc ô ở màn hiện tại; nếu `pick_candidate` trả `None`, lần lượt với mỗi bước của `spiral_moves(max_scroll_steps)` gọi `_scroll_map(move)` rồi đọc lại; trả ứng viên đầu tiên tìm được, hoặc `None` sau khi hết bước (`max_scroll_steps == 0` → không vuốt).
  - `_scroll_map(self, move: tuple[int, int]) -> None`: vuốt bằng `self.device.swipe(Point, Point, duration=RALLY_SWIPE_SECONDS)` để khung nhìn đi theo `move` (kéo nội dung ngược hướng `move`): khoảng cách `RALLY_SWIPE_DX` ngang / `RALLY_SWIPE_DY` dọc (dưới một màn hình để các lần nhìn chồng lấn nhau), tâm vuốt ở giữa vùng map, điểm đầu và cuối nằm trong vùng không có nút che; rồi `sleep(RALLY_SCROLL_SETTLE_SECONDS)` để map đứng yên. Giá trị các hằng số do người làm đo trên ảnh rally-2..4 (vùng map y khoảng 110-1780) và kiểm tra lại ở Task 5.
  - `_read_rally_cards(self) -> list[RallyCard]`: mọi `RALLY_CARD_TITLE` trên một ảnh chụp; với mỗi ô, `find_any_template([FULL, JOINED, WAITING], crop_regions=<vùng ngay dưới tiêu đề, tính bằng px>, screenshot=ảnh)` cho ra `CardStatus` (không khớp → `OPEN`). Vùng nhãn đo trên rally-3/4 (nhãn nằm khoảng 60-130 px dưới đỉnh chữ tiêu đề).
  - `_rally_join_screen(self) -> None`: chờ `RALLY_JOIN_BUTTON` hoặc `RALLY_PENDING_BUTTON`; "Tham gia" → tap, rồi chờ nút đổi (hoặc hết timeout) rồi tap `RALLY_BACK_POINT`; "Chờ chấp thuận" → tap `RALLY_BACK_POINT`; hết timeout không thấy nút nào → tap `RALLY_BACK_POINT`.

- [ ] **Step 1: Write the failing tests** — theo mẫu `test_badge_dojo_flow.py` (lớp `_RallyBot(RallyMixin)` tạo bằng `object.__new__`, `settings` là `SimpleNamespace(rally=RallySettings())` với timeout nhỏ, các hàm thiết bị là `MagicMock`, `sleep` được patch). Mỗi test kiểm tra danh sách điểm tap theo thứ tự:
  - `test_read_rally_cards_classifies_sample_screens`: dùng `data/rally-3.png` (một "Đã đầy" + một ô không nhãn... đúng theo ảnh) và `data/rally-4.png` ("Đang chờ" + "Đã tham gia") với bot thật chạy template trên ảnh (không mock matcher): kiểm tra `status` từng ô.
  - `test_visit_joins_waiting_card_then_closes`: có ô WAITING và màn tham gia hiện "Tham gia" → tap ô, tap nút, tap `RALLY_BACK_POINT`, tap `RALLY_MAP_CLOSE_POINT`.
  - `test_visit_pending_screen_goes_back_without_tapping_button` (Review Focus 2): màn tham gia hiện "Chờ chấp thuận" → chỉ tap ô, `RALLY_BACK_POINT`, X.
  - `test_visit_without_candidates_only_closes` (Review Focus 1): toàn FULL/JOINED, hoặc không có tiêu đề → chỉ tap X.
  - `test_visit_unknown_join_screen_times_out_then_backs_out` (Review Focus 3): không thấy nút nào → `RALLY_BACK_POINT` rồi X.
  - `test_find_card_scrolls_until_candidate_found`: ba lần đọc đầu không có ứng viên, lần thứ tư có → đúng 3 lần `_scroll_map` với ba bước đầu của `spiral_moves`, trả ô tìm được, không vuốt thêm (Review Focus 6).
  - `test_find_card_gives_up_after_max_scroll_steps`: không lần đọc nào có ứng viên, `max_scroll_steps=4` → đúng 4 lần vuốt, trả `None`; sau đó `_rally_visit` chỉ tap X.
  - `test_find_card_no_scroll_when_zero_steps` (Review Focus 6): `max_scroll_steps=0` → không vuốt, đọc đúng một lần.
  - `test_scroll_map_swipes_against_move_inside_map_area`: với `move=(1, 0)` điểm đầu có x lớn hơn điểm cuối (kéo nội dung sang trái), mọi tọa độ nằm trong vùng map (không đè lên nút), y không đổi; tương tự cho `(0, 1)`, `(-1, 0)`, `(0, -1)`.
  - `test_auto_rally_waits_for_cooldown` (Review Focus 4): loa luôn hiện, `monotonic` được giả; `_rally_visit` được gọi lần 2 chỉ sau ≥ `rejoin_cooldown_seconds`.
  - `test_auto_rally_closes_map_left_open` (Review Focus 5): X của map thấy ở đầu lệnh → tap `RALLY_MAP_CLOSE_POINT` trước khi chờ loa.
  - `test_auto_rally_stops_when_idle`: không màn nào nhận ra quá `idle_limit_seconds` → hàm trả về, không ném lỗi.
  - `test_auto_rally_taps_common_buttons`: `_tap_common_button` trả True thì vòng lặp không đếm là idle.
- [ ] **Step 2: Run** `uv run pytest src-python/tests/games/clash_of_critters/test_rally_flow.py -q` → FAIL.
- [ ] **Step 3: Implement** `RallyMixin` theo các chữ ký trên. Log tiếng Anh một dòng cho mỗi bước chính ("Megaphone seen, opening the map.", "Joining the rally.", "Waiting for approval, going back.", ...), như `badge_dojo.py`. Dùng `time.monotonic` / `sleep` từ `time` (để test patch được).
- [ ] **Step 4: Run** `test_rally_flow.py` và `test_rally_logic.py` → PASS.
- [ ] **Step 5: Commit** `feat: auto rally loop`.

### Task 5: Đăng ký lệnh, tài liệu, kiểm tra thật

**Files:**
- Modify: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/main.py` (import `RallyMixin`, thêm vào danh sách cơ sở của `ClashOfCritters`, thêm lệnh)
- Modify: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/CLAUDE.md` (bảng Command Categories + mục template của rally)
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_rally_command.py`

**Interfaces:**
- Consumes: `RallyMixin._auto_rally` (Task 4).
- Produces: `ClashOfCritters.auto_rally(self) -> None` với `@register_command(gui=GUIMetadata(label="Tự Động Tổng Tấn Công", category="Events", tooltip=...))`; thân hàm: `open_eyes(device_streaming=False)`, `_open_pinball_screen()`, `_auto_rally()`.

- [ ] **Step 1: Write the failing test** — `test_auto_rally_is_registered_in_events`: lệnh `auto_rally` có trong registry với `category == "Events"` và label trên (theo mẫu `test_auto_battle_command.py`); `test_auto_rally_opens_pinball_first`: với bot mock, `_open_pinball_screen` được gọi trước `_auto_rally`.
- [ ] **Step 2: Run** `uv run pytest src-python/tests/games/clash_of_critters/test_rally_command.py -q` → FAIL.
- [ ] **Step 3: Implement** lệnh và cập nhật `CLAUDE.md` (một dòng bảng, một đoạn ngắn: template, điểm tap, cooldown chống vào lại ô vừa tham gia, cuộn map xoắn ốc tối đa `max_scroll_steps` lần, v1 chưa có màn nhiều người, field mới chỉ hiện sau khi reset settings của profile cũ, cần bản vá hoặc build mới).
- [ ] **Step 4: Run** các file test của tính năng: `test_rally_settings.py test_rally_logic.py test_rally_templates.py test_rally_flow.py test_rally_command.py` → tất cả PASS; báo số test pass. Chạy `uvx ruff check --fix` và `uvx ruff format` từ gốc repo.
- [ ] **Step 5a: Kiểm tra vuốt trên máy thật (hỏi người dùng trước, vì lệnh này vuốt map)**: ở màn map Săn Vàng, chạy thử một lần `_scroll_map` cho từng hướng và chụp màn trước/sau để xác nhận map dịch đúng khoảng và hướng, vuốt không mở nhầm ô hay nút, và khung nhìn chồng lấn đủ để không bỏ sót ô; chỉnh `RALLY_SWIPE_*` nếu cần. Nếu chưa có thiết bị thì ghi rõ trong báo cáo cuối rằng phần này chưa kiểm tra.
- [ ] **Step 5b: Kiểm tra thật (chỉ đọc, theo mục Emulator Checks của CLAUDE.md gốc)**: tự kiểm tra MuMu/adb/game đang chạy; chụp màn pinball và màn trại để xác nhận loa có hiện trên cả hai (nếu camp không có loa thì ghi rõ trong `CLAUDE.md` rằng bot chỉ canh ở pinball). Mọi lệnh tap/chạy thật `auto_rally` phải hỏi người dùng trước.
- [ ] **Step 6: Commit** `feat: auto rally command`.

## Self-Review (đã chạy)

- Spec coverage: luồng 1-7, chống kẹt, settings (cả `max_scroll_steps`), cuộn map, chống vào lại bằng cooldown đều có task. Điều khoản "loa tắt rồi bật lại" của spec được gộp vào cooldown: `RejoinGate` chỉ cần loa hiện và đã hết cooldown (đây là chọn lựa của plan, đơn giản hơn spec; người dùng sẽ thấy nó trong danh sách quyết định).
- Kiểu và tên: `RallyCard`, `CardStatus`, `pick_candidate`, `spiral_moves`, `RejoinGate` định nghĩa ở Task 2 và dùng đúng tên ở Task 4; các hằng template ở Task 3 trùng Task 4.
- Review Focus 1-6 đều có test ở task chủ.
