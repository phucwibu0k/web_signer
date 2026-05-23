# Kế hoạch Thực hiện & Lựa chọn Công nghệ - Web Ký IPA

Tài liệu này trình bày kế hoạch chi tiết, lựa chọn công nghệ và quy trình kiểm thử từng giai đoạn để xây dựng hệ thống **Web Ký IPA** tự động qua mạng (OTA), dựa trên logic hoạt động của mã nguồn [iloader](./iloader-main).

---

## Lựa chọn Công nghệ (Technology Selection)

Để đảm bảo hệ thống hoạt động ổn định, bảo mật và tận dụng tối đa thư viện ký có sẵn của `iloader`, cấu trúc công nghệ đề xuất như sau:

| Thành phần | Công nghệ đề xuất | Lý do lựa chọn |
| :--- | :--- | :--- |
| **Frontend** | **React (Vite + TypeScript)** & **Vanilla CSS** | Giao diện hiện đại, mượt mà với hiệu ứng chuyển động (micro-animations), hỗ trợ Dark Mode. TypeScript giúp quản lý các kiểu dữ liệu và luồng 2FA chặt chẽ. |
| **Backend** | **Rust (Axum hoặc Actix-web)** | Thư viện ký và đăng nhập Apple ID của `iloader` (`isideload`) được viết bằng Rust. Sử dụng Rust backend giúp gọi trực tiếp các hàm ký và xác thực mà không cần viết wrapper CLI, tăng hiệu năng và độ ổn định. |
| **Cơ sở dữ liệu** | **SQLite** (thông qua thư viện **SQLx** trong Rust) | Nhẹ, dễ triển khai, lưu trữ dạng file đơn giản trên VPS. SQLite sẽ quản lý các tài khoản hệ thống, danh sách Apple ID, các UDID được lưu của người dùng (kèm tên thiết bị và màu sắc), danh sách ứng dụng và lịch sử ký. |
| **Anisette Service** | **Docker** (`dadoum/anisette-v3`) | Dịch vụ Anisette v3 dùng để sinh các HTTP headers khớp với yêu cầu của Apple khi đăng nhập tài khoản. Chạy trực tiếp qua Docker container trên VPS. |
| **WebServer & SSL** | **Caddy** hoặc **Nginx** | Bắt buộc phải có **HTTPS** có chứng chỉ hợp lệ (SSL) để iOS cho phép cài đặt ứng dụng qua giao thức OTA (`itms-services://`). Caddy hỗ trợ tự động cấp và gia hạn SSL từ Let's Encrypt cực kỳ đơn giản. |

---

## Kiến trúc Luồng Hoạt động (Architecture & Flow)

```mermaid
sequenceDiagram
    autonumber
    actor User as iOS Device / User
    participant FE as Frontend (Web User)
    participant BE as Rust Backend
    participant DB as SQLite DB
    participant Ani as Anisette v3 (Docker)
    participant Apple as Apple Developer Server

    Note over User, DB: Quản lý UDID thủ công
    User->>FE: Nhập UDID mới (Ví dụ: "iPhone 14 Pro Max", "Tím", "UDID_chuỗi")
    FE->>BE: Yêu cầu lưu UDID
    BE->>DB: Lưu UDID vào bảng `device_udids` liên kết với User
    DB-->>BE: Đã lưu thành công
    BE-->>FE: Trả về danh sách UDID cập nhật

    Note over User, Apple: Quy trình Đăng nhập Apple ID
    User->>FE: Nhập Apple ID & Password
    FE->>BE: Yêu cầu đăng nhập Apple ID
    BE->>Ani: Lấy Anisette Headers
    Ani-->>BE: Headers (OTP, Serial, v.v.)
    BE->>Apple: Đăng nhập với ID + Password + Anisette
    alt Yêu cầu 2FA
        Apple-->>BE: Trả về trạng thái yêu cầu 2FA
        BE-->>FE: Thông báo cần mã 2FA
        User->>FE: Nhập mã 2FA
        FE->>BE: Gửi mã 2FA
        BE->>Apple: Xác thực mã 2FA
    end
    Apple-->>BE: Đăng nhập thành công -> Trả về Session Token / Certs
    BE->>DB: Lưu Session Apple ID & Certs vào DB

    Note over User, Apple: Quy trình Ký IPA và Cài đặt OTA
    User->>FE: Chọn Ứng dụng, Chọn Apple ID & Chọn UDID đã lưu -> Yêu cầu ký
    FE->>BE: Lệnh ký IPA kèm ID thiết bị
    BE->>DB: Lấy IPA mẫu (link), Apple ID Session & Thông tin UDID chọn
    BE->>BE: Tải IPA mẫu về bộ nhớ tạm
    BE->>BE: Phân tích file IPA để lấy Bundle ID, App Name, Icon
    BE->>Apple: Đăng ký App ID & Đăng ký UDID người dùng vào tài khoản Apple ID cá nhân miễn phí (Logic tham khảo iloader)
    BE->>Apple: Tạo Provisioning Profile cho UDID
    BE->>BE: Thực hiện ký IPA (sử dụng thư viện isideload-apple-codesign)
    BE->>DB: Lưu lịch sử ký (hết hạn sau 24 giờ)
    BE->>FE: Trả về link cài đặt OTA (itms-services://?action=download-manifest&url=...)
    User->>FE: Click nút "Cài đặt"
    User->>BE: Tải manifest.plist & IPA đã ký
    BE-->>User: Cài đặt ứng dụng trực tiếp lên thiết bị
```

---

## Chi tiết các Giai đoạn Thực hiện (Phased Implementation Plan)

### Giai đoạn 1: Khởi tạo Môi trường, Chạy Anisette và Xác thực Apple ID (Backend Core)
* **Mục tiêu**: Thiết lập hạ tầng phát triển trên VPS, tự khởi chạy Anisette v3 và triển khai luồng đăng nhập Apple ID hỗ trợ 2FA dựa trên `iloader`.
* **Chi tiết công việc**:
  1. Khởi tạo dự án backend bằng Rust. Thêm các dependency cần thiết: `axum`, `tokio`, `sqlx`, `isideload`.
  2. Viết file `docker-compose.yml` để chạy container `dadoum/anisette-v3` trên VPS.
  3. Xây dựng endpoint Đăng nhập Apple ID:
     - Nhận Apple ID, password, và cấu hình URL của Anisette server.
     - Gọi API của Apple qua `isideload::auth::apple_account::AppleAccount` (Logic tham khảo `iloader-main/src-tauri/src/account.rs`).
     - Xử lý phản hồi yêu cầu mã xác thực 2FA từ Apple, tạo cơ chế session tạm thời để Frontend gửi mã 2FA lên sau đó.
  4. Lấy chứng chỉ phát triển (`DevelopmentCertificate`) và danh sách các App ID liên kết với tài khoản sau khi đăng nhập thành công.

* **Kế hoạch Kiểm thử (Verification Plan)**:
  - **Kiểm thử tự động**: Viết unit test cho các hàm cấu hình kết nối tới Anisette server và xử lý lỗi phản hồi từ Apple API.
  - **Kiểm thử thủ công**: Viết một script CLI bằng Rust gửi thông tin đăng nhập Apple ID (sử dụng tài khoản test), nhận thông báo 2FA, nhập mã 2FA từ terminal và kiểm tra xem có lấy được session và danh sách chứng chỉ thành công hay không.

---

### Giai đoạn 2: Phát triển Core Ký IPA & Lấy thông tin ứng dụng
* **Mục tiêu**: Tải file IPA từ link, phân tích thông tin của file IPA và thực hiện ký số tạo ra file IPA mới với UDID được chỉ định.
* **Chi tiết công việc**:
  1. Xây dựng module phân tích file IPA:
     - Đọc file `Info.plist` bên trong IPA để lấy: Bundle ID, Tên ứng dụng, Phiên bản, và trích xuất file Icon dạng PNG.
  2. Xây dựng luồng ký ứng dụng cho tài khoản miễn phí:
     - Đăng ký UDID thiết bị được chọn vào tài khoản Apple ID cá nhân miễn phí (tối đa 3 thiết bị mỗi tài khoản, theo logic đã có của `iloader-main/src-tauri/src/sideload.rs` và thư viện `isideload`).
     - Đăng ký App ID mới hoặc tái sử dụng App ID có sẵn.
     - Tạo Provisioning Profile cho UDID vừa đăng ký.
     - Sử dụng thư viện `isideload-apple-codesign` để ký lại toàn bộ các binary, framework, dylib bên trong file IPA bằng chứng chỉ phát triển và Provisioning Profile vừa tạo.
     - Đóng gói lại thành file IPA đã ký và lưu trữ vào thư mục tạm thời trên VPS.

* **Kế hoạch Kiểm thử (Verification Plan)**:
  - **Kiểm thử tự động**: Viết unit test kiểm tra hàm phân tích `Info.plist` từ các file IPA mẫu (đảm bảo lấy đúng tên, bundle ID và icon).
  - **Kiểm thử thủ công**: Thực hiện chạy lệnh ký trên server với một file IPA mẫu, một UDID nhập tay và một tài khoản Apple ID thử nghiệm. Giải nén file IPA đầu ra để kiểm tra xem file `embedded.mobileprovision` chứa UDID chính xác và chữ ký số của Apple đã được ghi đè đúng hay chưa.

---

### Giai đoạn 3: Tích hợp Cơ sở dữ liệu và Xây dựng Giao diện Web (User & Admin UI)
* **Mục tiêu**: Thiết lập cơ sở dữ liệu SQLite, xây dựng API quản lý UDID, quản lý ứng dụng và giao diện người dùng/admin hoàn chỉnh.
* **Chi tiết công việc**:
  1. Thiết kế cơ sở dữ liệu SQLite:
     - Bảng `users`: Lưu tài khoản hệ thống của người dùng (username, password băm).
     - Bảng `device_udids`: Lưu danh sách UDID người dùng nhập tay (gồm các cột: `udid`, `device_name` - tên thiết bị, `device_color` - màu sắc, `user_id` - khóa ngoại liên kết với tài khoản hệ thống).
     - Bảng `apple_ids`: Lưu thông tin Apple ID liên kết với tài khoản hệ thống (email, cookies/session token đã mã hóa).
     - Bảng `apps`: Lưu danh sách các ứng dụng do Admin đăng tải (tên, link IPA gốc, icon, phiên bản, ngày cập nhật).
     - Bảng `signing_history`: Lưu thông tin các file IPA đã ký, UDID thiết bị, đường dẫn file đã ký và thời gian tạo.
  2. Viết tiến trình chạy ngầm (background worker) định kỳ quét bảng `signing_history`:
     - Xóa các file IPA đã ký trên đĩa cứng sau 24 giờ.
     - Cập nhật trạng thái đã xóa trong cơ sở dữ liệu.
  3. Xây dựng giao diện **Web Admin**:
     - Đăng nhập admin.
     - Quản lý ứng dụng: thêm ứng dụng mới (nhập tên, link tải IPA, phiên bản, ảnh icon), sửa và xóa ứng dụng.
  4. Xây dựng giao diện **Web User**:
     - Giao diện đăng nhập/đăng ký tài khoản hệ thống.
     - Mục quản lý UDID: Cho phép thêm mới UDID kèm tên máy (ví dụ: iPhone 15 Pro) và màu sắc (ví dụ: Titan Tự Nhiên), danh sách UDID đã lưu và nút xóa.
     - Phần quản lý Apple ID: Thêm mới tài khoản Apple ID, hiển thị các tài khoản đã thêm.
     - Trang chủ hiển thị danh sách các ứng dụng có sẵn với logo và tên của Admin để quảng bá thương hiệu.
     - Nút "Ký ứng dụng": Khi người dùng nhấn nút này, hệ thống hiển thị danh sách các Apple ID và UDID đã lưu để chọn. Tiến hành ký và hiển thị tiến trình (Tải -> Ký -> Hoàn tất), nếu lỗi sẽ xuất thông tin lỗi chi tiết.

* **Kế hoạch Kiểm thử (Verification Plan)**:
  - **Kiểm thử tự động**: Viết kiểm thử tích hợp cho database đảm bảo việc lưu trữ, truy vấn thiết bị UDID, Apple ID, ứng dụng hoạt động chính xác. Kiểm tra logic tự động xóa file sau 24 giờ bằng cách chèn bản ghi giả lập đã hết hạn và chạy hàm dọn dẹp để xác nhận file bị xóa thực tế.
  - **Kiểm thử thủ công**: Thao tác trên giao diện Admin (thêm app) và giao diện User (thêm nhiều thiết bị UDID khác nhau, liên kết Apple ID, chọn app để ký).

---

### Giai đoạn 4: Triển khai OTA Install, Cấu hình HTTPS và Kiểm thử Toàn diện
* **Mục tiêu**: Sinh file manifest cài đặt không dây (OTA), cấu hình máy chủ HTTPS với chứng chỉ SSL và kiểm thử cài đặt thực tế trên thiết bị iOS.
* **Chi tiết công việc**:
  1. Xây dựng endpoint sinh file `manifest.plist` động:
     - File manifest này chứa thông tin Bundle ID, phiên bản, đường dẫn tải file IPA đã ký qua HTTPS.
  2. Triển khai máy chủ và reverse proxy trên VPS:
     - Cài đặt và cấu hình Caddy hoặc Nginx để trỏ tên miền của bạn về ứng dụng Rust backend.
     - Kích hoạt HTTPS tự động bằng SSL Let's Encrypt (bắt buộc cho luồng OTA).
  3. Tạo nút "Cài đặt" trên giao diện trỏ link tới giao thức OTA:
     - Định dạng link: `itms-services://?action=download-manifest&url=https://[domain_cua_ban]/ota/manifest/<sign_id>.plist`

* **Kế hoạch Kiểm thử (Verification Plan)**:
  - **Kiểm thử tự động**: Xác thực cấu trúc XML của file `manifest.plist` được sinh ra xem có đúng chuẩn Apple OTA hay không.
  - **Kiểm thử thực tế (E2E)**:
    1. Truy cập trang web từ một thiết bị iOS thực tế (iPhone/iPad).
    2. Điền UDID của thiết bị này vào danh sách lưu trữ.
    3. Đăng nhập tài khoản Apple ID cá nhân và chọn ký một ứng dụng có sẵn bằng UDID vừa điền.
    4. Chờ tiến trình ký hoàn tất, click vào nút "Cài đặt" (là link OTA).
    5. Xác nhận hệ thống iOS hiển thị hộp thoại cài đặt ứng dụng và ứng dụng được tải về, cài đặt thành công trên màn hình chính của iPhone/iPad.
