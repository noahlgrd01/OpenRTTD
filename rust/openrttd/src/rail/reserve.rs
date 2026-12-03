/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the path reservation of trains in `src/train_cmd.cpp`: `ClearPathReservation`,
//! `FreeTrainTrackReservation` and `ExtendTrainReservation`. Following the current reservation of a train, the
//! vehicles in tunnels and on bridges, and the state of the train come from C++.

use super::pbs::{
    PbsTileInfo, follower, has_pbs_signal_on_trackdir, has_reserved_tracks, is_safe_waiting_position, is_waiting_position_free,
    set_rail_station_platform_reservation, set_signal_state, try_reserve_rail_track, unreserve_rail_track,
};
use super::signal::{add_side_to_signal_buffer, update_signals_in_buffer};
use super::{host, map, map_mut, mark_tile_dirty, rail_types};
use crate::map::TileIndex;
use crate::map::tile::TileType;
use crate::pathfinder::rail::{FollowError, is_pbs_signal, reverse_trackdir, tracks_overlap};
use crate::pathfinder::track::{
    EXITDIR_REACHES_TRACKDIRS, crosses_trackdirs, reverse_diagdir, track_bits_to_trackdir_bits, trackdir_bits_to_track_bits, trackdir_to_exitdir,
};
use std::ffi::c_void;

/// `INVALID_TILE`.
const INVALID_TILE: TileIndex = 0xFFFF_FFFF;
/// `INVALID_TRACKDIR`.
const INVALID_TRACKDIR: u8 = 0xFF;
/// `INVALID_STATION`.
const INVALID_STATION: u16 = 0xFFFF;

/// The C++ parts of the train path reservation, set once at start-up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ReserveHost {
    /// `TunnelBridgeIsFree(tile, end, v).Succeeded()`: no vehicle but `v` in the tunnel or on the bridge.
    pub tunnel_bridge_is_free: unsafe extern "C" fn(tile: u32, end: u32, v: *const c_void) -> bool,
}

static mut HOST: Option<ReserveHost> = None;

fn reserve_host() -> &'static ReserveHost {
    // SAFETY: written once at start-up, before the game runs.
    unsafe { (*(&raw const HOST)).as_ref().expect("train reservation host not initialised") }
}

/// The first trackdir of a set, or `INVALID_TRACKDIR`.
fn first_trackdir(bits: u16) -> u8 {
    if bits == 0 { INVALID_TRACKDIR } else { bits.trailing_zeros() as u8 }
}

/// `SetTunnelBridgeReservation` of a rail tunnel or bridge head.
fn set_tunnel_bridge_reservation(tile: TileIndex, b: bool) {
    // SAFETY: game loop thread only.
    let m = unsafe { map_mut() };
    let m5 = &mut m.base_mut(tile).m5;
    *m5 = (*m5 & !0x10) | (b as u8) << 4;
}

/// `ClearPathReservation`: free the reservation of a train on a tile it leaves; `v` is only passed back to C++.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn clear_path_reservation(v: *const c_void, tile: TileIndex, track_dir: u8) {
    let m = map();
    let dir = trackdir_to_exitdir(track_dir);

    if m.is_tile_type(tile, TileType::TunnelBridge) {
        // Are we just leaving a tunnel/bridge?
        if m.tunnel_bridge_direction(tile) == reverse_diagdir(dir) {
            let end = if m.is_tunnel(tile) { m.other_tunnel_end(tile) } else { m.other_bridge_end(tile) };
            // Free the reservation only if no other train is on the tiles.
            if unsafe { (reserve_host().tunnel_bridge_is_free)(tile, end, v) } {
                set_tunnel_bridge_reservation(tile, false);
                set_tunnel_bridge_reservation(end, false);

                let show = host().show_track_reservation;
                if !show.is_null() && unsafe { *show } {
                    if m.is_bridge_tile(tile) {
                        if let Some(f) = host().mark_bridge_dirty {
                            unsafe { f(tile) };
                        }
                    } else {
                        mark_tile_dirty(tile);
                        mark_tile_dirty(end);
                    }
                }
            }
        }
    } else if m.is_rail_station_tile(tile) {
        let new_tile = m.tile_add_diagdir(tile, dir as usize);
        // If the new tile is not a further tile of the same station, clear the reservation of the whole platform.
        if !m.is_compatible_train_station_tile(new_tile, tile, &rail_types().compatible) {
            set_rail_station_platform_reservation(tile, reverse_diagdir(dir), false);
        }
    } else {
        // Any other tile.
        unreserve_rail_track(tile, track_dir & 7);
    }
}

/// The part of the state of a train needed to free its reservation.
#[repr(C)]
pub struct FreeReservationTrain {
    pub v: *const c_void,
    pub owner: u8,
    /// `GetAllCompatibleRailTypes(railtypes)`.
    pub railtypes: u64,
    /// The tile and trackdir of the moving front.
    pub tile: u32,
    pub trackdir: u8,
    /// The moving front is in a depot while some other part is not, or on another tile.
    pub entering_depot: bool,
}

/// `FreeTrainTrackReservation`: free the reserved path in front of a train.
pub fn free_train_track_reservation(t: &FreeReservationTrain) {
    let m = map();
    let mut tile = t.tile;
    let mut td = t.trackdir;
    let is_station = m.is_rail_station_tile(tile);
    let mut free_tile = !(is_station || m.is_tile_type(tile, TileType::TunnelBridge));
    let station_id = if is_station { m.station_index(tile) } else { INVALID_STATION };

    // Can't be holding a reservation if we enter a depot.
    if m.is_rail_depot_tile(tile) && trackdir_to_exitdir(td) != m.rail_depot_direction(tile) {
        return;
    }
    if t.entering_depot {
        return;
    }
    // Don't free reservation if it's not ours.
    if tracks_overlap(m.reserved_trackbits(tile) | 1 << (td & 7)) {
        return;
    }

    let ft = follower(t.owner, t.railtypes);
    while let Ok(f) = ft.follow(map(), tile, td) {
        let m = map();
        tile = f.new_tile;
        let bits = f.new_td_bits & track_bits_to_trackdir_bits(m.reserved_trackbits(tile));
        td = first_trackdir(bits);
        debug_assert!(bits & bits.wrapping_sub(1) == 0);

        if td == INVALID_TRACKDIR {
            break;
        }

        if m.is_tile_type(tile, TileType::Railway) {
            if m.has_signal_on_trackdir(tile, td) && !is_pbs_signal(m.signal_type(tile, td & 7)) {
                // Conventional signal along trackdir: remove reservation and stop.
                unreserve_rail_track(tile, td & 7);
                break;
            }
            if has_pbs_signal_on_trackdir(m, tile, td) {
                if !m.signal_green(tile, td) {
                    // Red PBS signal? Can't be our reservation, would be green then.
                    break;
                }
                // Turn the signal back to red.
                set_signal_state(tile, td, false);
                mark_tile_dirty(tile);
            } else if has_pbs_signal_on_trackdir(m, tile, reverse_trackdir(td)) {
                // Reservation passes an opposing path signal. Mark signal for update to re-establish the proper
                // default state.
                add_side_to_signal_buffer(tile, trackdir_to_exitdir(reverse_trackdir(td)), t.owner);
            } else if m.has_signal_on_trackdir(tile, reverse_trackdir(td)) && m.is_oneway_signal(tile, td & 7) {
                break;
            }
        }

        // Don't free first station/bridge/tunnel if we are on it.
        if free_tile || (!(f.is_station && m.station_index(f.new_tile) == station_id) && !f.is_tunnel && !f.is_bridge) {
            clear_path_reservation(t.v, tile, td);
        }

        free_tile = true;
    }

    update_signals_in_buffer();
}

/// The result of [`extend_train_reservation`].
#[repr(C)]
pub struct ExtendResult {
    pub info: PbsTileInfo,
    /// The tracks and enter direction of the choice tile, when one was found.
    pub new_tracks: u8,
    pub enterdir: u8,
    pub choice: bool,
}

/// `ExtendTrainReservation`: extend the path of a train from the end of its reservation (`origin`) as far as
/// possible, stopping at a safe tile, another reservation or a track choice. The path follows `railtypes`
/// (`compatible_railtypes` of the train), safe waiting positions are checked with `safe_railtypes`
/// (`GetAllCompatibleRailTypes(railtypes)`).
pub fn extend_train_reservation(owner: u8, railtypes: u64, safe_railtypes: u64, origin: PbsTileInfo, forbid_90deg: bool) -> ExtendResult {
    let ft = follower(owner, railtypes);
    let mut signals_set_to_red = Vec::new();

    let mut tile = origin.tile;
    let mut cur_td = origin.trackdir;
    // The inputs and error of the last follow.
    let (mut old_tile, mut old_td);
    let mut err;
    loop {
        old_tile = tile;
        old_td = cur_td;
        let m = map();
        let mut f = match ft.follow(m, tile, cur_td) {
            Ok(f) => {
                err = None;
                f
            }
            Err(e) => {
                err = Some(e);
                break;
            }
        };

        if f.new_td_bits.count_ones() == 1 {
            // Possible signal tile.
            if m.has_oneway_signal_blocking_trackdir(f.new_tile, first_trackdir(f.new_td_bits)) {
                break;
            }
        }

        if ft.turn_90deg_disallowed(m.tile_rail_type(f.old_tile), m.tile_rail_type(f.new_tile), forbid_90deg) {
            f.new_td_bits &= !crosses_trackdirs(old_td);
            if f.new_td_bits == 0 {
                break;
            }
        }

        // Station, depot or waypoint are a possible target.
        let target_seen = f.is_station || m.is_rail_depot_tile(f.new_tile);
        if target_seen || f.new_td_bits.count_ones() > 1 {
            // Choice found or possible target encountered: let the pathfinder handle the remaining path.
            let reachable = EXITDIR_REACHES_TRACKDIRS[trackdir_to_exitdir(old_td) as usize];
            if has_reserved_tracks(m, f.new_tile, trackdir_bits_to_track_bits(reachable)) {
                break;
            }

            // If we did skip some tiles, backtrack to the first skipped tile so the pathfinder actually starts its
            // search at the first unreserved tile.
            let mut new_tile = f.new_tile;
            for _ in 0..f.tiles_skipped {
                new_tile = m.tile_add_diagdir(new_tile, reverse_diagdir(f.exitdir) as usize);
            }

            // Choice found, path valid but not okay. Save info about the choice tile as well.
            return ExtendResult {
                info: PbsTileInfo { tile: new_tile, trackdir: old_td, okay: false },
                new_tracks: trackdir_bits_to_track_bits(f.new_td_bits),
                enterdir: f.exitdir,
                choice: true,
            };
        }

        tile = f.new_tile;
        cur_td = first_trackdir(f.new_td_bits);

        let rev_td = reverse_trackdir(cur_td);
        if is_safe_waiting_position(owner, safe_railtypes, tile, cur_td, true, forbid_90deg) {
            let wp_free = is_waiting_position_free(owner, tile, cur_td, forbid_90deg);
            if !(wp_free && try_reserve_rail_track(tile, cur_td & 7, true)) {
                break;
            }
            // Green path signal opposing the path? Turn to red.
            let m = map();
            if has_pbs_signal_on_trackdir(m, tile, rev_td) && m.signal_green(tile, rev_td) {
                signals_set_to_red.push((tile, rev_td));
                set_signal_state(tile, rev_td, false);
                mark_tile_dirty(tile);
            }
            // Safe position is all good, path valid and okay.
            return ExtendResult { info: PbsTileInfo { tile, trackdir: cur_td, okay: true }, new_tracks: 0, enterdir: 0, choice: false };
        }

        if !try_reserve_rail_track(tile, cur_td & 7, true) {
            break;
        }

        // Green path signal opposing the path? Turn to red.
        let m = map();
        if has_pbs_signal_on_trackdir(m, tile, rev_td) && m.signal_green(tile, rev_td) {
            signals_set_to_red.push((tile, rev_td));
            set_signal_state(tile, rev_td, false);
            mark_tile_dirty(tile);
        }
    }

    if err == Some(FollowError::Other) {
        // End of line, path valid and okay.
        return ExtendResult { info: PbsTileInfo { tile: old_tile, trackdir: old_td, okay: true }, new_tracks: 0, enterdir: 0, choice: false };
    }

    // Sorry, can't reserve path, back out.
    let mut tile = origin.tile;
    let mut cur_td = origin.trackdir;
    let (stopped, stopped_td) = (old_tile, old_td);
    while tile != stopped || cur_td != stopped_td {
        let m = map();
        let Ok(mut f) = ft.follow(m, tile, cur_td) else { break };

        if ft.turn_90deg_disallowed(m.tile_rail_type(f.old_tile), m.tile_rail_type(f.new_tile), forbid_90deg) {
            f.new_td_bits &= !crosses_trackdirs(cur_td);
            debug_assert!(f.new_td_bits != 0);
        }
        debug_assert!(f.new_td_bits.count_ones() == 1);

        tile = f.new_tile;
        cur_td = first_trackdir(f.new_td_bits);

        unreserve_rail_track(tile, cur_td & 7);
    }

    // Re-instate green signals we turned to red.
    for (sig_tile, td) in signals_set_to_red {
        set_signal_state(sig_tile, td, true);
    }

    // Path invalid.
    ExtendResult { info: PbsTileInfo { tile: INVALID_TILE, trackdir: INVALID_TRACKDIR, okay: false }, new_tracks: 0, enterdir: 0, choice: false }
}

/// The C ABI of the train path reservation.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// Install the C++ callbacks of the train path reservation.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_train_reserve_init(h: ReserveHost) {
        unsafe { *(&raw mut HOST) = Some(h) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_train_clear_path_reservation(v: *const c_void, tile: u32, trackdir: u8) {
        clear_path_reservation(v, tile, trackdir);
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_train_free_reservation(t: *const FreeReservationTrain) {
        free_train_track_reservation(unsafe { &*t });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_train_extend_reservation(
        owner: u8,
        railtypes: u64,
        safe_railtypes: u64,
        tile: u32,
        trackdir: u8,
        forbid_90deg: bool,
    ) -> ExtendResult {
        extend_train_reservation(owner, railtypes, safe_railtypes, PbsTileInfo { tile, trackdir, okay: false }, forbid_90deg)
    }
}
