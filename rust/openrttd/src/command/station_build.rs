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
//! of the reservations of the platforms. Train reservations, station specs and their NewGRF callbacks, animation,
//! the random bits and the signal updates are C++ callbacks.

#![allow(clippy::deref_addrof)]

use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use crate::rail::pbs::set_rail_station_platform_reservation;
use std::ffi::c_void;

/// `StationType::Rail`.
const STATION_RAIL: u8 = 0;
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
}
