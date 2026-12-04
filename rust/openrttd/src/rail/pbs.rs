/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/pbs.cpp`: path reservations on the map (reserving and freeing tracks, platforms, crossings,
//! depots and tunnels/bridges), following a reservation to its end, and the safe and free waiting positions of
//! trains. Finding the train owning a reservation reads vehicle internals and stays C++.

use super::{host, map, map_mut, mark_tile_dirty, rail_types};
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use crate::pathfinder::rail::{RailFollower, is_pbs_signal, reverse_trackdir, signal_type, tracks_overlap};
use crate::pathfinder::track::{
    EXITDIR_REACHES_TRACKDIRS, crosses_trackdirs, diagdir_to_diag_track, reverse_diagdir, track_bits_to_trackdir_bits, trackdir_bits_to_track_bits,
};

/// `PBSTileInfo`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PbsTileInfo {
    pub tile: u32,
    pub trackdir: u8,
    pub okay: bool,
}

/// A rail follower for an owner and rail types (90 degree turns allowed, like `CFollowTrackRail`).
pub(crate) fn follower(owner: u8, railtypes: u64) -> RailFollower<'static> {
    let t = rail_types();
    RailFollower { owner, railtypes, allow_90deg: true, compatible: &t.compatible, flags_90deg: &t.flags_90deg }
}

/// `HasReservedTracks`.
pub(crate) fn has_reserved_tracks(m: &MapState, tile: TileIndex, tracks: u8) -> bool {
    m.reserved_trackbits(tile) & tracks != 0
}

/// `HasBlockSignalOnTrackdir`.
fn has_block_signal_on_trackdir(m: &MapState, tile: TileIndex, td: u8) -> bool {
    m.is_tile_type(tile, TileType::Railway) && m.has_signal_on_trackdir(tile, td) && !is_pbs_signal(m.signal_type(tile, td & 7))
}

/// `HasPbsSignalOnTrackdir`.
pub(crate) fn has_pbs_signal_on_trackdir(m: &MapState, tile: TileIndex, td: u8) -> bool {
    m.is_tile_type(tile, TileType::Railway) && m.has_signal_on_trackdir(tile, td) && is_pbs_signal(m.signal_type(tile, td & 7))
}

/// `DiagDirToDiagTrackdir`.
fn diagdir_to_diag_trackdir(d: u8) -> u8 {
    [0, 1, 8, 9][d as usize]
}

/// `FollowReservation`: the end of the reservation starting on `tile`/`trackdir`.
pub fn follow_reservation(owner: u8, railtypes: u64, mut tile: TileIndex, mut trackdir: u8, ignore_oneway: bool) -> PbsTileInfo {
    let m = map();
    let (mut start_tile, mut start_trackdir) = (tile, trackdir);
    let mut first_loop = true;

    /* Start track not reserved? This can happen if two trains are on the same tile. */
    if !has_reserved_tracks(m, tile, 1 << (trackdir & 7)) {
        return PbsTileInfo { tile, trackdir, okay: false };
    }

    /* Do not disallow 90 deg turns as the setting might have changed between reserving and now. */
    let ft = follower(owner, railtypes);
    while let Ok(f) = ft.follow(m, tile, trackdir) {
        let reserved = f.new_td_bits & track_bits_to_trackdir_bits(m.reserved_trackbits(f.new_tile));

        /* No reservation: path end found. */
        if reserved == 0 {
            if f.is_station {
                /* Check the skipped station tiles as well, maybe our reservation ends inside the station. */
                let back = reverse_diagdir(f.exitdir) as usize;
                let mut t = f.new_tile;
                for _ in 0..f.tiles_skipped {
                    t = m.tile_add_diagdir(t, back);
                    if m.has_station_reservation(t) {
                        tile = t;
                        trackdir = diagdir_to_diag_trackdir(f.exitdir);
                        break;
                    }
                }
            }
            break;
        }

        /* Can't have more than one reserved trackdir. */
        let new_trackdir = reserved.trailing_zeros() as u8;

        /* A one-way signal against us: the reservation can't be ours as it is not a safe position from our
         * direction and we can never pass the signal. */
        if !ignore_oneway && m.has_oneway_signal_blocking_trackdir(f.new_tile, new_trackdir) {
            break;
        }

        tile = f.new_tile;
        trackdir = new_trackdir;

        if first_loop {
            /* Update the start tile after we followed the track the first time: the start tile may be part of the
             * loop if the train starts on a junction. */
            start_tile = tile;
            start_trackdir = trackdir;
            first_loop = false;
        } else if tile == start_tile && trackdir == start_trackdir {
            /* Loop encountered. */
            break;
        }
        /* Depot tile: can't continue. */
        if m.is_rail_depot_tile(tile) {
            break;
        }
        /* Non-PBS signal: the reservation can't continue. */
        if has_block_signal_on_trackdir(m, tile, trackdir) {
            break;
        }
    }

    PbsTileInfo { tile, trackdir, okay: false }
}

/// `IsSafeWaitingPosition` for a train of `owner` running on `railtypes` (`GetAllCompatibleRailTypes`), with
/// `include_line_end`.
pub fn is_safe_waiting_position(owner: u8, railtypes: u64, tile: TileIndex, trackdir: u8, include_line_end: bool, forbid_90deg: bool) -> bool {
    let m = map();
    if m.is_rail_depot_tile(tile) {
        return true;
    }
    /* For non-PBS signals, stop on the signal tile. */
    if has_block_signal_on_trackdir(m, tile, trackdir) {
        return true;
    }

    /* Check the next tile. */
    let ft = follower(owner, railtypes);
    let Ok(f) = ft.follow(m, tile, trackdir) else {
        /* End of the track; the last tile of a terminus station is a safe position. The C++ version would go on
         * with the state of the failed follow otherwise, which no caller asks for. */
        debug_assert!(include_line_end);
        return include_line_end;
    };

    /* Check for reachable tracks. */
    let mut bits = f.new_td_bits & EXITDIR_REACHES_TRACKDIRS[f.exitdir as usize];
    if ft.turn_90deg_disallowed(m.tile_rail_type(f.old_tile), m.tile_rail_type(f.new_tile), forbid_90deg) {
        bits &= !crosses_trackdirs(trackdir);
    }
    if bits == 0 {
        return include_line_end;
    }

    if bits.count_ones() == 1 {
        let td = bits.trailing_zeros() as u8;
        /* A PBS signal on the next trackdir: safe position. */
        if has_pbs_signal_on_trackdir(m, f.new_tile, td) {
            return true;
        }
        /* A one-way PBS signal against us: safe if the end of the line is allowed. */
        if m.is_tile_type(f.new_tile, TileType::Railway)
            && m.has_signal_on_trackdir(f.new_tile, reverse_trackdir(td))
            && m.signal_type(f.new_tile, td & 7) == signal_type::PATH_ONE_WAY
        {
            return include_line_end;
        }
    }
    false
}

/// `IsWaitingPositionFree` for a train of `owner`.
pub fn is_waiting_position_free(owner: u8, tile: TileIndex, trackdir: u8, forbid_90deg: bool) -> bool {
    let m = map();
    let track = trackdir & 7;
    let reserved = m.reserved_trackbits(tile);

    /* Tile reserved? It can never be a free waiting position. */
    if reserved & (1 << track) != 0 || tracks_overlap(reserved | 1 << track) {
        return false;
    }

    /* Not reserved and a depot or a non-PBS signal: free. */
    if m.is_rail_depot_tile(tile) || has_block_signal_on_trackdir(m, tile, trackdir) {
        return true;
    }

    /* Check the next tile, it has to be free as well. Do not filter for compatible rail types. */
    let ft = follower(owner, 0);
    let Ok(f) = ft.follow(m, tile, trackdir) else { return true };

    /* Check for reachable tracks. */
    let mut bits = f.new_td_bits & EXITDIR_REACHES_TRACKDIRS[f.exitdir as usize];
    if ft.turn_90deg_disallowed(m.tile_rail_type(f.old_tile), m.tile_rail_type(f.new_tile), forbid_90deg) {
        bits &= !crosses_trackdirs(trackdir);
    }

    !has_reserved_tracks(m, f.new_tile, trackdir_bits_to_track_bits(bits))
}

/// `SetTrackReservation` of a plain rail tile: the first track, and whether the parallel one is reserved too.
pub(crate) fn set_track_reservation(m: &mut MapState, tile: TileIndex, bits: u8) {
    debug_assert!(!tracks_overlap(bits));
    let b = m.base_mut(tile);
    let first = if bits == 0 { 0 } else { bits.trailing_zeros() as u16 + 1 };
    let rest = bits & bits.wrapping_sub(1);
    b.m2 = (b.m2 & !(0xF << 8)) | first << 8 | ((rest != 0) as u16) << 11;
}

/// Mark a tile whose reservation changed, when reservations are shown.
pub(crate) fn mark_reservation_dirty(m: &MapState, tile: TileIndex) {
    let show = host().show_track_reservation;
    if !show.is_null() && unsafe { *show } {
        if m.is_bridge_tile(tile) {
            if let Some(f) = host().mark_bridge_dirty {
                unsafe { f(tile) };
            }
        } else {
            mark_tile_dirty(tile);
        }
    }
}

fn update_level_crossing(tile: TileIndex, sound: bool) {
    if let Some(f) = host().update_level_crossing {
        unsafe { f(tile, sound) };
    }
}

/// `TryReserveRailTrack`: reserve a track of a tile; false when it is (partly) reserved already.
pub fn try_reserve_rail_track(tile: TileIndex, track: u8, trigger_stations: bool) -> bool {
    // SAFETY: game loop thread only.
    let m = unsafe { map_mut() };
    mark_reservation_dirty(m, tile);

    match TileType::from_bits(m.tile_type(tile)) {
        Some(TileType::Railway) => {
            if m.is_plain_rail_tile(tile) {
                /* TryReserveTrack */
                let mut res = m.reserved_trackbits(tile);
                if res & (1 << track) != 0 {
                    return false; // already reserved
                }
                res |= 1 << track;
                if tracks_overlap(res) {
                    return false; // crossing reservation present
                }
                set_track_reservation(m, tile, res);
                return true;
            }
            if m.is_rail_depot_tile(tile) && m.base(tile).m5 & 0x10 == 0 {
                m.base_mut(tile).m5 |= 0x10;
                mark_tile_dirty(tile); // some GRFs change their appearance when the tile is reserved
                return true;
            }
        }
        Some(TileType::Road) => {
            if m.is_level_crossing_tile(tile) && m.base(tile).m5 & 0x10 == 0 {
                m.base_mut(tile).m5 |= 0x10;
                update_level_crossing(tile, false);
                return true;
            }
        }
        Some(TileType::Station) => {
            if m.has_station_rail(tile) && !m.has_station_reservation(tile) {
                m.ext_mut(tile).m6 |= 0x04;
                if trigger_stations {
                    super::trigger_station(tile);
                }
                mark_tile_dirty(tile); // some GRFs need a redraw after reserving the track
                return true;
            }
        }
        Some(TileType::TunnelBridge) if m.tunnel_bridge_transport_type(tile) == 0 && m.base(tile).m5 & 0x10 == 0 => {
            m.base_mut(tile).m5 |= 0x10;
            return true;
        }
        _ => {}
    }
    false
}

/// `UnreserveRailTrack`.
pub fn unreserve_rail_track(tile: TileIndex, track: u8) {
    // SAFETY: game loop thread only.
    let m = unsafe { map_mut() };
    mark_reservation_dirty(m, tile);

    match TileType::from_bits(m.tile_type(tile)) {
        Some(TileType::Railway) => {
            if m.is_rail_depot_tile(tile) {
                m.base_mut(tile).m5 &= !0x10;
                mark_tile_dirty(tile);
            } else if m.is_plain_rail_tile(tile) {
                /* UnreserveTrack */
                let res = m.reserved_trackbits(tile) & !(1 << track);
                set_track_reservation(m, tile, res);
            }
        }
        Some(TileType::Road) => {
            if m.is_level_crossing_tile(tile) {
                m.base_mut(tile).m5 &= !0x10;
                update_level_crossing(tile, true);
            }
        }
        Some(TileType::Station) => {
            if m.has_station_rail(tile) {
                m.ext_mut(tile).m6 &= !0x04;
                mark_tile_dirty(tile);
            }
        }
        Some(TileType::TunnelBridge) if m.tunnel_bridge_transport_type(tile) == 0 => {
            m.base_mut(tile).m5 &= !0x10;
        }
        _ => {}
    }
}

/// `SetRailStationPlatformReservation`: set or clear the reservation of a whole platform from `start` in `dir`.
pub fn set_rail_station_platform_reservation(start: TileIndex, dir: u8, b: bool) {
    // SAFETY: game loop thread only.
    let m = unsafe { map_mut() };
    debug_assert!(m.is_rail_station_tile(start) && m.rail_station_track(start) == diagdir_to_diag_track(dir));
    let compatible = &rail_types().compatible;
    let mut tile = start;
    loop {
        let m6 = &mut m.ext_mut(tile).m6;
        if b {
            *m6 |= 0x04;
        } else {
            *m6 &= !0x04;
        }
        mark_tile_dirty(tile);
        tile = m.tile_add_diagdir(tile, dir as usize);
        if !m.is_compatible_train_station_tile(tile, start, compatible) {
            break;
        }
    }
}

/// `SetSignalStateByTrackdir`: set a signal green or red.
pub fn set_signal_state(tile: TileIndex, trackdir: u8, green: bool) {
    const SIGNAL_ALONG_TRACKDIR: [u8; 14] = [0x8, 0x8, 0x8, 0x2, 0x4, 0x1, 0, 0, 0x4, 0x4, 0x4, 0x1, 0x8, 0x2];
    // SAFETY: game loop thread only.
    let m4 = unsafe { &mut map_mut().base_mut(tile).m4 };
    let bit = SIGNAL_ALONG_TRACKDIR[trackdir as usize] << 4;
    if green {
        *m4 |= bit;
    } else {
        *m4 &= !bit;
    }
}

/// `SetRailStationReservation`.
pub fn set_station_reservation(tile: TileIndex, b: bool) {
    // SAFETY: game loop thread only.
    let m6 = unsafe { &mut map_mut().ext_mut(tile).m6 };
    if b {
        *m6 |= 0x04;
    } else {
        *m6 &= !0x04;
    }
}

/// `CYapfReserveTrack::ReserveRailStationPlatform`: reserve a whole platform from `tile` in `dir`, up to the
/// tile the reservation originates from. `tile` ends past the platform, or on the tile that was reserved already.
pub fn reserve_station_platform(tile: &mut TileIndex, dir: u8, origin: TileIndex) -> bool {
    let m = map();
    let start = *tile;
    let compatible = &rail_types().compatible;
    loop {
        if m.has_station_reservation(*tile) {
            return false;
        }
        set_station_reservation(*tile, true);
        mark_tile_dirty(*tile);
        *tile = m.tile_add_diagdir(*tile, dir as usize);
        if !m.is_compatible_train_station_tile(*tile, start, compatible) || *tile == origin {
            break;
        }
    }
    super::trigger_station(start);
    true
}

pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_pbs_follow_reservation(owner: u8, railtypes: u64, tile: u32, trackdir: u8, ignore_oneway: bool) -> PbsTileInfo {
        follow_reservation(owner, railtypes, tile, trackdir, ignore_oneway)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_pbs_is_safe_waiting_position(
        owner: u8,
        railtypes: u64,
        tile: u32,
        trackdir: u8,
        include_line_end: bool,
        forbid_90deg: bool,
    ) -> bool {
        is_safe_waiting_position(owner, railtypes, tile, trackdir, include_line_end, forbid_90deg)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_pbs_is_waiting_position_free(owner: u8, tile: u32, trackdir: u8, forbid_90deg: bool) -> bool {
        is_waiting_position_free(owner, tile, trackdir, forbid_90deg)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_pbs_try_reserve_rail_track(tile: u32, track: u8, trigger_stations: bool) -> bool {
        try_reserve_rail_track(tile, track, trigger_stations)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_pbs_unreserve_rail_track(tile: u32, track: u8) {
        unreserve_rail_track(tile, track);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_pbs_set_platform_reservation(start: u32, dir: u8, b: bool) {
        set_rail_station_platform_reservation(start, dir, b);
    }
}
