# EtchRay device simulators

Two standalone simulators for testing EtchRay without a laser. They are independent of the app's
build: not workspace members, no simulator-specific mode, and nothing in the app knows they are
simulators. EtchRay talks to them through its real drivers (`er-grbl` and `er-ruida`), so what
works here is what works on a machine.

| Simulator | Appears to EtchRay as | Transport | Platform |
|---|---|---|---|
| [`ruida/`](ruida/) | RDC644x Ruida controller | UDP, port 50200 | Linux, macOS, Windows |
| [`grbl/`](grbl/) | GRBL 1.1 controller | Virtual serial port (PTY) | Linux, macOS (Windows needs WSL; see its README) |

Both print what they are doing: state changes, jog/move commands, job progress, settings reads and
pauses. They move a virtual head and answer position/status reads, so the app's panel, preview
position and job state behave normally.

## Running

Linux/macOS:

```sh
cd simulator/ruida
./run.sh                         # udp/50200
./run.sh --port 50201 --name "Ruida 2"

cd ../grbl
./run.sh --link /tmp/etchray-grbl
```

Windows: double-click `run.bat` in `simulator/ruida`, or from a terminal:

```bat
cd simulator\ruida
run.bat --port 50201
```

The GRBL simulator needs a pseudo-terminal, so it runs under WSL rather than natively on Windows;
see its README.

Each `run.sh` / `run.bat` creates a private `.venv` next to the script, activates it, installs
`requirements.txt` (which is empty — only the Python standard library is used) and then starts the
simulator. Extra arguments are passed through. Delete the `.venv` folder to start clean.

## Ready-made launchers

Each simulator folder has five wrappers around `run.sh`, so several instances are one command each:

| Scripts | What they start |
|---|---|
| `ruida/Ruida1.sh` … `Ruida5.sh` | Ruida on `127.0.0.1:50200` … `127.0.0.5:50200` |
| `grbl/Grbl1.sh` … `Grbl5.sh` | GRBL with links `/tmp/etchray-grbl`, `-2` … `-5`; 1–4 load `grbl_settings.txt`, 5 uses the defaults |

Extra arguments are passed through, they share the `.venv`, and the ten numbers can all run at
once — but each number is single-instance and keeps its fixed link or address, so starting the same
number twice refuses and points to `stop.sh`. EtchRay still connects to one machine at a time; use
the launchers to keep the simulators ready while you switch. See each folder's README for the
matching device profiles.

## Stopping and logs

Run from a terminal and press Ctrl-C, or use the stop scripts:

```sh
ruida/stop.sh        # all Ruida instances from this folder
ruida/stop.sh 3      # just Ruida 3
grbl/stop.sh         # all GRBL instances
grbl/stop.sh 3       # just GRBL 3
```

Every launcher appends its console to `/tmp/etchray-sim/<name>.log` (`Ruida3.log`, `Grbl3.log`), so
a double-clicked instance can be watched with `tail -f`. The numbered launchers also try to open a
terminal window themselves when started without one; if no terminal emulator is available they
fall back to the log only. See the per-simulator READMEs for manual `pgrep`/`kill` and the
double-click/file-manager notes.

## Using them with the farm server

The farm starts with no machines. Add one for each simulator under **Machines** in the console:

- GRBL: serial port `/tmp/etchray-grbl` (started by `grbl/Grbl1.sh`)
- Ruida: IP `127.0.0.1` (started by `ruida/Ruida1.sh`)

Start those two, run `etchrayd` (or Docker with host networking), add the machines, then send a
design with **Send to Farm** from the desktop. The simulator logs show the G-code/commands arriving
and the head moving.

## Connecting EtchRay

### Ruida (Ethernet)

1. Start `simulator/ruida/run.sh` (or `run.bat`). It listens on UDP 50200 by default.
2. In EtchRay: **Laser → Devices → Import…** and choose
   [`ruida/etchray-ruida-sim.erdev`](ruida/etchray-ruida-sim.erdev), or **Create Manually**:
   *Ruida*, Ethernet, IP `127.0.0.1`, model *RDC644x*.
3. Connect. EtchRay should report the simulated bed (600 × 400 mm) and the head at 0, 0.

EtchRay's Ruida driver uses UDP port **50200** to the controller and one shared socket on **40200**
for the replies of every machine, with no port setting in the UI. A reply carries no session id, so
EtchRay tells machines apart by the address it arrived from:

- A custom `--port` is for other protocol clients, not for EtchRay.
- To run several instances, give each a different loopback address on the same port:
  `--host 127.0.0.2`, `--host 127.0.0.3`, … and use that IP in the device profile.
- One controller per address. Two instances on the same IP cannot be told apart, and the second
  connection is refused; the desktop app still drives one machine at a time, but the farm server
  can hold several at once.

### GRBL (virtual serial port)

1. Start `simulator/grbl/run.sh --link /tmp/etchray-grbl`. It prints the pseudo-terminal path
   (e.g. `/dev/pts/7`) and creates the stable symlink.
2. In EtchRay: **Laser → Devices → Import…** and choose
   [`grbl/etchray-grbl-sim.erdev`](grbl/etchray-grbl-sim.erdev). It contains the stable path
   `/tmp/etchray-grbl`.
3. Connect.

The app's serial-port drop-down only lists real devices from `/sys/class/tty`, so a pseudo-terminal
does not appear there. Import the provided profile (this works in every build), or, if your build
has the **Or type a path** field added for pseudo-terminals, enter `/tmp/etchray-grbl` there. A
`/dev/ttyUSB9` symlink would need root and still would not be listed. The `--link` option keeps the
path stable across restarts. See [`grbl/README.md`](grbl/README.md) for details and the Windows/WSL
note.

## Multiple instances

Each process is independent. Give each one a distinct name, port (Ruida) or `--link` (GRBL):

```sh
./run.sh --name "Ruida left"  --host 127.0.0.2
./run.sh --name "Ruida right" --host 127.0.0.3
```

```sh
./run.sh --name "GRBL 1" --link /tmp/etchray-grbl-1
./run.sh --name "GRBL 2" --link /tmp/etchray-grbl-2
```

The GRBL instances get separate PTYs, so they do not interfere. The Ruida instances can share port
50200 only on different addresses; on the same address they need different `--port` values.

## Notes

- The simulators bind to `0.0.0.0` by default. On a shared network pass `--host 127.0.0.1` (Ruida)
  — GRBL is a local PTY either way.
- They are protocol simulators, not machine emulators: no limit switches, no laser power metering,
  no file storage or panel menus, and the Ruida status word is simplified (0 idle, 1 moving,
  2 paused, 0x80 error).
- Nothing here is part of the EtchRay build or installation. Deleting the `simulator/` folder has no
  effect on the app.
