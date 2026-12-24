# er-k40

Driver for **K40 / Lihuiyu M2 / M3 Nano** CO₂ laser controllers using the LHYMICRO-GL
protocol over the CH341 USB bridge (`1a86:5512`).

The protocol and encoder are adapted from:

- **[Tlaku](https://github.com/jahziel1/tlaku)** (`tlaku-lhymicro`, `tlaku-core`,
  `tlaku-i18n`) by the Tlaku contributors, MIT licensed — see `LICENSE` and
  `NOTICE`. The original project rewrote MeerK40t's driver in Rust with extensive
  emulator-backed tests; this repository vendors a trimmed copy.
- **[MeerK40t](https://github.com/meerk40t/meerk40t)** (`meerk40t/lihuiyu/`,
  `meerk40t/ch341/`), MIT licensed, which Tlaku and this copy use as the protocol
  reference.
- CRC-8 lookup/tables from Arjen Lentz (BSD-2-Clause), via MeerK40t.

Changes for EtchRay:

- renamed the crates to `er-k40`, `er-k40-core` and `er-k40-i18n`;
- trimmed `er-k40-core` to the point/toolpath types the encoder needs and
  `er-k40-i18n` to the `core`/`lhymicro` catalogs, defaulting to English;
- replaced Tlaku's `nusb` transport with EtchRay's vendored `rusb` transport
  (same CH341 EPP 1.9 vendor request and bulk endpoints);
- added `controller.rs`, the machine-space wrapper used by EtchRay (top-left,
  Y-down paths, pause/resume/stop bridging, job streaming);
- kept the upstream emulator and tests.

## Limits

- The M2 Nano has **no software power control**: power is set on the machine's
  knob; layer power above 0 means "laser on" and layer power 0 means "off".
- Only the M2 Nano board is targeted. M3 Nano / hardware PWM and `.cor` lens
  correction are not exposed yet.
- Position is counted from the top-left home because the board reports no
  position; home the machine before moving or running a job.
- The upstream project calls its hardware support experimental; treat the first
  run on a new board as a bench test (low power, scrap material, hand on the
  switch).


## M3 Nano hardware PWM

The controller accepts board `M3` (speed-code selection differs from M2) and an optional
`pwm_enabled` / `power_scale` setting. With hardware PWM on, `run_job` sends each layer as its own
program and precedes it with MeerK40t's zero-padded `AT1 m n` frame for the layer's power, scaled
by the max-power percentage (default 30 %). The encoder suppresses its "power ignored" warning
when hardware power is active. M3 PWM is covered by packet/emulator tests but has not been tried
on a real M3 Nano.
