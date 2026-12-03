/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the track choice and path reservation of trains in `src/train_cmd.cpp`: `ChooseTrainTrack` and
//! `TryPathReserve`, on the reservation functions in Rust. The pathfinder, the order look ahead
//! (`VehicleOrderSaver`), servicing, following the current reservation, stuck trains and redraws are C++ callbacks.

use super::map;
use super::pbs::{PbsTileInfo, follower, has_pbs_signal_on_trackdir, has_reserved_tracks, is_safe_waiting_position, set_signal_state, try_reserve_rail_track};
use super::reserve::extend_train_reservation;
use crate::map::TileIndex;
use crate::pathfinder::track::{EXITDIR_REACHES_TRACKDIRS, trackdir_bits_to_track_bits, trackdir_to_exitdir};
use std::ffi::c_void;

/// `INVALID_TILE`, `Track::Invalid` and `Trackdir::Invalid`.
const INVALID_TILE: TileIndex = 0xFFFF_FFFF;
const INVALID_TRACK: u8 = 0xFF;
const INVALID_TRACKDIR: u8 = 0xFF;

/// `_track_enterdir_to_trackdir`.
const TRACK_ENTERDIR_TO_TRACKDIR: [[u8; 4]; 6] =
    [[0, 0xFF, 8, 0xFF], [0xFF, 1, 0xFF, 9], [0xFF, 2, 10, 0xFF], [3, 0xFF, 0xFF, 11], [12, 4, 0xFF, 0xFF], [0xFF, 0xFF, 5, 13]];
/// `_track_crosses_tracks`.
const TRACK_CROSSES_TRACKS: [u8; 6] = [2, 1, 16 | 32, 16 | 32, 4 | 8, 4 | 8];

/// `DiagdirReachesTracks`.
fn diagdir_reaches_tracks(d: u8) -> u8 {
    trackdir_bits_to_track_bits(EXITDIR_REACHES_TRACKDIRS[d as usize])
}

/// `FindFirstTrack`.
fn first_track(bits: u8) -> u8 {
    if bits == 0 { INVALID_TRACK } else { bits.trailing_zeros() as u8 }
}

/// The moving front of a train.
#[repr(C)]
#[derive(Default)]
pub struct MovingFront {
    pub tile: u32,
    pub trackdir: u8,
    /// `track == Track::Depot`.
    pub in_depot: bool,
}

/// The rail properties of a train.
#[repr(C)]
pub struct ChooseTrain {
    pub v: *mut c_void,
    pub owner: u8,
    /// `compatible_railtypes` and `GetAllCompatibleRailTypes(railtypes)`.
    pub compatible_railtypes: u64,
    pub all_compatible_railtypes: u64,
}

/// The settings and C++ parts of the track choice.
#[repr(C)]
pub struct ChooseHost {
    /// `_settings_game.pf.reserve_paths` and `forbid_90_deg`.
    pub reserve_paths: bool,
    pub forbid_90deg: bool,
    /// The moving front of the train.
    pub moving_front: unsafe extern "C" fn(v: *mut c_void, mf: *mut MovingFront),
    /// `FollowTrainReservation(v, &other)`: the end of the reservation, and whether another train is on it (only
    /// searched when `other_train` is not null).
    pub follow_reservation: unsafe extern "C" fn(v: *mut c_void, other_train: *mut bool) -> PbsTileInfo,
    /// `MarkTrainAsStuck`.
    pub mark_stuck: unsafe extern "C" fn(v: *mut c_void),
    /// `FreeTrainTrackReservation`.
    pub free_reservation: unsafe extern "C" fn(v: *mut c_void),
    /// `MarkTileDirtyByTile`, and the same when reservations are shown.
    pub mark_dirty: unsafe extern "C" fn(tile: u32),
    pub mark_reservation_dirty: unsafe extern "C" fn(tile: u32),
    /// `CheckIfTrainNeedsService` and processing service, depot or conditional orders.
    pub service_and_orders: unsafe extern "C" fn(v: *mut c_void),
    /// `VehicleOrderSaver`: create (saving the order), switch to the next order, restore, destroy (restoring).
    pub orders_save: unsafe extern "C" fn(v: *mut c_void) -> *mut c_void,
    pub orders_switch: unsafe extern "C" fn(saver: *mut c_void, skip_first: bool) -> bool,
    pub orders_restore: unsafe extern "C" fn(saver: *mut c_void),
    pub orders_free: unsafe extern "C" fn(saver: *mut c_void),
    /// The look ahead at the start: 0 none, 1 switch to the next order (leaving a station), 2 skip the current
    /// order (loading, or at the destination of the current order).
    pub destination_step: unsafe extern "C" fn(v: *mut c_void) -> u8,
    /// `DoTrainPathfind`: the best track; `path_found`, `dest` and `final_dest` (null when not wanted) are set.
    pub pathfind: unsafe extern "C" fn(
        v: *mut c_void,
        tile: u32,
        enterdir: u8,
        tracks: u8,
        path_found: *mut bool,
        reserve: bool,
        dest: *mut PbsTileInfo,
        final_dest: *mut u32,
    ) -> u8,
    /// `HandlePathfindingResult`.
    pub pathfinding_result: unsafe extern "C" fn(v: *mut c_void, path_found: bool),
    /// `TryReserveSafeTrack`.
    pub reserve_safe_track: unsafe extern "C" fn(v: *mut c_void, tile: u32, trackdir: u8, override_railtype: bool) -> bool,
    /// The rail trackdirs of a tile (`GetTileTrackStatus(tile, TransportType::Rail).trackdirs`).
    pub rail_trackdirs: unsafe extern "C" fn(tile: u32) -> u16,
    /// The destination of a 'go to nearest depot' order becomes the depot found at `final_dest`.
    pub nearest_depot: unsafe extern "C" fn(v: *mut c_void, final_dest: u32),
    /// Clear the stuck flag (resetting the wait counter when `reset_wait`), with the redraw.
    pub clear_stuck: unsafe extern "C" fn(v: *mut c_void, reset_wait: bool),
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// The order saver, restoring the order when it goes out of scope (`~VehicleOrderSaver`).
struct OrderSaver<'a> {
    h: &'a ChooseHost,
    saver: *mut c_void,
}

impl OrderSaver<'_> {
    fn switch(&self, skip_first: bool) -> bool {
        unsafe { (self.h.orders_switch)(self.saver, skip_first) }
    }
}

impl Drop for OrderSaver<'_> {
    fn drop(&mut self) {
        unsafe { (self.h.orders_free)(self.saver) };
    }
}

/// `TryReserveRailTrack` of the moving front, for its own track.
fn reserve_front(h: &ChooseHost, t: &ChooseTrain) {
    let mut mf = MovingFront::default();
    cb!(h.moving_front(t.v, &mut mf));
    try_reserve_rail_track(mf.tile, mf.trackdir & 7, true);
}

/// `Rail90DegTurnDisallowed` between the rail types of two tiles.
fn turn_90deg_disallowed(t: &ChooseTrain, h: &ChooseHost, a: TileIndex, b: TileIndex) -> bool {
    let m = map();
    follower(t.owner, t.compatible_railtypes).turn_90deg_disallowed(m.tile_rail_type(a), m.tile_rail_type(b), h.forbid_90deg)
}

/// `ChooseTrainTrack`: the track to take on `tile`, entered from `enterdir`, with the usable `tracks`;
/// `got_reservation` tells whether a path was reserved.
#[allow(clippy::too_many_arguments)]
pub fn choose_track(
    t: &ChooseTrain,
    h: &ChooseHost,
    tile: TileIndex,
    enterdir: u8,
    tracks: u8,
    force_res: bool,
    got_reservation: &mut bool,
    mark_stuck: bool,
) -> u8 {
    let v = t.v;
    let mut tracks = tracks;
    let mut best_track = INVALID_TRACK;
    let mut do_track_reservation = h.reserve_paths || force_res;
    let mut changed_signal = false;
    let mut final_dest = INVALID_TILE;
    let m = map();

    *got_reservation = false;

    // Don't use tracks here as the setting to forbid 90 deg turns might have been switched between reservation
    // and now. Do we have a suitable reserved track?
    let res_tracks = m.reserved_trackbits(tile) & diagdir_reaches_tracks(enterdir);
    if res_tracks != 0 {
        return first_track(res_tracks);
    }

    // Quick return in case only one possible track is available.
    if tracks.count_ones() == 1 {
        let track = first_track(tracks);
        // Only check for signals here, as a junction tile can't have signals.
        let td = TRACK_ENTERDIR_TO_TRACKDIR[track as usize][enterdir as usize];
        if has_pbs_signal_on_trackdir(map(), tile, td) {
            do_track_reservation = true;
            changed_signal = true;
            set_signal_state(tile, td, true);
        } else if !do_track_reservation {
            return track;
        }
        best_track = track;
    }
    let signal_td = if best_track != INVALID_TRACK { TRACK_ENTERDIR_TO_TRACKDIR[best_track as usize][enterdir as usize] } else { INVALID_TRACKDIR };

    let mut res_dest = PbsTileInfo { tile, trackdir: INVALID_TRACKDIR, okay: false };
    let mut dest_enterdir = enterdir;
    if do_track_reservation {
        let origin = cb!(h.follow_reservation(v, std::ptr::null_mut()));
        let res = extend_train_reservation(t.owner, t.compatible_railtypes, t.all_compatible_railtypes, origin, h.forbid_90deg);
        if res.choice {
            tracks = res.new_tracks;
            dest_enterdir = res.enterdir;
        }
        res_dest = res.info;
        if res_dest.tile == INVALID_TILE {
            // Reservation failed?
            if mark_stuck {
                cb!(h.mark_stuck(v));
            }
            if changed_signal {
                set_signal_state(tile, signal_td, false);
            }
            return first_track(tracks);
        }
        if res_dest.okay {
            // Got a valid reservation that ends at a safe target, quick exit.
            *got_reservation = true;
            if changed_signal {
                cb!(h.mark_dirty(tile));
            }
            reserve_front(h, t);
            return best_track;
        }

        // Check if the train needs service here, so it has a chance to always find a depot; and process a
        // service order so the path goes to the next one if the service isn't needed.
        cb!(h.service_and_orders(v));
    }

    // Save the current train order; it is restored when leaving this function.
    let orders = OrderSaver { h, saver: cb!(h.orders_save(v)) };

    // If the current tile is the destination of the current order and a reservation was requested, advance to
    // the next order. Not on a depot order, as depots are always safe end points for a path.
    match cb!(h.destination_step(v)) {
        1 => {
            orders.switch(false);
        }
        2 => {
            orders.switch(true);
        }
        _ => {}
    }

    if res_dest.tile != INVALID_TILE && !res_dest.okay {
        // Pathfinders are able to tell that route was only 'guessed'.
        let mut path_found = true;
        let new_tile = res_dest.tile;
        let next_track = cb!(h.pathfind(v, new_tile, dest_enterdir, tracks, &mut path_found, do_track_reservation, &mut res_dest, &mut final_dest));
        if new_tile == tile {
            best_track = next_track;
        }
        cb!(h.pathfinding_result(v, path_found));
    }

    // No track reservation requested -> finished.
    if !do_track_reservation {
        return best_track;
    }

    // A path was found, but could not be reserved.
    if res_dest.tile != INVALID_TILE && !res_dest.okay {
        if mark_stuck {
            cb!(h.mark_stuck(v));
        }
        cb!(h.free_reservation(v));
        return best_track;
    }

    // No possible reservation target found, we are probably lost.
    if res_dest.tile == INVALID_TILE {
        // Try to find any safe destination.
        let origin = cb!(h.follow_reservation(v, std::ptr::null_mut()));
        if cb!(h.reserve_safe_track(v, origin.tile, origin.trackdir, false)) {
            let res = map().reserved_trackbits(tile) & diagdir_reaches_tracks(enterdir);
            best_track = first_track(res);
            reserve_front(h, t);
            *got_reservation = true;
            if changed_signal {
                cb!(h.mark_dirty(tile));
            }
        } else {
            cb!(h.free_reservation(v));
            if mark_stuck {
                cb!(h.mark_stuck(v));
            }
        }
        return best_track;
    }

    *got_reservation = true;

    // Reservation target found and free, check if it is safe.
    while !is_safe_waiting_position(t.owner, t.all_compatible_railtypes, res_dest.tile, res_dest.trackdir, true, h.forbid_90deg) {
        // Extend reservation until we have found a safe position.
        let exitdir = trackdir_to_exitdir(res_dest.trackdir);
        let next_tile = map().tile_add_diagdir(res_dest.tile, exitdir as usize);
        let mut reachable = trackdir_bits_to_track_bits(cb!(h.rail_trackdirs(next_tile))) & diagdir_reaches_tracks(exitdir);
        if turn_90deg_disallowed(t, h, res_dest.tile, next_tile) {
            reachable &= !TRACK_CROSSES_TRACKS[(res_dest.trackdir & 7) as usize];
        }

        // Get next order with destination.
        if orders.switch(true) {
            let mut cur_dest = PbsTileInfo { tile: INVALID_TILE, trackdir: INVALID_TRACKDIR, okay: false };
            let mut path_found = false;
            cb!(h.pathfind(v, next_tile, exitdir, reachable, &mut path_found, true, &mut cur_dest, std::ptr::null_mut()));
            if cur_dest.tile != INVALID_TILE {
                res_dest = cur_dest;
                if res_dest.okay {
                    continue;
                }
                // Path found, but could not be reserved.
                cb!(h.free_reservation(v));
                if mark_stuck {
                    cb!(h.mark_stuck(v));
                }
                *got_reservation = false;
                changed_signal = false;
                break;
            }
        }
        // No order or no safe position found, try any position.
        if !cb!(h.reserve_safe_track(v, res_dest.tile, res_dest.trackdir, true)) {
            cb!(h.free_reservation(v));
            if mark_stuck {
                cb!(h.mark_stuck(v));
            }
            *got_reservation = false;
            changed_signal = false;
        }
        break;
    }

    reserve_front(h, t);

    if changed_signal {
        cb!(h.mark_dirty(tile));
    }

    cb!(h.orders_restore(orders.saver));
    cb!(h.nearest_depot(v, final_dest));
    best_track
}

/// `TryPathReserve`: reserve a path to a safe position; false when none could be reserved.
pub fn try_path_reserve(t: &ChooseTrain, h: &ChooseHost, mark_as_stuck: bool, first_tile_okay: bool) -> bool {
    let v = t.v;
    let mut mf = MovingFront::default();
    cb!(h.moving_front(v, &mut mf));

    // Depots are handled specially as the track follower won't look at the depot tile itself but starts from the
    // next tile. Inside the depot, a depot reservation can never be ours.
    if mf.in_depot {
        let m = map();
        if m.base(mf.tile).m5 & 0x10 != 0 {
            if mark_as_stuck {
                cb!(h.mark_stuck(v));
            }
            return false;
        }
        // Depot not reserved, but the next tile might be.
        let dir = m.rail_depot_direction(mf.tile);
        let next_tile = m.tile_add_diagdir(mf.tile, dir as usize);
        if has_reserved_tracks(m, next_tile, diagdir_reaches_tracks(dir)) {
            return false;
        }
    }

    let mut other_train = false;
    let origin = cb!(h.follow_reservation(v, &mut other_train));
    // The path we are driving on is already blocked by some other train: further reservations would probably
    // make matters worse.
    if other_train {
        if mark_as_stuck {
            cb!(h.mark_stuck(v));
        }
        return false;
    }
    // If we have a reserved path and the path ends at a safe tile, we are finished already.
    if origin.okay && (mf.tile != origin.tile || first_tile_okay) {
        // Can't be stuck then.
        cb!(h.clear_stuck(v, false));
        return true;
    }

    // If we are in a depot, tentatively reserve the depot.
    let set_depot_reservation = |b: bool| {
        // SAFETY: game loop thread only.
        let m = unsafe { super::map_mut() };
        let m5 = &mut m.base_mut(mf.tile).m5;
        *m5 = (*m5 & !0x10) | ((b as u8) << 4);
    };
    if mf.in_depot {
        set_depot_reservation(true);
        cb!(h.mark_reservation_dirty(mf.tile));
    }

    let exitdir = trackdir_to_exitdir(origin.trackdir);
    let new_tile = map().tile_add_diagdir(origin.tile, exitdir as usize);
    let mut reachable = trackdir_bits_to_track_bits(cb!(h.rail_trackdirs(new_tile)) & EXITDIR_REACHES_TRACKDIRS[exitdir as usize]);
    if turn_90deg_disallowed(t, h, origin.tile, new_tile) {
        reachable &= !TRACK_CROSSES_TRACKS[(origin.trackdir & 7) as usize];
    }

    let mut res_made = false;
    choose_track(t, h, new_tile, exitdir, reachable, true, &mut res_made, mark_as_stuck);

    if !res_made {
        // Free the depot reservation as well.
        if mf.in_depot {
            set_depot_reservation(false);
        }
        return false;
    }

    cb!(h.clear_stuck(v, true));
    true
}

/// The C ABI of the track choice.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn rttd_train_choose_track(
        t: *const ChooseTrain,
        h: *const ChooseHost,
        tile: u32,
        enterdir: u8,
        tracks: u8,
        force_res: bool,
        got_reservation: *mut bool,
        mark_stuck: bool,
    ) -> u8 {
        let mut got = false;
        let track = unsafe { choose_track(&*t, &*h, tile, enterdir, tracks, force_res, &mut got, mark_stuck) };
        if !got_reservation.is_null() {
            unsafe { *got_reservation = got };
        }
        track
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_train_try_path_reserve(t: *const ChooseTrain, h: *const ChooseHost, mark_as_stuck: bool, first_tile_okay: bool) -> bool {
        unsafe { try_path_reserve(&*t, &*h, mark_as_stuck, first_tile_okay) }
    }
}
