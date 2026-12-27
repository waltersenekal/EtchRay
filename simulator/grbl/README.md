# GRBL simulator

Creates a pseudo-terminal, prints its path, and speaks GRBL v1.1 over it. EtchRay's real G-code
driver (`er-grbl`) connects, reads settings, jogs, homes and streams a job; the app sees an ordinary
serial device and has no idea it is a simulation.

## Running

```sh
./run.sh                                        # a new /dev/pts/N every time
./run.sh --link /tmp/etchray-grbl               # stable path for the app
./run.sh --name "GRBL 2" --link /tmp/etchray-grbl-2
./run.sh --settings grbl_settings.txt           # use a saved $$ report
```

`run.sh` creates and activates a private `.venv`, installs `requirements.txt` (empty) and starts the
script with the remaining arguments. On Windows use `run.bat`; see the note below.

### Ready-made instances

`Grbl1.sh` … `Grbl5.sh` start five instances, each with its own pseudo-terminal and stable link:

| Script | Stable link | Name | Settings |
|---|---|---|---|
| `Grbl1.sh` | `/tmp/etchray-grbl` | GRBL 1 | `grbl_settings.txt` |
| `Grbl2.sh` | `/tmp/etchray-grbl-2` | GRBL 2 | `grbl_settings.txt` |
| `Grbl3.sh` | `/tmp/etchray-grbl-3` | GRBL 3 | `grbl_settings.txt` |
| `Grbl4.sh` | `/tmp/etchray-grbl-4` | GRBL 4 | `grbl_settings.txt` |
| `Grbl5.sh` | `/tmp/etchray-grbl-5` | GRBL 5 | built-in defaults |

`Grbl1`–`Grbl4` load [`grbl_settings.txt`](grbl_settings.txt) automatically; `Grbl5` runs the
built-in GRBL 1.1 defaults, which is handy for comparing behaviour. Extra arguments come after the
launcher's own and win, so `./Grbl5.sh --settings grbl_settings.txt` or
`./Grbl1.sh --settings other.txt` overrides them.

Each number is **single-instance**: starting `Grbl3.sh` while GRBL 3 is already running refuses with
the PID and tells you to run `./stop.sh 3`. The stable link (`/tmp/etchray-grbl`, `-2` … `-5`) is
fixed per number; a restart changes the underlying `/dev/pts/N`, never the path the app uses.

The included [`etchray-grbl-sim.erdev`](etchray-grbl-sim.erdev) matches `Grbl1.sh`. For the others,
copy that file, change `serial_port` to the matching link (for example `/tmp/etchray-grbl-2`) and
import it; the app treats each as a separate serial machine.

The bundled profile declares a 400 × 300 mm bed, while `grbl_settings.txt` reports 381 × 305 mm.
Set the machine's bed in EtchRay to match the settings file, or the preview will think the machine
is larger than it is.

The startup line shows the device:

```text
09:49:53 [GRBL-sim] GRBL simulator on /dev/pts/7 (symlink /tmp/etchray-grbl) at 115200 baud, bed 400x300 mm
09:49:53 [GRBL-sim] point EtchRay at this serial port; it is an ordinary serial device
```

Keep the process running; the PTY disappears when it exits.

## Stopping and logs

From a terminal, **Ctrl-C** stops the instance and removes its stable link. Otherwise:

```sh
./stop.sh        # stop every GRBL instance started from this folder
./stop.sh 3      # stop only GRBL 3
```

Each launcher writes its console to `/tmp/etchray-sim/Grbl3.log` (and shows it live when started
from a terminal). Watch a double-clicked instance with:

```sh
tail -f /tmp/etchray-sim/Grbl3.log
```

Manual alternatives:

```sh
pgrep -af grbl_sim.py                  # find the PID
kill <pid>                             # ask it to stop; it removes /tmp/etchray-grbl[-N]
```

Double-clicking a `.sh` file depends on the file manager. If it opens in a text editor, it did
**not** run; set the file manager to run executable text files in a terminal (GNOME Files:
Preferences → Behavior → Executable Text Files → *Run in Terminal*) or right-click → *Run as
Program*.

The numbered launchers also handle this themselves: when started without a terminal in a desktop
session, they reopen in a new window using the first available of `gnome-terminal`, `konsole`,
`xfce4-terminal`, `kitty`, `alacritty`, `x-terminal-emulator` or `xterm`. If none is installed (or
there is no desktop session), they fall back to writing only the log above; use `stop.sh` to end
the process.

## Options

| Option | Default | Meaning |
|---|---|---|
| `--name` | `GRBL` | Prefix in log lines; useful with several instances. |
| `--baud` | `115200` | Advertised baud rate. A PTY ignores it, so any value works. |
| `--bed` | `400x300` | Work area in mm, reported as `$130` × `$131` and used for the default `bed`. |
| `--link` | none | Create a stable symlink to the PTY (e.g. `/tmp/etchray-grbl`) and remove it on exit. |
| `--settings` | none | Use the `$N=value` lines from a saved `$$` report (for example `grbl_settings.txt`) instead of the built-in defaults. |
| `--quiet` | off | Only log startup and state changes, not every move. |
| `--verbose` | off | Also log every received line and setting change. |

## Using a saved settings report

`--settings FILE` loads a report like [`grbl_settings.txt`](grbl_settings.txt) in this folder: the
same text EtchRay shows in the Console for `$$`, header lines included. The values are used for the
`$$` reply, the work area (`$130`/`$131`) and the per-axis speed limits (`$110`/`$111`/`$112`),
which cap G0, G1 and jog feeds live, including when settings are changed over the link. Anything the
file does not contain keeps the built-in GRBL 1.1 default. Without `--settings`, `--bed` and the
defaults are used; the file wins over `--bed` for the work area.

```sh
./run.sh --settings grbl_settings.txt
./Grbl1.sh                                  # already uses grbl_settings.txt
./Grbl5.sh --settings grbl_settings.txt     # ask the default instance to use it too
```

A relative path is tried against the working directory first, then against this folder, so the
command also works from the repository root. Header lines (`GRBL read:`, `Port:`, `Settings ($$)`)
and `;` / `(…)` comments are ignored.

## Connecting EtchRay

The app's serial-port drop-down lists real devices from `/sys/class/tty`; a pseudo-terminal is
not in that list, and a `/dev/ttyUSB9` symlink does not change that (no sysfs entry appears). Ways
to connect, in order of convenience:

1. **Import the profile** (works with every build): [`etchray-grbl-sim.erdev`](etchray-grbl-sim.erdev)
   (**Laser → Devices → Import…**). It is a normal EtchRay device profile whose serial port is the
   stable symlink `/tmp/etchray-grbl`; the drop-down may show it as "not found", but connecting
   opens the path.
2. **Type the path** (if your build has the **Or type a path** field, also available in the Create
   Manually wizard as **Or type a port**): enter `/tmp/etchray-grbl` (or the printed `/dev/pts/N`).
   The app opens it directly. No root needed.
3. Create a device manually and enter the path there.

A symlink at `/dev/ttyUSB9` needs root, is not listed either, and is not needed. Kernel modules
such as `tty0tty` create real tty devices that *would* be listed, but they need root and a module
build; the typed path avoids all of that.

The device is configured as a GRBL (laser mode) machine with a 400 × 300 mm bed. `dtr` has no
effect on a PTY.

### Windows

The standard library's `pty` module is Unix-only, so this simulator does not run on Windows. Options:

- Use WSL and run EtchRay inside WSL too (WSLg can display the app), then use the PTY path there.
- Use a com0com virtual serial pair and a Windows-specific implementation; the current script
  intentionally stops with an explanation instead of pretending to work.

The `run.bat` still creates the virtual environment and installs requirements, then prints that
message. The Ruida simulator works on Windows normally.

## What it does

- **Startup / reset:** sends `Grbl 1.1h ['$' for help]`. Soft reset (`Ctrl-X`, 0x18) clears the
  queue and re-sends it.
- **Status:** answers `?` with
  `<Idle|MPos:x,y,z|FS:feed,spindle>`, or `Run`, `Hold:0`, `Jog`, `Home`, `Alarm`, interpolating
  the position while a move runs.
- **Settings:** `$$` returns a GRBL 1.1 set (including `$30`, `$32`, `$100`–`$132`); `$N=value`
  updates them; `$I` and `$#` answer too.
- **Homing/unlock:** `$H` runs a short simulated homing cycle and ends at 0, 0; `$X` clears alarms.
- **Jogging:** `$J=...` acknowledges immediately and moves the head at the requested feed.
- **Streaming:** each `G0`/`G1` line is acknowledged when its simulated move completes (so a job
  takes roughly its real cutting time); `G4` dwells, `M3/M4/M5` control the laser, `G20/G21/G90/G91`
  set units/mode. Setup lines are acknowledged immediately, in order.
- **Feed hold / cycle start:** `!` freezes the current move, `~` resumes it.
- **Logging:** connection, each completed move with its feed, feed hold/cycle start, homing and the
  final summary. `?` polls are not logged except a status line at most every two seconds.

```text
09:50:11 [GRBL-sim] client connected
09:50:14 [GRBL-sim] cut to x=110.0 y=10.0 at 2400 mm/min
09:50:16 [GRBL-sim] cut to x=110.0 y=80.0 at 2400 mm/min
...
09:50:20 [GRBL-sim] homing
09:50:21 [GRBL-sim] homed
```

## Multiple instances

Each numbered launcher is one instance; the five numbers can run together. Give each a distinct
`--link` and one device profile per link, so you can switch between them without restarting a
simulator (the app still connects to one machine at a time):

```sh
./run.sh --name "GRBL 1" --link /tmp/etchray-grbl-1
./run.sh --name "GRBL 2" --link /tmp/etchray-grbl-2
```

## Limitations

- No alarm conditions, limit switches, soft limits, probing, arcs (`G2/G3` are treated as a move to
  the endpoint) or real step generation. `M115`/`version` are acknowledged so the app's USB scanner
  can identify the banner.
- The startup banner is written once at startup (the PTY buffers it, so a later open still receives
  it) and again after a soft reset. If an earlier connection already consumed it, EtchRay falls back
  to a status query after a few seconds, so that connect can take longer. Restarting the simulator
  makes it immediate.
- The baud rate is cosmetic. Flow control is synthetic (a line is acknowledged when its simulated
  motion completes).
