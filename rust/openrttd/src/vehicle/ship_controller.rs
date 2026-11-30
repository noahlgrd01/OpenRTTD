/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! The movement part of `ShipController` (`src/ship_cmd.cpp`): turning on the spot, locks, advancing by the
//! speed, entering tiles, choosing the next track and stopping to turn. The fields are shared in place
//! ([`super::motion`]); the pathfinder, orders at docks, buoys and depots, tile entry and viewports are C++ callbacks.

use super::motion::{ShipMotion, VehicleMotion};
use crate::map::MapState;
use crate::map::tile::TileType;
use std::ffi::c_void;

/// An opaque `Ship *`.
pub type Veh = *mut c_void;

const TRACK_WORMHOLE: u8 = 1 << 6;
const TRACK_DEPOT: u8 = 1 << 7;
const INVALID_TRACK: u8 = 0xFF;

const VETS_ENTERED_WORMHOLE: u8 = 1 << 1;
const VETS_CANNOT_ENTER: u8 = 1 << 2;

/// Results of [`ShipHost::same_tile`].
pub mod same_tile {
    pub const CONTINUE: i32 = 0;
    /// Stop moving this tick (entered a depot).
    pub const STOP: i32 = 1;
    /// Turn around and stop moving.
    pub const REVERSE: i32 = 2;
}

/// `GetNewVehiclePos` deltas by direction.
const DELTA: [(i32, i32); 8] = [(-1, -1), (-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1)];

/// The C++ side of the ship movement; vehicles are `Ship *`.
#[repr(C)]
pub struct ShipHost {
    pub motion: unsafe extern "C" fn(v: Veh) -> *mut VehicleMotion,
    pub ship_motion: unsafe extern "C" fn(v: Veh) -> *mut ShipMotion,
    pub tick_counter: unsafe extern "C" fn(v: Veh) -> u8,
    /// The visible rotation changed: refresh the sprite and the viewport.
    pub rotated: unsafe extern "C" fn(v: Veh),
    /// `ShipMoveUpDownOnLock`.
    pub lock_move: unsafe extern "C" fn(v: Veh) -> bool,
    /// `ShipAccelerate`: the number of steps of this tick.
    pub accelerate: unsafe extern "C" fn(v: Veh) -> u32,
    /// `VehicleEnterTile`, as `VehicleEnterTileStates` bits.
    pub enter_tile: unsafe extern "C" fn(v: Veh, tile: u32, x: i32, y: i32) -> u8,
    /// Orders when moving inside a tile: leaving stations, buoys, depots and docks ([`same_tile`]).
    pub same_tile: unsafe extern "C" fn(v: Veh, tile: u32, x: i32, y: i32) -> i32,
    /// `ReverseShip`.
    pub reverse: unsafe extern "C" fn(v: Veh),
    /// No track on the new tile: reverse into a track of the current tile or turn around.
    pub dead_end: unsafe extern "C" fn(v: Veh),
    /// `GetAvailShipTracks(tile, diagdir)`.
    pub avail_tracks: unsafe extern "C" fn(tile: u32, diagdir: u8) -> u8,
    /// `ChooseShipTrack`.
    pub choose_track: unsafe extern "C" fn(v: Veh, tile: u32, tracks: u8) -> u8,
    /// `VehicleEnterTileCoordinates`: adjusts `x` and `y`, returns the direction.
    pub enter_coordinates: unsafe extern "C" fn(enterdir: u8, track: u8, x: *mut i32, y: *mut i32) -> u8,
    /// The ship moved from `old_tile`: update its cache when the water class changed.
    pub changed_tile: unsafe extern "C" fn(v: Veh, old_tile: u32),
    /// Back on a bridge head: consume the path cache entry.
    pub pop_path: unsafe extern "C" fn(v: Veh),
    pub update_position: unsafe extern "C" fn(v: Veh),
    /// `Vehicle::UpdateViewport(true)` when not hidden (`full` false), or `UpdateViewport(true, true)`.
    pub update_viewport: unsafe extern "C" fn(v: Veh, full: bool),
}

fn map() -> &'static MapState {
    unsafe { crate::map::map() }
}

fn diagdir_between(from: u32, to: u32) -> u8 {
    let m = map();
    let (fx, fy, tx, ty) = (m.tile_x(from) as i64, m.tile_y(from) as i64, m.tile_x(to) as i64, m.tile_y(to) as i64);
    match (tx - fx, ty - fy) {
        (-1, 0) => 0,
        (0, 1) => 1,
        (1, 0) => 2,
        (0, -1) => 3,
        _ => 4,
    }
}

/// Move a ship for this tick, after its orders and loading were handled.
///
/// # Safety
/// `v` must be a valid `Ship *` and the callbacks valid.
pub unsafe fn ship_move(h: &ShipHost, v: Veh) {
    unsafe {
        let m = (h.motion)(v);
        let s = (h.ship_motion)(v);

        /* Rotating on the spot. */
        if (*m).direction != (*s).rotation {
            if (h.tick_counter)(v) & 7 == 0 {
                let diff = (*m).direction.wrapping_sub((*s).rotation) % 8;
                let limited = if diff > 4 { 7 } else { 1 };
                (*s).rotation = ((*s).rotation + limited) % 8;
                (h.rotated)(v);
            }
            return;
        }

        if (h.lock_move)(v) {
            return;
        }

        let steps = (h.accelerate)(v);
        for _ in 0..steps {
            if (h.lock_move)(v) {
                return;
            }

            let (dx, dy) = DELTA[(*m).direction as usize];
            let (mut x, mut y) = ((*m).x_pos + dx, (*m).y_pos + dy);
            let old_tile = (*m).tile;
            let new_tile = map().tile_xy((x as u32) >> 4, (y as u32) >> 4);

            if (*s).state != TRACK_WORMHOLE {
                if old_tile == new_tile {
                    /* Staying in the tile. */
                    if (*s).state == TRACK_DEPOT {
                        x = (*m).x_pos;
                        y = (*m).y_pos;
                    } else {
                        if (h.enter_tile)(v, new_tile, x, y) & VETS_CANNOT_ENTER != 0 {
                            return (h.reverse)(v);
                        }
                        match (h.same_tile)(v, new_tile, x, y) {
                            same_tile::STOP => return,
                            same_tile::REVERSE => return (h.reverse)(v),
                            _ => {}
                        }
                    }
                } else {
                    /* A new tile. */
                    if !map().is_valid_tile(new_tile) {
                        return (h.reverse)(v);
                    }
                    let diagdir = diagdir_between(old_tile, new_tile);
                    assert!(diagdir < 4);
                    let tracks = (h.avail_tracks)(new_tile, diagdir);
                    if tracks == 0 {
                        return (h.dead_end)(v);
                    }

                    /* Choose a direction, and continue if we find one. */
                    let track = (h.choose_track)(v, new_tile, tracks);
                    if track == INVALID_TRACK || track > 5 {
                        return (h.reverse)(v);
                    }

                    /* The entrance of the new tile and the direction to use. */
                    let chosen_dir = (h.enter_coordinates)(diagdir, track, &mut x, &mut y);

                    let vets = (h.enter_tile)(v, new_tile, x, y);
                    if vets & VETS_CANNOT_ENTER != 0 {
                        return (h.reverse)(v);
                    }
                    if vets & VETS_ENTERED_WORMHOLE == 0 {
                        (*m).tile = new_tile;
                        (*s).state = 1 << track;
                        (h.changed_tile)(v, old_tile);
                    }

                    let diff = chosen_dir.wrapping_sub((*m).direction) % 8;
                    if diff == 0 || diff == 1 || diff == 7 {
                        /* Continue at speed. */
                        (*m).direction = chosen_dir;
                        (*s).rotation = chosen_dir;
                    } else {
                        /* Stop for rotation, remembering the position to avoid a movement glitch. */
                        (*m).cur_speed = 0;
                        (*m).direction = chosen_dir;
                        (*s).rotation_x_pos = (*m).x_pos as i16;
                        (*s).rotation_y_pos = (*m).y_pos as i16;
                    }
                }
            } else {
                /* On a bridge. */
                if !map().is_tile_type(new_tile, TileType::TunnelBridge) || (h.enter_tile)(v, new_tile, x, y) & VETS_ENTERED_WORMHOLE == 0 {
                    (*m).x_pos = x;
                    (*m).y_pos = y;
                    (h.update_position)(v);
                    (h.update_viewport)(v, false);
                    continue;
                }
                /* Back on the bridge head: the path cache entry was not used to choose a track. */
                (h.pop_path)(v);
            }

            (*m).x_pos = x;
            (*m).y_pos = y;
            (h.update_position)(v);
            (h.update_viewport)(v, true);
        }
    }
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// See [`ship_move`].
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_ship_move(h: *const ShipHost, v: Veh) {
        unsafe { ship_move(&*h, v) }
    }
}
