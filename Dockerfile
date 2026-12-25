FROM rust:1-bookworm AS reads
WORKDIR /reads
COPY rust-backend/Cargo.toml rust-backend/Cargo.lock ./
COPY rust-backend/src ./src
RUN cargo build --locked --release -j 2

FROM node:20-slim

# Install OpenSSL for Prisma
RUN apt-get update -y && apt-get install -y openssl

WORKDIR /app

# Copy package files
COPY package*.json ./
RUN npm install --ignore-scripts

# Copy source code (includes prebuilt Flutter Web assets built with --web-renderer html)
COPY . .

# Generate Prisma client
RUN npx prisma generate

COPY --from=reads /reads/target/release/flashchat-api /usr/local/bin/flashchat-api
ENV FLASH_RUST_BIN=/usr/local/bin/flashchat-api
EXPOSE 3000

CMD ["node", "server.js"]
