/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the train pathfinder (`src/pathfinder/yapf/yapf_rail.cpp`, `yapf_costrail.hpp`, `yapf_destrail.hpp`,
//! `yapf_node_rail.hpp`, `yapf_costcache.hpp`): nodes are track segments between choices, with signal, reservation,
//! station and speed costs; the costs of segments behind the look-ahead signals are kept in a global cache until
//! the track layout changes. Path reservations change the map through C++ callbacks, as do the safe waiting
//! position tests of `src/pbs.cpp`.

// `(*(&raw mut CACHE))` is the required way to access a `static mut` without creating a reference to it.
#![allow(clippy::deref_addrof)]

use super::rail::{FollowError, RailFollowed, RailFollower, is_pbs_signal, reverse_trackdir, signal_type, tracks_overlap};
use super::track::{EXITDIR_REACHES_TRACKDIRS, NEXT_TRACKDIR, TRACKDIR_TO_EXITDIR, crosses_trackdirs, reverse_diagdir, trackdir_bits_to_track_bits, trackdirs};
use super::yapf::{KeyHasher, Node, Search, Yapf};
use crate::map::tile::TileType;
use crate::map::{INVALID_TILE, MapState, TileIndex};
use std::collections::HashMap;
use std::ffi::c_void;
use std::hash::BuildHasherDefault;

const YAPF_TILE_LENGTH: i32 = 100;
const YAPF_TILE_CORNER_LENGTH: i32 = 71;
const MAX_SEGMENT_COST: i32 = 10000;
pub const INVALID_TRACKDIR: u8 = 0xFF;

/// `EndSegmentReason` bits.
mod esr {
    pub const DEAD_END: u16 = 1 << 0;
    pub const RAIL_TYPE: u16 = 1 << 1;
    pub const INFINITE_LOOP: u16 = 1 << 2;
    pub const SEGMENT_TOO_LONG: u16 = 1 << 3;
    pub const CHOICE_FOLLOWS: u16 = 1 << 4;
    pub const DEPOT: u16 = 1 << 5;
    pub const WAYPOINT: u16 = 1 << 6;
    pub const STATION: u16 = 1 << 7;
    pub const SAFE_TILE: u16 = 1 << 8;
    pub const PATH_TOO_LONG: u16 = 1 << 9;
    pub const FIRST_TWO_WAY_RED: u16 = 1 << 10;

    pub const POSSIBLE_TARGET: u16 = DEPOT | WAYPOINT | STATION | SAFE_TILE;
    pub const CACHED_MASK: u16 = DEAD_END | RAIL_TYPE | INFINITE_LOOP | SEGMENT_TOO_LONG | CHOICE_FOLLOWS | DEPOT | WAYPOINT | STATION | SAFE_TILE;
    pub const ABORT_PF_MASK: u16 = DEAD_END | PATH_TOO_LONG | INFINITE_LOOP | FIRST_TWO_WAY_RED;
}

/// `CYapfRailSegment`: the cost and end of a segment, starting at a tile and trackdir.
#[derive(Debug, Clone, Copy)]
struct Segment {
    last_tile: TileIndex,
    last_td: u8,
    /// -1 while unknown.
    cost: i32,
    last_signal_tile: TileIndex,
    last_signal_td: u8,
    end_reason: u16,
}

impl Segment {
    fn new() -> Self {
        Segment {
            last_tile: INVALID_TILE,
            last_td: INVALID_TRACKDIR,
            cost: -1,
            last_signal_tile: INVALID_TILE,
            last_signal_td: INVALID_TRACKDIR,
            end_reason: 0,
        }
    }
}

/// `CSegmentCostCacheT`: the global segment cache, flushed when the track layout changes.
struct SegmentCache {
    map: HashMap<u32, u32, BuildHasherDefault<KeyHasher>>,
    items: Vec<Segment>,
    last_rail_change_counter: i32,
}

static mut CACHE: Option<SegmentCache> = None;
/// `CSegmentCostCacheBase::s_rail_change_counter`.
static mut RAIL_CHANGE_COUNTER: i32 = 0;

/// `stGetGlobalCache`: the cache, flushed when the track layout changed since the last use.
fn global_cache() -> &'static mut SegmentCache {
    // SAFETY: the pathfinders run on the game loop thread only.
    unsafe {
        let c = (*(&raw mut CACHE)).get_or_insert_with(|| SegmentCache { map: HashMap::default(), items: Vec::new(), last_rail_change_counter: 0 });
        let counter = *(&raw const RAIL_CHANGE_COUNTER);
        if c.last_rail_change_counter != counter {
            c.last_rail_change_counter = counter;
            c.map.clear();
            c.items.clear();
        }
        c
    }
}

/// `YapfNotifyTrackLayoutChange`.
fn notify_track_layout_change() {
    // SAFETY: game loop thread only.
    unsafe { *(&raw mut RAIL_CHANGE_COUNTER) = (*(&raw const RAIL_CHANGE_COUNTER)).wrapping_add(1) };
}

/// Where the segment of a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SegRef {
    Global(u32),
    Local(u32),
}

/// The data of a rail node (`CYapfRailNode`).
#[derive(Debug, Clone, Copy)]
struct RailNode {
    tile: TileIndex,
    td: u8,
    seg: SegRef,
    num_signals_passed: u16,
    target_seen: bool,
    choice_seen: bool,
    last_signal_was_red: bool,
    last_red_signal_type: u8,
    last_signal_type: u8,
}

/// `CYapfNodeKeyTrackDir`.
fn node_key(tile: TileIndex, td: u8) -> u64 {
    (tile as u64) << 4 | td as u64
}

/// The C++ side of the train pathfinder; `ctx` is the `Train *`.
#[repr(C)]
pub struct RailPfHost {
    pub ctx: *mut c_void,
    /// `IsSafeWaitingPosition(v, tile, td, include_line_end, forbid_90deg)`.
    pub is_safe_waiting_position: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, td: u8, include_line_end: bool, forbid_90deg: bool) -> bool,
    /// `IsWaitingPositionFree(v, tile, td, forbid_90deg)`.
    pub is_waiting_position_free: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, td: u8, forbid_90deg: bool) -> bool,
    /// `HasBridgeFlatRamp(GetTileSlope(tile), axis)` of a bridge head.
    pub bridge_flat_ramp: unsafe extern "C" fn(tile: u32) -> bool,
    /// `ReserveRailStationPlatform(tile, dir)`: advances `tile` past the reserved tiles or to the reserved one.
    pub reserve_station_platform: unsafe extern "C" fn(tile: *mut u32, dir: u8, origin: u32) -> bool,
    /// `TryReserveRailTrack(tile, track)`.
    pub try_reserve_rail_track: unsafe extern "C" fn(tile: u32, track: u8) -> bool,
    /// Turn a green path signal against the path red.
    pub turn_signal_red: unsafe extern "C" fn(tile: u32, td: u8),
    /// Turn a signal turned red back to green.
    pub set_signal_green: unsafe extern "C" fn(tile: u32, td: u8),
    /// Path reservation triggers of a rail waypoint tile.
    pub trigger_waypoint: unsafe extern "C" fn(tile: u32),
    /// `SetRailStationReservation(tile, false)`.
    pub unreserve_station_tile: unsafe extern "C" fn(tile: u32),
    /// `UnreserveRailTrack(tile, track)`.
    pub unreserve_rail_track: unsafe extern "C" fn(tile: u32, track: u8),
}

/// The train, its destination, the settings and the rail and bridge tables.
#[repr(C)]
pub struct RailPfQuery {
    pub owner: u8,
    /// `!_settings_game.pf.forbid_90_deg`: the pathfinder variant allows 90 degree turns.
    pub allow_90deg: bool,
    /// `Train::compatible_railtypes`.
    pub veh_railtypes: u64,
    /// The rail types of the search (`GetCompatibleRailTypes`, with the override of the safe tile search).
    pub pf_railtypes: u64,
    /// The destination: 0 a tile, 1 a rail station or waypoint, 2 any depot.
    pub dest_kind: u8,
    pub dest_station: u16,
    pub dest_tile: u32,
    /// Going to a waypoint of more than one tile (the cache is disabled).
    pub complex_waypoint: bool,
    /// `min(GetDisplayMaxSpeed(), current_order.GetMaxSpeed())`.
    pub max_veh_speed: i32,
    /// `CeilDiv(gcache.cached_total_length, TILE_SIZE)`.
    pub length_tiles: i32,
    pub max_search_nodes: u32,
    pub firstred_twoway_eol: bool,
    pub firstred_penalty: u32,
    pub firstred_exit_penalty: u32,
    pub lastred_penalty: u32,
    pub lastred_exit_penalty: u32,
    pub station_penalty: u32,
    pub slope_penalty: u32,
    pub curve45_penalty: u32,
    pub curve90_penalty: u32,
    pub depot_reverse_penalty: u32,
    pub crossing_penalty: u32,
    pub look_ahead_max_signals: u32,
    pub look_ahead_signal_p0: i32,
    pub look_ahead_signal_p1: i32,
    pub look_ahead_signal_p2: i32,
    pub pbs_cross_penalty: u32,
    pub pbs_station_penalty: u32,
    pub pbs_signal_back_penalty: u32,
    pub doubleslip_penalty: u32,
    pub longer_platform_penalty: u32,
    pub longer_platform_per_tile_penalty: u32,
    pub shorter_platform_penalty: u32,
    pub shorter_platform_per_tile_penalty: u32,
    /// `_settings_game.pf.forbid_90_deg`.
    pub forbid_90_deg: bool,
    /// For each rail type: its compatible rail types, its 90 degree flags (bit 0 allow, bit 1 disallow), its speed.
    pub rail_compatible: *const [u64; 64],
    pub rail_flags_90deg: *const [u8; 64],
    pub rail_speeds: *const [u16; 64],
    pub bridge_speeds: *const u16,
    pub bridge_speeds_count: u32,
}

/// The kind of search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Variant {
    /// To the destination of the order (`CYapfRail`).
    Rail,
    /// To any depot (`CYapfAnyDepotRail`).
    AnyDepot,
    /// To any safe waiting position, over free track (`CYapfAnySafeTileRail`).
    AnySafeTile,
}

fn map() -> &'static MapState {
    unsafe { crate::map::map() }
}

/// A tile of a segment (`TILE`).
#[derive(Debug, Clone, Copy)]
struct Tile {
    tile: TileIndex,
    td: u8,
    tile_type: u8,
    rail_type: u8,
}

impl Tile {
    fn new(m: &MapState, tile: TileIndex, td: u8) -> Self {
        Tile { tile, td, tile_type: m.tile_type(tile), rail_type: m.tile_rail_type(tile) }
    }

    fn none() -> Self {
        Tile { tile: INVALID_TILE, td: INVALID_TRACKDIR, tile_type: TileType::Void as u8, rail_type: super::rail::INVALID_RAILTYPE }
    }
}

/// `_uphill_trackdirs`.
fn uphill_trackdirs(slope: u8) -> u16 {
    const X_NE: u16 = 1 << 0;
    const Y_SE: u16 = 1 << 1;
    const X_SW: u16 = 1 << 8;
    const Y_NW: u16 = 1 << 9;
    match slope {
        1 => X_SW | Y_NW,
        2 => X_SW | Y_SE,
        3 => X_SW,
        4 => X_NE | Y_SE,
        6 => Y_SE,
        8 => X_NE | Y_NW,
        9 => Y_NW,
        12 => X_NE,
        23 => X_SW | Y_SE,
        27 => X_SW | Y_NW,
        29 => X_NE | Y_NW,
        30 => X_NE | Y_SE,
        _ => 0,
    }
}

struct RailSearch<'a> {
    h: &'a RailPfHost,
    q: &'a RailPfQuery,
    variant: Variant,
    local: Vec<Segment>,
    disable_cache: bool,
    sig_look_ahead_costs: Vec<i32>,
    treat_first_red_two_way_signal_as_eol: bool,
    stopped_on_first_two_way_signal: bool,
    max_cost: i32,
    dest_trackdirs: u16,
    compatible: &'a [u64; 64],
    flags_90deg: &'a [u8; 64],
    rail_speeds: &'a [u16; 64],
    bridge_speeds: &'a [u16],
    /* CYapfReserveTrack */
    res_dest_tile: TileIndex,
    res_dest_td: u8,
    res_dest_node: Option<u32>,
    res_fail_tile: TileIndex,
    res_fail_td: u8,
    origin_tile: TileIndex,
    signals_set_to_red: Vec<(TileIndex, u8)>,
}

impl<'a> RailSearch<'a> {
    fn new(h: &'a RailPfHost, q: &'a RailPfQuery, variant: Variant) -> Self {
        /* Pre-compute the look-ahead penalties (unsigned arithmetic like the C++ version). */
        let (p0, p1, p2) = (q.look_ahead_signal_p0 as u32, q.look_ahead_signal_p1 as u32, q.look_ahead_signal_p2 as u32);
        let sig_look_ahead_costs = (0..q.look_ahead_max_signals).map(|i| p0.wrapping_add(i.wrapping_mul(p1.wrapping_add(i.wrapping_mul(p2)))) as i32).collect();
        let m = map();
        let dest_trackdirs = if q.dest_kind == 0 { m.rail_trackdirs(q.dest_tile) } else { 0 };
        RailSearch {
            h,
            q,
            variant,
            local: Vec::new(),
            disable_cache: false,
            sig_look_ahead_costs,
            treat_first_red_two_way_signal_as_eol: false,
            stopped_on_first_two_way_signal: false,
            max_cost: 0,
            dest_trackdirs,
            compatible: unsafe { &*q.rail_compatible },
            flags_90deg: unsafe { &*q.rail_flags_90deg },
            rail_speeds: unsafe { &*q.rail_speeds },
            bridge_speeds: unsafe { std::slice::from_raw_parts(q.bridge_speeds, q.bridge_speeds_count as usize) },
            res_dest_tile: INVALID_TILE,
            res_dest_td: INVALID_TRACKDIR,
            res_dest_node: None,
            res_fail_tile: INVALID_TILE,
            res_fail_td: INVALID_TRACKDIR,
            origin_tile: INVALID_TILE,
            signals_set_to_red: Vec::new(),
        }
    }

    /// The follower of the search: the 90 degree rule of the variant and the given rail types.
    fn follower(&self, railtypes: u64, allow_90deg: bool) -> RailFollower<'a> {
        RailFollower { owner: self.q.owner, railtypes, allow_90deg, compatible: self.compatible, flags_90deg: self.flags_90deg }
    }

    fn seg(&self, r: SegRef) -> &Segment {
        match r {
            SegRef::Global(i) => &global_cache().items[i as usize],
            SegRef::Local(i) => &self.local[i as usize],
        }
    }

    fn seg_mut(&mut self, r: SegRef) -> &mut Segment {
        match r {
            SegRef::Global(i) => &mut global_cache().items[i as usize],
            SegRef::Local(i) => &mut self.local[i as usize],
        }
    }

    fn last_tile_td(&self, n: &RailNode) -> (TileIndex, u8) {
        let s = self.seg(n.seg);
        (s.last_tile, s.last_td)
    }

    /// `CanUseGlobalCache`.
    fn can_use_global_cache(&self, y: &Yapf<RailNode>, parent: Option<u32>) -> bool {
        !self.disable_cache && parent.is_some_and(|p| y.node(p).data.num_signals_passed as usize >= self.sig_look_ahead_costs.len())
    }

    /// `PfNodeCacheFetch` and `ConnectNodeToCachedData`: the segment of a new node.
    fn fetch_segment(&mut self, y: &Yapf<RailNode>, parent: Option<u32>, tile: TileIndex, td: u8) -> SegRef {
        let key = tile << 4 | td as u32;
        let r = if !self.can_use_global_cache(y, parent) {
            self.local.push(Segment::new());
            SegRef::Local(self.local.len() as u32 - 1)
        } else {
            let c = global_cache();
            let idx = match c.map.get(&key) {
                Some(&i) => i,
                None => {
                    c.items.push(Segment::new());
                    let i = c.items.len() as u32 - 1;
                    c.map.insert(key, i);
                    i
                }
            };
            SegRef::Global(idx)
        };
        let s = self.seg_mut(r);
        if s.cost < 0 {
            s.last_tile = tile;
            s.last_td = td;
        }
        r
    }

    /// `CYapfRailNode::Set`.
    fn new_node(&mut self, y: &Yapf<RailNode>, parent: Option<u32>, tile: TileIndex, td: u8, is_choice: bool) -> Node<RailNode> {
        let seg = self.fetch_segment(y, parent, tile, td);
        let mut data = match parent {
            None => RailNode {
                tile,
                td,
                seg,
                num_signals_passed: 0,
                target_seen: false,
                choice_seen: false,
                last_signal_was_red: false,
                last_red_signal_type: signal_type::BLOCK,
                /* PBS as initial signal type: if we are in a PBS block, we don't need to look-ahead. */
                last_signal_type: signal_type::PATH,
            },
            Some(p) => {
                let pd = y.node(p).data;
                RailNode { tile, td, seg, ..pd }
            }
        };
        data.choice_seen |= is_choice;
        Node::new(node_key(tile, td), parent, is_choice, data)
    }

    fn treat_first_red_two_way_signal_as_eol(&self) -> bool {
        self.q.firstred_twoway_eol && self.treat_first_red_two_way_signal_as_eol
    }

    fn is_safe(&self, tile: TileIndex, td: u8, include_line_end: bool, forbid_90deg: bool) -> bool {
        unsafe { (self.h.is_safe_waiting_position)(self.h.ctx, tile, td, include_line_end, forbid_90deg) }
    }

    fn is_free(&self, tile: TileIndex, td: u8, forbid_90deg: bool) -> bool {
        unsafe { (self.h.is_waiting_position_free)(self.h.ctx, tile, td, forbid_90deg) }
    }

    /// `PfDetectDestination(tile, td)`.
    fn detect_destination_tile(&self, tile: TileIndex, td: u8) -> bool {
        let m = map();
        match self.variant {
            Variant::AnyDepot => m.is_rail_depot_tile(tile),
            Variant::AnySafeTile => self.is_safe(tile, td, true, !self.q.allow_90deg) && self.is_free(tile, td, !self.q.allow_90deg),
            Variant::Rail => match self.q.dest_kind {
                1 => m.has_station_tile_rail(tile) && m.station_index(tile) == self.q.dest_station && m.rail_station_track(tile) == td & 7,
                2 => m.is_rail_depot_tile(tile),
                _ => tile == self.q.dest_tile && self.dest_trackdirs & (1 << td) != 0,
            },
        }
    }

    /// `PfCalcEstimate`.
    fn calc_estimate(&self, n: &mut Node<RailNode>) {
        if self.variant != Variant::Rail {
            n.estimate = n.cost;
            return;
        }
        let (last_tile, last_td) = self.last_tile_td(&n.data);
        if self.detect_destination_tile(last_tile, last_td) {
            n.estimate = n.cost;
            return;
        }
        n.estimate = n.cost + octile_distance_cost(map(), last_tile, last_td, self.q.dest_tile);
    }

    /// `SlopeCost`.
    fn slope_cost(&self, m: &MapState, tile: TileIndex, td: u8) -> i32 {
        if td & 7 >= 2 {
            return 0;
        }
        let up = if m.is_bridge_tile(tile) {
            /* A bridge ramp: only entering the bridge costs. */
            m.tunnel_bridge_direction(tile) == TRACKDIR_TO_EXITDIR[td as usize] && !unsafe { (self.h.bridge_flat_ramp)(tile) }
        } else if m.is_tile_type(tile, TileType::TunnelBridge) && m.is_tunnel(tile) {
            false
        } else {
            uphill_trackdirs(m.tile_slope_z(tile).0) & (1 << td) != 0
        };
        if up { self.q.slope_penalty as i32 } else { 0 }
    }

    /// `CurveCost`.
    fn curve_cost(&self, td1: u8, td2: u8) -> i32 {
        if self.q.allow_90deg && crosses_trackdirs(td1) & (1 << td2) != 0 {
            self.q.curve90_penalty as i32
        } else if td2 != NEXT_TRACKDIR[td1 as usize] {
            self.q.curve45_penalty as i32
        } else {
            0
        }
    }

    /// `SwitchCost`: passing a double slip.
    fn switch_cost(&self, m: &MapState, tile1: TileIndex, tile2: TileIndex, exitdir: u8) -> i32 {
        if m.is_plain_rail_tile(tile1) && m.is_plain_rail_tile(tile2) {
            let reaches = |d: u8| trackdir_bits_to_track_bits(EXITDIR_REACHES_TRACKDIRS[d as usize]);
            let t1 = (m.track_bits(tile1) & reaches(reverse_diagdir(exitdir))).count_ones() > 1;
            let t2 = (m.track_bits(tile2) & reaches(exitdir)).count_ones() > 1;
            if t1 && t2 {
                return self.q.doubleslip_penalty as i32;
            }
        }
        0
    }

    /// `OneTileCost`.
    fn one_tile_cost(&self, m: &MapState, tile: TileIndex, td: u8) -> i32 {
        if td & 7 >= 2 {
            return YAPF_TILE_CORNER_LENGTH;
        }
        let mut cost = YAPF_TILE_LENGTH;
        if m.is_level_crossing_tile(tile) {
            cost = cost.wrapping_add(self.q.crossing_penalty as i32);
        }
        cost
    }

    /// `ReservationCost`.
    fn reservation_cost(&self, m: &MapState, n: &RailNode, tile: TileIndex, td: u8, skipped: i32) -> i32 {
        if n.num_signals_passed as usize >= self.sig_look_ahead_costs.len() / 2 {
            return 0;
        }
        if !is_pbs_signal(n.last_signal_type) {
            return 0;
        }
        let any_station_tile_reserved = || {
            let back = TRACKDIR_TO_EXITDIR[reverse_trackdir(td) as usize] as usize;
            let mut t = tile;
            for _ in 0..=skipped {
                if m.has_station_reservation(t) {
                    return true;
                }
                t = m.tile_add_diagdir(t, back);
            }
            false
        };
        if m.is_rail_station_tile(tile) && any_station_tile_reserved() {
            return (self.q.pbs_station_penalty.wrapping_mul((skipped + 1) as u32)) as i32;
        }
        let reserved = m.reserved_trackbits(tile);
        let track = td & 7;
        if reserved & (1 << track) != 0 || tracks_overlap(reserved | 1 << track) {
            let mut cost = self.q.pbs_cross_penalty as i32;
            if td & 7 >= 2 {
                cost = (cost * YAPF_TILE_CORNER_LENGTH) / YAPF_TILE_LENGTH;
            }
            return cost * (skipped + 1);
        }
        0
    }

    /// `PruneIntermediateNodeBranch` for a new node with the given parent.
    fn prune_intermediate_node_branch(&self, y: &mut Yapf<RailNode>, parent: Option<u32>) {
        let best = y.best_intermediate_node();
        let mut intermediate_on_branch = false;
        let mut cur = parent;
        while let Some(c) = cur {
            if self.seg(y.node(c).data.seg).end_reason & esr::CHOICE_FOLLOWS != 0 {
                break;
            }
            if Some(c) == best {
                intermediate_on_branch = true;
            }
            cur = y.node(c).parent;
        }
        if intermediate_on_branch {
            y.set_best_intermediate_node(cur);
        }
    }

    /// `SignalCost`; may change the node and its segment.
    fn signal_cost(&mut self, y: &mut Yapf<RailNode>, m: &MapState, n: &mut Node<RailNode>, tile: TileIndex, td: u8) -> i32 {
        let mut cost: i32 = 0;
        if !m.is_tile_type(tile, TileType::Railway) {
            return cost;
        }
        let d = &mut n.data;
        let has_signal_against = m.has_signal_on_trackdir(tile, reverse_trackdir(td));
        let has_signal_along = m.has_signal_on_trackdir(tile, td);
        if has_signal_against && !has_signal_along && m.is_oneway_signal(tile, td & 7) {
            /* One-way signal in the opposite direction. */
            self.seg_mut(d.seg).end_reason |= esr::DEAD_END;
            return cost;
        }
        if has_signal_along {
            let green = m.signal_green(tile, td);
            let sig_type = m.signal_type(tile, td & 7);
            d.last_signal_type = sig_type;

            /* The look-ahead polynomial constant, only within the look-ahead limit. */
            let look_ahead_cost = self.sig_look_ahead_costs.get(d.num_signals_passed as usize).copied().unwrap_or(0);
            if green {
                d.last_signal_was_red = false;
                /* Negative look-ahead red-signal penalties are positive penalties for green signals. */
                if look_ahead_cost < 0 {
                    cost = cost.wrapping_sub(look_ahead_cost);
                }
            } else {
                /* Is it the first two-way red signal after a choice? */
                if !is_pbs_signal(sig_type) && self.treat_first_red_two_way_signal_as_eol() && d.choice_seen && has_signal_against && d.num_signals_passed == 0
                {
                    /* Yes: dead end, prune this branch. */
                    self.prune_intermediate_node_branch(y, n.parent);
                    let seg = n.data.seg;
                    self.seg_mut(seg).end_reason |= esr::DEAD_END;
                    self.stopped_on_first_two_way_signal = true;
                    return -1;
                }
                d.last_red_signal_type = sig_type;
                d.last_signal_was_red = true;

                /* The look-ahead signal penalty, only when positive. */
                if !is_pbs_signal(sig_type) && look_ahead_cost > 0 {
                    cost = cost.wrapping_add(look_ahead_cost);
                }

                /* Special signal penalties. */
                if d.num_signals_passed == 0 {
                    match sig_type {
                        signal_type::COMBO | signal_type::EXIT => cost = cost.wrapping_add(self.q.firstred_exit_penalty as i32),
                        signal_type::BLOCK | signal_type::ENTRY => cost = cost.wrapping_add(self.q.firstred_penalty as i32),
                        _ => {}
                    }
                }
            }

            d.num_signals_passed += 1;
            let seg = d.seg;
            let s = self.seg_mut(seg);
            s.last_signal_tile = tile;
            s.last_signal_td = td;
        }

        if has_signal_against && is_pbs_signal(m.signal_type(tile, td & 7)) {
            let pen = if (n.data.num_signals_passed as u32) < self.q.look_ahead_max_signals { self.q.pbs_signal_back_penalty } else { 0 };
            cost = cost.wrapping_add(pen as i32);
        }
        cost
    }

    /// `PlatformLengthPenalty`.
    fn platform_length_penalty(&self, platform_length: i32) -> i32 {
        let missing = self.q.length_tiles - platform_length;
        if missing < 0 {
            self.q.longer_platform_penalty.wrapping_add(self.q.longer_platform_per_tile_penalty.wrapping_mul((-missing) as u32)) as i32
        } else if missing > 0 {
            self.q.shorter_platform_penalty.wrapping_add(self.q.shorter_platform_per_tile_penalty.wrapping_mul(missing as u32)) as i32
        } else {
            0
        }
    }

    /// The extra cost of a complex waypoint destination that may be occupied.
    fn waypoint_cost(&self, m: &MapState, cur: &Tile) -> i32 {
        let ft = self.follower(self.q.veh_railtypes, true);
        let (mut t, mut td) = (cur.tile, cur.td);
        /* Arbitrary maximum tiles to follow to avoid infinite loops. */
        let mut max_tiles: u32 = 20;
        while let Ok(f) = ft.follow(m, t, td) {
            t = f.new_tile;
            if t == cur.tile || {
                max_tiles -= 1;
                max_tiles == 0
            } {
                /* We looped back on ourself or found another loop. */
                td = INVALID_TRACKDIR;
                break;
            }
            if f.new_td_bits.count_ones() > 1 {
                /* A junction: too complex to look further. */
                td = INVALID_TRACKDIR;
                break;
            }
            td = f.new_td_bits.trailing_zeros() as u8;
            /* A safe waiting position ends the search. */
            if self.is_safe(t, td, true, self.q.forbid_90_deg) {
                break;
            }
        }
        if td == INVALID_TRACKDIR || !self.is_safe(t, td, true, self.q.forbid_90_deg) || !self.is_free(t, td, self.q.forbid_90_deg) {
            self.q.lastred_penalty as i32
        } else {
            0
        }
    }

    /// `PfCalcCost`: walk the segment of the new node `n` entered with `follower`; false when the node is invalid.
    fn calc_cost(&mut self, y: &mut Yapf<RailNode>, n: &mut Node<RailNode>, follower: RailFollowed) -> bool {
        let m = map();
        let has_parent = n.parent.is_some();
        let seg_ref = n.data.seg;
        let is_cached_segment = self.seg(seg_ref).cost >= 0;
        let parent_cost = n.parent.map_or(0, |p| y.node(p).cost);

        let mut extra_cost: i32 = 0;
        let mut segment_entry_cost: i32 = 0;
        let mut segment_cost: i32 = 0;

        let mut cur = Tile::new(m, n.data.tile, n.data.td);
        let mut prev = match n.parent {
            None => Tile::none(),
            Some(p) => {
                let (t, td) = self.last_tile_td(&y.node(p).data);
                Tile::new(m, t, td)
            }
        };
        let mut end_reason: u16;
        let local = self.follower(self.q.pf_railtypes, self.q.allow_90deg);
        let masking = self.variant == Variant::AnySafeTile;
        let mut follower = follower;
        /* The first node has no transition cost. */
        let mut skip_transition = !has_parent;

        loop {
            if !skip_transition {
                /* Transition cost (the move from the previous tile). */
                let transition_cost =
                    self.curve_cost(prev.td, cur.td).wrapping_add(self.switch_cost(m, prev.tile, cur.tile, TRACKDIR_TO_EXITDIR[prev.td as usize]));

                /* The first transition cost counts as segment entry cost, the others as segment cost. */
                if segment_cost == 0 {
                    segment_entry_cost = transition_cost;

                    /* Reuse the cached segment cost. */
                    if is_cached_segment {
                        let s = *self.seg(seg_ref);
                        segment_cost = s.cost;
                        end_reason = s.end_reason;
                        /* We need some information about the last signal (if it was red). */
                        if s.last_signal_tile != INVALID_TILE {
                            let is_red = !m.signal_green(s.last_signal_tile, s.last_signal_td);
                            n.data.last_signal_was_red = is_red;
                            if is_red {
                                n.data.last_red_signal_type = m.signal_type(s.last_signal_tile, s.last_signal_td & 7);
                            }
                        }
                        cur = Tile::new(m, s.last_tile, s.last_td);
                        break;
                    }
                } else {
                    segment_cost = segment_cost.wrapping_add(transition_cost);
                }
            }
            skip_transition = false;

            /* All other tile costs. */
            segment_cost = segment_cost.wrapping_add(self.one_tile_cost(m, cur.tile, cur.td));
            /* The base cost of skipped tunnel, bridge or station tiles. */
            segment_cost = segment_cost.wrapping_add(YAPF_TILE_LENGTH * follower.tiles_skipped as i32);
            segment_cost = segment_cost.wrapping_add(self.slope_cost(m, cur.tile, cur.td));
            /* Signal cost (may change the segment). */
            segment_cost = segment_cost.wrapping_add(self.signal_cost(y, m, n, cur.tile, cur.td));
            /* Reserved tiles. */
            segment_cost = segment_cost.wrapping_add(self.reservation_cost(m, &n.data, cur.tile, cur.td, follower.tiles_skipped as i32));

            end_reason = self.seg(seg_ref).end_reason;

            /* Potential targets closing the segment. */
            if cur.tile == prev.tile {
                /* Reversing in a depot. */
                segment_cost = segment_cost.wrapping_add(self.q.depot_reverse_penalty as i32);
            } else if m.is_rail_depot_tile(cur.tile) {
                end_reason |= esr::DEPOT;
            } else if cur.tile_type == TileType::Station as u8 && m.is_rail_waypoint_tile(cur.tile) {
                if self.q.complex_waypoint && m.station_index(cur.tile) == self.q.dest_station {
                    /* Our destination: penalty when the platform is (possibly) occupied. */
                    extra_cost = extra_cost.wrapping_add(self.waypoint_cost(m, &cur));
                }
                end_reason |= esr::WAYPOINT;
            } else if follower.is_station {
                /* Station penalties, as if it was not our target. */
                let platform_length = follower.tiles_skipped + 1;
                segment_cost = segment_cost.wrapping_add(self.q.station_penalty.wrapping_mul(platform_length) as i32);
                end_reason |= esr::STATION;
            } else if masking && cur.tile_type == TileType::Railway as u8 {
                /* Searching for a safe tile? */
                if m.has_signal_on_trackdir(cur.tile, cur.td) && !is_pbs_signal(m.signal_type(cur.tile, cur.td & 7)) {
                    end_reason |= esr::SAFE_TILE;
                }
            }

            /* Min/max speed penalties, only inside the look-ahead radius. */
            if (n.data.num_signals_passed as usize) < self.sig_look_ahead_costs.len() {
                let min_speed = 0;
                let max_speed = RailFollower::speed_limit(m, follower.old_tile, self.bridge_speeds, self.rail_speeds);
                let max_veh_speed = self.q.max_veh_speed;
                if max_speed < max_veh_speed {
                    extra_cost += YAPF_TILE_LENGTH * (max_veh_speed - max_speed) * (4 + follower.tiles_skipped as i32) / max_veh_speed;
                }
                if min_speed > max_veh_speed {
                    extra_cost += YAPF_TILE_LENGTH * (min_speed - max_veh_speed);
                }
            }

            /* Finish if we already exceeded the maximum path cost (searching for the nearest depot). */
            if self.max_cost > 0 && parent_cost + segment_entry_cost + segment_cost > self.max_cost {
                end_reason |= esr::PATH_TOO_LONG;
            }

            /* Move to the next tile/trackdir. */
            match local.follow(m, cur.tile, cur.td) {
                Err(e) => {
                    /* Can't move to the next tile (end of line?). */
                    end_reason |= if e == FollowError::RailType { esr::RAIL_TYPE } else { esr::DEAD_END };
                    if masking && !m.has_oneway_signal_blocking_trackdir(cur.tile, cur.td) {
                        end_reason |= esr::SAFE_TILE;
                    }
                    break;
                }
                Ok(f) => follower = f,
            }

            /* A choice follows: close this segment. */
            if follower.new_td_bits.count_ones() > 1 {
                end_reason |= esr::CHOICE_FOLLOWS;
                break;
            }

            let next = Tile::new(m, follower.new_tile, follower.new_td_bits.trailing_zeros() as u8);

            if masking && m.is_tile_type(next.tile, TileType::Railway) {
                if m.has_signal_on_trackdir(next.tile, next.td) && is_pbs_signal(m.signal_type(next.tile, next.td & 7)) {
                    /* Possible safe tile. */
                    end_reason |= esr::SAFE_TILE;
                } else if m.has_signal_on_trackdir(next.tile, reverse_trackdir(next.td)) && m.signal_type(next.tile, next.td & 7) == signal_type::PATH_ONE_WAY {
                    /* Possible safe tile, but not as good as it's the back of a signal. */
                    end_reason |= esr::SAFE_TILE | esr::DEAD_END;
                    extra_cost = extra_cost.wrapping_add(self.q.lastred_exit_penalty as i32);
                }
            }

            /* A segment consists of tiles of the same rail type. */
            if next.rail_type != cur.rail_type {
                end_reason |= esr::RAIL_TYPE;
                break;
            }

            /* Avoid infinite looping. */
            if next.tile == n.data.tile && next.td == n.data.td {
                end_reason |= esr::INFINITE_LOOP;
                break;
            }

            if segment_cost > MAX_SEGMENT_COST {
                /* Potentially an infinite loop (or only a very long segment): end on a railway tile. */
                if m.is_tile_type(follower.new_tile, TileType::Railway) {
                    end_reason |= esr::SEGMENT_TOO_LONG;
                    break;
                }
            }

            if end_reason != 0 {
                break;
            }

            prev = cur;
            cur = next;
        }

        /* Don't consider the path any further if it exceeded max_cost. */
        if end_reason & esr::PATH_TOO_LONG != 0 {
            return false;
        }

        let target_seen = end_reason & esr::POSSIBLE_TARGET != 0 && self.detect_destination_tile(cur.tile, cur.td);

        /* Write back the segment information so it can be reused the next time. */
        if !is_cached_segment {
            let s = self.seg_mut(seg_ref);
            s.cost = segment_cost;
            s.end_reason = end_reason & esr::CACHED_MASK;
            s.last_tile = cur.tile;
            s.last_td = cur.td;
        }

        /* An excuse not to continue in this direction? */
        if !target_seen && end_reason & esr::ABORT_PF_MASK != 0 {
            return false;
        }

        /* Special costs when reaching the target. */
        if target_seen {
            n.data.target_seen = true;
            /* Last-red and last-red-exit penalties. */
            if n.data.last_signal_was_red {
                if n.data.last_red_signal_type == signal_type::EXIT {
                    extra_cost = extra_cost.wrapping_add(self.q.lastred_exit_penalty as i32);
                } else if !is_pbs_signal(n.data.last_red_signal_type) {
                    extra_cost = extra_cost.wrapping_add(self.q.lastred_penalty as i32);
                }
            }

            /* Station platform length penalty. */
            if end_reason & esr::STATION != 0 {
                let (last_tile, last_td) = self.last_tile_td(&n.data);
                let platform_length = m.platform_length(last_tile, reverse_diagdir(TRACKDIR_TO_EXITDIR[last_td as usize]), self.compatible);
                /* Remove the passing-station penalty of the segment cost. */
                extra_cost = extra_cost.wrapping_sub(self.q.station_penalty.wrapping_mul(platform_length) as i32);
                extra_cost = extra_cost.wrapping_add(self.platform_length_penalty(platform_length as i32));
            }
        }

        n.cost = parent_cost.wrapping_add(segment_entry_cost).wrapping_add(segment_cost).wrapping_add(extra_cost);
        true
    }

    /// `SetOrigin` of `CYapfOriginTileTwoWayT`.
    fn set_origin(&mut self, y: &mut Yapf<RailNode>, forward: (TileIndex, u8), reverse: (TileIndex, u8), reverse_penalty: i32) {
        if forward.0 != INVALID_TILE && forward.1 != INVALID_TRACKDIR {
            let n = self.new_node(y, None, forward.0, forward.1, false);
            y.add_startup_node(n);
        }
        if reverse.0 != INVALID_TILE && reverse.1 != INVALID_TRACKDIR {
            let mut n = self.new_node(y, None, reverse.0, reverse.1, false);
            n.cost = reverse_penalty;
            y.add_startup_node(n);
        }
    }

    /// `IterateTiles`: call `func` on the tiles of the segment of a node until it returns false.
    fn iterate_tiles(&mut self, y: &Yapf<RailNode>, node: u32, func: &mut dyn FnMut(&mut Self, TileIndex, u8) -> bool) -> bool {
        let m = map();
        let f = self.follower(self.q.pf_railtypes, self.q.allow_90deg);
        let d = y.node(node).data;
        let (last_tile, last_td) = self.last_tile_td(&d);
        let (mut cur, mut cur_td) = (d.tile, d.td);
        while cur != last_tile || cur_td != last_td {
            if !func(self, cur, cur_td) {
                return false;
            }
            let Ok(ft) = f.follow(m, cur, cur_td) else { break };
            cur = ft.new_tile;
            debug_assert_eq!(ft.new_td_bits.count_ones(), 1);
            cur_td = ft.new_td_bits.trailing_zeros() as u8;
        }
        func(self, cur, cur_td)
    }

    /// `SetReservationTarget`.
    fn set_reservation_target(&mut self, node: u32, tile: TileIndex, td: u8) {
        self.res_dest_node = Some(node);
        self.res_dest_tile = tile;
        self.res_dest_td = td;
    }

    /// `FindSafePositionOnNode`.
    fn find_safe_position_on_node(&mut self, y: &Yapf<RailNode>, node: u32) {
        let parent = y.node(node).parent.expect("parent");
        /* We will never pass more than two signals, no need to check for a safe tile. */
        if y.node(parent).data.num_signals_passed >= 2 {
            return;
        }
        let forbid = !self.q.allow_90deg;
        let mut proc_ = |s: &mut Self, tile: TileIndex, td: u8| {
            if s.is_safe(tile, td, true, forbid) {
                s.res_dest_tile = tile;
                s.res_dest_td = td;
                return false;
            }
            true
        };
        if !self.iterate_tiles(y, node, &mut proc_) {
            self.res_dest_node = Some(node);
        }
    }

    /// `ReserveSingleTrack`.
    fn reserve_single_track(&mut self, mut tile: TileIndex, td: u8) -> bool {
        let m = map();
        let rev_td = reverse_trackdir(td);
        if m.is_rail_station_tile(tile) {
            if !unsafe { (self.h.reserve_station_platform)(&mut tile, TRACKDIR_TO_EXITDIR[rev_td as usize], self.origin_tile) } {
                /* The platform could not be reserved, undo. */
                self.res_fail_tile = tile;
                self.res_fail_td = td;
            }
        } else {
            if !unsafe { (self.h.try_reserve_rail_track)(tile, td & 7) } {
                /* The tile could not be reserved, undo. */
                self.res_fail_tile = tile;
                self.res_fail_td = td;
                return false;
            }
            /* A green path signal opposing the path turns red. */
            let pbs_against =
                m.is_tile_type(tile, TileType::Railway) && m.has_signal_on_trackdir(tile, rev_td) && is_pbs_signal(m.signal_type(tile, rev_td & 7));
            if pbs_against && m.signal_green(tile, rev_td) {
                self.signals_set_to_red.push((tile, rev_td));
                unsafe { (self.h.turn_signal_red)(tile, rev_td) };
            }
            if m.is_rail_waypoint_tile(tile) {
                unsafe { (self.h.trigger_waypoint)(tile) };
            }
        }
        tile != self.res_dest_tile || td != self.res_dest_td
    }

    /// `UnreserveSingleTrack`.
    fn unreserve_single_track(&mut self, mut tile: TileIndex, td: u8) -> bool {
        let m = map();
        if m.is_rail_station_tile(tile) {
            let start = tile;
            let dir = TRACKDIR_TO_EXITDIR[reverse_trackdir(td) as usize] as usize;
            while (tile != self.res_fail_tile || td != self.res_fail_td) && m.is_compatible_train_station_tile(tile, start, self.compatible) {
                unsafe { (self.h.unreserve_station_tile)(tile) };
                tile = m.tile_add_diagdir(tile, dir);
            }
        } else if tile != self.res_fail_tile || td != self.res_fail_td {
            unsafe { (self.h.unreserve_rail_track)(tile, td & 7) };
        }
        (tile != self.res_dest_tile || td != self.res_dest_td) && (tile != self.res_fail_tile || td != self.res_fail_td)
    }

    /// `TryReservePath`: reserve the path to the reservation target; `target` receives it.
    fn try_reserve_path(&mut self, y: &Yapf<RailNode>, target: Option<&mut PbsTileInfo>, origin: TileIndex) -> bool {
        self.res_fail_tile = INVALID_TILE;
        self.origin_tile = origin;
        let mut target = target;
        if let Some(t) = target.as_deref_mut() {
            *t = PbsTileInfo { tile: self.res_dest_tile, trackdir: self.res_dest_td, okay: false };
        }

        /* Don't bother if the target is reserved. */
        if !self.is_free(self.res_dest_tile, self.res_dest_td, false) {
            return false;
        }

        self.signals_set_to_red.clear();
        let res_dest_node = self.res_dest_node.expect("reservation target");
        let mut node = res_dest_node;
        while let Some(parent) = y.node(node).parent {
            self.iterate_tiles(y, node, &mut |s: &mut Self, t, td| s.reserve_single_track(t, td));
            if self.res_fail_tile != INVALID_TILE {
                /* Reservation failed, undo. */
                let mut fail_node = res_dest_node;
                let stop_tile = self.res_fail_tile;
                loop {
                    /* If this is the node that failed, stop at the failed tile. */
                    self.res_fail_tile = if fail_node == node { stop_tile } else { INVALID_TILE };
                    self.iterate_tiles(y, fail_node, &mut |s: &mut Self, t, td| s.unreserve_single_track(t, td));
                    if fail_node == node {
                        break;
                    }
                    match y.node(fail_node).parent {
                        Some(p) => fail_node = p,
                        None => break,
                    }
                }
                /* Re-instate the green path signals we turned red. */
                for &(tile, td) in &self.signals_set_to_red {
                    unsafe { (self.h.set_signal_green)(tile, td) };
                }
                return false;
            }
            node = parent;
        }

        if let Some(t) = target {
            t.okay = true;
        }
        if self.can_use_global_cache(y, y.node(res_dest_node).parent) {
            notify_track_layout_change();
        }
        true
    }
}

/// `OctileDistanceCost`.
fn octile_distance_cost(m: &MapState, start_tile: TileIndex, start_td: u8, dest: TileIndex) -> i32 {
    const X_OFFS: [i32; 4] = [-1, 0, 1, 0];
    const Y_OFFS: [i32; 4] = [0, 1, 0, -1];
    let exitdir = TRACKDIR_TO_EXITDIR[start_td as usize] as usize;
    let x1 = 2 * m.tile_x(start_tile) as i32 + X_OFFS[exitdir];
    let y1 = 2 * m.tile_y(start_tile) as i32 + Y_OFFS[exitdir];
    let x2 = 2 * m.tile_x(dest) as i32;
    let y2 = 2 * m.tile_y(dest) as i32;
    let dx = (x1 - x2).abs();
    let dy = (y1 - y2).abs();
    let dmin = dx.min(dy);
    let dxy = (dx - dy).abs();
    dmin * YAPF_TILE_CORNER_LENGTH + (dxy - 1) * (YAPF_TILE_LENGTH / 2)
}

impl Search<RailNode> for RailSearch<'_> {
    fn detect_destination(&mut self, y: &Yapf<RailNode>, n: u32) -> bool {
        let (t, td) = self.last_tile_td(&y.node(n).data);
        self.detect_destination_tile(t, td)
    }

    fn follow_node(&mut self, y: &mut Yapf<RailNode>, old: u32) {
        let m = map();
        let (last_tile, last_td) = self.last_tile_td(&y.node(old).data);
        let railtypes = if self.variant == Variant::AnySafeTile { self.q.pf_railtypes } else { self.q.veh_railtypes };
        let f = self.follower(railtypes, self.q.allow_90deg);
        let Ok(mut ft) = f.follow(m, last_tile, last_td) else { return };
        if self.variant == Variant::AnySafeTile && !f.mask_reserved_tracks(m, &mut ft) {
            return;
        }
        /* AddMultipleNodes */
        let is_choice = ft.new_td_bits.count_ones() > 1;
        for td in trackdirs(ft.new_td_bits) {
            let mut n = self.new_node(y, Some(old), ft.new_tile, td, is_choice);
            if !self.calc_cost(y, &mut n, ft) {
                continue;
            }
            self.calc_estimate(&mut n);
            y.add_new_node(n);
        }
    }
}

/// `PBSTileInfo`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PbsTileInfo {
    pub tile: u32,
    pub trackdir: u8,
    pub okay: bool,
}

/// `CYapfFollowRailT::ChooseRailTrack`: the trackdir to take, or invalid; reserves the path when asked.
fn choose_rail_track(
    h: &RailPfHost,
    q: &RailPfQuery,
    origin: (TileIndex, u8),
    reserve_track: bool,
    path_found: &mut bool,
    target: Option<&mut PbsTileInfo>,
    dest: Option<&mut u32>,
) -> u8 {
    let mut target = target;
    let mut dest = dest;
    if let Some(t) = target.as_deref_mut() {
        t.tile = INVALID_TILE;
    }
    if let Some(d) = dest.as_deref_mut() {
        *d = INVALID_TILE;
    }

    let mut s = RailSearch::new(h, q, Variant::Rail);
    s.disable_cache = q.complex_waypoint;
    let mut y: Yapf<RailNode> = Yapf::new(q.max_search_nodes as i32);
    s.set_origin(&mut y, origin, (INVALID_TILE, INVALID_TRACKDIR), 1);
    s.treat_first_red_two_way_signal_as_eol = true;

    *path_found = y.find_path(&mut s);

    let mut next_trackdir = INVALID_TRACKDIR;
    if let Some(best) = y.best_node() {
        /* Reserve until the end of the path. */
        let (lt, ltd) = s.last_tile_td(&y.node(best).data);
        s.set_reservation_target(best, lt, ltd);

        /* Walk back to the origin, looking for safe positions on the way. */
        let mut node = best;
        let mut prev = None;
        while let Some(p) = y.node(node).parent {
            prev = Some(node);
            node = p;
            s.find_safe_position_on_node(&y, prev.unwrap());
        }
        /* Without a parent, there is no (valid) best next trackdir. */
        let Some(prev) = prev else { return INVALID_TRACKDIR };
        next_trackdir = y.node(prev).data.td;

        if reserve_track && *path_found {
            if let Some(d) = dest {
                *d = s.last_tile_td(&y.node(best).data).0;
            }
            let origin_last = s.last_tile_td(&y.node(node).data).0;
            s.try_reserve_path(&y, target, origin_last);
        }
    }

    /* Treat the path as found when stopped on the first two way signal(s). */
    *path_found |= s.stopped_on_first_two_way_signal;
    next_trackdir
}

/// The walk back to the origin node of the best path: is the origin the reversed one?
fn origin_node(y: &Yapf<RailNode>, mut node: u32) -> u32 {
    while let Some(p) = y.node(node).parent {
        node = p;
    }
    node
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// `h`, `q` and the out pointers must be valid; `target` and `dest` may be null.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_rail_choose_track(
        h: *const RailPfHost,
        q: *const RailPfQuery,
        origin_tile: u32,
        origin_td: u8,
        reserve_track: bool,
        path_found: *mut bool,
        target: *mut PbsTileInfo,
        dest: *mut u32,
    ) -> u8 {
        unsafe { choose_rail_track(&*h, &*q, (origin_tile, origin_td), reserve_track, &mut *path_found, target.as_mut(), dest.as_mut()) }
    }

    /// `CheckReverseTrain`: whether the best path starts with the reversed origin.
    ///
    /// # Safety
    /// `h` and `q` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_rail_check_reverse(
        h: *const RailPfHost,
        q: *const RailPfQuery,
        t1: u32,
        td1: u8,
        t2: u32,
        td2: u8,
        reverse_penalty: i32,
    ) -> bool {
        let (h, q) = unsafe { (&*h, &*q) };
        let mut s = RailSearch::new(h, q, Variant::Rail);
        s.disable_cache = q.complex_waypoint;
        let mut y: Yapf<RailNode> = Yapf::new(q.max_search_nodes as i32);
        s.set_origin(&mut y, (t1, td1), (t2, td2), reverse_penalty);
        s.treat_first_red_two_way_signal_as_eol = false;
        if !y.find_path(&mut s) {
            return false;
        }
        let o = origin_node(&y, y.best_node().unwrap());
        y.node(o).cost != 0
    }

    /// `FindNearestDepotTwoWay`: false when no depot was found.
    ///
    /// # Safety
    /// `h`, `q` and the out pointers must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_rail_find_nearest_depot(
        h: *const RailPfHost,
        q: *const RailPfQuery,
        t1: u32,
        td1: u8,
        t2: u32,
        td2: u8,
        max_penalty: i32,
        reverse_penalty: i32,
        depot: *mut u32,
        cost: *mut i32,
        reverse: *mut bool,
    ) -> bool {
        let (h, q) = unsafe { (&*h, &*q) };
        let mut s = RailSearch::new(h, q, Variant::AnyDepot);
        /* With a maximum penalty the cache would give wrong results. */
        if max_penalty != 0 {
            s.disable_cache = true;
        }
        let mut y: Yapf<RailNode> = Yapf::new(q.max_search_nodes as i32);
        s.set_origin(&mut y, (t1, td1), (t2, td2), reverse_penalty);
        s.treat_first_red_two_way_signal_as_eol = true;
        s.max_cost = max_penalty;
        if !y.find_path(&mut s) {
            return false;
        }
        let best = y.best_node().unwrap();
        let o = origin_node(&y, best);
        unsafe {
            *depot = s.last_tile_td(&y.node(best).data).0;
            *cost = y.node(best).cost;
            *reverse = y.node(o).cost != 0;
        }
        true
    }

    /// `FindNearestSafeTile`: find and reserve a path to a safe tile.
    ///
    /// # Safety
    /// `h` and `q` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_rail_find_nearest_safe_tile(h: *const RailPfHost, q: *const RailPfQuery, tile: u32, td: u8) -> bool {
        let (h, q) = unsafe { (&*h, &*q) };
        let mut s = RailSearch::new(h, q, Variant::AnySafeTile);
        let mut y: Yapf<RailNode> = Yapf::new(q.max_search_nodes as i32);
        s.set_origin(&mut y, (tile, td), (INVALID_TILE, INVALID_TRACKDIR), 0);
        s.treat_first_red_two_way_signal_as_eol = true;
        if !y.find_path(&mut s) {
            return false;
        }
        let best = y.best_node().unwrap();
        let (lt, ltd) = s.last_tile_td(&y.node(best).data);
        s.set_reservation_target(best, lt, ltd);
        let mut node = best;
        while let Some(p) = y.node(node).parent {
            let prev = node;
            node = p;
            s.find_safe_position_on_node(&y, prev);
        }
        let origin_last = s.last_tile_td(&y.node(node).data).0;
        s.try_reserve_path(&y, None, origin_last)
    }

    /// `YapfNotifyTrackLayoutChange`.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_yapf_notify_track_layout_change() {
        notify_track_layout_change();
    }

    /// `CSegmentCostCacheBase::s_rail_change_counter`.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_yapf_rail_change_counter() -> i32 {
        // SAFETY: game loop thread only.
        unsafe { *(&raw const RAIL_CHANGE_COUNTER) }
    }
}
