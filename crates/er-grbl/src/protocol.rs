//! Parsing GRBL's responses.

/// A reported position. X, Y and Z are always present (0 when not reported); `a` is the fourth
/// axis when the controller reports one, for a rotary wired to A.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Position {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub a: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    /// "Idle", "Run", "Hold:0", "Jog", "Alarm", "Door:0", "Home", ...
    pub state: String,
    /// Machine position, if reported.
    pub mpos: Option<Position>,
    /// Work position, if reported.
    pub wpos: Option<Position>,
    /// Work coordinate offset, if reported.
    pub wco: Option<Position>,
    /// FluidNC file job running from SD/flash (`SD:percent,file`), if reported.
    pub sd: Option<(f64, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    Ok,
    Error(u32),
    Alarm(u32),
    Status(Status),
    /// Startup banner, e.g. "Grbl 1.1h ['$' for help]".
    Welcome(String),
    /// Anything else ([MSG:...], settings, feedback).
    Other(String),
}

fn xyz(s: &str) -> Option<Position> {
    let mut it = s.split(',').map(|v| v.trim().parse::<f64>());
    let x = it.next()?.ok()?;
    let y = it.next()?.ok()?;
    let z = it.next().and_then(Result::ok).unwrap_or(0.0);
    let a = it.next().and_then(Result::ok);
    Some(Position { x, y, z, a })
}

pub fn parse_line(line: &str) -> Response {
    let line = line.trim();
    if line == "ok" {
        return Response::Ok;
    }
    if let Some(n) = line.strip_prefix("error:") {
        return Response::Error(n.trim().parse().unwrap_or(0));
    }
    if let Some(n) = line.strip_prefix("ALARM:") {
        return Response::Alarm(n.trim().parse().unwrap_or(0));
    }
    if line.starts_with("Grbl ") || line.starts_with("GrblHAL") {
        return Response::Welcome(line.to_string());
    }
    if let Some(body) = line.strip_prefix('<').and_then(|l| l.strip_suffix('>')) {
        let mut fields = body.split('|');
        let first = fields.next().unwrap_or_default();
        // Some controllers (notably xTool) send a position report with no state word:
        // `<MPos:1.000,2.000,0.000>` instead of `<Idle|MPos:...>`.
        let stateless = first.starts_with("MPos:") || first.starts_with("WPos:");
        let mut status = Status { state: if stateless { String::new() } else { first.to_string() }, mpos: None, wpos: None, wco: None, sd: None };
        for f in std::iter::once(first).filter(|_| stateless).chain(fields) {
            if let Some(v) = f.strip_prefix("MPos:") {
                status.mpos = xyz(v);
            } else if let Some(v) = f.strip_prefix("WPos:") {
                status.wpos = xyz(v);
            } else if let Some(v) = f.strip_prefix("WCO:") {
                status.wco = xyz(v);
            } else if let Some(v) = f.strip_prefix("SD:") {
                if let Some((pct, file)) = v.split_once(',') {
                    if let Ok(pct) = pct.trim().parse::<f64>() {
                        status.sd = Some((pct, file.to_string()));
                    }
                }
            }
        }
        return Response::Status(status);
    }
    Response::Other(line.to_string())
}

/// Human-readable meaning of common GRBL alarm codes.
pub fn alarm_text(code: u32) -> &'static str {
    match code {
        1 => "hard limit triggered; re-home the machine",
        2 => "motion target exceeds the machine travel (soft limit)",
        3 => "reset while moving; position may be lost, re-home",
        4 | 5 => "probe fail",
        6..=9 => "homing failed",
        _ => "alarm",
    }
}

/// What a GRBL 1.1 `error:N` reply means, in plain words.
pub fn error_text(code: u32) -> &'static str {
    match code {
        1 => "a G-code word has a number but no letter",
        2 => "a number is missing or badly written",
        3 => "the controller doesn't know this $ command",
        4 => "a value that must be positive is negative",
        5 => "homing is turned off in the controller's settings ($22)",
        6 => "the step pulse setting is too short",
        7 => "the controller's settings memory couldn't be read; settings were reset to defaults",
        8 => "this $ command only works while the machine is idle",
        9 => "the machine is in an alarm or jogging; unlock or home it first",
        10 => "soft limits need homing to be turned on",
        11 => "the line is too long",
        12 => "the setting would need a faster step rate than the controller supports",
        13 => "the safety door is open",
        14 => "the text is too long to store",
        15 => "the move would go past the machine's travel",
        16 => "the jog command isn't valid",
        17 => "laser mode needs the PWM output enabled",
        20 => "the controller doesn't support this G-code command",
        21 => "two commands of the same kind are on one line",
        22 => "no feed rate (speed) has been set",
        23 => "the command needs a whole number",
        24 => "two commands on one line both need the axis values",
        25 => "a G-code word is repeated on the line",
        26 => "the command needs X, Y or Z values but has none",
        27 => "the line number is out of range",
        28 => "the command is missing a P or L value",
        29 => "that work coordinate system isn't supported",
        30 => "G53 needs G0 or G1 to be active",
        31 => "there are axis values with no move to use them",
        32 => "the arc has no end point in the chosen plane",
        33 => "the move's target isn't valid",
        34 => "the arc's radius doesn't fit its end points",
        35 => "the arc is missing its centre offset",
        36 => "the line has words no command uses",
        37 => "the tool length offset can only apply to its own axis",
        38 => "the tool number is too high",
        _ => "the controller reported an error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_parses_xyz_and_fourth_axis() {
        let Response::Status(s) = parse_line("<Run|MPos:1.5,2.5,3.5,4.5|WCO:0,0,0,0>") else { panic!() };
        assert_eq!(s.mpos, Some(Position { x: 1.5, y: 2.5, z: 3.5, a: Some(4.5) }));
        assert_eq!(s.wco, Some(Position { x: 0.0, y: 0.0, z: 0.0, a: Some(0.0) }));
        let Response::Status(s) = parse_line("<Idle|WPos:10,20,30>") else { panic!() };
        assert_eq!(s.wpos, Some(Position { x: 10.0, y: 20.0, z: 30.0, a: None }));
    }

    #[test]
    fn stateless_position_reports_parse() {
        let Response::Status(s) = parse_line("<MPos:1.000,2.000,0.000,0.000>") else { panic!() };
        assert_eq!(s.state, "");
        assert_eq!(s.mpos, Some(Position { x: 1.0, y: 2.0, z: 0.0, a: Some(0.0) }));
        let Response::Status(s) = parse_line("<WPos:10,20,30>") else { panic!() };
        assert_eq!(s.state, "");
        assert_eq!(s.wpos, Some(Position { x: 10.0, y: 20.0, z: 30.0, a: None }));
        let Response::Status(s) = parse_line("<Run|MPos:0,0,0|SD:42.5,/job.gcode>") else { panic!() };
        assert_eq!(s.sd, Some((42.5, "/job.gcode".into())));
    }
}
