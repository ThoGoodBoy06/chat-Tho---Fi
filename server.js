require("dotenv").config();

// Tự động đồng bộ hóa cấu trúc Database không làm nghẽn boot tiến trình chính
if (process.env.DB_SYNC === "true") {
    try {
        const { execSync } = require("child_process");
        console.log("🧹 Dọn dẹp các kết nối cũ còn treo trên database...");
        try {
            execSync("node kill_connections.js", { stdio: "inherit" });
        } catch (e) {
            console.error("⚠️ Không thể dọn dẹp kết nối treo:", e.message);
        }
        console.log("🔄 Đang tiến hành đồng bộ hóa cấu trúc Database...");
        execSync("node node_modules/prisma/build/index.js db push --accept-data-loss", { stdio: "inherit" });
        console.log("✅ Đồng bộ hóa Database thành công!");
    } catch (err) {
        console.error("⚠️ Cảnh báo: Lỗi tự động đồng bộ hóa Database:", err.message);
    }
}

require("./firebaseConfig");
const express = require("express");
const cors = require("cors");
const compression = require("compression");
const http = require("http");
const { Server } = require("socket.io");
const multer = require("multer");
const path = require("path");
const fs = require("fs");
const jwt = require("jsonwebtoken");
const authMiddleware = require("./middlewares/auth.middleware");
const userController = require("./controllers/user.controller");
const { clearUserImageCache } = userController;

const app = express();
const prisma = require("./prisma");
const { createIceConfigResolver } = require('./services/webrtc-config');
const resolveIceConfig = createIceConfigResolver();

// Nén dữ liệu truyền tải (Gzip compression)
app.use(compression());

// Tạo HTTP server từ app Express
const server = http.createServer(app);

// Khởi tạo Socket.IO
const io = new Server(server, { cors: { origin: "*" } });

// Chia sẻ biến 'io' cho toàn bộ ứng dụng (để Controller có thể dùng)
app.set("io", io);

// Cấu hình bảo mật và đọc dữ liệu JSON
app.use(cors());
app.use(express.json({ limit: "50mb" }));
app.use(express.urlencoded({ limit: "50mb", extended: true }));

app.get('/api/call/ice-config', authMiddleware, async (req, res) => {
    res.setHeader('Cache-Control', 'no-store');
    res.json({ success: true, data: await resolveIceConfig(req.user.id) });
});

app.post("/api/client-error", (req, res) => {
    console.error("🚨 [CLIENT ERROR TELEMETRY]:", JSON.stringify(req.body));
    res.json({ ok: true });
});

// Proxy đa phương tiện hỗ trợ CORS và Range Requests cho video/audio từ Cloudflare R2
app.get("/api/chat/media-proxy", (req, res) => {
    const targetUrl = req.query.url;
    if (!targetUrl) return res.status(400).send("Missing url parameter");
    try {
        const parsed = new URL(targetUrl);
        const https = require("https");
        const http = require("http");
        const client = parsed.protocol === "https:" ? https : http;

        res.setHeader("Access-Control-Allow-Origin", "*");
        res.setHeader("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS");
        res.setHeader("Cache-Control", "public, max-age=86400");

        const headers = {};
        if (req.headers.range) {
            headers.range = req.headers.range;
        }

        const proxyReq = client.get(targetUrl, { headers }, (proxyRes) => {
            res.status(proxyRes.statusCode);
            if (proxyRes.headers["content-type"]) res.setHeader("Content-Type", proxyRes.headers["content-type"]);
            if (proxyRes.headers["content-length"]) res.setHeader("Content-Length", proxyRes.headers["content-length"]);
            if (proxyRes.headers["content-range"]) res.setHeader("Content-Range", proxyRes.headers["content-range"]);
            if (proxyRes.headers["accept-ranges"]) res.setHeader("Accept-Ranges", proxyRes.headers["accept-ranges"]);
            proxyRes.pipe(res);
        });

        proxyReq.on("error", (e) => {
            if (!res.headersSent) res.status(500).send(e.message);
        });
    } catch (e) {
        if (!res.headersSent) res.status(400).send("Invalid url");
    }
});


// Bộ nhớ đệm cấu hình hệ thống thời gian thực (In-memory System Config)
global.systemConfig = {
    maintenanceMode: false,
    maintenanceMessage: "Hệ thống đang bảo trì định kỳ. Vui lòng quay lại sau ít phút!",
    allowRegistration: true,
    allowVoiceCalls: true,
    allowVideoCalls: true,
    allowFileUploads: true,
};

async function syncSystemConfigFromDB() {
    try {
        const configs = await prisma.systemConfig.findMany();
        configs.forEach((c) => {
            global.systemConfig[c.key] = c.value;
        });
        console.log("⚙️ [SystemConfig] Trạng thái bảo trì:", global.systemConfig.maintenanceMode ? "🔴 ĐANG BẬT" : "🟢 ĐANG TẮT");
    } catch (e) {
        console.warn("⚠️ [SystemConfig] Lỗi nạp cấu hình:", e.message);
    }
}
syncSystemConfigFromDB();
// Tự động đồng bộ mỗi 30s để đảm bảo mọi instance Render luôn bám sát cấu hình trong DB
setInterval(syncSystemConfigFromDB, 30000);

function getMaintenanceHtml(msg) {
    const customMsg = msg || "Hệ thống đang bảo trì định kỳ. Vui lòng quay lại sau ít phút!";
    return `<!DOCTYPE html>
<html lang="vi">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Bảo trì hệ thống | Chat Tho - Fi</title>
  <link rel="preconnect" href="https://fonts.googleapis.com">
  <link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
  <link href="https://fonts.googleapis.com/css2?family=Outfit:wght@600;700;800&family=Inter:wght@400;500;600&display=swap" rel="stylesheet">
  <style>
    * { box-sizing: border-box; margin: 0; padding: 0; }
    body {
      font-family: 'Inter', sans-serif;
      background: #020617;
      color: #f8fafc;
      min-height: 100vh;
      display: flex;
      align-items: center;
      justify-content: center;
      padding: 24px;
      background-image: radial-gradient(circle at 50% 30%, rgba(244, 63, 94, 0.15) 0%, transparent 65%);
    }
    .card {
      max-width: 480px;
      width: 100%;
      background: rgba(15, 23, 42, 0.9);
      border: 1px solid rgba(244, 63, 94, 0.35);
      box-shadow: 0 25px 50px -12px rgba(0, 0, 0, 0.8), 0 0 35px rgba(244, 63, 94, 0.25);
      backdrop-filter: blur(20px);
      border-radius: 24px;
      padding: 40px 32px;
      text-align: center;
    }
    .icon-box {
      width: 80px;
      height: 80px;
      background: rgba(244, 63, 94, 0.12);
      border: 2px solid rgba(244, 63, 94, 0.4);
      border-radius: 50%;
      display: flex;
      align-items: center;
      justify-content: center;
      font-size: 38px;
      margin: 0 auto 24px auto;
    }
    h1 {
      font-family: 'Outfit', sans-serif;
      font-size: 22px;
      font-weight: 800;
      color: #fff;
      margin-bottom: 8px;
    }
    .badge {
      display: inline-block;
      padding: 4px 12px;
      background: rgba(244, 63, 94, 0.2);
      color: #fb7185;
      border: 1px solid rgba(244, 63, 94, 0.4);
      border-radius: 20px;
      font-size: 11px;
      font-weight: 700;
      margin-bottom: 18px;
      text-transform: uppercase;
      letter-spacing: 0.5px;
    }
    .msg-box {
      background: rgba(0, 0, 0, 0.35);
      border: 1px dashed rgba(255, 255, 255, 0.15);
      border-radius: 12px;
      padding: 16px 18px;
      font-size: 14px;
      color: #e2e8f0;
      line-height: 1.6;
      margin-bottom: 24px;
      word-break: break-word;
    }
    .btn-reload {
      background: linear-gradient(135deg, #f43f5e, #e11d48);
      color: #fff;
      border: none;
      border-radius: 10px;
      padding: 12px 28px;
      font-size: 14px;
      font-weight: 700;
      cursor: pointer;
      box-shadow: 0 4px 15px rgba(244, 63, 94, 0.4);
      transition: all 0.2s;
    }
    .btn-reload:hover {
      transform: translateY(-2px);
      box-shadow: 0 8px 25px rgba(244, 63, 94, 0.6);
    }
    .footer {
      font-size: 11px;
      color: #64748b;
      margin-top: 24px;
    }
  </style>
</head>
<body>
  <div class="card">
    <div class="icon-box">🛠️</div>
    <h1>HỆ THỐNG ĐANG BẢO TRÌ</h1>
    <div class="badge">Tạm ngừng phục vụ</div>
    <div class="msg-box">${customMsg}</div>
    <button class="btn-reload" onclick="location.reload()">🔄 Thử tải lại trang</button>
    <div class="footer">Chat Tho - Fi • Quản trị hệ thống</div>
  </div>
</body>
</html>`;
}

// Cấu hình Cache-Control linh hoạt:
// Chặn cache đối với các API endpoints để luôn có dữ liệu mới nhất
// NGOẠI TRỪ avatar và cover photo (ảnh tĩnh nên để browser cache)
app.use("/api", (req, res, next) => {
    const url = req.originalUrl || req.url;
    // Cho phép browser cache ảnh avatar, cover photo, thumbnail, media tin nhắn và ảnh tin tức (giảm tải rất nhiều)
    if (url.match(/\/api\/(users\/[^/]+\/(avatar|cover)|chat\/(thumbnail|media-proxy|messages\/[^/]+\/media)|news\/(image\/[^/]+|[^/]+\/images\/[^/]+))/)) {
        return next();
    }
    res.setHeader("Cache-Control", "no-cache, no-store, must-revalidate, max-age=0");
    res.setHeader("Pragma", "no-cache");
    res.setHeader("Expires", "0");

    // 1. Luôn cho phép các API quản trị Admin và Health check
    if (url.startsWith("/api/admin") || url.startsWith("/api/health") || url.startsWith("/api/auth/login")) {
        return next();
    }

    // 2. Chế độ bảo trì hệ thống (Chặn toàn bộ người dùng thường)
    if (global.systemConfig?.maintenanceMode) {
        return res.status(503).json({
            success: false,
            maintenance: true,
            message: global.systemConfig.maintenanceMessage || "Hệ thống đang bảo trì định kỳ. Vui lòng quay lại sau ít phút!"
        });
    }

    // 3. Chặn đăng ký tài khoản mới nếu allowRegistration = false
    if (global.systemConfig?.allowRegistration === false && req.path === "/auth/register") {
        return res.status(403).json({
            success: false,
            message: "Tính năng đăng ký tài khoản mới hiện đang tạm đóng bởi Quản trị viên."
        });
    }

    // 4. Chặn tải tệp nếu allowFileUploads = false
    if (global.systemConfig?.allowFileUploads === false) {
        const isUpload = req.path.includes("/upload") || req.path.includes("/avatar") || (req.method === "POST" && req.path.includes("/media"));
        if (isUpload) {
            return res.status(403).json({
                success: false,
                message: "Tính năng tải tệp & hình ảnh hiện đang tạm khóa bởi Quản trị viên."
            });
        }
    }

    next();
});

// Chặn truy cập web app chính khi hệ thống đang bật chế độ bảo trì
app.use((req, res, next) => {
    if (global.systemConfig?.maintenanceMode) {
        const url = req.path;
        if (url.startsWith("/admin") || url.startsWith("/api/admin") || url.startsWith("/api/health") || url.startsWith("/health")) {
            return next();
        }
        if (req.method === "GET" && (url === "/" || url === "/index.html")) {
            res.setHeader("Content-Type", "text/html; charset=utf-8");
            res.setHeader("Cache-Control", "no-cache, no-store, must-revalidate");
            return res.status(503).send(getMaintenanceHtml(global.systemConfig.maintenanceMessage));
        }
    }
    next();
});

// Mở thư mục Flutter Web static
const flutterWebPath = path.join(__dirname, "flutter_frontend", "build", "web");
const staticPath = fs.existsSync(flutterWebPath) ? flutterWebPath : path.join(__dirname, "public");
const resolvedStaticRoot = path.resolve(staticPath);
console.log(`📂 Đang serve giao diện từ: ${staticPath}`);

function setStaticCacheHeaders(res, filePath, req) {
    const basename = path.basename(filePath);
    const versionQuery = req && req.query && typeof req.query.v === "string" ? req.query.v : "";
    const isContentHashed = /^[a-f0-9]{16}$/.test(versionQuery);

    // HTML, release/version manifests và Service Worker luôn revalidate để nhận diện bản build mới ngay tức thì
    if (
        basename === "index.html" ||
        basename === "release.json" ||
        basename === "version.json" ||
        basename === "offline-assets.json" ||
        basename.includes("service_worker") ||
        basename.includes("sw.js")
    ) {
        res.setHeader("Cache-Control", "public, max-age=0, must-revalidate");
        res.setHeader("Pragma", "no-cache");
        res.setHeader("Expires", "0");
    } else if (isContentHashed) {
        // Các bundle gắn hash ?v=<16-hex> thay đổi URL theo mỗi bản build -> cache bất biến 1 năm
        res.setHeader("Cache-Control", "public, max-age=31536000, immutable");
    } else if (filePath.match(/\.wasm$/) || filePath.includes(`${path.sep}canvaskit${path.sep}`)) {
        // CanvasKit runtime ổn định giữa các bản build; SW tự quản lý cache theo release
        res.setHeader("Cache-Control", "public, max-age=86400, stale-while-revalidate=604800");
    } else if (filePath.match(/\.(otf|ttf|woff|woff2)$/)) {
        res.setHeader("Cache-Control", "public, max-age=86400, stale-while-revalidate=604800");
    } else if (basename.endsWith(".js") || basename.endsWith(".css")) {
        // Scripts/CSS không gắn hash version -> revalidate bằng ETag để không trộn bản cũ/mới
        res.setHeader("Cache-Control", "public, max-age=0, must-revalidate");
    } else if (filePath.match(/\.(png|jpg|jpeg|svg|gif|webp|ico|mp3)$/)) {
        // Hình ảnh, âm thanh: Cache 7 ngày
        res.setHeader("Cache-Control", "public, max-age=604800, stale-while-revalidate=86400");
    }
}

// Phục vụ trực tiếp các file nén sẵn .br (Brotli) / .gz (Gzip) để giảm tải CPU server và tăng tốc tải lần đầu
app.use((req, res, next) => {
    if (req.method !== "GET" && req.method !== "HEAD") return next();
    const acceptEncoding = String(req.headers["accept-encoding"] || "");
    const acceptsBr = /\bbr\b/i.test(acceptEncoding);
    const acceptsGz = /\bgzip\b/i.test(acceptEncoding);
    if (!acceptsBr && !acceptsGz) return next();

    let decodedPath;
    try {
        decodedPath = decodeURIComponent(req.path);
    } catch (_) {
        return next();
    }
    if (decodedPath === "/") decodedPath = "/index.html";
    if (
        decodedPath.startsWith("/api/") ||
        decodedPath.startsWith("/uploads/") ||
        decodedPath.startsWith("/admin") ||
        decodedPath.startsWith("/socket.io") ||
        decodedPath.includes("..")
    ) {
        return next();
    }

    const baseName = path.basename(decodedPath);
    if (baseName.includes("service_worker") || baseName.includes("sw.js") || baseName === "release.json" || baseName === "version.json") {
        return next();
    }

    const candidate = path.resolve(resolvedStaticRoot, "." + decodedPath);
    if (!candidate.startsWith(resolvedStaticRoot + path.sep)) return next();

    let compressedPath = null;
    let encoding = null;
    if (acceptsBr && fs.existsSync(candidate + ".br")) {
        compressedPath = candidate + ".br";
        encoding = "br";
    } else if (acceptsGz && fs.existsSync(candidate + ".gz")) {
        compressedPath = candidate + ".gz";
        encoding = "gzip";
    }
    if (!compressedPath) return next();

    res.type(path.extname(candidate));
    res.setHeader("Content-Encoding", encoding);
    res.setHeader("Vary", "Accept-Encoding");
    setStaticCacheHeaders(res, candidate, req);
    return res.sendFile(compressedPath, { cacheControl: false }, (err) => {
        if (err && !res.headersSent) next();
    });
});

// Phục vụ static file tối ưu với ETag, Last-Modified và Cache thông minh
app.use(express.static(staticPath, {
    etag: true,
    lastModified: true,
    maxAge: "7d",
    setHeaders: (res, filePath) => setStaticCacheHeaders(res, filePath, res.req)
}));

// Mở thư mục chứa file upload cục bộ
const uploadsPath = path.join(__dirname, "uploads");
if (!fs.existsSync(uploadsPath)) {
    fs.mkdirSync(uploadsPath, { recursive: true });
}
app.use("/uploads", express.static(uploadsPath));

// Phục vụ giao diện Admin Control Center
const adminDashboardPath = path.join(__dirname, "admin_dashboard");
app.use("/admin", express.static(adminDashboardPath, {
    etag: true,
    lastModified: true,
    maxAge: "1h",
    setHeaders: (res, filePath) => {
        if (filePath.endsWith(".html")) {
            res.setHeader("Cache-Control", "no-cache, must-revalidate");
        }
    }
}));
app.get(/^\/admin(\/.*)?$/, (req, res, next) => {
    if (req.method === "GET") {
        const indexPath = path.join(adminDashboardPath, "index.html");
        if (fs.existsSync(indexPath)) {
            res.setHeader("Cache-Control", "no-cache, must-revalidate");
            return res.sendFile(indexPath);
        }
    }
    next();
});

app.get("/firebase-messaging-sw.js", (req, res) => {
    const swPath = fs.existsSync(path.join(flutterWebPath, "firebase-messaging-sw.js"))
        ? path.join(flutterWebPath, "firebase-messaging-sw.js")
        : path.join(__dirname, "public", "firebase-messaging-sw.js");
    res.sendFile(swPath);
});

// Import Routes
const authRoutes = require("./routes/auth.routes");
const chatRoutes = require("./routes/chat.routes");
const userRoutes = require("./routes/user.routes");
const aiRoutes = require("./routes/ai.routes");
const newsRoutes = require("./routes/news.routes");
const adminRoutes = require("./routes/admin.routes");
const adminAuth = require("./middlewares/adminAuth");

// API Health check cho kiểm tra trạng thái & Render keep-alive ping
app.get("/api/health", (req, res) => {
    res.status(200).json({ status: "ok", timestamp: new Date().toISOString() });
});

// Nhận telemetry log từ Flutter Web client
// Endpoint HTTP Fallback: Kết thúc cuộc gọi chắc chắn 100%
// [Call Status API] Kiểm tra trạng thái cuộc gọi theo thời gian thực (Polling Fallback)
app.get("/api/call/status", authMiddleware, (req, res) => {
    try {
        const { callerId, calleeId, room } = req.query;
        if (req.user.id !== callerId && req.user.id !== calleeId) return res.status(403).json({active:false});
        let isActive = false;
        let isAccepted = false;
        let callId = null;
        const mapSize = global.activeCalls ? global.activeCalls.size : -1;
        if (global.activeCalls) {
            const callCaller = callerId ? global.activeCalls.get(callerId) : null;
            const callCallee = calleeId ? global.activeCalls.get(calleeId) : null;
            if (callCaller && (!calleeId || callCaller.partnerId === calleeId)) {
              isActive = true;
              callId = callCaller.callId;
              if (callCaller.isAccepted) isAccepted = true;
            }
            if (callCallee && (!callerId || callCallee.partnerId === callerId)) {
              isActive = true;
              callId = callCallee.callId;
              if (callCallee.isAccepted) isAccepted = true;
            }
        }
        res.setHeader("Cache-Control", "no-store, no-cache, must-revalidate");
        res.status(200).json({ active: isActive, isAccepted: isAccepted, callId, t: Date.now() });
    } catch (e) {
        res.status(200).json({ active: false });
    }
});

app.post("/api/call/end", authMiddleware, async (req, res) => {
    try {
        const { callerId, connectedUserId, conversationId, callType, callId } = req.body || {};
        if (callerId !== req.user.id) return res.status(403).json({status:'forbidden'});
        const active = global.activeCalls?.get(req.user.id);
        if (!active || active.partnerId !== connectedUserId || (callId && active.callId !== callId)) return res.status(409).json({status:'expired'});
        console.log(`🔴 [HTTP API /api/call/end] Nhận lệnh kết thúc: caller=${callerId}, partner=${connectedUserId}, room=${conversationId}`);
        if (global.endCallCore) {
            await global.endCallCore({ callerId, targetId: connectedUserId, conversationId, callType, callId });
        }
        res.status(200).json({ status: "ok" });
    } catch (e) {
        console.error("Lỗi /api/call/end:", e);
        res.status(500).json({ error: e.message });
    }
});

app.post("/api/client_debug", (req, res) => {
    console.log("📱 [CLIENT TELEMETRY]", JSON.stringify(req.body));
    res.status(200).json({ status: "ok" });
});

// Tự động Self-Ping Render mỗi 10 phút để phòng chống Cold Start (ngủ ngầm trên Render free tier)
const RENDER_PING_URL = (process.env.RENDER_EXTERNAL_URL || "https://chat-tho-fi-vn-9s8u.onrender.com").replace(/\/$/, "");
if (RENDER_PING_URL) {
    setInterval(() => {
        try {
            const httpLib = RENDER_PING_URL.startsWith("https") ? require("https") : require("http");
            httpLib.get(`${RENDER_PING_URL}/api/health`, (response) => {
                // Heartbeat success
            }).on("error", () => {});
        } catch (e) {}
    }, 10 * 60 * 1000); // 10 phút / lần
}

// Serve index.html cho trang chủ /
app.get("/", (req, res) => {
    const indexPath = path.join(staticPath, "index.html");
    if (fs.existsSync(indexPath)) {
        res.setHeader("Cache-Control", "no-cache, must-revalidate");
        return res.sendFile(indexPath);
    }
    res.status(404).send("File index.html not found");
});

// API phụ trợ (Danh bạ) để xem danh sách tất cả người dùng và lấy ID dễ dàng
app.get("/api/users", authMiddleware, async(req, res) => {
    const users = await prisma.users.findMany({
        select: { id: true, username: true, fullName: true, isOnline: true },
    });
    res.json({ success: true, data: users });
});

// API Tìm kiếm GIF thông minh chuẩn Messenger (Việt & Anh)
app.get("/api/gifs/search", async (req, res) => {
    try {
        const rawQuery = (req.query.q || "bubu").trim();
        if (!rawQuery) {
            return res.json({ success: true, data: [] });
        }

        function removeAccents(str) {
            return str
                .normalize("NFD")
                .replace(/[\u0300-\u036f]/g, "")
                .replace(/đ/g, "d")
                .replace(/Đ/g, "D");
        }

        const normQuery = removeAccents(rawQuery).toLowerCase();

        const GIF_DICTIONARY = [
            {
                keys: ["bong da", "bongda", "football", "soccer", "da bong", "cau thu", "ronaldo", "messi"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/gif.gif", alt: "Bóng đá sôi động" },
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/gif.gif", alt: "Cầu thủ ăn mừng" }
                ]
            },
            {
                keys: ["goku", "dragonball", "7 vien ngoc rang", "songoku"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/gif.gif", alt: "Goku biến hình" }
                ]
            },
            {
                keys: ["naruto", "ninja", "sasuke"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/gif.gif", alt: "Naruto" }
                ]
            },
            {
                keys: ["spiderman", "nguoi nhen", "marvel", "superhero"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/gif.gif", alt: "Spiderman Dance" }
                ]
            },
            {
                keys: ["anime", "manga", "wifu"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/gif.gif", alt: "Anime Cute" }
                ]
            },
            {
                keys: ["bubu", "dudu", "bubu dudu", "gau bubu"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/bubu-dudu-bubu.gif", alt: "Bubu Dudu Cute" },
                    { url: "https://c.tenor.com/x8v1oNUOmg4AAAAC/bubu-dudu-bubu.gif", alt: "Bubu Dudu Hug" },
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/bubu-dudu-bubu.gif", alt: "Bubu Dudu Love" }
                ]
            },
            {
                keys: ["meo", "cat", "meo cute", "meo gat dau", "meo con"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/bubu-dudu-bubu.gif", alt: "Mèo cute" }
                ]
            },
            {
                keys: ["cho", "dog", "cun", "puppy", "cho hai"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/bubu-dudu-bubu.gif", alt: "Chú chó vui vẻ" }
                ]
            },
            {
                keys: ["yeu", "love", "heart", "tim", "thuong", "hon", "kiss"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/bubu-dudu-bubu.gif", alt: "Bày tỏ tình cảm" }
                ]
            },
            {
                keys: ["cuoi", "funny", "haha", "lol", "hai", "haivl", "cuoi bo"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/bubu-dudu-bubu.gif", alt: "Cười vui vẻ" }
                ]
            },
            {
                keys: ["buon", "sad", "khoc", "cry", "xot xa"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/bubu-dudu-bubu.gif", alt: "Buồn khóc" }
                ]
            },
            {
                keys: ["nhay", "dance", "dancin", "quau"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/bubu-dudu-bubu.gif", alt: "Nhảy múa" }
                ]
            },
            {
                keys: ["chao", "hello", "hi", "bye", "tam biet"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/bubu-dudu-bubu.gif", alt: "Xin chào" }
                ]
            },
            {
                keys: ["soc", "wow", "shocked", "ngac nhien"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/bubu-dudu-bubu.gif", alt: "Ngạc nhiên" }
                ]
            },
            {
                keys: ["tuc gian", "angry", "nong", "gat"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/bubu-dudu-bubu.gif", alt: "Tức giận" }
                ]
            },
            {
                keys: ["an", "food", "eat", "mon an", "ngon"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/bubu-dudu-bubu.gif", alt: "Ăn uống" }
                ]
            },
            {
                keys: ["xe", "car", "motorbike", "o to", "dua xe"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/gif.gif", alt: "Xe đẹp" }
                ]
            },
            {
                keys: ["meme", "troll", "hai hước"],
                gifs: [
                    { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/bubu-dudu-bubu.gif", alt: "Meme hài" }
                ]
            }
        ];

        let results = [];
        GIF_DICTIONARY.forEach(item => {
            const matched = item.keys.some(k => normQuery.includes(k) || k.includes(normQuery));
            if (matched) {
                results.push(...item.gifs);
            }
        });

        if (results.length === 0) {
            results = [
                { url: "https://media.tenor.com/x8v1oNUOmg4AAAAC/bubu-dudu-bubu.gif", alt: rawQuery },
                { url: "https://media.tenor.com/x8v1oNUOmg4AAAAM/bubu-dudu-bubu.gif", alt: rawQuery }
            ];
        }

        res.json({ success: true, data: results });
    } catch (err) {
        console.error("Lỗi tìm kiếm GIF server:", err);
        res.json({ success: true, data: [] });
    }
});

// API Tìm kiếm người dùng bằng Tên, Username, SĐT, Email (Tính năng kết bạn)
app.get("/api/users/search", authMiddleware, userController.searchUsers);

// API Lấy danh sách bạn bè đã kết bạn
app.get("/api/users/friends", authMiddleware, userController.getFriends);

// API Xóa bạn bè
app.delete("/api/users/friends/:friendId", authMiddleware, userController.deleteFriend);
app.post("/api/users/friends/:friendId/delete", authMiddleware, userController.deleteFriend);
app.post("/api/users/friends/delete", authMiddleware, userController.deleteFriend);

// API Lấy danh sách thông báo
app.get("/api/users/notifications", async(req, res) => {
    try {
        const authHeader = req.headers.authorization;
        const token = authHeader ? authHeader.split(" ")[1] : null;
        if (!token)
            return res.status(401).json({ success: false, message: "Unauthorized" });

        const decoded = jwt.verify(token, process.env.JWT_SECRET);
        const notifications = await prisma.notifications.findMany({
            where: { userId: decoded.id },
            orderBy: { createdAt: "desc" },
            include: {
                Sender: { select: { id: true, fullName: true } },
            },
        });
        const mappedNotifications = notifications.map((n) => {
            if (n.Sender) {
                return {
                    ...n,
                    Sender: {
                        ...n.Sender,
                        avatar: `/api/users/${n.Sender.id}/avatar`,
                    },
                };
            }
            return n;
        });
        res.json({ success: true, data: mappedNotifications });
    } catch (error) {
        res.status(500).json({ success: false, message: error.message });
    }
});

// API Đánh dấu đã đọc tất cả thông báo
app.patch("/api/users/notifications/read-all", authMiddleware, async(req, res) => {
    try {
        await prisma.notifications.updateMany({
            where: { userId: req.user.id, isRead: false },
            data: { isRead: true },
        });
        res.json({ success: true });
    } catch (error) {
        res.status(500).json({ success: false, message: error.message });
    }
});

// API Đánh dấu đã đọc thông báo
app.patch("/api/users/notifications/:id/read", authMiddleware, async(req, res) => {
    try {
        const { id } = req.params;
        const result = await prisma.notifications.updateMany({
            where: { id, userId: req.user.id },
            data: { isRead: true },
        });
        if (result.count === 0) {
            return res
                .status(404)
                .json({ success: false, message: "Không tìm thấy thông báo." });
        }
        res.json({ success: true });
    } catch (error) {
        res.status(500).json({ success: false, message: error.message });
    }
});

// API để xác thực token và lấy thông tin user (cho tính năng tự động đăng nhập)
app.get("/api/auth/me", async(req, res) => {
    try {
        const authHeader = req.headers.authorization;
        const token = authHeader ? authHeader.split(" ")[1] : null;

        if (!token) {
            return res
                .status(401)
                .json({ success: false, message: "Không tìm thấy token." });
        }

        const decoded = jwt.verify(token, process.env.JWT_SECRET);
        const user = await prisma.users.findUnique({
            where: { id: decoded.id },
            select: {
                id: true,
                username: true,
                fullName: true,
                email: true,
                phone: true,
                bio: true,
                role: true,
                isBlocked: true,
                isOnline: true,
                lastActive: true,
                createdAt: true,
                updatedAt: true
            }
        });

        if (!user)
            return res
                .status(404)
                .json({ success: false, message: "User không tồn tại." });
        if (user.isBlocked) {
            return res
                .status(403)
                .json({ success: false, message: "Tài khoản của bạn đã bị khóa." });
        }
        // Map avatar & coverPhoto sang URL tĩnh để trả về client
        const mappedUser = {
            ...user,
            avatar: `/api/users/${user.id}/avatar`,
            coverPhoto: `/api/users/${user.id}/cover`,
        };
        res.json({ success: true, data: mappedUser });
    } catch (error) {
        res
            .status(401)
            .json({ success: false, message: "Token không hợp lệ hoặc đã hết hạn." });
    }
});

// Sử dụng Routes
app.use("/api/auth", authRoutes);
app.use("/api/chat", chatRoutes);
app.use("/api/users", userRoutes); // Mount các API user (profile, cover) vào đây
app.use("/api/ai", aiRoutes);
app.use("/api/news", newsRoutes);
app.use("/api/admin", adminAuth, adminRoutes);

// --- TÍNH NĂNG UPLOAD AVATAR ---
// Đảm bảo thư mục lưu trữ tồn tại
const avatarDir = path.join(__dirname, "public", "avatars");
if (!fs.existsSync(avatarDir)) fs.mkdirSync(avatarDir, { recursive: true });

const storage = multer.diskStorage({
    destination: (req, file, cb) => cb(null, avatarDir),
    filename: (req, file, cb) =>
        cb(null, `avatar_${Date.now()}${path.extname(file.originalname)}`),
});
const upload = multer({ storage });

app.post("/api/users/avatar", async(req, res) => {
    try {
        // Xác thực Token thủ công
        const authHeader = req.headers.authorization;
        const token = authHeader ? authHeader.split(" ")[1] : null;

        if (!token)
            return res.status(401).json({ message: "Không có quyền truy cập" });
        const decoded = jwt.verify(token, process.env.JWT_SECRET);

        const { avatar } = req.body; // Base64 string from client
        if (!avatar)
            return res.status(400).json({ message: "Vui lòng chọn ảnh đại diện" });

        // Tải avatar lên Supabase Storage và lưu URL sạch vào Database
        const storageService = require("./services/storage.service");
        const publicAvatarUrl = await storageService.processUpload(avatar, "avatar", "avatar.jpg", decoded.id);

        clearUserImageCache(decoded.id);
        await prisma.users.update({
            where: { id: decoded.id },
            data: { avatar: publicAvatarUrl },
        });

        res.json({ success: true, avatarUrl: publicAvatarUrl });
    } catch (error) {
        console.error("Lỗi upload avatar:", error);
        res
            .status(500)
            .json({ message: "Lỗi server khi lưu ảnh đại diện", details: error.message });
    }
});

// --- API LƯU FCM TOKEN CỦA THIẾT BỊ (HỖ TRỢ ĐA THIẾT BỊ PWA & MOBILE) ---
app.post("/api/users/fcm-token", async(req, res) => {
    try {
        const authHeader = req.headers.authorization;
        const token = authHeader ? authHeader.split(" ")[1] : null;
        if (!token)
            return res.status(401).json({ message: "Không có quyền truy cập" });

        const decoded = jwt.verify(token, process.env.JWT_SECRET);
        const { fcmToken, platform = 'web', deviceId } = req.body;

        if (!fcmToken) {
            return res.status(400).json({ success: false, message: "Thiếu fcmToken" });
        }

        const {registerPushDevice} = require('./services/push_devices.service');
        await registerPushDevice(prisma, decoded.id, {fcmToken, platform, deviceId}, req.headers['user-agent'] || '');

        res.json({ success: true, message: "Lưu mã thiết bị thành công" });
    } catch (error) {
        res.status(500).json({ success: false, message: error.message });
    }
});

// --- API GỬI THÔNG BÁO THỬ NGHIỆM ĐẾN THIẾT BỊ NGƯỜI DÙNG (TEST PUSH) ---
app.post("/api/users/test-push", async (req, res) => {
    try {
        const authHeader = req.headers.authorization;
        const token = authHeader ? authHeader.split(" ")[1] : null;
        if (!token) return res.status(401).json({ message: "Không có quyền truy cập" });

        const decoded = jwt.verify(token, process.env.JWT_SECRET);
        const { sendPushNotification } = require("./controllers/chat.controller");

        const result = await sendPushNotification(
            decoded.id,
            "🔔 Chat Tho-Fi - Thông báo thử nghiệm",
            "Đây là thông báo thử trên thiết bị của bạn.",
            { type: "test_notification" }, false, {deviceId: req.body.deviceId}
        );

        if (!result || result.successCount === 0) {
            return res.status(503).json({success: false, message: result?.reason || 'Firebase chưa gửi được thông báo đến thiết bị. Hãy đăng ký lại rồi thử.'});
        }
        res.json({ success: true, successCount: result.successCount, message: "Firebase đã nhận yêu cầu gửi thông báo thử nghiệm." });
    } catch (error) {
        console.error("Lỗi gửi test-push:", error);
        res.status(500).json({ success: false, message: error.message });
    }
});

require('./services/push_probe.service').installPushProbeRoutes(app, {
    jwt, prisma,
    send: (...args) => require('./controllers/chat.controller').sendPushNotification(...args),
    receiptUrl: (process.env.RENDER_EXTERNAL_URL || 'https://chat-tho-fi-vn-9s8u.onrender.com').replace(/\/$/, '') + '/api/users/push-receipt'
});

// Middleware xử lý lỗi chung (Global Error Handler)
app.use((err, req, res, next) => {
    console.error("🔥 [Global Error] Lỗi Server:", err);
    res.status(err.status || 500).json({
        success: false,
        message: "Đã xảy ra lỗi hệ thống ở phía server.",
        error: err.message
    });
});

// SPA Fallback cho Flutter Web (Tương thích 100% với Express 5.x)
app.use((req, res, next) => {
    if (req.method === "GET" && !req.path.startsWith("/api") && !req.path.startsWith("/socket.io") && !req.path.startsWith("/uploads") && !req.path.startsWith("/admin")) {
        // Nếu đang bật chế độ bảo trì, phục vụ trang thông báo bảo trì trực tiếp
        if (global.systemConfig?.maintenanceMode) {
            res.setHeader("Cache-Control", "no-cache, no-store, must-revalidate");
            return res.status(503).send(getMaintenanceHtml(global.systemConfig.maintenanceMessage));
        }

        const indexPath = path.join(staticPath, "index.html");
        if (fs.existsSync(indexPath)) {
            res.setHeader("Cache-Control", "public, max-age=0, must-revalidate");
            return res.sendFile(indexPath, { cacheControl: false });
        }
    }
    next();
});

// Tích hợp Socket Handler
const socketHandler = require("./sockets/socketHandler");
socketHandler(io);

const PORT = process.env.PORT || 3000;

server.listen(PORT, process.env.LEGACY_BIND || '0.0.0.0', () => {
    console.log(`=========================================`);
    console.log(`🚀 Server đang chạy tại: http://localhost:${PORT}`);
    console.log(`=========================================`);

    // ============================================
    // KEEP-ALIVE: Ngăn Neon DB ngủ đông (cold start)
    // Neon DB free tier tự ngắt kết nối sau ~5 phút không hoạt động
    // Ping mỗi 4 phút để giữ kết nối luôn sẵn sàng
    // ============================================
    const DB_PING_INTERVAL = 4 * 60 * 1000; // 4 phút
    setInterval(async() => {
        try {
            await prisma.$queryRaw `SELECT 1`;
            console.log("🟢 [Keep-alive] DB ping thành công");
        } catch (err) {
            console.warn("🟡 [Keep-alive] DB ping thất bại:", err.message);
        }
    }, DB_PING_INTERVAL);

    // ============================================
    // KEEP-ALIVE: Ngăn Render.com ngủ đông (sleep)
    // Render free tier tự sleep sau 15 phút không có HTTP request
    // Self-ping mỗi 14 phút để server luôn thức
    // ============================================
    const RENDER_URL = process.env.RENDER_EXTERNAL_URL || "";
    if (RENDER_URL) {
        const https = require("https");
        const http = require("http");
        const SELF_PING_INTERVAL = 14 * 60 * 1000; // 14 phút
        setInterval(() => {
            const client = RENDER_URL.startsWith("https") ? https : http;
            client.get(`${RENDER_URL}/health`, (res) => {
                console.log(`🟢 [Keep-alive] Self-ping Render: ${res.statusCode}`);
            }).on("error", (err) => {
                console.warn("🟡 [Keep-alive] Self-ping thất bại:", err.message);
            });
        }, SELF_PING_INTERVAL);
        console.log(`🔄 Keep-alive self-ping đã bật cho: ${RENDER_URL}`);
    }

    // ============================================
    // News uses bounded RSS requests and a shared ten-minute cache on demand.
    // It does not scan or delete database history, or compete with chat queries.

});

// Health check endpoint (dùng bởi self-ping)
app.get("/health", (req, res) => res.json({ status: "ok", time: new Date().toISOString() }));
