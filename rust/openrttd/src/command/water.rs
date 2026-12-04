/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of building and removing water constructions (`src/water_cmd.cpp`): `CmdBuildShipDepot`,
//! `RemoveShipDepot`, `DoBuildLock`, `CmdBuildLock`, `RemoveLock`, `CmdBuildCanal` and `ClearTile_Water`. Making
//! the water tiles, depots and locks, ownership and vehicle checks, sub-commands, company infrastructure, towns
//! and redraws are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// The error messages of the water commands, translated by C++.
pub const ERR_MUST_BE_BUILT_ON_WATER: u8 = 1;
pub const ERR_SITE_UNSUITABLE: u8 = 2;
pub const ERR_LAND_SLOPED_IN_WRONG_DIRECTION: u8 = 3;
pub const ERR_TOO_CLOSE_TO_EDGE_OF_MAP: u8 = 4;
pub const ERR_FLAT_LAND_REQUIRED: u8 = 5;
pub const ERR_ALREADY_BUILT: u8 = 6;
pub const ERR_CAN_T_BUILD_ON_WATER: u8 = 7;
pub const ERR_BUILDING_MUST_BE_DEMOLISHED: u8 = 8;

/// `WaterTileType`.
const WATER_CLEAR: u8 = 0;
const WATER_COAST: u8 = 1;
const WATER_LOCK: u8 = 2;
const WATER_DEPOT: u8 = 3;
const WATER_CLEAR_ROCKS: u8 = 4;
/// `WaterClass`.
const WATER_CLASS_CANAL: u8 = 1;
const WATER_CLASS_RIVER: u8 = 2;
/// `OWNER_NONE` and `OWNER_WATER`.
const OWNER_NONE: u8 = 0x10;
const OWNER_WATER: u8 = 0x11;
/// `LOCK_DEPOT_TILE_FACTOR` and `MINIMAL_DEPOT_BRIDGE_HEIGHT`.
const LOCK_DEPOT_TILE_FACTOR: u32 = 2;
const MINIMAL_DEPOT_BRIDGE_HEIGHT: i32 = 3;
/// `GetLockPartMinimalBridgeHeight` of the middle, lower and upper parts.
const LOCK_MINIMAL_BRIDGE_HEIGHT: [i32; 3] = [2, 3, 2];

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

impl MapState {
    /// `IsWaterTile`: plain water.
    pub(crate) fn is_water_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Water) && self.water_tile_type(t) == WATER_CLEAR
    }

    /// `IsCanal` of a water tile.
    fn is_canal(&self, t: TileIndex) -> bool {
        self.water_tile_type(t) == WATER_CLEAR && self.water_class(t) == WATER_CLASS_CANAL
    }

    /// The minimal bridge height above a tile is reached: the missing height levels.
    pub(crate) fn bridge_height_missing(&self, t: TileIndex, base: TileIndex, minimal: i32) -> i32 {
        if !self.is_bridge_above(t) {
            return 0;
        }
        self.tile_max_z(base) + minimal - self.bridge_ramp_height(self.southern_bridge_end(t))
    }
}

/// `IsInclinedSlope`.
fn is_inclined_slope(s: u8) -> bool {
    matches!(s, 0x03 | 0x06 | 0x09 | 0x0C)
}

/// The C++ parts of the water commands; `ctx` is the C++ command context, which keeps the flags and the error of a
/// failed check.
#[repr(C)]
pub struct WaterHost {
    pub ctx: *mut c_void,
    /// `HasTileWaterGround(tile)`.
    pub has_water_ground: unsafe extern "C" fn(tile: u32) -> bool,
    /// `EnsureNoVehicleOnGround(tile)` and `CheckTileOwnership(tile)`.
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    pub check_tile_ownership: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// `Command<Commands::LandscapeClear>::Do(flags, tile)`, with `DoCommandFlag::Auto` when `auto_`; its cost in
    /// `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, auto_: bool, cost: *mut i64) -> bool,
    /// The error "bridge too low" for a lock or a ship depot, with the missing height levels.
    pub bridge_too_low: unsafe extern "C" fn(ctx: *mut c_void, lock: bool, levels: i32),
    /// `Depot::CanAllocateItem()`.
    pub can_allocate_depot: unsafe extern "C" fn() -> bool,
    /// Make a ship depot, with the water infrastructure added.
    pub make_ship_depot: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, tile2: u32, axis: u8, wc1: u8, wc2: u8, water: u32),
    /// Make a lock, with the water infrastructure added.
    pub make_lock: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, dir: u8, wc_lower: u8, wc_upper: u8, wc_middle: u8, water: u32),
    /// Make a canal, river or sea tile, with the infrastructure.
    pub make_water: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, wc: u8),
    /// Remove a lock (middle tile), a ship depot, plain water and coast.
    pub remove_lock: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, dir: u8),
    pub remove_ship_depot: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, tile2: u32),
    pub remove_water: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    pub remove_coast: unsafe extern "C" fn(tile: u32),
}

/// The parameters of the water commands.
#[repr(C)]
pub struct WaterCmd {
    pub tile: u32,
    /// The axis of a ship depot; the water class of canals.
    pub axis: u8,
    pub wc: u8,
    /// The tiles of a canal area, in the order of its iterator.
    pub tiles: *const u32,
    pub count: u32,
    pub execute: bool,
    /// `DoCommandFlag::Auto`, `DoCommandFlag::NoWater` and `DoCommandFlag::Bankrupt`.
    pub auto_: bool,
    pub no_water: bool,
    pub bankrupt: bool,
    pub company: u8,
    pub editor: bool,
    pub freeform_edges: bool,
    /// The prices.
    pub depot_price: i64,
    pub canal_price: i64,
    pub lock_price: i64,
    pub clear_canal_price: i64,
    pub clear_water_price: i64,
    pub clear_rough_price: i64,
    pub clear_lock_price: i64,
    pub clear_depot_price: i64,
}

/// `CmdBuildShipDepot` after validating the axis.
pub fn build_ship_depot(p: &WaterCmd, h: &WaterHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let m = map();
    let tile2 = m.tile_add_diagdir(tile, if p.axis == 0 { 2 } else { 1 });
    if !cb!(h.has_water_ground(tile)) || !cb!(h.has_water_ground(tile2)) {
        return CmdResult::error(ERR_MUST_BE_BUILT_ON_WATER);
    }
    for t in [tile, tile2] {
        let missing = map().bridge_height_missing(t, t, MINIMAL_DEPOT_BRIDGE_HEIGHT);
        if missing > 0 {
            cb!(h.bridge_too_low(ctx, false, missing));
            return CmdResult::context_error();
        }
    }
    let m = map();
    // No depots on rapids.
    if m.tile_flat_height(tile).is_none() || m.tile_flat_height(tile2).is_none() {
        return CmdResult::error(ERR_SITE_UNSUITABLE);
    }
    if !cb!(h.can_allocate_depot()) {
        return CmdResult::cmd_error();
    }
    let wc1 = m.water_class(tile);
    let wc2 = m.water_class(tile2);
    let mut cost = p.depot_price;
    for t in [tile, tile2] {
        let add_cost = !map().is_water_tile(t);
        let mut c = 0;
        if !cb!(h.landscape_clear(ctx, t, true, &mut c)) {
            return CmdResult::context_error();
        }
        if add_cost {
            cost = cost.saturating_add(c);
        }
    }
    if p.execute {
        // Clearing object tiles may leave canals already counted in the water infrastructure.
        let m = map();
        let mut water = 2 * LOCK_DEPOT_TILE_FACTOR;
        for (t, wc) in [(tile, wc1), (tile2, wc2)] {
            if wc == WATER_CLASS_CANAL && !(m.has_water_class(t) && m.water_class(t) == WATER_CLASS_CANAL && m.tile_owner(t) == p.company) {
                water += 1;
            }
        }
        cb!(h.make_ship_depot(ctx, tile, tile2, p.axis, wc1, wc2, water));
    }
    CmdResult::ok(cost)
}

/// `CmdBuildLock` with `DoBuildLock`.
pub fn build_lock(p: &WaterCmd, h: &WaterHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let m = map();
    // `GetInclinedSlopeDirection`: the uphill direction.
    let dir = match m.tile_slope_z(tile).0 {
        0x0C => 0,
        0x06 => 1,
        0x03 => 2,
        0x09 => 3,
        _ => return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION),
    };
    let lower = m.tile_add_diagdir(tile, (dir ^ 2) as usize);
    let upper = m.tile_add_diagdir(tile, dir as usize);
    // Without freeform edges, not on the edge tiles.
    if !p.freeform_edges {
        let (x, y) = (m.tile_x(lower), m.tile_y(lower));
        if !(1..m.max_x() - 1).contains(&x) || !(1..m.max_y() - 1).contains(&y) {
            return CmdResult::error(ERR_TOO_CLOSE_TO_EDGE_OF_MAP);
        }
    }

    // `DoBuildLock`.
    for t in [tile, upper, lower] {
        if !cb!(h.no_vehicle(ctx, t)) {
            return CmdResult::context_error();
        }
    }
    let wc_middle = if cb!(h.has_water_ground(tile)) { map().water_class(tile) } else { WATER_CLASS_CANAL };
    let mut cost: i64 = 0;
    let mut c = 0;
    if !cb!(h.landscape_clear(ctx, tile, false, &mut c)) {
        return CmdResult::context_error();
    }
    cost = cost.saturating_add(c);
    let mut wcs = [0u8; 2];
    for (i, t) in [lower, upper].into_iter().enumerate() {
        if !map().is_water_tile(t) {
            let mut c = 0;
            if !cb!(h.landscape_clear(ctx, t, false, &mut c)) {
                return CmdResult::context_error();
            }
            cost = cost.saturating_add(c);
            cost = cost.saturating_add(p.canal_price);
        }
        let m = map();
        if m.tile_flat_height(t).is_none() {
            return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION);
        }
        wcs[i] = if m.is_water_tile(t) { m.water_class(t) } else { WATER_CLASS_CANAL };
    }
    // The bridges above the lock parts, measured from the middle tile.
    for (part, t) in [tile, lower, upper].into_iter().enumerate() {
        let missing = map().bridge_height_missing(t, tile, LOCK_MINIMAL_BRIDGE_HEIGHT[part]);
        if missing > 0 {
            cb!(h.bridge_too_low(ctx, true, missing));
            return CmdResult::context_error();
        }
    }
    if p.execute {
        let m = map();
        // The new water of the lower and upper tiles, and the three lock tiles.
        let water = !m.is_water_tile(lower) as u32 + !m.is_water_tile(upper) as u32 + 3 * LOCK_DEPOT_TILE_FACTOR;
        cb!(h.make_lock(ctx, tile, dir, wcs[0], wcs[1], wc_middle, water));
    }
    cost = cost.saturating_add(p.lock_price);
    CmdResult::ok(cost)
}

/// `CmdBuildCanal` after validating the parameters.
pub fn build_canal(p: &WaterCmd, h: &WaterHost) -> CmdResult {
    let ctx = h.ctx;
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let mut cost: i64 = 0;
    for &tile in tiles {
        let m = map();
        let slope = m.tile_slope_z(tile).0;
        if slope != 0 && (p.wc != WATER_CLASS_RIVER || !is_inclined_slope(slope)) {
            return CmdResult::error(ERR_FLAT_LAND_REQUIRED);
        }
        let water = m.is_water_tile(tile);
        // Outside the editor, not over own or unowned canals.
        if water && m.is_canal(tile) && !p.editor && (m.tile_owner(tile) == p.company || m.tile_owner(tile) == OWNER_NONE) {
            continue;
        }
        let mut c = 0;
        if !cb!(h.landscape_clear(ctx, tile, false, &mut c)) {
            return CmdResult::context_error();
        }
        if !water {
            cost = cost.saturating_add(c);
        }
        if p.execute {
            cb!(h.make_water(ctx, tile, p.wc));
        }
        cost = cost.saturating_add(p.canal_price);
    }
    if cost == 0 { CmdResult::error(ERR_ALREADY_BUILT) } else { CmdResult::ok(cost) }
}

/// `ClearTile_Water` with `RemoveLock` and `RemoveShipDepot`.
pub fn clear_water(p: &WaterCmd, h: &WaterHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let m = map();
    match m.water_tile_type(tile) {
        WATER_CLEAR | WATER_CLEAR_ROCKS => {
            if p.no_water {
                return CmdResult::error(ERR_CAN_T_BUILD_ON_WATER);
            }
            let base_cost = if m.is_canal(tile) { p.clear_canal_price } else { p.clear_water_price };
            // Not on the edge tiles without freeform edges.
            if !p.freeform_edges {
                let (x, y) = (m.tile_x(tile), m.tile_y(tile));
                if !(1..m.max_x() - 1).contains(&x) || !(1..m.max_y() - 1).contains(&y) {
                    return CmdResult::error(ERR_TOO_CLOSE_TO_EDGE_OF_MAP);
                }
            }
            if !cb!(h.no_vehicle(ctx, tile)) {
                return CmdResult::context_error();
            }
            let owner = map().tile_owner(tile);
            if owner != OWNER_WATER && owner != OWNER_NONE && !cb!(h.check_tile_ownership(ctx, tile)) {
                return CmdResult::context_error();
            }
            if p.execute {
                cb!(h.remove_water(ctx, tile));
            }
            CmdResult::ok(base_cost)
        }
        WATER_COAST | 5 => {
            let slope = m.tile_slope_z(tile).0;
            if !cb!(h.no_vehicle(ctx, tile)) {
                return CmdResult::context_error();
            }
            if p.execute {
                cb!(h.remove_coast(tile));
            }
            CmdResult::ok(if matches!(slope, 1 | 2 | 4 | 8) { p.clear_water_price } else { p.clear_rough_price })
        }
        WATER_LOCK => {
            if p.auto_ {
                return CmdResult::error(ERR_BUILDING_MUST_BE_DEMOLISHED);
            }
            if p.company == OWNER_WATER {
                return CmdResult::cmd_error();
            }
            // To the middle tile.
            let b = m.base(tile).m5;
            let dir = b & 3;
            let middle = match (b >> 2) & 3 {
                1 => m.tile_add_diagdir(tile, dir as usize),
                2 => m.tile_add_diagdir(tile, (dir ^ 2) as usize),
                _ => tile,
            };
            // `RemoveLock`.
            if map().tile_owner(middle) != OWNER_NONE && !cb!(h.check_tile_ownership(ctx, middle)) {
                return CmdResult::context_error();
            }
            let m = map();
            let dir = m.base(middle).m5 & 3;
            for t in [middle, m.tile_add_diagdir(middle, dir as usize), m.tile_add_diagdir(middle, (dir ^ 2) as usize)] {
                if !cb!(h.no_vehicle(ctx, t)) {
                    return CmdResult::context_error();
                }
            }
            if p.execute {
                cb!(h.remove_lock(ctx, middle, dir));
            }
            CmdResult::ok(p.clear_lock_price)
        }
        WATER_DEPOT => {
            if p.auto_ {
                return CmdResult::error(ERR_BUILDING_MUST_BE_DEMOLISHED);
            }
            // `RemoveShipDepot`.
            if !cb!(h.check_tile_ownership(ctx, tile)) {
                return CmdResult::context_error();
            }
            let m = map();
            let b = m.base(tile).m5;
            // `GetOtherShipDepotTile`: the other part along the axis.
            let along = if b & 2 == 0 { 2 } else { 1 };
            let tile2 = m.tile_add_diagdir(tile, if b & 1 == 0 { along } else { along ^ 2 });
            // No check of ships when the company goes bankrupt.
            if !p.bankrupt && (!cb!(h.no_vehicle(ctx, tile)) || !cb!(h.no_vehicle(ctx, tile2))) {
                return CmdResult::context_error();
            }
            if p.execute {
                cb!(h.remove_ship_depot(ctx, tile, tile2));
            }
            CmdResult::ok(p.clear_depot_price)
        }
        _ => CmdResult::cmd_error(),
    }
}

/// The C ABI of the water commands.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_ship_depot(p: *const WaterCmd, h: *const WaterHost) -> CmdResult {
        unsafe { build_ship_depot(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_lock(p: *const WaterCmd, h: *const WaterHost) -> CmdResult {
        unsafe { build_lock(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_canal(p: *const WaterCmd, h: *const WaterHost) -> CmdResult {
        unsafe { build_canal(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_clear_water(p: *const WaterCmd, h: *const WaterHost) -> CmdResult {
        unsafe { clear_water(&*p, &*h) }
    }
}
