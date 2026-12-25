# syntax=docker/dockerfile:1

# The farm console, built with Vite.
FROM node:22-alpine AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

# The server. Only etchrayd's dependencies are compiled; the desktop app is not built here.
FROM rust:1.101-bookworm AS build
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libudev-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release -p etchrayd --locked

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tini fonts-dejavu-core libudev1 \
    && rm -rf /var/lib/apt/lists/*

# Non-root. dialout/video are for USB lasers and cameras when they are passed in.
RUN useradd --create-home --uid 1000 --groups dialout,video etchray \
    && mkdir -p /data /app/web \
    && chown -R etchray:etchray /data /app/web

COPY --from=build /src/target/release/etchrayd /usr/local/bin/etchrayd
COPY --from=web /web/dist /app/web
COPY LICENSE NOTICE /usr/share/doc/etchray/
COPY --chmod=755 docker/entrypoint.sh /usr/local/bin/entrypoint.sh

ENV ETCHRAY_DATA=/data \
    ETCHRAY_WEB=/app/web \
    RUST_LOG=info

LABEL org.opencontainers.image.title="EtchRay Farm server" \
      org.opencontainers.image.description="Self-hosted laser farm server and web console" \
      org.opencontainers.image.source="https://github.com/waltersenekal/EtchRay" \
      org.opencontainers.image.licenses="GPL-3.0-or-later"

VOLUME ["/data"]
EXPOSE 8788

HEALTHCHECK --interval=20s --timeout=3s --start-period=5s --retries=3 \
    CMD ["etchrayd", "--healthcheck"]

# The entrypoint starts as root only long enough to fix the volume's ownership, then drops to
# the etchray user; the server itself never runs as root.
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/entrypoint.sh"]
