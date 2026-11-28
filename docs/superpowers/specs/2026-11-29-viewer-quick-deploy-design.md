# Nút "Triển khai nhanh" trong cửa sổ Đội Hình Mẫu

Quy mô: thay đổi nhỏ. Trạng thái: chờ duyệt.

## Ý định

Người dùng đang đứng ở màn hình chuẩn bị chiến đấu, xem một đội hình trong cửa sổ
"Đội Hình Mẫu" và muốn đưa đúng đội hình đang chọn vào game bằng một cú bấm, không
cần chạy auto battle.

## Mục tiêu

- Nút trong cửa sổ viewer, chế độ chiến đấu thường, xếp đội hình đang hiển thị
  (`current`, theo `formationIndex`) bằng `QuickDeployer`.
- Báo kết quả ngay trong cửa sổ: "đã xếp n/N quân", hoặc lý do không làm được.

## Không làm (non-goals)

- Chế độ Võ Đường: `QuickDeployer.cell_for` chỉ hỗ trợ lưới 5x5 (`UnsupportedLayout`).
  Nút ẩn ở chế độ dojo.
- Không kéo thả dự phòng. Quick deploy lỗi thì chỉ báo lỗi, người dùng tự kéo.
- Không phát hiện auto battle đang chạy. Hai bên cùng patch RAM có thể va nhau, người
  dùng tự tránh.

## Ràng buộc

- Nút gửi thao tác thật (ghi RAM game, chạm màn hình), khác với viewer hiện tại chỉ chụp
  màn hình. Chỉ bấm khi chắc game đang ở màn chuẩn bị.
- Nút mới cần build lại cả app. Patch zip chỉ mang phần Python.
- Quy tắc repo: docstring Google, không literal "ma thuật", `time.monotonic`, ruff từ
  gốc repo; mỗi lỗi sửa có test hồi quy; chỉ chạy các file test liên quan.

## Các hướng đã cân nhắc

- **A (đã chọn):** lệnh PyTauri mới chạy trong tiến trình app, dựng `QuickDeployer` từ
  `AdbController`. Đơn giản, bấm là chạy, không dựa vào tác vụ nền.
- B: chạy như một tác vụ bot có đối tượng `Game` (đọc bộ đếm sẵn, có kéo thả dự phòng).
  Bị loại: phải sinh tiến trình riêng qua `start_task`/`stop_task`, chậm, dễ đụng auto
  battle.

## Thiết kế (phần đã quyết)

- Lệnh `quick_deploy_formation` trong `__main__.py`, cạnh `get_formation_view`, cùng kiểu
  `tauri_profile_aware_command` + executor. Body: `ProfileContext` + `units`
  (`row`, `col`, `tatari_id` của đội hình đang chọn; viewer đã có sẵn các giá trị này).
- Logic nằm trong module mới `formation_deploy.py` (cạnh `formation_view.py`), hàm trả về
  một response pydantic có `status`, `count`, `needed`:
  `ok`, `partial` (bộ đếm < needed), `unverified` (không đọc được bộ đếm sau khi bấm),
  `no_device`, `not_on_preparation`, `unsupported`, `failed`.
- Dựng `QuickDeployer(shell, press_quick_deploy, read_deployed_count, state_dir=...)`:
  shell qua adb của `AdbController`, bấm `(390, 1800)` cộng `vertical_offset` như
  `deploy._get_quick_deployer`, bộ đếm đọc bằng OCR vùng `BATTLE_LAYOUT.counter_box`
  trên ảnh chụp (cùng mẫu `_COUNTER_PATTERN` của `deploy._read_deployed_count`).
- Kiểm tra trước khi patch (lựa chọn của tôi): đọc bộ đếm "Đã triển khai" một lần. Không
  đọc được thì trả `not_on_preparation` và không ghi gì, không chạm gì, để nút không
  bấm bừa vào (390, 1800) ở màn khác.
- Lỗi `QuickDeployError`/`UnsupportedBuild` map sang `unsupported`/`failed` kèm thông
  điệp; `QuickDeployer` tự khôi phục code gốc.
- Giao diện: nút "Triển khai nhanh" ở thanh điều hướng đội hình của
  `formation-viewer/+page.svelte`, hiện khi `mode === "battle"` và có `current`; vô hiệu
  khi đang chạy; thông báo kết quả cạnh nút; thêm chuỗi vào `src/lib/i18n/vn.json` (và các
  file i18n khác nếu có); thêm lệnh vào `src/client/apiClient.ts` và `_apiTypes.d.ts`
  (cách sinh như các lệnh hiện có).
- Test: pytest cho `formation_deploy.py` với shell/tap/bộ đếm giả (các nhánh `ok`,
  `partial`, `unverified`, `not_on_preparation`, `unsupported`); `pnpm check` cho
  phần Svelte.

## Để builder quyết

Tên hàm/trường chính xác, cách lấy shell từ `AdbController`, văn bản thông báo tiếng
Việt, vị trí chính xác của nút trong thanh điều hướng.
