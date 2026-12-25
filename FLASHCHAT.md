# FlashChat

The Flutter client retains the original package IDs, data services and Socket.IO protocol. Drafts live in memory per conversation and are reset on account change. The optional WebAssembly normalizer loads after the web page is ready. Dart handles missing WebAssembly, offline startup and long strings.

## Build

Use Flutter 3.50.4, Rust stable and Node 20 or newer. From the project root:

```sh
rustup target add wasm32-unknown-unknown
cargo test --manifest-path rust-search/Cargo.toml
cargo build --manifest-path rust-search/Cargo.toml --release --target wasm32-unknown-unknown
cp rust-search/target/wasm32-unknown-unknown/release/flash_search.wasm flutter_frontend/web/
cd flutter_frontend
flutter pub get
flutter test test/conversation_search_test.dart
flutter build web --release --no-web-resources-cdn
cd ..
node scripts/patch-pages-bundle.js
node scripts/add-workers-domain.js
node scripts/prepare-web-release.js
```

Rebuild from source before deploying Pages. Generated web bundles tracked in the original repository are not the preview build.

## Native backend

The root Dockerfile compiles rust-backend and runs flashchat-api as an unprivileged process. The runtime has no Node, Prisma CLI, or JavaScript fallback. Keep the old sources for contract checks and rollback. Build Docker from the repository root with a complete checkout including public, admin_dashboard and uploads. Pages serves the separate Flutter build.

Use the existing DATABASE_URL (PostgreSQL with TLS), JWT_SECRET and PORT. BIND_HOST defaults to loopback outside Docker. The pool allows four connections. No schema migration is included. Use FRONTEND_URL for invitations and reset links. R2 uses R2_ACCOUNT_ID, R2_ACCESS_KEY_ID, R2_SECRET_ACCESS_KEY, R2_BUCKET_NAME and R2_PUBLIC_DOMAIN. Supabase uploads use SUPABASE_URL and SUPABASE_KEY. Never put these settings in the Flutter bundle.

Optional integrations include FIREBASE_SERVICE_ACCOUNT for FCM, TURN_URLS with TURN_SHARED_SECRET or TURN_USERNAME and TURN_CREDENTIAL for call relays, and GEMINI_API_KEY and GEMINI_MODEL for the assistant. Leave Gemini disabled until the user supplies their own key. The assistant endpoints return 503 without it.

## Verification

Run cargo fmt --check, cargo test --locked and cargo build --locked in rust-backend. Run node contracts.cjs, node shell.cjs and npm install followed by node integration.mjs from rust-backend/checks with Node 22+. FLASH_TEST_BIN can point to a separate Cargo target. Ports 56138 and 39721 must be free. The tests start a disposable PostgreSQL instance and a standalone Rust process. They use a simplified schema, fake data, local Socket.IO clients, and nonfunctional cloud credentials. The contracts check compares declarations and event names only.

## Rollout

The original Render service follows main. Keep changes on upgrade/mobile-chat until quota and service configuration have been verified. Before rollout, exercise an existing account, database compatibility, legacy media, a real upload, notification delivery, WebRTC audio/video, and the admin UI. The health endpoint confirms HTTP availability only. Use a previous working deployment for rollback. Do not switch application clients or create a second paid service for testing.
