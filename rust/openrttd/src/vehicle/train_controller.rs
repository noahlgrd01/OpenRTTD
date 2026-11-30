/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! `TrainController` (`src/train_cmd.cpp`): moving every part of a train one step, entering tiles, wagons
//! following the part before them, tunnels and bridges, turning and the end of the line. The fields of the
//! vehicles are shared in place ([`super::motion`]); track status, signals and reservations, stations, tile
//! entry, cache and viewport updates are C++ callbacks.

use super::motion::{TrainMotion, VehicleMotion};
use crate::map::MapState;
use crate::map::tile::TileType;
use std::ffi::c_void;

/// An opaque `Train *`.
pub type Veh = *mut c_void;

/// `Track::Wormhole` and `Track::Depot` as `TrackBits`.
const TRACK_WORMHOLE: u8 = 1 << 6;
const TRACK_DEPOT: u8 = 1 << 7;

/// `VehicleEnterTileState` bits.
const VETS_ENTERED_STATION: u8 = 1 << 0;
const VETS_ENTERED_WORMHOLE: u8 = 1 << 1;
const VETS_CANNOT_ENTER: u8 = 1 << 2;

/// Results of [`TrainHost::front_choose_track`] below 0.
pub mod front {
    /// Stop in front of the signal: the step fails.
    pub const STOP: i32 = -1;
    /// Turn the train around.
    pub const REVERSE: i32 = -2;
}

/// `_connecting_track[enterdir][exitdir]`: the track from one tile edge to another.
const CONNECTING_TRACK: [[u8; 4]; 4] = [[1 << 0, 1 << 3, 0, 1 << 4], [1 << 2, 1 << 1, 1 << 4, 0], [0, 1 << 5, 1 << 0, 1 << 2], [1 << 5, 0, 1 << 3, 1 << 1]];

/// `GetNewVehiclePos` deltas by direction.
const DELTA: [(i32, i32); 8] = [(-1, -1), (-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1)];

/// The C++ side of the controller; vehicles are `Train *`.
#[repr(C)]
pub struct TrainHost {
    pub first: unsafe extern "C" fn(v: Veh) -> Veh,
    pub moving_prev: unsafe extern "C" fn(v: Veh) -> Veh,
    pub moving_next: unsafe extern "C" fn(v: Veh) -> Veh,
    pub is_moving_front: unsafe extern "C" fn(v: Veh) -> bool,
    pub moving_direction: unsafe extern "C" fn(v: Veh) -> u8,
    pub set_moving_direction: unsafe extern "C" fn(v: Veh, dir: u8),
    pub motion: unsafe extern "C" fn(v: Veh) -> *mut VehicleMotion,
    pub train_motion: unsafe extern "C" fn(v: Veh) -> *mut TrainMotion,
    /// `TrainCheckIfLineEnds(v, reverse)`.
    pub line_ends: unsafe extern "C" fn(v: Veh, reverse: bool) -> bool,
    /// `VehicleEnterTile`, as `VehicleEnterTileStates` bits.
    pub enter_tile: unsafe extern "C" fn(v: Veh, tile: u32, x: i32, y: i32) -> u8,
    /// `TrainEnterStation(first, GetStationIndex(tile))`.
    pub enter_station: unsafe extern "C" fn(first: Veh, tile: u32),
    /// The tracks reachable on a new tile (0: invalid rail), with its trackdirs and red signals.
    pub new_tile_tracks:
        unsafe extern "C" fn(v: Veh, first: Veh, is_first: bool, old_tile: u32, new_tile: u32, enterdir: u8, trackdirs: *mut u16, red: *mut u8) -> u8,
    /// The moving front chooses a track and handles signals: the track bits, or a [`front`] code.
    pub front_choose_track: unsafe extern "C" fn(v: Veh, first: Veh, new_tile: u32, enterdir: u8, bits: u8, trackdirs: u16, red: u8) -> i32,
    /// `VehicleEnterTileCoordinates`: adjusts `x` and `y` to the entry of the track, returns the direction.
    pub enter_coordinates: unsafe extern "C" fn(enterdir: u8, track: u8, x: *mut i32, y: *mut i32) -> u8,
    /// The part moved onto `new_tile` on `track` with `dir`: PBS signal, reservation, tile, rail type and track.
    pub entered_new_tile: unsafe extern "C" fn(v: Veh, first: Veh, new_tile: u32, old_tile: u32, track: u8, dir: u8),
    /// The first part turns to `dir`: slow down with the original acceleration model.
    pub turn_slowdown: unsafe extern "C" fn(v: Veh, dir: u8),
    /// The moving front entered a tile: level crossing sound and look ahead.
    pub front_entered: unsafe extern "C" fn(v: Veh, first: Veh),
    /// The moving front leaves a tunnel or bridge: reserve and look ahead.
    pub tunnel_exit: unsafe extern "C" fn(first: Veh, tile: u32),
    /// `GetOtherTunnelBridgeEnd`.
    pub other_end: unsafe extern "C" fn(tile: u32) -> u32,
    pub update_position: unsafe extern "C" fn(v: Veh),
    pub update_delta_xy: unsafe extern "C" fn(v: Veh),
    /// `UpdateInclination(new_tile, false)`: returns the old z.
    pub update_inclination: unsafe extern "C" fn(v: Veh, new_tile: bool) -> i32,
    /// `Vehicle::UpdateViewport(true)` when not hidden.
    pub update_viewport: unsafe extern "C" fn(v: Veh),
    /// `AffectSpeedByZChange(first, dz)`.
    pub affect_speed_by_z: unsafe extern "C" fn(first: Veh, dz: i32),
    /// Signals and level crossings after a part changed tile.
    pub signals_after_move: unsafe extern "C" fn(v: Veh, first: Veh, new_tile: u32, old_tile: u32, enterdir: u8),
    /// The periodic look ahead of the moving front.
    pub periodic_lookahead: unsafe extern "C" fn(v: Veh, first: Veh),
    /// A part changed direction: update the curve speed limit.
    pub curve_speed: unsafe extern "C" fn(first: Veh),
    /// `ReverseTrainDirection(first)`.
    pub reverse: unsafe extern "C" fn(first: Veh),
    /// A following part lost its way.
    pub disconnected: unsafe extern "C" fn() -> !,
    /// `UpdateDeltaXY`, move to `x`, `y`, `UpdatePosition`, `UpdateInclination(new_tile, false)` and, for the
    /// first vehicle, `AffectSpeedByZChange`.
    pub step_to: unsafe extern "C" fn(v: Veh, first: Veh, x: i32, y: i32, new_tile: bool, is_first: bool),
    /// Offsets of the motion fields in a `Train`.
    pub motion_offset: isize,
    pub train_motion_offset: isize,
}

impl TrainHost {
    fn motion_of(&self, v: Veh) -> *mut VehicleMotion {
        unsafe { (v as *mut u8).offset(self.motion_offset) as *mut VehicleMotion }
    }

    fn train_motion_of(&self, v: Veh) -> *mut TrainMotion {
        unsafe { (v as *mut u8).offset(self.train_motion_offset) as *mut TrainMotion }
    }
}

fn map() -> &'static MapState {
    unsafe { crate::map::map() }
}

/// `DiagdirBetweenTiles` for neighbouring tiles.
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

/// `TrainController`: move `v` and the parts after it (up to `nomove`) one step; false when it could not.
///
/// # Safety
/// `v` must be a valid `Train *` and the callbacks valid.
pub unsafe fn controller(h: &TrainHost, v: Veh, nomove: Veh, reverse: bool) -> bool {
    unsafe {
        let first = (h.first)(v);
        let mut prev = (h.moving_prev)(v);
        let mut v = v;
        let mut direction_changed = false;

        while v != nomove {
            let m = h.motion_of(v);
            let t = h.train_motion_of(v);
            let mut enterdir = 0u8;
            let mut update_signals_crossing = false;

            let (dx, dy) = DELTA[(h.moving_direction)(v) as usize];
            let (mut x, mut y) = ((*m).x_pos + dx, (*m).y_pos + dy);
            let mut old_tile = (*m).tile;
            let new_tile = map().tile_xy((x as u32) >> 4, (y as u32) >> 4);

            if (*t).track != TRACK_WORMHOLE {
                if old_tile == new_tile {
                    if (*t).track == TRACK_DEPOT {
                        /* Inside a depot. */
                        x = (*m).x_pos;
                        y = (*m).y_pos;
                    } else {
                        /* Reverse at the end of the track, without moving. */
                        if (h.is_moving_front)(v) && !(h.line_ends)(v, reverse) {
                            return false;
                        }
                        let vets = (h.enter_tile)(v, new_tile, x, y);
                        if vets & VETS_CANNOT_ENTER != 0 {
                            return invalid_rail(h, first, prev, reverse);
                        }
                        if vets & VETS_ENTERED_STATION != 0 {
                            /* The new position is the end of the platform. */
                            (h.enter_station)(first, new_tile);
                        }
                    }
                } else {
                    /* A new tile is about to be entered. */
                    enterdir = diagdir_between(old_tile, new_tile);
                    assert!(enterdir < 4);
                    let mut trackdirs = 0u16;
                    let mut red = 0u8;
                    let bits = (h.new_tile_tracks)(v, first, prev.is_null(), old_tile, new_tile, enterdir, &mut trackdirs, &mut red);
                    if bits == 0 {
                        return invalid_rail(h, first, prev, reverse);
                    }

                    let chosen = if (h.is_moving_front)(v) {
                        match (h.front_choose_track)(v, first, new_tile, enterdir, bits, trackdirs, red) {
                            front::STOP => return false,
                            front::REVERSE => return reverse_train(h, first, reverse),
                            c => c as u8,
                        }
                    } else {
                        /* A wagon follows the part before it. */
                        let pm = h.motion_of(prev);
                        let pt = h.train_motion_of(prev);
                        let c = if (*pm).tile == new_tile {
                            /* Into a tunnel the wormhole is entered earlier: take the track into it. */
                            if (*pt).track == TRACK_WORMHOLE { bits } else { (*pt).track }
                        } else {
                            /* The part before is already on the second next tile: the track leading there. */
                            let exitdir = diagdir_between(new_tile, (*pm).tile);
                            assert!(exitdir < 4);
                            CONNECTING_TRACK[enterdir as usize][exitdir as usize]
                        };
                        c & bits
                    };

                    /* The entry of the chosen track and the direction to use. */
                    let track = if chosen == 0 { 0xFF } else { chosen.trailing_zeros() as u8 };
                    let chosen_dir = (h.enter_coordinates)(enterdir, track, &mut x, &mut y);

                    let vets = (h.enter_tile)(v, new_tile, x, y);
                    if vets & VETS_CANNOT_ENTER != 0 {
                        return invalid_rail(h, first, prev, reverse);
                    }
                    if vets & VETS_ENTERED_WORMHOLE == 0 {
                        (h.entered_new_tile)(v, first, new_tile, old_tile, chosen, chosen_dir);
                    }

                    /* Signals are updated after the position hash, in UpdateInclination. */
                    update_signals_crossing = true;

                    if chosen_dir != (h.moving_direction)(v) {
                        if prev.is_null() {
                            (h.turn_slowdown)(v, chosen_dir);
                        }
                        direction_changed = true;
                        (h.set_moving_direction)(v, chosen_dir);
                    }

                    if (h.is_moving_front)(v) {
                        (*h.train_motion_of(first)).wait_counter = 0;
                        (h.front_entered)(v, first);
                    }

                    if vets & VETS_ENTERED_STATION != 0 {
                        /* The new position is where we want to stop. */
                        (h.enter_station)(first, new_tile);
                    }
                }
            } else if map().is_tile_type(new_tile, TileType::TunnelBridge) && (h.enter_tile)(v, new_tile, x, y) & VETS_ENTERED_WORMHOLE != 0 {
                /* Leaving the tunnel or bridge: look ahead. */
                if (h.is_moving_front)(v) {
                    (h.tunnel_exit)(first, new_tile);
                }
                /* A train reversed inside the tunnel or bridge: the old tile is the other end. */
                if old_tile == new_tile {
                    old_tile = (h.other_end)(old_tile);
                }
            } else {
                (*m).x_pos = x;
                (*m).y_pos = y;
                (h.update_position)(v);
                (h.update_viewport)(v);
                prev = v;
                v = (h.moving_next)(v);
                continue;
            }

            /* Sprite bounds, position, inclination and, for the first vehicle of the train, its effect on the speed. */
            (h.step_to)(v, first, x, y, new_tile != old_tile, prev.is_null());

            if update_signals_crossing {
                (h.signals_after_move)(v, first, new_tile, old_tile, enterdir);
            }
            (h.periodic_lookahead)(v, first);

            prev = v;
            v = (h.moving_next)(v);
        }

        if direction_changed {
            (h.curve_speed)(first);
        }
        true
    }
}

/// End of line: only the moving front may get here.
unsafe fn invalid_rail(h: &TrainHost, first: Veh, prev: Veh, reverse: bool) -> bool {
    if !prev.is_null() {
        unsafe { (h.disconnected)() };
    }
    unsafe { reverse_train(h, first, reverse) }
}

unsafe fn reverse_train(h: &TrainHost, first: Veh, reverse: bool) -> bool {
    if reverse {
        unsafe {
            (*h.train_motion_of(first)).wait_counter = 0;
            let m = &mut *h.motion_of(first);
            m.cur_speed = 0;
            m.subspeed = 0;
            (h.reverse)(first);
        }
    }
    false
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// See [`controller`].
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_train_controller(h: *const TrainHost, v: Veh, nomove: Veh, reverse: bool) -> bool {
        unsafe { controller(&*h, v, nomove, reverse) }
    }
}
