/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of building the tiles of rail stations (`CmdBuildRailStation` in `src/station_cmd.cpp` when executing):
//! the station tiles themselves (`MakeStation`, `MakeRailStation`), the infrastructure counts, and the extension
//! of the reservations of the platforms; the noise of airports, the decision of the local authority and the tiles
//! of `CmdBuildAirport`; the tiles of `CmdBuildRoadWaypoint`. Train reservations, station specs and their NewGRF callbacks, towns, airport specs,
//! animation, the random bits and the signal updates are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::road::may_have_road;
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use crate::rail::pbs::set_rail_station_platform_reservation;
use std::ffi::c_void;

/// `StationType::Rail` and `StationType::Airport`.
const STATION_RAIL: u8 = 0;
const STATION_AIRPORT: u8 = 1;
/// `StationType::RoadWaypoint`, `INVALID_ROADTYPE` and `ROAD_STOP_TRACKBIT_FACTOR`.
const STATION_ROAD_WAYPOINT: u8 = 8;
const INVALID_ROADTYPE: u8 = 0x3F;
const ROAD_STOP_TRACKBIT_FACTOR: i32 = 2;
/// `WaterClass::Invalid`.
const WATER_CLASS_INVALID: u8 = 3;
/// The flags of a station tile (`StationSpec::TileFlag`): blocked, pylons, no wires.
const TILE_BLOCKED: u8 = 1;
const TILE_PYLONS: u8 = 2;
const TILE_NO_WIRES: u8 = 4;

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
    /// `MakeStation`.
    pub fn make_station(&mut self, t: TileIndex, owner: u8, station: u16, station_type: u8, section: u8, wc: u8) {
        let b = self.base_mut(t);
        b.type_ = (b.type_ & 0x0F) | ((TileType::Station as u8) << 4);
        // Owner, water class, not a docking tile.
        b.m1 = (owner & 0x1F) | ((wc & 3) << 5);
        b.m2 = station;
        b.m3 = 0;
        b.m4 = 0;
        b.m5 = section;
        let e = self.ext_mut(t);
        e.m6 = (e.m6 & !0xFC) | ((station_type & 0xF) << 3);
        e.m7 = 0;
        e.m8 = 0;
    }

    /// `MakeRailStation`: without reservation.
    pub fn make_rail_station(&mut self, t: TileIndex, owner: u8, station: u16, axis: u8, section: u8, rail_type: u8) {
        self.make_station(t, owner, station, STATION_RAIL, section + axis, WATER_CLASS_INVALID);
        let e = self.ext_mut(t);
        e.m8 = (e.m8 & !0x3F) | (rail_type & 0x3F) as u16;
        e.m6 &= !0x04;
    }
}

/// The C++ parts of building the tiles of a rail station.
#[repr(C)]
pub struct RailStationBuildHost {
    pub ctx: *mut c_void,
    /// Free the reservation of the train reserving a station tile, to restore it after building.
    pub free_reservation: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, track: u8),
    /// Change the rail (of the rail type) and station infrastructure of the owner.
    pub rail_infrastructure: unsafe extern "C" fn(ctx: *mut c_void, rail_type: u8, delta: i32),
    pub station_infrastructure: unsafe extern "C" fn(ctx: *mut c_void, delta: i32),
    /// `DeleteAnimatedTile(tile)`.
    pub delete_animated_tile: unsafe extern "C" fn(tile: u32),
    /// Free the spec of the station tile which was built over; close the NewGRF inspect window without spec.
    pub replaced_spec: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, old_spec_index: u8),
    /// `GB(Random(), 0, 4)`.
    pub random_bits: unsafe extern "C" fn() -> u8,
    /// The NewGRF layout callback of the tile (its new gfx, or -1) and the animation trigger; with a spec only.
    pub tile_layout: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, gfx: u8, track: u32, pos: u32) -> i32,
    /// The flags of a station gfx (`TILE_BLOCKED`, `TILE_PYLONS`, `TILE_NO_WIRES`).
    pub tile_flags: unsafe extern "C" fn(ctx: *mut c_void, gfx: u8) -> u8,
    /// A track of the station is done: update its signals and the pathfinder.
    pub track_done: unsafe extern "C" fn(tile: u32, track: u8),
}

/// The parameters of building the tiles of a rail station.
#[repr(C)]
pub struct RailStationBuild {
    pub tile: u32,
    pub axis: u8,
    pub numtracks: u8,
    pub plat_len: u8,
    /// The layout of the tiles, track by track.
    pub layout: *const u8,
    pub owner: u8,
    pub station: u16,
    pub rail_type: u8,
    /// The index of the spec in the station, and whether there is a spec.
    pub spec_index: u8,
    pub has_spec: bool,
}

/// The tiles of `CmdBuildRailStation` when executing it, without restoring the reservations of the trains.
pub fn build_rail_station_tiles(p: &RailStationBuild, h: &RailStationBuildHost) {
    let ctx = h.ctx;
    let layout = unsafe { std::slice::from_raw_parts(p.layout, p.numtracks as usize * p.plat_len as usize) };
    let m = map();
    let sx = m.size_x;
    // The next platform tile, and the next track.
    let (tile_delta, track_delta) = if p.axis == 0 { (1u32, sx) } else { (sx, 1u32) };
    let track = p.axis;
    let mut it = layout.iter();
    let mut tile_track = p.tile;
    for i in 0..p.numtracks as u32 {
        let mut tile = tile_track;
        for j in 0..p.plat_len as u32 {
            let gfx = *it.next().unwrap();
            let m = map();
            if m.is_rail_station_tile(tile) {
                // Trains reserving the tile get their reservation back after building.
                if m.has_station_reservation(tile) {
                    cb!(h.free_reservation(ctx, tile, m.rail_station_track(tile)));
                }
                // The rail type can change when building over a station.
                let m = map();
                if !m.is_station_tile_blocked(tile) {
                    cb!(h.rail_infrastructure(ctx, m.rail_type(tile), -1));
                }
                cb!(h.station_infrastructure(ctx, -1));
            }
            cb!(h.delete_animated_tile(tile));
            let m = map();
            let old_spec_index = if m.has_station_tile_rail(tile) { m.base(tile).m4 } else { 0 };

            m.make_rail_station(tile, p.owner, p.station, p.axis, gfx, p.rail_type);
            cb!(h.replaced_spec(ctx, tile, old_spec_index));
            let bits = cb!(h.random_bits());
            let m = map();
            m.base_mut(tile).m4 = p.spec_index;
            let m3 = &mut m.base_mut(tile).m3;
            *m3 = (*m3 & 0x0F) | ((bits & 0xF) << 4);
            m.ext_mut(tile).m7 = 0;

            if p.has_spec {
                let new_gfx = cb!(h.tile_layout(ctx, tile, gfx + p.axis, i, j));
                if new_gfx >= 0 {
                    map().base_mut(tile).m5 = new_gfx as u8;
                }
            }

            // `SetRailStationTileFlags`.
            let flags = cb!(h.tile_flags(ctx, map().base(tile).m5));
            let m = map();
            let blocked = flags & TILE_BLOCKED != 0;
            let mut m3 = m.base(tile).m3 & !0x07;
            if blocked {
                m3 |= 1;
            }
            if flags & TILE_NO_WIRES == 0 {
                m3 |= 2;
            }
            if flags & TILE_PYLONS != 0 {
                m3 |= 4;
            }
            m.base_mut(tile).m3 = m3;

            if !blocked {
                cb!(h.rail_infrastructure(ctx, p.rail_type, 1));
            }
            cb!(h.station_infrastructure(ctx, 1));
            tile = tile.wrapping_add(tile_delta);
        }
        cb!(h.track_done(tile_track, track));
        tile_track = tile_track.wrapping_add(track_delta);
    }
}

/// The reservations of the trains already on the platforms of a new rail station: a platform with a reserved tile
/// is reserved entirely.
pub fn extend_platform_reservations(tile_org: TileIndex, axis: u8, numtracks: u8, compatible: &[u64; 64]) {
    let m = map();
    let track_delta = if axis == 0 { m.size_x } else { 1 };
    // `AxisToDiagDir`: south-west along X, south-east along Y.
    let dir = 2 - axis;
    let reverse = (dir + 2) & 3;
    let mut tile = tile_org;
    for _ in 0..numtracks {
        let m = map();
        // No reservations on eye candy parts.
        if !m.is_station_tile_blocked(tile) {
            // The platform reachable from this tile.
            let mut begin = tile;
            loop {
                let next = m.tile_add_diagdir(begin, reverse as usize);
                if !m.is_compatible_train_station_tile(next, begin, compatible) {
                    break;
                }
                begin = next;
            }
            let mut end = tile;
            loop {
                let next = m.tile_add_diagdir(end, dir as usize);
                if !m.is_compatible_train_station_tile(next, end, compatible) {
                    break;
                }
                end = next;
            }
            let mut reservation = false;
            let mut t = begin;
            while !reservation && t <= end {
                reservation = m.has_station_reservation(t);
                t = m.tile_add_diagdir(t, dir as usize);
            }
            if reservation {
                set_rail_station_platform_reservation(begin, dir, true);
            }
        }
        tile = tile.wrapping_add(track_delta);
    }
}

/// `GetAirportNoiseLevelForDistance`.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_airport_noise_for_distance(noise_level: u8, distance: u32, town_council_tolerance: u8) -> u8 {
    // 0 cannot be accounted, and 1 is the lowest that can be reduced from the town.
    if noise_level < 2 {
        return noise_level;
    }
    // The less tolerant a town, the further an airport must be for less noise.
    let tolerance_distance = 8u32.wrapping_add(town_council_tolerance as u32 * 4) as u8 as u32;
    let reduction = distance / tolerance_distance;
    if reduction >= noise_level as u32 { 1 } else { noise_level - reduction as u8 }
}

/// The C++ part of `AirportGetNearestTown`.
#[repr(C)]
pub struct NearestTownHost {
    pub ctx: *mut c_void,
    /// `CalcClosestTownFromTile(tile, threshold)`: the town and its distance, false without town.
    pub closest_town: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, threshold: u32, town: *mut u16, dist: *mut u32) -> bool,
}

/// `AirportGetNearestTown`: the nearest town to the tiles on the perimeter of the airport, the lowest index on a
/// tie; `0xFFFF` without town. The distance is in `mindist`.
pub fn airport_nearest_town(tiles: &[TileIndex], tile: TileIndex, width: u32, height: u32, mindist: &mut u32, h: &NearestTownHost) -> u16 {
    let m = map();
    let min_x = m.tile_x(tile);
    let min_y = m.tile_y(tile);
    let max_x = min_x + width - 1;
    let max_y = min_y + height - 1;
    let mut nearest: u16 = 0xFFFF;
    *mindist = u32::MAX - 1;
    for &t in tiles {
        let (x, y) = (m.tile_x(t), m.tile_y(t));
        if x == min_x || x == max_x || y == min_y || y == max_y {
            let mut town = 0;
            let mut dist = 0;
            if !cb!(h.closest_town(h.ctx, t, mindist.wrapping_add(1), &mut town, &mut dist)) {
                continue;
            }
            if dist == *mindist && town < nearest {
                nearest = town;
            }
            if dist < *mindist {
                nearest = town;
                *mindist = dist;
            }
        }
    }
    nearest
}

/// The decision of the local authority on a new airport: 0 allowed, 1 too noisy for the nearest town, 2 too many
/// airports in the closest town. `count_airports` counts the airports of the closest town.
pub fn airport_authority(
    noise_setting: bool,
    noise_reached: u32,
    new_noise: u32,
    max_noise: u32,
    permissive: bool,
    count_airports: impl FnOnce() -> u32,
) -> u8 {
    if noise_setting {
        if noise_reached + new_noise > max_noise {
            return 1;
        }
    } else if !permissive && count_airports() >= 2 {
        return 2;
    }
    0
}

/// The C++ parts of building the tiles of an airport.
#[repr(C)]
pub struct AirportBuildHost {
    pub ctx: *mut c_void,
    /// `GB(Random(), 0, 4)`.
    pub random_bits: unsafe extern "C" fn() -> u8,
    /// Add the tile to the airport, and to the animated tiles if its gfx is animated.
    pub add_tile: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, gfx: u8),
    /// The animation trigger of a built tile.
    pub trigger: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
}

/// The tiles of `CmdBuildAirport` when executing it.
pub fn build_airport_tiles(tiles: &[TileIndex], gfx: &[u8], owner: u8, station: u16, h: &AirportBuildHost) {
    for (&t, &g) in tiles.iter().zip(gfx) {
        map().make_station(t, owner, station, STATION_AIRPORT, g, WATER_CLASS_INVALID);
        let bits = cb!(h.random_bits());
        let m3 = &mut map().base_mut(t).m3;
        *m3 = (*m3 & 0x0F) | ((bits & 0xF) << 4);
        cb!(h.add_tile(h.ctx, t, g));
    }
    // The animation triggers once all tiles are built.
    for &t in tiles {
        cb!(h.trigger(h.ctx, t));
    }
}

/// The C++ parts of building the tiles of a road waypoint.
#[repr(C)]
pub struct RoadWaypointBuildHost {
    pub ctx: *mut c_void,
    /// Remove the road waypoint stop already on a tile, replaced by the new one.
    pub remove_stop: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// Add the tile to the area of the waypoint.
    pub add_tile: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// `UpdateCompanyRoadInfrastructure(rt, owner, count)`.
    pub road_infrastructure: unsafe extern "C" fn(rt: u8, owner: u8, count: i32),
    /// Make the drive-through stop tile, with its spec, random bits and station infrastructure, and redraw it.
    pub make_stop: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, road_owner: u8, tram_owner: u8, road_rt: u8, tram_rt: u8),
}

/// The tiles of `CmdBuildRoadWaypoint` when executing it.
pub fn build_road_waypoint_tiles(tiles: &[TileIndex], company: u8, h: &RoadWaypointBuildHost) {
    let ctx = h.ctx;
    for &tile in tiles {
        // The road types and owners before clearing the tile.
        let m = map();
        let road = may_have_road(m, tile);
        let road_rt = if road { m.road_type(tile, 0) } else { INVALID_ROADTYPE };
        let tram_rt = if road { m.road_type(tile, 1) } else { INVALID_ROADTYPE };
        let road_owner = if road_rt != INVALID_ROADTYPE { m.road_owner_rtt(tile, false) } else { company };
        let tram_owner = if tram_rt != INVALID_ROADTYPE { m.road_owner_rtt(tile, true) } else { company };

        if m.is_tile_type(tile, TileType::Station) && m.station_type(tile) == STATION_ROAD_WAYPOINT {
            cb!(h.remove_stop(ctx, tile));
        }
        cb!(h.add_tile(ctx, tile));
        // The road bits of a normal road tile are replaced by the stop.
        if let Some((r, t)) = map().normal_road_bits(tile) {
            cb!(h.road_infrastructure(road_rt, road_owner, -(r.count_ones() as i32)));
            cb!(h.road_infrastructure(tram_rt, tram_owner, -(t.count_ones() as i32)));
        }
        cb!(h.road_infrastructure(road_rt, road_owner, ROAD_STOP_TRACKBIT_FACTOR));
        cb!(h.road_infrastructure(tram_rt, tram_owner, ROAD_STOP_TRACKBIT_FACTOR));
        cb!(h.make_stop(ctx, tile, road_owner, tram_owner, road_rt, tram_rt));
    }
}

/// The C ABI of building station tiles.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_build_rail_station_tiles(p: *const RailStationBuild, h: *const RailStationBuildHost) {
        unsafe { build_rail_station_tiles(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_extend_platform_reservations(tile: u32, axis: u8, numtracks: u8) {
        extend_platform_reservations(tile, axis, numtracks, &crate::rail::rail_types().compatible);
    }
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_nearest_town(
        tiles: *const u32,
        count: u32,
        tile: u32,
        width: u32,
        height: u32,
        mindist: *mut u32,
        h: *const NearestTownHost,
    ) -> u16 {
        let tiles = unsafe { std::slice::from_raw_parts(tiles, count as usize) };
        airport_nearest_town(tiles, tile, width, height, unsafe { &mut *mindist }, unsafe { &*h })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_authority(
        noise_setting: bool,
        noise_reached: u32,
        new_noise: u32,
        max_noise: u32,
        permissive: bool,
        ctx: *mut c_void,
        count_airports: unsafe extern "C" fn(ctx: *mut c_void) -> u32,
    ) -> u8 {
        airport_authority(noise_setting, noise_reached, new_noise, max_noise, permissive, || unsafe { count_airports(ctx) })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_build_airport_tiles(tiles: *const u32, gfx: *const u8, count: u32, owner: u8, station: u16, h: *const AirportBuildHost) {
        let tiles = unsafe { std::slice::from_raw_parts(tiles, count as usize) };
        let gfx = unsafe { std::slice::from_raw_parts(gfx, count as usize) };
        build_airport_tiles(tiles, gfx, owner, station, unsafe { &*h })
    }
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_build_road_waypoint_tiles(tiles: *const u32, count: u32, company: u8, h: *const RoadWaypointBuildHost) {
        let tiles = unsafe { std::slice::from_raw_parts(tiles, count as usize) };
        build_road_waypoint_tiles(tiles, company, unsafe { &*h })
    }
}
