#!/usr/bin/env python3
"""EtchRay Ruida simulator.

Listens on a UDP port and speaks the Ruida RDC644x protocol used by EtchRay's
Ethernet driver: checksummed, scrambled packets, per-packet ACK/NAK, parameter
reads (`DA 00 <addr>`) and the command stream used to send a job.

It does not cut anything - it moves a virtual head, logs what it is doing, and
answers status/position reads so the desktop app (or another client) can connect,
jog, frame, run a job, pause, resume and stop.

Usage:
    python3 simulator/ruida/ruida_sim.py --port 50200
    python3 simulator/ruida/ruida_sim.py --port 50201 --name "Ruida 2" --bed 600x400

Several instances can run at once as long as each uses its own UDP port. The
client replies are sent back to the source port of the request (EtchRay binds
UDP 40200), so no reply port needs configuring.

Only the Python standard library is used.
"""

from __future__ import annotations

import argparse
import math
import signal
import socket
import sys
import time
from dataclasses import dataclass, field

# --- Protocol ---------------------------------------------------------------

ACK = 0xCC
ERR = 0xCD
ENQ = 0xCE
NAK = 0xCF

# Controller parameter addresses used by EtchRay's er-ruida crate.
PARAM_CARD_ID = (0x05, 0x7E)
PARAM_STATUS = (0x04, 0x00)
PARAM_X = (0x04, 0x21)
PARAM_Y = (0x04, 0x31)
PARAM_BED_W = (0x00, 0x26)
PARAM_BED_H = (0x00, 0x36)

# Simplified status word (the app only displays this as hex):
#   0 = idle, 1 = moving/cutting, 2 = paused, 0x80 = error
STATUS_IDLE = 0x000000
STATUS_MOVING = 0x000001
STATUS_PAUSED = 0x000002
STATUS_ERROR = 0x000080


def swizzle_byte(value: int, magic: int) -> int:
    """The Ruida byte scrambling, as in er-ruida::codec::swizzle_byte."""
    value &= 0xFF
    value ^= value >> 7
    value ^= (value << 7) & 0xFF
    value ^= value >> 7
    value ^= magic
    return (value + 1) & 0xFF


class Swizzle:
    def __init__(self, magic: int):
        self.magic = magic
        self.encode_table = bytes(swizzle_byte(i, magic) for i in range(256))
        decode = bytearray(256)
        for i, e in enumerate(self.encode_table):
            decode[e] = i
        self.decode_table = bytes(decode)

    def encode(self, data: bytes) -> bytes:
        return bytes(self.encode_table[b] for b in data)

    def decode(self, data: bytes) -> bytes:
        return bytes(self.decode_table[b] for b in data)


def encode14(value: int) -> bytes:
    value &= 0x3FFF
    return bytes(((value >> 7) & 0x7F, value & 0x7F))


def decode14(data: bytes) -> int:
    value = ((data[0] & 0x7F) << 7) | (data[1] & 0x7F)
    return value - 0x4000 if value > 0x1FFF else value


def encode35(value: int) -> bytes:
    value &= 0x7_FFFF_FFFF
    return bytes(((value >> shift) & 0x7F) for shift in (28, 21, 14, 7, 0))


def decode35(data: bytes) -> int:
    value = 0
    for byte in data:
        value = (value << 7) | (byte & 0x7F)
    if value > 0x3_FFFF_FFFF:
        value -= 0x8_0000_0000
    return value


def unwrap(datagram: bytes, swizzle: Swizzle) -> bytes | None:
    """Checks the checksum and returns the unscrambled payload, or None."""
    if len(datagram) < 3:
        return None
    checksum = int.from_bytes(datagram[:2], "big")
    scrambled = datagram[2:]
    if (sum(scrambled) & 0xFFFF) != checksum:
        return None
    return swizzle.decode(scrambled)


# --- Virtual machine --------------------------------------------------------


@dataclass
class Segment:
    start: tuple[float, float]
    end: tuple[float, float]
    speed: float  # mm/s
    laser: bool

    @property
    def length(self) -> float:
        return math.dist(self.start, self.end)

    @property
    def duration(self) -> float:
        return self.length / max(self.speed, 0.1)


def interpolate(a: tuple[float, float], b: tuple[float, float], t: float) -> tuple[float, float]:
    return (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t)


class Player:
    """Plays a list of segments in real time, with pause/resume."""

    def __init__(self, segments: list[Segment], now: float):
        self.segments = segments
        self.cumulative: list[float] = []
        total = 0.0
        for segment in segments:
            total += segment.duration
            self.cumulative.append(total)
        self.total = total
        self.elapsed = 0.0
        self.last = now
        self.paused = False
        self.finished = not segments

    def tick(self, now: float) -> None:
        delta = max(0.0, now - self.last)
        self.last = now
        if self.paused or self.finished:
            return
        self.elapsed += delta
        if self.elapsed >= self.total:
            self.elapsed = self.total
            self.finished = True

    def position(self) -> tuple[float, float]:
        if not self.segments:
            return (0.0, 0.0)
        if self.elapsed >= self.total:
            return self.segments[-1].end
        index = 0
        while index < len(self.cumulative) and self.cumulative[index] < self.elapsed:
            index += 1
        if index >= len(self.segments):
            return self.segments[-1].end
        before = self.cumulative[index - 1] if index > 0 else 0.0
        segment = self.segments[index]
        span = max(segment.duration, 1e-9)
        t = max(0.0, min(1.0, (self.elapsed - before) / span))
        return interpolate(segment.start, segment.end, t)

    @property
    def progress(self) -> float:
        if self.total <= 0:
            return 1.0 if self.finished else 0.0
        return max(0.0, min(1.0, self.elapsed / self.total))


class RuidaSimulator:
    def __init__(self, args: argparse.Namespace):
        self.args = args
        self.swizzle = Swizzle(args.magic)
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            self.socket.bind((args.host, args.port))
        except OSError as error:
            raise SystemExit(f"cannot listen on {args.host}:{args.port}: {error}")
        self.socket.settimeout(0.05)
        self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)

        self.bed_w = float(args.bed[0])
        self.bed_h = float(args.bed[1])
        self.x = 0.0
        self.y = 0.0
        self.last_speed = args.rapid
        self.status = STATUS_IDLE
        self.jog: tuple[float, float] | None = None
        self.last_tick = time.monotonic()
        self.player: Player | None = None
        self.player_kind = ""
        self.job_segments: list[Segment] = []
        self.job_layer = 0
        self.job_bytes = 0
        self.job_cursor = (0.0, 0.0)
        self.job_buffer = bytearray()
        self.job_active = False
        self.job_started = 0.0
        self.last_progress = -1
        self.pause_started: float | None = None
        self.paused_total = 0.0
        self.client: tuple[str, int] | None = None
        self.param_reads = 0
        self.packets = 0
        self.running = True
        self.last_status_log = 0.0

    # -- output ----------------------------------------------------------

    def log(self, message: str, *, verbose_only: bool = False) -> None:
        if verbose_only and not self.args.verbose:
            return
        print(f"{time.strftime('%H:%M:%S')} [{self.args.name}] {message}", flush=True)

    def log_status(self, force: bool = False) -> None:
        now = time.monotonic()
        if not force and now - self.last_status_log < 2.0:
            return
        self.last_status_log = now
        state = "paused" if self.status == STATUS_PAUSED else ("moving" if self.status == STATUS_MOVING else "idle")
        self.log(f"status {state} x={self.x:.1f} y={self.y:.1f} mm")

    # -- socket ----------------------------------------------------------

    def send(self, payload: bytes, address: tuple[str, int]) -> None:
        self.socket.sendto(self.swizzle.encode(payload), address)

    def send_ack(self, address: tuple[str, int]) -> None:
        self.socket.sendto(self.swizzle.encode(bytes([ACK])), address)

    def send_nak(self, address: tuple[str, int]) -> None:
        self.socket.sendto(self.swizzle.encode(bytes([NAK])), address)

    def send_param(self, address: tuple[str, int], param: tuple[int, int], value: int) -> None:
        payload = bytes([0xDA, 0x01, param[0], param[1]]) + encode35(int(value))
        self.send(payload, address)

    def param_value(self, param: tuple[int, int]) -> int:
        if param == PARAM_CARD_ID:
            return 0x0006445
        if param == PARAM_STATUS:
            return self.status
        if param == PARAM_X:
            return int(round(self.x * 1000.0))
        if param == PARAM_Y:
            return int(round(self.y * 1000.0))
        if param == PARAM_BED_W:
            return int(round(self.bed_w * 1000.0))
        if param == PARAM_BED_H:
            return int(round(self.bed_h * 1000.0))
        return 0

    # -- command stream --------------------------------------------------

    def handle_packet(self, payload: bytes, address: tuple[str, int]) -> None:
        if len(payload) >= 4 and payload[0] == 0xDA and payload[1] == 0x00:
            param = (payload[2], payload[3])
            self.param_reads += 1
            value = self.param_value(param)
            self.log(f"read parameter {param[0]:02X}{param[1]:02X} -> {value}", verbose_only=True)
            self.send_param(address, param, value)
            return

        # A job arrives as commands split over many packets. Keep any partial
        # command for the next packet.
        self.job_buffer.extend(payload)
        self.parse_commands(address)

    def parse_commands(self, address: tuple[str, int]) -> None:
        buf = self.job_buffer
        while buf:
            length = self.command_length(buf)
            if length is None or length <= 0 or length > len(buf):
                if len(buf) < 2:
                    return  # wait for more bytes
                self.log(f"unknown command {buf[0]:02X} (stopping the parse of this stream)", verbose_only=True)
                self.job_buffer.clear()
                return
            command = bytes(buf[:length])
            del buf[:length]
            self.apply_command(command, address)

    def command_length(self, buf: bytearray) -> int | None:
        op = buf[0]
        if len(buf) < 2 and op in (0xD8, 0xE6, 0xE7, 0xC9, 0xC6, 0xCA, 0xEA, 0xE5, 0xF1):
            return None
        if op == 0xD8:
            return 2
        if op == 0xE6:
            return 2
        if op == 0xF0:
            return 1
        if op == 0xF1:
            return 3 if buf[1] == 0x02 else (12 if buf[1] == 0x03 else None)
        if op == 0xE7:
            sub = buf[1]
            lengths = {
                0x00: 2, 0x06: 12, 0x38: 3, 0x03: 12, 0x07: 12, 0x50: 12, 0x51: 12,
                0x04: 16, 0x05: 3, 0x52: 13, 0x53: 13, 0x61: 13, 0x62: 13,
                0x54: 8, 0x55: 8, 0x0A: 7, 0x60: 3, 0x0B: 3, 0x13: 12,
                0x17: 12, 0x23: 12, 0x24: 3, 0x08: 16,
            }
            return lengths.get(sub)
        if op == 0xC9:
            return {0x02: 7, 0x04: 8}.get(buf[1])
        if op == 0xC6:
            sub = buf[1]
            if sub in (0x31, 0x32, 0x41, 0x42):
                return 5  # sub, part, 2-byte power
            if sub in (0x01, 0x02, 0x21, 0x22):
                return 4  # sub, 2-byte power
            if sub in (0x12, 0x13):
                return 7  # sub, 5-byte value
            return None
        if op == 0xCA:
            sub = buf[1]
            if sub == 0x06:
                return 8
            if sub == 0x41:
                return 4
            if sub in (0x01, 0x02, 0x03, 0x22):
                return 3
            return None
        if op in (0xEA,):
            return 2
        if op == 0xE5:
            return 7
        if op == 0xD7:
            return 1
        if op in (0x88, 0xA8):
            return 11
        if op in (0x89, 0xA9):
            return 5
        if op in (0x8A, 0xAA, 0x8B, 0xAB):
            return 3
        if op == 0xD9:
            return 13  # D9 10 00 + x + y
        return None

    def apply_command(self, cmd: bytes, address: tuple[str, int]) -> None:
        op = cmd[0]
        if op == 0xD8:
            self.d8(cmd[1])
            return
        if op == 0xC9 and len(cmd) >= 7 and cmd[1] == 0x02:
            speed = decode35(cmd[2:7]) / 1000.0
            if 0.1 <= speed <= 2000.0:
                self.last_speed = speed
            self.log(f"speed {self.last_speed:.1f} mm/s", verbose_only=True)
            return
        if op == 0xC9 and len(cmd) >= 8 and cmd[1] == 0x04:
            speed = decode35(cmd[3:8]) / 1000.0
            if 0.1 <= speed <= 2000.0:
                self.last_speed = speed
            self.log(f"layer {cmd[2]} speed {self.last_speed:.1f} mm/s", verbose_only=True)
            return
        if op == 0xCA and len(cmd) >= 3 and cmd[1] == 0x02:
            self.job_layer = cmd[2]
            return
        if op == 0xCA and len(cmd) >= 3 and cmd[1] == 0x03:
            self.log(f"laser {'on' if cmd[2] else 'off'}", verbose_only=True)
            return
        if op in (0x88, 0x89, 0x8A, 0x8B, 0xA8, 0xA9, 0xAA, 0xAB):
            self.move(cmd)
            return
        if op == 0xD9 and len(cmd) >= 13:
            x = decode35(cmd[3:8]) / 1000.0
            y = decode35(cmd[8:13]) / 1000.0
            self.rapid_to(x, y)
            return
        if op == 0xE5:
            return  # file checksum
        if op == 0xD7:
            self.finish_job()
            return
        # Header/settings commands are acknowledged but otherwise ignored here.
        self.log(f"cmd {cmd[:8].hex()} ({len(cmd)} bytes)", verbose_only=True)

    def d8(self, sub: int) -> None:
        if sub in (0x00, 0x10):
            # Start of a new job: forget the previous one.
            self.job_segments.clear()
            self.job_active = True
            self.job_cursor = (self.x, self.y)
            self.job_layer = 0
            self.job_bytes = 0
            self.log("job header received", verbose_only=True)
            return
        if sub == 0x01:
            self.stop()
            return
        if sub == 0x02:
            self.set_paused(True)
            return
        if sub == 0x03:
            self.set_paused(False)
            return
        if sub == 0x2A:
            self.home()
            return
        if 0x20 <= sub <= 0x27:
            self.jog_press(sub - 0x20)
            return
        if 0x30 <= sub <= 0x37:
            self.jog_release(sub - 0x30)
            return
        self.log(f"D8 {sub:02X}", verbose_only=True)

    def move(self, cmd: bytes) -> None:
        cx, cy = self.job_cursor if self.job_active else (self.x, self.y)
        if cmd[0] in (0x88, 0xA8):
            x = decode35(cmd[1:6]) / 1000.0
            y = decode35(cmd[6:11]) / 1000.0
        elif cmd[0] in (0x89, 0xA9):
            x = cx + decode14(cmd[1:3]) / 1000.0
            y = cy + decode14(cmd[3:5]) / 1000.0
        elif cmd[0] in (0x8A, 0xAA):
            x = cx + decode14(cmd[1:3]) / 1000.0
            y = cy
        else:
            x = cx
            y = cy + decode14(cmd[1:3]) / 1000.0
        laser = cmd[0] in (0xA8, 0xA9, 0xAA, 0xAB)
        if self.job_active:
            self.job_segments.append(Segment((cx, cy), (x, y), self.last_speed, laser))
            self.job_cursor = (x, y)
        else:
            self.rapid_to(x, y)
            self.x, self.y = x, y

    def finish_job(self) -> None:
        self.job_active = False
        if not self.job_segments:
            self.log("job ended with no movements")
            return
        cut = sum(segment.length for segment in self.job_segments if segment.laser)
        travel = sum(segment.length for segment in self.job_segments if not segment.laser)
        estimate = sum(segment.duration for segment in self.job_segments)
        self.log(
            f"job received: {len(self.job_segments)} moves, {cut:.0f} mm cut, {travel:.0f} mm travel, "
            f"estimated {estimate:.1f} s"
        )
        self.player = Player(self.job_segments, time.monotonic())
        self.player_kind = "job"
        self.status = STATUS_MOVING
        self.last_progress = -1
        self.job_started = time.monotonic()

    # -- machine actions -------------------------------------------------

    def home(self) -> None:
        self.player = None
        self.status = STATUS_IDLE
        self.x = 0.0
        self.y = 0.0
        self.log("homed to 0, 0")

    def rapid_to(self, x: float, y: float) -> None:
        if self.player is not None:
            self.log("move ignored while a job is running", verbose_only=True)
            return
        if abs(x - self.x) < 1e-6 and abs(y - self.y) < 1e-6:
            return
        segment = Segment((self.x, self.y), (x, y), max(self.args.rapid, 1.0), False)
        self.player = Player([segment], time.monotonic())
        self.player_kind = "move"
        self.status = STATUS_MOVING
        self.log(f"move to {x:.1f}, {y:.1f} mm at {self.args.rapid:.0f} mm/s")

    def jog_press(self, axis: int) -> None:
        directions = {0: (-1, 0), 1: (1, 0), 2: (0, 1), 3: (0, -1)}
        if axis not in directions:
            self.log(f"jog key {axis} (Z/U) ignored", verbose_only=True)
            return
        if self.player is not None:
            self.log("jog ignored while a job is running")
            return
        self.jog = directions[axis]
        self.status = STATUS_MOVING
        self.log(f"jog {self.jog} pressed")

    def jog_release(self, axis: int) -> None:
        if self.jog is not None:
            self.log("jog released")
        self.jog = None
        if self.status == STATUS_MOVING and self.player is None:
            self.status = STATUS_IDLE

    def set_paused(self, paused: bool) -> None:
        if self.player is None:
            self.log("pause/resume with no job", verbose_only=True)
            return
        if paused and not self.player.paused:
            self.player.paused = True
            self.status = STATUS_PAUSED
            self.log("paused")
        elif not paused and self.player.paused:
            self.player.paused = False
            self.status = STATUS_MOVING
            self.log("resumed")

    def stop(self) -> None:
        had_work = self.player is not None or self.job_active
        self.player = None
        self.job_active = False
        self.job_segments.clear()
        self.job_buffer.clear()
        self.jog = None
        self.status = STATUS_IDLE
        if had_work:
            self.log("stopped")

    # -- main loop -------------------------------------------------------

    def tick(self) -> None:
        now = time.monotonic()
        delta = max(0.0, now - self.last_tick)
        self.last_tick = now
        if self.jog is not None:
            speed = self.args.jog
            self.x = max(0.0, min(self.bed_w, self.x + self.jog[0] * speed * delta))
            self.y = max(0.0, min(self.bed_h, self.y + self.jog[1] * speed * delta))
            return
        if self.player is None:
            return
        self.player.tick(now)
        self.x, self.y = self.player.position()
        if self.player_kind == "job":
            progress = self.player.progress
            decile = int(progress * 10)
            if decile != self.last_progress:
                self.last_progress = decile
                if progress < 1.0:
                    self.log(f"cutting {progress * 100:.0f}%  x={self.x:.1f} y={self.y:.1f} mm")
        if self.player.finished:
            if self.player_kind == "job":
                took = now - self.job_started
                self.log(f"job done in {took:.1f} s")
            else:
                self.log(f"arrived at {self.x:.1f}, {self.y:.1f} mm")
            self.player = None
            self.status = STATUS_IDLE

    def run(self) -> None:
        where = f"udp/{self.args.host}:{self.args.port}"
        if self.args.host in ("0.0.0.0", "::"):
            where += " (all interfaces)"
        self.log(
            f"Ruida simulator on {where} (magic 0x{self.args.magic:02X}), "
            f"bed {self.bed_w:.0f}x{self.bed_h:.0f} mm - waiting for a client"
        )
        while self.running:
            try:
                datagram, address = self.socket.recvfrom(4096)
            except socket.timeout:
                self.tick()
                continue
            except KeyboardInterrupt:
                break
            self.packets += 1
            if self.client != address:
                self.client = address
                self.param_reads = 0
                self.log(f"client {address[0]}:{address[1]} connected to {self.args.host}:{self.args.port}")
            payload = unwrap(datagram, self.swizzle)
            if payload is None:
                self.log(f"bad checksum in {len(datagram)}-byte packet, sent NAK", verbose_only=True)
                self.send_nak(address)
                continue
            self.send_ack(address)
            self.tick()
            self.handle_packet(payload, address)
            self.tick()
            self.log(f"packet {len(datagram)} bytes", verbose_only=True)
        self.log(f"stopped after {self.packets} packets")
        self.socket.close()


def parse_bed(text: str) -> tuple[float, float]:
    try:
        w, h = text.lower().split("x")
        return float(w), float(h)
    except ValueError as error:
        raise argparse.ArgumentTypeError("bed must look like 600x400") from error


def main() -> None:
    parser = argparse.ArgumentParser(description="Simulate a Ruida laser controller on UDP.")
    parser.add_argument("--port", type=int, default=50200, help="UDP port to listen on (default 50200)")
    parser.add_argument("--host", default="0.0.0.0", help="address to bind (default 0.0.0.0)")
    parser.add_argument("--name", default="Ruida", help="name shown in log lines / multiple instances")
    parser.add_argument("--bed", type=parse_bed, default=(600.0, 400.0), help="bed size in mm, e.g. 600x400")
    parser.add_argument("--magic", type=lambda v: int(v, 0), default=0x88, help="scrambling key (0x88 for RDC644x)")
    parser.add_argument("--rapid", type=float, default=150.0, help="rapid/jog speed for simulated moves, mm/s")
    parser.add_argument("--jog", type=float, default=50.0, help="continuous jog speed, mm/s")
    parser.add_argument("--tick", type=float, default=0.05, help="simulation step, seconds")
    parser.add_argument("--verbose", action="store_true", help="log every packet, parameter read and command")
    args = parser.parse_args()

    simulator = RuidaSimulator(args)

    def stop(_signum, _frame):
        simulator.running = False

    signal.signal(signal.SIGINT, stop)
    signal.signal(signal.SIGTERM, stop)
    try:
        simulator.run()
    except OSError as error:
        print(f"error: {error}", file=sys.stderr, flush=True)
        raise SystemExit(1)


if __name__ == "__main__":
    main()
