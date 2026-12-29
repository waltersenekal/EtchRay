# EtchRay Farm — getting started

**Status: included in EtchRay 0.3.7.** The farm server, browser console and Docker/Caddy setup ship
in the `EtchRayFarm-<version>-linux-x86_64.tar.gz` release bundle together with the desktop app.
Expect rough edges, and please send feedback (see [Feedback](#feedback) at the end).

The farm is one always-on server that owns the machines, the queues and the jobs. A browser is the
console; the desktop app is the CAD seat. Jobs live on the server, so closing the laptop, losing
Wi-Fi or restarting a browser never stops a cut.

---

## 1. What you need

- **A Linux PC, mini-PC or VM** — the *farm PC* — on the same wired network as the lasers. This can
  be the machine already attached to a laser. Docker Desktop on Windows or macOS is not suitable:
  it cannot pass USB devices to Linux containers, and host networking behaves differently.
- **Docker Engine with Compose v2.24 or newer** (`docker compose version`); the host-networking
  override uses the `!reset` syntax.
- **Access to the controllers**: a USB serial cable or network serial bridge for GRBL machines,
  USB serial for the LaserPecker 2, USB for a galvo board or a USB Ruida, or Ethernet for a Ruida
  controller. The farm honours each machine's configured origin corner (TopLeft, TopRight,
  BottomLeft or BottomRight) when it builds and queues jobs.
- **Free ports** on the farm PC:
  - `8788` — the daemon itself (also the recovery path);
  - `80` and/or `443` — Caddy, the public HTTP/HTTPS front door (configurable later, in the console);
  - `40200/udp` free on the host — Ruida controllers reply there. Do not run LightBurn, RDWorks or a
    second EtchRay on the farm PC while the farm owns the machines.
- **One controller address per machine.** Two Ruida controllers must have two IP addresses; the farm
  tells machines apart by the address their replies come from.

> The desktop app and the farm server cannot both talk to the same laser. The serial port is
> exclusive and Ruida's reply port is fixed. On the farm PC, use the desktop app to edit and
> **Send to Farm**; do not connect the desktop to the same laser while the server is running.

## 2. Start the server

### Option A: published Docker image (no local build)

Every release publishes the farm image to GitHub Container Registry as
`ghcr.io/waltersenekal/etchray-farm:<version>` (also tagged `:latest`). On the farm PC:

```sh
curl -fsSLO https://raw.githubusercontent.com/waltersenekal/EtchRay/main/docker/compose.published.yaml
docker compose -f compose.published.yaml up -d
```

That compose file already includes Caddy and host networking. To pin a release instead of tracking
`latest`:

```sh
ETCHRAY_FARM_VERSION=0.3.7 docker compose -f compose.published.yaml up -d
```

### Option B: release bundle

Download `EtchRayFarm-0.3.7-linux-x86_64.tar.gz` from the EtchRay releases page, unpack it and start
the bundled stack:

```sh
tar xzf EtchRayFarm-0.3.7-linux-x86_64.tar.gz
cd EtchRayFarm-0.3.7-linux-x86_64
docker compose -f compose.yaml -f compose.host.yaml up -d --build
```

The bundle also includes `compose.published.yaml`, so `docker compose -f compose.published.yaml up -d`
pulls the published image instead of building the bundled binaries.

### Option C: source checkout

From a source checkout of the current release branch:

```sh
git clone -b release/V0_3_7 https://github.com/waltersenekal/EtchRay.git etchray
cd etchray
docker compose -f docker/compose.yaml -f docker/compose.host.yaml up -d --build
```

The host-networking file is the real deployment: it gives the container the host's network so it can
reach Ruida controllers directly and Caddy can bind the configured ports. Building from source or
the bundle takes a few minutes. Every option includes Caddy for HTTP/HTTPS; the daemon itself always
listens on `8788` as the direct recovery path.

Check that it is up (use `-f compose.published.yaml` for option A, or `-f docker/...` from a source
checkout):

```sh
docker compose -f compose.yaml -f compose.host.yaml ps
docker exec etchrayd-dev cat /data/admin-token
```

`etchrayd-dev` should say `healthy`. The token file is **only used for the first start**; it is
deleted as soon as the admin account exists.

## 3. First start: the admin account

1. Open `http://<farm-pc>/` (port 80, through Caddy) or `http://<farm-pc>:8788/` (direct).
2. Paste the token from `admin-token` (or `docker logs etchrayd-dev`).
3. Choose the first admin: a username (3–32 characters), a display name and a password of at least
   12 characters.
4. From now on the console uses username and password. The token is disabled, so keep it only until
   this step is done.

If you get locked out later:

```sh
docker stop etchrayd-dev
docker run --rm -v etchray-farm_etchray-data:/data etchray-farm:dev --reset-admin <username>
docker start etchrayd-dev
```

With the published image, use `ghcr.io/waltersenekal/etchray-farm:latest` in place of
`etchray-farm:dev`. The command prints a new password. The volume name is `<compose project>_etchray-data`; check it with
`docker inspect etchrayd-dev --format '{{range .Mounts}}{{.Name}}{{end}}'` if your project directory
is not named `etchray-farm`.

## 4. Add your machines

Open **Machines** in the console (admin only).

- **Add a machine** asks for the name, driver, bed size, origin and travel speed:
  - **Ruida (Ethernet)**: the controller's IP, model (`rdc644x` for most boards) and bed.
    Origin is usually **TopRight**. The controller must be reachable from the farm PC on port 50200.
  - **Ruida (USB)**: tick **Ruida over USB** and give the serial path as the container sees it;
    the IP field is ignored. The model and bed are the same as for Ethernet.
  - **GRBL (serial)**: the serial path **as the container sees it**, the baud rate, bed and the
    G-code dialect (**GRBL**, **GRBL-M3**, **Smoothieware**, **Marlin** or **Custom**). Origin is
    usually **BottomLeft**. **S max** overrides the dialect's full-power value when the controller
    uses a different `$30`. The console form covers the common fields; a device's start/end G-code,
    air-assist command (M7/M8) and Custom-dialect commands are kept when imported from `.erdev`, or
    can be written in `config.toml`.
  - **Galvo (BJJCZ/EZCad2, USB)**: the lens field size (mm), the source (fiber/CO2/UV) and the
    X/Y flip and swap options. Origin is usually **TopLeft**. The board must be passed into the
    container (see below); it has no head to home, so Home centres the beam.
  - **LaserPecker 2 (USB)**: the serial path inside the container and whether the electric roller
    is in use. The field is 100×100 mm, or 100×2000 mm on the roller. It has no head to jog.
- **Import machines from a file…** reads a `.erdev` file exported from the desktop
  (**Devices → Export Selected…**, or Export… / Export All…). Older `.bcdev` files also open. The
  console asks for anything the file cannot know: a serial path that does not exist on the server,
  or a missing IP address. It imports one machine at a time and ends with a summary.
- Machines can be edited and removed here too, but only while they are idle with an empty queue.
- **Start authority** is `any` (the console may start), `button` (the API refuses; a hardware button
  is expected) or `local` (reserved for a machine-side kiosk). There is no kiosk client yet, so
  `local` currently behaves like `any`; use `button` if a job must not be started remotely.

### Making a USB laser visible in the container

The daemon runs in a container, so a USB serial device has to be given to it. With a fixed device,
add this to the `etchrayd` service in `docker/compose.host.yaml` and recreate the stack:

```yaml
    devices:
      - /dev/serial/by-id/usb-YourDeviceHere:/dev/etchray/grbl
```

Use the stable `/dev/serial/by-id/...` name from the host, and enter `/dev/etchray/grbl` as the
machine's serial port in the console. On a dedicated farm PC you can instead bind-mount `/dev`, but
that exposes every device to the container — only do it on a machine you control.

Recreating the stack is required when the device set changes. If the GRBL machine says *offline*
with a "No such file or directory" message, the path is not visible inside the container.

### Ruida notes

- One Ethernet controller per IP address. The farm refuses a second machine on the same address.
- USB Ruida uses the serial port instead; the same controller must not also be configured over
  Ethernet in the same farm. Pass the device into the container as described above.
- The daemon binds UDP 40200 for replies. If the machine cannot connect with "UDP port 40200 is in
  use", something else on the host (LightBurn, RDWorks, another EtchRay) owns it.
- The Ruida protocol does not report the end of a job; the farm estimates it from the job duration
  and the controller going idle. The history time is therefore the measured run time up to that
  point.

### What survives a restart

The farm writes its queues, job history and plans to `etchray.db` in the data volume (`/data`).
Restarting the container keeps them, and a queued job stays queued. A job that was cutting when
the process stopped comes back as failed, and the machine waits at **clear the bed, then Unload**
on its next connection: the controller may still be moving, so the farm never reuses that bed
without a person. A job that was waiting for Start comes back waiting for Start.

Designs, built jobs and previews stay under `/data/jobs/`, so old plans and history thumbnails
still work. The database is a snapshot of the actors' state, written every couple of seconds: a
hard crash can lose the last moment of a queue change, but never stops a cut that the controller
already started. By design there is no automatic resume of an interrupted cut.

If a machine's settings change while the server is stopped (for example an edit to
`config.toml`), its queued jobs are **not** restored: they were built for the old bed or origin,
and the log says how many were dropped. History and the "clear the bed" lock are kept; plan and
queue the jobs again. Change machines in the console instead, which already refuses to touch one
with a queue.

A restart signs browser sessions out (they are kept in memory, not in the database); sign in
again. Accounts, tokens and the audit log are files in the same volume and are unaffected.

Back up the whole volume, not just the database, so the designs go with it:

```sh
docker run --rm -v etchray-farm_etchray-data:/data -v "$PWD":/backup alpine \
  tar czf /backup/etchray-farm-backup.tgz -C /data .
```

## 5. Users and roles

**Users** (admin) creates accounts. There are two roles:

- **admin** — users, machines, access settings and the audit trail;
- **user** — everything else: connect, jog, home, start/pause/stop, unload, queues, plans and jobs.

Everyone can change their own password and create **API tokens** under **Account**. A token is shown
once and is what the desktop app uses; it can be revoked there.

Every state-changing action and every login attempt is written to **Audit** (admin only): who, from
which address, what, and the result.

## 6. Access: HTTP, HTTPS and ports

Open **Access** (admin).

- HTTP and HTTPS are switched independently, each on its own port (defaults 80 and 443). At least
  one stays on. Caddy reloads the change within about a second.
- HTTPS uses a **self-signed certificate** generated by the server, valid for `localhost`, the
  server's LAN address and any hostname you type. Browsers warn once per device; accept the warning,
  or enter a hostname your devices trust.
- The ports are arbitrary (`8080`/`8443` are fine); a port already in use is refused with a clear
  message.
- The daemon's own port (`8788`) stays reachable and is the recovery path if a proxy setting is wrong.

A browser cannot be told to trust the certificate automatically; this is the trade-off of not
depending on a public domain.

## 7. Run a job

### From the console

Jobs appear in a machine's queue when a plan is committed from the desktop (below). A queued job
never starts by itself: select the machine, load the material, then press
**Start**. When the job ends the machine asks you to **Unload** (confirm the bed is clear) before
anything else can start.

Useful controls:

- **Bulk actions** — tick machines on the Farm page, then **Clear beds**, **Start next** or
  **Stop**. Machines that cannot do the action are skipped and counted.
- **Queue** — reorder with ↑/↓, cancel a queued job.
- **History** — the design, how long each job actually ran (cancelled jobs show *spent/estimate*),
  and the total run time.
- **Service lock** — blocks remote starts and jogging while someone works inside the machine.

### From the desktop app (real designs)

1. In the desktop, **Settings → Farm server**: enter the farm address
   (`http://<farm-pc>:8788` or `https://<farm-pc>/`) and an API token from **Account** in the
   console. Allow the self-signed certificate if you use HTTPS.
2. Open a design and click **Send to Farm…** next to **Start** (or **Farm → Send to Farm…**).
3. Choose the machines, optionally change the **job name**, press **Plan**. The server builds each
   machine's job from the design with that machine's bed and origin, and reports fit, estimated
   time, warnings and a preview image.
4. Press **Queue**. The jobs appear in the console as *waiting for Start*; a person still presses
   Start at the machine (or **Start next** in the console).

The design snapshot is taken when the Send to Farm window opens. The server builds the job, not the
laptop, so the same snapshot can be checked and queued for several machines.

## 8. Data, backup and updating

Everything lives in the `etchray-data` Docker volume:

```
/data/config.toml      machines and access settings
/data/users.json       accounts and API token hashes
/data/audit.log        append-only audit trail (rotated: audit.1.log …)
/data/jobs/            design snapshots and previews of plans
/data/admin-token      first start only
```

Back it up with the container stopped:

```sh
docker stop etchrayd-dev
docker run --rm -v etchray-farm_etchray-data:/backup -v "$PWD:/out" alpine \
  tar czf /out/etchray-data.tgz -C /backup .
docker start etchrayd-dev
```

Update after a new release:

```sh
# published image (pin the new version, or use latest):
ETCHRAY_FARM_VERSION=0.3.7 docker compose -f compose.published.yaml up -d

# bundle install: unpack the new EtchRayFarm-<version> archive, then run compose from it
docker compose -f compose.yaml -f compose.host.yaml up -d --build

# source checkout:
git pull
docker compose -f docker/compose.yaml -f docker/compose.host.yaml up -d --build
```

The data volume is kept across updates. Queues, built jobs, history and plans are stored in
`etchray.db`; a job that was cutting when the daemon stopped comes back as failed on the bed and
must be cleared by a person. If a machine's saved configuration changed while the server was
stopped, that machine's queued jobs are dropped because they were built for the old bed or origin;
plan and queue them again.

## 9. Troubleshooting

| Symptom | Likely cause and fix |
|---|---|
| `http://<farm-pc>/` does not answer | Caddy is down or ports 80/443 are taken. `docker ps`, `docker logs etchray-caddy`. The direct `http://<farm-pc>:8788/` still works. |
| HTTPS shows `SSL_ERROR_RX_RECORD_TOO_LONG` | You are speaking HTTPS to the daemon's plain HTTP port. Use `https://<host>/` with no port; `:8788` never serves TLS. |
| "That token wasn't accepted" on first start | The admin account already exists, or the token was rotated. Use the password login, or `--reset-admin`. |
| "The farm already has accounts" | Setup is complete. Sign in instead. |
| Ruida offline: "UDP port 40200 is in use" | Close LightBurn/RDWorks/another EtchRay on the host; only one process can own Ruida replies. |
| Ruida offline: "the controller did not reply" | Check the IP, that the controller is on the same network and that port 50200 is reachable. |
| GRBL offline: "No such file or directory" | The serial device is not inside the container; map it with `devices:` and use the container path. |
| Import asks for a serial port | The path in the file does not exist on the server. Give the container path, or map the device first. |
| Machine will not change/remove | It has a job on the bed or a non-empty queue. Stop and clear it first. |
| Everything works over HTTP but not HTTPS | HTTPS may be off; check **Access**. If you disabled HTTP from an HTTP page, use `https://` or the direct `:8788` port. |
| Browser warns about the certificate | Expected: it is self-signed. Accept once per device, or set a hostname you trust. |

Logs worth keeping for a bug report:

```sh
docker logs --since 30m etchrayd-dev > etchrayd.log
docker logs --since 30m etchray-caddy > caddy.log
docker exec etchrayd-dev sh -c 'cat /data/audit.log' > audit.log
docker exec etchrayd-dev sh -c 'cat /data/config.toml' > config.toml   # no secrets
```

## 10. What is included

Working now:

- the farm server, machine registry, per-machine queues, the human Start gate and `awaiting_unload`;
- GRBL (including the GRBL-M3, Smoothieware and Marlin dialects), Ruida over Ethernet and USB,
  galvo and LaserPecker 2 drivers, several machines at once;
- SQLite persistence for queues, job history and plans, with an interrupted job left for a person
  to clear rather than resumed;
- accounts, roles, API tokens, login lockout, audit trail;
- HTTP/HTTPS on configurable ports through Caddy with a self-signed certificate (included in the release bundle);
- runtime machine add/edit/delete and `.erdev` import;
- design planning (server-side build, fit, estimate, preview) and queueing;
- the desktop **Send to Farm** window;
- bulk clear/start/stop, queue reordering, job previews and history with run times.

Not there yet:

- camera feeds, notifications, scheduled jobs, kiosk PIN;
- per-machine permissions beyond the admin/user split.

## Feedback

Please report:

- what you tried (machine models, connection type, browser, desktop or not);
- the farm version and the branch/commit shown in the desktop's Help → About;
- the logs above, and the audit lines around the problem;
- whether it was a **new setup** or an update, and whether it involved HTTPS, importing a device
  file, or a Ruida with more than one controller.

Do not send `admin-token`, `users.json` or an account password. Say what you expected, what
happened, and what would have made it obvious.
