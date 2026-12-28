# EtchRay Farm — server and web console

> Setting it up for the first time? Start with
> [farm-getting-started.md](farm-getting-started.md); this document is the design rationale.

Status: **shipped since EtchRay 0.3.6 as the EtchRay Farm release bundle, now also published as a Docker image**. This document is the
design rationale; the section [Implemented so far](#implemented-so-far) lists what runs today and
what is still planned.

## The product

One always-on process next to the machines owns every controller, every queue, every job, the
camera feeds and the audit trail. Clients are replaceable:

- **Desktop app (the CAD seat)** — edits locally, then *Send to Farm* to queue the design on one
  or more machines. This is the near-term product (decision "B").
- **Browser console** — the farm overview and per-machine pages, for any phone, tablet or laptop
  on the network.
- **Jobs are owned by the server, never by a client.** Closing a tab, losing Wi-Fi or restarting a
  laptop never stops a cut. Only an explicit Stop does.

A browser editor is **not** part of this phase. The web console is read-only for designs and can
change per-job overrides only; full editing stays in the desktop app until M3, if it is ever worth
building.

## Design decisions (settled)

| Area | Decision |
|---|---|
| Server | `etchrayd`, one process, one Docker container; any Linux PC that can run Docker and see its serial/USB/Ethernet devices |
| Machines | Multiple, USB and Ethernet mixed, **no artificial limit**; capacity is whatever the host can do, with a first-run system check |
| Starting | Queue as much as you like; **every job needs a human Start** (a laser is not a 3D printer) |
| Safety | `awaiting_unload` after every job; service lock; optional hardware button; interlocks later |
| Clients | Desktop app = CAD; browser = console; design snapshots are immutable per batch |
| Auth | First-run admin token creates the first admin; then username/password, `admin` and `user` roles, per-user API tokens; kiosk PIN later; Tailscale-first, Caddy/TLS optional |
| Remote access | No VNC; the desktop app connects out, so no remote desktop is needed |
| TLS | Caddy sidecar in front of the daemon; the daemon generates a self-signed certificate and the Caddyfile, and HTTP/HTTPS are toggled from the console (at least one stays on) on configurable ports (80/443 by default) |
| Notifications | ntfy/webhook/Home Assistant first (planned) |

## Architecture

```
desktop app (CAD) ── Send to Farm (REST) ──┐
phone / tablet / shop kiosk ── browser ────┤
                                           ▼
                                   ┌── etchrayd ──────────────┐
                                   │ REST + SSE + web assets  │
                                   │ token auth · audit       │
                                   │ machine registry         │
                                   │ one actor per machine    │
                                   │ queues · batches         │
                                   │ SQLite: queues, history  │
                                   └──────┬───────────────────┘
                                          │ USB / serial / UDP
                                   machine 1 … machine N
```

Workspace layout:

| Path | Role |
|---|---|
| `crates/etchrayd` | the server binary: config, actors, API, auth |
| `web/` | TypeScript + Vite console (no framework; built to `web/dist`) |
| `docker/` | Dockerfile, compose file for the dev farm |
| `crates/er-*` | existing document, geometry, job and protocol crates, used by the real drivers |

`er-session` (the shared, UI-free machine/job core used by both the server and the desktop app) is
not created yet. The machine model in `crates/etchrayd/src/farm.rs` is deliberately shaped so its
actor + snapshot boundary can move there without rewriting the API.

## Machine and job model

Machine states:

| State | Meaning | Accepts a job? |
|---|---|---|
| `offline` | no connection | yes (queued) |
| `connecting` | connection coming up | yes |
| `idle` | connected, nothing on the bed | yes |
| `occupied` | connected to a controller that is moving, but not for a job this server started (a restart during a cut); Start, jog and homing stay closed | yes (queued, cannot start) |
| `awaiting_load` | a job is on the bed, waiting for a human Start | no (queue only) |
| `preparing` | controller is accepting the job | no |
| `running` | cutting | no |
| `paused` | operator paused | no |
| `awaiting_unload` | job finished/stopped/failed; bed not clear | yes (queued, cannot start) |
| `error` | controller fault; reconnect or clear it at the machine | yes (queued) |

Job states: `queued → awaiting_load → preparing → running → paused → done | failed | cancelled`.

The gate that makes this safe for a laser:

1. A queued job is only *planned*; the server can build it, preview it and estimate it.
2. When the machine is free, the next job moves to the bed and the machine to `awaiting_load`.
3. Nothing moves until a person presses Start (or a configured hardware button).
4. On finish — and on Stop or a fault — the machine goes to `awaiting_unload`. The next job cannot
   start until someone confirms the bed is clear.
5. A **service lock** ("Alice is working on this machine") blocks remote Starts and jogging while
   someone has their hands inside the machine.

If the server connects to a controller that is already moving, the machine comes up `occupied`, not
`idle`: a job nobody here started is on the bed, so neither a queued job nor a jog can move it. When
the controller reports idle the machine becomes `awaiting_unload`, and the machine-level Unload
endpoint (no job id needed) clears it.

This is also why `start_authority` exists per machine: `any` for enclosed/interlocked machines,
`local` for a kiosk at the machine, `button` for a hardware start button. The server refuses API
starts for `button`.

## HTTP API (implemented)

All endpoints except `/healthz`, `/api/v1/setup` and the login pair require a session cookie or a
user's API token as `Authorization: Bearer <token>`. JSON in, JSON out; errors are
`{"error": "..."}`.

| Method | Path | Purpose |
|---|---|---|
| `GET` | `/healthz` | liveness, no auth |
| `GET` · `POST` | `/api/v1/setup` | whether the first admin exists; create it with the bootstrap token |
| `POST` | `/api/v1/auth/login` | `{"username", "password"}` → HttpOnly session cookie |
| `POST` | `/api/v1/auth/logout` | clears the session |
| `GET` | `/api/v1/me` | current user and role |
| `POST` | `/api/v1/me/password` | change your own password (`{"current", "new"}`) |
| `GET` · `POST` | `/api/v1/me/tokens` · `DELETE .../{token}` | your API tokens for scripts and the desktop app |
| `GET` · `POST` | `/api/v1/users` | **admin:** list / create accounts |
| `PATCH` · `DELETE` | `/api/v1/users/{id}` | **admin:** name, role, enabled, password reset; delete |
| `POST` | `/api/v1/users/{id}/tokens` | **admin:** issue a token for another user |
| `GET` | `/api/v1/audit` | **admin:** audit trail, newest first; `limit`, `actor`, `result`, `q` |
| `GET` | `/api/v1/system` | version, uptime, console build, machine count |
| `GET` | `/api/v1/machines` | full farm snapshot |
| `GET` | `/api/v1/machines/{id}` | one machine |
| `POST` | `/api/v1/machines/{id}/connect` · `/disconnect` | open or close the controller connection |
| `POST` | `/api/v1/machines/{id}/jog` | `{"dx": 10, "dy": 0}` mm |
| `POST` | `/api/v1/machines/{id}/home` | park at the driver's home corner |
| `POST` | `/api/v1/machines/{id}/unload` | clear the bed when the machine has no job of ours (`occupied` → idle) |
| `POST` | `/api/v1/machines/{id}/lock` · `DELETE .../lock` | service lock |
| `POST` | `/api/v1/machines` | **admin:** add a machine (validated, written to `config.toml`) |
| `POST` | `/api/v1/machines/import` | **admin:** read a desktop `.erdev`/`.bcdev` file; returns a draft per machine and what it still needs |
| `PATCH` · `DELETE` | `/api/v1/machines/{id}` | **admin:** change or remove a machine (idle, empty queue only) |
| `GET` · `PUT` | `/api/v1/settings` | **admin:** Caddy's HTTP/HTTPS switches, their ports and the certificate hostname |
| `POST` | `/api/v1/batches/plan` | design snapshot + machine ids → per-machine fit, estimate, warnings and a preview; nothing is queued |
| `GET` | `/api/v1/plans/{plan}/{machine}.png` | the rendered preview of a planned machine |
| `POST` | `/api/v1/plans/{plan}/commit` | queue the plan's built jobs on every machine that fits and has not changed |
| `GET` | `/api/v1/jobs/{id}` | job detail, including its path |
| `POST` | `/api/v1/jobs/{id}/start` | **the human Start** |
| `POST` | `/api/v1/jobs/{id}/pause` · `/resume` · `/stop` | job control |
| `POST` | `/api/v1/jobs/{id}/unload` · `/skip` · `/cancel` | clear the bed / skip / cancel queued |
| `POST` | `/api/v1/jobs/{id}/move` | reorder a queued job: `{"delta": -1}` up, `{"delta": 1}` down |
| `GET` | `/api/v1/events` | SSE stream with the full farm snapshot, twice a second |
| `POST` | `/mcp` | Model Context Protocol endpoint (JSON-RPC 2.0 over Streamable HTTP); same authentication, audit trail and `[mcp]` settings |

Designs come through `/api/v1/batches/plan`: the server stores the `.etchray` snapshot, builds
each machine's job with that machine's bed, origin and travel speed (`er-job`), and reports fit,
estimate, warnings and a PNG preview. `POST /api/v1/plans/{plan}/commit` queues those built jobs,
and the drivers stream the full layered job (per-layer speed and power, passes, fills), not a test
pattern. The desktop app's **Send to Farm** window drives both steps.

### MCP server

Authenticated clients (API token as `Authorization: Bearer <token>`, or a console session) can use
the Model Context Protocol at `POST /mcp`. Planning and read tools cover farm status, machines,
jobs, creating/committing plans and preview PNGs. Machine-control tools (`machine_*`, `job_*`,
including the Start action) stay hidden from discovery and refused until an admin enables
**Work directly with your machines** in the console's **Settings** page (or `allow_machine = true`
in `[mcp]` of `config.toml`). Tools can be toggled individually there or via `disabled_tools`;
`[mcp] enabled = false` hides the endpoint. Every MCP call uses the authenticated user's role,
obeys the machine's `start_authority` and service lock, and mutating or refused calls are written
to the audit trail as `mcp.<tool>`.

## Drivers

Four real drivers are wired into the farm:

| Driver | Connection | What it does |
|---|---|---|
| `grbl` | serial port (`serial_port`, `baud`, `dtr`) | Opens the port with `er-grbl`, streams generated G-code, reads status/position, homing, jogging, pause (feed hold), resume and stop. The dialect (`Grbl`, `GrblM3`, `Smoothieware`, `Marlin`, `Custom`) and the full-power `S` value are machine settings. Job end is reported when the stream is acknowledged. |
| `ruida` | Ethernet (`ip`) or USB (`ruida_usb`, `serial_port`), `ruida_model` | Connects with `er-ruida`, sends a job, polls status/position, homing, jogging, pause, resume and stop. Ruida does not report the end of a job, so the end is estimated from the job duration (and the controller going idle). |
| `galvo` | USB (BJJCZ/EZCad2 board) | Initialises the board with `er-galvo`, sends marking layers (per-path laser on/off, per-layer speed and power), polls the board for the end of the job, pauses, resumes and aborts. Jog and Home point the beam. Lens size, source and the X/Y flips are machine settings. |
| `lp2` | serial port (LaserPecker 2) | Connects with `er-lp2`, converts each layer into a G-code file or a bitmap (the electric roller), uploads and runs the files in order, follows the reported percentage and pass, pauses, resumes and stops. It has no head to jog or home. |

Both run on their own thread per machine (`crates/etchrayd/src/real.rs`); the farm actor owns the
queue, the Start gate and the safety states. The desktop app still has its own device worker; the
shared `er-session` extraction remains a future refactor.

An Ethernet Ruida fixes its reply port at UDP 40200 and a reply carries no session id, so
`er-ruida` keeps one reply socket per process and sorts datagrams by the controller's IP address.
Every Ethernet Ruida machine therefore needs its own IP, a duplicate address is refused instead of
mixing two machines' replies, and only one process on a host (the daemon *or* the desktop app) can
own the machines. A USB Ruida uses its serial port and does not take part in the reply socket, but
the serial device is just as exclusive.

The example configuration below points at the Python simulators in `simulator/` (GRBL on
`/tmp/etchray-grbl`, Ruida on `127.0.0.1:50200`).

## Configuration

`<data>/config.toml` (default data folder: `./etchray-data`, Docker: `/data`). A new farm starts
with no machines: add them in the console, or add `[[machines]]` entries and restart. The example
below shows the two simulator machines.

```toml
[server]
bind = "0.0.0.0:8788"
secure_cookies = false        # true when served over HTTPS

[auth]
cookie_hours = 12

[mcp]
enabled = true
allow_machine = false         # true after the admin agrees to AI machine control
disabled_tools = []           # e.g. ["job_start", "machine_jog"]

[[machines]]
id = "grbl"                   # URL-safe, stable
name = "GRBL (serial)"
driver = "grbl"               # grbl | ruida
serial_port = "/tmp/etchray-grbl"
baud = 115200
dtr = false
bed = [381.0, 305.0]          # mm
max_queue = 50
start_authority = "any"       # any | local | button
auto_connect = true

[[machines]]
id = "ruida"
name = "Ruida (Ethernet)"
driver = "ruida"
ip = "127.0.0.1"
ruida_model = "rdc644x"       # rdc644x | rdc634xg | rdl9635
bed = [600.0, 400.0]
max_queue = 50
start_authority = "any"
auto_connect = true
origin = "TopRight"           # TopLeft | TopRight | BottomLeft | BottomRight
rapid_speed = 150.0           # mm/s, for time estimates
```

Environment overrides: `ETCHRAY_DATA`, `ETCHRAY_WEB`, `ETCHRAY_BIND`, `ETCHRAY_TOKEN`, `RUST_LOG`.

Configs written by the earlier simulated-driver build use `driver = "dummy-serial"` or
`"dummy-ethernet"`. Those drivers are gone: change the entry to `driver = "grbl"` with a
`serial_port`, or `driver = "ruida"` with an `ip`, and remove any `simulated` assumptions.

## Running it

Development (two terminals):

```sh
# server, with a fixed token for convenience
ETCHRAY_TOKEN=dev-token cargo run -p etchrayd -- --data ./etchray-data --web-dir web/dist

# console with hot reload (proxies /api to :8788)
cd web && npm install && npm run dev
```

Or build the console once and let the server serve it:

```sh
cd web && npm run build
cd .. && cargo run -p etchrayd -- --data ./etchray-data
```

On a fresh install the startup banner prints the bootstrap token and a ready-made URL; opening it
shows the setup form, which asks for that token and the first admin account:

```
EtchRay Farm 0.3.7
  config    /data/config.toml
  console   /app/web
  address   http://192.168.1.20:8788/?token=...
  token     ...
  setup     open the address to create the admin account
  machines  GRBL (serial), Ruida (Ethernet)
```

Once an account exists the token is disabled, the file is deleted, and the banner prints only the
address. Locked out? Stop the server and run `etchrayd --reset-admin <username>`.

Docker (the default config points at the simulators on the host):

```sh
docker compose -f docker/compose.yaml up -d --build
docker exec etchrayd-dev cat /data/admin-token   # first start only
```

Then open `http://<host>:8788/`, paste the token, and create the admin account. Recovery:
`docker stop etchrayd-dev && docker run --rm -v <volume>:/data etchray-farm:dev --reset-admin <user>`.

## Security (current and planned)

Current: a 32-byte bootstrap token (from `ETCHRAY_TOKEN` or `admin-token`, mode 0600) that only
creates the first admin and is then disabled and removed; argon2id password hashes in
`<data>/users.json` (0600, atomic replace); `admin` and `user` roles; HttpOnly, SameSite=Strict
session cookies bound to a user; per-user API tokens stored as SHA-256; failed logins rate-limited
and locked out with backoff; an append-only audit trail (`audit.log`, JSONL, 0600, rotated) with
actor, time, address, action, target and result; no default credential.

TLS: Caddy runs as a sidecar with the data volume mounted at `/data`. The daemon writes
`/data/Caddyfile` (HTTP and/or HTTPS, each on its configured port — 80/443 by default) and reloads
it through Caddy's file watcher; the
certificate is self-signed for the configured hostname plus localhost and this machine's addresses,
so browsers warn until it is trusted once. `Secure` cookies follow `X-Forwarded-Proto`;
`X-Forwarded-For` is trusted only from the loopback proxy. The daemon's own port stays reachable as
the recovery path.

Planned before exposing the farm beyond a LAN: kiosk PIN and viewer role, CSRF tokens for
state-changing browser requests (SameSite=Strict now), optional TOTP.

Do not expose the farm directly to the internet. Use Tailscale/WireGuard.

## Persistence and data

Queues, built jobs, history and plans are persisted in SQLite; restarting `etchrayd` keeps them.
An interrupted cut is left as a failed job for a person to clear.

```
/data/
  config.toml
  users.json          # accounts, argon2id hashes, API token hashes
  audit.log           # append-only audit trail (rotated: audit.1.log …)
  admin-token         # first start only; removed when the admin exists
  etchray.db          # SQLite: queues, specs, history, plans and schema metadata
  jobs/<id>/          # design.etchray snapshots and plan/previews
  Caddyfile, tls/     # HTTP/HTTPS front door configuration and self-signed certificate
```

## Docker and hardware notes

The image runs as uid 1000 with `dialout`/`video` groups and a named volume for `/data`. For real
machines the container also needs the devices:

- **Fixed USB set:** `devices: ["/dev/serial/by-id/usb-…:/dev/etchray/ruida"]` (stable names; the
  container is recreated when the set changes).
- **Hotplug USB:** `device_cgroup_rules: ["c 188:* rmw"]` plus bind-mounting `/dev` (serial) and
  `/dev/bus/usb` (galvo). Only on a host dedicated to the farm.
- **Caddy:** the compose files also start a `caddy` service; it needs the same data volume (for
  `/data/Caddyfile` and `/data/tls`) and host networking so it can bind the configured ports and
  reach the daemon.
- **Ethernet (Ruida):** use `docker/compose.host.yaml`, which switches the service to host
  networking (Linux). Then `127.0.0.1:50200` in the container is the host, and the default
  configuration can talk to `Ruida1.sh`. Without host networking, set the machine's `ip` to the
  host's address and make the simulator listen on `0.0.0.0`.
- **GRBL over a PTY:** a host pseudo-terminal (`/tmp/etchray-grbl` → `/dev/pts/N`) is not visible
  inside the container. Run `etchrayd` directly on the host for PTY-based simulators, or pass a real
  USB serial device to Docker. This is a Docker/PTY limitation, not a farm one.
- **Cameras:** `/dev/video0` plus the `video` group; one capture per camera, shared by all viewers
  (planned).
- Rule of thumb: the server belongs on the machine physically attached to the laser. Docker Desktop
  on Windows/macOS cannot pass USB devices.

## Implemented so far

Working now:

- the server binary, config generation, first-run setup, accounts with `admin`/`user` roles,
  sessions, per-user API tokens, login lockout and the audit trail;
- runtime machine add/edit/delete from the console, written back to `config.toml`; importing a
  desktop device file, asking per machine for the serial port or IP the file cannot supply;
- design planning: server-side build, bed fit check, time estimate and PNG preview;
- committing a plan into layered jobs through all four driver families (GRBL, Ruida, galvo and LaserPecker 2), with machine-space origin mapping and a short-timeout Ruida network probe;
- the desktop **Send to Farm** window (plan, previews, queue) with a per-user API token;
- network discovery for Ruida and TCP GRBL controllers in **Find My Laser**;
- the release bundle (`EtchRayFarm-<version>-linux-x86_64.tar.gz`) with server, web console, Docker/Caddy files and docs;
- the Caddy sidecar with a generated self-signed certificate and HTTP/HTTPS toggles;
- the machine actor, multi-machine registry, per-machine queues, the Start gate and
  `awaiting_unload`, service lock;
- real GRBL and Ruida drivers (connect, status, position, jog, home, run, pause, resume, stop);
- batches to several machines at once, per-machine queue limits;
- SQLite persistence of queues, built jobs, history and plans, so a restart keeps them; an
  interrupted cut comes back as a failed job on a bed that has to be cleared;
- the SSE snapshot stream and the TypeScript console (overview with multi-machine bulk clear/start,
  machine page, bed path + live head, jog, Start/Pause/Resume/Stop/Unload/Skip, queue with reordering
  and design thumbnails, history with the time each job actually ran and a running total, login,
  mobile layout);
- Docker image + compose, health check;
- unit tests for config, patterns, duration maths and auth.

Not implemented yet (next slices):

- the shared `er-session` extraction (the desktop app still has its own device worker);
- kiosk PIN and viewer role, CSRF hardening;
- scheduled backups, and a migration path for the database schema;
- notifications, cameras, PWA, first-run system check;
- hardware start button and interlock inputs.

## Roadmap

| Milestone | Content |
|---|---|
| **M0 (this slice)** | farm core + real GRBL/Ruida drivers + console + Docker |
| **M1** | shared `er-session` extraction; kiosk PIN; notifications; cameras; system check; real deployment docs (Pi, udev, Tailscale); LP2/galvo drivers, SQLite persistence and desktop Send to Farm are done |
| **M2** | hardware Start button/interlocks, auto-advance opt-in, scheduling/priority, per-machine permissions, material presets, timelapse, share links, `/metrics`, MQTT/Home Assistant |
| **M3** | browser editing (only if it earns its keep): headless command executor over `Document + History` |

## Testing

```sh
cargo test -p etchrayd        # state machine, auth, config, patterns
cargo test --workspace        # project baseline
cd web && npm run build       # type-checks the console and builds dist/
docker compose -f docker/compose.yaml up -d --build
```

To test the real drivers without hardware, start the Python simulators and point the default config
at them:

```sh
simulator/grbl/Grbl1.sh                      # /tmp/etchray-grbl
simulator/ruida/Ruida1.sh                    # 127.0.0.1:50200
cargo run -p etchrayd -- --data ./etchray-data --web-dir web/dist
```

Then add both simulators as machines, send a design with **Send to Farm**, press Start, watch the
position and progress, pause, stop and unload. The GRBL driver streams real G-code; the Ruida driver sends a real job and uses the
estimate for the end. Use `./stop.sh` in each simulator folder afterwards.
