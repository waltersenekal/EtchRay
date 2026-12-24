//! NewlyDraw / Newly laser controller support over USB (`0471:0999`).
//!
//! Protocol adapted from MeerK40t's `meerk40t/newly` module (MIT, Copyright (c) 2021
//! meerk40t). Thanks to Betaeta and Lynxis for the protocol documentation.

pub mod controller;
pub mod protocol;
pub mod usb;

pub use controller::{Controller, Layer, NewlyStatus};
pub use protocol::{Settings, build_job};
