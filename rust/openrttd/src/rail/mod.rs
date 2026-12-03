/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the railway logic: signal blocks (`src/signal.cpp`) and path reservations (`src/pbs.cpp`).
//! The map accessors are in [`crate::pathfinder::rail`].

// `(*(&raw mut HOST))` is the required way to access a `static mut` without creating a reference to it.
#![allow(clippy::deref_addrof)]

use crate::map::{MapState, TileIndex};
use crate::vehicle::motion::TrainMotion;
use crate::vehicle::tile_hash;
use std::ffi::c_void;

pub mod choose;
pub mod pbs;
pub mod reserve;
pub mod signal;

/// What the railway code needs from C++, set once at start-up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RailHost {
    /// Offset of the `RttdTrainMotion` base in a `Train` (vehicles in the tile hash are `Vehicle *`, which is the
    /// address of the `Train`).
    pub train_motion_offset: isize,
    /// `MarkTileDirtyByTile`.
    pub mark_tile_dirty: Option<unsafe extern "C" fn(tile: u32)>,
    /// `MarkBridgeDirty`.
    pub mark_bridge_dirty: Option<unsafe extern "C" fn(tile: u32)>,
    /// `UpdateLevelCrossing(tile, sound)`.
    pub update_level_crossing: Option<unsafe extern "C" fn(tile: u32, sound: bool)>,
    /// The path reservation triggers (randomisation and animation) of a station or waypoint tile.
    pub trigger_station: Option<unsafe extern "C" fn(tile: u32)>,
    /// `_settings_client.gui.show_track_reservation`.
    pub show_track_reservation: *const bool,
}

static mut HOST: RailHost = RailHost {
    train_motion_offset: 0,
    mark_tile_dirty: None,
    mark_bridge_dirty: None,
    update_level_crossing: None,
    trigger_station: None,
    show_track_reservation: std::ptr::null(),
};

/// The rail type tables (`RailTypeInfo::compatible_railtypes`, and the 90 degree flags: bit 0 allow, bit 1
/// disallow), set by C++ when the rail types are initialised.
pub(crate) struct RailTypes {
    pub compatible: [u64; 64],
    pub flags_90deg: [u8; 64],
}

static mut RAIL_TYPES: RailTypes = RailTypes { compatible: [0; 64], flags_90deg: [0; 64] };

pub(crate) fn rail_types() -> &'static RailTypes {
    // SAFETY: only written by `rttd_rail_set_types`, outside of the game loop.
    unsafe { &*(&raw const RAIL_TYPES) }
}

fn host() -> RailHost {
    // SAFETY: written once at start-up, before the game runs.
    unsafe { *(&raw const HOST) }
}

/// `MarkTileDirtyByTile`.
pub(crate) fn mark_tile_dirty(tile: TileIndex) {
    if let Some(f) = host().mark_tile_dirty {
        unsafe { f(tile) };
    }
}

/// The path reservation triggers (NewGRF randomisation and animation) of a station or waypoint tile.
pub(crate) fn trigger_station(tile: TileIndex) {
    if let Some(f) = host().trigger_station {
        unsafe { f(tile) };
    }
}

/// The map, mutable.
///
/// # Safety
/// Game loop thread only; no other reference to the map may be alive while it is used.
#[allow(clippy::mut_from_ref)]
pub(crate) unsafe fn map_mut() -> &'static mut MapState {
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

pub(crate) fn map() -> &'static MapState {
    unsafe { crate::map::map() }
}

/// `TrackBits` value of `Track::Depot` in a train's track.
pub const TRACK_DEPOT: u8 = 0x80;

/// The track of a train in the tile hash.
fn train_track(veh: *mut c_void) -> u8 {
    unsafe { (*((veh as *mut u8).offset(host().train_motion_offset) as *const TrainMotion)).track }
}

/// The trains (`VehicleType::Train`) on a tile, with their track.
pub(crate) fn trains_on_tile(tile: TileIndex) -> impl Iterator<Item = (*mut c_void, u8)> {
    let m = map();
    let hash = unsafe { tile_hash::hash() };
    hash.on_tile(tile, m.tile_x(tile), m.tile_y(tile)).filter(|(_, n)| n.vtype == 0).map(|(_, n)| (n.veh, train_track(n.veh)))
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// Called once at start-up.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_rail_init(h: RailHost) {
        unsafe { *(&raw mut HOST) = h };
    }

    /// # Safety
    /// `compatible` and `flags_90deg` must point to 64 values.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_rail_set_types(compatible: *const u64, flags_90deg: *const u8) {
        unsafe {
            let t = &mut *(&raw mut RAIL_TYPES);
            t.compatible.copy_from_slice(std::slice::from_raw_parts(compatible, 64));
            t.flags_90deg.copy_from_slice(std::slice::from_raw_parts(flags_90deg, 64));
        }
    }
}
