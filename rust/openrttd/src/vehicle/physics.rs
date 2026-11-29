/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Vehicle speed and acceleration: `GroundVehicle::GetAcceleration` (`src/ground_vehicle.cpp`),
//! `GroundVehicle::DoUpdateSpeed` (`src/ground_vehicle.hpp`) and `UpdateAircraftSpeed` (`src/aircraft_cmd.cpp`).
//! The C++ side gathers the cached vehicle values and stores the results back.

/// Inputs of the ground vehicle acceleration (`GetAcceleration`); layout identical to `RttdAccelerationInput`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AccelerationInput {
    /// Current speed [km/h-ish].
    pub speed: i64,
    /// Weight of the consist [t].
    pub mass: i64,
    /// Power of the consist [hp].
    pub power: i64,
    /// Static resistance of the axles.
    pub axle_resistance: i64,
    /// Rolling friction coefficient.
    pub rolling_friction: i64,
    /// Air drag area.
    pub air_drag_area: i64,
    /// Air drag coefficient.
    pub air_drag: i64,
    /// Sum of the slope resistances of the vehicle parts going up minus those going down.
    pub slope_resistance: i64,
    /// Maximum tractive effort [N].
    pub max_te: i32,
    /// Maglev acceleration model.
    pub maglev: bool,
    /// Accelerating (`AS_ACCEL`) rather than braking.
    pub accelerating: bool,
}

/// `ClampTo<int32_t>`.
fn clamp_i32(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// `GroundVehicle::GetAcceleration`: the acceleration from power, tractive effort and resistances.
pub fn ground_acceleration(i: &AccelerationInput) -> i32 {
    let speed = i.speed;
    let mass = i.mass;
    let power = i.power * 746;

    let mut resistance: i64 = 0;
    if !i.maglev {
        // Static resistance plus rolling friction.
        resistance = i.axle_resistance;
        resistance += mass * i.rolling_friction;
    }
    // Air drag: the coefficient is in an arbitrary NewGRF unit, hence the conversion factor.
    resistance += i.air_drag_area * i.air_drag * speed * speed / 1000;
    resistance += i.slope_resistance;

    let max_te = i.max_te as i64;
    let mut force: i64;
    if speed > 0 {
        if !i.maglev {
            // km/h to m/s is 5/18, to get [N].
            force = power * 18 / (speed * 5);
            if i.accelerating && force > max_te {
                force = max_te;
            }
        } else {
            force = power / 25;
        }
    } else {
        // "Kickoff" acceleration; std::min<int> truncates the power to 32 bits.
        force = if i.accelerating && !i.maglev { (i.max_te).min(power as i32) as i64 } else { power };
        force = force.max(mass * 8 + resistance);
    }

    if i.accelerating {
        if force == resistance {
            return 0;
        }
        // Keep accelerating (or decelerating) even when the excess force is below the mass.
        let accel = clamp_i32((force - resistance) / (mass * 4));
        if force < resistance { (-1).min(accel) } else { 1.max(accel) }
    } else {
        clamp_i32((-force - resistance).min(-10000) / mass)
    }
}

/// Speed state of a vehicle updated by the speed functions.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpeedState {
    pub cur_speed: u16,
    pub subspeed: u8,
    pub progress: u8,
}

/// `GroundVehicle::DoUpdateSpeed`: apply an acceleration within the speed limits; returns the advance (with
/// the old progress added); the progress is reset.
pub fn ground_update_speed(s: &mut SpeedState, accel: u32, min_speed: i32, max_speed: i32) -> u32 {
    let spd = (s.subspeed as u32).wrapping_add(accel);
    s.subspeed = spd as u8;

    // Above the maximum speed, slow down gradually, but never below the maximum speed.
    let cur = s.cur_speed as i32;
    let mut tempmax = max_speed;
    if cur > max_speed {
        tempmax = (cur - cur / 10 - 1).max(max_speed);
    }
    // min_speed overrules the maximum speed.
    let new_speed = (cur + ((spd as i32) >> 8)).min(tempmax).max(min_speed);
    s.cur_speed = new_speed as u16;
    let spd = new_speed as u32;

    // GetAdvanceSpeed.
    let scaled = (spd.wrapping_mul(3) / 4).wrapping_add(s.progress as u32);
    s.progress = 0;
    scaled
}

/// Inputs of `UpdateAircraftSpeed`; layout identical to `RttdAircraftSpeedInput`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AircraftSpeedInput {
    pub acceleration: u32,
    pub speed_limit: u32,
    pub hard_limit: bool,
    /// The aircraft is broken down.
    pub broken: bool,
    /// The moving direction is diagonal (`IsDiagonalDirection`).
    pub diagonal: bool,
    /// `_settings_game.vehicle.plane_speed`.
    pub plane_speed: u32,
    pub cached_max_speed: u32,
}

/// Maximum speed of an aircraft that is broken (`SPEED_LIMIT_BROKEN`).
const SPEED_LIMIT_BROKEN: u32 = 320;

/// `UpdateAircraftSpeed`: returns the number of position updates needed within the tick.
pub fn aircraft_update_speed(s: &mut SpeedState, i: &AircraftSpeedInput) -> i32 {
    // 'acceleration' is in 3/8 mph/tick and this is called twice per tick: ~ acceleration * 77 (km-ish/h / 256).
    let mut spd = i.acceleration.wrapping_mul(77);
    let mut hard_limit = i.hard_limit;

    // Adjust the limits by the plane speed factor so taxiing and take-off are not too slow.
    let mut speed_limit = i.speed_limit.wrapping_mul(i.plane_speed);

    if i.broken {
        if SPEED_LIMIT_BROKEN < speed_limit {
            hard_limit = false;
        }
        speed_limit = speed_limit.min(SPEED_LIMIT_BROKEN);
    }

    if i.cached_max_speed < speed_limit {
        if (s.cur_speed as u32) < speed_limit {
            hard_limit = false;
        }
        speed_limit = i.cached_max_speed;
    }

    let t = s.subspeed;
    s.subspeed = t.wrapping_add(spd as u8);

    // The current speed is used twice so that very fast planes slow down rapidly.
    if !hard_limit && s.cur_speed as u32 > speed_limit {
        let cur = s.cur_speed as i32;
        speed_limit = (cur - 1.max(((cur * cur) / 16384) / i.plane_speed as i32)) as u32;
    }

    spd = (s.cur_speed as u32 + (spd >> 8) + (s.subspeed < t) as u32).min(speed_limit);
    s.cur_speed = spd as u16;

    // Adjust the distance moved by the plane speed setting.
    if i.plane_speed > 1 {
        spd /= i.plane_speed;
    }
    // GetOldAdvanceSpeed.
    if !i.diagonal {
        spd = spd * 3 / 4;
    }
    spd += s.progress as u32;
    s.progress = spd as u8;
    (spd >> 8) as i32
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// `i` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_ground_acceleration(i: *const AccelerationInput) -> i32 {
        unsafe { ground_acceleration(&*i) }
    }

    /// # Safety
    /// `s` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_ground_update_speed(s: *mut SpeedState, accel: u32, min_speed: i32, max_speed: i32) -> u32 {
        unsafe { ground_update_speed(&mut *s, accel, min_speed, max_speed) }
    }

    /// # Safety
    /// `s` and `i` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_aircraft_update_speed(s: *mut SpeedState, i: *const AircraftSpeedInput) -> i32 {
        unsafe { aircraft_update_speed(&mut *s, &*i) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bus_accelerates_then_holds_speed() {
        let mut i = AccelerationInput {
            speed: 0,
            mass: 10,
            power: 90,
            axle_resistance: 0,
            rolling_friction: 75,
            air_drag_area: 6,
            air_drag: 22,
            slope_resistance: 0,
            max_te: 30000,
            maglev: false,
            accelerating: true,
        };
        let a0 = ground_acceleration(&i);
        assert!(a0 > 0);
        i.speed = 56;
        assert!(ground_acceleration(&i) < a0);
        i.accelerating = false;
        assert!(ground_acceleration(&i) < 0);

        let mut s = SpeedState { cur_speed: 50, subspeed: 200, progress: 10 };
        let adv = ground_update_speed(&mut s, 300, 0, 56);
        assert_eq!(s.cur_speed, 51); // (200 + 300) >> 8 = 1
        assert_eq!(s.subspeed, ((200 + 300) % 256) as u8);
        assert_eq!(adv, 51 * 3 / 4 + 10);
        assert_eq!(s.progress, 0);
        // Above the maximum: gradual slow down.
        let mut s = SpeedState { cur_speed: 100, subspeed: 0, progress: 0 };
        ground_update_speed(&mut s, 0, 0, 56);
        assert_eq!(s.cur_speed, 89);
    }

    #[test]
    fn aircraft_speed() {
        let i = AircraftSpeedInput {
            acceleration: 10,
            speed_limit: u16::MAX as u32,
            hard_limit: true,
            broken: false,
            diagonal: true,
            plane_speed: 4,
            cached_max_speed: 900,
        };
        let mut s = SpeedState { cur_speed: 500, subspeed: 0, progress: 0 };
        let steps = aircraft_update_speed(&mut s, &i);
        assert_eq!(s.cur_speed, 503);
        assert_eq!(steps, 0);
        assert_eq!(s.progress, (503 / 4) as u8);
    }
}
