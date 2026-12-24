# er-newly

Driver for **NewlyDraw / Newly** CO₂ laser controllers (USB `0471:0999`). The USB protocol,
HPGL-style command stream, speed charts, power scaling and defaults are adapted from MeerK40t's
`meerk40t/newly` package (MIT License; see `LICENSE` and the top-level `NOTICE`).

- `usb.rs` implements the three-step transfer: interrupt endpoint `0x01` sends a big-endian
  packet length, interrupt `0x81` returns confirmation `0x01`, then bulk `0x02` carries up to
  4096 bytes. Packets are retried from the length step on a bad confirmation.
- `protocol.rs` builds the HPGL command stream (`ZZZFile0;…;ZED;` jobs, `DW` laser-off frame,
  `VP/VK` currents, `PL` PWM, `SP/DA` pen/power, `VQ/VJ` speed-chart values, `VS` speed,
  `PR/PA`, `PD/PU` marks/moves, replay `ZG0`). The MeerK40t rectangle fixture is a unit test.
- `controller.rs` wraps connect, home (`RS`), rapid moves, laser-off frame, streamed jobs, and
  realtime pause/resume/stop (`ZT`/`ZG`/`ZQ`). Layer power scales below the machine's maximum
  power setting (default 20 %).

Limitations: the board reports no live position or job-completion status; EtchRay tracks the
last commanded position and reports a job finished after the transfer is accepted. Pause/resume
are the protocol's realtime commands and have not been validated on hardware. Only vector/fill
paths are streamed; raster scanline (`YF`/`YZ`/`XF`/`XZ`) output is not implemented yet.

Covered by tests against a simulated transport; still needs validation on real hardware.
