# Đặc tả Kiến trúc Hệ thống Thương mại Điện tử Đa Kênh (VN-Commerce 2026)

Tài liệu PRD này định nghĩa kiến trúc AWS chuẩn sản xuất cho nền tảng thương mại điện tử đa kênh tại Việt Nam. Hệ thống phải chịu tải đỉnh điểm Flash Sale (11.11, 12.12, Tết) đạt tối thiểu 120.000 người dùng đồng thời (CCU), SLA 99.99%, độ trễ API p95 dưới 150ms, tuân thủ bảo mật thanh toán PCI-DSS và bảo vệ dữ liệu cá nhân.

## 1. Lớp Biên Mạng, Phân phối Nội dung và Bảo vệ DDoS (Edge & Security)

Lưu lượng từ ứng dụng di động, trình duyệt web và đối tác phải đi qua lớp biên trước khi vào VPC:

- **Amazon CloudFront:** Phân phối tài nguyên tĩnh (ảnh WebP/AVIF, JS/CSS bundle, video ngắn) tại Edge Locations Hà Nội và TP.HCM. Cấu hình Origin Access Control (OAC) khóa truy cập trực tiếp vào origin, nén Brotli/Gzip và bật SSL/TLS 1.3.
- **AWS WAF:** Bảo vệ phân phối CloudFront và Application Load Balancer chống OWASP Top 10 (SQLi, XSS), giới hạn tốc độ bot săn voucher (rate limit 300 req/phút trong Flash Sale) và áp dụng IP Reputation Lists.
- **Elastic Load Balancing (ALB):** Triển khai Application Load Balancer Multi-AZ định tuyến HTTPS theo path (`/api/v2/catalog`, `/api/v2/orders`, `/api/v2/payments`), kiểm tra sức khỏe mỗi 10 giây và tự cô lập instance lỗi.

## 2. Cổng API và Cụm Tính toán Vi dịch vụ (API Gateway & Compute)

Hệ thống kết hợp container và serverless để tối ưu chi phí thường ngày và bứt phá tải gấp 20 lần giờ cao điểm:

- **Amazon API Gateway:** Điểm tiếp nhận thống nhất cho mobile app, webhook vận chuyển (GHN, GHTK) và cổng thanh toán (VNPay, MoMo). Xác thực chữ ký HMAC, áp dụng throttling theo đối tác và chuyển tiếp an toàn vào tầng tính toán.
- **Amazon Elastic Container Service (ECS):** Chạy Dịch vụ Giỏ hàng, Khuyến mãi và Checkout Orchestrator trên ECS Fargate tại 3 Availability Zones, tự động mở rộng theo CPU (60%) và request count trên mỗi target.
- **Amazon Elastic Kubernetes Service (EKS):** Điều phối workload phức tạp gồm Recommendation Engine, Tìm kiếm nâng cao và Phân bổ tồn kho đa chi nhánh với Karpenter tự cấp phát node dưới 45 giây.
- **AWS Lambda:** Xử lý bất đồng bộ việc tạo hóa đơn PDF, nén ảnh sản phẩm, gửi thông báo đơn hàng và nhận callback thanh toán.

## 3. Lưu trữ Giao dịch, Bộ nhớ Đệm và Tìm kiếm (Database, Cache & Search)

Hệ thống tách bạch cơ sở dữ liệu giao dịch ACID, bộ nhớ đệm tốc độ cao và chỉ mục tìm kiếm:

- **Amazon RDS Multi-AZ:** Cụm PostgreSQL Multi-AZ lưu dữ liệu đơn hàng, sổ cái thanh toán, hoàn tiền, công nợ nhà bán và giữ chỗ tồn kho. Kèm tối thiểu 2 Read Replicas cho báo cáo và lịch sử đơn hàng.
- **Amazon DynamoDB:** Lưu giỏ hàng, lịch sử xem sản phẩm, phiên thiết bị và bộ đếm voucher Flash Sale ở chế độ On-Demand capacity, bật TTL và Point-in-Time Recovery (PITR) 35 ngày.
- **Amazon ElastiCache:** Cụm Redis Cluster Mode Enabled Multi-AZ làm cache danh mục nổi bật, giá khuyến mãi và khóa phân tán giữ chỗ tồn kho, mục tiêu cache hit >= 92%.
- **Amazon OpenSearch Service:** Cung cấp tìm kiếm tiếng Việt có dấu và không dấu, sửa lỗi chính tả, gợi ý từ khóa và lọc nhanh theo danh mục, thương hiệu, giá và khu vực giao nhanh 2h.

## 4. Nhắn tin Bất đồng bộ và Lưu trữ Đối tượng (Messaging & Storage)

Tách rời các tiến trình hậu kỳ để bảo vệ luồng đặt hàng chính:

- **Amazon Simple Queue Service (SQS):** Hàng đợi chuẩn và FIFO bảo đảm thứ tự theo mã đơn hàng cho trừ kho phụ, tích điểm, đẩy đơn vận chuyển và đối soát kế toán, gắn Dead-Letter Queue (DLQ) sau 3 lần lỗi.
- **Amazon Simple Notification Service (SNS):** Phát tán sự kiện miền (`OrderConfirmed`, `PaymentSettled`, `ShipmentDelivered`) tới hệ thống email/SMS, CSKH và kho phân tích.
- **Amazon Simple Storage Service (S3):** Lưu ảnh sản phẩm, chứng từ hóa đơn điện tử, nhật ký kiểm toán và dữ liệu thô phân tích; cấu hình Versioning và Lifecycle chuyển dữ liệu cũ sau 90 ngày.

## 5. Phân tích Dữ liệu Thời gian thực và Kho Hành vi (Real-Time Streaming)

Để phát hiện gian lận mã giảm giá theo thời gian thực và cập nhật bảng xếp hạng sản phẩm bán chạy trong các khung giờ Flash Sale:

- **Amazon Kinesis:** Thu thập luồng clickstream, lượt xem chi tiết sản phẩm, thao tác thêm vào giỏ hàng, thay đổi phương thức thanh toán và tín hiệu thiết bị ở thông lượng hàng chục nghìn sự kiện/giây. Dữ liệu từ luồng Kinesis được tiêu thụ song song bởi bộ máy phát hiện bất thường nhằm chặn tài khoản đầu cơ, đồng thời xuất bản tổng hợp sạch sang Amazon S3 phục vụ huấn luyện mô hình dự báo nhu cầu tồn kho và cá nhân hóa hiển thị trang chủ.

## 6. Mã hóa Dữ liệu, Bảo mật và Giám sát Tập trung (Security & Observability)

Toàn bộ dữ liệu giao dịch tài chính và thông tin định danh khách hàng phải được bảo vệ nghiêm ngặt từ lớp lưu trữ đến tầng quan sát hệ thống:

- **AWS Key Management Service (KMS):** Sử dụng Customer Managed Keys (CMK) kết hợp lịch xoay vòng khóa tự động hàng năm để mã hóa toàn bộ ổ đĩa EBS, cụm Amazon RDS, bảng Amazon DynamoDB, các bucket Amazon S3 lưu chứng từ và các hàng đợi Amazon SQS/SNS mang dữ liệu cá nhân (PII). Chính sách khóa áp dụng tách biệt quyền quản trị hạ tầng và quyền giải mã dữ liệu nghiệp vụ.
- **Amazon CloudWatch:** Thu thập nhật ký ứng dụng định dạng JSON có cấu trúc (đã lọc bỏ hoàn toàn mã thẻ, mật khẩu và token phiên), chỉ số tài nguyên container ECS/EKS, độ trễ đầu cuối API Gateway và độ sâu hàng đợi DLQ. Hệ thống kích hoạt cảnh báo tự động qua Amazon SNS tới đội trực vận hành (SRE) khi tỷ lệ lỗi HTTP 5xx vượt 0.5%, độ trễ p95 vượt 200ms hoặc tồn đọng hàng đợi thanh toán kéo dài quá 3 phút liên tiếp.

## 7. Phục hồi Thảm họa, Kiểm thử Tải và Yêu cầu Phi chức năng (DR & NFR)

Hệ thống phải đạt mục tiêu thời gian khôi phục RTO <= 15 phút và mục tiêu điểm khôi phục RPO <= 60 giây cho toàn bộ giao dịch đơn hàng và thanh toán:

- **Chiến lược Multi-AZ và Sao lưu chéo vùng:** Mọi tầng compute (ALB, ECS, EKS) và dữ liệu trạng thái (RDS Multi-AZ, ElastiCache Multi-AZ, DynamoDB PITR) phải phân bổ trên tối thiểu 3 Availability Zones trong Region chính, đồng thời sao lưu snapshot cơ sở dữ liệu và bản sao Amazon S3 sang Region dự phòng để sẵn sàng kích hoạt quy trình chuyển đổi vùng khi có sự cố diện rộng.
- **Kiểm thử chịu tải trước sự kiện:** Trước mỗi chiến dịch lớn ít nhất 14 ngày, toàn bộ luồng từ Amazon CloudFront, AWS WAF, Amazon API Gateway đến cụm ECS/EKS, Amazon RDS và Amazon ElastiCache phải vượt qua bài kiểm thử giả lập 150.000 CCU trong 2 giờ liên tục mà không xảy ra cạn kiệt connection pool hoặc suy giảm tỷ lệ cache hit dưới 90%.
- **Phân rã đa trang đề xuất cho kiến trúc đồ thị:** Hệ thống nên được tổ chức rõ ràng theo 3 miền kiến trúc tách biệt để dễ kiểm duyệt và mở rộng độc lập: (1) Miền Biên & Tiếp nhận lưu lượng gồm CloudFront, AWS WAF, ALB và API Gateway; (2) Miền Tính toán & Nhắn tin gồm ECS, EKS, AWS Lambda, SQS và SNS; (3) Miền Dữ liệu, Phân tích & Bảo mật gồm Amazon RDS, DynamoDB, ElastiCache, OpenSearch, Amazon S3, Kinesis, AWS KMS và Amazon CloudWatch.
