/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of building road pieces (`CmdBuildRoad` in `src/road_cmd.cpp`, with `CheckRoadSlope`, `GetRoadFoundation`,
//! `_invalid_tileh_slopes_road` and the road map accessors of `src/road_map.h` it uses): the checks on every kind of
//! tile, the slopes and foundations, the cost and the changes of the map. The owner and town of the road, ownership,
//! vehicles, clearing tiles, converting road types, level crossings, the infrastructure counts and redraws are C++
//! callbacks.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// `RoadBit` bits and combinations.
pub const ROAD_NW: u8 = 1;
pub const ROAD_SW: u8 = 2;
pub const ROAD_SE: u8 = 4;
pub const ROAD_NE: u8 = 8;
pub const ROAD_X: u8 = ROAD_SW | ROAD_NE;
pub const ROAD_Y: u8 = ROAD_NW | ROAD_SE;
pub const ROAD_ALL: u8 = 15;

/// `INVALID_ROADTYPE`.
const INVALID_ROADTYPE: u8 = 0x3F;
/// `OWNER_TOWN` and `OWNER_NONE`.
const OWNER_TOWN: u8 = 0x0F;
const OWNER_NONE: u8 = 0x10;
/// `RoadTileType`.
const ROAD_TILE_NORMAL: u8 = 0;
const ROAD_TILE_CROSSING: u8 = 1;
const ROAD_TILE_DEPOT: u8 = 2;
/// `RailTileType::Normal`.
const RAIL_TILE_NORMAL: u8 = 0;
/// `TransportType::Road`.
const TRANSPORT_ROAD: u8 = 1;
/// `Roadside::GrassRoadWorks`.
const ROADSIDE_GRASS_ROAD_WORKS: u8 = 6;
/// `Foundation`.
const FOUNDATION_NONE: u8 = 0;
const FOUNDATION_LEVELED: u8 = 1;
const FOUNDATION_INCLINED_X: u8 = 2;
const FOUNDATION_INCLINED_Y: u8 = 3;
/// `SLOPE_STEEP`.
const SLOPE_STEEP: u8 = 0x10;
/// `VALID_LEVEL_CROSSING_SLOPES`: flat, EW, NS, WSE, SEN, ENW and NWS.
const VALID_LEVEL_CROSSING_SLOPES: u32 = 1 << 0 | 1 << 5 | 1 << 10 | 1 << 7 | 1 << 14 | 1 << 13 | 1 << 11;
/// `TUNNELBRIDGE_TRACKBIT_FACTOR`.
const TUNNELBRIDGE_TRACKBIT_FACTOR: u32 = 4;

/// The error messages of `CmdBuildRoad`.
pub const ERR_ROAD_WORKS_IN_PROGRESS: u8 = 1;
pub const ERR_ONEWAY_ROADS_CAN_T_HAVE_JUNCTION: u8 = 2;
pub const ERR_ALREADY_BUILT: u8 = 3;
pub const ERR_CROSSING_DISALLOWED_ROAD: u8 = 4;
pub const ERR_LAND_SLOPED_IN_WRONG_DIRECTION: u8 = 5;
pub const ERR_CROSSING_DISALLOWED_RAIL: u8 = 6;

/// `_invalid_tileh_slopes_road`: the inverse of the mixable road bits on a leveled slope, and of the allowed
/// straight roads on a slope (with and without a foundation), by non-steep slope.
const INVALID_TILEH_SLOPES_ROAD: [[u8; 15]; 2] = [
    [0, ROAD_NE | ROAD_SE, ROAD_NE | ROAD_NW, ROAD_NE, ROAD_NW | ROAD_SW, 0, ROAD_NW, 0, ROAD_SE | ROAD_SW, ROAD_SE, 0, 0, ROAD_SW, 0, 0],
    [0, 0, 0, ROAD_Y, 0, ROAD_ALL, ROAD_X, ROAD_ALL, 0, ROAD_X, ROAD_ALL, ROAD_ALL, ROAD_Y, ROAD_ALL, ROAD_ALL],
];

/// `MirrorRoadBits`.
pub fn mirror_road_bits(r: u8) -> u8 {
    (r & 3) << 2 | (r >> 2) & 3
}

/// `IsStraightRoad`.
pub fn is_straight_road(r: u8) -> bool {
    r == ROAD_X || r == ROAD_Y
}

/// `IsSlopeWithOneCornerRaised`.
fn one_corner_raised(s: u8) -> bool {
    matches!(s, 1 | 2 | 4 | 8)
}

/// `SlopeWithOneCornerRaised(GetHighestSlopeCorner(tileh))` of a steep slope.
fn steep_to_one_corner(s: u8) -> u8 {
    match s & 0x1F {
        0x1B => 1, // SLOPE_STEEP_W
        0x17 => 2, // SLOPE_STEEP_S
        0x1E => 4, // SLOPE_STEEP_E
        0x1D => 8, // SLOPE_STEEP_N
        _ => unreachable!("not a steep slope"),
    }
}

/// `GetRoadFoundation`.
pub fn road_foundation(tileh: u8, bits: u8) -> u8 {
    // Flat land and land without a road doesn't require a foundation.
    if tileh == 0 || bits == 0 {
        return FOUNDATION_NONE;
    }
    // Steep slopes behave the same as slopes with one corner raised.
    let tileh = if tileh & SLOPE_STEEP != 0 { steep_to_one_corner(tileh) } else { tileh };
    // Leveled road bits on a slope.
    if INVALID_TILEH_SLOPES_ROAD[0][tileh as usize] & bits == 0 {
        return FOUNDATION_LEVELED;
    }
    // Straight roads without foundation on a slope.
    if !one_corner_raised(tileh) && INVALID_TILEH_SLOPES_ROAD[1][tileh as usize] & bits == 0 {
        return FOUNDATION_NONE;
    }
    // Roads on steep slopes or on slopes with one corner raised.
    if bits == ROAD_X { FOUNDATION_INCLINED_X } else { FOUNDATION_INCLINED_Y }
}

/// `CheckRoadSlope`: `None` for `CMD_ERROR`, else the cost of the foundation; `pieces` loses the existing pieces
/// and may get the pieces completing an uphill road.
fn check_road_slope(tileh: u8, pieces: &mut u8, existing: u8, other: u8, build_on_slopes: bool, foundation_price: i64) -> Option<i64> {
    // Remove already built pieces; if we can't build anything stop here.
    *pieces &= !existing;
    if *pieces == 0 {
        return None;
    }
    // All road bit combinations are valid on flat land.
    if tileh == 0 {
        return Some(0);
    }
    // Steep slopes behave the same as slopes with one corner raised.
    let tileh = if tileh & SLOPE_STEEP != 0 { steep_to_one_corner(tileh) } else { tileh };

    // Roads on slopes.
    let type_bits = existing | *pieces;
    if build_on_slopes && INVALID_TILEH_SLOPES_ROAD[0][tileh as usize] & (other | type_bits) == 0 {
        // Adding leveling has to be paid for.
        return Some(if other | existing == 0 { foundation_price } else { 0 });
    }

    // Autocomplete uphill roads.
    *pieces |= mirror_road_bits(*pieces);
    let type_bits = existing | *pieces;

    // Uphill roads.
    if is_straight_road(type_bits) && (other == type_bits || other == 0) && INVALID_TILEH_SLOPES_ROAD[1][tileh as usize] & (other | type_bits) == 0 {
        // Slopes with foundation?
        if one_corner_raised(tileh) {
            // Prevent building on slopes if it isn't allowed; a foundation is paid for.
            if build_on_slopes {
                return Some(if other | existing == 0 { foundation_price } else { 0 });
            }
        } else {
            if existing.count_ones() == 1 && road_foundation(tileh, existing) == FOUNDATION_NONE {
                return Some(foundation_price);
            }
            return Some(0);
        }
    }
    None
}

/// Road map accessors (`src/road_map.h`).
impl MapState {
    fn set_road_bits(&mut self, t: TileIndex, r: u8, tram: bool) {
        let b = self.base_mut(t);
        if tram {
            b.m3 = (b.m3 & !0xF) | r;
        } else {
            b.m5 = (b.m5 & !0xF) | r;
        }
    }

    fn set_road_type(&mut self, t: TileIndex, tram: bool, rt: u8) {
        if tram {
            let m8 = &mut self.ext_mut(t).m8;
            *m8 = (*m8 & !(0x3F << 6)) | ((rt as u16) << 6);
        } else {
            let m4 = &mut self.base_mut(t).m4;
            *m4 = (*m4 & !0x3F) | rt;
        }
    }

    /// `GetRoadOwner`.
    pub fn road_owner_rtt(&self, t: TileIndex, tram: bool) -> u8 {
        if !tram {
            let normal = self.is_tile_type(t, TileType::Road) && self.road_tile_type(t) == ROAD_TILE_NORMAL;
            return (if normal { self.base(t).m1 } else { self.ext(t).m7 }) & 0x1F;
        }
        // Trams don't need OWNER_TOWN, and remapping OWNER_NONE to OWNER_TOWN makes it possible to store it in 4 bits.
        let o = self.base(t).m3 >> 4;
        if o == OWNER_TOWN { OWNER_NONE } else { o }
    }

    fn set_road_owner(&mut self, t: TileIndex, tram: bool, o: u8) {
        if !tram {
            let normal = self.is_tile_type(t, TileType::Road) && self.road_tile_type(t) == ROAD_TILE_NORMAL;
            let v = if normal { &mut self.base_mut(t).m1 } else { &mut self.ext_mut(t).m7 };
            *v = (*v & !0x1F) | (o & 0x1F);
        } else {
            let o = if o == OWNER_NONE { OWNER_TOWN } else { o };
            let m3 = &mut self.base_mut(t).m3;
            *m3 = (*m3 & 0xF) | (o << 4);
        }
    }

    /// `GetDisallowedRoadDirections`.
    fn road_drd(&self, t: TileIndex) -> u8 {
        (self.base(t).m5 >> 4) & 3
    }

    fn set_road_drd(&mut self, t: TileIndex, drd: u8) {
        let m5 = &mut self.base_mut(t).m5;
        *m5 = (*m5 & !0x30) | (drd << 4);
    }

    /// `GetCrossingRoadBits`.
    fn crossing_road_bits(&self, t: TileIndex) -> u8 {
        if self.base(t).m5 & 1 == 0 { ROAD_X } else { ROAD_Y }
    }

    /// `MakeRoadNormal`.
    #[allow(clippy::too_many_arguments)]
    fn make_road_normal(&mut self, t: TileIndex, bits: u8, road_rt: u8, tram_rt: u8, town: u16, road: u8, tram: u8) {
        let b = self.base_mut(t);
        b.type_ = (b.type_ & 0x0F) | ((TileType::Road as u8) << 4);
        b.m1 = (b.m1 & !0x1F) | (road & 0x1F);
        b.m2 = town;
        b.m3 = if tram_rt != INVALID_ROADTYPE { bits } else { 0 };
        b.m5 = if road_rt != INVALID_ROADTYPE { bits } else { 0 };
        let e = self.ext_mut(t);
        e.m6 &= 0x03;
        e.m7 = 0;
        e.m8 = 0;
        self.set_road_type(t, false, road_rt);
        self.set_road_type(t, true, tram_rt);
        self.set_road_owner(t, true, tram);
    }
}

/// The C++ parts of building roads; `ctx` is the C++ command context, which keeps the error of a failed check.
#[repr(C)]
pub struct BuildRoadHost {
    pub ctx: *mut c_void,
    /// `CheckOwnership(owner, tile)`; with an invalid `tile`, `CheckOwnership(owner)` and only when the owner is a
    /// valid company.
    pub check_ownership: unsafe extern "C" fn(ctx: *mut c_void, owner: u8, tile: u32) -> bool,
    /// `CheckTileOwnership(tile)`.
    pub check_tile_ownership: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// `EnsureNoVehicleOnGround(tile)`.
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// `TunnelBridgeIsFree` between both ends.
    pub tunnel_bridge_free: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, end: u32) -> bool,
    /// `Command<Commands::LandscapeClear>::Do(flags, tile)`, its cost in `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
    /// `Command<Commands::ConvertRoad>::Do(flags, tile, tile, rt, false)`, its cost in `cost`.
    pub convert_road: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, rt: u8, cost: *mut i64) -> bool,
    /// `RoadNoLevelCrossing(rt)`, `RailNoLevelCrossings(railtype)`, `HasPowerOnRoad(enginetype, tiletype)`.
    pub road_no_level_crossing: unsafe extern "C" fn(rt: u8) -> bool,
    pub rail_no_level_crossings: unsafe extern "C" fn(railtype: u8) -> bool,
    pub has_power_on_road: unsafe extern "C" fn(enginetype: u8, tiletype: u8) -> bool,
    /// `RoadBuildCost(rt)`.
    pub build_cost: unsafe extern "C" fn(rt: u8) -> i64,
    /// `GetAnyRoadBits(tile, rtt)`.
    pub any_road_bits: unsafe extern "C" fn(tile: u32, tram: bool) -> u8,
    /// The road axis of a drive through stop (`GetDriveThroughStopAxis`), or 0xFF when the tile is not one.
    pub drive_through_axis: unsafe extern "C" fn(tile: u32) -> u8,
    /// Make a level crossing of a rail tile (with its rail infrastructure, signals and redraws).
    pub make_crossing: unsafe extern "C" fn(tile: u32, company: u8, road_axis: u8, rt: u8, tram: bool, town: u16),
    /// `UpdateCompanyRoadInfrastructure(rt, owner, count)`.
    pub update_infrastructure: unsafe extern "C" fn(rt: u8, owner: u8, count: u32),
    /// `MarkTileDirtyByTile` and `MarkBridgeDirty`.
    pub mark_dirty: unsafe extern "C" fn(tile: u32),
    pub mark_bridge_dirty: unsafe extern "C" fn(tile: u32),
}

/// The parameters of `CmdBuildRoad`, after the owner and the town are known.
#[repr(C)]
pub struct BuildRoad {
    pub tile: u32,
    pub pieces: u8,
    pub rt: u8,
    pub tram: bool,
    pub toggle_drd: u8,
    pub town: u16,
    pub company: u8,
    pub execute: bool,
    /// `_settings_game.construction.build_on_slopes` and `crossing_with_competitor`.
    pub build_on_slopes: bool,
    pub crossing_with_competitor: bool,
    /// The company is `OWNER_TOWN` or `OWNER_DEITY` (before ownership checks).
    pub town_or_deity: bool,
    /// `_price[Price::BuildFoundation]`.
    pub foundation_price: i64,
}

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// What `CmdBuildRoad` does with a tile.
enum Kind {
    /// Build on the tile as it is.
    Build,
    /// Clear the tile first.
    Clear,
}

/// `CmdBuildRoad`.
pub fn build_road(p: &BuildRoad, h: &BuildRoadHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let tram = p.tram;
    let company = p.company;
    let mut rt = p.rt;
    let mut pieces = p.pieces;
    let mut cost: i64 = 0;
    let mut existing: u8 = 0;
    let mut other_bits: u8 = 0;
    let m = map();
    let tileh = m.tile_slope_z(tile).0;

    let kind = match TileType::from_bits(m.tile_type(tile)) {
        Some(TileType::Road) => match m.road_tile_type(tile) {
            ROAD_TILE_NORMAL => 'normal: {
                if (m.ext(tile).m6 >> 3) & 7 >= ROADSIDE_GRASS_ROAD_WORKS {
                    return CmdResult::error(ERR_ROAD_WORKS_IN_PROGRESS);
                }
                other_bits = m.road_bits(tile, (!tram) as u8);
                if !m.has_tile_road_type(tile, (tram) as u8) {
                    break 'normal Kind::Build;
                }
                existing = m.road_bits(tile, (tram) as u8);
                let crossing = !is_straight_road(existing | pieces);
                if !tram && (m.road_drd(tile) != 0 || p.toggle_drd != 0) && crossing {
                    // Junctions cannot be one-way.
                    return CmdResult::error(ERR_ONEWAY_ROADS_CAN_T_HAVE_JUNCTION);
                }
                if existing & pieces == pieces {
                    // Only set the (dis)allowed road directions.
                    if p.toggle_drd != 0 && !tram {
                        let owner = m.road_owner_rtt(tile, tram);
                        if owner != OWNER_NONE && !cb!(h.check_ownership(ctx, owner, tile)) {
                            return CmdResult::context_error();
                        }
                        let dis_existing = m.road_drd(tile);
                        let dis_new = dis_existing ^ p.toggle_drd;
                        // Removing disallowed directions breaks up deadlocks, but adding them can break
                        // articulated vehicles: only check vehicles when bits are not only removed.
                        if dis_existing.count_ones() <= dis_new.count_ones() && !cb!(h.no_vehicle(ctx, tile)) {
                            return CmdResult::context_error();
                        }
                        // Ignore half built tiles.
                        if p.execute && is_straight_road(existing) {
                            map().set_road_drd(tile, dis_new);
                            cb!(h.mark_dirty(tile));
                        }
                        return CmdResult::ok(0);
                    }
                    return CmdResult::error(ERR_ALREADY_BUILT);
                }
                // Disallow breaking the end of line of someone else, so trams can still reverse on this tile.
                if tram && existing.count_ones() == 1 {
                    let owner = m.road_owner_rtt(tile, tram);
                    // Checked only for a valid company (C++).
                    if !cb!(h.check_ownership(ctx, owner, 0xFFFF_FFFF)) {
                        return CmdResult::context_error();
                    }
                }
                Kind::Build
            }
            ROAD_TILE_CROSSING => {
                if cb!(h.road_no_level_crossing(rt)) {
                    return CmdResult::error(ERR_CROSSING_DISALLOWED_ROAD);
                }
                other_bits = m.crossing_road_bits(tile);
                if pieces & !other_bits & ROAD_ALL != 0 {
                    Kind::Clear
                } else {
                    // Both road bits are paid for.
                    pieces = other_bits;
                    if m.has_tile_road_type(tile, (tram) as u8) {
                        return CmdResult::error(ERR_ALREADY_BUILT);
                    }
                    Kind::Build
                }
            }
            ROAD_TILE_DEPOT => {
                if cb!(h.any_road_bits(tile, tram)) & pieces == pieces {
                    return CmdResult::error(ERR_ALREADY_BUILT);
                }
                Kind::Clear
            }
            t => unreachable!("invalid road tile type {t}"),
        },
        Some(TileType::Railway) => 'rail: {
            if tileh & SLOPE_STEEP != 0 {
                return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION);
            }
            // Level crossings may only be built on these slopes.
            if VALID_LEVEL_CROSSING_SLOPES & (1 << tileh) == 0 {
                return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION);
            }
            if !p.crossing_with_competitor && !p.town_or_deity && !cb!(h.check_tile_ownership(ctx, tile)) {
                return CmdResult::context_error();
            }
            if m.rail_tile_type(tile) != RAIL_TILE_NORMAL {
                break 'rail Kind::Clear;
            }
            if cb!(h.road_no_level_crossing(rt)) {
                return CmdResult::error(ERR_CROSSING_DISALLOWED_ROAD);
            }
            if cb!(h.rail_no_level_crossings(m.rail_type(tile))) {
                return CmdResult::error(ERR_CROSSING_DISALLOWED_RAIL);
            }
            // `Axis`: X 0, Y 1.
            let road_axis = match m.track_bits(tile) {
                1 if pieces & ROAD_X == 0 => 1,
                2 if pieces & ROAD_Y == 0 => 0,
                _ => break 'rail Kind::Clear,
            };
            if !cb!(h.no_vehicle(ctx, tile)) {
                return CmdResult::context_error();
            }
            if p.execute {
                cb!(h.make_crossing(tile, company, road_axis, rt, tram, p.town));
            }
            return CmdResult::ok(2i64.saturating_mul(cb!(h.build_cost(rt))));
        }
        Some(TileType::Station) => 'station: {
            if cb!(h.any_road_bits(tile, tram)) & pieces == pieces {
                return CmdResult::error(ERR_ALREADY_BUILT);
            }
            let axis = cb!(h.drive_through_axis(tile));
            if axis == 0xFF {
                break 'station Kind::Clear;
            }
            let curbits = if axis == 0 { ROAD_X } else { ROAD_Y };
            if pieces & !curbits & ROAD_ALL != 0 {
                break 'station Kind::Clear;
            }
            // Both road bits are paid for.
            pieces = curbits;
            if m.has_tile_road_type(tile, (tram) as u8) {
                return CmdResult::error(ERR_ALREADY_BUILT);
            }
            Kind::Build
        }
        Some(TileType::TunnelBridge) => 'tb: {
            if m.tunnel_bridge_transport_type(tile) != TRANSPORT_ROAD {
                break 'tb Kind::Clear;
            }
            // Only allow building the outer road bit, so building long roads stops at existing bridges.
            let dir = m.tunnel_bridge_direction(tile);
            if mirror_road_bits(diagdir_to_road_bits(dir)) != pieces {
                break 'tb Kind::Clear;
            }
            if m.has_tile_road_type(tile, (tram) as u8) {
                return CmdResult::error(ERR_ALREADY_BUILT);
            }
            // Don't allow adding a road type to the bridge/tunnel when vehicles are already driving on it.
            if !cb!(h.tunnel_bridge_free(ctx, tile, other_tunnel_bridge_end(m, tile))) {
                return CmdResult::context_error();
            }
            Kind::Build
        }
        _ => Kind::Clear,
    };
    let need_to_clear = matches!(kind, Kind::Clear);

    if need_to_clear {
        let mut c = 0;
        if !cb!(h.landscape_clear(ctx, tile, &mut c)) {
            return CmdResult::context_error();
        }
        cost = cost.saturating_add(c);
    }

    if other_bits != pieces {
        // Check the foundation/slopes when adding road/tram bits; a foundation needs building on slopes.
        match check_road_slope(tileh, &mut pieces, existing, other_bits, p.build_on_slopes, p.foundation_price) {
            Some(c) if c == 0 || p.build_on_slopes => cost = cost.saturating_add(c),
            _ => return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION),
        }
    }

    let m = map();
    if !need_to_clear {
        if m.is_tile_type(tile, TileType::Road) {
            // Don't put the pieces that already exist.
            pieces &= !existing;
            // The new road bits need the same foundation as the other existing road type.
            if m.road_tile_type(tile) == ROAD_TILE_NORMAL {
                let slope = m.tile_slope_z(tile).0;
                let found_new = road_foundation(slope, pieces | existing);
                let bits = m.road_bits(tile, (!tram) as u8);
                if bits != 0 && road_foundation(slope, bits) != found_new {
                    return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION);
                }
            }
        }

        if !cb!(h.no_vehicle(ctx, tile)) {
            return CmdResult::context_error();
        }

        if m.is_tile_type(tile, TileType::Road) && m.road_tile_type(tile) == ROAD_TILE_NORMAL {
            // Different road types: convert only if vehicles of the new road type are not powered on the present
            // one and vehicles of the present road type are powered on the new one.
            let existing_rt = m.road_type(tile, (tram) as u8);
            if existing_rt != INVALID_ROADTYPE && existing_rt != rt {
                if cb!(h.has_power_on_road(rt, existing_rt)) {
                    rt = existing_rt;
                } else if cb!(h.has_power_on_road(existing_rt, rt)) {
                    let mut c = 0;
                    if !cb!(h.convert_road(ctx, tile, rt, &mut c)) {
                        return CmdResult::context_error();
                    }
                    cost = cost.saturating_add(c);
                } else {
                    return CmdResult::cmd_error();
                }
            }
        }
    }

    let m = map();
    let mut num_pieces = if !need_to_clear && m.is_tile_type(tile, TileType::TunnelBridge) {
        // There are 2 pieces on every tile of the bridge or tunnel.
        2 * (m.tunnel_bridge_length(other_tunnel_bridge_end(m, tile), tile) + 2)
    } else {
        pieces.count_ones()
    };
    cost = cost.saturating_add((num_pieces as i64).saturating_mul(cb!(h.build_cost(rt))));

    if p.execute {
        let m = map();
        match TileType::from_bits(m.tile_type(tile)) {
            Some(TileType::Road) => {
                let rttype = m.road_tile_type(tile);
                if existing == 0 || rttype == ROAD_TILE_CROSSING {
                    m.set_road_type(tile, tram, rt);
                    m.set_road_owner(tile, tram, company);
                    // `SetTownIndex`.
                    if !tram {
                        m.base_mut(tile).m2 = p.town;
                    }
                }
                if rttype != ROAD_TILE_CROSSING {
                    m.set_road_bits(tile, existing | pieces, tram);
                }
            }
            Some(TileType::TunnelBridge) => {
                let other_end = other_tunnel_bridge_end(m, tile);
                m.set_road_type(other_end, tram, rt);
                m.set_road_type(tile, tram, rt);
                m.set_road_owner(other_end, tram, company);
                m.set_road_owner(tile, tram, company);
                // Mark tiles dirty that have been repaved.
                if m.is_tunnel(tile) {
                    cb!(h.mark_dirty(other_end));
                    cb!(h.mark_dirty(tile));
                } else {
                    cb!(h.mark_bridge_dirty(tile));
                }
            }
            Some(TileType::Station) => {
                m.set_road_type(tile, tram, rt);
                m.set_road_owner(tile, tram, company);
            }
            _ => {
                let (road_rt, tram_rt) = if tram { (INVALID_ROADTYPE, rt) } else { (rt, INVALID_ROADTYPE) };
                m.make_road_normal(tile, pieces, road_rt, tram_rt, p.town, company, company);
            }
        }

        // Update company infrastructure count.
        let m = map();
        if m.is_tile_type(tile, TileType::TunnelBridge) {
            num_pieces *= TUNNELBRIDGE_TRACKBIT_FACTOR;
        }
        cb!(h.update_infrastructure(rt, m.road_owner_rtt(tile, tram), num_pieces));

        if !tram && m.is_tile_type(tile, TileType::Road) && m.road_tile_type(tile) == ROAD_TILE_NORMAL {
            existing |= pieces;
            let drd = if is_straight_road(existing) { m.road_drd(tile) ^ p.toggle_drd } else { 0 };
            m.set_road_drd(tile, drd);
        }

        cb!(h.mark_dirty(tile));
    }
    CmdResult::ok(cost)
}

/// `DiagDirToRoadBits`.
fn diagdir_to_road_bits(d: u8) -> u8 {
    [ROAD_NE, ROAD_SE, ROAD_SW, ROAD_NW][d as usize]
}

/// `GetOtherTunnelBridgeEnd`.
fn other_tunnel_bridge_end(m: &MapState, t: TileIndex) -> TileIndex {
    if m.is_tunnel(t) { m.other_tunnel_end(t) } else { m.other_bridge_end(t) }
}

/// The C ABI of building roads.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_road(p: *const BuildRoad, h: *const BuildRoadHost) -> CmdResult {
        unsafe { build_road(&*p, &*h) }
    }
}
