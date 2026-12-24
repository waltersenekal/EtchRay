//! Reading a desktop device file (`.erdev`, or an older `.bcdev`) into farm machines.
//!
//! The desktop knows which controller and work area a machine has; the farm additionally needs
//! connection settings that only make sense on the server (a serial path, an IP address). This
//! module maps what it can, and says exactly what is still missing so the console can ask for it
//! one machine at a time.

use crate::config::{DriverKind, MachineConfig};
use er_grbl::{CustomGcode, Dialect};
use er_job::OriginCorner;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct ImportDevice {
    pub name: String,
    pub supported: bool,
    /// Why the farm cannot run this machine, when it cannot.
    pub reason: Option<String>,
    /// `MachineConfig` fields the file could not supply: `serial_port`, `ip`.
    pub needs: Vec<String>,
    pub notes: Vec<String>,
    pub draft: MachineConfig,
}

#[derive(Deserialize)]
struct DeviceFile {
    #[serde(default)]
    devices: Vec<DeviceEntry>,
}

#[derive(Deserialize)]
struct DeviceEntry {
    #[serde(default)]
    name: String,
    #[serde(default)]
    settings: DeviceSettings,
}

/// The subset of the desktop's `LaserSettings` the farm understands. Unknown fields are ignored,
/// and every field is optional because the desktop omits values that are still at their defaults.
#[derive(Deserialize, Default)]
struct DeviceSettings {
    #[serde(default)]
    controller: String,
    #[serde(default)]
    ip: String,
    #[serde(default)]
    serial_port: String,
    #[serde(default)]
    baud: u32,
    #[serde(default)]
    dtr: bool,
    #[serde(default)]
    ruida_usb: bool,
    #[serde(default)]
    dialect: Option<Dialect>,
    #[serde(default)]
    s_max: Option<f64>,
    #[serde(default)]
    custom_gcode: Option<CustomGcode>,
    #[serde(default)]
    start_gcode: String,
    #[serde(default)]
    end_gcode: String,
    #[serde(default)]
    air_m7: bool,
    #[serde(default)]
    bed: Option<[f64; 2]>,
    #[serde(default)]
    origin: Option<OriginCorner>,
    #[serde(default)]
    rapid_speed: Option<f64>,
    #[serde(default)]
    ruida_model: Option<String>,
    #[serde(default)]
    galvo: Option<GalvoIn>,
    #[serde(default)]
    moshi: Option<MoshiIn>,
    #[serde(default)]
    newly: Option<er_newly::Settings>,
    #[serde(default)]
    k40_m3: bool,
    #[serde(default)]
    k40_pwm: bool,
    #[serde(default)]
    k40_power_scale: Option<f64>,
    #[serde(default)]
    lp2: Option<Lp2In>,
}

#[derive(Deserialize, Default)]
struct MoshiIn {
    #[serde(default)]
    flip_x: bool,
    #[serde(default)]
    flip_y: bool,
    #[serde(default)]
    swap_xy: bool,
}

#[derive(Deserialize, Default)]
struct GalvoIn {
    #[serde(default)]
    source: String,
    #[serde(default)]
    lens_size: f64,
    #[serde(default)]
    flip_x: bool,
    #[serde(default)]
    flip_y: bool,
    #[serde(default)]
    swap_xy: bool,
}

#[derive(Deserialize, Default)]
struct Lp2In {
    #[serde(default)]
    mode: String,
}

/// Parses a device file. `existing` is used only to keep the generated ids unique.
pub fn parse(text: &str, existing: &[MachineConfig]) -> Result<Vec<ImportDevice>, String> {
    let file: DeviceFile = serde_json::from_str(text).map_err(|e| format!("not a device file: {e}"))?;
    if file.devices.is_empty() {
        return Err("the file has no machines".into());
    }

    let mut taken: Vec<String> = existing.iter().map(|m| m.id.clone()).collect();
    let mut out = Vec::new();
    for (index, entry) in file.devices.into_iter().enumerate() {
        let name = if entry.name.trim().is_empty() { format!("Machine {}", index + 1) } else { entry.name.trim().to_string() };
        let settings = entry.settings;
        let mut notes = Vec::new();

        let (driver, supported, reason) = match settings.controller.as_str() {
            "Ruida" => (DriverKind::Ruida, true, None),
            "Grbl" => (DriverKind::Grbl, true, None),
            "Galvo" => (DriverKind::Galvo, true, None),
            "K40" => (DriverKind::K40, true, None),
            "Moshi" => (DriverKind::Moshi, true, None),
            "Newly" => (DriverKind::Newly, true, None),
            "Lp2" => (DriverKind::Lp2, true, None),
            other => (DriverKind::Grbl, false, Some(format!("the farm has no {} driver yet", if other.is_empty() { "unknown" } else { other }))),
        };

        let fallback_bed = if driver == DriverKind::Newly { [310.0, 220.0] } else { [600.0, 400.0] };
        let mut bed = settings.bed.unwrap_or(fallback_bed);
        if !(bed[0] > 0.0 && bed[1] > 0.0) {
            bed = fallback_bed;
            notes.push(format!("the file has no work area; {}×{} mm was assumed", fallback_bed[0], fallback_bed[1]));
        }
        let origin = settings.origin.unwrap_or(match driver {
            DriverKind::Ruida => OriginCorner::TopRight,
            DriverKind::Grbl => OriginCorner::BottomLeft,
            DriverKind::Galvo | DriverKind::K40 | DriverKind::Moshi | DriverKind::Newly | DriverKind::Lp2 => OriginCorner::TopLeft,
        });
        let rapid_speed = settings.rapid_speed.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(100.0);

        let mut draft = MachineConfig {
            name: name.clone(),
            driver,
            bed,
            origin,
            rapid_speed,
            auto_connect: true,
            ..MachineConfig::default()
        };
        draft.id = draft.resolved_id();
        let base = draft.id.clone();
        let mut suffix = 2;
        while taken.contains(&draft.id) {
            draft.id = format!("{base}-{suffix}");
            suffix += 1;
        }
        taken.push(draft.id.clone());

        let mut needs = Vec::new();
        if supported {
            match driver {
                DriverKind::Ruida if settings.ruida_usb => {
                    draft.ruida_usb = true;
                    draft.ruida_model = model(settings.ruida_model.as_deref());
                    draft.serial_port = settings.serial_port.trim().to_string();
                    if draft.serial_port.is_empty() {
                        needs.push("serial_port".to_string());
                        notes.push("the file has no serial port for the USB controller".into());
                    } else if !std::path::Path::new(&draft.serial_port).exists() {
                        needs.push("serial_port".to_string());
                        notes.push(format!("{} is not present on this server", draft.serial_port));
                    }
                }
                DriverKind::Ruida => {
                    draft.ip = settings.ip.trim().to_string();
                    draft.ruida_model = model(settings.ruida_model.as_deref());
                    if draft.ip.is_empty() {
                        needs.push("ip".to_string());
                        notes.push("the file has no Ethernet address for the controller".into());
                    } else if draft.ip.parse::<std::net::Ipv4Addr>().is_err() {
                        needs.push("ip".to_string());
                        notes.push(format!("{:?} is not an IPv4 address", draft.ip));
                    }
                }
                DriverKind::Grbl => {
                    draft.serial_port = settings.serial_port.trim().to_string();
                    draft.baud = if settings.baud > 0 { settings.baud } else { 115_200 };
                    draft.dtr = settings.dtr;
                    if let Some(dialect) = settings.dialect {
                        draft.grbl_dialect = dialect;
                    }
                    if let Some(s_max) = settings.s_max.filter(|value| value.is_finite() && *value > 0.0) {
                        draft.grbl_s_max = s_max;
                    }
                    if let Some(custom) = settings.custom_gcode {
                        draft.grbl_custom = custom;
                    }
                    draft.start_gcode = settings.start_gcode;
                    draft.end_gcode = settings.end_gcode;
                    draft.air_m7 = settings.air_m7;
                    if draft.grbl_dialect == Dialect::Custom {
                        notes.push("custom G-code takes its commands from the imported device file".into());
                    }
                    if draft.serial_port.is_empty() {
                        needs.push("serial_port".to_string());
                        notes.push("the file has no serial port".into());
                    } else if !std::path::Path::new(&draft.serial_port).exists() {
                        needs.push("serial_port".to_string());
                        notes.push(format!("{} is not present on this server", draft.serial_port));
                    }
                }
                DriverKind::Galvo => {
                    let lens = match &settings.galvo {
                        Some(galvo) => {
                            draft.galvo_source = if galvo.source.is_empty() { "fiber".into() } else { galvo.source.to_ascii_lowercase() };
                            draft.galvo_flip_x = galvo.flip_x;
                            draft.galvo_flip_y = galvo.flip_y;
                            draft.galvo_swap_xy = galvo.swap_xy;
                            if galvo.lens_size > 0.0 { galvo.lens_size } else if settings.bed.is_some() { bed[0] } else { 110.0 }
                        }
                        None => if settings.bed.is_some() { bed[0] } else { 110.0 },
                    };
                    draft.galvo_lens = if lens > 0.0 { lens } else { 110.0 };
                    draft.bed = [draft.galvo_lens, draft.galvo_lens];
                }
                DriverKind::K40 => {
                    draft.origin = OriginCorner::TopLeft;
                    draft.k40_m3 = settings.k40_m3;
                    draft.k40_pwm = settings.k40_m3 && settings.k40_pwm;
                    if let Some(scale) = settings.k40_power_scale.filter(|v| v.is_finite() && *v > 0.0 && *v <= 100.0) {
                        draft.k40_power_scale = scale;
                    }
                }
                DriverKind::Moshi => {
                    draft.origin = OriginCorner::TopLeft;
                    if let Some(moshi) = &settings.moshi {
                        draft.moshi_flip_x = moshi.flip_x;
                        draft.moshi_flip_y = moshi.flip_y;
                        draft.moshi_swap_xy = moshi.swap_xy;
                    }
                }
                DriverKind::Newly => {
                    draft.origin = OriginCorner::TopLeft;
                    if let Some(newly) = &settings.newly {
                        draft.newly = newly.clone();
                    }
                }
                DriverKind::Lp2 => {
                    draft.serial_port = settings.serial_port.trim().to_string();
                    draft.lp2_roller = settings.lp2.as_ref().is_some_and(|lp2| !lp2.mode.is_empty() && lp2.mode != "Flat");
                    draft.bed = if draft.lp2_roller { [100.0, 2000.0] } else { [100.0, 100.0] };
                    if draft.serial_port.is_empty() {
                        needs.push("serial_port".to_string());
                        notes.push("the file has no serial port".into());
                    } else if !std::path::Path::new(&draft.serial_port).exists() {
                        needs.push("serial_port".to_string());
                        notes.push(format!("{} is not present on this server", draft.serial_port));
                    }
                }
            }
        }

        out.push(ImportDevice { name, supported, reason, needs, notes, draft });
    }
    Ok(out)
}

fn model(value: Option<&str>) -> String {
    match value.unwrap_or_default() {
        "Rdc634xg" => "rdc634xg",
        "Rdl9635" => "rdl9635",
        _ => "rdc644x",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grbl_file(port: &str) -> String {
        format!(
            r#"{{"format":"EtchRay device file","version":1,"devices":[
                {{"name":"Blue CO2","settings":{{"controller":"Grbl","serial_port":"{port}","baud":115200,"dtr":true,"dialect":"Marlin","s_max":255.0,"start_gcode":"G21","end_gcode":"M5","air_m7":true,"bed":[400.0,300.0],"origin":"BottomLeft"}}}},
                {{"name":"Ruida One","settings":{{"controller":"Ruida","ip":"192.168.1.51","bed":[600.0,400.0]}}}},
                {{"name":"USP","settings":{{"controller":"Ruida","ruida_usb":true}}}},
                {{"name":"Galvo","settings":{{"controller":"Galvo"}}}},
                {{"name":"LaserPecker","settings":{{"controller":"Lp2","serial_port":"/dev/ttyUSB9","lp2":{{"mode":"Cylinder"}}}}}}
            ]}}"#
        )
    }

    #[test]
    fn devices_are_mapped_and_the_missing_parts_are_named() {
        let file = grbl_file("/dev/definitely-not-here");
        let devices = parse(&file, &[]).expect("parses");
        assert_eq!(devices.len(), 5);

        let grbl = &devices[0];
        assert!(grbl.supported);
        assert_eq!(grbl.draft.driver, DriverKind::Grbl);
        assert_eq!(grbl.draft.id, "blue-co2");
        assert_eq!(grbl.draft.baud, 115_200);
        assert_eq!(grbl.draft.grbl_dialect, Dialect::Marlin);
        assert_eq!(grbl.draft.grbl_s_max, 255.0);
        assert!(grbl.draft.dtr);
        assert_eq!(grbl.draft.start_gcode, "G21");
        assert_eq!(grbl.draft.end_gcode, "M5");
        assert!(grbl.draft.air_m7);
        assert_eq!(grbl.draft.bed, [400.0, 300.0]);
        assert_eq!(grbl.needs, vec!["serial_port".to_string()]);
        assert!(grbl.notes.iter().any(|n| n.contains("not present")));

        let ruida = &devices[1];
        assert!(ruida.supported);
        assert_eq!(ruida.draft.ip, "192.168.1.51");
        assert_eq!(ruida.draft.ruida_model, "rdc644x");
        assert!(ruida.needs.is_empty());
        assert_eq!(ruida.draft.origin, OriginCorner::TopRight);

        assert!(devices[2].supported, "USB Ruida");
        assert!(devices[2].draft.ruida_usb);
        assert_eq!(devices[2].needs, vec!["serial_port".to_string()]);

        assert!(devices[3].supported, "galvo");
        assert_eq!(devices[3].draft.driver, DriverKind::Galvo);
        assert_eq!(devices[3].draft.galvo_lens, 110.0, "a galvo without a field falls back to 110 mm");

        let lp2 = &devices[4];
        assert!(lp2.supported);
        assert_eq!(lp2.draft.driver, DriverKind::Lp2);
        assert!(lp2.draft.lp2_roller);
        assert_eq!(lp2.draft.bed, [100.0, 2000.0]);
        assert_eq!(lp2.needs, vec!["serial_port".to_string()], "the port is not on this server");
    }

    #[test]
    fn a_galvo_device_keeps_its_field_and_source() {
        let file = r#"{"devices":[{"name":"Fiber","settings":{"controller":"Galvo","galvo":{"source":"Fiber","lens_size":200.0,"flip_x":true,"flip_y":false,"swap_xy":false}}}]}"#;
        let device = &parse(file, &[]).expect("parses")[0];
        assert!(device.supported);
        assert_eq!(device.draft.driver, DriverKind::Galvo);
        assert_eq!(device.draft.galvo_lens, 200.0);
        assert_eq!(device.draft.galvo_source, "fiber");
        assert!(device.draft.galvo_flip_x);
        assert!(!device.draft.galvo_flip_y);
        assert!(!device.draft.galvo_swap_xy);
        assert_eq!(device.draft.bed, [200.0, 200.0]);
        assert_eq!(device.draft.origin, OriginCorner::TopLeft);
    }

    #[test]
    fn a_k40_device_keeps_its_bed_and_top_left_origin() {
        let file = r#"{"devices":[{"name":"K40","settings":{"controller":"K40","bed":[300.0,200.0],"origin":"BottomRight"}}]}"#;
        let device = &parse(file, &[]).expect("parses")[0];
        assert!(device.supported);
        assert_eq!(device.draft.driver, DriverKind::K40);
        assert_eq!(device.draft.bed, [300.0, 200.0]);
        assert_eq!(device.draft.origin, OriginCorner::TopLeft);
    }

    #[test]
    fn a_k40_m3_device_keeps_its_pwm_settings() {
        let file = r#"{"devices":[{"name":"M3","settings":{"controller":"K40","bed":[300.0,200.0],"k40_m3":true,"k40_pwm":true,"k40_power_scale":40.0}}]}"#;
        let device = &parse(file, &[]).expect("parses")[0];
        assert!(device.supported);
        assert_eq!(device.draft.driver, DriverKind::K40);
        assert!(device.draft.k40_m3);
        assert!(device.draft.k40_pwm);
        assert_eq!(device.draft.k40_power_scale, 40.0);
    }

    #[test]
    fn a_newly_device_keeps_its_bed_and_settings() {
        let file = r#"{"devices":[{"name":"Newly","settings":{"controller":"Newly","bed":[500.0,300.0],"origin":"BottomRight","newly":{"max_power":35.0,"pwm_enabled":true,"pwm_frequency":20,"flip_x":true}}}]}"#;
        let device = &parse(file, &[]).expect("parses")[0];
        assert!(device.supported);
        assert_eq!(device.draft.driver, DriverKind::Newly);
        assert_eq!(device.draft.bed, [500.0, 300.0]);
        assert_eq!(device.draft.origin, OriginCorner::TopLeft);
        assert_eq!(device.draft.newly.max_power, 35.0);
        assert!(device.draft.newly.pwm_enabled);
        assert_eq!(device.draft.newly.pwm_frequency, 20);
        assert!(device.draft.newly.flip_x);
    }

    #[test]
    fn a_moshi_device_keeps_its_bed_orientation_and_offsets() {
        let file = r#"{"devices":[{"name":"Moshi","settings":{"controller":"Moshi","bed":[330.0,210.0],"origin":"BottomRight","moshi":{"flip_x":true,"flip_y":false,"swap_xy":true}}}]}"#;
        let device = &parse(file, &[]).expect("parses")[0];
        assert!(device.supported);
        assert_eq!(device.draft.driver, DriverKind::Moshi);
        assert_eq!(device.draft.bed, [330.0, 210.0]);
        assert_eq!(device.draft.origin, OriginCorner::TopLeft);
        assert!(device.draft.moshi_flip_x);
        assert!(!device.draft.moshi_flip_y);
        assert!(device.draft.moshi_swap_xy);
    }

    #[test]
    fn ids_do_not_collide_with_the_farm_or_each_other() {
        let existing = vec![MachineConfig { id: "ruida-one".into(), ..MachineConfig::default() }];
        let devices = parse(&grbl_file("/dev/null"), &existing).expect("parses");
        assert_eq!(devices[1].draft.id, "ruida-one-2");

        let twice = parse(&grbl_file("/dev/null"), &[]).expect("parses");
        assert_ne!(twice[0].draft.id, twice[1].draft.id);
    }

    #[test]
    fn a_missing_ip_is_asked_for() {
        let file = r#"{"devices":[{"name":"No address","settings":{"controller":"Ruida"}}]}"#;
        let devices = parse(file, &[]).expect("parses");
        assert_eq!(devices[0].needs, vec!["ip".to_string()]);
        assert!(devices[0].notes.iter().any(|n| n.contains("no Ethernet address")));
    }
}
