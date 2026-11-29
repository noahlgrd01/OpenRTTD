/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Movement of aircraft on and above airports (`src/airport.cpp`, `src/aircraft_cmd.cpp`, `src/vehicle.cpp`):
//! rotation of the airport movement data, turning towards a position, speed limits of the movement flags,
//! glide slope of landings and the one pixel steps towards the target.

const TILE_SIZE: i32 = 16;

/// `AirportMovingDataFlag` bits.
pub mod flag {
    pub const NO_SPEED_CLAMP: u16 = 1 << 0;
    pub const TAKEOFF: u16 = 1 << 1;
    pub const SLOW_TURN: u16 = 1 << 2;
    pub const LAND: u16 = 1 << 3;
    pub const EXACT_POSITION: u16 = 1 << 4;
    pub const BRAKE: u16 = 1 << 5;
    pub const HELI_RAISE: u16 = 1 << 6;
    pub const HELI_LOWER: u16 = 1 << 7;
    pub const HOLD: u16 = 1 << 8;
}

/// `SPEED_LIMIT_TAXI`.
pub const SPEED_LIMIT_TAXI: u32 = 50;
/// `SPEED_LIMIT_APPROACH`.
pub const SPEED_LIMIT_APPROACH: u32 = 230;
/// `SPEED_LIMIT_HOLD`.
pub const SPEED_LIMIT_HOLD: u32 = 425;
/// `SPEED_LIMIT_NONE`.
pub const SPEED_LIMIT_NONE: u32 = u16::MAX as u32;

/// `AirportMovingData`; layout identical to the C++ structure.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MovingData {
    pub x: i16,
    pub y: i16,
    /// `AirportMovingDataFlags`.
    pub flags: u16,
    /// `Direction` to turn to after reaching the destination.
    pub direction: u8,
}

/// `RotateAirportMovingData`: movement data of an airport rotated by `rotation` (N, E, S or W).
pub fn rotate_moving_data(orig: &MovingData, rotation: u8, num_tiles_x: u32, num_tiles_y: u32) -> MovingData {
    let size_x = num_tiles_x.wrapping_mul(TILE_SIZE as u32);
    let size_y = num_tiles_y.wrapping_mul(TILE_SIZE as u32);
    // The C++ computes in unsigned arithmetic and truncates to int16_t.
    let flip = |size: u32, v: i16| size.wrapping_sub(v as i32 as u32).wrapping_sub(1) as i16;
    let (x, y) = match rotation {
        0 => (orig.x, orig.y),
        2 => (orig.y, flip(size_y, orig.x)),
        4 => (flip(size_x, orig.x), flip(size_y, orig.y)),
        6 => (flip(size_x, orig.y), orig.x),
        _ => panic!("invalid airport rotation {rotation}"),
    };
    MovingData { x, y, flags: orig.flags, direction: ((orig.direction as u32 + rotation as u32) % 8) as u8 }
}

/// `GetDirectionTowards`: turn at most 45 degrees from `moving_dir` towards the position (x, y).
pub fn direction_towards(x_pos: i32, y_pos: i32, moving_dir: u8, x: i32, y: i32) -> u8 {
    const NEW_DIRECTION: [u8; 9] = [0, 7, 6, 1, 3, 5, 2, 3, 4];
    let mut i = 0;
    if y >= y_pos {
        if y != y_pos {
            i += 3;
        }
        i += 3;
    }
    if x >= x_pos {
        if x != x_pos {
            i += 1;
        }
        i += 1;
    }
    let dirdiff = (NEW_DIRECTION[i] as u32).wrapping_sub(moving_dir as u32) % 8;
    if dirdiff == 0 {
        return moving_dir;
    }
    let limited = if dirdiff > 4 { 7 } else { 1 };
    ((moving_dir as u32 + limited) % 8) as u8
}

/// Speed limit and whether it is a hard limit for the movement flags of `AircraftController`.
pub fn speed_limit(flags: u16) -> (u32, bool) {
    let mut limit = SPEED_LIMIT_TAXI;
    let mut hard = true;
    if flags & flag::NO_SPEED_CLAMP != 0 {
        limit = SPEED_LIMIT_NONE;
    }
    if flags & flag::HOLD != 0 {
        limit = SPEED_LIMIT_HOLD;
        hard = false;
    }
    if flags & flag::LAND != 0 {
        limit = SPEED_LIMIT_APPROACH;
        hard = false;
    }
    if flags & flag::BRAKE != 0 {
        limit = SPEED_LIMIT_TAXI;
        hard = false;
    }
    (limit, hard)
}

/// One pixel step from `pos` towards `target` on one axis.
#[inline]
pub fn step_towards(pos: i32, target: i32) -> i32 {
    if pos != target { pos + if target > pos { 1 } else { -1 } } else { pos }
}

/// Glide slope of a landing: altitude after one step at distance `dist` of the touchdown point.
pub fn landing_z(z: i32, airport_z: i32, dist: u32) -> i32 {
    let t = dist.wrapping_sub(4).max(1) as i32;
    let delta = z.wrapping_sub(airport_z);
    let mut z = z;
    // Only start lowering when we're sufficiently close for a 1:1 glide.
    if delta >= t {
        // CeilDiv on unsigned values, as the C++ (t is converted from uint).
        let a = z.wrapping_sub(airport_z) as u32;
        let b = t as u32;
        z = z.wrapping_sub((a.wrapping_add(b).wrapping_sub(1) / b) as i32);
    }
    z.max(airport_z)
}

/// Altitude after one braking step on the runway: one pixel towards the airport height.
#[inline]
pub fn brake_z(z: i32, airport_z: i32) -> i32 {
    match z.cmp(&airport_z) {
        std::cmp::Ordering::Greater => z - 1,
        std::cmp::Ordering::Less => z + 1,
        std::cmp::Ordering::Equal => z,
    }
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// `orig` and `out` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_rotate_moving_data(orig: *const MovingData, rotation: u8, num_tiles_x: u32, num_tiles_y: u32, out: *mut MovingData) {
        unsafe { *out = rotate_moving_data(&*orig, rotation, num_tiles_x, num_tiles_y) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_vehicle_direction_towards(x_pos: i32, y_pos: i32, moving_dir: u8, x: i32, y: i32) -> u8 {
        direction_towards(x_pos, y_pos, moving_dir, x, y)
    }

    /// # Safety
    /// `hard_limit` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_aircraft_speed_limit(flags: u16, hard_limit: *mut bool) -> u32 {
        let (limit, hard) = speed_limit(flags);
        unsafe { *hard_limit = hard };
        limit
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_aircraft_landing_z(z: i32, airport_z: i32, dist: u32) -> i32 {
        landing_z(z, airport_z, dist)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_aircraft_brake_z(z: i32, airport_z: i32) -> i32 {
        brake_z(z, airport_z)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_aircraft_step_towards(pos: i32, target: i32) -> i32 {
        step_towards(pos, target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation() {
        let m = MovingData { x: 5, y: 20, flags: flag::LAND, direction: 1 };
        assert_eq!(rotate_moving_data(&m, 0, 4, 3), m);
        assert_eq!(rotate_moving_data(&m, 2, 4, 3), MovingData { x: 20, y: 42, flags: flag::LAND, direction: 3 });
        assert_eq!(rotate_moving_data(&m, 4, 4, 3), MovingData { x: 58, y: 27, flags: flag::LAND, direction: 5 });
        assert_eq!(rotate_moving_data(&m, 6, 4, 3), MovingData { x: 43, y: 5, flags: flag::LAND, direction: 7 });
    }

    #[test]
    fn towards() {
        // Target due north-east (x smaller): already heading NE.
        assert_eq!(direction_towards(50, 50, 1, 40, 50), 1);
        // Heading S, target NE: difference (1 - 4) % 8 = 5 > 4, turn left to SE.
        assert_eq!(direction_towards(50, 50, 4, 40, 50), 3);
        // Same position: the table holds SE.
        assert_eq!(direction_towards(50, 50, 3, 50, 50), 3);
    }

    #[test]
    fn limits_and_glide() {
        assert_eq!(speed_limit(0), (SPEED_LIMIT_TAXI, true));
        assert_eq!(speed_limit(flag::NO_SPEED_CLAMP), (SPEED_LIMIT_NONE, true));
        assert_eq!(speed_limit(flag::HOLD | flag::LAND), (SPEED_LIMIT_APPROACH, false));
        assert_eq!(landing_z(100, 10, 200), 100);
        assert_eq!(landing_z(100, 10, 50), 98);
        // dist - 4 wraps around in the C++ (unsigned), so t becomes negative and the plane drops one pixel.
        assert_eq!(landing_z(12, 10, 2), 11);
        assert_eq!(brake_z(12, 10), 11);
    }
}
