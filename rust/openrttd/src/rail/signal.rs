/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/signal.cpp`: when tracks, signals or trains change, the signal blocks around are explored and
//! the states of the signals entering them updated. Places to update are buffered in a global set and processed
//! in batches; the exploration uses small sets with the exact order of the C++ version.

// `(*(&raw mut SETS))` is the required way to access a `static mut` without creating a reference to it.
#![allow(clippy::deref_addrof)]

use super::{TRACK_DEPOT, map, map_mut, mark_tile_dirty, trains_on_tile};
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use crate::pathfinder::rail::{is_pbs_signal, reverse_trackdir, signal_type, tracks_overlap};
use crate::pathfinder::track::{reverse_diagdir, track_bits_to_trackdir_bits, trackdir_bits_to_track_bits, trackdir_to_exitdir};

const SIG_TBU_SIZE: usize = 64;
const SIG_TBD_SIZE: usize = 256;
const SIG_GLOB_SIZE: usize = 128;
const SIG_GLOB_UPDATE: usize = 64;

/// An invalid `DiagDirection`.
const DIR_INVALID: u8 = 0xFF;
const OWNER_INVALID: u8 = 0xFF;

/// The tracks entered from each side (`TRACK_BIT_3WAY_*`).
const ENTERDIR_TO_TRACKBITS: [u8; 4] = [0x25, 0x2A, 0x19, 0x16];
/// The trackdirs entered from each side.
const ENTERDIR_TO_TRACKDIRBITS: [u16; 4] = [1 << 8 | 1 << 10 | 1 << 5, 1 << 9 | 1 << 11 | 1 << 13, 1 << 0 | 1 << 3 | 1 << 12, 1 << 1 | 1 << 2 | 1 << 4];
/// `SignalOnTrack`.
const SIGNAL_ON_TRACK: [u8; 6] = [0xC, 0xC, 0xC, 0x3, 0xC, 0x3];
/// `SignalAlongTrackdir`.
const SIGNAL_ALONG_TRACKDIR: [u8; 14] = [0x8, 0x8, 0x8, 0x2, 0x4, 0x1, 0, 0, 0x4, 0x4, 0x4, 0x1, 0x8, 0x2];

/// `SigSegState`.
pub mod seg_state {
    pub const FREE: u8 = 0;
    pub const FULL: u8 = 1;
    pub const PATH: u8 = 2;
}

/// `SigFlag` bits.
mod flag {
    pub const TRAIN: u16 = 1 << 0;
    pub const EXIT: u16 = 1 << 1;
    pub const MULTI_EXIT: u16 = 1 << 2;
    pub const GREEN: u16 = 1 << 3;
    pub const MULTI_GREEN: u16 = 1 << 4;
    pub const FULL: u16 = 1 << 5;
    pub const PBS: u16 = 1 << 6;
    pub const SPLIT: u16 = 1 << 7;
    pub const ENTER: u16 = 1 << 8;
    pub const MULTI_ENTER: u16 = 1 << 9;
}

/// `SmallSet`: a bounded set of (tile, direction); removing moves the last item into the hole, getting takes the last.
struct SmallSet<const N: usize> {
    data: Vec<(TileIndex, u8)>,
    overflowed: bool,
}

impl<const N: usize> SmallSet<N> {
    const fn new() -> Self {
        SmallSet { data: Vec::new(), overflowed: false }
    }

    fn reset(&mut self) {
        self.data.clear();
        self.overflowed = false;
    }

    fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    fn remove(&mut self, tile: TileIndex, dir: u8) -> bool {
        match self.data.iter().position(|&e| e == (tile, dir)) {
            Some(i) => {
                self.data.swap_remove(i);
                true
            }
            None => false,
        }
    }

    fn add(&mut self, tile: TileIndex, dir: u8) -> bool {
        if self.data.len() == N {
            self.overflowed = true;
            return false;
        }
        self.data.push((tile, dir));
        true
    }

    fn get(&mut self) -> Option<(TileIndex, u8)> {
        self.data.pop()
    }
}

struct Sets {
    /// Signals that will be updated.
    tbu: SmallSet<SIG_TBU_SIZE>,
    /// Open nodes in the current signal block.
    tbd: SmallSet<SIG_TBD_SIZE>,
    /// Places to be updated in the following runs.
    glob: SmallSet<SIG_GLOB_SIZE>,
    /// The owner whose track was put into `glob`.
    last_owner: u8,
}

static mut SETS: Sets = Sets { tbu: SmallSet::new(), tbd: SmallSet::new(), glob: SmallSet::new(), last_owner: OWNER_INVALID };

fn sets() -> &'static mut Sets {
    // SAFETY: game loop thread only, and no function keeps the reference across a call returning it again.
    unsafe { &mut *(&raw mut SETS) }
}

/// `HasVehicleOnTile(tile, IsTrainAndNotInDepot)`.
fn has_train_not_in_depot(tile: TileIndex) -> bool {
    trains_on_tile(tile).any(|(_, track)| track != TRACK_DEPOT)
}

/// `EnsureNoTrainOnTrackBits(tile, tracks).Failed()`.
fn has_train_on_trackbits(tile: TileIndex, tracks: u8) -> bool {
    trains_on_tile(tile).any(|(_, track)| track == tracks || tracks_overlap(track | tracks))
}

/// `HasSignalOnTrack`.
fn has_signal_on_track(m: &MapState, tile: TileIndex, track: u8) -> bool {
    m.rail_tile_type(tile) == 1 && (m.base(tile).m3 >> 4) & SIGNAL_ON_TRACK[track as usize] != 0
}

/// `IsPresignalEntry`.
fn is_presignal_entry(m: &MapState, tile: TileIndex, track: u8) -> bool {
    matches!(m.signal_type(tile, track), signal_type::ENTRY | signal_type::COMBO)
}

/// `IsPresignalExit`.
fn is_presignal_exit(m: &MapState, tile: TileIndex, track: u8) -> bool {
    matches!(m.signal_type(tile, track), signal_type::EXIT | signal_type::COMBO)
}

/// `GetOtherTunnelBridgeEnd`.
fn other_tunnel_bridge_end(m: &MapState, tile: TileIndex) -> TileIndex {
    if m.is_tunnel(tile) { m.other_tunnel_end(tile) } else { m.other_bridge_end(tile) }
}

/// `MaybeAddToTodoSet`: add (t1, d1) to the open nodes unless (t2, d2) is there (then it is removed instead);
/// false when the set is full.
fn maybe_add_to_todo_set(s: &mut Sets, t1: TileIndex, d1: u8, t2: TileIndex, d2: u8) -> bool {
    s.glob.remove(t1, d1); // it can be in Global but not in Todo
    s.glob.remove(t2, d2); // remove in all cases
    debug_assert!(!s.tbd.data.contains(&(t1, d1)));
    if s.tbd.remove(t2, d2) {
        return true;
    }
    s.tbd.add(t1, d1)
}

/// `ExploreSegment`: walk the open nodes of the block, collecting its signals and flags.
fn explore_segment(s: &mut Sets, owner: u8) -> u16 {
    let m = map();
    let mut flags: u16 = 0;

    while let Some((mut tile, mut enterdir)) = s.tbd.get() {
        let oldtile = tile; // tile we are leaving
        let mut exitdir = if enterdir == DIR_INVALID { DIR_INVALID } else { reverse_diagdir(enterdir) }; // expected new exit direction (for straight line)

        match TileType::from_bits(m.tile_type(tile)) {
            Some(TileType::Railway) => {
                if m.tile_owner(tile) != owner {
                    continue; // do not propagate signals on others' tiles
                }
                if m.is_rail_depot_tile(tile) {
                    let depot_dir = m.rail_depot_direction(tile);
                    if enterdir == DIR_INVALID {
                        /* From 'inside': a train just entered or left the depot. */
                        if flags & flag::TRAIN == 0 && has_train_not_in_depot(tile) {
                            flags |= flag::TRAIN;
                        }
                        exitdir = depot_dir;
                        tile = m.tile_add_diagdir(tile, exitdir as usize);
                        enterdir = reverse_diagdir(exitdir);
                    } else {
                        if enterdir == depot_dir && flags & flag::TRAIN == 0 && has_train_not_in_depot(tile) {
                            /* Entered a depot. */
                            flags |= flag::TRAIN;
                        }
                        continue;
                    }
                } else {
                    debug_assert!(enterdir < 4);
                    let mut tracks = m.track_bits(tile);
                    let tracks_masked = tracks & ENTERDIR_TO_TRACKBITS[enterdir as usize]; // only accessible trackbits

                    if tracks == 0x0C || tracks == 0x30 {
                        /* There is exactly one accessible track, no need to check. */
                        tracks = tracks_masked;
                        if flags & flag::TRAIN == 0 && has_train_on_trackbits(tile, tracks) {
                            flags |= flag::TRAIN;
                        }
                    } else {
                        if tracks_masked == 0 {
                            continue; // no accessible track
                        }
                        if flags & flag::TRAIN == 0 && has_train_not_in_depot(tile) {
                            flags |= flag::TRAIN;
                        }
                    }

                    /* Is this a track merge or split? */
                    if tracks.count_ones() > 1 {
                        flags |= flag::SPLIT;
                    }

                    if m.rail_tile_type(tile) == 1 {
                        /* There is exactly one track: not zero, because there is an exit from this tile. */
                        let track = tracks_masked.trailing_zeros() as u8;
                        if has_signal_on_track(m, tile, track) {
                            let sig = m.signal_type(tile, track);
                            let trackdir = (track_bits_to_trackdir_bits(tracks) & ENTERDIR_TO_TRACKDIRBITS[enterdir as usize]).trailing_zeros() as u8;
                            let reversedir = reverse_trackdir(trackdir);
                            /* Add (tile, reversetrackdir) to the 'to be updated' set when there is a signal in the
                             * opposite direction: it enters the block. */
                            if m.has_signal_on_trackdir(tile, reversedir) {
                                if is_pbs_signal(sig) {
                                    flags |= flag::PBS;
                                }
                                if flags & flag::ENTER != 0 {
                                    flags |= flag::MULTI_ENTER;
                                }
                                flags |= flag::ENTER;
                                if !s.tbu.add(tile, reversedir) {
                                    return flags | flag::FULL;
                                }
                            }
                            if m.has_signal_on_trackdir(tile, trackdir) && !m.is_oneway_signal(tile, track) {
                                flags |= flag::PBS;
                            }

                            /* A presignal exit in our direction, while we haven't found two green exits yet. */
                            if flags & flag::MULTI_GREEN == 0 && is_presignal_exit(m, tile, track) && m.has_signal_on_trackdir(tile, trackdir) {
                                if flags & flag::EXIT != 0 {
                                    flags |= flag::MULTI_EXIT;
                                }
                                flags |= flag::EXIT;
                                if m.signal_green(tile, trackdir) {
                                    if flags & flag::GREEN != 0 {
                                        flags |= flag::MULTI_GREEN;
                                    }
                                    flags |= flag::GREEN;
                                }
                            }
                            continue;
                        }
                    }

                    for dir in 0..4u8 {
                        /* Test all possible exit directions with an accessible track. */
                        if dir != enterdir && tracks & ENTERDIR_TO_TRACKBITS[dir as usize] != 0 {
                            let newtile = m.tile_add_diagdir(tile, dir as usize);
                            let newdir = reverse_diagdir(dir); // direction we are entering from
                            if !maybe_add_to_todo_set(s, newtile, newdir, tile, dir) {
                                return flags | flag::FULL;
                            }
                        }
                    }
                    continue;
                }
            }

            Some(TileType::Station) => {
                if !m.has_station_rail(tile) || m.tile_owner(tile) != owner {
                    continue;
                }
                if (enterdir & 1) != m.rail_station_track(tile) || m.is_station_tile_blocked(tile) {
                    continue; // different axis, or 'eye-candy' station tile
                }
                if flags & flag::TRAIN == 0 && has_train_not_in_depot(tile) {
                    flags |= flag::TRAIN;
                }
                tile = m.tile_add_diagdir(tile, exitdir as usize);
            }

            Some(TileType::Road) => {
                if !m.is_level_crossing_tile(tile) || m.tile_owner(tile) != owner {
                    continue;
                }
                if (enterdir & 1) == (m.base(tile).m5 & 1) {
                    continue; // different axis
                }
                if flags & flag::TRAIN == 0 && has_train_not_in_depot(tile) {
                    flags |= flag::TRAIN;
                }
                tile = m.tile_add_diagdir(tile, exitdir as usize);
            }

            Some(TileType::TunnelBridge) => {
                if m.tile_owner(tile) != owner || m.tunnel_bridge_transport_type(tile) != 0 {
                    continue;
                }
                let dir = m.tunnel_bridge_direction(tile);
                if enterdir == DIR_INVALID {
                    /* Incoming from the wormhole. */
                    if flags & flag::TRAIN == 0 && has_train_not_in_depot(tile) {
                        flags |= flag::TRAIN;
                    }
                    enterdir = dir;
                    exitdir = reverse_diagdir(dir);
                    tile = m.tile_add_diagdir(tile, exitdir as usize); // just skip to the next tile
                } else {
                    /* Not incoming from the wormhole. */
                    if reverse_diagdir(enterdir) != dir {
                        continue;
                    }
                    if flags & flag::TRAIN == 0 && has_train_not_in_depot(tile) {
                        flags |= flag::TRAIN;
                    }
                    tile = other_tunnel_bridge_end(m, tile); // just skip to the exit tile
                    enterdir = DIR_INVALID;
                    exitdir = DIR_INVALID;
                }
            }

            _ => continue,
        }

        if !maybe_add_to_todo_set(s, tile, enterdir, oldtile, exitdir) {
            return flags | flag::FULL;
        }
    }
    flags
}

/// `UpdateSignalsAroundSegment`: set the signals entering the explored block.
fn update_signals_around_segment(s: &mut Sets, flags: u16) {
    // SAFETY: the signal states are only changed here, on the game loop thread.
    let m = unsafe { map_mut() };
    while let Some((tile, trackdir)) = s.tbu.get() {
        debug_assert!(m.has_signal_on_trackdir(tile, trackdir));
        let track = trackdir & 7;
        let sig = m.signal_type(tile, track);
        let mut green = true;

        /* The state of reserved path signals is handled by the reserve/unreserve process. */
        if is_pbs_signal(sig) && m.reserved_trackbits(tile) & (1 << track) != 0 {
            continue;
        }

        if flags & flag::TRAIN != 0 {
            /* A train in the segment. */
            green = false;
        } else if is_pbs_signal(sig) && flags & (flag::SPLIT | flag::MULTI_ENTER) != 0 {
            /* Path signals are red when the segment has a junction or more than one way in. */
            green = false;
        } else if sig == signal_type::COMBO && m.has_signal_on_trackdir(tile, reverse_trackdir(trackdir)) {
            /* A bidirectional combo: its other direction does not count as an exit. At least one more exit, and
             * no green exit, or only one which is this one. */
            if flags & flag::MULTI_EXIT != 0
                && (flags & flag::GREEN == 0 || (flags & flag::MULTI_GREEN == 0 && m.signal_green(tile, reverse_trackdir(trackdir))))
            {
                green = false;
            }
        } else if is_presignal_entry(m, tile, track) && flags & flag::EXIT != 0 && flags & flag::GREEN == 0 {
            /* An entry with at least one exit and no green exit. */
            green = false;
        }

        /* Only when the state changes. */
        if green != m.signal_green(tile, trackdir) {
            if is_presignal_exit(m, tile, track) {
                /* For presignal exits, add the block to the global set (not checking if it's full: update all signals first). */
                let exitdir = trackdir_to_exitdir(reverse_trackdir(trackdir));
                s.glob.add(tile, exitdir);
            }
            let bit = SIGNAL_ALONG_TRACKDIR[trackdir as usize] << 4;
            let m4 = &mut m.base_mut(tile).m4;
            if green {
                *m4 |= bit;
            } else {
                *m4 &= !bit;
            }
            mark_tile_dirty(tile);
        }
    }
}

fn reset_sets(s: &mut Sets) {
    s.tbu.reset();
    s.tbd.reset();
    s.glob.reset();
}

/// `GetTileTrackStatus(tile, TransportType::Rail)` reaches a track from the side `dir`.
fn has_track_from(m: &MapState, tile: TileIndex, dir: u8) -> bool {
    trackdir_bits_to_track_bits(m.rail_trackdirs(tile)) & ENTERDIR_TO_TRACKBITS[dir as usize] != 0
}

/// `UpdateSignalsInBuffer(owner)`: process the global set; returns the `SigSegState` of the first block.
fn update_signals_in_buffer_for(owner: u8) -> u8 {
    let s = sets();
    let m = map();
    let mut first = true;
    let mut state = seg_state::FREE;

    while let Some((mut tile, mut dir)) = s.glob.get() {
        debug_assert!(s.tbu.is_empty() && s.tbd.is_empty());

        /* After updating a signal, the data stored are always railway tiles with signals; other situations
         * happen when building or removing tracks, signals, depots, tunnels and bridges. */
        match TileType::from_bits(m.tile_type(tile)) {
            Some(TileType::TunnelBridge) => {
                /* We can safely start from the wormhole centre. */
                s.tbd.add(tile, DIR_INVALID);
                s.tbd.add(other_tunnel_bridge_end(m, tile), DIR_INVALID);
            }
            Some(t) if t == TileType::Railway && m.is_rail_depot_tile(tile) => {
                /* Start from the depot inside. */
                s.tbd.add(tile, DIR_INVALID);
            }
            t => {
                let interesting = matches!(t, Some(TileType::Railway | TileType::Station | TileType::Road)) && has_track_from(m, tile, dir);
                if interesting {
                    /* Only add to the set when there is some 'interesting' track. */
                    s.tbd.add(tile, dir);
                    s.tbd.add(m.tile_add_diagdir(tile, dir as usize), reverse_diagdir(dir));
                } else {
                    /* Jump to the next tile. */
                    tile = m.tile_add_diagdir(tile, dir as usize);
                    dir = reverse_diagdir(dir);
                    if has_track_from(m, tile, dir) {
                        s.tbd.add(tile, dir);
                    } else {
                        /* Happens when removing a rail that wasn't connected at one or both sides. */
                        continue;
                    }
                }
            }
        }

        debug_assert!(!s.tbd.overflowed && !s.tbd.is_empty());

        let flags = explore_segment(s, owner);

        if first {
            first = false;
            if flags & flag::PBS != 0 {
                state = seg_state::PATH;
            } else if flags & flag::TRAIN != 0 || (flags & flag::EXIT != 0 && flags & flag::GREEN == 0) || flags & flag::FULL != 0 {
                state = seg_state::FULL;
            }
        }

        /* Do not do anything when some buffer was full. */
        if flags & flag::FULL != 0 {
            reset_sets(s);
            break;
        }

        update_signals_around_segment(s, flags);
    }
    state
}

/// `UpdateSignalsInBuffer()`: update the signals of the buffered places.
pub fn update_signals_in_buffer() {
    let s = sets();
    if !s.glob.is_empty() {
        let owner = s.last_owner;
        update_signals_in_buffer_for(owner);
        sets().last_owner = OWNER_INVALID;
    }
}

/// Add a place to the buffer, updating when it gets too full.
fn add_to_buffer(places: &[(TileIndex, u8)], owner: u8) {
    let s = sets();
    /* Do not allow signal updates for two companies in one run. */
    debug_assert!(s.glob.is_empty() || owner == s.last_owner);
    s.last_owner = owner;
    for &(t, d) in places {
        s.glob.add(t, d);
    }
    if s.glob.data.len() >= SIG_GLOB_UPDATE {
        /* Too many items, force an update. */
        update_signals_in_buffer_for(owner);
        sets().last_owner = OWNER_INVALID;
    }
}

/// `AddTrackToSignalBuffer`.
pub fn add_track_to_signal_buffer(tile: TileIndex, track: u8, owner: u8) {
    const SEARCH_DIR_1: [u8; 6] = [0, 1, 0, 1, 2, 1];
    const SEARCH_DIR_2: [u8; 6] = [2, 3, 3, 2, 3, 0];
    add_to_buffer(&[(tile, SEARCH_DIR_1[track as usize]), (tile, SEARCH_DIR_2[track as usize])], owner);
}

/// `AddSideToSignalBuffer`.
pub fn add_side_to_signal_buffer(tile: TileIndex, side: u8, owner: u8) {
    add_to_buffer(&[(tile, side)], owner);
}

/// `UpdateSignalsOnSegment`.
pub fn update_signals_on_segment(tile: TileIndex, side: u8, owner: u8) -> u8 {
    let s = sets();
    debug_assert!(s.glob.is_empty());
    s.glob.add(tile, side);
    update_signals_in_buffer_for(owner)
}

/// `SetSignalsOnBothDir`.
pub fn set_signals_on_both_dir(tile: TileIndex, track: u8, owner: u8) {
    debug_assert!(sets().glob.is_empty());
    add_track_to_signal_buffer(tile, track, owner);
    update_signals_in_buffer_for(owner);
}

const _: () = assert!(SIG_GLOB_UPDATE <= SIG_GLOB_SIZE);

pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_signal_update_in_buffer() {
        update_signals_in_buffer();
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_signal_add_track(tile: u32, track: u8, owner: u8) {
        add_track_to_signal_buffer(tile, track, owner);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_signal_add_side(tile: u32, side: u8, owner: u8) {
        add_side_to_signal_buffer(tile, side, owner);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_signal_update_on_segment(tile: u32, side: u8, owner: u8) -> u8 {
        update_signals_on_segment(tile, side, owner)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_signal_set_on_both_dir(tile: u32, track: u8, owner: u8) {
        set_signals_on_both_dir(tile, track, owner);
    }
}
