# EtchRay Farm server image built from the prebuilt bundle files.
# Build from the unpacked EtchRayFarm-*-linux-x86_64 folder with:
#
#   docker compose up -d --build
#
# Use the current Debian stable: the bundled etchrayd is built with the release toolchain and may
# need a newer glibc than bookworm provides.
FROM debian:trixie-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates tini fonts-dejavu-core libudev1 util-linux \
    && rm -rf /var/lib/apt/lists/*

# Non-root service user. dialout/video allow USB lasers and cameras when passed in.
RUN useradd --create-home --uid 1000 --groups dialout,video etchray \
    && mkdir -p /data /app/web \
    && chown -R etchray:etchray /data /app/web

COPY etchrayd /usr/local/bin/etchrayd
COPY web/ /app/web/
COPY LICENSE NOTICE /usr/share/doc/etchray/
COPY entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod 755 /usr/local/bin/entrypoint.sh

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

ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/entrypoint.sh"]
