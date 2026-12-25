FROM rust:1-bookworm AS build
WORKDIR /build
COPY rust-backend/Cargo.toml rust-backend/Cargo.lock ./
COPY rust-backend/src ./src
RUN cargo build --locked --release -j 2

FROM debian:bookworm-slim
COPY --from=build /build/target/release/flashchat-api /usr/local/bin/flashchat-api
WORKDIR /app
COPY admin_dashboard ./admin_dashboard
COPY public ./public
COPY uploads ./uploads
ENV BIND_HOST=0.0.0.0
USER 65534:65534
EXPOSE 3000
ENTRYPOINT ["/usr/local/bin/flashchat-api"]
