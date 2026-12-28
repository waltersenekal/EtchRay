# EtchRay Farm in Docker

## Published image

Releases publish `ghcr.io/waltersenekal/etchray-farm:<version>` (and `:latest`). To run that image
without building from source:

```sh
docker compose -f docker/compose.published.yaml up -d
docker exec etchrayd-dev cat /data/admin-token   # first start only
```

`docker/compose.published.yaml` uses host networking (Linux only) and includes Caddy. Pin a release
with `ETCHRAY_FARM_VERSION=0.3.7`, or track `latest` by default.

The rest of this file covers building and running the source checkout for development.

## Building from the source checkout

The image contains the server and the built web console. The first start writes
`/data/config.toml` with no machines; add them under **Machines** in the console. The Python
simulators in `simulator/` use `/tmp/etchray-grbl` (GRBL) and `127.0.0.1:50200` (Ruida).

```sh
docker compose -f docker/compose.yaml up -d --build
docker exec etchrayd-dev cat /data/admin-token   # first start only
```

Open `http://<host>:8788/`, paste the token, and create the admin account. After that the token is
disabled and the console uses username/password.

The compose files also start Caddy, on host networking. It proxies to the daemon and reloads
whenever the daemon rewrites `/data/Caddyfile`. An admin turns HTTP and HTTPS on or off under
**Access** in the console and picks their ports (80/443 by default; any free port works); HTTPS uses
a self-signed certificate stored in `/data/tls`, so the browser warns until it is trusted once.
Locked out:

```sh
docker stop etchrayd-dev
docker run --rm -v etchray-farm_etchray-data:/data etchray-farm:dev --reset-admin alice
docker start etchrayd-dev
```

## Testing with the Python simulators

Start the simulators first:

```sh
simulator/grbl/Grbl1.sh
simulator/ruida/Ruida1.sh
```

### Ruida (works through the network)

Use host networking so `127.0.0.1` in the container is the host:

```sh
docker compose -f docker/compose.yaml -f docker/compose.host.yaml up -d --build
```

Alternatively keep bridge networking and set the machine's `ip` to the host address
(`host.docker.internal` with an `extra_hosts` entry, or the host's LAN IP). The simulator must then
listen on `0.0.0.0`, for example `simulator/ruida/Ruida1.sh --host 0.0.0.0`.

### GRBL (a host PTY is not visible in the container)

A pseudo-terminal is a host device. The container cannot open `/tmp/etchray-grbl` unless the PTY
(and the symlink) are made visible, which is awkward and not recommended. For the GRBL simulator,
run the farm directly on the host instead:

```sh
cargo run -p etchrayd -- --data ./etchray-data --web-dir web/dist
```

Docker is the right home for a farm with real USB or Ethernet machines: pass the USB device in
`compose.yaml` (`devices: ["/dev/serial/by-id/...:/dev/etchray-grbl"]`) and use host networking for
Ruida over Ethernet. Docker Desktop on Windows/macOS cannot pass USB serial devices.

## Editing the configuration

`/data/config.toml` is a normal file in the `etchray-farm_etchray-data` volume. Edit it and restart:

```sh
docker cp etchrayd-dev:/data/config.toml ./config.toml
$EDITOR config.toml
docker cp ./config.toml etchrayd-dev:/data/config.toml
docker restart etchrayd-dev
```

Reset everything (including the token and jobs): `docker compose -f docker/compose.yaml down -v`.

If the volume was created by the earlier simulated-driver build, its `config.toml` still says
`driver = "dummy-serial"` / `"dummy-ethernet"`; those drivers are gone. Reset the volume or edit the
entries to `grbl`/`ruida` as shown in the generated default.
