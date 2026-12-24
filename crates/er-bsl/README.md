# er-bsl

Driver for **BSL / SeaCAD DBK2JP** galvo controller boards (Cypress FX2LP, USB
`04b4:1004`), used by some cheaper fiber, CO2, UV, green, MOPA and YAG lasers.

This crate is vendored from [CtrlBSL](https://github.com/gamerpaddy/CtrlBSL) by
**gamerpaddy**, commit `2023b7293758abc6116db198c5cadc94e24dd11d`, under the
WTFPL (see `LICENSE`). Thank you to the author for reverse-engineering the
protocol and publishing the implementation.

Changes for EtchRay:

- renamed the crate from `dbk2jp` to `er-bsl` / `er_bsl`;
- removed the optional PyO3 Python module and the standalone CLI binary;
- uses `rusb` with the `vendored` feature on Unix, matching the rest of
  EtchRay, and no longer needs an optional Cargo feature;
- kept its upstream Rust 2021 edition (its inline Windows FFI declarations
  rely on it) and updated the workspace version and metadata.

## Status

The original project calls this a work in progress, verified on one DBK2JP
board. CO2 and fiber output are verified on hardware; UV, green, YAG and MOPA
output are unverified, and MOPA type `0x55` muted every output on the tested
board (use fiber type `0x11` with the pulse-width frame `0x0206`). Treat the
first run on a new board as a bench test: low power, short vectors, hand on the
supply.

## Transports

- **Windows:** stock Cypress **CYUSB3** driver via inline `DeviceIoControl`
  calls (no Zadig/WinUSB swap).
- **Linux/macOS:** libusb through vendored `rusb`. On Linux, grant usbfs access
  with a udev rule for `04b4:1004` or run as root.

## Tests

`cargo test -p er-bsl` runs the offline geometry and timing checks against a
fake transport; no hardware is needed.
