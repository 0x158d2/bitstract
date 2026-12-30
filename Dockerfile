# Docker untuk backend BitStract (server Rust + halaman web + Kubo otomatis).
# Netlify tidak bisa menjalankan image ini; pakai VPS / Render / Railway / Fly / Koyeb.
#
#   docker build -t bitstract .
#   docker run -d -p 8787:8787 -v bitstract-data:/data --name bitstract bitstract
#
# Data (SQLite, blockstore, CAR, kunci master, node Kubo) disimpan di volume /data.

FROM rust:1-slim AS build
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tar \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /app/target/release/bitstract /usr/local/bin/bitstract
COPY --from=build /app/target/release/bitstract-verify /usr/local/bin/bitstract-verify
COPY web ./web
# PORT dipakai kalau platform hosting mengisinya (Render/Railway/Fly); kalau tidak, 8787.
ENV PORT=8787 \
    BITSTRACT_DATA_DIR=/data \
    BITSTRACT_WEB_DIR=/app/web
VOLUME /data
EXPOSE 8787
CMD ["bitstract"]
