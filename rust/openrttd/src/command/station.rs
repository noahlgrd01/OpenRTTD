/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of building and removing stations (`src/station_cmd.cpp`): `CheckBuildableTile`, `CheckFlatLandRoadStop`,
//! `CalculateRoadStopCost`, the tiles of `CmdBuildRoadStop`, `RemoveGenericRoadStop`, `CheckFlatLandRailStation`,
//! `CalculateRailStationCost`, `RemoveFromRailBaseStation`, `CheckFlatLandAirport`, the site checks of `CmdBuildDock`,
//! `FindDockLandPart` and the checks of `RemoveDock`. The station, road stop
//! and NewGRF objects, ownership and vehicle checks, sub-commands, road type properties, company infrastructure
//! and redraws are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use super::road::{can_build_depot_by_tileh, may_have_road};
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// The error messages of the station commands, translated by C++.
pub const ERR_MUST_DEMOLISH_BRIDGE_FIRST: u8 = 1;
pub const ERR_FLAT_LAND_REQUIRED: u8 = 2;
pub const ERR_DRIVE_THROUGH_DIRECTION: u8 = 3;
pub const ERR_DRIVE_THROUGH_CORNER: u8 = 4;
pub const ERR_DRIVE_THROUGH_JUNCTION: u8 = 5;
pub const ERR_ADJOINS_MORE_THAN_ONE_EXISTING: u8 = 6;
pub const ERR_DRIVE_THROUGH_ON_TOWN_ROAD: u8 = 7;
pub const ERR_NO_SUITABLE_ROAD: u8 = 8;
pub const ERR_THERE_IS_NO_ROAD: u8 = 9;
pub const ERR_THERE_IS_NO_STATION: u8 = 10;
pub const ERR_MUST_REMOVE_SIGNALS_FIRST: u8 = 11;
pub const ERR_SITE_UNSUITABLE: u8 = 12;

/// `StationType`.
const STATION_TRUCK: u8 = 2;
const STATION_BUS: u8 = 3;
const STATION_ROAD_WAYPOINT: u8 = 8;
/// `GFX_TRUCK_BUS_DRIVETHROUGH_OFFSET`.
const GFX_DRIVETHROUGH_OFFSET: u8 = 4;
/// `OWNER_TOWN` and `OWNER_NONE`.
const OWNER_TOWN: u8 = 0x0F;
const OWNER_NONE: u8 = 0x10;
/// `INVALID_ROADTYPE` and `INVALID_STATION`.
const INVALID_ROADTYPE: u8 = 0x3F;
pub const INVALID_STATION: u16 = 0xFFFF;
/// `ROAD_X` and `ROAD_Y`.
const ROAD_X: u8 = 0x0A;
const ROAD_Y: u8 = 0x05;
/// `ROAD_STOP_TRACKBIT_FACTOR`.
const ROAD_STOP_TRACKBIT_FACTOR: i32 = 2;
/// Slopes.
const SLOPE_FLAT: u8 = 0;
const SLOPE_STEEP: u8 = 0x10;

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// `AxisToRoadBits`.
fn axis_to_road_bits(axis: u8) -> u8 {
    if axis == 0 { ROAD_X } else { ROAD_Y }
}

impl MapState {
    /// `IsNormalRoadTile`, with the road and tram bits.
    pub(crate) fn normal_road_bits(&self, t: TileIndex) -> Option<(u8, u8)> {
        (self.is_tile_type(t, TileType::Road) && self.road_tile_type(t) == 0).then(|| (self.road_bits(t, 0), self.road_bits(t, 1)))
    }
}

/// `CheckBuildableTile`: the cost of the foundation, or the error; the height of the first tile is kept in
/// `allowed_z`, which the other tiles must have.
#[allow(clippy::too_many_arguments)]
pub fn check_buildable_tile(
    tile: TileIndex,
    invalid_dirs: u8,
    allowed_z: &mut i32,
    allow_steep: bool,
    check_bridge: bool,
    build_on_slopes: bool,
    foundation_price: i64,
    h: &BuildableHost,
) -> Result<i64, CmdResult> {
    let m = map();
    if check_bridge && m.is_bridge_above(tile) {
        return Err(CmdResult::error(ERR_MUST_DEMOLISH_BRIDGE_FIRST));
    }
    if !cb!(h.no_vehicle(h.ctx, tile)) {
        return Err(CmdResult::context_error());
    }
    let m = map();
    let (tileh, z) = m.tile_slope_z(tile);
    // No steep slopes, and no slopes at all without building on slopes.
    if (!allow_steep && tileh & SLOPE_STEEP != 0) || (!build_on_slopes && tileh != SLOPE_FLAT) {
        return Err(CmdResult::error(ERR_FLAT_LAND_REQUIRED));
    }
    let mut cost = 0;
    // `GetSlopeMaxZ`.
    let flat_z = z + if tileh == SLOPE_FLAT {
        0
    } else if tileh & SLOPE_STEEP != 0 {
        2
    } else {
        1
    };
    if tileh != SLOPE_FLAT {
        // Not facing a slope in an invalid direction.
        for dir in 0..4u8 {
            if invalid_dirs & (1 << dir) != 0 && !can_build_depot_by_tileh(dir, tileh) {
                return Err(CmdResult::error(ERR_FLAT_LAND_REQUIRED));
            }
        }
        cost = foundation_price;
    }
    // The height of the first tile.
    if *allowed_z < 0 {
        *allowed_z = flat_z;
    } else if *allowed_z != flat_z {
        return Err(CmdResult::error(ERR_FLAT_LAND_REQUIRED));
    }
    Ok(cost)
}

/// The C++ parts of checking a tile for stations; `ctx` is the C++ command context, which keeps the error of a
/// failed check.
#[repr(C)]
pub struct BuildableHost {
    pub ctx: *mut c_void,
    /// `EnsureNoVehicleOnGround(tile)`.
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
}

/// The C++ parts of checking and building road stops.
#[repr(C)]
pub struct RoadStopHost {
    pub ctx: *mut c_void,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// `IsRoadStationBridgeAboveOk(tile, spec, station_type, layout)`.
    pub bridge_above_ok: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, layout: u8) -> bool,
    /// The error of clearing the station tile automatically (`ClearTile_Station(tile, DoCommandFlag::Auto)`).
    pub station_in_the_way: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// `CheckOwnership(owner)`.
    pub check_ownership: unsafe extern "C" fn(ctx: *mut c_void, owner: u8) -> bool,
    /// `Company::IsValidID(owner)`.
    pub valid_company: unsafe extern "C" fn(owner: u8) -> bool,
    /// `HasPowerOnRoad(enginetype, tiletype)` and `RoadBuildCost(roadtype)`.
    pub has_power_on_road: unsafe extern "C" fn(enginetype: u8, tiletype: u8) -> bool,
    pub road_build_cost: unsafe extern "C" fn(roadtype: u8) -> i64,
    /// `Command<Commands::LandscapeClear>::Do(flags, tile)`, its cost in `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
    /// Remove the road stop already on a tile, replaced by the new one.
    pub remove_stop: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// Create the road stop of a tile, and add it to the station.
    pub add_stop: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// `UpdateCompanyRoadInfrastructure(rt, owner, count)`.
    pub road_infrastructure: unsafe extern "C" fn(rt: u8, owner: u8, count: i32),
    /// Make the road stop tile (drive-through or bay).
    pub make_stop: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, road_owner: u8, tram_owner: u8, road_rt: u8, tram_rt: u8),
    /// The station infrastructure, the custom spec, the random bits, the animation and redrawing.
    pub finish_stop: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
}

/// The parameters of `CalculateRoadStopCost` and of building the road stop tiles.
#[repr(C)]
pub struct RoadStop {
    /// The tiles of the area, in the order of its iterator.
    pub tiles: *const u32,
    pub count: u32,
    pub drive_through: bool,
    pub station_type: u8,
    pub axis: u8,
    /// The entrance of a bay stop.
    pub ddir: u8,
    /// Whether building over existing road stops of one station is allowed; that station, or `INVALID_STATION`
    /// for any station.
    pub join_existing: bool,
    pub station: u16,
    /// The road type to build, or `INVALID_ROADTYPE` when a road is required; whether it is a tram type.
    pub rt: u8,
    pub rt_is_tram: bool,
    pub unit_cost: i64,
    /// The settings and `_price[Price::BuildFoundation]`.
    pub build_on_slopes: bool,
    pub road_stop_on_town_road: bool,
    pub road_stop_on_competitor_road: bool,
    pub foundation_price: i64,
    /// `_current_company`.
    pub company: u8,
}

/// `CheckFlatLandRoadStop`: the cost of a tile, or the error.
fn check_flat_land_road_stop(p: &mut RoadStop, h: &RoadStopHost, tile: TileIndex, allowed_z: &mut i32, invalid_dirs: u8) -> Result<i64, CmdResult> {
    let ctx = h.ctx;
    let mut cost = check_buildable_tile(
        tile,
        invalid_dirs,
        allowed_z,
        !p.drive_through,
        false,
        p.build_on_slopes,
        p.foundation_price,
        &BuildableHost { ctx, no_vehicle: h.no_vehicle },
    )?;
    let layout = if p.drive_through { GFX_DRIVETHROUGH_OFFSET + p.axis } else { invalid_dirs.trailing_zeros() as u8 };
    if !cb!(h.bridge_above_ok(ctx, tile, layout)) {
        return Err(CmdResult::context_error());
    }

    let m = map();
    // Building over existing road stops: of any station, or of exactly one.
    if p.join_existing && m.is_tile_type(tile, TileType::Station) {
        let st_type = m.station_type(tile);
        if !matches!(st_type, STATION_TRUCK | STATION_BUS | STATION_ROAD_WAYPOINT)
            || st_type != p.station_type
            || p.drive_through != m.is_drive_through_stop_tile(tile)
        {
            cb!(h.station_in_the_way(ctx, tile));
            return Err(CmdResult::context_error());
        }
        // A drive-through stop in the wrong direction.
        if p.drive_through && m.drive_through_stop_axis(tile) != p.axis {
            return Err(CmdResult::error(ERR_DRIVE_THROUGH_DIRECTION));
        }
        let st = m.station_index(tile);
        if p.station == INVALID_STATION {
            p.station = st;
        } else if p.station != st {
            return Err(CmdResult::error(ERR_ADJOINS_MORE_THAN_ONE_EXISTING));
        }
        return Ok(cost);
    }

    let normal = m.normal_road_bits(tile);
    let build_over_road = p.drive_through && normal.is_some();
    // Road bits in the wrong direction.
    let rb = normal.map_or(0, |(r, t)| r | t);
    if build_over_road && rb & axis_to_road_bits(p.axis ^ 1) != 0 {
        return Err(CmdResult::error(match rb.count_ones() {
            1 => ERR_DRIVE_THROUGH_DIRECTION,
            2 if rb == ROAD_X || rb == ROAD_Y => ERR_DRIVE_THROUGH_DIRECTION,
            2 => ERR_DRIVE_THROUGH_CORNER,
            _ => ERR_DRIVE_THROUGH_JUNCTION,
        }));
    }

    let rt = p.rt;
    let rt_is_road = rt != INVALID_ROADTYPE && !p.rt_is_tram;
    let rt_is_tram = rt != INVALID_ROADTYPE && p.rt_is_tram;
    if build_over_road {
        // A road: can a road stop be built over it?
        let road_rt = m.road_type(tile, 0);
        if road_rt != INVALID_ROADTYPE {
            let road_owner = m.road_owner_rtt(tile, false);
            if road_owner == OWNER_TOWN {
                if !p.road_stop_on_town_road {
                    return Err(CmdResult::error(ERR_DRIVE_THROUGH_ON_TOWN_ROAD));
                }
            } else if !p.road_stop_on_competitor_road && road_owner != OWNER_NONE && !cb!(h.check_ownership(ctx, road_owner)) {
                return Err(CmdResult::context_error());
            }
            let m = map();
            let num_pieces = m.road_bits(tile, 0).count_ones() as i64;
            if rt_is_road && !cb!(h.has_power_on_road(rt, road_rt)) {
                return Err(CmdResult::error(ERR_NO_SUITABLE_ROAD));
            }
            // `GetDisallowedRoadDirections`.
            if (m.base(tile).m5 >> 4) & 3 != 0 && road_owner != OWNER_TOWN && road_owner != OWNER_NONE && !cb!(h.check_ownership(ctx, road_owner)) {
                return Err(CmdResult::context_error());
            }
            cost = cost.saturating_add(cb!(h.road_build_cost(road_rt)).saturating_mul(2 - num_pieces));
        } else if rt_is_road {
            cost = cost.saturating_add(cb!(h.road_build_cost(rt)).saturating_mul(2));
        }

        // A tram track: can a tram stop be built over it?
        let m = map();
        let tram_rt = m.road_type(tile, 1);
        if tram_rt != INVALID_ROADTYPE {
            let tram_owner = m.road_owner_rtt(tile, true);
            // Not breaking the end of line of someone else: trams must still reverse on the tile.
            if cb!(h.valid_company(tram_owner))
                && (!p.road_stop_on_competitor_road || m.road_bits(tile, 1).count_ones() == 1)
                && !cb!(h.check_ownership(ctx, tram_owner))
            {
                return Err(CmdResult::context_error());
            }
            let num_pieces = map().road_bits(tile, 1).count_ones() as i64;
            if rt_is_tram && !cb!(h.has_power_on_road(rt, tram_rt)) {
                return Err(CmdResult::error(ERR_NO_SUITABLE_ROAD));
            }
            cost = cost.saturating_add(cb!(h.road_build_cost(tram_rt)).saturating_mul(2 - num_pieces));
        } else if rt_is_tram {
            cost = cost.saturating_add(cb!(h.road_build_cost(rt)).saturating_mul(2));
        }
    } else if rt == INVALID_ROADTYPE {
        return Err(CmdResult::error(ERR_THERE_IS_NO_ROAD));
    } else {
        let mut c = 0;
        if !cb!(h.landscape_clear(ctx, tile, &mut c)) {
            return Err(CmdResult::context_error());
        }
        cost = cost.saturating_add(c);
        cost = cost.saturating_add(cb!(h.road_build_cost(rt)).saturating_mul(2));
    }
    Ok(cost)
}

/// `CalculateRoadStopCost`: the cost of the new road stops of an area; the station built over is kept in
/// `station`.
pub fn road_stop_cost(p: &mut RoadStop, h: &RoadStopHost) -> CmdResult {
    let invalid_dirs = if p.drive_through { if p.axis == 0 { 0x05 } else { 0x0A } } else { 1 << p.ddir };
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let mut allowed_z = -1;
    let mut cost: i64 = 0;
    for &tile in tiles {
        let c = match check_flat_land_road_stop(p, h, tile, &mut allowed_z, invalid_dirs) {
            Ok(c) => c,
            Err(e) => return e,
        };
        // Only the costs of new road stops.
        if !map().is_any_road_stop_tile(tile) {
            cost = cost.saturating_add(c);
            cost = cost.saturating_add(p.unit_cost);
        }
    }
    CmdResult::ok(cost)
}

/// The tiles of `CmdBuildRoadStop` when executing it.
pub fn build_road_stop_tiles(p: &RoadStop, h: &RoadStopHost) {
    let ctx = h.ctx;
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    for &tile in tiles {
        // The road types and owners before clearing the tile.
        let m = map();
        let road = may_have_road(m, tile);
        let mut road_rt = if road { m.road_type(tile, 0) } else { INVALID_ROADTYPE };
        let mut tram_rt = if road { m.road_type(tile, 1) } else { INVALID_ROADTYPE };
        let road_owner = if road_rt != INVALID_ROADTYPE { m.road_owner_rtt(tile, false) } else { p.company };
        let tram_owner = if tram_rt != INVALID_ROADTYPE { m.road_owner_rtt(tile, true) } else { p.company };

        if m.is_station_road_stop_tile(tile) {
            cb!(h.remove_stop(ctx, tile));
        }
        cb!(h.add_stop(ctx, tile));

        if p.drive_through {
            // The road bits of a normal road tile are replaced by the stop.
            if let Some((r, t)) = map().normal_road_bits(tile) {
                cb!(h.road_infrastructure(road_rt, road_owner, -(r.count_ones() as i32)));
                cb!(h.road_infrastructure(tram_rt, tram_owner, -(t.count_ones() as i32)));
            }
        }
        if road_rt == INVALID_ROADTYPE && !p.rt_is_tram {
            road_rt = p.rt;
        }
        if tram_rt == INVALID_ROADTYPE && p.rt_is_tram {
            tram_rt = p.rt;
        }
        cb!(h.make_stop(ctx, tile, road_owner, tram_owner, road_rt, tram_rt));
        cb!(h.road_infrastructure(road_rt, road_owner, ROAD_STOP_TRACKBIT_FACTOR));
        cb!(h.road_infrastructure(tram_rt, tram_owner, ROAD_STOP_TRACKBIT_FACTOR));
        cb!(h.finish_stop(ctx, tile));
    }
}

/// The C++ parts of removing road stops.
#[repr(C)]
pub struct RemoveRoadStopHost {
    pub ctx: *mut c_void,
    /// `RemoveRoadStop(tile, flags)` or `RemoveRoadWaypointStop(tile, flags)`, its cost in `cost`.
    pub remove: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
    /// `ClosestTownFromTile(tile, UINT_MAX)->index`.
    pub closest_town: unsafe extern "C" fn(tile: u32) -> u16,
    /// `UpdateCompanyRoadInfrastructure(rt, owner, count)`.
    pub road_infrastructure: unsafe extern "C" fn(rt: u8, owner: u8, count: i32),
}

/// The parameters of `RemoveGenericRoadStop`.
#[repr(C)]
pub struct RemoveRoadStop {
    pub tiles: *const u32,
    pub count: u32,
    pub waypoint: bool,
    /// Remove the own roads of drive-through stops.
    pub remove_road: bool,
    pub execute: bool,
    pub company: u8,
}

/// `RemoveGenericRoadStop`: remove the road stops or road waypoints of an area, restoring the roads of
/// drive-through stops.
pub fn remove_road_stops(p: &RemoveRoadStop, h: &RemoveRoadStopHost) -> CmdResult {
    let ctx = h.ctx;
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let mut cost: i64 = 0;
    // No error yet: "there is no station".
    let mut failed = false;
    let mut had_success = false;
    for &tile in tiles {
        let m = map();
        // Only road stops of the right kind.
        if !m.is_any_road_stop_tile(tile) || (m.station_type(tile) == STATION_ROAD_WAYPOINT) != p.waypoint {
            continue;
        }
        // The roads to restore after removing the stop.
        let mut road_bits = 0;
        let mut road_type = [INVALID_ROADTYPE; 2];
        let mut road_owner = [OWNER_NONE; 2];
        if m.is_drive_through_stop_tile(tile) {
            for rtt in 0..2 {
                road_type[rtt] = m.road_type(tile, rtt as u8);
                if road_type[rtt] == INVALID_ROADTYPE {
                    continue;
                }
                road_owner[rtt] = m.road_owner_rtt(tile, rtt == 1);
                // Without keeping our roads, only the roads of others are restored.
                if p.remove_road && road_owner[rtt] == p.company {
                    road_type[rtt] = INVALID_ROADTYPE;
                }
            }
            road_bits = axis_to_road_bits(m.drive_through_stop_axis(tile));
        }

        let mut c = 0;
        if !cb!(h.remove(ctx, tile, &mut c)) {
            failed = true;
            continue;
        }
        cost = cost.saturating_add(c);
        had_success = true;

        // Restore the roads.
        if p.execute && (road_type[0] != INVALID_ROADTYPE || road_type[1] != INVALID_ROADTYPE) {
            let town = cb!(h.closest_town(tile));
            map().make_road_normal(tile, road_bits, road_type[0], road_type[1], town, road_owner[0], road_owner[1]);
            let count = road_bits.count_ones() as i32;
            cb!(h.road_infrastructure(road_type[0], road_owner[0], count));
            cb!(h.road_infrastructure(road_type[1], road_owner[1], count));
        }
    }
    if had_success {
        CmdResult::ok(cost)
    } else if failed {
        CmdResult::context_error()
    } else {
        CmdResult::error(ERR_THERE_IS_NO_STATION)
    }
}

/// The C++ parts of checking rail stations.
#[repr(C)]
pub struct RailStationHost {
    pub ctx: *mut c_void,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// `PerformStationTileSlopeCheck(north_tile, tile, statspec, axis, plat_len, numtracks)`.
    pub slope_check: unsafe extern "C" fn(ctx: *mut c_void, north_tile: u32, tile: u32) -> bool,
    /// The error of clearing the station tile automatically (`ClearTile_Station(tile, DoCommandFlag::Auto)`).
    pub station_in_the_way: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// `HasPowerOnRail(enginetype, tiletype)`.
    pub has_power_on_rail: unsafe extern "C" fn(enginetype: u8, tiletype: u8) -> bool,
    /// Remember the train holding a reservation of the track, to restore it after building the station.
    pub note_reservation: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8),
    /// `Command<Commands::RemoveRail>::Do(flags, tile, track)`, its cost in `cost`.
    pub remove_rail: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8, cost: *mut i64) -> bool,
    /// `Command<Commands::LandscapeClear>::Do(flags, tile)`, its cost in `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
}

/// The parameters of `CalculateRailStationCost`.
#[repr(C)]
pub struct RailStationCost {
    /// The tiles of the area, in the order of its iterator; the first is the north tile.
    pub tiles: *const u32,
    pub count: u32,
    pub axis: u8,
    /// The station built over, or `INVALID_STATION` for any station.
    pub station: u16,
    pub rt: u8,
    pub numtracks: u8,
    /// Whether the station spec checks the slopes.
    pub slope_check: bool,
    pub build_on_slopes: bool,
    /// `_price[Price::BuildFoundation]`, `_price[Price::BuildStationRail]`, `_price[Price::BuildStationRailLength]`
    /// and `RailBuildCost(rt)`.
    pub foundation_price: i64,
    pub station_price: i64,
    pub length_price: i64,
    pub rail_price: i64,
}

/// `INVALID_RAILTYPE`.
const INVALID_RAILTYPE: u8 = 0xFF;
/// `RailTileType::Signals`.
const RAIL_TILE_SIGNALS: u8 = 1;

/// `CheckFlatLandRailStation`: the cost of a tile, or the error.
fn check_flat_land_rail_station(
    p: &mut RailStationCost,
    h: &RailStationHost,
    north: TileIndex,
    tile: TileIndex,
    allowed_z: &mut i32,
) -> Result<i64, CmdResult> {
    let ctx = h.ctx;
    let invalid_dirs = if p.axis == 0 { 0x05 } else { 0x0A };
    let mut cost = check_buildable_tile(
        tile,
        invalid_dirs,
        allowed_z,
        false,
        false,
        p.build_on_slopes,
        p.foundation_price,
        &BuildableHost { ctx, no_vehicle: h.no_vehicle },
    )?;
    if p.slope_check && !cb!(h.slope_check(ctx, north, tile)) {
        return Err(CmdResult::context_error());
    }

    let m = map();
    // Building over the existing rail stations of one station.
    if m.is_tile_type(tile, TileType::Station) {
        if !m.is_rail_station_tile(tile) {
            cb!(h.station_in_the_way(ctx, tile));
            return Err(CmdResult::context_error());
        }
        let st = m.station_index(tile);
        if p.station == INVALID_STATION {
            p.station = st;
        } else if p.station != st {
            return Err(CmdResult::error(ERR_ADJOINS_MORE_THAN_ONE_EXISTING));
        }
        return Ok(cost);
    }

    // Plain track along the station may be built over.
    if p.rt != INVALID_RAILTYPE && m.is_plain_rail_tile(tile) {
        if m.rail_tile_type(tile) == RAIL_TILE_SIGNALS {
            return Err(CmdResult::error(ERR_MUST_REMOVE_SIGNALS_FIRST));
        }
        // The present rail type must have power on the new one, and the track must be along the station.
        let track = p.axis;
        if cb!(h.has_power_on_rail(m.rail_type(tile), p.rt)) && map().track_bits(tile) == 1 << track {
            if map().reserved_trackbits(tile) & (1 << track) != 0 {
                cb!(h.note_reservation(ctx, tile, track));
            }
            let mut c = 0;
            if !cb!(h.remove_rail(ctx, tile, track, &mut c)) {
                return Err(CmdResult::context_error());
            }
            // Clearing the land without executing would fail on the track.
            return Ok(cost.saturating_add(c));
        }
    }
    let mut c = 0;
    if !cb!(h.landscape_clear(ctx, tile, &mut c)) {
        return Err(CmdResult::context_error());
    }
    cost = cost.saturating_add(c);
    Ok(cost)
}

/// `CalculateRailStationCost`: the cost of the new and rotated rail station tiles of an area; the station built
/// over is kept in `station`.
pub fn rail_station_cost(p: &mut RailStationCost, h: &RailStationHost) -> CmdResult {
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let north = tiles.first().copied().unwrap_or(0);
    let mut cost: i64 = 0;
    // The price of the platform length once for each platform.
    let mut length_price_ready = true;
    let mut tracknum: u8 = 0;
    let mut allowed_z = -1;
    for &tile in tiles {
        let c = match check_flat_land_rail_station(p, h, north, tile, &mut allowed_z) {
            Ok(c) => c,
            Err(e) => return e,
        };
        if tracknum == p.numtracks {
            length_price_ready = true;
            tracknum = 0;
        } else {
            tracknum = tracknum.wrapping_add(1);
        }
        // New or rotated station tiles.
        let m = map();
        if !m.is_rail_station_tile(tile) || m.rail_station_track(tile) != p.axis {
            cost = cost.saturating_add(c);
            cost = cost.saturating_add(p.station_price);
            cost = cost.saturating_add(p.rail_price);
            if length_price_ready {
                cost = cost.saturating_add(p.length_price);
                length_price_ready = false;
            }
        }
    }
    CmdResult::ok(cost)
}

/// The C++ parts of removing rail station and rail waypoint tiles.
#[repr(C)]
pub struct RemoveRailStationHost {
    pub ctx: *mut c_void,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// The owner of the station or waypoint of the tile, or `INVALID_OWNER` without one.
    pub station_owner: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> u8,
    /// `CheckOwnership(owner)`.
    pub check_ownership: unsafe extern "C" fn(ctx: *mut c_void, owner: u8) -> bool,
    /// Remove a station tile: the reservation, the infrastructure, the tile, the track kept, the signals, the
    /// pathfinder and the spec.
    pub remove_tile: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, build_rail: bool),
    /// Make the affected stations smaller, or delete them.
    pub finish: unsafe extern "C" fn(ctx: *mut c_void),
}

/// The parameters of `RemoveFromRailBaseStation`.
#[repr(C)]
pub struct RemoveRailStation {
    pub tiles: *const u32,
    pub count: u32,
    pub keep_rail: bool,
    pub execute: bool,
    /// `_current_company == OWNER_WATER`.
    pub water: bool,
    /// `_price[Price::ClearRail]` and the cost of removing a tile.
    pub clear_rail_price: i64,
    pub removal_cost: i64,
}

/// `INVALID_OWNER`.
pub const INVALID_OWNER: u8 = 0xFF;

/// `RemoveFromRailBaseStation`: remove the rail station or waypoint tiles of an area. After the first error, no
/// tile is removed anymore.
pub fn remove_rail_station_tiles(p: &RemoveRailStation, h: &RemoveRailStationHost) -> CmdResult {
    let ctx = h.ctx;
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let mut quantity: i64 = 0;
    let mut cost: i64 = 0;
    let mut failed = false;
    for &tile in tiles {
        if !map().has_station_tile_rail(tile) || failed {
            continue;
        }
        // No vehicle on the tile.
        if !cb!(h.no_vehicle(ctx, tile)) {
            failed = true;
            continue;
        }
        let owner = cb!(h.station_owner(ctx, tile));
        if owner == INVALID_OWNER {
            continue;
        }
        if !p.water && !cb!(h.check_ownership(ctx, owner)) {
            failed = true;
            continue;
        }
        quantity += 1;
        let blocked = map().is_station_tile_blocked(tile);
        // No refund of the track kept, or of a tile without track.
        if p.keep_rail || blocked {
            cost = cost.saturating_add(p.clear_rail_price.saturating_neg());
        }
        if p.execute {
            cb!(h.remove_tile(ctx, tile, p.keep_rail && !blocked));
        }
    }
    if quantity == 0 {
        return if failed { CmdResult::context_error() } else { CmdResult::error(ERR_THERE_IS_NO_STATION) };
    }
    cb!(h.finish(ctx));
    CmdResult::ok(cost.saturating_add(quantity.saturating_mul(p.removal_cost)))
}

/// The C++ parts of checking airports.
#[repr(C)]
pub struct AirportHost {
    pub ctx: *mut c_void,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// `Command<Commands::LandscapeClear>::Do(flags, tile)`, its cost in `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
}

/// The parameters of `CheckFlatLandAirport`.
#[repr(C)]
pub struct AirportLand {
    /// The tiles of the airport layout, and whether each is a clear tile checked specially.
    pub tiles: *const u32,
    pub special: *const bool,
    pub count: u32,
    pub build_on_slopes: bool,
    pub foundation_price: i64,
}

/// `CheckFlatLandAirport`: the cost of clearing the land of an airport, or the error.
pub fn airport_land_cost(p: &AirportLand, h: &AirportHost) -> CmdResult {
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let special = unsafe { std::slice::from_raw_parts(p.special, p.count as usize) };
    let mut cost: i64 = 0;
    let mut allowed_z = -1;
    for (&tile, &special) in tiles.iter().zip(special) {
        if special {
            let m = map();
            if !m.is_tile_type(tile, TileType::Clear) || m.tile_flat_height(tile).is_none() {
                return CmdResult::error(ERR_SITE_UNSUITABLE);
            }
            continue;
        }
        match check_buildable_tile(
            tile,
            0,
            &mut allowed_z,
            true,
            true,
            p.build_on_slopes,
            p.foundation_price,
            &BuildableHost { ctx: h.ctx, no_vehicle: h.no_vehicle },
        ) {
            Ok(c) => cost = cost.saturating_add(c),
            Err(e) => return e,
        }
        let mut c = 0;
        if !cb!(h.landscape_clear(h.ctx, tile, &mut c)) {
            return CmdResult::context_error();
        }
        cost = cost.saturating_add(c);
    }
    CmdResult::ok(cost)
}

/// The C++ parts of building docks.
#[repr(C)]
pub struct DockHost {
    pub ctx: *mut c_void,
    /// `HasTileWaterGround(tile)`.
    pub has_water_ground: unsafe extern "C" fn(tile: u32) -> bool,
    /// `CheckIfAuthorityAllowsNewStation(tile, flags)`.
    pub authority: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// `IsDockBridgeAboveOk(tile, layout)`.
    pub bridge_above_ok: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, layout: u8) -> bool,
    /// `Command<Commands::LandscapeClear>::Do(flags, tile)`, its cost in `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
}

/// The parameters of the site checks of `CmdBuildDock`; the direction of the dock and the water class of its
/// water part are returned.
#[repr(C)]
pub struct DockSite {
    pub tile: u32,
    /// `_price[Price::BuildStationDock]`.
    pub dock_price: i64,
    pub direction: u8,
    pub water_class: u8,
}

/// `GFX_DOCK_BASE_WATER_PART` and `StationType::Dock`.
const GFX_DOCK_BASE_WATER_PART: u8 = 4;
const STATION_DOCK: u8 = 5;

/// The site checks of `CmdBuildDock`: a slope down to the water, a flat water tile, then another water tile.
pub fn dock_site(p: &mut DockSite, h: &DockHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    // `GetInclinedSlopeDirection`, reversed: towards the water.
    let direction = match map().tile_slope_z(tile).0 {
        0x0C => 2,
        0x06 => 3,
        0x03 => 0,
        0x09 => 1,
        _ => return CmdResult::error(ERR_SITE_UNSUITABLE),
    };
    // Not on rapids.
    if cb!(h.has_water_ground(tile)) {
        return CmdResult::error(ERR_SITE_UNSUITABLE);
    }
    if !cb!(h.authority(ctx, tile)) || !cb!(h.bridge_above_ok(ctx, tile, direction)) {
        return CmdResult::context_error();
    }
    let mut cost = p.dock_price;
    let mut c = 0;
    if !cb!(h.landscape_clear(ctx, tile, &mut c)) {
        return CmdResult::context_error();
    }
    cost = cost.saturating_add(c);

    let tile_cur = map().tile_add_diagdir(tile, direction as usize);
    if !cb!(h.has_water_ground(tile_cur)) || map().tile_flat_height(tile_cur).is_none() {
        return CmdResult::error(ERR_SITE_UNSUITABLE);
    }
    if !cb!(h.bridge_above_ok(ctx, tile_cur, GFX_DOCK_BASE_WATER_PART + (direction & 1))) {
        return CmdResult::context_error();
    }
    // The water class before clearing the tile.
    let m = map();
    let wc = m.water_class(tile_cur);
    let add_cost = !(m.is_tile_type(tile_cur, TileType::Water) && m.water_tile_type(tile_cur) == 0);
    let mut c = 0;
    if !cb!(h.landscape_clear(ctx, tile_cur, &mut c)) {
        return CmdResult::context_error();
    }
    if add_cost {
        cost = cost.saturating_add(c);
    }

    let m = map();
    let tile_cur = m.tile_add_diagdir(tile_cur, direction as usize);
    if !m.is_tile_type(tile_cur, TileType::Water) || m.tile_flat_height(tile_cur).is_none() {
        return CmdResult::error(ERR_SITE_UNSUITABLE);
    }
    p.direction = direction;
    p.water_class = wc;
    CmdResult::ok(cost)
}

impl MapState {
    /// `IsDockTile`.
    fn is_dock_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Station) && self.station_type(t) == STATION_DOCK
    }

    /// `FindDockLandPart`: the land tile of a dock.
    fn dock_land_part(&self, t: TileIndex) -> Option<TileIndex> {
        if self.base(t).m5 < GFX_DOCK_BASE_WATER_PART {
            return Some(t);
        }
        (0..4).map(|d| self.tile_add_diagdir(t, d)).find(|&tile| {
            self.is_valid_tile(tile)
                && self.is_dock_tile(tile)
                && self.base(tile).m5 < GFX_DOCK_BASE_WATER_PART
                && self.tile_add_diagdir(tile, self.base(tile).m5 as usize) == t
        })
    }
}

/// The C++ parts of removing docks.
#[repr(C)]
pub struct RemoveDockHost {
    pub ctx: *mut c_void,
    /// The owner of the station of the tile.
    pub station_owner: unsafe extern "C" fn(tile: u32) -> u8,
    /// `CheckOwnership(owner)` and `EnsureNoVehicleOnGround(tile)`.
    pub check_ownership: unsafe extern "C" fn(ctx: *mut c_void, owner: u8) -> bool,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// Remove the dock: both tiles, the station areas, the infrastructure, the docking tiles and the ships.
    pub remove: unsafe extern "C" fn(ctx: *mut c_void, land: u32, water: u32),
}

/// The parameters of `RemoveDock`.
#[repr(C)]
pub struct RemoveDock {
    pub tile: u32,
    pub execute: bool,
    /// `_price[Price::ClearStationDock]`.
    pub price: i64,
}

/// `RemoveDock`.
pub fn remove_dock(p: &RemoveDock, h: &RemoveDockHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let owner = cb!(h.station_owner(tile));
    if !cb!(h.check_ownership(ctx, owner)) {
        return CmdResult::context_error();
    }
    let m = map();
    if !m.is_dock_tile(tile) {
        return CmdResult::cmd_error();
    }
    let Some(land) = m.dock_land_part(tile) else {
        return CmdResult::cmd_error();
    };
    let water = m.tile_add_diagdir(land, m.base(land).m5 as usize);
    if !cb!(h.no_vehicle(ctx, land)) || !cb!(h.no_vehicle(ctx, water)) {
        return CmdResult::context_error();
    }
    if p.execute {
        cb!(h.remove(ctx, land, water));
    }
    CmdResult::ok(p.price)
}

/// The C ABI of the station commands.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// `CheckBuildableTile`.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn rttd_check_buildable_tile(
        tile: u32,
        invalid_dirs: u8,
        allowed_z: *mut i32,
        allow_steep: bool,
        check_bridge: bool,
        build_on_slopes: bool,
        foundation_price: i64,
        h: *const BuildableHost,
    ) -> CmdResult {
        let h = unsafe { &*h };
        match check_buildable_tile(tile, invalid_dirs, unsafe { &mut *allowed_z }, allow_steep, check_bridge, build_on_slopes, foundation_price, h) {
            Ok(c) => CmdResult::ok(c),
            Err(e) => e,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_road_stop_cost(p: *mut RoadStop, h: *const RoadStopHost) -> CmdResult {
        unsafe { road_stop_cost(&mut *p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_build_road_stop_tiles(p: *const RoadStop, h: *const RoadStopHost) {
        unsafe { build_road_stop_tiles(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_rail_station_cost(p: *mut RailStationCost, h: *const RailStationHost) -> CmdResult {
        unsafe { rail_station_cost(&mut *p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_remove_rail_station_tiles(p: *const RemoveRailStation, h: *const RemoveRailStationHost) -> CmdResult {
        unsafe { remove_rail_station_tiles(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_land_cost(p: *const AirportLand, h: *const AirportHost) -> CmdResult {
        unsafe { airport_land_cost(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_dock_site(p: *mut DockSite, h: *const DockHost) -> CmdResult {
        unsafe { dock_site(&mut *p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_remove_dock(p: *const RemoveDock, h: *const RemoveDockHost) -> CmdResult {
        unsafe { remove_dock(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_remove_road_stops(p: *const RemoveRoadStop, h: *const RemoveRoadStopHost) -> CmdResult {
        unsafe { remove_road_stops(&*p, &*h) }
    }
}
