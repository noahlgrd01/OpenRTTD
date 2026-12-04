/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of building and removing bridges and tunnels (`src/tunnelbridge_cmd.cpp`): `GetBridgeFoundation`,
//! `CheckBridgeSlope`, `CheckBridgeAvailability`, `CalcBridgeLenCostFactor`, `CmdBuildBridge`, `CmdBuildTunnel`,
//! `CheckAllowRemoveTunnelBridge`, `DoClearTunnel`, `DoClearBridge` and `ClearTile_TunnelBridge`. Sub-commands,
//! ownership and vehicle checks, towns, prices of the transport types, company infrastructure, building the ramps
//! and tunnel ends, trains holding reservations, signal updates and redraws are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// The error messages of the bridge and tunnel commands, translated by C++.
pub const ERR_CAN_T_START_AND_END_ON: u8 = 1;
pub const ERR_START_AND_END_MUST_BE_IN: u8 = 2;
pub const ERR_BRIDGE_TOO_LONG: u8 = 3;
pub const ERR_LAND_SLOPED_IN_WRONG_DIRECTION: u8 = 4;
pub const ERR_BRIDGEHEADS_NOT_SAME_HEIGHT: u8 = 5;
pub const ERR_MUST_DEMOLISH_BRIDGE_FIRST: u8 = 6;
pub const ERR_ALREADY_BUILT: u8 = 7;
pub const ERR_AREA_IS_OWNED_BY_ANOTHER: u8 = 8;
pub const ERR_BRIDGE_TOO_LOW_FOR_TERRAIN: u8 = 9;
pub const ERR_BRIDGE_TOO_HIGH_FOR_TERRAIN: u8 = 10;
pub const ERR_SITE_UNSUITABLE_FOR_TUNNEL: u8 = 11;
pub const ERR_CAN_T_BUILD_ON_WATER: u8 = 12;
pub const ERR_TUNNEL_THROUGH_MAP_BORDER: u8 = 13;
pub const ERR_ANOTHER_TUNNEL_IN_THE_WAY: u8 = 14;
pub const ERR_TUNNEL_TOO_LONG: u8 = 15;
pub const ERR_UNABLE_TO_EXCAVATE_LAND: u8 = 16;
pub const ERR_MUST_DEMOLISH_TUNNEL_FIRST: u8 = 17;

/// `TransportType`.
pub const TRANSPORT_RAIL: u8 = 0;
pub const TRANSPORT_ROAD: u8 = 1;
pub const TRANSPORT_WATER: u8 = 2;

/// `OWNER_TOWN` and `OWNER_NONE`.
const OWNER_TOWN: u8 = 0x0F;
const OWNER_NONE: u8 = 0x10;
/// `INVALID_ROADTYPE`.
const INVALID_ROADTYPE: u8 = 63;
/// `TUNNELBRIDGE_TRACKBIT_FACTOR`.
const TUNNELBRIDGE_TRACKBIT_FACTOR: u32 = 4;
/// `Roadside::Paved` and `Roadside::Trees`.
const ROADSIDE_PAVED: u8 = 2;
const ROADSIDE_TREES: u8 = 5;

/// Slopes.
const SLOPE_FLAT: u8 = 0;
const SLOPE_SW: u8 = 0x03;
const SLOPE_SE: u8 = 0x06;
const SLOPE_NW: u8 = 0x09;
const SLOPE_NE: u8 = 0x0C;
const SLOPE_STEEP: u8 = 0x10;

/// Foundations.
const FOUNDATION_NONE: u8 = 0;
const FOUNDATION_LEVELED: u8 = 1;
const FOUNDATION_INCLINED_X: u8 = 2;
const FOUNDATION_INCLINED_Y: u8 = 3;

/// The axes and the diagonal directions.
const AXIS_X: u8 = 0;
const DIAGDIR_SE: u8 = 1;
const DIAGDIR_SW: u8 = 2;

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

fn reverse_diagdir(d: u8) -> u8 {
    d ^ 2
}

/// `AxisToDiagDir`.
fn axis_to_diagdir(axis: u8) -> u8 {
    if axis == AXIS_X { DIAGDIR_SW } else { DIAGDIR_SE }
}

/// `GetHighestSlopeCorner` (W, S, E, N) of a slope with one corner raised or a steep slope.
fn highest_slope_corner(s: u8) -> u8 {
    match s & !SLOPE_STEEP {
        0x01 | 0x0B => 0,
        0x02 | 0x07 => 1,
        0x04 | 0x0E => 2,
        _ => 3,
    }
}

/// `GetBridgeFoundation`.
pub fn bridge_foundation(tileh: u8, axis: u8) -> u8 {
    if tileh == SLOPE_FLAT || ((tileh == SLOPE_NE || tileh == SLOPE_SW) && axis == AXIS_X) || ((tileh == SLOPE_NW || tileh == SLOPE_SE) && axis != AXIS_X) {
        return FOUNDATION_NONE;
    }
    // `HasSlopeHighestCorner`: a steep slope or one corner raised.
    if tileh & SLOPE_STEEP != 0 || matches!(tileh, 1 | 2 | 4 | 8) {
        if axis == AXIS_X { FOUNDATION_INCLINED_X } else { FOUNDATION_INCLINED_Y }
    } else {
        FOUNDATION_LEVELED
    }
}

/// `ApplyFoundationToSlope` for the foundations of bridges: the height added, and the slope on the foundation.
fn apply_bridge_foundation(f: u8, s: u8) -> (i32, u8) {
    let steep = (s & SLOPE_STEEP != 0) as i32;
    match f {
        FOUNDATION_NONE => (0, s),
        FOUNDATION_LEVELED => (1 + steep, SLOPE_FLAT),
        FOUNDATION_INCLINED_X => {
            let c = highest_slope_corner(s);
            (steep, if c == 0 || c == 1 { SLOPE_SW } else { SLOPE_NE })
        }
        _ => {
            let c = highest_slope_corner(s);
            (steep, if c == 1 || c == 2 { SLOPE_SE } else { SLOPE_NW })
        }
    }
}

impl MapState {
    /// `GetBridgeHeight` of a bridge ramp.
    pub(crate) fn bridge_ramp_height(&self, t: TileIndex) -> i32 {
        let (tileh, h) = self.tile_slope_z(t);
        let f = bridge_foundation(tileh, self.tunnel_bridge_direction(t) & 1);
        h + 1 + apply_bridge_foundation(f, tileh).0
    }

    /// `GetBridgeAxis` of a tile under a bridge.
    fn bridge_axis(&self, t: TileIndex) -> u8 {
        ((self.base(t).type_ >> 2) & 3) - 1
    }

    /// `GetSouthernBridgeEnd` of a tile under a bridge.
    pub(crate) fn southern_bridge_end(&self, t: TileIndex) -> TileIndex {
        let dir = axis_to_diagdir(self.bridge_axis(t));
        let back = reverse_diagdir(dir);
        let mut tile = t;
        loop {
            tile = self.tile_add_diagdir(tile, dir as usize);
            if self.is_bridge_tile(tile) && self.tunnel_bridge_direction(tile) == back {
                return tile;
            }
        }
    }

    /// `GetNorthernBridgeEnd` of a tile under a bridge.
    fn northern_bridge_end(&self, t: TileIndex) -> TileIndex {
        let dir = reverse_diagdir(axis_to_diagdir(self.bridge_axis(t)));
        let back = reverse_diagdir(dir);
        let mut tile = t;
        loop {
            tile = self.tile_add_diagdir(tile, dir as usize);
            if self.is_bridge_tile(tile) && self.tunnel_bridge_direction(tile) == back {
                return tile;
            }
        }
    }

    /// `IsTunnelInWayDir`.
    fn is_tunnel_in_way_dir(&self, tile: TileIndex, z: i32, dir: u8) -> bool {
        let mut t = tile;
        let back = reverse_diagdir(dir) as usize;
        let height = loop {
            t = self.tile_add_diagdir(t, back);
            if !self.is_valid_tile(t) {
                return false;
            }
            let h = self.tile_z(t);
            if z >= h {
                break h;
            }
        };
        z == height && self.is_tile_type(t, TileType::TunnelBridge) && self.is_tunnel(t) && self.tunnel_bridge_direction(t) == dir
    }
}

/// `CheckBridgeSlope`: the slope and height on the foundation, and the cost of the foundation; `None` for an
/// invalid slope.
fn check_bridge_slope(north: bool, axis: u8, tileh: &mut u8, z: &mut i32, foundation_price: i64) -> Option<i64> {
    let f = bridge_foundation(*tileh, axis);
    let (dz, s) = apply_bridge_foundation(f, *tileh);
    *z += dz;
    *tileh = s;
    let valid_inclined = match (north, axis == AXIS_X) {
        (true, true) => SLOPE_NE,
        (true, false) => SLOPE_NW,
        (false, true) => SLOPE_SW,
        (false, false) => SLOPE_SE,
    };
    if s != SLOPE_FLAT && s != valid_inclined {
        return None;
    }
    Some(if f == FOUNDATION_NONE { 0 } else { foundation_price })
}

/// `CalcBridgeLenCostFactor`.
pub fn bridge_len_cost_factor(length: i32) -> i32 {
    if length < 2 {
        return length;
    }
    let mut length = length - 2;
    let mut sum = 2;
    let mut delta = 1;
    loop {
        for _ in 0..delta {
            if length == 0 {
                return sum;
            }
            sum += delta;
            length -= 1;
        }
        delta += 1;
    }
}

/// The ramps of a new bridge, built by C++.
#[repr(C)]
pub struct BridgeRamps {
    pub start: u32,
    pub end: u32,
    pub owner: u8,
    pub owner_road: u8,
    pub owner_tram: u8,
    pub bridge_type: u32,
    /// The direction of the start ramp.
    pub dir: u8,
    pub transport: u8,
    pub railtype: u8,
    pub road_rt: u8,
    pub tram_rt: u8,
    pub pbs_reservation: bool,
}

/// The C++ parts of building bridges and tunnels; the context keeps the command flags and the last error.
#[repr(C)]
pub struct BuildTunnelBridgeHost {
    pub ctx: *mut c_void,
    /// `Command<Commands::LandscapeClear>::Do(flags, tile)`, its cost in `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
    /// `CheckBuildAbove(tile, flags, axis, height)`, its cost in `cost`.
    pub check_build_above: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, axis: u8, height: i32, cost: *mut i64) -> bool,
    /// Terraform the end of a tunnel to the slope, with the tile hidden from the cleared object areas.
    pub terraform: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, slope: u8, cost: *mut i64) -> bool,
    /// `HasTileWaterGround`.
    pub has_water_ground: unsafe extern "C" fn(tile: u32) -> bool,
    /// `TunnelBridgeClearCost(tile, Price::ClearBridge)`.
    pub bridge_clear_cost: unsafe extern "C" fn(tile: u32) -> i64,
    /// `GetBridgeSpec(type)->speed`.
    pub bridge_speed: unsafe extern "C" fn(bridge_type: u32) -> u16,
    /// Replacing a town bridge: refused for a slower bridge, otherwise the town rating increases.
    pub town_replace: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, slower: bool) -> bool,
    /// `RailBuildCost(railtype)` and `RoadBuildCost(roadtype)`.
    pub rail_build_cost: unsafe extern "C" fn(railtype: u8) -> i64,
    pub road_build_cost: unsafe extern "C" fn(roadtype: u8) -> i64,
    /// Add to the infrastructure of a company (rail, road or water by transport type).
    pub add_infrastructure: unsafe extern "C" fn(company: u8, transport: u8, rt: u8, pieces: u32),
    /// Make the ramps of a bridge.
    pub make_ramps: unsafe extern "C" fn(ramps: *const BridgeRamps),
    /// Redraw a new bridge, the infrastructure windows, and for rail the signals and the pathfinder.
    pub finish_bridge: unsafe extern "C" fn(start: u32, end: u32, dir: u8, z: i32, company: u8, rail: bool),
    /// Make the ends of a tunnel; for rail the signals and the pathfinder; the infrastructure windows.
    pub make_tunnel: unsafe extern "C" fn(start: u32, end: u32, company: u8, dir: u8, transport: u8, railtype: u8, road_rt: u8, tram_rt: u8),
    /// `_build_tunnel_endtile = tile`: the end tile highlighted when the command fails.
    pub set_tunnel_endtile: unsafe extern "C" fn(tile: u32),
}

/// The parameters of `CmdBuildBridge` after validating them.
#[repr(C)]
pub struct BuildBridge {
    pub tile_start: u32,
    pub tile_end: u32,
    pub transport: u8,
    pub bridge_type: u32,
    pub railtype: u8,
    pub roadtype: u8,
    pub road_is_tram: bool,
    /// The building company, a town or nobody; whether it is a valid company.
    pub company: u8,
    pub valid_company: bool,
    pub execute: bool,
    pub query_cost: bool,
    /// Whether the cost of the bridge itself is added (not a human query).
    pub add_costs: bool,
    pub editor: bool,
    /// The bridge type exists and is available; its lengths, price and speed.
    pub spec_available: bool,
    pub spec_min_length: u16,
    pub spec_max_length: u16,
    pub spec_price: u16,
    pub spec_speed: u16,
    /// The settings.
    pub max_bridge_length: u32,
    pub max_bridge_height: i32,
    pub build_on_slopes: bool,
    /// `_price[Price::BuildFoundation]`, `_price[Price::BuildBridge]` and `_price[Price::BuildAqueduct]`.
    pub foundation_price: i64,
    pub bridge_price: i64,
    pub aqueduct_price: i64,
}

/// `CmdBuildBridge` after validating the parameters.
pub fn build_bridge(p: &BuildBridge, h: &BuildTunnelBridgeHost) -> CmdResult {
    let ctx = h.ctx;
    let company = p.company;
    let (mut tile_start, mut tile_end) = (p.tile_start, p.tile_end);
    if tile_start == tile_end {
        return CmdResult::error(ERR_CAN_T_START_AND_END_ON);
    }
    let m = map();
    let direction = if m.tile_x(tile_start) == m.tile_x(tile_end) {
        1
    } else if m.tile_y(tile_start) == m.tile_y(tile_end) {
        AXIS_X
    } else {
        return CmdResult::error(ERR_START_AND_END_MUST_BE_IN);
    };
    if tile_end < tile_start {
        std::mem::swap(&mut tile_start, &mut tile_end);
    }

    let mut bridge_len = m.tunnel_bridge_length(tile_start, tile_end);
    if p.transport != TRANSPORT_WATER {
        // `CheckBridgeAvailability`.
        if p.query_cost {
            if bridge_len > p.max_bridge_length {
                return CmdResult::error(ERR_BRIDGE_TOO_LONG);
            }
        } else {
            if !p.spec_available || p.spec_min_length as u32 > bridge_len {
                return CmdResult::cmd_error();
            }
            if bridge_len > (p.spec_max_length as u32).min(p.max_bridge_length) {
                return CmdResult::error(ERR_BRIDGE_TOO_LONG);
            }
        }
    } else if bridge_len > p.max_bridge_length {
        return CmdResult::error(ERR_BRIDGE_TOO_LONG);
    }
    // The ramps.
    bridge_len += 2;

    let (mut tileh_start, mut z_start) = m.tile_slope_z(tile_start);
    let (mut tileh_end, mut z_end) = m.tile_slope_z(tile_end);
    let terraform_north = check_bridge_slope(true, direction, &mut tileh_start, &mut z_start, p.foundation_price);
    let terraform_south = check_bridge_slope(false, direction, &mut tileh_end, &mut z_end, p.foundation_price);

    // Aqueducts can't be built on flat land.
    if p.transport == TRANSPORT_WATER && (tileh_start == SLOPE_FLAT || tileh_end == SLOPE_FLAT) {
        return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION);
    }
    if z_start != z_end {
        return CmdResult::error(ERR_BRIDGEHEADS_NOT_SAME_HEIGHT);
    }

    let mut cost: i64 = 0;
    let mut pbs_reservation = false;
    let mut road_rt = INVALID_ROADTYPE;
    let mut tram_rt = INVALID_ROADTYPE;
    let mut owner;
    let is_new_owner;
    let axis_dir = axis_to_diagdir(direction) as usize;
    let replace = m.is_bridge_tile(tile_start)
        && m.is_bridge_tile(tile_end)
        && m.other_bridge_end(tile_start) == tile_end
        && m.tunnel_bridge_transport_type(tile_start) == p.transport;
    if replace {
        // Replace the current bridge.
        match p.transport {
            // Keep the reservation, the path stays valid.
            TRANSPORT_RAIL => pbs_reservation = m.base(tile_start).m5 & 0x10 != 0,
            // Do not remove road types when upgrading a bridge.
            TRANSPORT_ROAD => {
                road_rt = m.road_type(tile_start, 0);
                tram_rt = m.road_type(tile_start, 1);
            }
            _ => {}
        }
        // The rail and road types must match.
        if p.transport == TRANSPORT_RAIL && m.rail_type(tile_start) != p.railtype {
            return CmdResult::error(ERR_MUST_DEMOLISH_BRIDGE_FIRST);
        }
        if p.transport == TRANSPORT_ROAD {
            let existing = if p.road_is_tram { tram_rt } else { road_rt };
            if existing != p.roadtype && existing != INVALID_ROADTYPE {
                return CmdResult::error(ERR_MUST_DEMOLISH_BRIDGE_FIRST);
            }
        }
        if !p.query_cost {
            // Not with the same bridge type.
            if p.bridge_type == m.bridge_type(tile_start) as u32 && (p.transport != TRANSPORT_ROAD || road_rt == p.roadtype || tram_rt == p.roadtype) {
                return CmdResult::error(ERR_ALREADY_BUILT);
            }
            // Town bridges are not replaced by slower bridges, unless in the scenario editor.
            if m.tile_owner(tile_start) == OWNER_TOWN && !p.editor {
                let slower = p.spec_speed < cb!(h.bridge_speed(map().bridge_type(tile_start) as u32));
                if !cb!(h.town_replace(ctx, tile_start, slower)) {
                    return CmdResult::context_error();
                }
            }
        }
        // Not other companies' bridges.
        let o = map().tile_owner(tile_start);
        if o != company && o != OWNER_TOWN && o != OWNER_NONE {
            return CmdResult::error(ERR_AREA_IS_OWNED_BY_ANOTHER);
        }
        // The cost of clearing the current bridge.
        cost = cost.saturating_add((bridge_len as i64).saturating_mul(cb!(h.bridge_clear_cost(tile_start))));
        owner = o;
        // A bridge of a bankrupt company has a new owner now.
        is_new_owner = owner == OWNER_NONE;
        if is_new_owner {
            owner = company;
        }
        // The new bridge must be compatible with the tiles underneath.
        let mut tile = map().tile_add_diagdir(tile_start, axis_dir);
        while tile != tile_end {
            let mut c = 0;
            if !cb!(h.check_build_above(ctx, tile, direction, z_start + 1, &mut c)) {
                return CmdResult::context_error();
            }
            cost = cost.saturating_add(c);
            tile = map().tile_add_diagdir(tile, axis_dir);
        }
    } else {
        // Build a new bridge.
        let allow_on_slopes = p.build_on_slopes && p.transport != TRANSPORT_WATER;
        let mut c = 0;
        if !cb!(h.landscape_clear(ctx, tile_start, &mut c)) {
            return CmdResult::context_error();
        }
        cost = c;
        match terraform_north {
            Some(t) if t == 0 || allow_on_slopes => cost = cost.saturating_add(t),
            _ => return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION),
        }
        let mut c = 0;
        if !cb!(h.landscape_clear(ctx, tile_end, &mut c)) {
            return CmdResult::context_error();
        }
        cost = cost.saturating_add(c);
        match terraform_south {
            Some(t) if t == 0 || allow_on_slopes => cost = cost.saturating_add(t),
            _ => return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION),
        }

        // Bridges above the ramps.
        let m = map();
        for t in [tile_start, tile_end] {
            if !m.is_bridge_above(t) {
                continue;
            }
            if direction == m.bridge_axis(t) || z_start + 1 == m.bridge_ramp_height(m.northern_bridge_end(t)) {
                return CmdResult::error(ERR_MUST_DEMOLISH_BRIDGE_FIRST);
            }
        }

        let mut tile = m.tile_add_diagdir(tile_start, axis_dir);
        while tile != tile_end {
            let m = map();
            if m.tile_max_z(tile) > z_start {
                return CmdResult::error(ERR_BRIDGE_TOO_LOW_FOR_TERRAIN);
            }
            // Very high bridges are expensive to render.
            if z_start >= m.tile_z(tile) + p.max_bridge_height {
                return CmdResult::error(ERR_BRIDGE_TOO_HIGH_FOR_TERRAIN);
            }
            // No crossing bridges for the time being.
            if m.is_bridge_above(tile) {
                return CmdResult::error(ERR_MUST_DEMOLISH_BRIDGE_FIRST);
            }
            let mut c = 0;
            if !cb!(h.check_build_above(ctx, tile, direction, z_start + 1, &mut c)) {
                return CmdResult::context_error();
            }
            cost = cost.saturating_add(c);
            if p.execute {
                // `SetBridgeMiddle`; a replaced bridge keeps the bits.
                map().base_mut(tile).type_ |= 1 << (2 + direction);
            }
            tile = map().tile_add_diagdir(tile, axis_dir);
        }
        owner = company;
        is_new_owner = true;
    }

    let mut hasroad = road_rt != INVALID_ROADTYPE;
    let mut hastram = tram_rt != INVALID_ROADTYPE;
    if p.transport == TRANSPORT_ROAD {
        if p.road_is_tram {
            tram_rt = p.roadtype;
        } else {
            road_rt = p.roadtype;
        }
    }

    if p.execute {
        let dir = axis_to_diagdir(direction);
        let pieces = bridge_len * TUNNELBRIDGE_TRACKBIT_FACTOR;
        let mut ramps = BridgeRamps {
            start: tile_start,
            end: tile_end,
            owner,
            owner_road: company,
            owner_tram: company,
            bridge_type: p.bridge_type,
            dir,
            transport: p.transport,
            railtype: p.railtype,
            road_rt,
            tram_rt,
            pbs_reservation,
        };
        match p.transport {
            TRANSPORT_RAIL => {
                if is_new_owner && p.valid_company {
                    cb!(h.add_infrastructure(company, TRANSPORT_RAIL, p.railtype, pieces));
                }
            }
            TRANSPORT_ROAD => {
                let m = map();
                if is_new_owner {
                    // Also give unowned present road types to the new owner.
                    if hasroad && m.road_owner_rtt(tile_start, false) == OWNER_NONE {
                        hasroad = false;
                    }
                    if hastram && m.road_owner_rtt(tile_start, true) == OWNER_NONE {
                        hastram = false;
                    }
                }
                if p.valid_company {
                    // A full diagonal road tile has two road bits.
                    if !hasroad && road_rt != INVALID_ROADTYPE {
                        cb!(h.add_infrastructure(company, TRANSPORT_ROAD, road_rt, pieces * 2));
                    }
                    if !hastram && tram_rt != INVALID_ROADTYPE {
                        cb!(h.add_infrastructure(company, TRANSPORT_ROAD, tram_rt, pieces * 2));
                    }
                }
                if hasroad {
                    ramps.owner_road = m.road_owner_rtt(tile_start, false);
                }
                if hastram {
                    ramps.owner_tram = m.road_owner_rtt(tile_start, true);
                }
            }
            _ => {
                if is_new_owner && p.valid_company {
                    cb!(h.add_infrastructure(company, TRANSPORT_WATER, 0, pieces));
                }
            }
        }
        cb!(h.make_ramps(&ramps));
        cb!(h.finish_bridge(tile_start, tile_end, dir, z_start, company, p.transport == TRANSPORT_RAIL));
    }

    // Human players choose from a list of bridges with costs computed by the bridge window.
    if p.add_costs {
        match p.transport {
            TRANSPORT_ROAD => {
                for rt in [road_rt, tram_rt] {
                    if rt != INVALID_ROADTYPE {
                        cost = cost.saturating_add(((bridge_len * 2) as i64).saturating_mul(cb!(h.road_build_cost(rt))));
                    }
                }
            }
            TRANSPORT_RAIL => cost = cost.saturating_add((bridge_len as i64).saturating_mul(cb!(h.rail_build_cost(p.railtype)))),
            _ => {}
        }
        if p.valid_company {
            bridge_len = bridge_len_cost_factor(bridge_len as i32) as u32;
        }
        if p.transport != TRANSPORT_WATER {
            cost = cost.saturating_add((bridge_len as i64).saturating_mul(p.bridge_price).saturating_mul(p.spec_price as i64) >> 8);
        } else {
            // Aqueducts have a separate base cost.
            cost = cost.saturating_add((bridge_len as i64).saturating_mul(p.aqueduct_price));
        }
    }
    CmdResult::ok(cost)
}

/// The parameters of `CmdBuildTunnel` after validating them.
#[repr(C)]
pub struct BuildTunnel {
    pub start_tile: u32,
    pub transport: u8,
    pub railtype: u8,
    pub roadtype: u8,
    pub road_is_tram: bool,
    pub company: u8,
    pub valid_company: bool,
    pub execute: bool,
    /// `_cheats.crossing_tunnels.value` and `_settings_game.construction.max_tunnel_length`.
    pub crossing_tunnels: bool,
    pub max_tunnel_length: i32,
    /// `_price[Price::BuildTunnel]`.
    pub tunnel_price: i64,
}

/// `CmdBuildTunnel` after validating the parameters.
pub fn build_tunnel(p: &BuildTunnel, h: &BuildTunnelBridgeHost) -> CmdResult {
    let ctx = h.ctx;
    let start_tile = p.start_tile;
    let m = map();
    let (start_tileh, start_z) = m.tile_slope_z(start_tile);
    // `GetInclinedSlopeDirection`.
    let direction = match start_tileh {
        SLOPE_NE => 0,
        SLOPE_SE => 1,
        SLOPE_SW => 2,
        SLOPE_NW => 3,
        _ => return CmdResult::error(ERR_SITE_UNSUITABLE_FOR_TUNNEL),
    };
    if cb!(h.has_water_ground(start_tile)) {
        return CmdResult::error(ERR_CAN_T_BUILD_ON_WATER);
    }
    // The cost of clearing the entrance is added after the tunnel: the cost increases by length.
    let mut entrance_cost = 0;
    if !cb!(h.landscape_clear(ctx, start_tile, &mut entrance_cost)) {
        return CmdResult::context_error();
    }

    let m = map();
    let max_half = m.max_x() / 2;
    let tunnel_in_way_dir = if direction & 1 == 1 {
        if m.tile_x(start_tile) < max_half { 2 } else { 0 }
    } else if m.tile_y(start_tile) < max_half {
        1
    } else {
        3
    };

    let mut end_tile = start_tile;
    // The cost increase coefficient per tile, halved for very long tunnels; the tiles from the start; the tiles
    // at which the coefficient is halved.
    let mut tiles_coef = 3;
    let mut tiles: i32 = 0;
    let mut tiles_bump = 25;
    let mut cost: i64 = 0;
    let end_tileh = loop {
        end_tile = m.tile_add_diagdir(end_tile, direction as usize);
        if !m.is_valid_tile(end_tile) {
            return CmdResult::error(ERR_TUNNEL_THROUGH_MAP_BORDER);
        }
        let (end_tileh, end_z) = m.tile_slope_z(end_tile);
        if start_z == end_z {
            break end_tileh;
        }
        if !p.crossing_tunnels && m.is_tunnel_in_way_dir(end_tile, start_z, tunnel_in_way_dir) {
            return CmdResult::error(ERR_ANOTHER_TUNNEL_IN_THE_WAY);
        }
        tiles += 1;
        if tiles == tiles_bump {
            tiles_coef += 1;
            tiles_bump *= 2;
        }
        cost = cost.saturating_add(p.tunnel_price);
        // A multiplier for longer tunnels.
        cost = cost.saturating_add(cost >> tiles_coef);
    };

    // The entrance.
    cost = cost.saturating_add(p.tunnel_price);
    cost = cost.saturating_add(entrance_cost);

    // When the command fails from here on, the end tile is highlighted.
    cb!(h.set_tunnel_endtile(end_tile));

    if tiles > p.max_tunnel_length {
        return CmdResult::error(ERR_TUNNEL_TOO_LONG);
    }
    if cb!(h.has_water_ground(end_tile)) {
        return CmdResult::error(ERR_CAN_T_BUILD_ON_WATER);
    }
    let mut c = 0;
    if !cb!(h.landscape_clear(ctx, end_tile, &mut c)) {
        return CmdResult::error(ERR_UNABLE_TO_EXCAVATE_LAND);
    }
    cost = cost.saturating_add(c);

    // The slope of the end tile must be complementary to the slope of the start tile.
    if end_tileh != start_tileh ^ 0x0F {
        let mut c = 0;
        if !cb!(h.terraform(ctx, end_tile, end_tileh & start_tileh, &mut c)) {
            return CmdResult::error(ERR_UNABLE_TO_EXCAVATE_LAND);
        }
        cost = cost.saturating_add(c);
    }
    cost = cost.saturating_add(p.tunnel_price);

    // The rail or road in the tunnel and the entrances.
    let len = (tiles + 2) as i64;
    cost = cost.saturating_add(if p.transport == TRANSPORT_ROAD {
        len.saturating_mul(cb!(h.road_build_cost(p.roadtype))).saturating_mul(2)
    } else {
        len.saturating_mul(cb!(h.rail_build_cost(p.railtype)))
    });

    if p.execute {
        let pieces = (tiles + 2) as u32 * TUNNELBRIDGE_TRACKBIT_FACTOR;
        let (road_rt, tram_rt) = match (p.transport == TRANSPORT_ROAD, p.road_is_tram) {
            (false, _) => (INVALID_ROADTYPE, INVALID_ROADTYPE),
            (true, false) => (p.roadtype, INVALID_ROADTYPE),
            (true, true) => (INVALID_ROADTYPE, p.roadtype),
        };
        if p.valid_company {
            if p.transport == TRANSPORT_RAIL {
                cb!(h.add_infrastructure(p.company, TRANSPORT_RAIL, p.railtype, pieces));
            } else {
                // A full diagonal road has two road bits.
                cb!(h.add_infrastructure(p.company, TRANSPORT_ROAD, p.roadtype, pieces * 2));
            }
        }
        cb!(h.make_tunnel(start_tile, end_tile, p.company, direction, p.transport, p.railtype, road_rt, tram_rt));
    }
    CmdResult::ok(cost)
}

/// The C++ parts of removing bridges and tunnels; the context keeps the command flags, the last error and the
/// train whose reservation was freed.
#[repr(C)]
pub struct ClearTunnelBridgeHost {
    pub ctx: *mut c_void,
    /// `CheckTileOwnership(tile)` and `CheckOwnership(owner, tile)`.
    pub check_tile_ownership: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    pub check_ownership: unsafe extern "C" fn(ctx: *mut c_void, owner: u8, tile: u32) -> bool,
    /// `TunnelBridgeIsFree(tile, end)`.
    pub tunnel_bridge_free: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, end: u32) -> bool,
    /// Removing a town tunnel or bridge: the town rating check, then the rating decreases.
    pub town_remove: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// `TunnelBridgeClearCost(tile, Price::ClearTunnel or Price::ClearBridge)`.
    pub clear_cost: unsafe extern "C" fn(tile: u32, tunnel: bool) -> i64,
    /// Remove a tunnel: the reservation, the infrastructure, both ends, and for rail the signals and the
    /// pathfinder.
    pub remove_tunnel: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, end: u32, len: u32),
    /// Remove the ramps of a bridge: the reservation, the infrastructure and both ends.
    pub remove_bridge_ramps: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, end: u32, len: u32),
    /// `MarkTileDirtyByTile(tile, offset)`.
    pub mark_dirty: unsafe extern "C" fn(tile: u32, offset: i32),
    /// For rail bridges: the signals, the pathfinder and the train whose reservation was freed.
    pub finish_rail_bridge: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, end: u32, dir: u8, owner: u8),
    /// `_build_tunnel_endtile = tile`.
    pub set_tunnel_endtile: unsafe extern "C" fn(tile: u32),
}

/// The parameters of `ClearTile_TunnelBridge`.
#[repr(C)]
pub struct ClearTunnelBridge {
    pub tile: u32,
    pub execute: bool,
    pub auto: bool,
    pub company: u8,
    /// `_current_company == OWNER_WATER`, the scenario editor, and extra dynamite or the magic bulldozer.
    pub water: bool,
    pub editor: bool,
    pub dynamite: bool,
}

/// `CheckAllowRemoveTunnelBridge`.
fn check_allow_remove(p: &ClearTunnelBridge, h: &ClearTunnelBridgeHost) -> bool {
    // Floods and the scenario editor can remove anything.
    if p.water || p.editor {
        return true;
    }
    let ctx = h.ctx;
    let tile = p.tile;
    let m = map();
    match m.tunnel_bridge_transport_type(tile) {
        TRANSPORT_ROAD => {
            let mut road_owner = p.company;
            let mut tram_owner = p.company;
            if m.road_type(tile, 0) != INVALID_ROADTYPE {
                road_owner = m.road_owner_rtt(tile, false);
            }
            if m.road_type(tile, 1) != INVALID_ROADTYPE {
                tram_owner = m.road_owner_rtt(tile, true);
            }
            // Unowned road can be removed, and town road if the town allows it.
            if road_owner == OWNER_TOWN && p.company != OWNER_TOWN && !p.dynamite {
                return cb!(h.check_tile_ownership(ctx, tile));
            }
            if road_owner == OWNER_NONE || road_owner == OWNER_TOWN {
                road_owner = p.company;
            }
            if tram_owner == OWNER_NONE {
                tram_owner = p.company;
            }
            cb!(h.check_ownership(ctx, road_owner, tile)) && cb!(h.check_ownership(ctx, tram_owner, tile))
        }
        TRANSPORT_RAIL => cb!(h.check_ownership(ctx, m.tile_owner(tile), 0)),
        _ => {
            // Aqueducts without owner can always be removed.
            let mut owner = m.tile_owner(tile);
            if owner == OWNER_NONE {
                owner = p.company;
            }
            cb!(h.check_ownership(ctx, owner, 0))
        }
    }
}

/// `ClearTile_TunnelBridge` with `DoClearTunnel` and `DoClearBridge`.
pub fn clear_tunnel_bridge(p: &ClearTunnelBridge, h: &ClearTunnelBridgeHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let tunnel = map().is_tunnel(tile);
    if p.auto {
        return CmdResult::error(if tunnel { ERR_MUST_DEMOLISH_TUNNEL_FIRST } else { ERR_MUST_DEMOLISH_BRIDGE_FIRST });
    }
    if !check_allow_remove(p, h) {
        return CmdResult::context_error();
    }
    let m = map();
    let endtile = if tunnel { m.other_tunnel_end(tile) } else { m.other_bridge_end(tile) };
    if !cb!(h.tunnel_bridge_free(ctx, tile, endtile)) {
        return CmdResult::context_error();
    }
    if tunnel {
        cb!(h.set_tunnel_endtile(endtile));
    }
    // Removing a town tunnel or bridge depends on the town rating, and decreases it.
    if map().tile_owner(tile) == OWNER_TOWN && !p.editor && !cb!(h.town_remove(ctx, tile)) {
        return CmdResult::context_error();
    }

    let base_cost = cb!(h.clear_cost(tile, tunnel));
    let m = map();
    // With the ends.
    let len = m.tunnel_bridge_length(tile, endtile) + 2;

    if p.execute {
        if tunnel {
            cb!(h.remove_tunnel(ctx, tile, endtile, len));
        } else {
            // Read before removing the bridge.
            let direction = m.tunnel_bridge_direction(tile);
            let rail = m.tunnel_bridge_transport_type(tile) == TRANSPORT_RAIL;
            let owner = m.tile_owner(tile);
            let height = m.bridge_ramp_height(tile);
            cb!(h.remove_bridge_ramps(ctx, tile, endtile, len));
            let mut c = map().tile_add_diagdir(tile, direction as usize);
            while c != endtile {
                let m = map();
                // No trees appearing from 'nowhere' after removing the bridge.
                if m.is_normal_road_tile(c) && (m.ext(c).m6 >> 3) & 7 == ROADSIDE_TREES && height < m.tile_max_z(c) + 3 {
                    let e = m.ext_mut(c);
                    e.m6 = (e.m6 & !(7 << 3)) | ROADSIDE_PAVED << 3;
                }
                // `ClearBridgeMiddle`.
                m.base_mut(c).type_ &= !(3 << 2);
                cb!(h.mark_dirty(c, height - m.tile_height(c) as i32));
                c = map().tile_add_diagdir(c, direction as usize);
            }
            if rail {
                cb!(h.finish_rail_bridge(ctx, tile, endtile, direction, owner));
            }
        }
    }
    CmdResult::ok((len as i64).saturating_mul(base_cost))
}

/// The C ABI of the bridge and tunnel commands.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_bridge_foundation(tileh: u8, axis: u8) -> u8 {
        bridge_foundation(tileh, axis)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_bridge_len_cost_factor(length: i32) -> i32 {
        bridge_len_cost_factor(length)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_bridge(p: *const BuildBridge, h: *const BuildTunnelBridgeHost) -> CmdResult {
        unsafe { build_bridge(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_tunnel(p: *const BuildTunnel, h: *const BuildTunnelBridgeHost) -> CmdResult {
        unsafe { build_tunnel(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_clear_tunnel_bridge(p: *const ClearTunnelBridge, h: *const ClearTunnelBridgeHost) -> CmdResult {
        unsafe { clear_tunnel_bridge(&*p, &*h) }
    }
}
