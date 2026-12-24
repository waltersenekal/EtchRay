//! CH341 USB transport for the K40 M2 Nano (VID 1A86, PID 5512) using `rusb`.
//!
//! The board uses a CH341A/B in EPP 1.9 mode: bulk writes on endpoint 0x02, bulk reads on
//! 0x82, and one vendor control transfer (`0xB1`, `wValue = 0x0102`) to select EPP mode.
//! Adapted from Tlaku's `usb.rs` (MIT) to EtchRay's existing `rusb` transport; the original
//! used `nusb`. Keep the copyright/licence notices in LICENSE and NOTICE.

use crate::transport::{Transport, TransportError, TransportInfo};
use er_k40_i18n::tr;
use std::fmt;
use std::time::Duration;

pub use crate::transport::{EP_IN, EP_OUT, PRODUCT_ID, VENDOR_ID};

/// Vendor control request that initialises the CH341 parallel port.
const REQ_PARA_INIT: u8 = 0xB1;
/// `wValue` of [`REQ_PARA_INIT`] for EPP 1.9: `(1 << 8) | 2`.
const PARA_INIT_EPP19: u16 = 0x0102;
/// Vendor request that reads the chip version.
const REQ_GET_VERSION: u8 = 0x5F;

#[derive(Debug, Clone, Copy)]
pub struct UsbTimeouts {
    pub write: Duration,
    pub read: Duration,
    pub control: Duration,
}

impl Default for UsbTimeouts {
    fn default() -> Self {
        UsbTimeouts {
            write: Duration::from_secs(10),
            read: Duration::from_millis(1500),
            control: Duration::from_millis(1500),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbCandidate {
    pub index: usize,
    pub bus_id: String,
    pub address: u8,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
}

impl fmt::Display for UsbCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids = format!("{VENDOR_ID:04X}:{PRODUCT_ID:04X}");
        f.write_str(&match self.product.as_deref() {
            Some(p) => tr!(
                "lhymicro.usb.candidate_product",
                index = self.index,
                ids = ids,
                bus = self.bus_id,
                address = self.address,
                product = p
            ),
            None => tr!(
                "lhymicro.usb.candidate",
                index = self.index,
                ids = ids,
                bus = self.bus_id,
                address = self.address
            ),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// No `1A86:5512` board is connected.
    NoDevice,
    /// The OS refuses open or claim (permissions, or another program owns it).
    Permission(String),
    /// Another program or driver owns the board.
    Busy(String),
    Other(String),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::NoDevice => f.write_str(&tr!(
                "lhymicro.usb.no_device",
                ids = format!("{VENDOR_ID:04X}:{PRODUCT_ID:04X}")
            )),
            OpenError::Permission(m) => f.write_str(&tr!("lhymicro.usb.permission", m = m)),
            OpenError::Busy(m) => f.write_str(&tr!("lhymicro.usb.busy", m = m)),
            OpenError::Other(m) => f.write_str(&tr!("lhymicro.usb.other", m = m)),
        }
    }
}

impl std::error::Error for OpenError {}

fn describe_device(d: &rusb::Device<rusb::GlobalContext>) -> (String, u8, Option<String>, Option<String>, Option<String>) {
    let (bus, addr) = (d.bus_number(), d.address());
    let mut strings = (None, None, None);
    if let Ok(h) = d.open() {
        let lang = h.read_languages(Duration::from_millis(200)).ok().and_then(|l| l.first().copied());
        if let Some(lang) = lang {
            let desc = d.device_descriptor().ok();
            if let Some(desc) = desc {
                strings = (
                    h.read_manufacturer_string(lang, &desc, Duration::from_millis(200)).ok(),
                    h.read_product_string(lang, &desc, Duration::from_millis(200)).ok(),
                    h.read_serial_number_string(lang, &desc, Duration::from_millis(200)).ok(),
                );
            }
        }
    }
    (format!("{bus}"), addr, strings.0, strings.1, strings.2)
}

fn is_board(d: &rusb::Device<rusb::GlobalContext>) -> bool {
    d.device_descriptor()
        .map(|x| x.vendor_id() == VENDOR_ID && x.product_id() == PRODUCT_ID)
        .unwrap_or(false)
}

fn list_devices() -> Result<Vec<rusb::Device<rusb::GlobalContext>>, OpenError> {
    let devices = rusb::devices().map_err(|e| OpenError::Other(e.to_string()))?;
    Ok(devices.iter().filter(is_board).collect())
}

/// Lists the connected CH341 `1A86:5512` boards (M2 Nano or Moshiboard).
pub fn list_boards() -> Result<Vec<UsbCandidate>, OpenError> {
    let devices = list_devices()?;
    Ok(devices
        .iter()
        .enumerate()
        .map(|(index, d)| {
            let (bus_id, address, manufacturer, product, serial) = describe_device(d);
            UsbCandidate { index, bus_id, address, manufacturer, product, serial }
        })
        .collect())
}

pub struct UsbTransport {
    handle: rusb::DeviceHandle<rusb::GlobalContext>,
    timeouts: UsbTimeouts,
    info: TransportInfo,
}

impl UsbTransport {
    /// Opens board `index`, switches it to EPP mode and prepares the transport.
    pub fn open(index: usize, timeouts: UsbTimeouts) -> Result<Self, OpenError> {
        let devices = list_devices()?;
        let device = devices.get(index).ok_or(OpenError::NoDevice)?;
        let desc = device.device_descriptor().map_err(|e| OpenError::Other(e.to_string()))?;
        let (bus_id, address, manufacturer, product, serial) = describe_device(device);
        let info = TransportInfo {
            name: product.clone().unwrap_or_else(|| "CH341".to_string()),
            vendor_id: VENDOR_ID,
            product_id: PRODUCT_ID,
            chip_version: None,
        };
        let _ = (manufacturer, serial, bus_id, address, desc);
        let handle = device.open().map_err(|e| match e {
            rusb::Error::Access => OpenError::Permission(e.to_string()),
            rusb::Error::Busy => OpenError::Busy(e.to_string()),
            _ => OpenError::Other(e.to_string()),
        })?;
        let _ = handle.set_auto_detach_kernel_driver(true);
        if let Err(e) = handle.claim_interface(0) {
            return Err(match e {
                rusb::Error::Access => OpenError::Permission(e.to_string()),
                rusb::Error::Busy => OpenError::Busy(e.to_string()),
                _ => OpenError::Other(e.to_string()),
            });
        }
        let mut t = UsbTransport { handle, timeouts, info };
        t.init_epp()?;
        t.drain_input();
        t.info.chip_version = t.chip_version().ok();
        Ok(t)
    }

    /// Discards stale bytes from a previous session's unread status replies.
    fn drain_input(&mut self) {
        let mut buf = [0u8; 64];
        for _ in 0..8 {
            match self.handle.read_bulk(EP_IN, &mut buf, Duration::from_millis(30)) {
                Ok(n) if n > 0 => continue,
                _ => break,
            }
        }
    }

    /// EPP 1.9 mode (`0x40 0xB1 0x0102 0x0000`).
    fn init_epp(&mut self) -> Result<(), OpenError> {
        self.handle
            .write_control(0x40, REQ_PARA_INIT, PARA_INIT_EPP19, 0, &[], self.timeouts.control)
            .map_err(|e| OpenError::Other(tr!("lhymicro.usb.epp_mode", e = e)))
            .map(|_| ())
    }

    fn chip_version(&mut self) -> Result<u16, TransportError> {
        let mut b = [0u8; 2];
        let n = self
            .handle
            .read_control(0xC0, REQ_GET_VERSION, 0, 0, &mut b, self.timeouts.control)
            .map_err(map_transfer)?;
        if n < 2 {
            return Err(TransportError::Io(tr!("lhymicro.usb.short_version")));
        }
        Ok(u16::from_le_bytes(b))
    }
}

impl Drop for UsbTransport {
    fn drop(&mut self) {
        let _ = self.handle.release_interface(0);
    }
}

fn map_transfer(e: rusb::Error) -> TransportError {
    match e {
        rusb::Error::Timeout => TransportError::Timeout,
        rusb::Error::NoDevice => TransportError::Disconnected,
        other => TransportError::Io(other.to_string()),
    }
}

impl Transport for UsbTransport {
    fn write(&mut self, data: &[u8]) -> Result<(), TransportError> {
        let mut sent = 0usize;
        while sent < data.len() {
            match self
                .handle
                .write_bulk(EP_OUT, &data[sent..], self.timeouts.write)
            {
                Ok(0) => {
                    return Err(TransportError::Io(tr!(
                        "lhymicro.usb.partial_write",
                        written = sent,
                        total = data.len()
                    )));
                }
                Ok(n) => sent += n,
                Err(rusb::Error::Pipe) => {
                    let _ = self.handle.clear_halt(EP_OUT);
                    return Err(TransportError::Io(tr!("lhymicro.usb.write_stall")));
                }
                Err(e) => return Err(map_transfer(e)),
            }
        }
        Ok(())
    }

    fn read(&mut self, len: usize) -> Result<Vec<u8>, TransportError> {
        // Reads must be requested in multiples of the endpoint packet size on some hosts.
        let req = len.max(1).div_ceil(64) * 64;
        let mut buf = vec![0u8; req];
        match self.handle.read_bulk(EP_IN, &mut buf, self.timeouts.read) {
            Ok(n) => {
                buf.truncate(n);
                Ok(buf)
            }
            Err(rusb::Error::Pipe) => {
                let _ = self.handle.clear_halt(EP_IN);
                Err(TransportError::Io(tr!("lhymicro.usb.read_stall")))
            }
            Err(e) => Err(map_transfer(e)),
        }
    }

    fn info(&self) -> TransportInfo {
        self.info.clone()
    }
}
