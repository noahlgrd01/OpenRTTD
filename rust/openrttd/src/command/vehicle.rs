/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the vehicle commands (`src/vehicle_cmd.cpp`): the checks of starting, stopping, selling, refitting,
//! renaming vehicles and changing their service interval, the refit of a vehicle chain (`RefitVehicle`), the
//! number of vehicles of a new vehicle, the names of cloned vehicles (`CloneVehicleName`) and the loops of the
//! commands on many vehicles. Vehicles, engines, NewGRF callbacks, prices, sub-commands and windows are C++.

use super::CmdResult;
use std::ffi::c_void;

/// The error messages of the vehicle commands, translated by C++ (some with the vehicle type added).
pub const ERR_VEHICLE_IS_DESTROYED: u8 = 1;
pub const ERR_TRAIN_START_NO_POWER: u8 = 2;
pub const ERR_AIRCRAFT_IS_IN_FLIGHT: u8 = 3;
/// `STR_ERROR_TRAIN_MUST_BE_STOPPED_INSIDE_DEPOT` + the vehicle type.
pub const ERR_MUST_BE_STOPPED_INSIDE_DEPOT: u8 = 4;
pub const ERR_TOO_MANY_VEHICLES_IN_GAME: u8 = 5;
pub const ERR_NAME_MUST_BE_UNIQUE: u8 = 6;

/// `VehicleType`.
pub const VEH_TRAIN: u8 = 0;
pub const VEH_ROAD: u8 = 1;
pub const VEH_SHIP: u8 = 2;
pub const VEH_AIRCRAFT: u8 = 3;
/// The aircraft states `STARTTAKEOFF` and `TERM7`.
const STARTTAKEOFF: u8 = 11;
const TERM7: u8 = 19;
/// `NUM_CARGO` and `INVALID_CARGO`.
pub const NUM_CARGO: usize = 64;
const INVALID_CARGO: u8 = 0xFF;
/// `MAX_LENGTH_VEHICLE_NAME_CHARS`.
const MAX_LENGTH_VEHICLE_NAME_CHARS: usize = 32;
/// The service interval bounds in percents, minutes and days.
const SERVINT_PERCENT: (u16, u16) = (5, 90);
const SERVINT_MINUTES: (u16, u16) = (1, 30);
const SERVINT_DAYS: (u16, u16) = (30, 800);

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// What the commands need to know of a (front) vehicle.
#[repr(C)]
pub struct VehicleView {
    /// The vehicle exists, of a type companies can build.
    pub valid: bool,
    pub primary: bool,
    pub owner: u8,
    pub vtype: u8,
    pub crashed: bool,
    pub stopped: bool,
    pub stopped_in_depot: bool,
    /// A train without power, the aircraft state and its direct descent.
    pub no_power: bool,
    pub air_state: u8,
    pub direct_descent: bool,
}

/// The C++ checks of the vehicle commands; the errors are kept in the context.
#[repr(C)]
pub struct VehicleCheckHost {
    pub ctx: *mut c_void,
    /// `CheckOwnership(owner)`.
    pub check_ownership: unsafe extern "C" fn(ctx: *mut c_void, owner: u8) -> bool,
    /// The NewGRF start/stop check.
    pub start_stop_allowed: unsafe extern "C" fn(ctx: *mut c_void) -> bool,
    /// Whether a name is used by no vehicle.
    pub unique_name: unsafe extern "C" fn(name: *const u8, len: usize) -> bool,
}

/// The checks of `CmdStartStopVehicle`.
pub fn start_stop_checks(v: &VehicleView, evaluate_callback: bool, h: &VehicleCheckHost) -> CmdResult {
    if !v.valid || !v.primary {
        return CmdResult::cmd_error();
    }
    if !cb!(h.check_ownership(h.ctx, v.owner)) {
        return CmdResult::context_error();
    }
    if v.crashed {
        return CmdResult::error(ERR_VEHICLE_IS_DESTROYED);
    }
    match v.vtype {
        VEH_TRAIN => {
            if v.stopped && v.no_power {
                return CmdResult::error(ERR_TRAIN_START_NO_POWER);
            }
        }
        VEH_SHIP | VEH_ROAD => {}
        VEH_AIRCRAFT => {
            // Not when flying, taking off or landing.
            if (STARTTAKEOFF..TERM7).contains(&v.air_state) || v.direct_descent {
                return CmdResult::error(ERR_AIRCRAFT_IS_IN_FLIGHT);
            }
        }
        _ => return CmdResult::cmd_error(),
    }
    if evaluate_callback && !cb!(h.start_stop_allowed(h.ctx)) {
        return CmdResult::context_error();
    }
    CmdResult::ok(0)
}

/// The checks of `CmdSellVehicle`, of the front vehicle.
pub fn sell_checks(front: &VehicleView, h: &VehicleCheckHost) -> CmdResult {
    if !cb!(h.check_ownership(h.ctx, front.owner)) {
        return CmdResult::context_error();
    }
    if front.crashed {
        return CmdResult::error(ERR_VEHICLE_IS_DESTROYED);
    }
    if !front.stopped_in_depot {
        return CmdResult::error(ERR_MUST_BE_STOPPED_INSIDE_DEPOT);
    }
    CmdResult::ok(0)
}

/// The parameters of the checks of `CmdRefitVehicle`.
#[repr(C)]
pub struct RefitChecks {
    /// Whether the vehicle is the front one, and a free wagon (autoreplace).
    pub is_front: bool,
    pub free_wagon: bool,
    pub query_cost: bool,
    pub auto_refit: bool,
    /// The front vehicle is loading.
    pub loading: bool,
    pub new_cargo: u8,
}

/// The checks of `CmdRefitVehicle`.
pub fn refit_checks(front: &VehicleView, p: &RefitChecks, h: &VehicleCheckHost) -> CmdResult {
    if !cb!(h.check_ownership(h.ctx, front.owner)) {
        return CmdResult::context_error();
    }
    // No refit of shadows and such.
    if !p.is_front && (front.vtype == VEH_SHIP || front.vtype == VEH_AIRCRAFT) {
        return CmdResult::cmd_error();
    }
    // Automatic refits while loading, others in depots.
    if !p.query_cost && !p.free_wagon && (!p.auto_refit || !p.loading) && !front.stopped_in_depot {
        return CmdResult::error(ERR_MUST_BE_STOPPED_INSIDE_DEPOT);
    }
    if front.crashed {
        return CmdResult::error(ERR_VEHICLE_IS_DESTROYED);
    }
    if p.new_cargo as usize >= NUM_CARGO {
        return CmdResult::cmd_error();
    }
    CmdResult::ok(0)
}

/// A vehicle of the chain to refit.
#[repr(C)]
pub struct RefitPart {
    /// A train wagon which is not to be refitted.
    pub skip: bool,
    pub articulated: bool,
    pub can_carry: bool,
    /// The engine can be refitted to the new cargo, and refitted automatically.
    pub refittable_to: bool,
    pub auto_refit: bool,
    pub cargo_type: u8,
    /// Its capacity, and the mail capacity of an aircraft.
    pub cargo_cap: u32,
    pub mail_cap: u32,
}

/// The C++ parts of refitting.
#[repr(C)]
pub struct RefitHost {
    pub ctx: *mut c_void,
    /// The capacity of a part, refitted to the new cargo and subtype when `refit`; the mail capacity in `mail`.
    pub capacity: unsafe extern "C" fn(ctx: *mut c_void, part: u32, refit: bool, subtype: u8, mail: *mut u16) -> u32,
    /// `GetBestFittingSubType` for the new cargo.
    pub best_subtype: unsafe extern "C" fn(ctx: *mut c_void, part: u32) -> u8,
    /// `GetRefitCost`, and whether automatic refitting is allowed.
    pub refit_cost: unsafe extern "C" fn(ctx: *mut c_void, part: u32, subtype: u8, allowed: *mut bool) -> i64,
    /// Refit a part.
    pub store: unsafe extern "C" fn(ctx: *mut c_void, part: u32, capacity: u32, mail: u32, subtype: u8),
}

/// The parameters and results of refitting a vehicle chain.
#[repr(C)]
pub struct Refit {
    pub parts: *const RefitPart,
    pub count: u32,
    pub new_cargo: u8,
    pub new_subtype: u8,
    pub auto_refit: bool,
    pub query_cost: bool,
    pub execute: bool,
    /// `GetCargoTypeByLabel(CT_MAIL)`.
    pub mail_cargo: u8,
    /// Out: the total and mail capacities, and the capacity of each cargo.
    pub capacity: u32,
    pub mail_capacity: u32,
    pub capacities: [u32; NUM_CARGO],
}

/// `RefitVehicle`: the cost of refitting the parts.
pub fn refit_vehicle(p: &mut Refit, h: &RefitHost) -> i64 {
    let ctx = h.ctx;
    let parts = unsafe { std::slice::from_raw_parts(p.parts, p.count as usize) };
    let mut cost: i64 = 0;
    let mut total: u32 = 0;
    let mut total_mail: u32 = 0;
    p.capacities = [0; NUM_CARGO];
    let mut results = Vec::new();
    let mut subtype = p.new_subtype;
    for (i, part) in parts.iter().enumerate() {
        let i = i as u32;
        // Every vehicle gets the requested subtype.
        if !part.articulated {
            subtype = p.new_subtype;
        }
        if part.skip || !part.can_carry {
            continue;
        }
        // Count the capacity of vehicles which are not refitted if the cargo matches.
        let refittable = part.refittable_to && (!p.auto_refit || part.auto_refit);
        if !refittable && part.cargo_type != p.new_cargo {
            let mut mail = 0;
            let amount = cb!(h.capacity(ctx, i, false, 0, &mut mail));
            if amount > 0 {
                p.capacities[part.cargo_type as usize] = p.capacities[part.cargo_type as usize].wrapping_add(amount);
            }
            continue;
        }
        if subtype == 0xFF {
            subtype = cb!(h.best_subtype(ctx, i));
        }
        let mut mail: u16 = 0;
        let amount = cb!(h.capacity(ctx, i, refittable, subtype, &mut mail));
        total = total.wrapping_add(amount);
        total_mail = total_mail.wrapping_add(mail as u32);
        p.capacities[p.new_cargo as usize] = p.capacities[p.new_cargo as usize].wrapping_add(amount);
        if p.mail_cargo != INVALID_CARGO {
            p.capacities[p.mail_cargo as usize] = p.capacities[p.mail_cargo as usize].wrapping_add(mail as u32);
        }
        if !refittable {
            continue;
        }
        let mut allowed = false;
        let c = cb!(h.refit_cost(ctx, i, subtype, &mut allowed));
        if p.auto_refit && !p.query_cost && !allowed {
            // No automatic refit: take the capacity off again, but count the old one if the cargo matches.
            total = total.wrapping_sub(amount);
            total_mail = total_mail.wrapping_sub(mail as u32);
            if part.cargo_type == p.new_cargo {
                total = total.wrapping_add(part.cargo_cap);
                total_mail = total_mail.wrapping_add(part.mail_cap);
            }
            continue;
        }
        cost = cost.saturating_add(c);
        // Refit later, so that the capacities and costs are the same when testing and executing.
        results.push((i, amount, mail as u32, subtype));
    }
    if p.execute {
        for (i, capacity, mail, subtype) in results {
            cb!(h.store(ctx, i, capacity, mail, subtype));
        }
    }
    p.capacity = total;
    p.mail_capacity = total_mail;
    cost
}

/// The number of vehicles of a new vehicle (`CmdBuildVehicle`): multiheaded trains and articulated parts, the
/// shadow and rotor of aircraft.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_new_vehicle_parts(vtype: u8, multihead: bool, articulated: u32, ctol: bool) -> u32 {
    match vtype {
        VEH_TRAIN => 1 + multihead as u32 + articulated,
        VEH_ROAD => 1 + articulated,
        VEH_SHIP => 1,
        _ => {
            if ctol {
                2
            } else {
                3
            }
        }
    }
}

/// `CloneVehicleName`: the name with the next free number at its end.
pub fn clone_vehicle_name(src: &str, h: &VehicleCheckHost) -> Option<String> {
    let bytes = src.as_bytes();
    // The first digit of the last group of digits.
    let mut pos = bytes.len();
    while pos > 0 && bytes[pos - 1].is_ascii_digit() {
        pos -= 1;
    }
    let (prefix, mut num, padding) = if pos == bytes.len() {
        // No digits at the end: start at 2.
        (format!("{src} "), 2i64, 0usize)
    } else {
        let digits = &src[pos..];
        (src[..pos].to_string(), digits.parse::<i64>().unwrap_or(0) + 1, digits.len())
    };
    for _ in 0..1000 {
        let name = format!("{prefix}{num:0padding$}");
        if cb!(h.unique_name(name.as_ptr(), name.len())) {
            return Some(name);
        }
        num += 1;
    }
    None
}

/// The checks of `CmdRenameVehicle` after the vehicle checks.
pub fn rename_checks(name: &str, auto_replace: bool, h: &VehicleCheckHost) -> CmdResult {
    if name.is_empty() {
        return CmdResult::ok(0);
    }
    if name.chars().count() >= MAX_LENGTH_VEHICLE_NAME_CHARS {
        return CmdResult::cmd_error();
    }
    if !auto_replace && !cb!(h.unique_name(name.as_ptr(), name.len())) {
        return CmdResult::error(ERR_NAME_MUST_BE_UNIQUE);
    }
    CmdResult::ok(0)
}

/// `GetServiceIntervalClamped`.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_service_interval_clamped(interval: i32, percent: bool, minutes: bool) -> u16 {
    let (min, max) = if percent {
        SERVINT_PERCENT
    } else if minutes {
        SERVINT_MINUTES
    } else {
        SERVINT_DAYS
    };
    interval.clamp(min as i32, max as i32) as u16
}

/// The C++ parts of the commands on many vehicles; `act` runs the command on the i-th vehicle, with its cost.
#[repr(C)]
pub struct MassHost {
    pub ctx: *mut c_void,
    pub act: unsafe extern "C" fn(ctx: *mut c_void, i: u32, cost: *mut i64) -> bool,
}

/// The kinds of commands on many vehicles.
pub const MASS_SELL: u8 = 0;
pub const MASS_SEND_TO_DEPOT: u8 = 1;
pub const MASS_AUTOREPLACE: u8 = 2;
pub const MASS_START_STOP: u8 = 3;

/// The loops of `CmdDepotSellAllVehicles`, `SendAllVehiclesToDepot`, `CmdDepotMassAutoReplace` and
/// `CmdMassStartStopVehicle`; `eligible` tells which vehicles are concerned (in the depot, started or stopped).
pub fn mass_command(kind: u8, eligible: &[bool], execute: bool, h: &MassHost) -> CmdResult {
    let mut cost: i64 = 0;
    let mut had_success = false;
    let mut had_error = false;
    for (i, &ok) in eligible.iter().enumerate() {
        if !ok {
            continue;
        }
        let mut c = 0;
        if cb!(h.act(h.ctx, i as u32, &mut c)) {
            had_success = true;
            cost = cost.saturating_add(c);
            // Sending to depots is tested with one vehicle.
            if kind == MASS_SEND_TO_DEPOT && !execute {
                break;
            }
        } else {
            had_error = true;
        }
    }
    match kind {
        MASS_SELL => {
            if had_success {
                CmdResult::ok(cost)
            } else if had_error {
                CmdResult::context_error()
            } else {
                CmdResult::cmd_error()
            }
        }
        MASS_SEND_TO_DEPOT => {
            if had_success {
                CmdResult::ok(0)
            } else {
                CmdResult::cmd_error()
            }
        }
        MASS_AUTOREPLACE => CmdResult::ok(cost),
        _ => CmdResult::ok(0),
    }
}

/// The C ABI of the vehicle commands.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_start_stop_checks(v: *const VehicleView, evaluate_callback: bool, h: *const VehicleCheckHost) -> CmdResult {
        unsafe { start_stop_checks(&*v, evaluate_callback, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_sell_checks(front: *const VehicleView, h: *const VehicleCheckHost) -> CmdResult {
        unsafe { sell_checks(&*front, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_refit_checks(front: *const VehicleView, p: *const RefitChecks, h: *const VehicleCheckHost) -> CmdResult {
        unsafe { refit_checks(&*front, &*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_refit_vehicle(p: *mut Refit, h: *const RefitHost) -> i64 {
        unsafe { refit_vehicle(&mut *p, &*h) }
    }

    /// The name of a cloned vehicle in `out` (of `cap` bytes); its length, 0 without a free name.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_clone_vehicle_name(src: *const u8, len: usize, out: *mut u8, cap: usize, h: *const VehicleCheckHost) -> usize {
        let src = unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(src, len)) };
        match clone_vehicle_name(src, unsafe { &*h }) {
            Some(name) if name.len() <= cap => {
                unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), out, name.len()) };
                name.len()
            }
            _ => 0,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_rename_checks(name: *const u8, len: usize, auto_replace: bool, h: *const VehicleCheckHost) -> CmdResult {
        let name = unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(name, len)) };
        rename_checks(name, auto_replace, unsafe { &*h })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_mass_command(kind: u8, eligible: *const bool, count: u32, execute: bool, h: *const MassHost) -> CmdResult {
        let eligible = unsafe { std::slice::from_raw_parts(eligible, count as usize) };
        mass_command(kind, eligible, execute, unsafe { &*h })
    }
}
