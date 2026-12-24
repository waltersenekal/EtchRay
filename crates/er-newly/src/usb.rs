//! Newly USB transport (`0471:0999`): interrupt length/confirmation plus bulk payload.
//!
//! Adapted from MeerK40t's `meerk40t/newly/usb_connection.py` (MIT).

use std::time::Duration;

pub const VENDOR_ID: u16 = 0x0471;
pub const PRODUCT_ID: u16 = 0x0999;
pub const WRITE_INTERRUPT: u8 = 0x01;
pub const READ_INTERRUPT: u8 = 0x81;
pub const WRITE_BULK: u8 = 0x02;
pub const READ_BULK: u8 = 0x82;
pub const MAX_PACKET: usize = 0x1000;

/// Low-level interrupt/bulk endpoint operations, abstracted for fake-transport tests.
pub trait UsbPort: Send {
    fn write_interrupt(&mut self, data: &[u8]) -> Result<(), String>;
    fn read_interrupt(&mut self, len: usize) -> Result<Vec<u8>, String>;
    fn write_bulk(&mut self, data: &[u8]) -> Result<(), String>;
    fn read_bulk(&mut self, len: usize) -> Result<Vec<u8>, String>;
}

/// A Newly USB connection implementing the length → confirmation → bulk packet protocol.
pub struct UsbLink {
    port: Box<dyn UsbPort>,
    max_retries: usize,
}

impl UsbLink {
    pub fn open() -> Result<Self, String> {
        let port = RusbPort::open()?;
        Ok(Self { port: Box::new(port), max_retries: 10 })
    }

    pub fn with_port(port: Box<dyn UsbPort>) -> Self {
        Self { port, max_retries: 10 }
    }

    pub fn port_mut(&mut self) -> &mut dyn UsbPort {
        &mut *self.port
    }
}

pub fn write_packet(link: &mut UsbLink, packet: &[u8]) -> Result<(), String> {
    if packet.is_empty() {
        return Ok(());
    }
    if packet.len() > MAX_PACKET {
        return Err(format!("Newly packet is {} bytes (maximum {MAX_PACKET})", packet.len()));
    }
    let length = (packet.len() as u16).to_be_bytes();
    let mut retries = 0usize;
    loop {
        link.port.write_interrupt(&length)?;
        let confirm = link.port.read_interrupt(1)?;
        if confirm.first() == Some(&1) {
            link.port.write_bulk(packet)?;
            return Ok(());
        }
        retries += 1;
        if retries > link.max_retries {
            return Err("Newly device did not confirm the packet length".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

struct RusbPort {
    handle: rusb::DeviceHandle<rusb::GlobalContext>,
    timeout: Duration,
}

impl RusbPort {
    fn open() -> Result<Self, String> {
        let devices = rusb::devices().map_err(|e| format!("USB enumeration failed: {e}"))?;
        let device = devices
            .iter()
            .find(|d| {
                d.device_descriptor()
                    .map(|x| x.vendor_id() == VENDOR_ID && x.product_id() == PRODUCT_ID)
                    .unwrap_or(false)
            })
            .ok_or_else(|| format!("no Newly device ({VENDOR_ID:04X}:{PRODUCT_ID:04X}) found"))?;
        let handle = device.open().map_err(|e| format!("could not open Newly device: {e}"))?;
        let _ = handle.set_auto_detach_kernel_driver(true);
        handle
            .claim_interface(0)
            .map_err(|e| format!("could not claim Newly USB interface: {e}"))?;
        Ok(Self { handle, timeout: Duration::from_millis(2000) })
    }
}

impl Drop for RusbPort {
    fn drop(&mut self) {
        let _ = self.handle.release_interface(0);
    }
}

impl UsbPort for RusbPort {
    fn write_interrupt(&mut self, data: &[u8]) -> Result<(), String> {
        self.handle
            .write_interrupt(WRITE_INTERRUPT, data, self.timeout)
            .map(|_| ())
            .map_err(|e| format!("Newly interrupt write failed: {e}"))
    }

    fn read_interrupt(&mut self, len: usize) -> Result<Vec<u8>, String> {
        let mut buf = vec![0u8; len];
        let n = self
            .handle
            .read_interrupt(READ_INTERRUPT, &mut buf, self.timeout)
            .map_err(|e| format!("Newly interrupt read failed: {e}"))?;
        buf.truncate(n);
        Ok(buf)
    }

    fn write_bulk(&mut self, data: &[u8]) -> Result<(), String> {
        self.handle
            .write_bulk(WRITE_BULK, data, Duration::from_secs(5))
            .map(|_| ())
            .map_err(|e| format!("Newly bulk write failed: {e}"))
    }

    fn read_bulk(&mut self, len: usize) -> Result<Vec<u8>, String> {
        let mut buf = vec![0u8; len];
        let n = self
            .handle
            .read_bulk(READ_BULK, &mut buf, self.timeout)
            .map_err(|e| format!("Newly bulk read failed: {e}"))?;
        buf.truncate(n);
        Ok(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct FakePort {
        calls: Arc<Mutex<Vec<String>>>,
        confirm: Vec<u8>,
        fail_confirm_first: usize,
    }

    impl UsbPort for FakePort {
        fn write_interrupt(&mut self, data: &[u8]) -> Result<(), String> {
            self.calls.lock().unwrap().push(format!("irq:{data:02x?}"));
            Ok(())
        }
        fn read_interrupt(&mut self, _len: usize) -> Result<Vec<u8>, String> {
            self.calls.lock().unwrap().push("confirm".into());
            if self.fail_confirm_first > 0 {
                self.fail_confirm_first -= 1;
                Ok(vec![0])
            } else {
                Ok(self.confirm.clone())
            }
        }
        fn write_bulk(&mut self, data: &[u8]) -> Result<(), String> {
            self.calls.lock().unwrap().push(format!("bulk:{data:02x?}"));
            Ok(())
        }
        fn read_bulk(&mut self, _len: usize) -> Result<Vec<u8>, String> {
            Ok(vec![])
        }
    }

    fn link(fail_confirm_first: usize) -> (UsbLink, Arc<Mutex<Vec<String>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let port = FakePort { calls: Arc::clone(&calls), confirm: vec![1], fail_confirm_first };
        (UsbLink::with_port(Box::new(port)), calls)
    }

    #[test]
    fn packet_write_sends_big_endian_length_waits_for_confirmation_then_bulk() {
        let (mut l, calls) = link(0);
        write_packet(&mut l, &[0x42, 0x43, 0x44]).unwrap();
        assert_eq!(*calls.lock().unwrap(), vec!["irq:[00, 03]", "confirm", "bulk:[42, 43, 44]"]);
    }

    #[test]
    fn bad_confirmation_is_retried_from_the_length_step() {
        let (mut l, calls) = link(1);
        write_packet(&mut l, &[7]).unwrap();
        assert_eq!(*calls.lock().unwrap(), vec!["irq:[00, 01]", "confirm", "irq:[00, 01]", "confirm", "bulk:[07]"]);
    }

    #[test]
    fn rejects_packets_over_the_4k_limit() {
        let (mut l, _calls) = link(0);
        assert!(write_packet(&mut l, &vec![0u8; 4097]).unwrap_err().contains("maximum"));
    }
}
