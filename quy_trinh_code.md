# Quy trình Lập trình & Kiểm thử từng bước (Quy trình Code)

Tài liệu này chia nhỏ các giai đoạn thực hiện dự án **Web Ký IPA** thành các bước nhỏ hơn để bạn có thể lập trình, biên dịch và kiểm thử (test) ngay lập tức sau mỗi bước.

---

## Giai đoạn 1: Khởi tạo Anisette v3 Server & Docker
*Mục tiêu: Chạy thành công dịch vụ sinh Apple Header trên VPS/Local và kiểm tra kết quả.*

### Bước 1.1: Tạo cấu hình Docker Compose
Tạo file [docker-compose.yml](file:///home/phuc/my_prj/web_signer/docker-compose.yml) ở thư mục gốc:
```yaml
services:
  anisette:
    image: dadoum/anisette-v3:latest
    container_name: anisette-v3
    ports:
      - "6969:6969"
    restart: always
```

### Bước 1.2: Chạy dịch vụ & Kiểm thử (Test)
1. Chạy container: `docker compose up -d`
2. Kiểm tra container đang chạy: `docker ps`
3. **Kiểm thử thủ công (Test):** Sử dụng curl để gửi request xem dịch vụ có sinh headers thành công hay không:
   ```bash
   curl http://localhost:6969/
   ```
   *Yêu cầu đầu ra thành công:* Trả về JSON chứa các header như `X-Apple-I-MD`, `X-Apple-I-MD-M`, `X-Apple-I-MD-R-O`, `X-Apple-I-MD-LU`, v.v.

---

## Giai đoạn 2: Khởi tạo Backend Rust & Module Đăng nhập Apple ID (2FA)
*Mục tiêu: Đăng nhập được Apple ID và lấy thành công session từ Apple.*

### Bước 2.1: Khởi tạo Project Rust Backend
1. Khởi tạo cargo project: `cargo new backend`
2. Cấu hình [Cargo.toml](file:///home/phuc/my_prj/web_signer/backend/Cargo.toml) với các thư viện:
   ```toml
   [dependencies]
   axum = "0.7"
   tokio = { version = "1.0", features = ["full"] }
   serde = { version = "1.0", features = ["derive"] }
   serde_json = "1.0"
   reqwest = { version = "0.11", features = ["json"] }
   sqlx = { version = "0.7", features = ["runtime-tokio-native-tls", "sqlite"] }
   # Link local tới thư mục iloader để dùng isideload
   isideload = { path = "../iloader-main/src-tauri/Cargo.toml" } 
   ```

### Bước 2.2: Lập trình Luồng Đăng nhập (Auth & 2FA)
1. Tham khảo logic đăng nhập trong file `iloader-main/src-tauri/src/account.rs`.
2. Tạo 2 endpoint chính:
   - `POST /api/auth/apple/login`: Nhận `email`, `password`. Backend dùng `isideload` gửi lên Apple. Nếu Apple báo cần 2FA, trả về mã session tạm thời và trạng thái `2fa_required`.
   - `POST /api/auth/apple/2fa`: Nhận `session_id` và `code` (mã 2FA do user nhập). Backend tiếp tục gửi mã lên Apple để lấy chứng chỉ phát triển.

### Bước 2.3: Kiểm thử Đăng nhập & 2FA (Test)
1. Viết một hàm main test hoặc endpoint test.
2. Dùng Postman hoặc `curl` để test:
   ```bash
   # 1. Gửi login
   curl -X POST http://localhost:8080/api/auth/apple/login \
     -H "Content-Type: application/json" \
     -d '{"email":"your_apple_id@gmail.com", "password":"your_password"}'
   
   # 2. Nhận kết quả: nếu cần 2FA, nhập tiếp mã xác thực
   curl -X POST http://localhost:8080/api/auth/apple/2fa \
     -H "Content-Type: application/json" \
     -d '{"session_id":"xyz", "code":"123456"}'
   ```
   *Yêu cầu đầu ra thành công:* Trả về thông tin đăng nhập thành công và lưu được danh sách chứng chỉ phát triển của tài khoản đó.

---

## Giai đoạn 3: Phát triển Core Ký IPA & Lấy thông tin ứng dụng
*Mục tiêu: Đọc thông tin IPA gốc và ký thành công ra IPA mới dựa trên UDID chỉ định.*

### Bước 3.1: Viết Module Phân tích IPA (Parse IPA Info)
1. Dùng thư viện giải nén zip đọc file `Payload/[App].app/Info.plist`.
2. Parse các trường: `CFBundleIdentifier` (Bundle ID), `CFBundleDisplayName`/`CFBundleName` (Tên ứng dụng), `CFBundleShortVersionString` (Phiên bản). Trích xuất file `AppIcon*.png`.

### Bước 3.2: Đăng ký UDID & Tạo Provisioning Profile
1. Đăng ký UDID thủ công được truyền vào tài khoản Apple ID cá nhân (sử dụng API của `isideload` kết nối tới Apple Portal).
2. Tạo mới hoặc dùng lại App ID (Bundle ID) của app cần ký.
3. Sinh và tải về Provisioning Profile liên kết với UDID đó.

### Bước 3.3: Lập trình Ký IPA (Codesign)
1. Thay thế file `embedded.mobileprovision` bằng Provisioning Profile vừa tải.
2. Sử dụng `isideload-apple-codesign` để ký lại tất cả các binary/framework bên trong thư mục ứng dụng bằng chứng chỉ phát triển.
3. Đóng gói lại thành file `.ipa` đã ký.

### Bước 3.4: Kiểm thử Ký IPA (Test)
1. Chạy một đoạn mã test để ký một file IPA mẫu (ví dụ: `sample.ipa`) bằng một Apple ID đã login ở Giai đoạn 2 và một chuỗi UDID thật (hoặc test).
2. **Kiểm thử kết quả:** Giải nén IPA đầu ra, kiểm tra sự tồn tại của chữ ký bằng lệnh kiểm tra (nếu có trên máy macOS) hoặc giải nén kiểm tra file `embedded.mobileprovision` xem có chứa UDID bạn vừa nhập hay không:
   ```bash
   unzip -p signed.ipa "Payload/*.app/embedded.mobileprovision" | grep -a "UDID"
   ```

---

## Giai đoạn 4: Thiết lập Cơ sở dữ liệu SQLite & API Quản lý
*Mục tiêu: Quản lý được dữ liệu ứng dụng, danh sách UDID của user và lưu lịch sử ký.*

### Bước 4.1: Tạo Schema Cơ sở dữ liệu
Tạo file SQLite db và các bảng bằng SQLx migration:
- `users`: `id`, `username`, `password_hash`.
- `device_udids`: `id`, `user_id`, `udid`, `device_name`, `device_color`.
- `apple_ids`: `id`, `user_id`, `email`, `session_data`.
- `apps`: `id`, `name`, `ipa_url`, `version`, `icon_url`, `updated_at`.
- `signing_history`: `id`, `user_id`, `app_id`, `udid`, `signed_ipa_path`, `created_at`.

### Bước 4.2: Lập trình API Admin & User
1. API Admin: `POST /api/admin/apps` (thêm app mới), `PUT /api/admin/apps/:id` (sửa), `DELETE /api/admin/apps/:id` (xóa).
2. API User:
   - Quản lý UDID: `POST /api/user/udids` (thêm UDID, tên máy, màu sắc), `GET /api/user/udids` (lấy danh sách), `DELETE /api/user/udids/:id`.
   - Xem ứng dụng: `GET /api/apps` (lấy danh sách các ứng dụng có sẵn).

### Bước 4.3: Lập trình Background Worker dọn dẹp file
1. Viết một loop chạy song song (sử dụng `tokio::spawn`) định kỳ mỗi 1 tiếng:
   - Tìm các bản ghi trong `signing_history` có `created_at` cách đây > 24 giờ.
   - Xóa file IPA vật lý tương ứng trên ổ đĩa VPS.
   - Xóa bản ghi trong DB hoặc cập nhật trạng thái `deleted = true`.

### Bước 4.4: Kiểm thử API & Dọn dẹp (Test)
1. **Kiểm thử API:** Gọi thử các API thêm UDID, thêm ứng dụng xem dữ liệu có lưu đúng vào SQLite không.
2. **Kiểm thử Dọn dẹp:** Thiết lập thời gian hết hạn file thành 10 giây (để test). Thêm 1 file IPA đã ký vào, đợi 10 giây và kiểm tra xem worker có tự động xóa file đó khỏi VPS hay không.

---

## Giai đoạn 5: Phát triển Giao diện Frontend React (UI & API Integration)
*Mục tiêu: Hoàn thiện giao diện Web User và Web Admin.*

### Bước 5.1: Khởi tạo React & Xây dựng giao diện User
1. Tạo dự án React: `npm create vite@latest frontend -- --template react-ts`
2. Cài đặt các thư viện CSS và Axios.
3. Thiết kế giao diện theo phong cách premium (Dark mode, CSS smooth transitions).
4. Thiết kế các trang chính:
   - **Trang chủ:** Danh sách app kèm logo Admin nổi bật.
   - **Quản lý UDID:** Form nhập UDID, Tên máy (ví dụ: iPhone 14), Màu sắc (ví dụ: Tím), hiển thị dạng card sinh động.
   - **Quản lý Apple ID:** Giao diện kết nối tài khoản Apple ID, hỗ trợ modal popup nhập mã 2FA khi backend yêu cầu.
   - **Tiến trình ký:** Hiển thị loading bar từ 0% đến 100% khi nhấn ký app.

### Bước 5.2: Xây dựng giao diện Admin
1. Giao diện quản lý danh sách app dành cho Admin.
2. Form thêm mới app: Nhập tên app, link tải IPA gốc, điền phiên bản, tải lên ảnh icon đại diện.

### Bước 5.3: Kiểm thử Tích hợp Frontend - Backend (Test)
1. Kết nối Frontend với Backend (cấu hình proxy Vite).
2. Thực hiện luồng: Đăng nhập -> Thêm 2 UDID -> Đăng nhập Apple ID (có 2FA) -> Chọn App -> Chọn UDID -> Nhấn ký.
3. Kiểm tra xem giao diện có hiển thị đúng trạng thái ký và trả về link kết quả không.

---

## Giai đoạn 6: Triển khai Cài đặt OTA & Cấu hình HTTPS trên VPS
*Mục tiêu: Cài đặt được app thành công lên thiết bị iOS từ xa qua mạng.*

### Bước 6.1: Viết API sinh File Manifest cài đặt OTA
1. Khi có yêu cầu tải manifest qua link OTA, backend sinh file XML plist động có cấu trúc sau:
   ```xml
   <?xml version="1.0" encoding="UTF-8"?>
   <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
   <plist version="1.0">
   <dict>
       <key>items</key>
       <array>
           <dict>
               <key>assets</key>
               <array>
                   <dict>
                       <key>kind</key>
                       <string>software-package</string>
                       <key>url</key>
                       <string>https://[your_domain]/api/download/signed_<id>.ipa</string>
                   </dict>
               </array>
               <key>metadata</key>
               <dict>
                   <key>bundle-identifier</key>
                   <string>[bundle_id_cua_app]</string>
                   <key>bundle-version</key>
                   <string>[phien_ban_app]</string>
                   <key>kind</key>
                   <string>software</string>
                   <key>title</key>
                   <string>[ten_app]</string>
               </dict>
           </dict>
       </array>
   </dict>
   </plist>
   ```

### Bước 6.2: Triển khai reverse proxy HTTPS với Caddy
Cấu hình file `Caddyfile` trên VPS:
```caddy
yourdomain.com {
    reverse_proxy /api/* localhost:8080
    reverse_proxy /* localhost:5173  # Hoặc trỏ tới thư mục build tĩnh của React
}
```
*Lưu ý: Caddy sẽ tự động cấp chứng chỉ SSL Let's Encrypt cho tên miền của bạn.*

### Bước 6.3: Kiểm thử End-to-End Toàn diện (Test)
1. Sử dụng iPhone/iPad truy cập vào trang web HTTPS của bạn.
2. Thực hiện ký app bằng UDID của máy đang dùng.
3. Khi ký xong, click nút "Cài đặt" (trỏ tới `itms-services://?action=download-manifest&url=https://yourdomain.com/api/ota/manifest/<id>.plist`).
4. **Kiểm thử thực tế:** Xác nhận trên màn hình iOS xuất hiện hộp thoại xác nhận cài đặt, bấm đồng ý và quan sát tiến trình cài đặt app trên màn hình chính cho tới khi mở app thành công.
