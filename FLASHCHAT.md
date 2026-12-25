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

## Rust service

The Docker entry point runs flashchat-api on PORT (default 3000). Set JWT_SECRET and DATABASE_URL in the hosting environment, along with the existing Node configuration. Use a TLS PostgreSQL URL. Keep up to four extra database connections available. No new tables are required.

Rust handles authentication, account creation, reset tokens, conversation lists, paginated history, search, pins and message insertion. FLASH_COMPAT=1 starts server.js on loopback (LEGACY_PORT defaults to 3101). Node prepares uploads and message payloads, calls the private Rust writer, then handles Socket.IO and push delivery. Other endpoints including groups, admin, calls and media still require Node. Running node server.js directly uses the original Prisma writer. Do not configure FLASH_WRITER or FLASH_KEY manually.

The Pages preview uses the existing backend until a separate server rollout. Verify production schema compatibility, login with existing accounts, delivery to two devices, upload, push and calling on staging before switching traffic. The health endpoint reports the HTTP process only.

## Local checks

Run cargo test --locked and cargo build --locked in rust-backend. From rust-backend/checks run npm install, node integration.mjs and node shell.cjs with Node 22+. If using a separate Cargo target directory set FLASH_TEST_BIN to the absolute binary path. Use an unprivileged account. The integration suite uses a temporary PostgreSQL instance with simplified fixture tables and simulated compatibility servers on loopback. Ports 56138, 39721 and 39722 must be available. The shell test measures cached HTML response time only.
