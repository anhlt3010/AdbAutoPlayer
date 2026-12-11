# API endpoints

Base URL: `http://localhost:8000` (production: `https://<domain>`). Dữ liệu trả về là JSON UTF-8.

- **Xác thực:** mọi route `/api/*` **trừ `GET /api/health` và `GET /api/auth/config`** (client id OAuth công khai) cần header `Authorization: Bearer lta-coc-...` (API key của một user, lấy ở trang Profile của web). Không có cookie, không có `/api/login`. `/images/*`, `/robots.txt`, `/sitemap.xml` vẫn công khai.
- Quyền theo role của chủ key (xem "Phân quyền"). Role và cờ `blocked` được đọc từ DB mỗi request nên đổi role/block/tạo lại key có hiệu lực ngay.
- Body request tối đa **1 MB** (quá → `413`); riêng `/api/admin/replace`, `/api/admin/formations` (thêm hàng loạt) và `/api/admin/queue` tối đa **64 MB**.
- Dữ liệu nằm trong PostgreSQL; mọi ghi có hiệu lực ngay, không có bước đồng bộ nào khác.
- Đặc tả máy đọc được: [`openapi.json`](openapi.json) (OpenAPI 3.0.3, các route dành cho bot/script, không gồm route chỉ dành cho web). Sửa route thì cập nhật cả file này lẫn `openapi.json`.

## Mã lỗi chung

| Mã | Ý nghĩa |
|----|---------|
| 400 | JSON hỏng / thiếu hoặc sai kiểu field / tên stage trong URL không hợp lệ (GET) / body `/api/admin/*` sai hình dạng |
| 401 | Thiếu hoặc sai API key (`{"error": "login required"}`) |
| 403 | Key hợp lệ nhưng role không đủ (`{"error": "forbidden"}`), hoặc user bị chặn (`{"error": "blocked"}`) |
| 404 | Không có dữ liệu / route không tồn tại / id user hoặc đội hình không có |
| 409 | Xung đột: thao tác admin lên chính mình, hạ/xóa admin cuối cùng, hoặc sửa đội hình thành bản trùng (xem mục Admin) |
| 413 | Body quá lớn |
| 422 | Dữ liệu ghi không hợp lệ (body: `{"error": "..."}`) |
| 429 | Đăng nhập Google quá 20 lần / 10 phút theo IP (route chỉ dành cho web) |
| 503 | Không kết nối được PostgreSQL (`{"error": "db unavailable"}`) |

Lỗi luôn có dạng `{"error": "mô tả"}`.

## Quy ước dữ liệu

- `stage` dạng `<chapter>-<số>`, không có số 0 đứng đầu, ví dụ `5-7`, `15-50`. Dojo: `<dojo>-<số>`, ví dụ `2-1`.
- `element` (dojo) là một trong `fire`, `grass`, `lightning`, `rock`, `water`.
- Bàn 5x5: `row` 1 là hàng đầu (phía địch), `col` 1 là cột trái.
- `evolution_id` lấy từ `/api/tatari`, ví dụ `water-1-2`; bản glitter có hậu tố `g`, ví dụ `water-3-4g`. Tier, tên, glitter do server tự điền.
- `source` của đội: `critterformations`, `tatadex`, `tatadex-community` (dữ liệu có sẵn), `manual` (thêm tay qua API/web), `tatadex-image` (map từ ảnh). Với `/api/admin/*` `source` là chuỗi tùy ý nhưng chỉ `manual` và `tatadex-image` được giữ lại khi crawl thay dữ liệu (xem `keep_sources`).

## Phân quyền

Role: `user` < `editor` < `admin` (role cao gồm role thấp). `blocked` là cờ riêng: user bị chặn nhận `403` ở mọi route.

| Việc | user | editor | admin | service (web, không phiên) |
|---|---|---|---|---|
| GET stages / dojo / tatari | có | có | có | có |
| Thêm đội hình (`POST .../formations`) | có | có | có | không |
| Mapper: GET/POST `/api/queue*` | không | có | có | không |
| `/api/admin/{replace,formations,queue}` (script crawl/imgmap) | không | không | có | không |
| Quản lý user, sửa/xóa đội hình (`/api/admin/*` còn lại) | không | không | có | không |
| Profile (xem/tạo lại key của mình) | có | có | có | không |

"service" là web Next.js gọi bằng `TATA_SERVICE_TOKEN` (xem dưới); bot/script luôn dùng API key của một user. Crawler (`build.py`, `build_dojo.py`, `import_community.py`...) cần key **admin**; `imgmap/queue.py` cần editor trở lên; `build_zip.py` chỉ đọc nên key nào cũng được.

## Cache (ETag)

Các GET dữ liệu công khai (`/api/stages`, `/api/stages/<stage>`, `/api/dojo`, `/api/dojo/<hệ>/<stage>`, `/api/tatari`,
`/images/*`) trả header `ETag` (hash SHA-256 của body, dạng `"<32 hex>"`).

- Gửi lại `If-None-Match: "<etag>"` (hỗ trợ danh sách, `W/` và `*`): nếu dữ liệu không đổi server trả `304 Not Modified`,
  không có body, vẫn kèm `ETag`.
- Dữ liệu API có `Cache-Control: no-cache`: được lưu nhưng phải hỏi lại server bằng `If-None-Match` mỗi lần dùng (rẻ, chỉ 304).
  `/images/*` giữ `max-age=604800`.
- Không có ETag: `/api/health`, `/api/me`, `/api/profile`, `/api/queue`, mọi POST và mọi lỗi.
- Đội mới thêm làm đổi ETag của stage đó (và `/api/stages` nếu có stage mới); `/api/tatari` đổi khi cập nhật `tatari_db`.

Ví dụ bot: lưu `ETag` cùng body; lần sau gửi `If-None-Match`; `304` thì dùng bản đã lưu, `200` thì thay bản lưu và ETag mới.

---

## Đọc dữ liệu

### `GET /api/health`
Kiểm tra server sống **và** truy cập được PostgreSQL (chạy `SELECT 1`). → `200 {"ok": true}`; nếu DB không trả lời → `503 {"error": "db unavailable"}` (healthcheck của compose dùng route này, nên container `tata` bị đánh dấu unhealthy khi DB hỏng).

### `GET /api/stages`
Danh sách stage story có dữ liệu, sắp theo số. → `200 ["1-1", "1-2", ..., "15-50"]`

### `GET /api/stages/<stage>`
Nội dung file stage (endpoint chính cho bot). → `200`:

```json
{
  "chapter": 5,
  "stage": "5-7",
  "shared_with": "5-7 – 5-8",
  "formations": [
    {"source": "critterformations", "level": 95, "units": [
      {"row": 1, "col": 2, "tatari_id": "water-1", "evolution_id": "water-1-2",
       "name": "Boldclaw", "tier": 2, "glitter": false}
    ]}
  ]
}
```

`formations` có thứ tự: bot thử lần lượt, đội trước thua thì thử đội kế. `level` có thể `null`.
Lỗi: `404` chưa có file, `400` tên stage sai (vd `../x`, `01-1`).

### `GET /api/dojo`
Dojo có dữ liệu theo hệ. → `200 {"water": ["2-1", "2-2"], "fire": ["1-1"]}`

### `GET /api/dojo/<element>/<stage>`
Ví dụ `/api/dojo/water/2-1`. → `200`:

```json
{
  "element": "water",
  "dojo": 2,
  "stage": "2-1",
  "shared_with": "2-1 – 2-2",
  "formations": [{"source": "critterformations", "units": [ ... ]}]
}
```

Lỗi: `404`, `400` (element/stage sai).

`shared_with` luôn có: board dojo không có nhãn chung (dữ liệu cũ không có trường này) trả `shared_with` bằng chính `stage`.

### `GET /api/tatari`
Toàn bộ `tatari_db.json` (danh sách tatari, tiến hóa, glitter, đường dẫn ảnh dạng `images/<file>.png`).

### `GET /images/<file>`
Ảnh tatari (`/images/water-1-2.png`). `404` nếu không có.

### `GET /api/queue`
Cần role editor trở lên (`401` thiếu key, `403` không đủ role). Danh sách team chỉ có ảnh cần map (mỗi ảnh một mục) kèm trạng thái, theo thứ tự queue. Tham số tùy chọn `?chapter=<n>` (hoặc `none`) lọc một chapter. → `200`:

```json
[{"id": "miniapp-93e3…", "title": "主线 4-30", "images": ["https://tatadex.org/…"],
  "stages": ["4-30"], "level": null, "votes": 0, "url": "https://tatadex.org/teams/…/",
  "status": "pending", "mapped_stages": [], "mapped_units": [], "mapped_level": null,
  "review_note": "", "review_cells": []}]
```

`status`: `pending` | `review` | `done` | `skipped`. `mapped_stages`/`mapped_units`/`mapped_level`: dữ liệu đã lưu khi `done` hoặc nháp `review`; `review_note`, `review_cells`: ghi chú và các ô chưa chắc của nháp.

### `GET /api/queue/chapters`
Cần role editor trở lên. Số lượng theo chapter. → `200 [{"chapter": "4", "total": 120, "pending": 80, "review": 1, "done": 38, "skipped": 1}, ...]`

### `GET /api/me`
Cần key hợp lệ (mọi role). → `200 {"user": {"id", "email", "name", "avatar_url", "role"}}` (không chứa API key; `Cache-Control: no-store`). `401` nếu thiếu/sai key, `403` nếu bị chặn.

---

## Profile và đăng nhập Google

Tài khoản Google (bất kỳ tài khoản nào) đăng nhập **trên web** để có hồ sơ, role `user` và một API key dạng `lta-coc-` + 24 ký tự chữ/số. Trình duyệt chỉ nói chuyện với web Next.js (giữ cookie `tata_user`, không gửi tới Python); bot/script không đăng nhập mà dùng thẳng API key. Role cao hơn do admin gán (`server/set_role.py` hoặc màn hình admin). Bật đăng nhập bằng biến `TATA_GOOGLE_CLIENT_ID`; đây là biến bắt buộc (chưa đặt thì route Google trả `503`, không ai có user/API key).

### `GET /api/profile`
Cần role user trở lên. → `200 {"id", "email", "name", "avatar_url", "role", "api_key"}`.

### `POST /api/profile/regenerate-key`
Cần role user trở lên. Tạo key mới, key cũ mất hiệu lực ngay. → `200 {"api_key": "lta-coc-…"}`.

### `GET /api/auth/config`
Route **mở**, không cần xác thực (web dùng để dựng nút Google). → `200 {"google_client_id": "<id>" | null}`.

### Route chỉ dành cho web (khóa dịch vụ)

Hai route sau chỉ chấp nhận `Authorization: Bearer <TATA_SERVICE_TOKEN>` (khóa dùng chung giữa `tata` và `web`, tối thiểu 32 ký tự); API key của user nhận `401`. Chúng tồn tại cho ứng dụng web, **không dành cho bot**. Khi gọi bằng khóa dịch vụ, web có thể thêm header `X-User-Session: <token cookie>` để hành động thay user của phiên đó (header này chỉ được tin khi đi cùng khóa dịch vụ); khóa dịch vụ không kèm phiên chỉ đọc được dữ liệu công khai (stages, dojo, tatari).

- `POST /api/auth/google`: body `{"credential": "<Google ID token>"}` (chuỗi không rỗng, tối đa 4096 ký tự), bắt buộc `Content-Type: application/json` (`415` nếu thiếu). Xác minh token với Google (`aud`, `iss`, hạn, `email_verified`), tạo hoặc cập nhật user theo `sub` (không ghi đè `name` của user đã có), tạo phiên. → `200 {"user": {...}, "session": "<token>", "max_age": <giây>}`; web đặt token đó vào cookie `tata_user`. Lỗi: `400` credential sai, `401 {"error": "google token rejected"}`, `403` user bị chặn, `429` quá 20 lần / 10 phút theo IP (IP lấy từ `X-Forwarded-For` khi `TATA_TRUST_PROXY=1`), `502` Google lỗi, `503` chưa cấu hình `TATA_GOOGLE_CLIENT_ID`.
- `POST /api/auth/user-logout`: hủy phiên trong header `X-User-Session`. → `200 {"ok": true}`.

---

## Ghi dữ liệu (cần API key, role user trở lên; queue cần editor)

Quy tắc chung: đội mới luôn **thêm vào cuối** `formations`; sửa/xóa đơn lẻ chỉ có ở route admin (bên dưới). Đội trùng hoàn toàn (cùng tập `row, col, evolution_id`) với đội đã có trong stage đó bị bỏ qua (`duplicate`). Mỗi lần ghi là một transaction (hoặc ghi hết, hoặc không ghi gì).

Kiểm tra dữ liệu: `units` không rỗng, mỗi unit có `row`/`col` là số nguyên 1–5, không trùng ô, `evolution_id` là chuỗi có trong db.

### `POST /api/stages/<stage>/formations`
Thêm đội vào stage story (tạo file nếu chưa có). Body:

```json
{
  "level": 90,
  "units": [
    {"row": 1, "col": 2, "evolution_id": "water-1-2"},
    {"row": 2, "col": 3, "evolution_id": "water-3-4g"}
  ],
  "stages": ["5-8", "5-9"]
}
```

- `units`: bắt buộc.
- `level`: không bắt buộc (số nguyên hoặc bỏ trống).
- `stages`: không bắt buộc, các stage khác cùng nhận đội này (cộng thêm stage trên URL). Nếu **một** stage sai thì không stage nào được ghi.

→ `200`: `{"results": {"5-7": "added", "5-8": "duplicate"}}`. `source` ghi là `manual`.
Lỗi: `401`, `403`, `400` (JSON/field sai kiểu), `422` (stage/unit sai). Đội mới ghi `user_id` của chủ key.

```bash
curl -X POST https://<domain>/api/stages/5-7/formations \
  -H "Authorization: Bearer $TATA_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"level":90,"units":[{"row":1,"col":2,"evolution_id":"water-1-2"}]}'
```

### `POST /api/dojo/<element>/<stage>/formations`
Thêm đội vào dojo (tạo file nếu chưa có). Body: `{"level": null, "units": [...]}` (không có `stages`).
→ `200 {"result": "added"}` hoặc `{"result": "duplicate"}`. `source` là `manual`.

### `POST /api/queue/<team_id>`
Map một team ảnh. Body:

```json
{"status": "done", "stages": ["6-70", "6-71"], "level": 280,
 "units": [{"row": 1, "col": 1, "evolution_id": "fire-1-1"}]}
```

- `status`: `done`, `review` hoặc `skipped`.
- `done`: ghi đội vào từng stage trong `stages` với `source: "tatadex-image"`, rồi đánh dấu team đã map (cùng một transaction). Phải có `stages` hợp lệ và `units`.
- `review`: lưu nháp để người dùng xác nhận, không ghi đội hình. Nhận thêm `"note"` (chuỗi, tối đa 500 ký tự) và `"uncertain"` (danh sách ô dạng `"r3c5"`).
- `skipped`: chỉ đánh dấu bỏ qua; `stages`/`units` có thể rỗng.

→ `200 {"team_id": "...", "status": "done", "results": {"6-70": "added", "6-71": "duplicate"}}`
Lỗi: `401`, `403`, `404` (team_id lạ), `422` (stage/unit sai: team vẫn `pending`, không stage nào bị ghi).

---

## Admin (cần API key của user role admin)

Mọi route `/api/admin/*` chỉ nhận user role admin: `401` thiếu key, `403` không phải admin (khóa dịch vụ không kèm phiên admin cũng không vào được). Gồm hai nhóm: script crawl/import (`replace`, `formations`, `queue`; client `tatari_formations/tools/apiclient.py`, env `TATA_API_URL`, `TATA_API_KEY`) và quản lý user/đội hình cho màn hình admin của web. Body tối đa 1 MB (riêng `replace`/`formations`/`queue` 64 MB). Mỗi route là một transaction. Đội hình thêm qua `/api/admin/formations` mang `user_id` của admin gọi.

### Quản lý user

- `GET /api/admin/users?page=<n>` (mặc định 1, 50 user/trang, sắp theo `id`) → `200 {"users": [{"id", "email", "name", "avatar_url", "role", "blocked", "created_at", "last_login_at", "formations"}], "total": N}` (`formations` = số đội hình user đã đóng góp). `400` nếu `page` không phải số nguyên dương.
- `POST /api/admin/users/<id>` body `{"name"?, "role"?, "blocked"?}` (field nào gửi thì đổi field đó; `name` chuỗi không rỗng ≤ 200 ký tự, `role` ∈ `user|editor|admin`, `blocked` boolean) → `200 {"id", "email", "name", "avatar_url", "role", "blocked"}`. Block user xóa mọi phiên đăng nhập của họ.
- `POST /api/admin/users/<id>/regenerate-key` → `200 {"api_key": "lta-coc-…"}` (key cũ mất hiệu lực ngay).
- `POST /api/admin/users/<id>/delete-formations` → `200 {"deleted": <số đội hình đã xóa>}`.
- `POST /api/admin/users/<id>/delete` body `{"with_formations": false}` (mặc định `false`: giữ đội hình, `user_id` thành NULL; `true`: xóa kèm đội hình của user, cùng transaction) → `200 {"ok": true}`.

Lỗi: `404` id không có, `400` giá trị sai (role/name/blocked/`with_formations`), `409` khi: admin tự đổi role/`blocked` của chính mình, hạ role/block/xóa **admin cuối cùng** (còn đúng một admin không bị chặn), hoặc tự xóa mình. Các thao tác xóa không hoàn tác được.

### Quản lý đội hình

- `GET /api/admin/boards?scope=story|dojo&element=<hệ>&stage=<stage>` (`element` chỉ cho dojo, bỏ trống cho story) → `200 {"shared_with": "...", "formations": [{"id", "layer", "source", "level", "units", "user_id", "hidden"}]}`: mọi dòng của board theo `layer` rồi `id`, kể cả bản bị ẩn (`hidden: true` khi cùng đội hình đã có ở layer thấp hơn nên API đọc không trả). `404` board chưa có, `400` scope/element/stage sai.
- `POST /api/admin/formations/<id>/edit` body `{"units": [...], "level": <số|null>}` (validate như khi thêm; giữ nguyên `layer`/`source`/`user_id`) → `200 {"id", "layer", "source", "level", "units", "user_id"}`. `404` id không có, `422` units sai, `409` nếu trùng đội khác cùng board và layer.
- `POST /api/admin/formations/<id>/delete` → `200 {"ok": true}`, `404` id không có. Xóa một đội ở layer thấp có thể làm bản trùng ở layer cao hơn (đang ẩn) hiện ra.

Backup (`pg_dump`, `PRODUCTION.md` mục 8) trước khi xóa hàng loạt.

### Script crawl/import

### `POST /api/admin/replace`
Thay dữ liệu crawl (lớp 0) của các board bằng bản mới; đội có `source` trong `keep_sources` đang có sẵn ở lớp đó được giữ lại và xếp sau các đội mới. Đội thêm tay/map ảnh ở lớp ngoài (`manual`, `tatadex-image` được thêm qua API) không bị đụng: nếu trùng với đội crawl mới thì API trả bản crawl, bản ở lớp ngoài vẫn được giữ (ẩn khi đọc) và hiện lại nếu lần crawl sau không còn đội đó. Board chưa có thì được tạo. Body:

```json
{
  "scope": "story",
  "element": "",
  "keep_sources": ["manual", "tatadex-image"],
  "boards": [
    {"stage": "5-7", "shared_with": "5-7 – 5-8",
     "formations": [{"source": "critterformations", "level": 95,
                     "units": [{"row": 1, "col": 2, "evolution_id": "water-1-2"}]}]}
  ]
}
```

- `scope`: `story` (khi đó `element` là `""` hoặc bỏ trống) hoặc `dojo` (`element` là một trong `fire|grass|lightning|rock|water`).
- `keep_sources`: không bắt buộc, mặc định `["manual", "tatadex-image"]`; `[]` nghĩa là xóa hết.
- `boards` không rỗng, mỗi stage một lần; `shared_with` mặc định là chính `stage`; mỗi formation cần `source` (chuỗi), `units` hợp lệ như khi thêm, `level` có thể `null`.

→ `200 {"boards": 1, "formations": 1}` (số board và số formation mới ghi). Sai dữ liệu: `422 {"error": "..."}` và không có gì bị ghi; `scope`/`element`/`boards` sai hình dạng: `400`.

### `POST /api/admin/formations`
Thêm hàng loạt đội vào cuối các board (tạo board nếu chưa có), bỏ đội trùng. Dùng cho `import_community.py` và `merge_mappings.py`. Body:

```json
{
  "scope": "story",
  "element": "",
  "items": [
    {"stage": "5-7", "source": "tatadex-community", "level": 95, "shared_with": "5-7",
     "units": [{"row": 1, "col": 2, "evolution_id": "water-1-2"}]}
  ]
}
```

`source` bắt buộc; `source` là `manual` hoặc `tatadex-image` được xếp vào lớp ngoài tương ứng, các nguồn khác vào lớp 0. `shared_with` chỉ dùng khi board chưa tồn tại. → `200 {"added": 1, "duplicates": 0}`. Lỗi: `422` (stage/unit sai, không ghi gì), `400`.

```bash
curl -X POST https://<domain>/api/admin/formations -H "Authorization: Bearer $TATA_API_KEY" -H "Content-Type: application/json" \
  -d '{"scope":"dojo","element":"water","items":[{"stage":"2-1","source":"tatadex-image","units":[{"row":1,"col":1,"evolution_id":"water-7-1"}]}]}'
```

### `POST /api/admin/queue`
Nạp mục vào hàng đợi map ảnh. Body: `{"entries": [{"id": "team__1", "title": "...", "images": [...], "stages": [...], ...}], "replace": false}`. Mỗi mục cần `id` (chuỗi); các field còn lại giữ nguyên làm dữ liệu mục. `replace: false` (mặc định): chỉ thêm mục có `id` chưa có, giữ thứ tự. `replace: true`: xóa toàn bộ mục rồi nạp lại (tiến độ trong `queue_state` được giữ). → `200 {"added": 12, "total": 14951}`. `400` nếu `entries` không phải danh sách object có `id`.

Các route `/api/sync` và `/api/sync/status` (đồng bộ GitHub) **không còn tồn tại** (trả `404`): dữ liệu nằm trong PostgreSQL, không còn commit/push.

---

## Trang web

Server Python không còn phục vụ giao diện web (`/` và `/static/*` trả 404). Giao diện do ứng dụng Next.js riêng trong `web/` phục vụ (xem `README.md`, `PRODUCTION.md`).
