# Nhật ký thay đổi (Change Log)

Tài liệu này ghi lại toàn bộ các thay đổi được thực hiện đối với mã nguồn của dự án **Web Ký IPA**.

---

## [2026-05-23] - Khởi tạo môi trường & Anisette v3 Server (Giai đoạn 1)

### Thêm mới (Added)
- **Tạo cấu hình Docker**: Tạo file [docker-compose.yml](file:///home/phuc/my_prj/web_signer/docker-compose.yml) ở thư mục gốc để quản lý container chạy dịch vụ Anisette v3.

### Sửa đổi (Changed)
- **Cập nhật Docker Image**: Thay đổi tên image từ `dadoum/anisette-v3:latest` (trong bản quy trình gốc) thành `dadoum/anisette-v3-server:latest` do image cũ không tồn tại trên Docker Hub.
- **Thêm Volume để lưu trữ dữ liệu (Persistence)**: Thêm cấu hình volume `anisette-v3_data` ánh xạ vào `/home/Alcoholic/.config/anisette-v3/lib/` của container để bảo toàn dữ liệu máy ảo của Anisette qua các lần khởi động lại. Điều này giúp hạn chế việc Apple khóa tài khoản (Apple ID lock).

### Chi tiết file thay đổi:

#### [docker-compose.yml](file:///home/phuc/my_prj/web_signer/docker-compose.yml)
```yaml
services:
  anisette:
    image: dadoum/anisette-v3-server:latest
    container_name: anisette-v3
    ports:
      - "6969:6969"
    volumes:
      - anisette-v3_data:/home/Alcoholic/.config/anisette-v3/lib/
    restart: always

volumes:
  anisette-v3_data:
```

---

## [2026-05-24] - Khởi tạo Backend Rust & Module Đăng nhập Apple ID (2FA) (Giai đoạn 2)

### Thêm mới (Added)
- **Cấu hình Rust Backend**: Khởi tạo project `backend` và thêm cấu hình dependencies vào [Cargo.toml](file:///home/phuc/my_prj/web_signer/backend/Cargo.toml) (Axum, Tokio, SQLx, isideload, rustls, tower-http).
- **Lập trình API Login/2FA**: Viết mã nguồn [main.rs](file:///home/phuc/my_prj/web_signer/backend/src/main.rs) triển khai:
  - Cầu nối đồng bộ/bất đồng bộ để chuyển tiếp mã 2FA từ API web Axum vào closure đồng bộ của `isideload`.
  - Quản lý session lưu tạm thời trong bộ nhớ.
  - Endpoint `POST /api/auth/apple/login` nhận credentials và trả về session hoặc trạng thái `2fa_required`.
  - Endpoint `POST /api/auth/apple/2fa` nhận mã 2FA từ Client và đánh thức luồng login để hoàn tất quá trình lấy chứng chỉ phát triển.

### Sửa đổi (Changed)
- **Nâng cấp bảo mật Container Anisette**: Cập nhật [docker-compose.yml](file:///home/phuc/my_prj/web_signer/docker-compose.yml) để cấp quyền cho phép container thực hiện các system calls đặc quyền của Apple ADI (giải quyết lỗi file manipulation `-45054`):
  - Chạy dưới quyền `root` (`user: root`).
  - Thiết lập thư mục Home `HOME=/home/Alcoholic`.
  - Kích hoạt chế độ `privileged: true`.
  - Bỏ cấu hình giới hạn syscall `seccomp:unconfined`.

---

## [2026-05-24] - Core Ký IPA & Lấy thông tin ứng dụng (Giai đoạn 3)

### Thêm mới (Added)
- **Cấu hình Dependencies**:
  - Thêm thư viện `zip` để nén tệp tin IPA đã ký.
  - Thêm thư viện `plist` phục vụ việc truy xuất và sửa đổi cấu hình plist.
  - Kích hoạt tính năng `multipart` cho Axum và `fs` cho Tower-HTTP.
- **Quản lý Session Đăng nhập dài hạn**:
  - Tích hợp `sideloaders` vào `AppState` để quản lý các thực thể `Sideloader` đang chạy theo tài khoản email người dùng dưới dạng `Arc<Mutex<HashMap<String, Arc<Mutex<Sideloader>>>>>`.
  - Cập nhật luồng Login và 2FA tự động đẩy thực thể `Sideloader` vào map sau khi xác thực thành công.
- **API Phân tích IPA (`POST /api/ipa/parse`)**:
  - Nhận tệp `.ipa` dạng multipart tải lên từ client, lưu trữ tạm vào `./uploads/`.
  - Sử dụng class `Application` của `isideload` giải nén và phân tích `Info.plist`.
  - Trích xuất: Tên ứng dụng (`CFBundleDisplayName`/`CFBundleName`), Bundle ID (`CFBundleIdentifier`), Version (`CFBundleShortVersionString`).
  - Tự động quét và tìm ảnh Icon chất lượng tốt nhất (dung lượng lớn nhất) từ các định nghĩa icon của bundle, sao chép ra thư mục `./public/icons/[bundle_id].png`.
- **API Ký ứng dụng (`POST /api/ipa/sign`)**:
  - Nhận JSON chứa `email`, `udid`, `device_name` và `ipa_path` (đường dẫn file đã tải lên).
  - Tự động đăng ký UDID với Apple Developer Portal thông qua API `ensure_device_registered` của `isideload` nếu thiết bị chưa được đăng ký.
  - Gọi core `sign_app` thực hiện codesign ứng dụng cùng với wildcard profile phát sinh tự động.
  - Xây dựng thuật toán nén thư mục Payload đã ký số ngược lại thành `.ipa` bảo toàn 100% quyền thực thi Unix (`executable permissions`) và các liên kết tượng trưng (`symbolic links`) để không bị lỗi crash ứng dụng khi cài lên thiết bị.
  - Lưu file IPA đã ký vào `./public/signed/[uuid].ipa` và trả về đường dẫn tải.
- **Phục vụ tệp tĩnh**: Cấu hình route tĩnh `/api/static` trỏ tới `./public/` phục vụ Icon và file IPA đã ký.

---

## [2026-05-24] - Thiết lập Cơ sở dữ liệu SQLite & API Quản lý (Giai đoạn 4)

### Thêm mới (Added)
- **Tích hợp Bcrypt**: Thêm dependency `bcrypt = "0.15"` trong `Cargo.toml` để phục vụ mã hóa một chiều mật khẩu người dùng trước khi lưu trữ.
- **Tạo thư mục & SQL Migration**:
  - Tạo tệp tin migration đầu tiên tại [20260524000000_init.sql](file:///home/phuc/my_prj/web_signer/backend/migrations/20260524000000_init.sql) khởi tạo 5 bảng cơ sở dữ liệu: `users` (người dùng), `device_udids` (thiết bị), `apple_ids` (tài khoản Apple liên kết), `apps` (ứng dụng IPA gốc), và `signing_history` (lịch sử ký).
  - Thiết kế cột `app_id` trong bảng `signing_history` là Nullable để hỗ trợ ký cả ứng dụng từ danh sách (có ID) và tệp IPA tải lên tùy biến từ client (không có ID ứng dụng gốc).
- **Khởi tạo database tự động**:
  - Cấu hình server tự động tạo thư mục `./data` và tệp cơ sở dữ liệu SQLite `./data/signer.db` khi khởi động.
  - Chạy cơ chế migrations của SQLx tại runtime để đồng bộ cấu trúc bảng tự động.
  - Tự động kiểm tra và thêm một tài khoản mặc định `default_user` (ID = 1) vào cơ sở dữ liệu nếu bảng trống, đảm bảo các chức năng test ký hoạt động độc lập ngay tức thì.
- **API Xác thực hệ thống (Web App Auth)**:
  - `POST /api/auth/register`: Nhận `username` và `password`, băm mật khẩu bằng Bcrypt và lưu trữ thông tin, ngăn chặn trùng lặp tài khoản bằng unique index.
  - `POST /api/auth/login`: Nhận thông tin đăng nhập, đối chiếu băm Bcrypt, trả về thành công kèm `user_id`.
- **API Admin quản lý App**:
  - `POST /api/admin/apps`: Thêm ứng dụng IPA vào hệ thống.
  - `PUT /api/admin/apps/:id`: Chỉnh sửa thông tin app.
  - `DELETE /api/admin/apps/:id`: Xóa app khỏi cơ sở dữ liệu.
- **API User**:
  - `GET /api/apps`: Trả về danh sách ứng dụng khả dụng cho người dùng.
  - `POST /api/user/udids`: Đọc header `X-User-Id` của request và đăng ký mới UDID thiết bị (lưu tên máy, màu sắc).
  - `GET /api/user/udids`: Lấy danh sách thiết bị đã đăng ký của user hiện tại.
  - `DELETE /api/user/udids/:id`: Xóa UDID chỉ định của user.
- **Ghi chép Lịch sử ký**: Cập nhật API ký IPA (`POST /api/ipa/sign`) tự động trích xuất `user_id` từ header và ghi nhận bản ghi vào bảng `signing_history` khi codesign thành công.
- **Background Worker dọn dẹp IPA**:
  - Khởi chạy một tokio thread chạy ngầm quản lý tiến trình dọn dẹp các tệp IPA cũ sau 24 giờ (86400 giây).
  - Hỗ trợ biến môi trường `CLEANUP_EXPIRATION_SECS` giúp cấu hình linh hoạt thời gian hết hạn của IPA (ví dụ đặt thành 10 giây để test, chu kỳ quét sẽ rút ngắn từ 1 tiếng thành 2 giây).
  - Worker tự động tìm bản ghi hết hạn, xóa tệp IPA vật lý trên đĩa và giải phóng bản ghi lịch sử trong bảng `signing_history`.

