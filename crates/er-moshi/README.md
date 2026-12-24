# er-moshi

Driver for **Moshiboard MS10105 V4.XX** CO₂ laser controllers over the CH341 USB bridge
(`1a86:5512`). The protocol and swizzled program format are adapted from MeerK40t's
`meerk40t/moshi` module (MIT License; see `LICENSE` in this crate and the top-level `NOTICE`).

- `protocol.rs` builds Moshi vector programs (speed header, offset, absolute moves/cuts,
  termination) and defines the realtime command bytes and status codes (`205` OK, `207`
  processing, error/reset values).
- `controller.rs` wraps the shared CH341 bulk transport from `er-k40`, handles EPP data/address
  framing, polls the board status, and implements connect/home/jog/frame/run/stop.
- Layer power is ignored because Moshiboards have no software power control; use the machine's
  knob. Vector speed is sent once per program (per layer) and is capped at 256 mm/s.
- `pause`/`resume` are not supported by the Moshiboard protocol yet.

This driver is covered by tests against a simulated board and still needs validation on real
hardware.
