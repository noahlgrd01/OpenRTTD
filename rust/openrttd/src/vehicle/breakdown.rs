/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the vehicle breakdowns of `src/vehicle.cpp`: `CheckVehicleBreakdown` (reliability decrease and the
//! chance to break down) and the states of `Vehicle::HandleBreakdown`. Sounds, smoke, the aircraft flag and
//! redraws are C++ callbacks.

use crate::core::random::{Randomizer, chance16i};
use std::ffi::c_void;

/// `VehicleBreakdowns`.
const BREAKDOWNS_NONE: u8 = 0;
const BREAKDOWNS_REDUCED: u8 = 1;
/// `VehicleType::Train`, `Ship` and `Aircraft`.
const VEH_TRAIN: u8 = 0;
const VEH_SHIP: u8 = 2;
const VEH_AIRCRAFT: u8 = 3;

/// `_breakdown_chance`: the chance to break down by reliability.
const BREAKDOWN_CHANCE: [u8; 64] = [
    3, 3, 3, 3, 3, 3, 3, 3, //
    4, 4, 5, 5, 6, 6, 7, 7, //
    8, 8, 9, 9, 10, 10, 11, 11, //
    12, 13, 13, 13, 13, 14, 15, 16, //
    17, 19, 21, 25, 28, 31, 34, 37, //
    40, 44, 48, 52, 56, 60, 64, 68, //
    72, 80, 90, 100, 110, 120, 130, 140, //
    150, 170, 190, 210, 230, 250, 250, 250, //
];

/// A vehicle for the breakdown handling, pointing into the C++ `Vehicle`.
#[repr(C)]
pub struct BreakdownVehicle {
    pub v: *mut c_void,
    pub reliability: *mut u16,
    pub reliability_spd_dec: u16,
    pub breakdown_ctr: *mut u8,
    pub breakdown_delay: *mut u8,
    pub breakdown_chance: *mut u8,
    pub breakdowns_since_last_service: *mut u8,
    pub cur_speed: *mut u16,
    /// The maximum reliability of the engine.
    pub engine_reliability: u16,
    pub vtype: u8,
    /// The current order is loading.
    pub loading: bool,
    /// The vehicle has been stopped manually.
    pub stopped: bool,
    pub tick_counter: u8,
}

/// The settings of the breakdowns.
#[repr(C)]
pub struct BreakdownSettings {
    /// `_settings_game.difficulty.vehicle_breakdowns`.
    pub breakdowns: u8,
    /// `_settings_game.order.no_servicing_if_no_breakdowns`.
    pub no_servicing_if_no_breakdowns: bool,
    /// `_game_mode == GameMode::Menu`.
    pub menu: bool,
}

/// `CheckVehicleBreakdown`: true when the reliability changed enough to redraw the details.
pub fn check_breakdown(b: &BreakdownVehicle, s: &BreakdownSettings, random: &mut Randomizer) -> bool {
    // Vehicles in the menu don't break down.
    if s.menu {
        return false;
    }
    // If both breakdowns and automatic servicing are disabled, we don't decrease reliability or break down.
    if s.breakdowns == BREAKDOWNS_NONE && s.no_servicing_if_no_breakdowns {
        return false;
    }
    // With Reduced breakdowns, vehicles (un)loading at stations don't lose reliability.
    if s.breakdowns == BREAKDOWNS_REDUCED && b.loading {
        return false;
    }

    // SAFETY: fields of the live vehicle.
    let (reliability, ctr, delay, chance_field) = unsafe { (&mut *b.reliability, &mut *b.breakdown_ctr, &mut *b.breakdown_delay, &mut *b.breakdown_chance) };

    // Decrease reliability.
    let rel_old = *reliability as i32;
    *reliability = (rel_old - b.reliability_spd_dec as i32).clamp(0, b.engine_reliability as i32) as u16;
    let dirty = (rel_old >> 8) != (*reliability >> 8) as i32;

    // Some vehicles lose reliability but won't break down: breakdowns disabled, already broken down, stopped or
    // going very slow, or stopped manually.
    if s.breakdowns == BREAKDOWNS_NONE || *ctr != 0 || unsafe { *b.cur_speed } < 5 || b.stopped {
        return dirty;
    }

    // Time to consider breaking down.
    let r = random.next();

    // Increase chance of failure.
    let mut chance = *chance_field as i32 + 1;
    if chance16i(1, 25, r) {
        chance += 25;
    }
    *chance_field = chance.min(255) as u8;

    // Calculate reliability value to use in comparison.
    let mut rel = *reliability as i32;
    if b.vtype == VEH_SHIP {
        rel += 0x6666;
    }
    // Reduce the chance if the player has chosen the Reduced setting.
    if s.breakdowns == BREAKDOWNS_REDUCED {
        rel += 0x6666;
    }

    // Check the random chance and inform the vehicle of the result.
    if BREAKDOWN_CHANCE[(rel.min(u16::MAX as i32) >> 10) as usize] <= *chance_field {
        *ctr = ((r >> 16) & 0x3F) as u8 + 0x3F;
        *delay = ((r >> 24) & 0x7F) as u8 + 0x80;
        *chance_field = 0;
    }
    dirty
}

/// The C++ parts of `Vehicle::HandleBreakdown`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct BreakdownHost {
    /// A breakdown starts: the aircraft flag, or sound and smoke; then the redraws.
    pub started: unsafe extern "C" fn(v: *mut c_void),
    /// A breakdown ends: the redraws.
    pub ended: unsafe extern "C" fn(v: *mut c_void),
}

/// `Vehicle::HandleBreakdown`: true when the vehicle is broken down (and must not move).
pub fn handle_breakdown(b: &BreakdownVehicle, h: &BreakdownHost) -> bool {
    // SAFETY: fields of the live vehicle.
    let (ctr, delay) = unsafe { (&mut *b.breakdown_ctr, &mut *b.breakdown_delay) };
    match *ctr {
        0 => false,
        1 | 2 => {
            if *ctr == 2 {
                *ctr = 1;
                let since = unsafe { &mut *b.breakdowns_since_last_service };
                *since = since.saturating_add(1);
                if b.vtype != VEH_AIRCRAFT {
                    unsafe { *b.cur_speed = 0 };
                }
                unsafe { (h.started)(b.v) };
            }
            // Aircraft breakdowns end only when arriving at the airport.
            if b.vtype == VEH_AIRCRAFT {
                return false;
            }
            // For trains this function is called twice per tick, so decrease the delay at half the rate.
            let mask = if b.vtype == VEH_TRAIN { 3 } else { 1 };
            if b.tick_counter & mask == 0 {
                *delay = delay.wrapping_sub(1);
                if *delay == 0 {
                    *ctr = 0;
                    unsafe { (h.ended)(b.v) };
                }
            }
            true
        }
        _ => {
            if !b.loading {
                *ctr -= 1;
            }
            false
        }
    }
}

/// The C ABI of the vehicle breakdowns.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vehicle_check_breakdown(b: *const BreakdownVehicle, s: *const BreakdownSettings, random: *mut Randomizer) -> bool {
        unsafe { check_breakdown(&*b, &*s, &mut *random) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vehicle_handle_breakdown(b: *const BreakdownVehicle, h: *const BreakdownHost) -> bool {
        unsafe { handle_breakdown(&*b, &*h) }
    }
}
