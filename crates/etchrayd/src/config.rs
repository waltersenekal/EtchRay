//! EtchRay Farm server configuration (`config.toml` in the data folder).
//!
//! The file is created on first start with no machines: add them in the console, or write
//! `[[machines]]` entries. The commented example below also matches the Python simulators in
//! `simulator/` when their ports and addresses are used.

use er_grbl::{CustomGcode, Dialect};
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

/// The configuration file written when none exists. Kept as text so a first start is legible.
pub const DEFAULT_CONFIG: &str = r#"# EtchRay Farm server configuration.
# Generated on first start. The farm starts with no machines: add them on the Machines page in
# the console, or add [[machines]] entries below and restart.
#
# A Ruida machine looks like this:
#
# [[machines]]
# id = "ruida"                  # URL-safe and stable; derived from the name when omitted
# name = "Ruida (Ethernet)"
# driver = "ruida"              # grbl | ruida
# ip = "192.168.1.51"
# ruida_usb = false             # true: use serial_port instead of the Ethernet address
# ruida_model = "rdc644x"       # rdc644x | rdc634xg | rdl9635
# bed = [600.0, 400.0]          # mm
# max_queue = 50
# start_authority = "any"       # any | local | button
# auto_connect = true
# origin = "TopRight"           # TopLeft | TopRight | BottomLeft | BottomRight
# rapid_speed = 150.0           # mm/s, for time estimates
#
# For a GRBL machine use driver = "grbl", serial_port = "/dev/serial/by-id/…" and baud = 115200.
# Optional GRBL fields: grbl_dialect = "Grbl" (Grbl | GrblM3 | Smoothieware | Marlin | Custom),
# grbl_s_max = 0 (0 = the dialect's default), start_gcode, end_gcode, air_m7 and dtr.
#
# Queues, job history and plans are kept in etchray.db in this folder across restarts.

[server]
bind = "0.0.0.0:8788"
# Set to true when served over HTTPS so the session cookie is marked Secure.
secure_cookies = false

[auth]
# How long a browser login lasts.
cookie_hours = 12

[mcp]
# Let authenticated clients use the Model Context Protocol endpoint at /mcp.
enabled = true
# Machine-control tools stay hidden and refused until an admin agrees to the risk.
# The admin can tick this and toggle tools in the console's Settings page.
allow_machine = false
# Tool names to hide and refuse (empty = all tools in the allowed categories).
disabled_tools = []

[tls]
# Caddy's front doors; at least one stays on. The ports are arbitrary.
http = true
https = false
http_port = 80
https_port = 443
hostname = ""
"#;


#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub server: ServerConfig,
    pub auth: AuthConfig,
    pub mcp: McpConfig,
    pub tls: TlsConfig,
    pub machines: Vec<MachineConfig>,
}

/// Model Context Protocol settings for the farm daemon.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct McpConfig {
    pub enabled: bool,
    /// The admin agreed to "Work directly with your machines": machine and job-control tools
    /// become available to MCP clients.
    pub allow_machine: bool,
    /// Tools the admin turned off, by tool name.
    pub disabled_tools: Vec<String>,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self { enabled: true, allow_machine: false, disabled_tools: Vec::new() }
    }
}

/// What Caddy exposes. The daemon always listens on its own port; these are the public front
/// doors, and at least one of them stays on.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct TlsConfig {
    pub http: bool,
    pub https: bool,
    /// Caddy's listening ports. Any free port works; 80/443 are only the defaults.
    pub http_port: u16,
    pub https_port: u16,
    /// Optional DNS name for the certificate and the links shown in the console.
    pub hostname: String,
}

impl Default for TlsConfig {
    fn default() -> Self {
        Self { http: true, https: false, http_port: 80, https_port: 443, hostname: String::new() }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct ServerConfig {
    pub bind: String,
    /// Shown in the UI and in notification links, e.g. `https://laser.example.lan`.
    pub public_url: Option<String>,
    pub secure_cookies: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self { bind: "0.0.0.0:8788".into(), public_url: None, secure_cookies: false }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct AuthConfig {
    pub cookie_hours: u64,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self { cookie_hours: 12 }
    }
}

/// One machine in the farm.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct MachineConfig {
    pub id: String,
    pub name: String,
    pub driver: DriverKind,
    /// Work area in mm, `[width, height]`.
    pub bed: [f64; 2],
    /// Jobs allowed waiting behind the current one.
    pub max_queue: usize,
    pub start_authority: StartAuthority,
    pub auto_connect: bool,
    /// GRBL: the serial port (a USB device, `/dev/pts/N` or a stable symlink).
    pub serial_port: String,
    pub baud: u32,
    /// GRBL: raise DTR when opening the port (resets most Arduino boards).
    pub dtr: bool,
    /// GRBL: the G-code flavour (Grbl, GrblM3, Smoothieware, Marlin or Custom).
    #[serde(default)]
    pub grbl_dialect: Dialect,
    /// GRBL: the S value that means full power; 0 uses the dialect's default.
    #[serde(default)]
    pub grbl_s_max: f64,
    /// GRBL: commands for the Custom dialect.
    #[serde(default)]
    pub grbl_custom: CustomGcode,
    /// G-code lines sent before and after every job.
    #[serde(default)]
    pub start_gcode: String,
    #[serde(default)]
    pub end_gcode: String,
    /// G-code: air assist with M7 (mist) instead of M8 (flood).
    #[serde(default)]
    pub air_m7: bool,
    /// Ruida over Ethernet: the controller's IPv4 address.
    pub ip: String,
    /// Ruida model: rdc644x, rdc634xg or rdl9635.
    pub ruida_model: String,
    /// Ruida: connect over USB (its serial port) instead of Ethernet.
    #[serde(default)]
    pub ruida_usb: bool,
    /// Galvo: the laser source type; changes how power and frequency are sent.
    #[serde(default = "default_galvo_source")]
    pub galvo_source: String,
    /// Galvo: the marking field width in mm.
    #[serde(default = "default_galvo_lens")]
    pub galvo_lens: f64,
    #[serde(default)]
    pub galvo_flip_x: bool,
    #[serde(default = "default_true")]
    pub galvo_flip_y: bool,
    #[serde(default = "default_true")]
    pub galvo_swap_xy: bool,
    /// Moshiboard: mirror the X axis.
    #[serde(default)]
    pub moshi_flip_x: bool,
    /// Moshiboard: mirror the Y axis.
    #[serde(default)]
    pub moshi_flip_y: bool,
    /// Moshiboard: swap the X and Y axes.
    #[serde(default)]
    pub moshi_swap_xy: bool,
    /// NewlyDraw / Newly controller settings.
    #[serde(default)]
    pub newly: er_newly::Settings,
    /// K40: board is the M3 Nano (for M3 speed codes and hardware PWM).
    #[serde(default)]
    pub k40_m3: bool,
    /// K40 M3: send hardware-PWM AT commands before each layer.
    #[serde(default)]
    pub k40_pwm: bool,
    /// K40 M3: PWM maximum laser power percentage.
    #[serde(default = "default_k40_power_scale")]
    pub k40_power_scale: f64,
    /// LaserPecker 2: use the Versatile Electric Roller.
    #[serde(default)]
    pub lp2_roller: bool,
    /// Corner of the bed where machine (0, 0) is, as seen from the front.
    #[serde(default)]
    pub origin: er_job::OriginCorner,
    /// Travel speed in mm/s, used for time estimates.
    #[serde(default = "default_rapid_speed")]
    pub rapid_speed: f64,
}

fn default_rapid_speed() -> f64 {
    100.0
}

fn default_k40_power_scale() -> f64 {
    30.0
}

fn default_galvo_source() -> String {
    "fiber".into()
}

fn default_galvo_lens() -> f64 {
    110.0
}

fn default_true() -> bool {
    true
}

impl Default for MachineConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            driver: DriverKind::Grbl,
            bed: [400.0, 300.0],
            max_queue: 50,
            start_authority: StartAuthority::Any,
            auto_connect: true,
            serial_port: String::new(),
            baud: 115_200,
            dtr: false,
            grbl_dialect: Dialect::default(),
            grbl_s_max: 0.0,
            grbl_custom: CustomGcode::default(),
            start_gcode: String::new(),
            end_gcode: String::new(),
            air_m7: false,
            ip: "127.0.0.1".into(),
            ruida_model: "rdc644x".into(),
            ruida_usb: false,
            galvo_source: default_galvo_source(),
            galvo_lens: default_galvo_lens(),
            galvo_flip_x: false,
            galvo_flip_y: true,
            galvo_swap_xy: true,
            moshi_flip_x: false,
            moshi_flip_y: false,
            moshi_swap_xy: false,
            newly: er_newly::Settings::default(),
            k40_m3: false,
            k40_pwm: false,
            k40_power_scale: default_k40_power_scale(),
            lp2_roller: false,
            origin: er_job::OriginCorner::default(),
            rapid_speed: default_rapid_speed(),
        }
    }
}

impl MachineConfig {
    /// Stable URL-safe identifier, derived from the name when the config omits one.
    pub fn resolved_id(&self) -> String {
        if !self.id.is_empty() {
            return self.id.clone();
        }
        slug(&self.name)
    }

    /// What the machine connects through, for the UI and log lines.
    pub fn connection(&self) -> String {
        match self.driver {
            DriverKind::Grbl | DriverKind::Lp2 => self.serial_port.clone(),
            DriverKind::Ruida if self.ruida_usb => self.serial_port.clone(),
            DriverKind::Ruida => self.ip.clone(),
            DriverKind::Galvo | DriverKind::K40 | DriverKind::Moshi | DriverKind::Newly => "USB".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum DriverKind {
    #[default]
    #[serde(rename = "grbl")]
    Grbl,
    #[serde(rename = "ruida")]
    Ruida,
    #[serde(rename = "galvo")]
    Galvo,
    #[serde(rename = "k40")]
    K40,
    #[serde(rename = "moshi")]
    Moshi,
    #[serde(rename = "newly")]
    Newly,
    #[serde(rename = "lp2")]
    Lp2,
}

impl DriverKind {
    pub fn label(self) -> &'static str {
        match self {
            DriverKind::Grbl => "grbl",
            DriverKind::Ruida => "ruida",
            DriverKind::Galvo => "galvo",
            DriverKind::K40 => "k40",
            DriverKind::Moshi => "moshi",
            DriverKind::Newly => "newly",
            DriverKind::Lp2 => "lp2",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            DriverKind::Grbl => "GRBL (serial)",
            DriverKind::Ruida => "Ruida (Ethernet)",
            DriverKind::Galvo => "Galvo (BJJCZ, USB)",
            DriverKind::K40 => "K40 / Lihuiyu M2/M3 Nano (USB)",
            DriverKind::Moshi => "Moshiboard MS10105 (USB)",
            DriverKind::Newly => "NewlyDraw / Newly (USB)",
            DriverKind::Lp2 => "LaserPecker 2 (USB)",
        }
    }

    /// The Ruida protocol doesn't report the end of a job; the console falls back to the estimate.
    pub fn end_reported(self) -> bool {
        match self {
            DriverKind::Grbl | DriverKind::Galvo | DriverKind::K40 | DriverKind::Moshi | DriverKind::Newly | DriverKind::Lp2 => true,
            DriverKind::Ruida => false,
        }
    }
}

/// Who may press Start. `Local` is for a kiosk bound to the machine; `Button` for a hardware
/// button at the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StartAuthority {
    Any,
    Local,
    Button,
}

impl StartAuthority {
    pub fn label(self) -> &'static str {
        match self {
            StartAuthority::Any => "any",
            StartAuthority::Local => "local",
            StartAuthority::Button => "button",
        }
    }
}

/// Loads `config.toml` from `data`, writing the default configuration first if there is none.
pub fn load_or_create(data: &Path) -> Result<(Config, PathBuf), String> {
    let path = data.join("config.toml");
    if !path.exists() {
        std::fs::create_dir_all(data).map_err(|e| format!("cannot create {}: {e}", data.display()))?;
        write_private(&path, DEFAULT_CONFIG).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut config: Config = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    validate(&mut config)?;
    Ok((config, path))
}

fn validate(config: &mut Config) -> Result<(), String> {
    // No machines is a valid start: the console adds them.
    let mut seen = std::collections::HashSet::new();
    // One reply socket per process sorts Ruida traffic by the controller's address, so two
    // machines on the same address would be indistinguishable. Refuse that here, at startup,
    // instead of letting each connection retry a conflict forever.
    let mut addresses: Vec<(Ipv4Addr, String)> = Vec::new();
    let mut serial_ports: Vec<(String, String)> = Vec::new();
    for machine in &mut config.machines {
        validate_machine(machine)?;
        if !seen.insert(machine.id.clone()) {
            return Err(format!("duplicate machine id {:?}", machine.id));
        }
        if machine.driver == DriverKind::Ruida && !machine.ruida_usb {
            let ip: Ipv4Addr = machine.ip.parse().expect("checked by validate_machine");
            if let Some((_, other)) = addresses.iter().find(|(taken, _)| *taken == ip) {
                return Err(format!("Ruida machines {other:?} and {:?} both use {ip}; each controller needs its own address", machine.id));
            }
            addresses.push((ip, machine.id.clone()));
        }
        if let Some(port) = serial_port_of(machine) {
            if let Some((_, other)) = serial_ports.iter().find(|(taken, _)| taken == port) {
                return Err(format!(
                    "machines {other:?} and {:?} both use serial port {port:?}; a port can only belong to one machine",
                    machine.id
                ));
            }
            serial_ports.push((port.to_string(), machine.id.clone()));
        }
    }
    if config.server.bind.trim().is_empty() {
        config.server.bind = "0.0.0.0:8788".into();
    }
    if !config.tls.http && !config.tls.https {
        return Err("at least one of [tls] http and https must be enabled".into());
    }
    if config.tls.http_port == 0 || config.tls.https_port == 0 {
        return Err("[tls] ports must be between 1 and 65535".into());
    }
    if config.tls.http && config.tls.https && config.tls.http_port == config.tls.https_port {
        return Err("HTTP and HTTPS cannot listen on the same port".into());
    }
    config.tls.hostname = config.tls.hostname.trim().to_string();
    Ok(())
}

/// Checks and normalizes one machine, whether it came from the file or from the admin API.
/// The serial port a machine opens, if it is a serial machine.
pub fn serial_port_of(machine: &MachineConfig) -> Option<&str> {
    let serial = match machine.driver {
        DriverKind::Grbl | DriverKind::Lp2 => true,
        DriverKind::Ruida => machine.ruida_usb,
        DriverKind::Galvo | DriverKind::K40 | DriverKind::Moshi | DriverKind::Newly => false,
    };
    let port = machine.serial_port.trim();
    (serial && !port.is_empty()).then_some(port)
}

pub fn validate_machine(machine: &mut MachineConfig) -> Result<(), String> {
    if machine.name.trim().is_empty() {
        machine.name = machine.resolved_id();
    }
    machine.id = machine.resolved_id();
    if machine.name.is_empty() {
        return Err("a machine has neither an id nor a name".into());
    }
    if !machine.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(format!("machine id {:?} may only contain letters, digits, '-' and '_'", machine.id));
    }
    if machine.bed[0] <= 0.0 || machine.bed[1] <= 0.0 {
        return Err(format!("machine {:?} has an invalid bed size", machine.id));
    }
    if machine.max_queue == 0 {
        machine.max_queue = 50;
    }
    if !machine.rapid_speed.is_finite() || machine.rapid_speed <= 0.0 {
        return Err(format!("machine {:?} has an invalid rapid_speed", machine.id));
    }
    match machine.driver {
        DriverKind::Grbl => {
            if machine.serial_port.trim().is_empty() {
                return Err(format!("GRBL machine {:?} needs a serial_port", machine.id));
            }
            if machine.baud == 0 {
                machine.baud = 115_200;
            }
        }
        DriverKind::Galvo => {
            if !machine.galvo_lens.is_finite() || machine.galvo_lens <= 0.0 {
                return Err(format!("Galvo machine {:?} needs a marking field size", machine.id));
            }
            let source = machine.galvo_source.trim().to_ascii_lowercase();
            if !matches!(source.as_str(), "fiber" | "co2" | "uv") {
                return Err(format!("Galvo machine {:?} has an unknown source {:?} (use fiber, co2 or uv)", machine.id, machine.galvo_source));
            }
            machine.galvo_source = source;
        }
        DriverKind::K40 => {
            // K40 uses its USB CH341 board; the bed size is validated above.
            machine.origin = er_job::OriginCorner::TopLeft;
            if machine.k40_pwm && !machine.k40_m3 {
                return Err(format!("K40 machine {:?} enables hardware PWM without the M3 Nano board", machine.id));
            }
            if !(machine.k40_power_scale.is_finite() && (0.0..=100.0).contains(&machine.k40_power_scale)) {
                return Err(format!("K40 machine {:?} has an invalid PWM power scale (use 0..100 %)", machine.id));
            }
        }
        DriverKind::Moshi => {
            // Moshiboard also uses a CH341 USB board with a top-left origin.
            machine.origin = er_job::OriginCorner::TopLeft;
        }
        DriverKind::Newly => {
            machine.origin = er_job::OriginCorner::TopLeft;
            machine.newly.validate().map_err(|e| format!("Newly machine {:?}: {e}", machine.id))?;
        }
        DriverKind::Lp2 => {
            if machine.serial_port.trim().is_empty() {
                return Err(format!("LaserPecker 2 machine {:?} needs a serial_port", machine.id));
            }
        }
        DriverKind::Ruida => {
            if machine.ruida_usb {
                if machine.serial_port.trim().is_empty() {
                    return Err(format!("USB Ruida machine {:?} needs a serial_port", machine.id));
                }
            } else {
                let ip: Ipv4Addr = machine.ip.parse().map_err(|_| format!("Ruida machine {:?} has an invalid ip address {:?}", machine.id, machine.ip))?;
                if ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
                    return Err(format!("Ruida machine {:?} needs the controller's own unicast address, not {ip}", machine.id));
                }
            }
            let model = machine.ruida_model.trim().to_ascii_lowercase();
            if !matches!(model.as_str(), "rdc644x" | "rdc634xg" | "rdl9635") {
                return Err(format!("Ruida machine {:?} has an unknown model {:?} (use rdc644x, rdc634xg or rdl9635)", machine.id, machine.ruida_model));
            }
            machine.ruida_model = model;
        }
    }
    Ok(())
}

/// The loaded configuration plus the file it came from, so the admin API can write it back.
pub struct ConfigStore {
    path: PathBuf,
    config: std::sync::Mutex<Config>,
}

impl ConfigStore {
    pub fn new(path: PathBuf, config: Config) -> Self {
        Self { path, config: std::sync::Mutex::new(config) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn tls(&self) -> TlsConfig {
        self.lock().tls.clone()
    }

    pub fn mcp(&self) -> McpConfig {
        self.lock().mcp.clone()
    }

    /// Replaces the MCP settings and writes the file atomically.
    pub fn save_mcp(&self, mcp: &McpConfig) -> Result<(), String> {
        let mut guard = self.lock();
        let mut next = guard.clone();
        next.mcp = mcp.clone();
        write_config(&self.path, &next)?;
        *guard = next;
        Ok(())
    }

    /// Changes what Caddy exposes and writes the file atomically.
    pub fn save_tls(&self, tls: &TlsConfig) -> Result<(), String> {
        let mut guard = self.lock();
        let mut next = guard.clone();
        next.tls = tls.clone();
        write_config(&self.path, &next)?;
        *guard = next;
        Ok(())
    }

    /// Replaces the machine list and writes the file atomically. Comments in a hand-edited file
    /// are not preserved; the values are.
    pub fn save_machines(&self, machines: &[MachineConfig]) -> Result<(), String> {
        let mut guard = self.lock();
        let mut next = guard.clone();
        next.machines = machines.to_vec();
        write_config(&self.path, &next)?;
        *guard = next;
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Config> {
        self.config.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn write_config(path: &Path, config: &Config) -> Result<(), String> {
    let text = toml::to_string_pretty(config).map_err(|e| format!("cannot encode {}: {e}", path.display()))?;
    let tmp = path.with_extension("toml.saving");
    write_private(&tmp, &text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot replace {}: {e}", path.display())
    })
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// Writes a file readable only by the current user, where the platform supports it.
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options.open(path)?.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The machine checks need machines; the generated file no longer carries any.
    fn sample() -> Config {
        let machines = r#"
[[machines]]
id = "grbl"
name = "GRBL (serial)"
driver = "grbl"
serial_port = "/tmp/etchray-grbl"
baud = 115200
bed = [381.0, 305.0]

[[machines]]
id = "ruida"
name = "Ruida (Ethernet)"
driver = "ruida"
ip = "127.0.0.1"
bed = [600.0, 400.0]
"#;
        toml::from_str(&format!("{DEFAULT_CONFIG}\n{machines}")).expect("test config parses")
    }

    #[test]
    fn the_front_door_cannot_be_closed_completely() {
        let mut config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        config.tls.http = false;
        config.tls.https = false;
        assert!(validate(&mut config).is_err());
        config.tls.https = true;
        assert!(validate(&mut config).is_ok());
    }

    #[test]
    fn tls_ports_are_checked() {
        let mut config: Config = toml::from_str(DEFAULT_CONFIG).unwrap();
        config.tls.http = true;
        config.tls.https = true;
        config.tls.http_port = 8080;
        config.tls.https_port = 8443;
        validate(&mut config).unwrap();
        config.tls.https_port = 8080;
        assert!(validate(&mut config).is_err(), "the two schemes need different ports");
        config.tls.https_port = 0;
        assert!(validate(&mut config).is_err());
    }

    #[test]
    fn a_new_server_starts_with_no_machines() {
        let mut config: Config = toml::from_str(DEFAULT_CONFIG).expect("default config parses");
        validate(&mut config).expect("an empty farm is valid");
        assert!(config.machines.is_empty(), "no demo devices on a fresh farm");
        assert!(config.tls.http && !config.tls.https);
        assert_eq!(config.tls.http_port, 80);
        assert_eq!(config.tls.https_port, 443);
    }

    #[test]
    fn machine_settings_survive_a_config_round_trip() {
        let mut config = sample();
        config.machines[0].grbl_dialect = Dialect::Marlin;
        config.machines[0].grbl_s_max = 255.0;
        config.machines[0].start_gcode = "G21\nG90".into();
        config.machines[0].end_gcode = "M5".into();
        config.machines[0].air_m7 = true;
        config.machines[0].grbl_custom.start = "G21".into();
        let text = toml::to_string_pretty(&config).expect("serializes");
        let back: Config = toml::from_str(&text).expect("reparses");
        assert_eq!(back.machines, config.machines);
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let mut config = sample();
        config.machines[1].id = "grbl".into();
        assert!(validate(&mut config).is_err());
    }

    #[test]
    fn ids_are_slugified() {
        let mut config = sample();
        config.machines[0].id = String::new();
        config.machines[0].name = "Big Laser 1".into();
        validate(&mut config).unwrap();
        assert_eq!(config.machines[0].id, "big-laser-1");
    }

    #[test]
    fn grbl_needs_a_port_and_ruida_a_valid_ip() {
        let mut config = sample();
        config.machines[0].serial_port = String::new();
        assert!(validate(&mut config).is_err());

        let mut config = sample();
        config.machines[1].ip = "not-an-ip".into();
        assert!(validate(&mut config).is_err());
    }

    #[test]
    fn a_serial_port_cannot_belong_to_two_machines() {
        let mut config = sample();
        let mut second = config.machines[0].clone();
        second.id = "grbl2".into();
        second.name = "GRBL 2".into();
        config.machines.push(second);
        let error = validate(&mut config).expect_err("two machines on one port");
        assert!(error.contains("serial port"), "{error}");
    }

    #[test]
    fn usb_ruida_needs_a_port_but_not_an_address() {
        let mut config = sample();
        config.machines[1].ruida_usb = true;
        config.machines[1].serial_port = "/dev/ttyUSB0".into();
        config.machines[1].ip = String::new();
        validate(&mut config).expect("USB Ruida ignores the IP");

        config.machines[1].serial_port = String::new();
        let error = validate(&mut config).expect_err("USB Ruida needs a port");
        assert!(error.contains("serial_port"), "{error}");

        let mut config = sample();
        let mut second = config.machines[1].clone();
        second.id = "ruida2".into();
        second.name = "Ruida USB 2".into();
        second.ruida_usb = true;
        second.serial_port = "/dev/ttyUSB1".into();
        config.machines[1].ruida_usb = true;
        config.machines[1].serial_port = "/dev/ttyUSB0".into();
        config.machines.push(second);
        validate(&mut config).expect("USB controllers do not share the IP field");
    }

    #[test]
    fn k40_pwm_needs_the_m3_board_and_valid_scale() {
        let mut machine = MachineConfig { id: "k40".into(), name: "K40".into(), driver: DriverKind::K40, k40_pwm: true, ..MachineConfig::default() };
        let err = validate_machine(&mut machine).expect_err("M2 has no hardware PWM");
        assert!(err.contains("M3"), "{err}");
        machine.k40_m3 = true;
        validate_machine(&mut machine).unwrap();
        machine.k40_power_scale = 101.0;
        assert!(validate_machine(&mut machine).is_err());
    }

    #[test]
    fn ruida_machines_need_distinct_unicast_addresses() {
        let mut config = sample();
        let mut second = config.machines[1].clone();
        second.id = "ruida2".into();
        second.name = "Ruida 2".into();
        config.machines.push(second);
        let error = validate(&mut config).expect_err("two machines on one address");
        assert!(error.contains("127.0.0.1"), "{error}");
        assert!(error.contains("ruida2"), "{error}");

        for bad in ["0.0.0.0", "255.255.255.255", "224.0.0.1"] {
            let mut config = sample();
            config.machines[1].ip = bad.into();
            assert!(validate(&mut config).is_err(), "{bad} must be refused");
        }
    }
}
