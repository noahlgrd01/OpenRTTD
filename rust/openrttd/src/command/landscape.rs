/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of clearing land (`src/landscape.cpp`): `CmdLandscapeClear` and `CmdClearArea`. The clear procedures of
//! the tile types, objects cleared through another tile, the company clear limit, water infrastructure and the
//! explosions are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// The error messages of clearing land, translated by C++.
pub const ERR_MUST_DEMOLISH_CANAL_FIRST: u8 = 1;
pub const ERR_CLEARING_LIMIT_REACHED: u8 = 2;
pub const ERR_CAN_T_BUILD_ON_WATER: u8 = 3;

/// `WaterClass::Canal` and `WaterClass::Invalid`.
const WATER_CLASS_CANAL: u8 = 1;
const WATER_CLASS_INVALID: u8 = 3;
/// `WaterTileType::Coast` and `WaterTileType::CoastRocks`.
const WATER_COAST: u8 = 1;
const WATER_COAST_ROCKS: u8 = 5;
/// `StationType::Buoy`.
const STATION_BUOY: u8 = 6;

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
    /// `IsTileOnWater` of a tile with a water class.
    fn is_tile_on_water(&self, t: TileIndex) -> bool {
        self.water_class(t) != WATER_CLASS_INVALID
    }

    /// `IsCoastTile`.
    fn is_coast_tile(&self, t: TileIndex) -> bool {
        (self.is_tile_type(t, TileType::Water) && matches!(self.water_tile_type(t), WATER_COAST | WATER_COAST_ROCKS))
            || (self.is_tile_type(t, TileType::Trees) && self.water_class(t) != WATER_CLASS_INVALID)
    }
}

/// The C++ parts of clearing a tile.
#[repr(C)]
pub struct LandscapeClearHost {
    pub ctx: *mut c_void,
    /// Whether the tile belongs to an object which was already cleared through another tile.
    pub cleared_object: unsafe extern "C" fn(tile: u32) -> bool,
    /// The clear procedure of the tile type, its cost in `cost`; the error is kept in the context.
    pub clear_tile_proc: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
    /// Use the clear limit of the company.
    pub use_limit: unsafe extern "C" fn(ctx: *mut c_void),
    /// Clear the water left on the tile, with the canal infrastructure.
    pub clear_water: unsafe extern "C" fn(tile: u32),
}

/// The parameters of clearing a tile.
#[repr(C)]
pub struct LandscapeClear {
    pub tile: u32,
    /// `DoCommandFlag::ForceClearTile`, `DoCommandFlag::Auto`, `DoCommandFlag::NoWater`, `DoCommandFlag::Execute`.
    pub force_clear: bool,
    pub auto_: bool,
    pub no_water: bool,
    pub execute: bool,
    pub company: u8,
    /// Whether the clear limit applies (a company, not automatic and not bankrupt), and its value.
    pub has_limit: bool,
    pub limit: u32,
    pub clear_canal_price: i64,
    pub clear_water_price: i64,
}

/// `CmdLandscapeClear`.
pub fn landscape_clear(p: &LandscapeClear, h: &LandscapeClearHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let m = map();
    let mut cost: i64 = 0;
    let mut do_clear = false;
    // Things which leave water when cleared: also clear the water.
    if p.force_clear && m.has_water_class(tile) && m.is_tile_on_water(tile) && !m.is_water_tile(tile) && !m.is_coast_tile(tile) {
        let canal = m.water_class(tile) == WATER_CLASS_CANAL;
        if p.auto_ && canal {
            return CmdResult::error(ERR_MUST_DEMOLISH_CANAL_FIRST);
        }
        // Buoys can be cleared by anyone, but not the water of another owner.
        let buoy = m.is_tile_type(tile, TileType::Station) && m.station_type(tile) == STATION_BUOY;
        if !buoy || m.tile_owner(tile) == p.company {
            do_clear = true;
            cost = cost.saturating_add(if canal { p.clear_canal_price } else { p.clear_water_price });
        }
    }
    if p.has_limit && (p.limit as i32) < 1 {
        return CmdResult::error(ERR_CLEARING_LIMIT_REACHED);
    }

    let mut failed = false;
    if cb!(h.cleared_object(tile)) {
        // An object already cleared through another tile leaves land or water.
        let m = map();
        if p.no_water && m.has_water_class(tile) && m.is_tile_on_water(tile) {
            return CmdResult::error(ERR_CAN_T_BUILD_ON_WATER);
        }
    } else {
        let mut c = 0;
        failed = !cb!(h.clear_tile_proc(ctx, tile, &mut c));
        cost = cost.saturating_add(c);
    }

    if p.execute {
        if p.has_limit {
            cb!(h.use_limit(ctx));
        }
        if do_clear {
            cb!(h.clear_water(tile));
        }
    }
    if failed { CmdResult::context_error() } else { CmdResult::ok(cost) }
}

/// The C++ parts of clearing an area.
#[repr(C)]
pub struct ClearAreaHost {
    pub ctx: *mut c_void,
    /// Test clearing a tile, with its cost; the error of the last failure is kept in the context.
    pub test: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
    /// Whether the company may clear no more tiles.
    pub limit_reached: unsafe extern "C" fn() -> bool,
    /// Clear a tile, with an explosion at the corners of the area.
    pub clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
}

/// The parameters of clearing an area.
#[repr(C)]
pub struct ClearArea {
    /// The tiles of the area, in the order of its iterator.
    pub tiles: *const u32,
    pub count: u32,
    pub execute: bool,
    /// Whether the clear limit applies, and its value.
    pub has_limit: bool,
    pub limit: i32,
    /// `GetAvailableMoneyForCommand()`.
    pub money: i64,
    /// Out: the cost of the tile which could not be paid.
    pub needed: i64,
}

/// `CmdClearArea` after validating the parameters.
pub fn clear_area(p: &mut ClearArea, h: &ClearAreaHost) -> CmdResult {
    let ctx = h.ctx;
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let mut money = p.money;
    let mut limit = p.limit;
    let mut cost: i64 = 0;
    let mut had_success = false;
    let mut had_error = false;
    p.needed = 0;
    for &t in tiles {
        let mut c = 0;
        if !cb!(h.test(ctx, t, &mut c)) {
            had_error = true;
            // No more tiles may be cleared.
            if p.has_limit && cb!(h.limit_reached()) {
                break;
            }
            continue;
        }
        had_success = true;
        if p.execute {
            money = money.saturating_sub(c);
            if c > 0 && money < 0 {
                p.needed = c;
                return CmdResult::ok(cost);
            }
            cb!(h.clear(ctx, t));
        } else if c != 0 {
            // Stop testing at the clear limit.
            limit -= 1;
            if limit <= 0 {
                break;
            }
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

/// The C ABI of clearing land.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_landscape_clear(p: *const LandscapeClear, h: *const LandscapeClearHost) -> CmdResult {
        unsafe { landscape_clear(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_clear_area(p: *mut ClearArea, h: *const ClearAreaHost) -> CmdResult {
        unsafe { clear_area(&mut *p, &*h) }
    }
}
