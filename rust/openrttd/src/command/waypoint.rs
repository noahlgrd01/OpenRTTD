/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of building waypoints and buoys (`src/waypoint_cmd.cpp`): the cost and the tile checks of
//! `CmdBuildRailWaypoint` (`IsValidTileForWaypoint`, `GetAxisForNewRailWaypoint`), and the checks of `CmdBuildBuoy`
//! and `RemoveBuoy`. Station specs and their layouts, bridges above, joining and reusing waypoints, ownership,
//! vehicles and building the waypoints are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// The error messages of the waypoint commands, translated by C++; 0 is no message.
pub const ERR_WAYPOINT_ADJOINS_MORE_THAN_ONE_EXISTING: u8 = 1;
pub const ERR_NO_SUITABLE_RAILROAD_TRACK: u8 = 2;
pub const ERR_FLAT_LAND_REQUIRED: u8 = 3;
pub const ERR_SITE_UNSUITABLE: u8 = 4;
pub const ERR_TOO_MANY_STATIONS_LOADING: u8 = 5;
pub const ERR_BUOY_IS_IN_USE: u8 = 6;

/// `Axis::Invalid`.
const AXIS_INVALID: u8 = 0xFF;
/// `INVALID_STATION`.
const INVALID_STATION: u16 = 0xFFFF;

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
    /// `GetAxisForNewRailWaypoint`: the axis of a waypoint tile, or of plain straight rail.
    pub fn axis_for_new_rail_waypoint(&self, t: TileIndex) -> u8 {
        if self.is_rail_waypoint_tile(t) {
            return self.base(t).m5 & 1;
        }
        // Plain rail only.
        if !self.is_tile_type(t, TileType::Railway) || self.base(t).m5 >> 6 != 0 {
            return AXIS_INVALID;
        }
        match self.base(t).m5 & 0x3F {
            1 => 0,
            2 => 1,
            _ => AXIS_INVALID,
        }
    }
}

/// The C++ parts of building rail waypoints. The errors of failed checks are kept in the context.
#[repr(C)]
pub struct RailWaypointHost {
    pub ctx: *mut c_void,
    /// The error of clearing a station tile automatically (`ClearTile_Station(tile, DoCommandFlag::Auto)`).
    pub station_in_the_way: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// `CheckOwnership(owner)` and `EnsureNoVehicleOnGround(tile)`.
    pub check_ownership: unsafe extern "C" fn(ctx: *mut c_void, owner: u8) -> bool,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// `IsRailStationBridgeAboveOk` of the next part of the waypoint, with its layout.
    pub bridge_above_ok: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, part: u32) -> bool,
}

/// The parameters of building rail waypoints.
#[repr(C)]
pub struct RailWaypoint {
    /// The tiles of the area, and the parts of the waypoint along it.
    pub area: *const u32,
    pub area_count: u32,
    pub parts: *const u32,
    pub count: u32,
    pub axis: u8,
    pub build_on_slopes: bool,
    pub price: i64,
    /// Out: the waypoint which is built upon, `INVALID_STATION` without.
    pub existing: u16,
}

/// `IsValidTileForWaypoint` with a waypoint to join.
fn valid_tile_for_waypoint(t: TileIndex, axis: u8, build_on_slopes: bool, waypoint: &mut u16, h: &RailWaypointHost) -> CmdResult {
    let ctx = h.ctx;
    let m = map();
    // Building on waypoints: only on one of them.
    if m.is_tile_type(t, TileType::Station) {
        if !m.is_rail_waypoint_tile(t) {
            cb!(h.station_in_the_way(ctx, t));
            return CmdResult::context_error();
        }
        let wp = m.station_index(t);
        if *waypoint == INVALID_STATION {
            *waypoint = wp;
        } else if *waypoint != wp {
            return CmdResult::error(ERR_WAYPOINT_ADJOINS_MORE_THAN_ONE_EXISTING);
        }
    }
    if m.axis_for_new_rail_waypoint(t) != axis {
        return CmdResult::error(ERR_NO_SUITABLE_RAILROAD_TRACK);
    }
    if !cb!(h.check_ownership(ctx, m.tile_owner(t))) || !cb!(h.no_vehicle(ctx, t)) {
        return CmdResult::context_error();
    }
    let tileh = map().tile_slope_z(t).0;
    let along = 3u8 << axis;
    if tileh != 0 && (!build_on_slopes || tileh & 0x10 != 0 || tileh & along == 0 || tileh & !along == 0) {
        return CmdResult::error(ERR_FLAT_LAND_REQUIRED);
    }
    CmdResult::ok(0)
}

/// The cost and the tile checks of `CmdBuildRailWaypoint`.
pub fn rail_waypoint_checks(p: &mut RailWaypoint, h: &RailWaypointHost) -> CmdResult {
    let area = unsafe { std::slice::from_raw_parts(p.area, p.area_count as usize) };
    let parts = unsafe { std::slice::from_raw_parts(p.parts, p.count as usize) };
    // Only new waypoint tiles cost.
    let mut cost: i64 = 0;
    for &t in area {
        if !map().is_rail_waypoint_tile(t) {
            cost = cost.saturating_add(p.price);
        }
    }
    let mut est = INVALID_STATION;
    for (i, &t) in parts.iter().enumerate() {
        let ret = valid_tile_for_waypoint(t, p.axis, p.build_on_slopes, &mut est, h);
        if ret.status != 0 {
            return ret;
        }
        if !cb!(h.bridge_above_ok(h.ctx, t, i as u32)) {
            return CmdResult::context_error();
        }
    }
    p.existing = est;
    CmdResult::ok(cost)
}

/// The C++ parts of building and removing buoys.
#[repr(C)]
pub struct BuoyHost {
    pub ctx: *mut c_void,
    /// `HasTileWaterGround(tile)` and `IsBuoyBridgeAboveOk(tile)`.
    pub has_water_ground: unsafe extern "C" fn(tile: u32) -> bool,
    pub bridge_above_ok: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// Whether a deleted buoy close by can be reused or a new one allocated.
    pub can_allocate: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// `Command<Commands::LandscapeClear>::Do(flags | DoCommandFlag::Auto, tile)`, its cost in `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
    /// Build the buoy, on water of the given class.
    pub build: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, wc: u8),
    /// Whether vehicles of the company still use the buoy; `EnsureNoVehicleOnGround(tile)`.
    pub in_use: unsafe extern "C" fn(tile: u32) -> bool,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// Remove the buoy.
    pub remove: unsafe extern "C" fn(tile: u32),
}

/// The parameters of building and removing buoys.
#[repr(C)]
pub struct Buoy {
    pub tile: u32,
    pub execute: bool,
    pub bankrupt: bool,
    /// `Company::IsValidID(_current_company)`.
    pub valid_company: bool,
    pub price: i64,
}

/// `CmdBuildBuoy`.
pub fn build_buoy(p: &Buoy, h: &BuoyHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    if !cb!(h.has_water_ground(tile)) {
        return CmdResult::error(ERR_SITE_UNSUITABLE);
    }
    if !cb!(h.bridge_above_ok(ctx, tile)) {
        return CmdResult::context_error();
    }
    let m = map();
    if m.tile_flat_height(tile).is_none() {
        return CmdResult::error(ERR_SITE_UNSUITABLE);
    }
    if !cb!(h.can_allocate(ctx, tile)) {
        return CmdResult::error(ERR_TOO_MANY_STATIONS_LOADING);
    }
    let mut cost = p.price;
    // The water class before clearing.
    let m = map();
    let wc = m.water_class(tile);
    if !m.is_water_tile(tile) {
        let mut c = 0;
        if !cb!(h.landscape_clear(ctx, tile, &mut c)) {
            return CmdResult::context_error();
        }
        cost = cost.saturating_add(c);
    }
    if p.execute {
        cb!(h.build(ctx, tile, wc));
    }
    CmdResult::ok(cost)
}

/// `RemoveBuoy`.
pub fn remove_buoy(p: &Buoy, h: &BuoyHost) -> CmdResult {
    let tile = p.tile;
    // Clearing land as an invalid company is allowed.
    if !p.valid_company && !p.bankrupt {
        return CmdResult::error(0);
    }
    if cb!(h.in_use(tile)) {
        return CmdResult::error(ERR_BUOY_IS_IN_USE);
    }
    // Ships on the tile do not stop removing buoys of bankrupt companies.
    if !p.bankrupt && !cb!(h.no_vehicle(h.ctx, tile)) {
        return CmdResult::context_error();
    }
    if p.execute {
        cb!(h.remove(tile));
    }
    CmdResult::ok(p.price)
}

/// The C ABI of the waypoint commands.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_rail_waypoint_checks(p: *mut RailWaypoint, h: *const RailWaypointHost) -> CmdResult {
        unsafe { rail_waypoint_checks(&mut *p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_axis_for_new_rail_waypoint(tile: u32) -> u8 {
        map().axis_for_new_rail_waypoint(tile)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_buoy(p: *const Buoy, h: *const BuoyHost) -> CmdResult {
        unsafe { build_buoy(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_remove_buoy(p: *const Buoy, h: *const BuoyHost) -> CmdResult {
        unsafe { remove_buoy(&*p, &*h) }
    }
}
