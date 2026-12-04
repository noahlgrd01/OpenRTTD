/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of building and removing objects (`src/object_cmd.cpp`): the land checks of `CmdBuildObject`, the area of
//! `CmdBuildObjectArea` and the checks and costs of `ClearTile_Object`. Object specs, NewGRF callbacks, the object
//! pool, sub-commands, company headquarters, statues and the building itself are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use crate::map::MapState;
use std::ffi::c_void;

/// The error messages of the object commands, translated by C++.
pub const ERR_CAN_T_BUILD_ON_WATER: u8 = 1;
pub const ERR_TOO_CLOSE_TO_EDGE_OF_MAP: u8 = 2;
pub const ERR_MUST_BE_BUILT_ON_WATER: u8 = 3;
pub const ERR_MUST_DEMOLISH_BRIDGE_FIRST: u8 = 4;
pub const ERR_FLAT_LAND_REQUIRED: u8 = 5;
pub const ERR_YOU_ALREADY_OWN_IT: u8 = 6;
pub const ERR_ALREADY_BUILT: u8 = 7;
pub const ERR_BUILD_OBJECT_LIMIT_REACHED: u8 = 8;
pub const ERR_COMPANY_HEADQUARTERS_IN: u8 = 9;
pub const ERR_OBJECT_IN_THE_WAY: u8 = 10;

/// The kinds of objects with their own rules.
pub const KIND_FLAT: u8 = 0;
pub const KIND_OWNED_LAND: u8 = 1;
pub const KIND_HQ: u8 = 2;
pub const KIND_STATUE: u8 = 3;
pub const KIND_NEWGRF: u8 = 4;

/// How a sub-command clears land: with the command flags, without `NoWater` and `Execute`, without `Execute`, or
/// without `NoWater`.
pub const CLEAR_FLAGS: u8 = 0;
pub const CLEAR_TEST_KEEP_WATER: u8 = 1;
pub const CLEAR_TEST: u8 = 2;
pub const CLEAR_KEEP_WATER: u8 = 3;

/// `OWNER_NONE`, `OWNER_WATER` and `OWNER_TOWN`.
const OWNER_TOWN: u8 = 0x0F;
const OWNER_NONE: u8 = 0x10;
const OWNER_WATER: u8 = 0x11;

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// The C++ parts of building objects. The checks which add to the cost keep the first error in the context, as
/// `CommandCost::AddCost` does, and return whether they succeeded.
#[repr(C)]
pub struct ObjectHost {
    pub ctx: *mut c_void,
    /// `HasTileWaterGround(tile)`.
    pub has_water_ground: unsafe extern "C" fn(tile: u32) -> bool,
    /// Clear the land with `Command<Commands::LandscapeClear>`, the flags given by `mode`; its cost in `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, mode: u8, cost: *mut i64) -> bool,
    /// `CheckOwnership(owner, tile)` and `EnsureNoVehicleOnGround(tile)`.
    pub check_ownership: unsafe extern "C" fn(ctx: *mut c_void, owner: u8, tile: u32) -> bool,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// The slope check of a tile: the NewGRF callback, or `CheckBuildableTile` with its cost in `cost`. 0 when it
    /// succeeded, 1 when `CheckBuildableTile` failed, 2 when the callback refused the slope.
    pub slope_check: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, allowed_z: *mut i32, cost: *mut i64) -> u8,
    /// Whether a tile is an object of the given kind of the current company.
    pub own_object: unsafe extern "C" fn(tile: u32, kind: u8) -> bool,
    /// The error "bridge too low", with the missing height levels.
    pub bridge_too_low: unsafe extern "C" fn(ctx: *mut c_void, levels: i32),
    /// Remove the old headquarters of the company, with its cost in `cost`, and remember the new location.
    pub relocate_hq: unsafe extern "C" fn(ctx: *mut c_void, cost: *mut i64) -> bool,
    /// Build the object, using `size` tiles of the build limit.
    pub build: unsafe extern "C" fn(ctx: *mut c_void, size: u32),
}

/// The parameters of building an object.
#[repr(C)]
pub struct ObjectBuild {
    pub tile: u32,
    /// The tiles of the object.
    pub tiles: *const u32,
    pub count: u32,
    pub kind: u8,
    /// `ObjectFlag::BuiltOnWater` or `ObjectFlag::NotOnLand`; not `ObjectFlag::NotOnLand`;
    /// `ObjectFlag::AllowUnderBridge`.
    pub allow_water: bool,
    pub allow_ground: bool,
    pub allow_under_bridge: bool,
    pub height: i32,
    pub company: u8,
    pub freeform_edges: bool,
    pub execute: bool,
    /// The location of the headquarters of the company, `u32::MAX` without.
    pub hq_location: u32,
    /// Whether the company exists, and its build limit.
    pub has_company: bool,
    pub limit: u32,
    /// `spec->GetBuildCost()`.
    pub build_cost: i64,
}

/// `CmdBuildObject` after the object spec checks.
pub fn build_object(p: &ObjectBuild, h: &ObjectHost) -> CmdResult {
    let ctx = h.ctx;
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let mut cost: i64 = 0;
    let mut failed = false;
    let clear = |t: u32, mode: u8, cost: &mut i64, failed: &mut bool| {
        let mut c = 0;
        if !cb!(h.landscape_clear(ctx, t, mode, &mut c)) {
            *failed = true;
        }
        *cost = cost.saturating_add(c);
    };

    if p.kind == KIND_OWNED_LAND {
        // Owned land can be placed on any slope.
        clear(p.tile, CLEAR_FLAGS, &mut cost, &mut failed);
    } else {
        // Check the surface without clearing it yet, for the NewGRF callbacks.
        for &t in tiles {
            if cb!(h.has_water_ground(t)) {
                if !p.allow_water {
                    return CmdResult::error(ERR_CAN_T_BUILD_ON_WATER);
                }
                let m = map();
                if !m.is_water_tile(t) {
                    // Clear other tiles but leave the water.
                    clear(t, CLEAR_TEST_KEEP_WATER, &mut cost, &mut failed);
                } else {
                    // Not on water of another company.
                    let o = m.tile_owner(t);
                    if o != OWNER_NONE && o != OWNER_WATER && !cb!(h.check_ownership(ctx, o, t)) {
                        failed = true;
                    }
                    if !p.freeform_edges {
                        let (x, y) = (m.tile_x(t), m.tile_y(t));
                        if !(1..m.max_x() - 1).contains(&x) || !(1..m.max_y() - 1).contains(&y) {
                            return CmdResult::error(ERR_TOO_CLOSE_TO_EDGE_OF_MAP);
                        }
                    }
                    if !cb!(h.no_vehicle(ctx, t)) {
                        failed = true;
                    }
                }
            } else {
                if !p.allow_ground {
                    return CmdResult::error(ERR_MUST_BE_BUILT_ON_WATER);
                }
                // Headquarters may be relocated partly on themselves.
                if !(p.kind == KIND_HQ && cb!(h.own_object(t, KIND_HQ))) {
                    clear(t, CLEAR_TEST, &mut cost, &mut failed);
                }
            }
        }

        // The slope of the surface.
        let (slope, z) = map().tile_slope_z(p.tile);
        let mut allowed_z = z + (slope != 0) as i32;
        for &t in tiles {
            let mut c = 0;
            match cb!(h.slope_check(ctx, t, &mut allowed_z, &mut c)) {
                0 => {}
                1 => failed = true,
                _ => return CmdResult::context_error(),
            }
            cost = cost.saturating_add(c);
        }

        if p.execute {
            // Clear the land, the checks are done.
            for &t in tiles {
                if cb!(h.has_water_ground(t)) {
                    if !map().is_water_tile(t) {
                        let mut c = 0;
                        cb!(h.landscape_clear(ctx, t, CLEAR_KEEP_WATER, &mut c));
                    }
                } else {
                    let mut c = 0;
                    cb!(h.landscape_clear(ctx, t, CLEAR_FLAGS, &mut c));
                }
            }
        }
    }
    if failed {
        return CmdResult::context_error();
    }

    // The bridges above.
    for &t in tiles {
        let m = map();
        if m.is_bridge_above(t) {
            if !p.allow_under_bridge {
                return CmdResult::error(ERR_MUST_DEMOLISH_BRIDGE_FIRST);
            }
            let missing = m.bridge_height_missing(t, t, p.height);
            if missing > 0 {
                cb!(h.bridge_too_low(ctx, missing));
                return CmdResult::context_error();
            }
        }
    }

    let mut size = 1;
    match p.kind {
        KIND_FLAT => {
            if map().tile_flat_height(p.tile).is_none() {
                return CmdResult::error(ERR_FLAT_LAND_REQUIRED);
            }
        }
        KIND_OWNED_LAND => {
            if cb!(h.own_object(p.tile, KIND_OWNED_LAND)) {
                return CmdResult::error(ERR_YOU_ALREADY_OWN_IT);
            }
        }
        KIND_HQ => {
            if p.hq_location != u32::MAX && p.hq_location == p.tile {
                return CmdResult::error(ERR_ALREADY_BUILT);
            }
            let mut c = 0;
            if !cb!(h.relocate_hq(ctx, &mut c)) {
                failed = true;
            }
            cost = cost.saturating_add(c);
        }
        // Statues are never built this way.
        KIND_STATUE => return CmdResult::cmd_error(),
        _ => size = p.count,
    }

    // The build limit of the company.
    if p.has_company && p.limit < size {
        return CmdResult::error(ERR_BUILD_OBJECT_LIMIT_REACHED);
    }
    if p.execute {
        cb!(h.build(ctx, size));
    }
    cost = cost.saturating_add(p.build_cost.saturating_mul(size as i64));
    if failed { CmdResult::context_error() } else { CmdResult::ok(cost) }
}

/// The C++ parts of building objects in an area.
#[repr(C)]
pub struct ObjectAreaHost {
    pub ctx: *mut c_void,
    /// Test building an object on a tile, with its cost; the error of the last failure is kept in the context.
    pub test: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
    /// Build an object on a tile.
    pub build: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
}

/// The parameters of building objects in an area.
#[repr(C)]
pub struct ObjectArea {
    pub tiles: *const u32,
    pub count: u32,
    pub execute: bool,
    pub has_company: bool,
    /// The build limit of the company.
    pub limit: i32,
    /// `GetAvailableMoneyForCommand()`.
    pub money: i64,
}

/// `CmdBuildObjectArea` after validating the parameters.
pub fn build_object_area(p: &ObjectArea, h: &ObjectAreaHost) -> CmdResult {
    let ctx = h.ctx;
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let mut money = p.money;
    let mut cost: i64 = 0;
    let mut had_success = false;
    let mut had_error = false;
    let mut limit = p.limit;
    for &t in tiles {
        let mut c = 0;
        let ok = cb!(h.test(ctx, t, &mut c));
        // Stop at the build limit.
        if p.has_company {
            let reached = limit <= 0;
            limit -= 1;
            if reached {
                break;
            }
        }
        if !ok {
            had_error = true;
            continue;
        }
        had_success = true;
        if p.execute {
            money = money.saturating_sub(c);
            // Stop without money.
            if c > 0 && money < 0 {
                break;
            }
            cb!(h.build(ctx, t));
        }
        cost = cost.saturating_add(c);
    }
    if had_success {
        CmdResult::ok(cost)
    } else if had_error {
        CmdResult::context_error()
    } else {
        CmdResult::cmd_error()
    }
}

/// The C++ parts of clearing objects.
#[repr(C)]
pub struct ObjectClearHost {
    pub ctx: *mut c_void,
    /// `CheckTileOwnership(tile)`.
    pub check_tile_ownership: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// Clear the headquarters of their company: the cost of relocating them.
    pub clear_hq: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> i64,
    /// Clear the statue of its town.
    pub clear_statue: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// Remember the cleared area, and clear the object when executing.
    pub clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
}

/// The parameters of clearing an object.
#[repr(C)]
pub struct ObjectClear {
    pub tile: u32,
    /// The size of the object.
    pub area: u32,
    pub kind: u8,
    /// `spec->GetClearCost()`.
    pub clear_cost: i64,
    /// `ObjectFlag::ClearIncome`, `ObjectFlag::Autoremove`, `ObjectFlag::CannotRemove`, `ObjectFlag::BuiltOnWater` or
    /// `ObjectFlag::NotOnLand`.
    pub clear_income: bool,
    pub autoremove: bool,
    pub cannot_remove: bool,
    pub on_water_spec: bool,
    pub company: u8,
    pub execute: bool,
    pub auto_: bool,
    pub no_water: bool,
    /// `IsTileOnWater(tile)`.
    pub on_water: bool,
    pub editor: bool,
    pub magic_bulldozer: bool,
}

/// `ClearTile_Object`.
pub fn clear_object(p: &ObjectClear, h: &ObjectClearHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let mut cost = p.clear_cost.saturating_mul(p.area as i64) / 5;
    // Some objects give an income.
    if p.clear_income {
        cost = cost.saturating_mul(-1);
    }
    // Towns can't remove objects.
    if p.company == OWNER_TOWN {
        return CmdResult::cmd_error();
    }
    // Water can remove everything but objects buildable on water.
    if p.company != OWNER_WATER {
        if p.no_water && p.on_water {
            // Treat an object on water as water.
            return CmdResult::error(ERR_CAN_T_BUILD_ON_WATER);
        } else if !p.autoremove && p.auto_ {
            // No removal by overbuilding.
            return CmdResult::error(if p.kind == KIND_HQ { ERR_COMPANY_HEADQUARTERS_IN } else { ERR_OBJECT_IN_THE_WAY });
        } else if p.editor {
            // No further limitations in the editor.
        } else if map().tile_owner(tile) == OWNER_NONE {
            // Unremovable objects of nobody only go with the magic bulldozer.
            if !p.magic_bulldozer && p.cannot_remove {
                return CmdResult::cmd_error();
            }
        } else if !cb!(h.check_tile_ownership(ctx, tile)) {
            return CmdResult::context_error();
        } else if p.cannot_remove && !p.autoremove {
            if !p.magic_bulldozer {
                if p.kind == KIND_HQ {
                    return CmdResult::error(ERR_COMPANY_HEADQUARTERS_IN);
                }
                return CmdResult::cmd_error();
            }
            // Removing with the cheat costs more.
            cost = cost.saturating_mul(25);
        }
    } else if p.on_water_spec {
        return CmdResult::cmd_error();
    }

    match p.kind {
        // The cost of relocating headquarters: 1% of the company value.
        KIND_HQ => cost = cb!(h.clear_hq(ctx, tile)),
        KIND_STATUE if p.execute => cb!(h.clear_statue(ctx, tile)),
        _ => {}
    }
    cb!(h.clear(ctx, tile));
    CmdResult::ok(cost)
}

/// The C ABI of the object commands.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_object(p: *const ObjectBuild, h: *const ObjectHost) -> CmdResult {
        unsafe { build_object(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_object_area(p: *const ObjectArea, h: *const ObjectAreaHost) -> CmdResult {
        unsafe { build_object_area(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_clear_object(p: *const ObjectClear, h: *const ObjectClearHost) -> CmdResult {
        unsafe { clear_object(&*p, &*h) }
    }
}
