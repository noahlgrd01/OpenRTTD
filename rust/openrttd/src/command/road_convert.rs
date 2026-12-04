/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of converting road types (`CmdConvertRoad` in `src/road_cmd.cpp`): which tiles of the area are converted,
//! the checks and the cost. Road type properties, ownership, town ratings, vehicles, the errors, company
//! infrastructure and the conversion itself are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use super::road::may_have_road;
use crate::map::MapState;
use crate::map::tile::TileType;
use std::ffi::c_void;

/// `INVALID_ROADTYPE`.
const INVALID_ROADTYPE: u8 = 0x3F;
/// `OWNER_TOWN` and `OWNER_NONE`.
const OWNER_TOWN: u8 = 0x0F;
const OWNER_NONE: u8 = 0x10;
/// `TransportType::Road`.
const TRANSPORT_ROAD: u8 = 1;
/// `ROAD_STOP_TRACKBIT_FACTOR` and `ROAD_DEPOT_TRACKBIT_FACTOR`.
const ROAD_STOP_TRACKBIT_FACTOR: u32 = 2;
const ROAD_DEPOT_TRACKBIT_FACTOR: u32 = 2;

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// The C++ parts of converting road types. The context keeps the error of the last tile which could not be
/// converted.
#[repr(C)]
pub struct ConvertRoadHost {
    pub ctx: *mut c_void,
    /// `HasPowerOnRoad(from, to)` and `RoadConvertCost(from, to)`.
    pub has_power: unsafe extern "C" fn(from: u8, to: u8) -> bool,
    pub convert_cost: unsafe extern "C" fn(from: u8, to: u8) -> i64,
    /// The error "crossing disallowed for this road type".
    pub crossing_disallowed: unsafe extern "C" fn(ctx: *mut c_void),
    /// `CheckOwnership(owner, tile)`.
    pub check_ownership: unsafe extern "C" fn(ctx: *mut c_void, owner: u8, tile: u32) -> bool,
    /// `CheckforTownRating` of the closest town for removing road, or a tunnel or bridge.
    pub town_rating: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, tunnel_bridge: bool) -> bool,
    /// `EnsureNoVehicleOnGround(tile)` and `TunnelBridgeIsFree(tile, end)`.
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    pub tunnel_bridge_free: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, end: u32) -> bool,
    /// The error "owned by the town".
    pub owned_by_town: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// Convert a tile, or the two ends of a tunnel or bridge (`end` is the other end, `u32::MAX` for other tiles),
    /// with the pieces for the infrastructure.
    pub convert: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, end: u32, pieces: u32, owner: u8, from: u8),
}

/// The parameters of converting road types.
#[repr(C)]
pub struct ConvertRoad {
    /// The tiles of the area, in the order of its iterator.
    pub tiles: *const u32,
    pub count: u32,
    pub to_type: u8,
    pub tram: bool,
    /// `RoadNoLevelCrossing(to_type)`.
    pub no_level_crossing: bool,
    pub execute: bool,
}

/// `CmdConvertRoad` after validating the parameters; without anything converted, the error is in the context.
pub fn convert_road(p: &ConvertRoad, h: &ConvertRoadHost) -> CmdResult {
    let ctx = h.ctx;
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let mut area = tiles.to_vec();
    area.sort_unstable();
    let rtt = p.tram as u8;
    let to = p.to_type;
    let mut cost: i64 = 0;
    let mut found = false;
    for &tile in tiles {
        let m = map();
        // Is there road on the tile, of another type?
        if !may_have_road(m, tile) {
            continue;
        }
        let from = m.road_type(tile, rtt);
        if from == INVALID_ROADTYPE || from == to {
            continue;
        }
        let tt = TileType::from_bits(m.tile_type(tile));
        match tt {
            Some(TileType::Station) => {
                if !m.is_any_road_stop_tile(tile) {
                    continue;
                }
            }
            Some(TileType::Road) => {
                if m.is_level_crossing_tile(tile) && p.no_level_crossing {
                    cb!(h.crossing_disallowed(ctx));
                    continue;
                }
            }
            Some(TileType::TunnelBridge) => {
                if m.tunnel_bridge_transport_type(tile) != TRANSPORT_ROAD {
                    continue;
                }
            }
            _ => continue,
        }
        let tunnel_bridge = tt == Some(TileType::TunnelBridge);

        // Roads of others, but not of nobody, nor town roads.
        let owner = m.road_owner_rtt(tile, p.tram);
        let unowned = owner == OWNER_NONE || (owner == OWNER_TOWN && !p.tram);
        if !unowned && !cb!(h.check_ownership(ctx, owner, tile)) {
            continue;
        }
        // Town roads, bridges and tunnels depend on the rating.
        if owner == OWNER_TOWN && !cb!(h.town_rating(ctx, tile, tunnel_bridge)) {
            continue;
        }
        let powered = cb!(h.has_power(from, to));

        if !tunnel_bridge {
            // No vehicles when not converting between normal and powered roads.
            if !powered {
                if !cb!(h.no_vehicle(ctx, tile)) {
                    continue;
                }
                if !p.tram && owner == OWNER_TOWN {
                    cb!(h.owned_by_town(ctx, tile));
                    continue;
                }
            }
            let m = map();
            let mut pieces = m.any_road_bits(tile, rtt, false).count_ones();
            if tt == Some(TileType::Station) && m.is_bay_road_stop_tile(tile) {
                pieces *= ROAD_STOP_TRACKBIT_FACTOR;
            } else if tt == Some(TileType::Road) && m.is_road_depot_tile(tile) {
                pieces *= ROAD_DEPOT_TRACKBIT_FACTOR;
            }
            found = true;
            cost = cost.saturating_add(cb!(h.convert_cost(from, to)).saturating_mul(pieces as i64));
            if p.execute {
                cb!(h.convert(ctx, tile, u32::MAX, pieces, owner, from));
            }
        } else {
            let m = map();
            let end = if m.is_tunnel(tile) { m.other_tunnel_end(tile) } else { m.other_bridge_end(tile) };
            // Convert tunnels and bridges with both ends in the area once.
            if end < tile && area.binary_search(&end).is_ok() {
                continue;
            }
            if !powered {
                if !cb!(h.tunnel_bridge_free(ctx, tile, end)) {
                    continue;
                }
                if !p.tram && owner == OWNER_TOWN {
                    cb!(h.owned_by_town(ctx, tile));
                    continue;
                }
            }
            // Two pieces on every tile of the tunnel or bridge.
            let pieces = (map().tunnel_bridge_length(tile, end) + 2) * 2;
            found = true;
            cost = cost.saturating_add(cb!(h.convert_cost(from, to)).saturating_mul(pieces as i64));
            if p.execute {
                cb!(h.convert(ctx, tile, end, pieces, owner, from));
            }
        }
    }
    if found { CmdResult::ok(cost) } else { CmdResult::context_error() }
}

/// The C ABI of converting road types.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_convert_road(p: *const ConvertRoad, h: *const ConvertRoadHost) -> CmdResult {
        unsafe { convert_road(&*p, &*h) }
    }
}
