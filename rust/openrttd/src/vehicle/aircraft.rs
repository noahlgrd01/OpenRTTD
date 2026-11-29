/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Flight levels of aircraft (`src/aircraft_cmd.cpp`): height of the ground below, flight level bounds,
//! holding altitude and the altitude correction of `GetAircraftFlightLevel`.

use crate::map::MapState;
use crate::map::tile::TILE_HEIGHT;

const TILE_SIZE: i32 = 16;
/// Minimum flying altitude above the tile (`AIRCRAFT_MIN_FLYING_ALTITUDE`).
pub const AIRCRAFT_MIN_FLYING_ALTITUDE: i32 = 120;
/// Maximum flying altitude above the tile (`AIRCRAFT_MAX_FLYING_ALTITUDE`).
pub const AIRCRAFT_MAX_FLYING_ALTITUDE: i32 = 360;
/// Holding altitude above the tile of planes (`PLANE_HOLD_MAX_FLYING_ALTITUDE`).
pub const PLANE_HOLD_MAX_FLYING_ALTITUDE: i32 = 150;
/// Holding altitude above the tile of helicopters (`HELICOPTER_HOLD_MAX_FLYING_ALTITUDE`).
pub const HELICOPTER_HOLD_MAX_FLYING_ALTITUDE: i32 = 184;

/// `VehicleAirFlag` bits used by the altitude correction.
pub const IN_MAXIMUM_HEIGHT_CORRECTION: u8 = 1 << 1;
pub const IN_MINIMUM_HEIGHT_CORRECTION: u8 = 1 << 2;

/// Position and type data of a flying vehicle; layout identical to `RttdFlyingVehicle`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FlyingVehicle {
    pub x_pos: i32,
    pub y_pos: i32,
    pub z_pos: i32,
    /// `Direction` (N = 0 ... NW = 7).
    pub direction: u8,
    /// An aircraft of subtype helicopter.
    pub helicopter: bool,
    /// `VehicleAirFlags` storage.
    pub flags: u8,
    pub cached_max_speed: u16,
}

/// `GetTileHeightBelowAircraft`: height in pixels of the tile below, clamped to the map (aircraft can leave it).
pub fn tile_height_below(m: &MapState, v: &FlyingVehicle) -> i32 {
    let x = v.x_pos.clamp(0, m.max_x() as i32 * TILE_SIZE);
    let y = v.y_pos.clamp(0, m.max_y() as i32 * TILE_SIZE);
    m.tile_height(m.tile_xy((x / TILE_SIZE) as u32, (y / TILE_SIZE) as u32)) as i32 * TILE_HEIGHT
}

/// `GetAircraftFlightLevelBounds`: altitudes below which to climb and above which to descend.
pub fn flight_level_bounds(m: &MapState, v: &FlyingVehicle) -> (i32, i32) {
    let mut base = tile_height_below(m, v);
    if v.helicopter {
        base += HELICOPTER_HOLD_MAX_FLYING_ALTITUDE - PLANE_HOLD_MAX_FLYING_ALTITUDE;
    }
    // Vertical separation of eastbound and westbound planes.
    if v.direction <= 3 {
        base += 10;
    }
    // Faster planes fly higher so they can overtake slower ones.
    base += (20 * (v.cached_max_speed as i32 / 200) - 90).min(0);
    (base + AIRCRAFT_MIN_FLYING_ALTITUDE, base + AIRCRAFT_MAX_FLYING_ALTITUDE)
}

/// `GetAircraftHoldMaxAltitude`.
pub fn hold_max_altitude(m: &MapState, v: &FlyingVehicle) -> i32 {
    tile_height_below(m, v) + if v.helicopter { HELICOPTER_HOLD_MAX_FLYING_ALTITUDE } else { PLANE_HOLD_MAX_FLYING_ALTITUDE }
}

/// `GetAircraftFlightLevel`: keep the vehicle between its altitude bounds; updates `v.flags` and returns the new z.
pub fn flight_level(m: &MapState, v: &mut FlyingVehicle, takeoff: bool) -> i32 {
    let (min, max) = flight_level_bounds(m, v);
    let middle = (min + max) / 2;
    debug_assert!(min < middle && middle < max);

    let mut z = v.z_pos;
    let in_min = v.flags & IN_MINIMUM_HEIGHT_CORRECTION != 0;
    let in_max = v.flags & IN_MAXIMUM_HEIGHT_CORRECTION != 0;
    if z < min || (in_min && z < middle) {
        // Climb, and keep correcting until the middle so the aircraft does not climb stairs.
        v.flags |= IN_MINIMUM_HEIGHT_CORRECTION;
        z += if takeoff { 2 } else { 1 };
    } else if !takeoff && (z > max || (in_max && z > middle)) {
        // Descend.
        v.flags |= IN_MAXIMUM_HEIGHT_CORRECTION;
        z -= 1;
    } else if in_min && z >= middle {
        v.flags &= !IN_MINIMUM_HEIGHT_CORRECTION;
    } else if in_max && z <= middle {
        v.flags &= !IN_MAXIMUM_HEIGHT_CORRECTION;
    }
    z
}

pub mod ffi {
    use super::*;
    use crate::map::map;

    /// # Safety
    /// `v` must be valid; the map is read only.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_aircraft_tile_height_below(v: *const FlyingVehicle) -> i32 {
        unsafe { tile_height_below(map(), &*v) }
    }

    /// # Safety
    /// `v`, `min` and `max` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_aircraft_flight_level_bounds(v: *const FlyingVehicle, min: *mut i32, max: *mut i32) {
        unsafe {
            let (a, b) = flight_level_bounds(map(), &*v);
            *min = a;
            *max = b;
        }
    }

    /// # Safety
    /// `v` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_aircraft_hold_max_altitude(v: *const FlyingVehicle) -> i32 {
        unsafe { hold_max_altitude(map(), &*v) }
    }

    /// # Safety
    /// `v` must be valid; its flags are updated.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_aircraft_flight_level(v: *mut FlyingVehicle, takeoff: bool) -> i32 {
        unsafe { flight_level(map(), &mut *v, takeoff) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altitude_correction() {
        let mut m = MapState::empty();
        m.allocate(64, 64).unwrap();
        let mut v = FlyingVehicle { x_pos: 100, y_pos: 100, z_pos: 0, direction: 5, helicopter: false, flags: 0, cached_max_speed: 900 };
        assert_eq!(flight_level_bounds(&m, &v), (120 - 10, 360 - 10));
        // Below the minimum: climb until the middle.
        assert_eq!(flight_level(&m, &mut v, true), 2);
        assert!(v.flags & IN_MINIMUM_HEIGHT_CORRECTION != 0);
        v.z_pos = 200;
        assert_eq!(flight_level(&m, &mut v, false), 201);
        v.z_pos = 240;
        assert_eq!(flight_level(&m, &mut v, false), 240);
        assert_eq!(v.flags & IN_MINIMUM_HEIGHT_CORRECTION, 0);
        // Above the maximum: descend.
        v.z_pos = 400;
        assert_eq!(flight_level(&m, &mut v, false), 399);
        // Off the map, the height is the one of the nearest tile.
        v.x_pos = -500;
        assert_eq!(tile_height_below(&m, &v), 0);
        assert_eq!(hold_max_altitude(&m, &FlyingVehicle { helicopter: true, ..v }), 184);
    }
}
