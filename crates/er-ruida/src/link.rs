//! UDP transport to a Ruida controller over Ethernet.
//!
//! Commands go to the controller's UDP port 50200; it replies to port 40200.
//! Every packet must be acknowledged (ACK) before the next one is sent; a NAK
//! means the checksum failed and the packet is resent.
//!
//! The reply port is fixed by the controller, and a reply carries no session id (the scrambling
//! key is per model, not per unit), so the only thing that identifies the sender is the address
//! the reply came from. Every link in a process therefore shares one socket on 40200 (`Hub`)
//! and receives the datagrams from its own controller address. Two consequences: each machine
//! needs its own IP address, and only one process per host can control the machines — a second
//! process fails with "port 40200 is in use".

use crate::codec::{decode35, udp_packet, Swizzle, ACK, ENQ, ERR, NAK};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

pub const CONTROLLER_PORT: u16 = 50200;
pub const REPLY_PORT: u16 = 40200;

/// How long a packet waits for its acknowledgement before it is resent.
const ACK_TIMEOUT: Duration = Duration::from_millis(1500);
const RETRIES: u32 = 3;

/// Replies one machine can have queued before the oldest is dropped. A link that stops reading
/// (a paused job thread, a wedged controller) must not stall the shared reader thread: a dropped
/// ACK costs one retransmit, a blocked reader would stall every machine.
const MAX_QUEUED_REPLIES: usize = 64;

/// Payload budget per packet. The protocol allows more, but many firmwares cut near 1000 bytes.
pub const MAX_PAYLOAD: usize = 1000;

#[derive(Debug)]
pub enum LinkError {
    Io(io::Error),
    /// No reply within the timeout.
    Timeout,
    /// The controller rejected the packet repeatedly or reported an error.
    Rejected(&'static str),
    /// A reply that could not be parsed.
    BadReply(Vec<u8>),
    /// Another machine in this process already claims the controller address.
    Conflict(String),
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkError::Io(e) if e.kind() == io::ErrorKind::AddrInUse => {
                write!(f, "UDP port {REPLY_PORT} is in use; close other laser software (e.g. LightBurn, RDWorks) and try again")
            }
            LinkError::Io(e) => write!(f, "network error: {e}"),
            LinkError::Timeout => write!(f, "the controller did not reply; check the IP address and cable"),
            LinkError::Rejected(why) => write!(f, "the controller rejected the data: {why}"),
            LinkError::BadReply(b) => write!(f, "unexpected reply from controller: {b:02X?}"),
            LinkError::Conflict(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for LinkError {}

impl From<io::Error> for LinkError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => LinkError::Timeout,
            _ => LinkError::Io(e),
        }
    }
}

pub type Result<T> = std::result::Result<T, LinkError>;

/// A way of talking to the controller: Ethernet (UDP) or USB (serial).
pub trait Transport: Send {
    /// Sends one packet; returns any data reply (for parameter reads).
    fn send_packet(&self, payload: &[u8]) -> Result<Option<Vec<u8>>>;
    /// Sends a stream of commands, reporting (bytes sent, total).
    fn send_stream(&self, commands: &[Vec<u8>], progress: &mut dyn FnMut(usize, usize)) -> Result<()>;
    /// Reads a controller parameter (memory address) as a signed 35-bit value.
    fn read_param(&self, address: [u8; 2]) -> Result<i64> {
        let reply = self.send_packet(&[0xDA, 0x00, address[0], address[1]])?.ok_or(LinkError::Timeout)?;
        // Reply: DA 01 <addr:2> <value:5> [<value:5>]
        if reply.len() < 9 || reply[2..4] != address {
            return Err(LinkError::BadReply(reply));
        }
        Ok(decode35(reply[4..9].try_into().expect("5 bytes")))
    }
}

impl Transport for UdpLink {
    fn send_packet(&self, payload: &[u8]) -> Result<Option<Vec<u8>>> {
        UdpLink::send_packet(self, payload)
    }

    fn send_stream(&self, commands: &[Vec<u8>], progress: &mut dyn FnMut(usize, usize)) -> Result<()> {
        self.send_commands(commands, progress)
    }
}

/// USB connection: the controller's FTDI chip appears as a serial port. Data is scrambled as on
/// Ethernet, but there is no checksum header and no per-packet acknowledgement.
pub struct SerialLink {
    port: std::sync::Mutex<Box<dyn serialport::SerialPort>>,
    swizzle: Swizzle,
}

impl SerialLink {
    pub fn open(port: &str, magic: u8) -> Result<Self> {
        let serial = serialport::new(port, 115_200)
            .flow_control(serialport::FlowControl::Hardware)
            .timeout(Duration::from_millis(250))
            .open()
            .map_err(|e| LinkError::Io(e.into()))?;
        Ok(Self { port: std::sync::Mutex::new(serial), swizzle: Swizzle::new(magic) })
    }
}

impl Transport for SerialLink {
    fn send_packet(&self, payload: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut port = self.port.lock().expect("serial port lock");
        let _ = port.clear(serialport::ClearBuffer::Input);
        port.write_all(&self.swizzle.encode(payload))?;
        port.flush()?;
        if !payload.starts_with(&[0xDA, 0x00]) {
            return Ok(None);
        }
        // Parameter reads answer DA 01 <addr:2> <value:5>. A late answer to an earlier question
        // (another address) is skipped.
        let deadline = Instant::now() + Duration::from_millis(1500);
        loop {
            let mut reply = [0u8; 9];
            let mut got = 0;
            while got < reply.len() {
                if Instant::now() > deadline {
                    return Err(LinkError::Timeout);
                }
                match port.read(&mut reply[got..]) {
                    // Some USB-serial drivers return at once with nothing instead of waiting for
                    // the timeout; pause so this loop doesn't use a whole processor core.
                    Ok(0) => std::thread::sleep(Duration::from_millis(2)),
                    Ok(n) => got += n,
                    Err(e) if e.kind() == io::ErrorKind::TimedOut => std::thread::sleep(Duration::from_millis(2)),
                    Err(e) => return Err(e.into()),
                }
            }
            let reply = self.swizzle.decode(&reply);
            if reply.get(2..4) == payload.get(2..4) {
                return Ok(Some(reply));
            }
        }
    }

    fn send_stream(&self, commands: &[Vec<u8>], progress: &mut dyn FnMut(usize, usize)) -> Result<()> {
        let total: usize = commands.iter().map(Vec::len).sum();
        let mut sent = 0;
        let mut chunk: Vec<u8> = Vec::with_capacity(MAX_PAYLOAD);
        let mut port = self.port.lock().expect("serial port lock");
        for cmd in commands {
            if !chunk.is_empty() && chunk.len() + cmd.len() > MAX_PAYLOAD {
                port.write_all(&self.swizzle.encode(&chunk))?;
                sent += chunk.len();
                progress(sent, total);
                chunk.clear();
            }
            chunk.extend_from_slice(cmd);
        }
        if !chunk.is_empty() {
            port.write_all(&self.swizzle.encode(&chunk))?;
        }
        port.flush()?;
        progress(total, total);
        Ok(())
    }
}

/// The one reply socket a process uses for all its Ruida links.
struct Hub {
    socket: UdpSocket,
    /// Controller address → the link that owns it.
    peers: Mutex<HashMap<Ipv4Addr, Arc<Inbox>>>,
    /// Addresses already reported as unmatched, so one misconfigured machine logs once.
    unknown: Mutex<HashSet<Ipv4Addr>>,
    dropped: AtomicU64,
}

impl Hub {
    /// Binds the reply socket and starts the reader thread. `port` is [`REPLY_PORT`] everywhere
    /// except in tests, which must not depend on that port being free on the build machine.
    fn bind(port: u16) -> Result<Arc<Self>> {
        let socket = UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
        let hub = Arc::new(Self {
            socket,
            peers: Mutex::new(HashMap::new()),
            unknown: Mutex::new(HashSet::new()),
            dropped: AtomicU64::new(0),
        });
        let reader = Arc::clone(&hub);
        thread::Builder::new().name("ruida-hub".to_string()).spawn(move || reader.read_loop())?;
        Ok(hub)
    }

    fn send_to(&self, packet: &[u8], peer: SocketAddr) -> Result<()> {
        self.socket.send_to(packet, peer)?;
        Ok(())
    }

    /// Claims `ip` for one link. A second machine with the same address would be indistinguishable
    /// from the first, so that is refused instead of silently mixing two machines' replies.
    fn register(&self, ip: Ipv4Addr) -> Result<Arc<Inbox>> {
        let mut peers = lock(&self.peers);
        if peers.contains_key(&ip) {
            return Err(LinkError::Conflict(format!(
                "{ip} is already connected from this program; each Ruida machine needs its own IP address"
            )));
        }
        let inbox = Arc::new(Inbox::new());
        peers.insert(ip, Arc::clone(&inbox));
        Ok(inbox)
    }

    fn unregister(&self, inbox: &Arc<Inbox>) {
        // Compare the inbox, not the address: a reconnect may already have claimed the IP again.
        lock(&self.peers).retain(|_, queued| !Arc::ptr_eq(queued, inbox));
    }

    fn read_loop(self: Arc<Self>) {
        let mut buf = [0u8; 2048];
        loop {
            match self.socket.recv_from(&mut buf) {
                Ok((n, src)) => self.route(src, &buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                // No read error on a UDP socket is worth tearing every machine down for; pause so
                // a persistent one does not spin a core.
                Err(_) => thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    fn route(&self, src: SocketAddr, datagram: &[u8]) {
        let SocketAddr::V4(src) = src else { return };
        let ip = *src.ip();
        let inbox = lock(&self.peers).get(&ip).cloned();
        match inbox {
            Some(inbox) => {
                if !inbox.push(datagram.to_vec()) {
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
            None => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                // Once per address: a controller behind NAT would otherwise log every reply. Written
                // with a checked `write!` so a GUI build with no stderr cannot panic the reader.
                if lock(&self.unknown).insert(ip) {
                    let _ = writeln!(io::stderr(), "ruida: ignoring traffic from {ip}; no connected machine has that address");
                }
            }
        }
    }

    #[cfg(test)]
    fn dropped_replies(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    fn local_port(&self) -> u16 {
        self.socket.local_addr().expect("bound socket has an address").port()
    }
}

/// Datagrams waiting for one controller's link.
struct Inbox {
    queue: Mutex<VecDeque<Vec<u8>>>,
    ready: Condvar,
}

impl Inbox {
    fn new() -> Self {
        Self { queue: Mutex::new(VecDeque::new()), ready: Condvar::new() }
    }

    /// Returns false when a queued reply had to be dropped to make room.
    fn push(&self, datagram: Vec<u8>) -> bool {
        let mut queue = lock(&self.queue);
        let overflowed = queue.len() >= MAX_QUEUED_REPLIES;
        if overflowed {
            queue.pop_front();
        }
        queue.push_back(datagram);
        self.ready.notify_one();
        !overflowed
    }

    fn drain(&self) {
        lock(&self.queue).clear();
    }

    fn recv(&self, timeout: Duration) -> Option<Vec<u8>> {
        let deadline = Instant::now() + timeout;
        let mut queue = lock(&self.queue);
        loop {
            if let Some(datagram) = queue.pop_front() {
                return Some(datagram);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            queue = self.ready.wait_timeout(queue, deadline - now).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic elsewhere must not take the machines' socket with it.
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

static HUB: OnceLock<Arc<Hub>> = OnceLock::new();
/// Serializes the first bind so two connections racing at startup cannot make one of them see the
/// other's socket as "port in use".
static HUB_BIND: Mutex<()> = Mutex::new(());

fn hub() -> Result<Arc<Hub>> {
    if let Some(hub) = HUB.get() {
        return Ok(Arc::clone(hub));
    }
    let _guard = lock(&HUB_BIND);
    if let Some(hub) = HUB.get() {
        return Ok(Arc::clone(hub));
    }
    let hub = Hub::bind(REPLY_PORT)?;
    Ok(HUB.get_or_init(|| hub).clone())
}

/// How a link reaches its controller: through the shared reply socket, or a socket of its own
/// (`connect_with`, used by tests).
enum LinkKind {
    Hub { hub: Arc<Hub>, inbox: Arc<Inbox> },
    Direct(UdpSocket),
}

pub struct UdpLink {
    kind: LinkKind,
    swizzle: Swizzle,
    peer: SocketAddr,
    ack_timeout: Duration,
    retries: u32,
}

impl UdpLink {
    /// Opens the link to a controller at `ip` using the standard ports, through the shared reply
    /// socket so that other machines can be connected at the same time.
    pub fn connect(ip: Ipv4Addr, magic: u8) -> Result<Self> {
        let hub = hub()?;
        let inbox = hub.register(ip)?;
        Ok(Self {
            kind: LinkKind::Hub { hub, inbox },
            swizzle: Swizzle::new(magic),
            peer: SocketAddr::from((ip, CONTROLLER_PORT)),
            ack_timeout: ACK_TIMEOUT,
            retries: RETRIES,
        })
    }

    /// Opens the link on a socket of its own with explicit local and remote addresses.
    ///
    /// Normal connections go through [`UdpLink::connect`]. This bypasses the shared socket, so it
    /// only works when the shared socket is not bound yet, or on a local address other than
    /// [`REPLY_PORT`]; it exists for tests.
    pub fn connect_with(local: SocketAddr, remote: SocketAddr, magic: u8) -> Result<Self> {
        let socket = UdpSocket::bind(local)?;
        socket.connect(remote)?;
        Ok(Self { kind: LinkKind::Direct(socket), swizzle: Swizzle::new(magic), peer: remote, ack_timeout: ACK_TIMEOUT, retries: RETRIES })
    }

    pub fn set_timeout(&mut self, timeout: Duration) {
        self.ack_timeout = timeout;
    }

    /// How many times a timed-out packet is resent. Probing uses 0 so an absent host is not retried.
    pub fn set_retries(&mut self, retries: u32) {
        self.retries = retries;
    }

    fn recv(&self, deadline: Instant) -> Result<Vec<u8>> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(LinkError::Timeout);
        }
        match &self.kind {
            LinkKind::Hub { inbox, .. } => {
                let datagram = inbox.recv(remaining).ok_or(LinkError::Timeout)?;
                Ok(self.swizzle.decode(&datagram))
            }
            LinkKind::Direct(socket) => {
                socket.set_read_timeout(Some(remaining))?;
                let mut buf = [0u8; 2048];
                let n = socket.recv(&mut buf)?;
                Ok(self.swizzle.decode(&buf[..n]))
            }
        }
    }

    /// Throws away replies still waiting from earlier packets. The controller answers slowly while
    /// the head moves, so after a timeout and resend the first answer can arrive late; read then,
    /// it would be taken as the answer to the next question.
    fn drain_stale_replies(&self) {
        match &self.kind {
            LinkKind::Hub { inbox, .. } => inbox.drain(),
            LinkKind::Direct(socket) => {
                if socket.set_nonblocking(true).is_err() {
                    return;
                }
                let mut buf = [0u8; 2048];
                while socket.recv(&mut buf).is_ok() {}
                let _ = socket.set_nonblocking(false);
            }
        }
    }

    /// Sends one packet and waits for its ACK. Any data reply that arrives
    /// alongside the ACK (for parameter reads) is returned.
    pub fn send_packet(&self, payload: &[u8]) -> Result<Option<Vec<u8>>> {
        let packet = udp_packet(&self.swizzle, payload);
        let expects_data = payload.starts_with(&[0xDA, 0x00]);
        self.drain_stale_replies();
        for _ in 0..=self.retries {
            match &self.kind {
                LinkKind::Hub { hub, .. } => hub.send_to(&packet, self.peer)?,
                LinkKind::Direct(socket) => {
                    socket.send(&packet)?;
                }
            }
            let deadline = Instant::now() + self.ack_timeout;
            let mut acked = false;
            let mut data = None;
            loop {
                let reply = match self.recv(deadline) {
                    Ok(r) => r,
                    Err(LinkError::Timeout) => break,
                    Err(e) => return Err(e),
                };
                match reply.as_slice() {
                    [ACK] => acked = true,
                    [NAK] => break, // checksum failed: resend
                    [ERR] => return Err(LinkError::Rejected("error reply (0xCD)")),
                    [ENQ] => {}     // keep-alive
                    // Only the answer to this question: a late answer to an earlier one (another
                    // address) is ignored.
                    [0xDA, 0x01, a, b, ..] if expects_data && payload.get(2..4) == Some(&[*a, *b][..]) => data = Some(reply),
                    _ => {}         // stray traffic
                }
                if acked && (!expects_data || data.is_some()) {
                    return Ok(data);
                }
            }
            if acked {
                // Acknowledged but the data reply never came.
                return Err(LinkError::Timeout);
            }
        }
        Err(LinkError::Timeout)
    }

    /// Sends a stream of commands, packing whole commands into packets of at most [`MAX_PAYLOAD`] bytes.
    pub fn send_commands(&self, commands: &[Vec<u8>], mut progress: impl FnMut(usize, usize)) -> Result<()> {
        let total: usize = commands.iter().map(Vec::len).sum();
        let mut sent = 0;
        let mut packet: Vec<u8> = Vec::with_capacity(MAX_PAYLOAD);
        for cmd in commands {
            if !packet.is_empty() && packet.len() + cmd.len() > MAX_PAYLOAD {
                self.send_packet(&packet)?;
                sent += packet.len();
                progress(sent, total);
                packet.clear();
            }
            packet.extend_from_slice(cmd);
        }
        if !packet.is_empty() {
            self.send_packet(&packet)?;
            progress(total, total);
        }
        Ok(())
    }
}

impl Drop for UdpLink {
    fn drop(&mut self) {
        // The shared socket outlives the link (keep-alive), but this machine's address must be free
        // for a reconnect or another machine.
        if let LinkKind::Hub { hub, inbox } = &self.kind {
            hub.unregister(inbox);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{encode35, MAGIC_644X};

    const CARD_ID: [u8; 2] = [0x05, 0x7E];

    /// A controller stand-in: ACKs every packet, and answers a `DA 00` read with `value`.
    fn fake_controller(ip: Ipv4Addr, value: i64) -> io::Result<SocketAddr> {
        let socket = UdpSocket::bind(SocketAddr::from((ip, 0)))?;
        socket.set_read_timeout(Some(Duration::from_millis(200)))?;
        let addr = socket.local_addr()?;
        thread::spawn(move || {
            let swizzle = Swizzle::new(MAGIC_644X);
            let mut buf = [0u8; 2048];
            let mut idle = 0;
            loop {
                match socket.recv_from(&mut buf) {
                    Ok((n, from)) => {
                        idle = 0;
                        let payload = swizzle.decode(&buf[2..n]);
                        // A real controller acknowledges first, then answers a parameter read.
                        let _ = socket.send_to(&swizzle.encode(&[ACK]), from);
                        if payload.starts_with(&[0xDA, 0x00]) && payload.len() >= 4 {
                            let mut reply = vec![0xDA, 0x01, payload[2], payload[3]];
                            reply.extend_from_slice(&encode35(value));
                            let _ = socket.send_to(&swizzle.encode(&reply), from);
                        }
                    }
                    Err(_) => {
                        idle += 1;
                        if idle > 10 {
                            break;
                        }
                    }
                }
            }
        });
        Ok(addr)
    }

    fn attach(hub: &Arc<Hub>, peer: SocketAddr) -> UdpLink {
        let SocketAddr::V4(v4) = peer else { panic!("tests use IPv4") };
        let inbox = hub.register(*v4.ip()).expect("machine address is free");
        UdpLink {
            kind: LinkKind::Hub { hub: Arc::clone(hub), inbox },
            swizzle: Swizzle::new(MAGIC_644X),
            peer,
            ack_timeout: Duration::from_millis(750),
            retries: 2,
        }
    }

    #[test]
    fn shared_socket_keeps_machines_apart() {
        let hub = Hub::bind(0).expect("hub on an ephemeral port");
        let first = fake_controller(Ipv4Addr::LOCALHOST, 0x111).expect("first controller");
        let second = match fake_controller(Ipv4Addr::new(127, 0, 0, 2), 0x222) {
            Ok(addr) => addr,
            // macOS has only 127.0.0.1 until aliases are added.
            Err(_) => {
                eprintln!("skipping: this host has no 127.0.0.2 loopback address");
                return;
            }
        };
        let a = attach(&hub, first);
        let b = attach(&hub, second);

        // Both questions go out on the one socket at the same time; each answer must come back to
        // the link that asked.
        let (a, b) = thread::scope(|scope| {
            let ta = scope.spawn(|| a.read_param(CARD_ID));
            let tb = scope.spawn(|| b.read_param(CARD_ID));
            (ta.join().expect("thread"), tb.join().expect("thread"))
        });
        assert_eq!(a.expect("first machine answered"), 0x111);
        assert_eq!(b.expect("second machine answered"), 0x222);
    }

    #[test]
    fn one_address_cannot_be_two_machines() {
        let hub = Hub::bind(0).expect("hub on an ephemeral port");
        let ip = Ipv4Addr::new(192, 0, 2, 10);
        hub.register(ip).expect("first registration");
        match hub.register(ip).err().expect("second registration must fail") {
            LinkError::Conflict(message) => assert!(message.contains("192.0.2.10"), "{message}"),
            other => panic!("expected a conflict, got {other:?}"),
        }
    }

    #[test]
    fn traffic_from_an_unknown_address_is_dropped() {
        let hub = Hub::bind(0).expect("hub on an ephemeral port");
        let stranger = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("stranger");
        let hub_addr = SocketAddr::from((Ipv4Addr::LOCALHOST, hub.local_port()));
        stranger.send_to(b"not for anyone", hub_addr).expect("send");

        let deadline = Instant::now() + Duration::from_secs(2);
        while hub.dropped_replies() == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(hub.dropped_replies(), 1);
    }

    #[test]
    fn a_link_that_stops_reading_only_loses_its_own_oldest_replies() {
        let inbox = Inbox::new();
        for i in 0..MAX_QUEUED_REPLIES {
            assert!(inbox.push(vec![i as u8]), "queue has room at {i}");
        }
        assert!(!inbox.push(vec![0xFF]), "the queue is full");
        // The oldest was dropped, so the first one left is the second ever pushed.
        assert_eq!(inbox.recv(Duration::ZERO).expect("queued reply")[0], 1);
    }
}
