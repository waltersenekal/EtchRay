#!/usr/bin/env python3
"""EtchRay GRBL simulator on a virtual serial port.

Creates a pseudo-terminal, prints its path, and speaks enough GRBL v1.1 for
EtchRay's real G-code driver (er-grbl) to connect, read settings, jog, home and
stream a job: the startup banner, `?` status reports, `$$`, `$H`, `$J=`, line
streaming with `ok`, laser on/off, feed hold (`!`), cycle start (`~`) and soft
reset (Ctrl-X).

The application sees an ordinary serial device at the printed /dev/pts/N path;
nothing in the app knows this is a simulator. Several instances can run at once,
each with its own pseudo-terminal (the baud rate is ignored by a PTY).

Usage:
    python3 simulator/grbl/grbl_sim.py
    python3 simulator/grbl/grbl_sim.py --name "GRBL 2" --bed 400x300
    python3 simulator/grbl/grbl_sim.py --link /tmp/etchray-grbl-1

Only the Python standard library is used. Linux/macOS (pseudo-terminals are not
available on Windows; use a com0com pair there if needed).
"""

from __future__ import annotations

import argparse
import math
import os
import re
from pathlib import Path
import select
import signal
import sys
import time

try:
    import pty
    import tty
except ImportError:  # Windows has no pseudo-terminals.
    pty = None  # type: ignore[assignment]
    tty = None  # type: ignore[assignment]
from collections import deque
from dataclasses import dataclass

BANNER = "Grbl 1.1h ['$' for help]"

# GRBL 1.1 defaults. $130/$131 are overridden by --bed.
DEFAULT_SETTINGS: dict[int, str] = {
    0: "10", 1: "25", 2: "0", 3: "0", 4: "0", 5: "0", 6: "0",
    10: "1", 11: "0.010", 12: "0.002", 13: "0",
    20: "0", 21: "0", 22: "1", 23: "0", 24: "25.000", 25: "500.000", 26: "250", 27: "1.000",
    30: "1000", 31: "0", 32: "1",
    100: "80.000", 101: "80.000", 102: "80.000",
    110: "5000.000", 111: "5000.000", 112: "500.000",
    120: "500.000", 121: "500.000", 122: "50.000",
    130: "400.000", 131: "300.000", 132: "50.000",
}

WORD = re.compile(r"([A-Za-z])\s*([-+]?(?:\d+\.?\d*|\.\d+))")
COMMENTS = re.compile(r"\([^)]*\)|;.*")

def load_settings(path: str) -> dict[int, str]:
    """Reads `$N=value` lines from a saved `$$` report (or a settings file).

    Headers such as "Port: /dev/ttyACM0" and comments are ignored; inline comments after
    `;` or `(` are stripped, as in EtchRay's own settings parser.
    """
    settings: dict[int, str] = {}
    with open(path, "r", encoding="utf-8-sig") as file:
        for number, raw in enumerate(file, 1):
            line = raw.strip()
            if not line or line.startswith((";", "#")):
                continue
            for marker in (";", "("):
                if marker in line:
                    line = line.split(marker, 1)[0].strip()
            if not line:
                continue
            if not line.startswith("$"):
                # "GRBL read:", "Port:", "Settings ($$)" and similar report headers.
                continue
            body = line[1:]
            if "=" not in body:
                print(f"warning: {path}:{number}: not a $N=value line, ignored: {raw.strip()!r}", file=sys.stderr)
                continue
            key_text, value = body.split("=", 1)
            try:
                key = int(key_text.strip())
            except ValueError:
                print(f"warning: {path}:{number}: bad setting number, ignored: {raw.strip()!r}", file=sys.stderr)
                continue
            value = value.strip()
            if not value:
                print(f"warning: {path}:{number}: empty value, ignored: {raw.strip()!r}", file=sys.stderr)
                continue
            settings[key] = value
    return settings


@dataclass
class Motion:
    start: tuple[float, float, float]
    end: tuple[float, float, float]
    feed: float  # mm/min
    laser: bool
    jog: bool
    started: float
    duration: float

    def position(self, now: float) -> tuple[float, float, float]:
        if self.duration <= 0:
            return self.end
        t = max(0.0, min(1.0, (now - self.started) / self.duration))
        return (
            self.start[0] + (self.end[0] - self.start[0]) * t,
            self.start[1] + (self.end[1] - self.start[1]) * t,
            self.start[2] + (self.end[2] - self.start[2]) * t,
        )


@dataclass
class Dwell:
    started: float
    duration: float


@dataclass
class Home:
    started: float
    duration: float


class GrblSimulator:
    def __init__(self, args: argparse.Namespace):
        self.args = args
        self.settings = dict(DEFAULT_SETTINGS)
        self.settings[130] = f"{args.bed[0]:.3f}"
        self.settings[131] = f"{args.bed[1]:.3f}"
        self.settings_source = args.settings
        self.settings_count = 0
        if args.settings:
            try:
                loaded = load_settings(args.settings)
            except OSError as error:
                raise SystemExit(f"cannot read settings file {args.settings}: {error}")
            if not loaded:
                raise SystemExit(f"no $N=value settings found in {args.settings}")
            self.settings.update(loaded)
            self.settings_count = len(loaded)
        # The report/CLI values decide the advertised work area, with the settings file winning.
        self.bed = (self.setting_float(130, args.bed[0]), self.setting_float(131, args.bed[1]))
        if self.bed[0] <= 0 or self.bed[1] <= 0:
            self.bed = (args.bed[0], args.bed[1])
        self.positions = [0.0, 0.0, 0.0]
        self.absolute = True
        self.metric = True
        self.feed = 1000.0
        self.spindle = 0.0
        self.laser_on = False
        self.pending: deque[str] = deque()
        self.active: Motion | Dwell | Home | None = None
        self.jog: Motion | None = None
        self.held = False
        self.hold_started: float | None = None
        self.alarm: int | None = None
        self.line_buffer = b""
        self.running = True
        self.saw_client = False
        self.last_status_log = 0.0
        self.moves_done = 0
        self.distance = 0.0

        self.master, self.slave = pty.openpty()
        tty.setraw(self.slave)
        # A raw master side keeps the kernel from echoing into the client.
        try:
            tty.setraw(self.master)
        except OSError:
            pass
        self.path = os.ttyname(self.slave)

        self.link = args.link
        if self.link:
            try:
                if os.path.islink(self.link) or os.path.exists(self.link):
                    os.remove(self.link)
                os.symlink(self.path, self.link)
            except OSError as error:
                print(f"warning: could not create {self.link}: {error}", file=sys.stderr, flush=True)
                self.link = None

    def setting_float(self, key: int, fallback: float) -> float:
        try:
            value = float(self.settings.get(key, fallback))
        except (TypeError, ValueError):
            return fallback
        return value if value > 0.0 else fallback

    def axis_max_rate(self, index: int) -> float:
        """X/Y/Z max rate in mm/min from $110/$111/$112 (read live, as GRBL does)."""
        fallback = 5000.0 if index < 2 else 500.0
        return self.setting_float(110 + index, fallback)

    def limit_feed(self, start: tuple[float, float, float], target: tuple[float, float, float], feed: float) -> float:
        """Caps a feed so no moving axis exceeds its $110/$111/$112 max rate."""
        distance = math.dist(start, target)
        if distance < 1e-9:
            return feed
        for index in range(3):
            delta = abs(target[index] - start[index])
            if delta > 1e-12:
                feed = min(feed, self.axis_max_rate(index) * distance / delta)
        return max(feed, 1.0)

    def rapid_feed_rate(self, start: tuple[float, float, float], target: tuple[float, float, float]) -> float:
        """G0 moves as fast as each axis's max rate allows, like GRBL's rapid planner."""
        distance = math.dist(start, target)
        if distance < 1e-9:
            return 0.0
        feed = math.inf
        for index in range(3):
            delta = abs(target[index] - start[index])
            if delta > 1e-12:
                feed = min(feed, self.axis_max_rate(index) * distance / delta)
        return 0.0 if not math.isfinite(feed) else max(feed, 1.0)

    # -- output ----------------------------------------------------------

    def log(self, message: str, *, verbose_only: bool = False) -> None:
        if verbose_only and not self.args.verbose:
            return
        print(f"{time.strftime('%H:%M:%S')} [{self.args.name}] {message}", flush=True)

    def write(self, text: str) -> None:
        try:
            os.write(self.master, text.encode("ascii", "replace"))
        except OSError:
            pass

    def ok(self) -> None:
        self.write("ok\r\n")

    def error(self, code: int) -> None:
        self.write(f"error:{code}\r\n")

    # -- status ----------------------------------------------------------

    def state(self) -> str:
        if self.alarm is not None:
            return "Alarm"
        if self.held:
            return "Hold:0"
        if isinstance(self.active, Home):
            return "Home"
        if self.jog is not None:
            return "Jog"
        if isinstance(self.active, Motion):
            return "Run"
        return "Idle"

    def position_now(self, now: float) -> tuple[float, float, float]:
        if isinstance(self.active, Motion):
            return self.active.position(now)
        if self.jog is not None:
            return self.jog.position(now)
        return tuple(self.positions)  # type: ignore[return-value]

    def status_report(self) -> None:
        now = time.monotonic()
        x, y, z = self.position_now(now)
        state = self.state()
        if isinstance(self.active, Motion):
            feed = self.active.feed
        elif isinstance(self.jog, Motion):
            feed = self.jog.feed
        else:
            feed = 0.0
        self.write(f"<{state}|MPos:{x:.3f},{y:.3f},{z:.3f}|FS:{feed:.0f},{self.spindle:.0f}>\r\n")
        if time.monotonic() - self.last_status_log > 2.0 and state == "Run":
            self.last_status_log = time.monotonic()
            self.log(f"cutting x={x:.1f} y={y:.1f} mm, feed {self.feed:.0f} mm/min")

    # -- real-time -------------------------------------------------------

    def handle_realtime(self, byte: int) -> None:
        now = time.monotonic()
        if byte == ord("?"):
            self.status_report()
        elif byte == ord("!"):
            if not self.held:
                self.held = True
                self.hold_started = now
                self.log("feed hold")
            self.status_report()
        elif byte == ord("~"):
            if self.held:
                paused = now - (self.hold_started or now)
                self.held = False
                self.hold_started = None
                if isinstance(self.active, Motion):
                    self.active.started += paused
                if self.jog is not None:
                    self.jog.started += paused
                self.log("cycle start")
        elif byte == 0x18:  # Ctrl-X soft reset
            self.soft_reset()
        elif byte == 0x85:  # jog cancel
            if self.jog is not None:
                self.positions = list(self.jog.position(now))
                self.jog = None
                self.log("jog cancelled")

    def soft_reset(self) -> None:
        self.pending.clear()
        self.active = None
        self.jog = None
        self.held = False
        self.hold_started = None
        self.alarm = None
        self.line_buffer = b""
        self.write(BANNER + "\r\n")
        self.log("soft reset")

    # -- lines -----------------------------------------------------------

    def queue_line(self, raw: bytes) -> None:
        text = raw.decode("latin-1").strip()
        if not text:
            return
        if not self.saw_client:
            self.saw_client = True
            self.log("client connected")
        self.log(f"<- {text}", verbose_only=True)
        self.pending.append(text)
        self.pump()

    def pump(self) -> None:
        """Executes queued lines while idle, in order."""
        while self.active is None and self.pending and not self.held:
            self.execute(self.pending.popleft())

    def complete_active(self, now: float) -> None:
        if self.active is None:
            return
        if isinstance(self.active, Motion):
            self.positions = list(self.active.end)
            self.moves_done += 1
            self.distance += math.dist(self.active.start, self.active.end)
            what = "cut" if self.active.laser else "move"
            if not self.args.quiet:
                self.log(
                    f"{what} to x={self.positions[0]:.1f} y={self.positions[1]:.1f} "
                    f"at {self.active.feed:.0f} mm/min"
                )
        elif isinstance(self.active, Home):
            self.positions = [0.0, 0.0, 0.0]
            self.log("homed")
        self.active = None
        self.ok()
        self.pump()

    def tick(self, now: float) -> None:
        if self.jog is not None and (self.jog.duration <= 0 or now - self.jog.started >= self.jog.duration):
            self.positions = list(self.jog.end)
            self.jog = None
        if self.active is None or self.held:
            return
        if now - self.active.started >= self.active.duration:
            self.complete_active(now)

    # -- command execution ----------------------------------------------

    def execute(self, line: str) -> None:
        now = time.monotonic()
        text = COMMENTS.sub("", line).strip()
        if not text:
            return  # an empty/comment line is ignored, as GRBL does
        upper = text.upper()

        if upper.startswith("$J="):
            self.jog_command(text[3:], now)
            return
        if upper == "$H":
            self.active = Home(now, 0.6)
            self.log("homing")
            return
        if upper == "$X":
            self.alarm = None
            self.ok()
            return
        if upper == "$$":
            for key in sorted(self.settings):
                self.write(f"${key}={self.settings[key]}\r\n")
            self.ok()
            self.log("sent settings", verbose_only=True)
            return
        if upper == "$I":
            self.write("[VER:1.1h.20190825:EtchRay simulator]\r\n")
            self.write("[OPT:V,15,128]\r\n")
            self.ok()
            return
        if upper == "$#":
            self.write("[G54:0.000,0.000,0.000]\r\n[G55:0.000,0.000,0.000]\r\n[G56:0.000,0.000,0.000]\r\n")
            self.write("[G57:0.000,0.000,0.000]\r\n[G58:0.000,0.000,0.000]\r\n[G59:0.000,0.000,0.000]\r\n")
            self.write("[G28:0.000,0.000,0.000]\r\n[G30:0.000,0.000,0.000]\r\n[G92:0.000,0.000,0.000]\r\n")
            self.write("[TLO:0.000]\r\n[PRB:0.000,0.000,0.000:0]\r\n")
            self.ok()
            return
        if upper.startswith("$") and "=" in upper:
            self.set_setting(text[1:])
            return
        if upper.startswith("$"):
            self.log(f"unknown command {text}", verbose_only=True)
            self.error(3)
            return

        if upper.startswith("M114"):
            x, y, z = self.positions
            self.write(f"X:{x:.3f} Y:{y:.3f} Z:{z:.3f}\r\n")
            self.ok()
            return

        words = {letter.upper(): float(value) for letter, value in WORD.findall(text)}
        if "M3" in upper or "M4" in upper or upper.startswith(("M3", "M4")):
            self.laser_on = True
            if "S" in words:
                self.spindle = words["S"]
            self.ok()
            return
        if upper.startswith("M5"):
            self.laser_on = False
            self.spindle = 0.0
            self.ok()
            return
        if upper.startswith("M7") or upper.startswith("M8") or upper.startswith("M9"):
            self.ok()
            return
        if upper.startswith("G4"):
            seconds = words.get("P", 0.0)
            if "P" in words:
                self.active = Dwell(now, max(0.0, min(seconds, 60.0)))
                self.log(f"dwell {seconds:.2f} s", verbose_only=True)
            else:
                self.ok()
            return
        if upper.startswith("G20"):
            self.metric = False
            self.ok()
            return
        if upper.startswith("G21"):
            self.metric = True
            self.ok()
            return
        if upper.startswith("G90"):
            self.absolute = True
            self.ok()
            return
        if upper.startswith("G91"):
            self.absolute = False
            self.ok()
            return
        if upper.startswith(("G0", "G1", "G2", "G3")):
            self.motion_command(upper, words, now)
            return
        if upper.startswith("G"):
            # G17, G40, G94 and similar modal commands: acknowledge.
            self.ok()
            return
        if upper.startswith("M"):
            # M115/version probes and unknown M-codes: acknowledge.
            self.ok()
            return
        # Unknown text (e.g. the probe's "version"): acknowledge so it moves on.
        self.ok()

    def set_setting(self, body: str) -> None:
        try:
            key_text, value = body.split("=", 1)
            key = int(key_text.strip())
        except ValueError:
            self.error(3)
            return
        value = value.strip()
        if key == 32 and value not in ("0", "1"):
            self.error(3)
            return
        self.settings[key] = value
        self.log(f"setting ${key}={value}", verbose_only=True)
        self.ok()

    def motion_command(self, upper: str, words: dict[str, float], now: float) -> None:
        start = tuple(self.positions)
        target = list(self.positions)
        for index, axis in enumerate(("X", "Y", "Z")):
            if axis not in words:
                continue
            value = words[axis]
            if not self.metric:
                value *= 25.4
            target[index] = value if self.absolute else start[index] + value
        if "F" in words and words["F"] > 0:
            self.feed = words["F"]
        rapid = upper.startswith("G0")
        target_tuple = tuple(target)
        feed = self.rapid_feed_rate(start, target_tuple) if rapid else self.limit_feed(start, target_tuple, max(self.feed, 1.0))
        distance = math.dist(start, target_tuple)
        duration = 0.0 if distance < 1e-9 or feed <= 0.0 else (distance / (feed / 60.0))
        # Keep an absurd feed from making a test look hung.
        duration = min(duration, 120.0)
        motion = Motion(start, target_tuple, feed, self.laser_on and not rapid, False, now, duration)
        if duration <= 0.0:
            self.positions = list(target)
            self.ok()
            return
        self.active = motion

    def jog_command(self, body: str, now: float) -> None:
        words = {letter.upper(): float(value) for letter, value in WORD.findall(body)}
        relative = "G91" in body.upper() or ("G90" not in body.upper())
        target = list(self.positions)
        for index, axis in enumerate(("X", "Y", "Z")):
            if axis in words:
                target[index] = self.positions[index] + words[axis] if relative else words[axis]
        start = tuple(self.positions)
        target_tuple = tuple(target)
        feed = self.limit_feed(start, target_tuple, max(words.get("F", self.feed), 1.0))
        distance = math.dist(start, target_tuple)
        duration = 0.0 if distance < 1e-9 else distance / (max(feed, 1.0) / 60.0)
        self.jog = Motion(start, target_tuple, feed, False, True, now, min(duration, 120.0))
        self.ok()
        if not self.args.quiet:
            self.log(f"jog to x={target[0]:.1f} y={target[1]:.1f} at {feed:.0f} mm/min")

    # -- main loop -------------------------------------------------------

    def handle_bytes(self, data: bytes) -> None:
        for byte in data:
            if byte in (ord("?"), ord("!"), ord("~"), 0x18, 0x85):
                self.handle_realtime(byte)
            elif byte == 0x0A:
                line, self.line_buffer = self.line_buffer, b""
                self.queue_line(line)
            elif byte == 0x0D:
                continue  # part of CRLF
            else:
                if len(self.line_buffer) < 512:
                    self.line_buffer += bytes([byte])
                else:
                    self.line_buffer = b""
                    self.error(11)

    def run(self) -> None:
        port = self.path + (f" (symlink {self.link})" if self.link else "")
        if self.settings_source:
            self.log(f"loaded {self.settings_count} settings from {self.settings_source}")
        self.log(
            f"GRBL simulator on {port} at {self.args.baud} baud, bed "
            f"{self.bed[0]:.0f}x{self.bed[1]:.0f} mm"
        )
        self.log("point EtchRay at this serial port; it is an ordinary serial device")
        self.write(BANNER + "\r\n")
        while self.running:
            try:
                readable, _, _ = select.select([self.master], [], [], 0.02)
            except (OSError, ValueError):
                break
            if self.master in readable:
                try:
                    data = os.read(self.master, 4096)
                except OSError:
                    # No client on the slave side right now.
                    time.sleep(0.02)
                    data = b""
                if data:
                    self.handle_bytes(data)
            self.tick(time.monotonic())
        self.log(f"stopped after {self.moves_done} moves, {self.distance:.0f} mm simulated")
        if self.link:
            try:
                if os.path.islink(self.link):
                    os.remove(self.link)
            except OSError:
                pass
        try:
            os.close(self.master)
            os.close(self.slave)
        except OSError:
            pass


def parse_bed(text: str) -> tuple[float, float]:
    try:
        w, h = text.lower().split("x")
        return float(w), float(h)
    except ValueError as error:
        raise argparse.ArgumentTypeError("bed must look like 400x300") from error


def main() -> None:
    parser = argparse.ArgumentParser(description="Simulate a GRBL laser controller on a virtual serial port.")
    parser.add_argument("--name", default="GRBL", help="name shown in log lines / multiple instances")
    parser.add_argument("--baud", type=int, default=115200, help="baud rate to advertise (PTYs ignore it)")
    parser.add_argument("--bed", type=parse_bed, default=(400.0, 300.0), help="work area in mm, e.g. 400x300 (overridden by $130/$131 in --settings)")
    parser.add_argument("--settings", metavar="FILE", help="use $N=value settings from a saved $$ report instead of the built-in defaults")
    parser.add_argument("--link", help="create a stable symlink to the pseudo-terminal, e.g. /tmp/etchray-grbl")
    parser.add_argument("--quiet", action="store_true", help="only log state changes and startup")
    parser.add_argument("--verbose", action="store_true", help="log every received line and setting")
    args = parser.parse_args()

    # A relative settings path is normally relative to the working directory, but fall back to
    # the simulator's own folder so "Grbl1.sh --settings grbl_settings.txt" works from anywhere.
    if args.settings and not os.path.isabs(args.settings) and not os.path.exists(args.settings):
        nearby = Path(__file__).resolve().parent / args.settings
        if nearby.exists():
            args.settings = str(nearby)

    if pty is None or tty is None:
        print(
            "The GRBL simulator needs a pseudo-terminal, which Windows does not provide.\n"
            "Run it under WSL (and run EtchRay there too), or use a com0com virtual serial\n"
            "pair with a Windows implementation of this script. The Ruida simulator works\n"
            "on Windows without any extra drivers.",
            file=sys.stderr,
            flush=True,
        )
        raise SystemExit(2)

    simulator = GrblSimulator(args)

    def stop(_signum, _frame):
        simulator.running = False

    signal.signal(signal.SIGINT, stop)
    signal.signal(signal.SIGTERM, stop)
    simulator.run()


if __name__ == "__main__":
    main()
