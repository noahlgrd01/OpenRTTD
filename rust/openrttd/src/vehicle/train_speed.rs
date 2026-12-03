/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of speed limits of trains in `src/train_cmd.cpp`: the curve speed limit of `Train::GetCurveSpeedLimit` and
//! the stop location of `GetTrainStopLocation`. C++ passes the directions and lengths of the parts.

/// `VEHICLE_LENGTH`.
const VEHICLE_LENGTH: i32 = 8;
/// The speed limit without curves.
const ABSOLUTE_MAX_SPEED: i32 = u16::MAX as i32;

/// The curve properties of a train.
#[repr(C)]
pub struct CurveInput {
    /// The direction and `cached_veh_length` of each part, from the front.
    pub directions: *const u8,
    pub lengths: *const u8,
    pub count: usize,
    /// `RailTypeInfo::curve_speed` of the rail under the front.
    pub curve_speed: u8,
    /// `TrainCache::cached_tilt` and `cached_curve_speed_mod`.
    pub tilt: bool,
    pub curve_speed_mod: i16,
}

/// `Train::GetCurveSpeedLimit` with the realistic or improved acceleration model.
pub fn curve_speed_limit(i: &CurveInput) -> u16 {
    // SAFETY: arrays of `count` parts.
    let (dirs, lengths) = unsafe { (std::slice::from_raw_parts(i.directions, i.count), std::slice::from_raw_parts(i.lengths, i.count)) };
    let mut max_speed = ABSOLUTE_MAX_SPEED;
    let mut curvecount = [0; 2];

    // First find the curve speed limit.
    let mut numcurve = 0;
    let mut sum = 0;
    let mut pos = 0;
    let mut lastpos = -1;
    for k in 0..i.count.saturating_sub(1) {
        // `pos` advances by the length of the next part.
        if k > 0 {
            pos += lengths[k] as i32;
        }
        let dirdiff = dirs[k].wrapping_sub(dirs[k + 1]) % 8;
        if dirdiff == 0 {
            continue;
        }
        if dirdiff == 7 {
            curvecount[0] += 1;
        }
        if dirdiff == 1 {
            curvecount[1] += 1;
        }
        if dirdiff == 7 || dirdiff == 1 {
            if lastpos != -1 {
                numcurve += 1;
                sum += pos - lastpos;
                if pos - lastpos <= VEHICLE_LENGTH && max_speed > 88 {
                    max_speed = 88;
                }
            }
            lastpos = pos;
        }
        // A 90 degree turn fixes the speed limit to 60.
        if dirdiff == 6 || dirdiff == 2 {
            max_speed = 61;
        }
    }

    if numcurve > 0 && max_speed > 88 {
        if curvecount[0] == 1 && curvecount[1] == 1 {
            max_speed = ABSOLUTE_MAX_SPEED;
        } else {
            let s = (sum + VEHICLE_LENGTH - 1) / VEHICLE_LENGTH / numcurve;
            let c = 13 - s.clamp(1, 12);
            max_speed = 232 - c * c;
        }
    }

    if max_speed != ABSOLUTE_MAX_SPEED {
        // Apply the current railtype's curve speed advantage.
        max_speed += (max_speed / 2) * i.curve_speed as i32;
        // Apply max_speed bonus of 20% for a tilting train.
        if i.tilt {
            max_speed += max_speed / 5;
        }
        // Apply max_speed modifier (fixed-point binary with 8 fractional bits).
        max_speed += (max_speed * i.curve_speed_mod as i32) / 256;
        max_speed = max_speed.clamp(2, ABSOLUTE_MAX_SPEED);
    }
    max_speed as u16
}

/// `OrderStopLocation`.
const OSL_NEAR_END: u8 = 0;
const OSL_MIDDLE: u8 = 1;
const OSL_FAR_END: u8 = 2;

/// The stop location of `GetTrainStopLocation`: where the middle of the front vehicle stops, from the platform
/// length, the train length, the stop location of its order (`OSL_MIDDLE` when the order is for another station)
/// and the length of the front vehicle.
pub fn stop_location(station_length: i32, total_length: i32, order_location: u8, front_length: u8, driving_backwards: bool) -> i32 {
    // The train is longer than the station: stop at the far end of the platform.
    let osl = if total_length >= station_length { OSL_FAR_END } else { order_location };
    // The stop location of the front of the train.
    let stop = match osl {
        OSL_NEAR_END => total_length,
        OSL_MIDDLE => station_length - (station_length - total_length) / 2,
        OSL_FAR_END => station_length,
        _ => unreachable!("invalid stop location"),
    };
    // Subtract half the front vehicle length of the train so we get the real stop location of the train.
    let rounding = if driving_backwards { 2 } else { 1 };
    stop - (front_length as i32 + rounding) / 2
}

/// The C ABI of the train speed limits.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_train_curve_speed_limit(i: *const CurveInput) -> u16 {
        curve_speed_limit(unsafe { &*i })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_train_stop_location(station_length: i32, total_length: i32, order_location: u8, front_length: u8, driving_backwards: bool) -> i32 {
        stop_location(station_length, total_length, order_location, front_length, driving_backwards)
    }
}
