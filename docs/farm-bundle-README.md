# EtchRay Farm server bundle

This archive contains the EtchRay Farm server, its web console and the files needed to run it on a
Linux PC, either directly or with Docker Compose.

## What is in this bundle

- `etchrayd` — the EtchRay Farm server
- `web/` — the built browser console, served automatically by `etchrayd`
- `Dockerfile`, `compose.yaml`, `compose.host.yaml`, `compose.published.yaml`, `entrypoint.sh` — optional Docker setup (the daemon plus Caddy for HTTP/HTTPS)
- `docs/farm-getting-started.md` — full setup guide (machines, USB devices, Caddy, backups)
- `README.md`, `CHANGELOG.md`, `LICENSE`, `NOTICE`, `BUILD-INFO.txt`

## Option 1: run directly on Linux

The bundle is built for x86-64 Linux. On the farm PC, from the unpacked folder:

```sh
./etchrayd --data ./etchray-data
```

The server looks for `web/` beside `etchrayd` automatically. On the first start it prints a local
address with a one-time setup token and also writes the token to `./etchray-data/admin-token`:

```text
EtchRay Farm 0.3.7
  address   http://127.0.0.1:8788/?token=...
```

Open that address in a browser on the same network (replace `127.0.0.1` with the farm PC's address),
paste the token and create the first admin account. After that the console uses username/password;
`admin-token` is ignored.

By default the server listens on `0.0.0.0:8788` and stores its configuration, `etchray.db` and
tokens in `./etchray-data`. To use another bind address or port, set `ETCHRAY_BIND`, for example:

```sh
ETCHRAY_BIND=0.0.0.0:9000 ./etchrayd --data ./etchray-data
```

Stop it with `Ctrl+C`. Run it under systemd, tmux or another process supervisor for an always-on
installation.

## Option 2: run with Docker Compose (recommended)

Requirements: Linux with Docker Engine and Docker Compose v2.24 or newer.

Every release publishes the farm image to GitHub Container Registry
(`ghcr.io/waltersenekal/etchray-farm`, tagged with the version and `latest`). To pull that image
instead of building locally, run these commands from the unpacked bundle folder:

```sh
docker compose -f compose.published.yaml up -d
docker compose -f compose.published.yaml ps
docker exec etchrayd-dev cat /data/admin-token
```

`compose.published.yaml` uses host networking already. Set `ETCHRAY_FARM_VERSION=0.3.7` to pin a
release instead of `latest`.

To build the image from the bundle's own `etchrayd` and `web/` files instead, run:

```sh
docker compose up -d --build
docker compose ps
docker exec etchrayd-dev cat /data/admin-token
```

Open `http://<farm-pc>:8788/` (direct to the daemon), paste the token and create the admin account.
The SQLite database, config and certificate files live in the `etchray-farm_etchray-data` Docker
volume. The compose stack also starts Caddy, which serves the HTTP/HTTPS front doors configured
under **Access** in the console (80/443 by default). HTTPS uses a self-signed certificate.

For **Send to Farm** in the desktop app, set **Farm server** to either the direct
`http://<farm-pc>:8788` address or `http://<farm-pc>/` / `https://<farm-pc>/` through Caddy. For
self-signed HTTPS tick **Accept the farm's self-signed certificate**. Do not put `https://` on
`:8788` — the daemon's port is plain HTTP.

If `https://127.0.0.1/` or `https://<farm-pc>/` says connection refused, check that the Caddy
container is running (`docker compose ps` should list `etchray-caddy`) and that HTTPS is enabled
under **Access** in the console. The direct `http://<farm-pc>:8788/` port does not need Caddy.

To reset everything, including the token and jobs:

```sh
docker compose down -v
```

### Host networking and USB lasers

For Ethernet Ruida controllers and the simplest access to the host network, use the host-networking
override (Linux only):

```sh
docker compose -f compose.yaml -f compose.host.yaml up -d --build
```

For a USB serial laser, pass the stable `/dev/serial/by-id/...` device to the service in
`compose.host.yaml`, for example:

```yaml
services:
  etchrayd:
    devices:
      - /dev/serial/by-id/usb-YourDeviceHere:/dev/etchray/grbl
```

Then enter `/dev/etchray/grbl` as the machine's serial port in the console. Docker Desktop on
Windows/macOS cannot pass USB serial devices to Linux containers; run the farm on a Linux PC or VM.
The full guide in `docs/farm-getting-started.md` covers adding Ruida, GRBL, galvo and LaserPecker
machines, the console, backups and troubleshooting.

> The desktop app and the farm server cannot both talk to the same laser at the same time. Serial
> ports are exclusive and Ruida uses fixed reply port 40200.

## Adding machines

After signing in, open **Machines** in the console. Machines can also be edited in
`/data/config.toml` (or `./etchray-data/config.toml` when running directly) and the server restarted.
The console can import `.erdev` device files exported from the EtchRay desktop app.
