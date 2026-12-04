/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of building and removing track (`src/rail_cmd.cpp`): `GetRailFoundation`, `CheckRailSlope`,
//! `CheckTrackCombination`, `CmdBuildSingleRail`, `CmdRemoveSingleRail`, `ValidateAutoDrag`, `CmdRailTrackHelper`
//! and `CmdBuildTrainDepot`. Ownership and vehicle checks, sub-commands, company infrastructure, trains holding
//! reservations, level crossings, depots, signal updates and redraws are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use crate::map::tile::TileType;
use crate::map::water::FLOOD_NONE;
use crate::map::{MapState, TileIndex};
use crate::pathfinder::rail::tracks_overlap;
use std::ffi::c_void;

/// `TrackBits`.
const TRACK_BIT_X: u8 = 0x01;
const TRACK_BIT_Y: u8 = 0x02;
const TRACK_BIT_UPPER: u8 = 0x04;
const TRACK_BIT_LOWER: u8 = 0x08;
const TRACK_BIT_LEFT: u8 = 0x10;
const TRACK_BIT_RIGHT: u8 = 0x20;
const TRACK_BIT_HORZ: u8 = TRACK_BIT_UPPER | TRACK_BIT_LOWER;
const TRACK_BIT_VERT: u8 = TRACK_BIT_LEFT | TRACK_BIT_RIGHT;
const TRACK_BIT_CROSS: u8 = TRACK_BIT_X | TRACK_BIT_Y;
const TRACK_BIT_ALL: u8 = 0x3F;

/// `Foundation`.
pub const FOUNDATION_NONE: u8 = 0;
const FOUNDATION_LEVELED: u8 = 1;
const FOUNDATION_INCLINED_X: u8 = 2;
const FOUNDATION_INCLINED_Y: u8 = 3;
const FOUNDATION_STEEP_LOWER: u8 = 4;
const FOUNDATION_STEEP_BOTH: u8 = 5;
const FOUNDATION_HALF_TILE_W: u8 = 6;
const FOUNDATION_RAIL_W: u8 = 10;
pub const FOUNDATION_INVALID: u8 = 0xFF;

/// `SLOPE_STEEP`.
const SLOPE_STEEP: u8 = 0x10;
/// `VALID_LEVEL_CROSSING_SLOPES`: flat, EW, NS, WSE, SEN, ENW and NWS.
const VALID_LEVEL_CROSSING_SLOPES: u32 = 1 << 0 | 1 << 5 | 1 << 10 | 1 << 7 | 1 << 14 | 1 << 13 | 1 << 11;
/// `RailTileType`.
const RAIL_TILE_SIGNALS: u8 = 1;
const RAIL_TILE_DEPOT: u8 = 3;
/// `RoadTileType`.
const ROAD_TILE_NORMAL: u8 = 0;
const ROAD_TILE_CROSSING: u8 = 1;
/// `RoadBits` along the axes.
const ROAD_X: u8 = 0x0A;
const ROAD_Y: u8 = 0x05;
/// `INVALID_ROADTYPE`.
const INVALID_ROADTYPE: u8 = 0x3F;
/// `Roadside::GrassRoadWorks`.
const ROADSIDE_GRASS_ROAD_WORKS: u8 = 6;

/// The error messages of the rail commands.
pub const ERR_IMPOSSIBLE_TRACK_COMBINATION: u8 = 1;
pub const ERR_ALREADY_BUILT: u8 = 2;
pub const ERR_CAN_T_BUILD_ON_WATER: u8 = 3;
pub const ERR_LAND_SLOPED_IN_WRONG_DIRECTION: u8 = 4;
pub const ERR_MUST_REMOVE_SIGNALS_FIRST: u8 = 5;
pub const ERR_ROAD_WORKS_IN_PROGRESS: u8 = 6;
pub const ERR_CROSSING_ON_ONEWAY_ROAD: u8 = 7;
pub const ERR_CROSSING_DISALLOWED_RAIL: u8 = 8;
pub const ERR_CROSSING_DISALLOWED_ROAD: u8 = 9;
pub const ERR_THERE_IS_NO_RAILROAD_TRACK: u8 = 10;
pub const ERR_FLAT_LAND_REQUIRED: u8 = 11;

/// `_valid_tracks_without_foundation`, by non-steep slope.
const VALID_WITHOUT_FOUNDATION: [u8; 15] = [
    TRACK_BIT_ALL,
    TRACK_BIT_RIGHT,
    TRACK_BIT_UPPER,
    TRACK_BIT_X,
    TRACK_BIT_LEFT,
    0,
    TRACK_BIT_Y,
    TRACK_BIT_LOWER,
    TRACK_BIT_LOWER,
    TRACK_BIT_Y,
    0,
    TRACK_BIT_LEFT,
    TRACK_BIT_X,
    TRACK_BIT_UPPER,
    TRACK_BIT_RIGHT,
];

/// `_valid_tracks_on_leveled_foundation`, by non-steep slope.
const VALID_ON_LEVELED_FOUNDATION: [u8; 15] = [
    0,
    TRACK_BIT_LEFT,
    TRACK_BIT_LOWER,
    TRACK_BIT_Y | TRACK_BIT_LOWER | TRACK_BIT_LEFT,
    TRACK_BIT_RIGHT,
    TRACK_BIT_ALL,
    TRACK_BIT_X | TRACK_BIT_LOWER | TRACK_BIT_RIGHT,
    TRACK_BIT_ALL,
    TRACK_BIT_UPPER,
    TRACK_BIT_X | TRACK_BIT_UPPER | TRACK_BIT_LEFT,
    TRACK_BIT_ALL,
    TRACK_BIT_ALL,
    TRACK_BIT_Y | TRACK_BIT_UPPER | TRACK_BIT_RIGHT,
    TRACK_BIT_ALL,
    TRACK_BIT_ALL,
];

/// `_corner_to_trackbits`: the track in each corner (W, S, E, N).
const CORNER_TO_TRACKBITS: [u8; 4] = [TRACK_BIT_LEFT, TRACK_BIT_LOWER, TRACK_BIT_RIGHT, TRACK_BIT_UPPER];

/// `GetHighestSlopeCorner` of a steep slope.
fn steep_highest_corner(s: u8) -> u8 {
    match s & 0x1F {
        0x1B => 0, // SLOPE_STEEP_W
        0x17 => 1, // SLOPE_STEEP_S
        0x1E => 2, // SLOPE_STEEP_E
        0x1D => 3, // SLOPE_STEEP_N
        _ => unreachable!("not a steep slope"),
    }
}

/// `IsSlopeWithOneCornerRaised`.
fn one_corner_raised(s: u8) -> bool {
    matches!(s, 1 | 2 | 4 | 8)
}

/// `IsSlopeWithThreeCornersRaised` of a non-steep slope.
fn three_corners_raised(s: u8) -> bool {
    matches!(s, 7 | 11 | 13 | 14)
}

/// `GetRailFoundation`: the foundation needed by track bits on a slope, or `FOUNDATION_INVALID`.
pub fn rail_foundation(tileh: u8, bits: u8) -> u8 {
    if bits == 0 {
        return FOUNDATION_NONE;
    }

    if tileh & SLOPE_STEEP != 0 {
        // Inclined foundations.
        if bits == TRACK_BIT_X {
            return FOUNDATION_INCLINED_X;
        }
        if bits == TRACK_BIT_Y {
            return FOUNDATION_INCLINED_Y;
        }
        // The higher track: only it, overlapping it, or the lower track (with it or not).
        let highest = steep_highest_corner(tileh);
        let higher_track = CORNER_TO_TRACKBITS[highest as usize];
        if bits == higher_track {
            return FOUNDATION_HALF_TILE_W + highest;
        }
        if tracks_overlap(bits | higher_track) {
            return FOUNDATION_INVALID;
        }
        return if bits & higher_track != 0 { FOUNDATION_STEEP_BOTH } else { FOUNDATION_STEEP_LOWER };
    }

    let s = tileh as usize;
    if bits & !VALID_WITHOUT_FOUNDATION[s] == 0 {
        return FOUNDATION_NONE;
    }
    let valid_on_leveled = bits & !VALID_ON_LEVELED_FOUNDATION[s] == 0;
    let leveled_or_invalid = if valid_on_leveled { FOUNDATION_LEVELED } else { FOUNDATION_INVALID };

    let track_corner = match bits {
        TRACK_BIT_LEFT => 0,
        TRACK_BIT_LOWER => 1,
        TRACK_BIT_RIGHT => 2,
        TRACK_BIT_UPPER => 3,
        TRACK_BIT_HORZ => {
            return match tileh {
                8 => FOUNDATION_HALF_TILE_W + 3, // SLOPE_N
                2 => FOUNDATION_HALF_TILE_W + 1, // SLOPE_S
                _ => leveled_or_invalid,
            };
        }
        TRACK_BIT_VERT => {
            return match tileh {
                1 => FOUNDATION_HALF_TILE_W,     // SLOPE_W
                4 => FOUNDATION_HALF_TILE_W + 2, // SLOPE_E
                _ => leveled_or_invalid,
            };
        }
        TRACK_BIT_X => return if one_corner_raised(tileh) { FOUNDATION_INCLINED_X } else { leveled_or_invalid },
        TRACK_BIT_Y => return if one_corner_raised(tileh) { FOUNDATION_INCLINED_Y } else { leveled_or_invalid },
        _ => return leveled_or_invalid,
    };

    // A single non-diagonal track: it must at least be valid on a leveled foundation.
    if !valid_on_leveled {
        return FOUNDATION_INVALID;
    }
    // A slope with three raised corners gets a leveled foundation.
    if three_corners_raised(tileh) {
        return FOUNDATION_LEVELED;
    }
    // With the neighbouring corners of the track corner lowered, a halftile foundation.
    let opposite = track_corner ^ 2;
    if tileh & (0x0F ^ (1 << opposite)) == 1 << track_corner {
        return FOUNDATION_HALF_TILE_W + track_corner;
    }
    // Else the special anti-zig-zag foundation.
    FOUNDATION_RAIL_W + track_corner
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

/// `CheckRailSlope`: the cost of the foundation, or the error.
fn check_rail_slope(
    m: &MapState,
    tile: TileIndex,
    tileh: u8,
    rail_bits: u8,
    existing: u8,
    build_on_slopes: bool,
    foundation_price: i64,
) -> Result<i64, CmdResult> {
    // Don't allow building on the lower side of a coast.
    if m.flooding_behaviour(tile) != FLOOD_NONE && tileh & SLOPE_STEEP == 0 && (rail_bits | existing) & !VALID_ON_LEVELED_FOUNDATION[tileh as usize] != 0 {
        return Err(CmdResult::error(ERR_CAN_T_BUILD_ON_WATER));
    }
    let f_new = rail_foundation(tileh, rail_bits | existing);
    // Check the track/slope combination.
    if f_new == FOUNDATION_INVALID || (f_new != FOUNDATION_NONE && !build_on_slopes) {
        return Err(CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION));
    }
    let f_old = rail_foundation(tileh, existing);
    Ok(if f_new != f_old { foundation_price } else { 0 })
}

/// `HasSignalOnTrack` of a plain rail tile.
fn has_signal_on_track(m: &MapState, tile: TileIndex, track: u8) -> bool {
    const SIGNAL_ON_TRACK: [u8; 6] = [0xC, 0xC, 0xC, 0x3, 0xC, 0x3];
    m.rail_tile_type(tile) == RAIL_TILE_SIGNALS && (m.base(tile).m3 >> 4) & SIGNAL_ON_TRACK[track as usize] != 0
}

/// The infrastructure count of track bits: overlapping tracks count quadratically.
fn track_pieces(bits: u8) -> i32 {
    let n = bits.count_ones() as i32;
    if tracks_overlap(bits) { n * n } else { n }
}

/// The C++ parts of building track.
#[repr(C)]
pub struct BuildRailHost {
    pub ctx: *mut c_void,
    /// `CheckTileOwnership(tile)`, `CheckOwnership(owner)` (only checked for a valid company),
    /// `EnsureNoVehicleOnGround(tile)` and `EnsureNoTrainOnTrackBits(tile, track)`.
    pub check_tile_ownership: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    pub check_company_ownership: unsafe extern "C" fn(ctx: *mut c_void, owner: u8) -> bool,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    pub no_train_on_track: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8) -> bool,
    /// `Command<Commands::LandscapeClear>::Do(flags, tile)`, its cost in `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
    /// `Command<Commands::RemoveSignal>::Do(flags, tile, track)`, its cost in `cost`.
    pub remove_signal: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8, cost: *mut i64) -> bool,
    /// `Command<Commands::ConvertRail>::Do(flags, tile, tile, railtype, false)`, its cost in `cost`.
    pub convert_rail: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, railtype: u8, cost: *mut i64) -> bool,
    /// `IsCompatibleRail(tiletype, enginetype)` and `HasPowerOnRail(enginetype, tiletype)`.
    pub is_compatible_rail: unsafe extern "C" fn(tiletype: u8, enginetype: u8) -> bool,
    pub has_power_on_rail: unsafe extern "C" fn(enginetype: u8, tiletype: u8) -> bool,
    /// `RailNoLevelCrossings(railtype)` and `RoadNoLevelCrossing(roadtype)`.
    pub rail_no_level_crossings: unsafe extern "C" fn(railtype: u8) -> bool,
    pub road_no_level_crossing: unsafe extern "C" fn(roadtype: u8) -> bool,
    /// `RailBuildCost(railtype)` and `RoadBuildCost(roadtype)`.
    pub rail_build_cost: unsafe extern "C" fn(railtype: u8) -> i64,
    pub road_build_cost: unsafe extern "C" fn(roadtype: u8) -> i64,
    /// Add to the rail infrastructure of a company (`Company::Get(owner)`) and redraw its window.
    pub add_rail_infrastructure: unsafe extern "C" fn(owner: u8, railtype: u8, delta: i32),
    /// Make a level crossing of a road tile (with the infrastructure of the new road pieces).
    pub make_crossing: unsafe extern "C" fn(tile: u32, railtype: u8, track: u8, new_road_pieces: u32, new_tram_pieces: u32),
    /// Make plain rail of a cleared tile, with a flooded lower halftile, and its infrastructure.
    pub make_rail: unsafe extern "C" fn(tile: u32, track: u8, railtype: u8, water_ground: bool),
    /// Redraw the tile, update the signals and notify the pathfinder of the new track.
    pub track_built: unsafe extern "C" fn(tile: u32, track: u8),
}

/// The parameters of `CmdBuildSingleRail`.
#[repr(C)]
pub struct BuildRail {
    pub tile: u32,
    pub railtype: u8,
    pub track: u8,
    pub auto_remove_signals: bool,
    pub execute: bool,
    /// `_current_company == OWNER_DEITY`.
    pub deity: bool,
    pub build_on_slopes: bool,
    pub crossing_with_competitor: bool,
    /// `_price[Price::BuildFoundation]`, `_price[Price::ClearWater]` and `_price[Price::ClearRough]`.
    pub foundation_price: i64,
    pub clear_water_price: i64,
    pub clear_rough_price: i64,
}

/// `CmdBuildSingleRail`.
pub fn build_single_rail(p: &BuildRail, h: &BuildRailHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let track = p.track;
    let trackbit = 1u8 << track;
    let mut cost: i64 = 0;
    let m = map();
    let tileh = m.tile_slope_z(tile).0;

    let kind = TileType::from_bits(m.tile_type(tile));
    // Whether the tile is handled as other land (cleared first).
    let mut other_land = !matches!(kind, Some(TileType::Railway | TileType::Road));

    if kind == Some(TileType::Railway) {
        if !cb!(h.check_tile_ownership(ctx, tile)) {
            return CmdResult::context_error();
        }
        if m.rail_tile_type(tile) > RAIL_TILE_SIGNALS {
            // Just get the appropriate error message.
            let mut c = 0;
            return if cb!(h.landscape_clear(ctx, tile, &mut c)) { CmdResult::ok(c) } else { CmdResult::context_error() };
        }
        if !cb!(h.is_compatible_rail(m.rail_type(tile), p.railtype)) {
            return CmdResult::error(ERR_IMPOSSIBLE_TRACK_COMBINATION);
        }
        // `CheckTrackCombination`: is something new built?
        let current = m.track_bits(tile);
        if current | trackbit == current {
            return CmdResult::error(ERR_ALREADY_BUILT);
        }
        if !cb!(h.no_train_on_track(ctx, tile, track)) {
            return CmdResult::context_error();
        }
        match check_rail_slope(m, tile, tileh, trackbit, current, p.build_on_slopes, p.foundation_price) {
            Ok(c) => cost = cost.saturating_add(c),
            Err(e) => return e,
        }

        if m.rail_tile_type(tile) == RAIL_TILE_SIGNALS && tracks_overlap(current | trackbit) {
            // Adding a track causing an overlap needs all signals removed first.
            if !p.auto_remove_signals {
                return CmdResult::error(ERR_MUST_REMOVE_SIGNALS_FIRST);
            }
            for t in 0..6u8 {
                if current & (1 << t) != 0 && has_signal_on_track(map(), tile, t) {
                    let mut c = 0;
                    if !cb!(h.remove_signal(ctx, tile, t, &mut c)) {
                        return CmdResult::context_error();
                    }
                    cost = cost.saturating_add(c);
                }
            }
        }

        // Different rail types: convert only if engines of the new rail type are not powered on the present one
        // and engines of the present rail type are powered on the new one.
        let present_rt = map().rail_type(tile);
        if present_rt != p.railtype && !cb!(h.has_power_on_rail(p.railtype, present_rt)) {
            if cb!(h.has_power_on_rail(present_rt, p.railtype)) {
                let mut c = 0;
                if !cb!(h.convert_rail(ctx, tile, p.railtype, &mut c)) {
                    return CmdResult::context_error();
                }
                cost = cost.saturating_add(c);
            } else {
                return CmdResult::cmd_error();
            }
        }

        if p.execute {
            let m = map();
            // `SetRailGroundType(tile, RailGroundType::Barren)`.
            m.base_mut(tile).m4 &= !0x0F;
            let bits = m.track_bits(tile);
            let b = m.base_mut(tile);
            b.m5 = (b.m5 & !0x3F) | bits | trackbit;
            let delta = track_pieces(bits | trackbit) - track_pieces(bits);
            cb!(h.add_rail_infrastructure(m.tile_owner(tile), m.rail_type(tile), delta));
        }
    } else if kind == Some(TileType::Road) {
        // Level crossings may only be built on these slopes.
        if VALID_LEVEL_CROSSING_SLOPES & (1 << tileh) == 0 {
            return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION);
        }
        if !p.crossing_with_competitor && !p.deity && !cb!(h.check_tile_ownership(ctx, tile)) {
            return CmdResult::context_error();
        }
        if !cb!(h.no_vehicle(ctx, tile)) {
            return CmdResult::context_error();
        }

        let mut built = false;
        if m.road_tile_type(tile) == ROAD_TILE_NORMAL {
            if (m.ext(tile).m6 >> 3) & 7 >= ROADSIDE_GRASS_ROAD_WORKS {
                return CmdResult::error(ERR_ROAD_WORKS_IN_PROGRESS);
            }
            if (m.base(tile).m5 >> 4) & 3 != 0 {
                return CmdResult::error(ERR_CROSSING_ON_ONEWAY_ROAD);
            }
            if cb!(h.rail_no_level_crossings(p.railtype)) {
                return CmdResult::error(ERR_CROSSING_DISALLOWED_RAIL);
            }
            let road_rt = m.road_type(tile, 0);
            let tram_rt = m.road_type(tile, 1);
            if road_rt != INVALID_ROADTYPE && cb!(h.road_no_level_crossing(road_rt)) {
                return CmdResult::error(ERR_CROSSING_DISALLOWED_ROAD);
            }
            if tram_rt != INVALID_ROADTYPE && cb!(h.road_no_level_crossing(tram_rt)) {
                return CmdResult::error(ERR_CROSSING_DISALLOWED_ROAD);
            }

            let road = m.road_bits(tile, 0);
            let tram = m.road_bits(tile, 1);
            if (track == 0 && (road | tram) & ROAD_X == 0) || (track == 1 && (road | tram) & ROAD_Y == 0) {
                // Disallow breaking the end of line of someone else, so trams can still reverse on this tile.
                if tram.count_ones() == 1 && !cb!(h.check_company_ownership(ctx, m.road_owner_rtt(tile, true))) {
                    return CmdResult::context_error();
                }
                let new_road = if road != 0 { 2 - road.count_ones() } else { 0 };
                if new_road > 0 {
                    cost = cost.saturating_add((new_road as i64).saturating_mul(cb!(h.road_build_cost(road_rt))));
                }
                let new_tram = if tram != 0 { 2 - tram.count_ones() } else { 0 };
                if new_tram > 0 {
                    cost = cost.saturating_add((new_tram as i64).saturating_mul(cb!(h.road_build_cost(tram_rt))));
                }
                if p.execute {
                    cb!(h.make_crossing(tile, p.railtype, track, new_road, new_tram));
                }
                built = true;
            }
        }

        if !built {
            if m.road_tile_type(tile) == ROAD_TILE_CROSSING && m.crossing_rail_track(tile) == track {
                return CmdResult::error(ERR_ALREADY_BUILT);
            }
            other_land = true;
        }
    }

    if other_land {
        // Will there be flat water on the lower halftile?
        let water_ground = m.is_tile_type(tile, TileType::Water) && one_corner_raised(tileh);

        match check_rail_slope(m, tile, tileh, trackbit, 0, p.build_on_slopes, p.foundation_price) {
            Ok(c) => cost = cost.saturating_add(c),
            Err(e) => return e,
        }
        let mut c = 0;
        if !cb!(h.landscape_clear(ctx, tile, &mut c)) {
            return CmdResult::context_error();
        }
        cost = cost.saturating_add(c);

        if water_ground {
            cost = cost.saturating_add(p.clear_water_price.saturating_neg());
            cost = cost.saturating_add(p.clear_rough_price);
        }
        if p.execute {
            cb!(h.make_rail(tile, track, p.railtype, water_ground));
        }
    }

    if p.execute {
        cb!(h.track_built(tile, track));
    }
    CmdResult::ok(cost.saturating_add(cb!(h.rail_build_cost(p.railtype))))
}

/// The C++ parts of removing track; the context remembers the train whose reservation was freed.
#[repr(C)]
pub struct RemoveRailHost {
    pub ctx: *mut c_void,
    /// `CheckTileOwnership(tile)`, `EnsureNoVehicleOnGround(tile)`, `EnsureNoTrainOnTrackBits(tile, track)`.
    pub check_tile_ownership: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    pub no_train_on_track: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8) -> bool,
    /// `cost.AddCost(Command<Commands::RemoveSignal>::Do(flags, tile, track))` on a construction cost of `base`:
    /// the total in `cost`; on failure that combined cost is the error of the context.
    pub remove_signal: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8, base: i64, cost: *mut i64) -> bool,
    /// `RailClearCost(railtype)`.
    pub rail_clear_cost: unsafe extern "C" fn(railtype: u8) -> i64,
    /// Free the reservation of the train holding a reserved track (remembered by the context).
    pub free_reservation: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8),
    /// Add to the rail infrastructure of a company and redraw its window.
    pub add_rail_infrastructure: unsafe extern "C" fn(owner: u8, railtype: u8, delta: i32),
    /// Make normal road of a level crossing (adjacent crossings, the reservation, the infrastructure).
    pub remove_crossing: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8),
    /// Clear a rail tile without track: shore with a flooded lower halftile, else cleared land.
    pub clear_rail_tile: unsafe extern "C" fn(tile: u32),
    /// Redraw the tile, update the signals and the pathfinder, and reserve a path again for the train.
    pub track_removed: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8, owner: u8, crossing: bool),
}

/// The parameters of `CmdRemoveSingleRail`.
#[repr(C)]
pub struct RemoveRail {
    pub tile: u32,
    pub track: u8,
    pub execute: bool,
    /// `_current_company == OWNER_WATER` and `DoCommandFlag::Bankrupt`.
    pub water: bool,
    pub bankrupt: bool,
}

/// `CmdRemoveSingleRail`.
pub fn remove_single_rail(p: &RemoveRail, h: &RemoveRailHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let track = p.track;
    let trackbit = 1u8 << track;
    let mut cost: i64 = 0;
    let mut crossing = false;
    let mut failed = false;
    let m = map();

    // The owner is read before the rail is removed; when flooding the current company is not the owner.
    let owner;
    match TileType::from_bits(m.tile_type(tile)) {
        Some(TileType::Road) => {
            if m.road_tile_type(tile) != ROAD_TILE_CROSSING || m.crossing_rail_track(tile) != track {
                return CmdResult::error(ERR_THERE_IS_NO_RAILROAD_TRACK);
            }
            if !p.water && !cb!(h.check_tile_ownership(ctx, tile)) {
                return CmdResult::context_error();
            }
            if !p.bankrupt && !cb!(h.no_vehicle(ctx, tile)) {
                return CmdResult::context_error();
            }
            cost = cost.saturating_add(cb!(h.rail_clear_cost(m.rail_type(tile))));
            owner = m.tile_owner(tile);
            if p.execute {
                cb!(h.remove_crossing(ctx, tile, track));
            }
        }
        Some(TileType::Railway) => {
            // There are no rails at depots.
            if m.rail_tile_type(tile) > RAIL_TILE_SIGNALS {
                return CmdResult::error(ERR_THERE_IS_NO_RAILROAD_TRACK);
            }
            if !p.water && !cb!(h.check_tile_ownership(ctx, tile)) {
                return CmdResult::context_error();
            }
            if !cb!(h.no_train_on_track(ctx, tile, track)) {
                return CmdResult::context_error();
            }
            let m = map();
            let mut present = m.track_bits(tile);
            if present & trackbit == 0 {
                return CmdResult::error(ERR_THERE_IS_NO_RAILROAD_TRACK);
            }
            if present == TRACK_BIT_CROSS {
                crossing = true;
            }
            cost = cost.saturating_add(cb!(h.rail_clear_cost(m.rail_type(tile))));

            // Removing the signals on the track is charged too.
            if has_signal_on_track(m, tile, track) {
                let mut c = 0;
                if !cb!(h.remove_signal(ctx, tile, track, cost, &mut c)) {
                    failed = true;
                }
                cost = c;
            }

            let m = map();
            owner = m.tile_owner(tile);
            if p.execute {
                cb!(h.free_reservation(ctx, tile, track));
                let m = map();
                let rt = m.rail_type(tile);
                let old = track_pieces(present);
                present ^= trackbit;
                cb!(h.add_rail_infrastructure(owner, rt, track_pieces(present) - old));

                if present == 0 {
                    cb!(h.clear_rail_tile(tile));
                } else {
                    let m = map();
                    let reserved = m.reserved_trackbits(tile);
                    let b = m.base_mut(tile);
                    b.m5 = (b.m5 & !0x3F) | present;
                    crate::rail::pbs::set_track_reservation(m, tile, reserved & present);
                }
            }
        }
        _ => return CmdResult::error(ERR_THERE_IS_NO_RAILROAD_TRACK),
    }

    if p.execute {
        cb!(h.track_removed(ctx, tile, track, owner, crossing));
    }
    if failed { CmdResult::context_error() } else { CmdResult::ok(cost) }
}

/// `_trackdelta`: the tile delta of each trackdir.
const TRACKDELTA: [(i32, i32); 14] = [(-1, 0), (0, 1), (-1, 0), (0, 1), (1, 0), (0, 1), (0, 0), (0, 0), (1, 0), (0, -1), (0, -1), (1, 0), (0, -1), (-1, 0)];

/// `IsDiagonalTrackdir`.
fn is_diagonal_trackdir(td: u8) -> bool {
    td & 7 < 2
}

/// `ValidateAutoDrag`: whether the drag from `start` to `end` follows the trackdir, which may be reversed.
fn validate_auto_drag(trackdir: &mut u8, m: &MapState, start: TileIndex, end: TileIndex) -> bool {
    let dx = m.tile_x(end) as i32 - m.tile_x(start) as i32;
    let dy = m.tile_y(end) as i32 - m.tile_y(start) as i32;

    // The delta of the first direction.
    let (mut trdx, mut trdy) = TRACKDELTA[*trackdir as usize];
    if !is_diagonal_trackdir(*trackdir) {
        let (ox, oy) = TRACKDELTA[(*trackdir ^ 1) as usize];
        trdx += ox;
        trdy += oy;
    }

    // Validate the direction.
    while (trdx <= 0 && dx > 0) || (trdx >= 0 && dx < 0) || (trdy <= 0 && dy > 0) || (trdy >= 0 && dy < 0) {
        if *trackdir & 8 == 0 {
            // The first direction is invalid, try the other.
            *trackdir ^= 8;
            trdx = -trdx;
            trdy = -trdy;
        } else {
            // The other direction is invalid too.
            return false;
        }
    }

    // For non-diagonal tracks, the start and end tile must be on one line.
    if !is_diagonal_trackdir(*trackdir) {
        let (tx, ty) = TRACKDELTA[*trackdir as usize];
        if dx.abs() != dy.abs() && dx.abs() + ty.abs() != dy.abs() + tx.abs() {
            return false;
        }
    }
    true
}

/// The C++ parts of building and removing track along a drag.
#[repr(C)]
pub struct RailTrackHost {
    pub ctx: *mut c_void,
    /// `Command<Commands::RemoveRail>` or `Command<Commands::BuildRail>` on one tile, its cost in `cost`: 0 on
    /// success, else the error became the last error of the context and is 1 for "already built", 2 for "owned
    /// by", 3 for another error.
    pub step: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8, cost: *mut i64) -> u8,
}

/// The parameters of `CmdRailTrackHelper`, after validation of the rail type, the track and the tiles.
#[repr(C)]
pub struct RailTrack {
    pub start: u32,
    pub end: u32,
    pub track: u8,
    pub remove: bool,
    pub fail_on_obstacle: bool,
}

/// `CmdRailTrackHelper`.
pub fn rail_track(p: &RailTrack, h: &RailTrackHost) -> CmdResult {
    const ALREADY_BUILT: u8 = 1;
    const OWNED_BY: u8 = 2;
    let ctx = h.ctx;
    let m = map();
    let mut trackdir = p.track;
    if !validate_auto_drag(&mut trackdir, m, p.start, p.end) {
        return CmdResult::cmd_error();
    }

    let mut tile = p.start;
    let mut total: i64 = 0;
    let mut had_success = false;
    // The kind of the last error (initially `CMD_ERROR`).
    let mut last_error = 3u8;
    loop {
        let mut c = 0;
        let ret = cb!(h.step(ctx, tile, trackdir & 7, &mut c));
        if !p.remove && !p.fail_on_obstacle && last_error == ALREADY_BUILT {
            had_success = true;
        }

        if ret != 0 {
            last_error = ret;
            if ret != ALREADY_BUILT && !p.remove {
                if p.fail_on_obstacle {
                    return CmdResult::context_error();
                }
                // Keep going if no rail was built yet, skipping the start of the drag.
                if had_success {
                    break;
                }
            }
            // Ownership errors are more important.
            if ret == OWNED_BY && p.remove {
                break;
            }
        } else {
            had_success = true;
            total = total.saturating_add(c);
        }

        if tile == p.end {
            break;
        }
        let (tx, ty) = TRACKDELTA[trackdir as usize];
        tile = tile.wrapping_add((ty * m.size_x as i32 + tx) as u32);
        // Toggle the track for the non-diagonal tracks.
        if !is_diagonal_trackdir(trackdir) {
            trackdir ^= 1;
        }
    }

    if had_success { CmdResult::ok(total) } else { CmdResult::context_error() }
}

/// The C++ parts of building train depots; the context remembers the train whose reservation was freed.
#[repr(C)]
pub struct TrainDepotHost {
    pub ctx: *mut c_void,
    /// `CheckTileOwnership(tile)`, `EnsureNoVehicleOnGround(tile)`.
    pub check_tile_ownership: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    pub no_vehicle: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    /// Remember the train holding the reservation of the depot (`GetTrainForReservation`).
    pub find_reserving_train: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8),
    /// `cost.AddCost(Command<Commands::LandscapeClear>::Do(flags, tile))` on a construction cost of `base`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, base: i64, cost: *mut i64) -> bool,
    /// The bridge height check and `Depot::CanAllocateItem()`: 0 pass, 1 error of the context, 2 `CMD_ERROR`.
    pub check_bridge_and_pool: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> u8,
    /// Free the reservation of the remembered train.
    pub free_reservation: unsafe extern "C" fn(ctx: *mut c_void),
    /// Create the depot: `Depot::Create`, `MakeRailDepot`, `MakeDefaultName` and the infrastructure count.
    pub make_depot: unsafe extern "C" fn(tile: u32, railtype: u8, dir: u8),
    /// Redraw, update the signals and the pathfinder, and reserve a path again for the remembered train.
    pub depot_built: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, dir: u8),
    /// `RailBuildCost(railtype)`.
    pub rail_build_cost: unsafe extern "C" fn(railtype: u8) -> i64,
}

/// The parameters of `CmdBuildTrainDepot`.
#[repr(C)]
pub struct TrainDepot {
    pub tile: u32,
    pub railtype: u8,
    pub dir: u8,
    pub execute: bool,
    pub build_on_slopes: bool,
    pub foundation_price: i64,
    /// `_price[Price::BuildDepotTrain]`.
    pub depot_price: i64,
}

/// `CmdBuildTrainDepot`.
pub fn build_train_depot(p: &TrainDepot, h: &TrainDepotHost) -> CmdResult {
    let ctx = h.ctx;
    let tile = p.tile;
    let mut cost: i64 = 0;
    let m = map();

    // A sloped tile needs building on slopes, a non-steep slope and the exit in the right direction.
    let tileh = m.tile_slope_z(tile).0;
    if tileh != 0 {
        if !p.build_on_slopes {
            return CmdResult::error(ERR_FLAT_LAND_REQUIRED);
        }
        if !super::road::can_build_depot_by_tileh(p.dir, tileh) {
            return CmdResult::error(ERR_LAND_SLOPED_IN_WRONG_DIRECTION);
        }
        cost = cost.saturating_add(p.foundation_price);
    }

    // The user may rotate the depot instead of destroying and building it again.
    let mut rotate = false;
    if m.is_tile_type(tile, TileType::Railway) && m.rail_tile_type(tile) == RAIL_TILE_DEPOT && p.railtype == m.rail_type(tile) {
        if !cb!(h.check_tile_ownership(ctx, tile)) {
            return CmdResult::context_error();
        }
        let old_dir = m.rail_depot_direction(tile);
        if p.dir == old_dir {
            return CmdResult::ok(0);
        }
        if !cb!(h.no_vehicle(ctx, tile)) {
            return CmdResult::context_error();
        }
        // `HasDepotReservation`; `DiagDirToDiagTrack`.
        if map().base(tile).m5 & 0x10 != 0 {
            cb!(h.find_reserving_train(ctx, tile, old_dir & 1));
        }
        rotate = true;
    }

    if !rotate {
        let mut c = 0;
        if !cb!(h.landscape_clear(ctx, tile, cost, &mut c)) {
            return CmdResult::context_error();
        }
        cost = c;
        match cb!(h.check_bridge_and_pool(ctx, tile)) {
            0 => {}
            1 => return CmdResult::context_error(),
            _ => return CmdResult::cmd_error(),
        }
    }

    if p.execute {
        cb!(h.free_reservation(ctx));
        if rotate {
            // `SetDepotReservation(tile, false)`, `SetRailDepotExitDirection`.
            let b = map().base_mut(tile);
            b.m5 = (b.m5 & !0x13) | p.dir;
        } else {
            cb!(h.make_depot(tile, p.railtype, p.dir));
        }
        cb!(h.depot_built(ctx, tile, p.dir));
    }

    CmdResult::ok(cost.saturating_add(p.depot_price).saturating_add(cb!(h.rail_build_cost(p.railtype))))
}

/// The C ABI of the rail commands.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_rail_foundation(tileh: u8, bits: u8) -> u8 {
        rail_foundation(tileh, bits)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_single_rail(p: *const BuildRail, h: *const BuildRailHost) -> CmdResult {
        unsafe { build_single_rail(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_remove_single_rail(p: *const RemoveRail, h: *const RemoveRailHost) -> CmdResult {
        unsafe { remove_single_rail(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_rail_track(p: *const RailTrack, h: *const RailTrackHost) -> CmdResult {
        unsafe { rail_track(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_build_train_depot(p: *const TrainDepot, h: *const TrainDepotHost) -> CmdResult {
        unsafe { build_train_depot(&*p, &*h) }
    }
}
