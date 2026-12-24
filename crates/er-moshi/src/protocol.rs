//! Moshiboard protocol framing and swizzled program builder.
//!
//! Adapted from MeerK40t `meerk40t/moshi/builder.py` (MIT).

/// First swizzled byte of each command group (MeerK40t `swizzle_table[row][0]`).
const CMD: [u8; 16] = [0x00, 0x08, 0x80, 0x88, 0x02, 0x0a, 0x82, 0x8a, 0x20, 0x28, 0xa0, 0xa8, 0x22, 0x2a, 0xa2, 0xaa];
/// Second swizzled byte of the absolute cut command (`swizzle_table[15][1]`).
const CUT_ABS: u8 = 0xd5;

pub const MOSHI_SET_OFFSET: usize = 0;
pub const MOSHI_TERMINATION: usize = 2;
pub const MOSHI_VECTOR_SPEED: usize = 5;
pub const MOSHI_RASTER_SPEED: usize = 4;
pub const MOSHI_CUT_ABS: usize = 15;
pub const MOSHI_MOVE_ABS: usize = 7;
pub const MOSHI_FREEMOTOR: usize = 1;
pub const MOSHI_ESTOP: usize = 1;
pub const MOSHI_EPILOGUE: usize = 2;
pub const MOSHI_PROLOGUE: usize = 6;
pub const MOSHI_LASER: usize = 7;
pub const MOSHI_READ: usize = 14;

/// Status byte returned on the control endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Processing,
    Error,
    Reset,
    NoReply,
    Unknown(u8),
}

impl Status {
    pub fn from_code(code: u8) -> Status {
        match code {
            0 => Status::NoReply,
            205 => Status::Ok,
            207 => Status::Processing,
            237 => Status::Error,
            239 => Status::Reset,
            other => Status::Unknown(other),
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Status::Ok => 205,
            Status::Processing => 207,
            Status::Error => 237,
            Status::Reset => 239,
            Status::NoReply => 0,
            Status::Unknown(c) => c,
        }
    }
}

pub fn prologue_byte() -> u8 {
    CMD[MOSHI_PROLOGUE]
}
pub fn epilogue_byte() -> u8 {
    CMD[MOSHI_EPILOGUE]
}
pub fn stop_byte() -> u8 {
    CMD[MOSHI_ESTOP]
}
pub fn freemotor_byte() -> u8 {
    CMD[MOSHI_FREEMOTOR]
}
pub fn laser_byte() -> u8 {
    CMD[MOSHI_LASER]
}
pub fn read_byte() -> u8 {
    CMD[MOSHI_READ]
}

/// Builds a Moshi vector program (the bytes stored in a `.mos` file).
#[derive(Debug, Default, Clone)]
pub struct Builder {
    data: Vec<u8>,
    last_x: i32,
    last_y: i32,
    offset_x: i32,
    offset_y: i32,
    stage: u8,
}

impl Builder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.data
    }

    fn u8(&mut self, value: i32) {
        self.data.push(value.clamp(0, 255) as u8);
    }

    fn i16le(&mut self, value: i32) {
        let v = value.clamp(-32768, 32767) as i16;
        self.data.extend_from_slice(&v.to_le_bytes());
    }

    /// Vector speed header: speed and rapid speed in mm/s (1..=256).
    pub fn vector_speed(&mut self, speed_mms: f64, normal_speed_mms: f64) {
        debug_assert_eq!(self.stage, 0);
        self.stage = 1;
        self.data.push(CMD[MOSHI_VECTOR_SPEED]);
        self.u8(speed_mms.round().clamp(1.0, 256.0) as i32 - 1);
        self.u8(normal_speed_mms.round().clamp(1.0, 256.0) as i32 - 1);
    }

    /// Set the coordinate offset origin.
    pub fn set_offset(&mut self, z: i32, x: i32, y: i32) {
        debug_assert_eq!(self.stage, 1);
        self.stage = 2;
        self.offset_x = x;
        self.offset_y = y;
        self.data.push(CMD[MOSHI_SET_OFFSET]);
        self.i16le(z);
        self.i16le(x);
        self.i16le(y);
    }

    /// Unlit absolute move.
    pub fn move_abs(&mut self, x: i32, y: i32) {
        debug_assert!((2..=3).contains(&self.stage));
        self.stage = 3;
        let (x, y) = (x.max(0), y.max(0));
        self.last_x = x;
        self.last_y = y;
        self.data.push(CMD[MOSHI_MOVE_ABS]);
        self.i16le(x - self.offset_x);
        self.i16le(y - self.offset_y);
    }

    /// Absolute move with the laser on.
    pub fn cut_abs(&mut self, x: i32, y: i32) {
        debug_assert!((2..=3).contains(&self.stage));
        self.stage = 3;
        let (x, y) = (x.max(0), y.max(0));
        self.last_x = x;
        self.last_y = y;
        self.data.push(CUT_ABS);
        self.i16le(x - self.offset_x);
        self.i16le(y - self.offset_y);
    }

    /// Seven termination bytes; ends a program.
    pub fn termination(&mut self) {
        self.stage = 4;
        for _ in 0..7 {
            self.data.push(CMD[MOSHI_TERMINATION]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_program_matches_meerk40t_fixture() {
        // MeerK40t test_drivers_moshi.py `mos_rect` (20 mm origin, 10 mm square, 15 mm/s).
        let expected: &[u8] = &[
            0x0a, 0x0e, 0x0e, 0x00, 0x00, 0x00, 0x13, 0x03, 0x13, 0x03, 0x8a, 0x00, 0x00, 0x00, 0x00, 0xd5, 0x8a, 0x01,
            0x00, 0x00, 0xd5, 0x8a, 0x01, 0x8a, 0x01, 0xd5, 0x00, 0x00, 0x8a, 0x01, 0xd5, 0x00, 0x00, 0x00, 0x00, 0x80,
            0x80, 0x80, 0x80, 0x80, 0x80, 0x80,
        ];
        let mut b = Builder::new();
        b.vector_speed(15.0, 15.0);
        b.set_offset(0, 787, 787);
        b.move_abs(787, 787);
        b.cut_abs(1181, 787);
        b.cut_abs(1181, 1181);
        b.cut_abs(787, 1181);
        b.cut_abs(787, 787);
        b.termination();
        assert_eq!(b.data(), expected);

        // Real-time command bytes from the same swizzle table.
        assert_eq!(prologue_byte(), 0x82);
        assert_eq!(epilogue_byte(), 0x80);
        assert_eq!(stop_byte(), 0x08);
    }

    #[test]
    fn status_codes_round_trip() {
        for s in [Status::Ok, Status::Processing, Status::Error, Status::Reset, Status::NoReply, Status::Unknown(42)] {
            assert_eq!(Status::from_code(s.code()), s);
        }
    }
}
