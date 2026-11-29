# Tự Động Tham Gia Tổng Tấn Công (auto join rally) — thiết kế

Ngày: 2026-11-29. Game: Clash of Critters (1080x1920). Ảnh tham chiếu: `docs/superpowers/rally/rally-1..6.png`.

## Mục đích

Người chơi không phải canh Tổng Tấn Công của liên minh. Bot đứng yên ở màn pinball hoặc trại, thấy chiếc loa trên nút "Săn Vàng" thì tự vào map, tham gia một ô Tổng Tấn Công còn chỗ, rồi về lại.

## Mục tiêu / không phải mục tiêu

Mục tiêu:

- Một lệnh mới `auto_rally` (nhãn "Tự Động Tổng Tấn Công", category `Events`) chạy liên tục tới khi người dùng dừng.
- Chỉ tham gia ô còn chỗ; không bao giờ kẹt ở một màn hình.

Không làm (v1):

- Màn nhiều người cùng tổng tấn công một ô (rally-5 mở rộng): người dùng sẽ bổ sung ảnh sau.
- Chọn đội hình, bấm "Đội Hình".

Đã thêm theo yêu cầu của người dùng (2026-11-29): cuộn map Săn Vàng để tìm ô Tổng Tấn Công ngoài màn hình (xem bước 4).

Anti-goal: vào lại đúng ô vừa tham gia nhiều lần liên tiếp.

## Luồng

1. `open_eyes(device_streaming=False)`. Đầu lệnh `_open_pinball_screen()` như mọi lệnh Events: đứng ở pinball hoặc trại.
2. **Chờ loa:** polling mỗi `poll_seconds` tìm `rally_megaphone.png` trên nút Săn Vàng (rally-1). Chưa thấy thì ở yên. Bấm các nút chung (`_tap_common_button`) nếu hiện.
3. **Vào map:** tap nút Săn Vàng, chờ map (nhận qua X dưới cùng `rally_map_close.png`, X ở (540, 1845)).
4. **Chọn ô:** tìm mọi chữ "Tổng Tấn Công" (`rally_card_title.png`, nhiều kết quả). Với mỗi ô, xét vùng ngay dưới tiêu đề:
   - nhãn "Đã đầy" (`rally_status_full.png`) hoặc "Đã tham gia" (`rally_status_joined.png`): bỏ qua;
   - nhãn "Đang chờ" (`rally_status_waiting.png`) hoặc không nhãn: ứng viên (rally-2 là ô không nhãn; rally-4 là "Đang chờ").
   
   Ứng viên đầu tiên (từ trên xuống) được tap.
   
   **Cuộn map (quyết định của mình, người dùng chỉ yêu cầu "làm luôn cuộn map"):** nếu màn hiện tại không có ứng viên, bot vuốt map theo đường xoắn ốc quanh vị trí ban đầu (phải, xuống, trái x2, lên x2, phải x3, ...), mỗi lần vuốt dịch map khoảng một màn hình trừ phần chồng lấn, chờ map đứng yên rồi đọc lại các ô. Dừng khi tìm thấy ứng viên hoặc đã vuốt `max_scroll_steps` lần. Không có cách biết map hết ở đâu nên số bước bị chặn bằng setting. Vuốt bắt đầu và kết thúc trong vùng giữa màn hình, tránh các nút che (bảng xếp hạng bên phải, cột trái, thanh dưới). Không có ứng viên sau khi cuộn hết: sang bước 7.
5. **Màn tham gia** (rally-5/6): thấy "Tham gia" (`rally_join_button.png`, nút xanh): tap. Thấy "Chờ chấp thuận" (`rally_pending_button.png`, nút xám): không tap nút, tap mũi tên quay lại (85, 1800). Tap "Tham gia" xong thì chờ màn đổi sang "Chờ chấp thuận" hoặc trạng thái đã tham gia, rồi cũng tap mũi tên quay lại.
6. Về map thì làm tiếp bước 7.
7. **Thoát:** tap X (540, 1845), chờ pinball hoặc trại (`pinball_tab.png` / `camp_tab.png`). Ghi thời điểm; không vào lại Săn Vàng trước `rejoin_cooldown_seconds` kể từ lúc đó, và chỉ khi loa đã tắt rồi bật lại hoặc đã hết cooldown. Quay về bước 2.

## Chống kẹt

- Mỗi màn có timeout (`screen_timeout_seconds`); quá hạn thì tap X (từ map) hoặc mũi tên (từ màn tham gia) rồi sang bước 7.
- Màn không nhận ra liên tục quá `idle_limit_seconds`: dừng, log cảnh báo.

## Settings (`RallySettings`, `settings.py`)

| Field | Mặc định | Ý nghĩa |
| --- | --- | --- |
| `poll_seconds` | 2 | Chu kỳ kiểm tra loa |
| `rejoin_cooldown_seconds` | 60 | Nghỉ sau mỗi lần vào map |
| `screen_timeout_seconds` | 15 | Chờ tối đa một màn |
| `idle_limit_seconds` | 300 | Dừng khi không nhận ra màn nào |
| `max_scroll_steps` | 8 | Số lần vuốt tối đa để tìm ô trong một lần vào map (0 = không cuộn) |

Field mới chỉ hiện trong profile cũ sau khi reset/sửa settings (như các setting khác).

## Cách làm (đã chọn: C — kết hợp)

Các cách đã cân nhắc: A chỉ template (nhãn đè lên avatar khó cắt, dễ nhầm), B chỉ OCR (chữ nhỏ, chậm, dễ đọc sai), **C**: template cho màn và nút cố định; vị trí ô tìm bằng chữ "Tổng Tấn Công"; nhãn trạng thái là template nhỏ chỉ khớp trong vùng dưới từng ô. Người dùng giao phần "how" cho mình nên C là quyết định của mình, không phải thứ họ đã duyệt từng chi tiết.

- Code mới trong `games/clash_of_critters/rally.py` (`RallyMixin`, giống `BadgeDojoMixin`); `ClashOfCritters` kế thừa thêm và có lệnh `auto_rally`.
- Các hàm thuần (chọn ứng viên từ danh sách ô và nhãn; quyết định cooldown) tách riêng để test không cần thiết bị.
- Template cắt từ ảnh thật 1080x1920 (không dùng ảnh thu nhỏ), lưu ở `templates/`; chiếc loa cắt bỏ phần động.

## Để người xây quyết

- Kích thước vùng nhãn dưới tiêu đề ô và tọa độ cắt template (đo trên ảnh rally-1..6).
- Ngưỡng khớp template cho từng nhãn.
- Cách nhận ra "đã tham gia xong" sau khi tap "Tham gia" (cùng lúc với màn đổi nút).
- Cập nhật `CLAUDE.md` của game (bảng lệnh + mục template) và test cho phần quyết định thuần.

## Rủi ro đã biết

- Ô "Đang chờ" sau khi tham gia có thể vẫn hiện "Đang chờ": giải quyết bằng cooldown ở bước 7.
- Cuộn map: chưa biết map có kích thước bao nhiêu, vuốt có thể kéo nhầm lên một ô hoặc nút; khoảng cách vuốt và vùng vuốt an toàn phải được kiểm tra trên máy thật. Ô nằm ngoài vùng xoắn ốc sẽ không thấy.
- Chưa có ảnh màn "Tham gia" khi nhiều người cùng một ô; ảnh rally-5/6 là hai bố cục khác nhau (1/8 với nút xanh, 6/12 với nút xám "Chờ chấp thuận").
