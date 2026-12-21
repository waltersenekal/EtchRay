# Ruida simulator

Speaks the Ruida RDC644x UDP protocol used by EtchRay's Ethernet driver: scrambled packets with a
16-bit checksum, per-packet ACK/NAK, `DA 00` parameter reads and the `D8`/`C9`/`C6`/`E7`/`CA`
command stream that carries a job. It logs what it is doing and moves a virtual head along the
job's path.

## Running

```sh
./run.sh                                  # udp/50200, name "Ruida"
./run.sh --port 50201 --name "Ruida 2"
./run.sh --host 127.0.0.1                 # only this machine can reach it
./run.sh --bed 900x600 --magic 0x11       # different work area / RDC634XG
```

`run.sh` creates and activates a private `.venv`, installs `requirements.txt` (empty) and starts the
script with the remaining arguments. On Windows use `run.bat` the same way.

### Ready-made instances

`Ruida1.sh` … `Ruida5.sh` start five instances side by side, each with its own name and loopback
address on port 50200:

| Script | Binds | Name |
|---|---|---|
| `Ruida1.sh` | `127.0.0.1:50200` | Ruida 1 |
| `Ruida2.sh` | `127.0.0.2:50200` | Ruida 2 |
| `Ruida3.sh` | `127.0.0.3:50200` | Ruida 3 |
| `Ruida4.sh` | `127.0.0.4:50200` | Ruida 4 |
| `Ruida5.sh` | `127.0.0.5:50200` | Ruida 5 |

They share the same `.venv` (the first run creates it) and pass extra arguments through, e.g.
`./Ruida3.sh --verbose`. Each number is **single-instance** and bound to its fixed
`127.0.0.N:50200`; a second start refuses with the PID and points to `./stop.sh N`. Linux needs no
setup for the extra loopback addresses; macOS does (see below). Each instance's address is what
tells it apart from the others, so they can all stay connected at once.

## Stopping and logs

From a terminal, **Ctrl-C** stops the instance. If it was started by double-clicking (or from
another window), use the stop script:

```sh
./stop.sh        # stop every Ruida instance started from this folder
./stop.sh 3      # stop only Ruida 3
```

Each launcher writes its console to `/tmp/etchray-sim/Ruida3.log` (and shows it live when started
from a terminal). Watch a double-clicked instance with:

```sh
tail -f /tmp/etchray-sim/Ruida3.log
```

Manual alternatives if the stop script is not available:

```sh
pgrep -af ruida_sim.py                 # find the PID
kill <pid>                             # ask it to stop
ss -lunp | grep '127.0.0.3:50200'      # find it by its listening address instead
```

Double-clicking a `.sh` file depends on the file manager. If it opens in a text editor, it did
**not** run; set the file manager to run executable text files in a terminal (GNOME Files:
Preferences → Behavior → Executable Text Files → *Run in Terminal*) or right-click → *Run as
Program*.

The numbered launchers also handle this themselves: when started without a terminal in a desktop
session, they reopen in a new window using the first available of `gnome-terminal`, `konsole`,
`xfce4-terminal`, `kitty`, `alacritty`, `x-terminal-emulator` or `xterm`. If none is installed (or
there is no desktop session), they fall back to writing only the log above, and the process keeps
running until `stop.sh` or `kill`.

## Options

| Option | Default | Meaning |
|---|---|---|
| `--port` | `50200` | UDP port to listen on. EtchRay itself always uses 50200; see below. |
| `--host` | `0.0.0.0` | Address to bind. Use a loopback alias to run several instances on one port. |
| `--name` | `Ruida` | Prefix in log lines; useful with several instances. |
| `--bed` | `600x400` | Work area in mm, reported to the client (`$BED_SIZE_X/Y`). |
| `--magic` | `0x88` | Scrambling key: `0x88` RDC644x/654x, `0x11` RDC634XG, `0x38` RDL9635. |
| `--rapid` | `150` | Speed of `D9` moves and travel, mm/s. |
| `--jog` | `50` | Continuous jog speed for the keypad commands, mm/s. |
| `--tick` | `0.05` | Simulation step in seconds (motion and status updates). |
| `--verbose` | off | Log every packet, command and parameter read (status polls are noisy). |

## What it does

- **Connect:** answers the card-id read, the bed-size reads and reports the status/position
  parameters. Every valid packet is ACKed; a bad checksum gets a NAK.
- **Moves and jogging:** `D9` absolute moves and the `D8 20..27` / `D8 30..37` keypad jog press and
  release animate the head, so EtchRay's *Frame* and jog controls follow the real position.
- **Jobs:** parses a job as it arrives (absolute and relative travel/cut moves, layer speed,
  laser on/off), ACKs every packet, then plays the path back in real time. Pause (`D8 02`), resume
  (`D8 03`) and stop (`D8 01`) work during playback.
- **Home:** `D8 2A` parks the head at 0, 0.
- **Logging:** connection, job summary (moves, cut length, estimate), progress every 10 %, arrival,
  pause/resume/stop and the final duration. Status polls are summarised at most every two seconds.

```text
09:50:03 [Ruida-sim] Ruida simulator on udp/127.0.0.1:50200 (magic 0x88), bed 600x400 mm - waiting for a client
09:50:03 [Ruida-sim] client 127.0.0.1:40200 connected to 127.0.0.1:50200
09:50:03 [Ruida-sim] move to 80.0, 50.0 mm at 150 mm/s
09:50:03 [Ruida-sim] arrived at 80.0, 50.0 mm
09:50:04 [Ruida-sim] job received: 5 moves, 320 mm cut, 81 mm travel, estimated 5.0 s
09:50:06 [Ruida-sim] cutting 20%  x=100.0 y=10.0 mm
...
09:50:09 [Ruida-sim] job done in 5.0 s
```

The startup line names the bound host and port (`127.0.0.2:50200`, `0.0.0.0:50200 (all
interfaces)`, …), and the connection line repeats it, so several instances are easy to tell apart
even when their logs are viewed together.

## Connecting EtchRay

Import [`etchray-ruida-sim.erdev`](etchray-ruida-sim.erdev) (**Laser → Devices → Import…**) or create
a device manually: controller **Ruida**, connection **Ethernet**, IP **127.0.0.1**, model
**RDC644x**. The simulated work area is 600 × 400 mm.

EtchRay's driver uses UDP **50200** to the controller and one shared socket on **40200** for the
replies of every machine, with no port setting in the UI. Consequences:

- Use the default `--port 50200` for EtchRay.
- Replies carry no session id, so EtchRay sorts them by the controller's IP address. Give each
  instance its own address; two instances on the same IP cannot be told apart and the second
  connection is refused.
- The desktop app drives one machine at a time, but the link layer (and the farm server) holds
  several at once, so instances can stay running in parallel.
- A custom `--port` is useful with a protocol client that supports it (for example
  `UdpLink::connect_with` in `er-ruida`), not with the app.

### Several instances on one computer (loopback addresses)

`127.0.0.1` is "this computer". On Linux the whole `127.0.0.0/8` range is also this computer, so
`127.0.0.2`, `127.0.0.3`, … are extra addresses of the loopback interface. Nothing has to be
configured: `ping 127.0.0.2` answers and a listener can bind to it.

```sh
# Linux: no setup needed
./run.sh --host 127.0.0.2 --name "Ruida left" &
./run.sh --host 127.0.0.3 --name "Ruida right" &
ss -lunp | grep 50200
# UNCONN ... 127.0.0.2:50200 ...
# UNCONN ... 127.0.0.3:50200 ...
```

Then add two devices in EtchRay with those IP addresses. Do not start one instance with the default
`--host 0.0.0.0` at the same time: that one takes port 50200 on every address.

macOS configures only `127.0.0.1` by default. Add the aliases (they last until reboot):

```sh
sudo ifconfig lo0 alias 127.0.0.2 up
sudo ifconfig lo0 alias 127.0.0.3 up
ping 127.0.0.2
```

Windows: check `ping 127.0.0.2` first. If it does not answer, run one instance at a time or use
another computer; do not rely on loopback aliases there.

You do **not** need this to test one machine: the app connects to one device at a time, so a single
simulator on the default `127.0.0.1:50200` is enough. The aliases keep several simulators running
while you switch between devices, or serve other clients that can use several links.

## Limitations

- The status word is simplified: `0` idle, `1` moving/cutting, `2` paused, `0x80` error. The app
  only displays it as hex.
- No limit switches, no power/speed safety checks, no file storage, no controller panel menus, no
  Z/U motion. `D8 2A` homes instantly instead of running a homing cycle.
- One client at a time per instance. Packets from a second client would be answered, but the state
  is shared; run a second instance instead.
- It reports a plausible card id and the configured bed; it does not emulate a specific firmware
  revision.
