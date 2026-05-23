tôi muốn làm web ký ipa. luồng hoạt động như sau:

frontend
web_user
1. đăng nhập, hoặc đăng ký tài khoản hệ thống
2. chọn id apple đã thêm, có phần đăng nhập nếu chưa có id apple nào đươc thêm. 
3. chọn ứng dụng có ipa sẵn để ký, ipa sẽ được tôi thêm từ web admin quản lý.
4. backend sẽ kí ipa trong lúc kí sẽ lấy thông tin từ file ipa
5. khi kí xong sẽ tạo một link OTA-install, nếu kí bị lỗi in thông báo lỗi đúng lỗi để biết lỗi gì.
6. web tạo ra một nút cài đặt là link cài đã tạo bên trên
7. có thể xem ipa đã kí hoặc đang kí.
8. giao diện của web_user sẽ có logo và tên admin. để quảng bá.
admin
1. đăng nhập tk admin
2. quản lý các ứng dụng
3. có thể thêm ipa, sửa, xóa
4. trong giao diện thêm sửa ứng dụng. file ipa sẽ à dạng link. có thể viết tên ứng dụng, ngày cập nhật, version, thêm icon ứng dụng

backend
1. thực hiện đăng nhập id apple nhận mã 2fa từ người dùng để lấy chứng chỉ, dựa trên logic của mã nguônf iloader
2. tôi muốn tự chạy anisette v3
3. thực hiện kí bằng logic kí dựa trên mã nguồn iloader
4. lưu file đã kí trên máy chủ trong 1 ngày.
5. sau khi hết hạn sẽ xóa khỏi lịch sử và xóa file khỏi server
6. tất cả đưuọc lưu trong 1 database hệ thống.