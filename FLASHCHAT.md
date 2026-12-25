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

The Dockerfile builds the Rust service and sets FLASH_RUST_BIN. For an existing Node deployment, build with `cargo build --locked --release --manifest-path rust-backend/Cargo.toml` and set FLASH_RUST_BIN to the absolute path of the flashchat-api executable. Use the existing PostgreSQL DATABASE_URL with TLS. No new tables are needed.

Express authenticates users and hands off message searches and pins to a Rust child process on a random loopback port. The process gets an ephemeral internal token. Its pool uses at most two additional connections. Unset FLASH_RUST_BIN and restart to use Prisma only. Other routes, uploads, calls and sockets still run in Node. Before production rollout, check both endpoints against a staging database, including deleted messages, nonmembers, a revoked session and a real user's pins. Never commit credentials.
