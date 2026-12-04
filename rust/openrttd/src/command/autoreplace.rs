/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the decisions of autoreplace (`src/autoreplace_cmd.cpp`): whether an engine may replace another
//! (`CheckAutoreplaceValidity`), the cargo of the replacement (`GetNewCargoTypeForReplace`) and the refit orders
//! it keeps (`VerifyAutoreplaceRefitForOrders`, `GetIncompatibleRefitOrderIdForAutoreplace`), the engine of the
//! replacement (`GetNewEngineType`) and the checks of `CmdAutoreplaceVehicle` and `CmdSetAutoReplace`. Engines,
//! vehicles, refit masks, building and moving the vehicles are C++.

use super::CmdResult;
use std::ffi::c_void;

/// `VehicleType`.
const VEH_TRAIN: u8 = 0;
const VEH_ROAD: u8 = 1;
const VEH_AIRCRAFT: u8 = 3;
/// `INVALID_ENGINE`.
pub const INVALID_ENGINE: u16 = 0xFFFF;
/// `CARGO_NO_REFIT` and `INVALID_CARGO`.
pub const CARGO_NO_REFIT: u8 = 0xFE;
pub const INVALID_CARGO: u8 = 0xFF;
/// `ALL_GROUP` and `DEFAULT_GROUP`.
const ALL_GROUP: u16 = 0xFFFD;
const DEFAULT_GROUP: u16 = 0xFFFE;

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// What autoreplace needs to know of an engine.
#[repr(C)]
pub struct ReplaceEngine {
    pub vtype: u8,
    /// Trains: all rail types compatible with its rail types, and whether it is a wagon.
    pub compatible_railtypes: u64,
    pub wagon: bool,
    /// Road vehicles: the powered road types of its road type, and whether it is a tram.
    pub powered_roadtypes: u64,
    pub tram: bool,
    /// Aircraft: whether it is an aeroplane (`AIR_CTOL`).
    pub ctol: bool,
}

/// `EnginesHaveCargoInCommon`, with the cargoes the engines can carry, refitting included.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_engines_have_cargo_in_common(a: u64, b: u64) -> bool {
    a == 0 || b == 0 || a & b != 0
}

/// `CheckAutoreplaceValidity` before the cargoes (`rttd_engines_have_cargo_in_common`).
pub fn autoreplace_valid(from: &ReplaceEngine, to: &ReplaceEngine, buildable: bool) -> bool {
    if !buildable {
        return false;
    }
    match from.vtype {
        VEH_TRAIN => {
            // Compatible rail types, and no wagons for engines or the other way round.
            if from.compatible_railtypes & to.compatible_railtypes == 0 || from.wagon != to.wagon {
                return false;
            }
        }
        VEH_ROAD => {
            // Compatible road types, and no trams for road vehicles or the other way round.
            if from.powered_roadtypes & to.powered_roadtypes == 0 || from.tram != to.tram {
                return false;
            }
        }
        // No helicopters for aeroplanes or the other way round.
        VEH_AIRCRAFT if from.ctol != to.ctol => return false,
        _ => {}
    }
    true
}

/// An order of the replaced vehicle.
#[repr(C)]
pub struct RefitOrder {
    pub is_refit: bool,
    pub is_auto: bool,
    pub cargo: u8,
}

/// `CargoTypes::Test`; like the C++ shift on x86, the bit number is taken modulo 64 (`CARGO_AUTO_REFIT` in refit
/// orders).
fn has_cargo(mask: u64, cargo: u8) -> bool {
    mask >> (cargo & 63) & 1 != 0
}

/// `VerifyAutoreplaceRefitForOrders`: whether the refit orders which applied to the old engine apply to the new one.
pub fn verify_refit_orders(orders: &[RefitOrder], old_mask: u64, new_mask: u64) -> bool {
    orders.iter().filter(|o| o.is_refit && !o.is_auto && has_cargo(old_mask, o.cargo)).all(|o| has_cargo(new_mask, o.cargo))
}

/// `GetIncompatibleRefitOrderIdForAutoreplace`: the first refit order the new engine cannot follow, or -1.
pub fn incompatible_refit_order(orders: &[RefitOrder], new_mask: u64) -> i32 {
    orders.iter().position(|o| o.is_refit && !has_cargo(new_mask, o.cargo)).map_or(-1, |i| i as i32)
}

/// A vehicle of the train of the replaced vehicle.
#[repr(C)]
pub struct ChainPart {
    pub can_carry: bool,
    pub cargo_type: u8,
}

/// The parameters of `GetNewCargoTypeForReplace`.
#[repr(C)]
pub struct NewCargo {
    /// The cargoes the new engine can carry in any of its parts, and in all of them.
    pub union_mask: u64,
    pub available: u64,
    /// The cargoes of the old vehicle, and its cargo when it has one only.
    pub cargo_mask: u64,
    pub cargo_type: u8,
    /// The default cargoes of the parts of the new engine.
    pub default_cargoes: u64,
    pub is_train: bool,
    pub part_of_chain: bool,
    /// The train of the old vehicle.
    pub chain: *const ChainPart,
    pub chain_count: u32,
}

/// The C++ part of `GetNewCargoTypeForReplace`.
#[repr(C)]
pub struct NewCargoHost {
    pub ctx: *mut c_void,
    /// `VerifyAutoreplaceRefitForOrders`.
    pub verify_orders: unsafe extern "C" fn(ctx: *mut c_void) -> bool,
}

/// `GetNewCargoTypeForReplace`: the cargo to refit the replacement to, `CARGO_NO_REFIT` or `INVALID_CARGO`.
pub fn new_cargo_type(p: &NewCargo, h: &NewCargoHost) -> u8 {
    // No refit of engines without capacity.
    if p.union_mask == 0 {
        return CARGO_NO_REFIT;
    }
    if p.cargo_mask.count_ones() > 1 {
        // Mixed cargoes cannot be refitted automatically, unless the new engine carries them by default.
        return if p.cargo_mask & p.default_cargoes == p.cargo_mask { CARGO_NO_REFIT } else { INVALID_CARGO };
    }
    if p.cargo_type == INVALID_CARGO {
        // Vehicles without capacity are replaced by anything.
        if !p.is_train || !p.part_of_chain {
            return CARGO_NO_REFIT;
        }
        // The new engine carries the first cargo of the train it can.
        let chain = unsafe { std::slice::from_raw_parts(p.chain, p.chain_count as usize) };
        return chain.iter().find(|v| v.can_carry && has_cargo(p.available, v.cargo_type)).map_or(CARGO_NO_REFIT, |v| v.cargo_type);
    }
    if !has_cargo(p.available, p.cargo_type) {
        return INVALID_CARGO;
    }
    // Refit orders must keep their effect.
    if p.part_of_chain && !cb!(h.verify_orders(h.ctx)) {
        return INVALID_CARGO;
    }
    p.cargo_type
}

/// The parameters of `GetNewEngineType`.
#[repr(C)]
pub struct NewEngine {
    pub rear_dualheaded: bool,
    /// The engine of the replacement rule, `INVALID_ENGINE` without, and whether it applies to old vehicles only.
    pub renew_to: u16,
    pub replace_when_old: bool,
    pub always_replace: bool,
    /// The engine of the vehicle.
    pub engine: u16,
}

/// The C++ parts of `GetNewEngineType`.
#[repr(C)]
pub struct NewEngineHost {
    pub ctx: *mut c_void,
    /// `NeedsAutorenewing(c, use_renew_setting)`.
    pub needs_autorenewing: unsafe extern "C" fn(ctx: *mut c_void, use_renew_setting: bool) -> bool,
    /// `IsEngineBuildable(e, v->type, _current_company)`.
    pub buildable: unsafe extern "C" fn(ctx: *mut c_void, e: u16) -> bool,
}

/// `GetNewEngineType`: the engine of the replacement in `out` (`INVALID_ENGINE` for none); false when the engine
/// to build is not available.
pub fn new_engine_type(p: &NewEngine, h: &NewEngineHost, out: &mut u16) -> bool {
    let ctx = h.ctx;
    *out = INVALID_ENGINE;
    // The rear ends of multiheaded trains are built with the front ones.
    if p.rear_dualheaded {
        return true;
    }
    let mut e = p.renew_to;
    if !p.always_replace && p.replace_when_old && !cb!(h.needs_autorenewing(ctx, false)) {
        e = INVALID_ENGINE;
    }
    *out = e;
    // Replace when the engine is available.
    if e != INVALID_ENGINE && cb!(h.buildable(ctx, e)) {
        return true;
    }
    // Renew when needed.
    if cb!(h.needs_autorenewing(ctx, true)) {
        e = p.engine;
        *out = e;
    }
    e == INVALID_ENGINE || cb!(h.buildable(ctx, e))
}

/// What the checks of `CmdAutoreplaceVehicle` need to know of the vehicle.
#[repr(C)]
pub struct AutoreplaceVehicle {
    pub crashed: bool,
    pub is_train: bool,
    pub articulated: bool,
    pub rear_dualheaded: bool,
    pub front_engine: bool,
    /// The first vehicle of the chain is a front engine.
    pub first_front_engine: bool,
    pub primary: bool,
    pub chain_in_depot: bool,
    /// Out: a free wagon is replaced on its own.
    pub free_wagon: bool,
}

/// The checks of `CmdAutoreplaceVehicle` after the ownership.
pub fn autoreplace_checks(v: &mut AutoreplaceVehicle) -> CmdResult {
    v.free_wagon = false;
    if v.crashed {
        return CmdResult::cmd_error();
    }
    if v.is_train {
        if v.articulated || v.rear_dualheaded {
            return CmdResult::cmd_error();
        }
        v.free_wagon = !v.front_engine;
        if v.free_wagon && v.first_front_engine {
            return CmdResult::cmd_error();
        }
    } else if !v.primary {
        return CmdResult::cmd_error();
    }
    if !v.chain_in_depot {
        return CmdResult::cmd_error();
    }
    CmdResult::ok(0)
}

/// The parameters of the checks of `CmdSetAutoReplace`.
#[repr(C)]
pub struct SetAutoReplace {
    pub group: u16,
    /// The group exists, its owner and vehicle type.
    pub group_valid: bool,
    pub group_owner: u8,
    pub group_vtype: u8,
    pub company: u8,
    pub old_valid: bool,
    pub old_vtype: u8,
    pub new_engine: u16,
    pub new_valid: bool,
}

/// The checks of `CmdSetAutoReplace`; `valid_replacement` is `CheckAutoreplaceValidity`.
pub fn set_autoreplace_checks(p: &SetAutoReplace, valid_replacement: impl FnOnce() -> bool) -> CmdResult {
    let group_ok = if p.group_valid { p.group_owner == p.company } else { p.group == ALL_GROUP || p.group == DEFAULT_GROUP };
    if !group_ok || !p.old_valid {
        return CmdResult::cmd_error();
    }
    if p.group_valid && p.group_vtype != p.old_vtype {
        return CmdResult::cmd_error();
    }
    if p.new_engine != INVALID_ENGINE && (!p.new_valid || !valid_replacement()) {
        return CmdResult::cmd_error();
    }
    CmdResult::ok(0)
}

/// The C ABI of autoreplace.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_autoreplace_valid(from: *const ReplaceEngine, to: *const ReplaceEngine, buildable: bool) -> bool {
        unsafe { autoreplace_valid(&*from, &*to, buildable) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_verify_refit_orders(orders: *const RefitOrder, count: u32, old_mask: u64, new_mask: u64) -> bool {
        let orders = unsafe { std::slice::from_raw_parts(orders, count as usize) };
        verify_refit_orders(orders, old_mask, new_mask)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_incompatible_refit_order(orders: *const RefitOrder, count: u32, new_mask: u64) -> i32 {
        let orders = unsafe { std::slice::from_raw_parts(orders, count as usize) };
        incompatible_refit_order(orders, new_mask)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_new_cargo_type_for_replace(p: *const NewCargo, h: *const NewCargoHost) -> u8 {
        unsafe { new_cargo_type(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_new_engine_type(p: *const NewEngine, h: *const NewEngineHost, out: *mut u16) -> bool {
        unsafe { new_engine_type(&*p, &*h, &mut *out) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_autoreplace_checks(v: *mut AutoreplaceVehicle) -> CmdResult {
        unsafe { autoreplace_checks(&mut *v) }
    }

    /// The checks of `CmdSetAutoReplace`; `valid_replacement` is called only when needed.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_set_autoreplace_checks(
        p: *const SetAutoReplace,
        ctx: *mut c_void,
        valid_replacement: unsafe extern "C" fn(ctx: *mut c_void) -> bool,
    ) -> CmdResult {
        unsafe { set_autoreplace_checks(&*p, || valid_replacement(ctx)) }
    }
}
