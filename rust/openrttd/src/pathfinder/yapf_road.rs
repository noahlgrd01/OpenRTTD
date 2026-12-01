/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the road vehicle pathfinder (`src/pathfinder/yapf/yapf_road.cpp`): nodes are road segments between
//! junctions; the cost of a segment walks its tiles. Road stop occupancy and tile heights are C++ callbacks.

use super::road::RoadFollower;
use super::track::{TRACKDIR_TO_EXITDIR, reverse_diagdir, trackdirs};
use super::yapf::{Node, Search, Yapf};
use crate::map::tile::TileType;
use crate::map::{MAX_MAP_SIZE, MapState, TileIndex};

const YAPF_TILE_LENGTH: i32 = 100;
const YAPF_TILE_CORNER_LENGTH: i32 = 71;
/// `YAPF_ROADVEH_PATH_CACHE_SEGMENTS`.
const PATH_CACHE_SEGMENTS: u32 = 8;
pub const INVALID_TRACKDIR: u8 = 0xFF;

/// The C++ side of the road pathfinder.
#[repr(C)]
pub struct RoadPfHost {
    /// The extra cost of a (non waypoint) road stop tile entered with `td`: drive-through stop penalty and
    /// occupancy of the entry, or occupancy of the bays.
    pub road_stop_cost: unsafe extern "C" fn(tile: u32, td: u8) -> i32,
    /// `GetSlopePixelZ` at the centre of a tile, for ground vehicles.
    pub center_z: unsafe extern "C" fn(tile: u32) -> i32,
}

/// The vehicle, its destination and the settings.
#[repr(C)]
pub struct RoadPfQuery {
    /// `RoadTramType` of the vehicle.
    pub rtt: u8,
    pub owner: u8,
    /// Going to a road stop or waypoint of `dest_station`, else to `dest_tile`.
    pub to_station: bool,
    /// `GetStationType` of the destination stops (bus, truck or road waypoint).
    pub station_type: u8,
    /// Not articulated: bay stops are fine.
    pub non_artic: bool,
    pub dest_station: u16,
    /// The closest stop tile of the station, or the destination tile (0 when invalid).
    pub dest_tile: u32,
    /// `RoadVehicle::compatible_roadtypes`.
    pub compatible_roadtypes: u64,
    /// `min(GetDisplayMaxSpeed(), current_order.GetMaxSpeed() * 2)`.
    pub max_veh_speed: i32,
    /// `_settings_game.pf.yapf`.
    pub max_search_nodes: u32,
    pub road_slope_penalty: u32,
    pub road_curve_penalty: u32,
    pub road_crossing_penalty: u32,
    /// The speed of each bridge type and road type.
    pub bridge_speeds: *const u16,
    pub bridge_speeds_count: u32,
    pub roadtype_speeds: *const u16,
}

/// The data of a node: its first tile and the end of its segment.
#[derive(Debug, Clone, Copy)]
struct RoadNode {
    tile: TileIndex,
    td: u8,
    segment_last_tile: TileIndex,
    segment_last_td: u8,
}

fn map() -> &'static MapState {
    unsafe { crate::map::map() }
}

/// `CYapfNodeKeyExitDir`.
fn node_key(tile: TileIndex, td: u8) -> u64 {
    (tile as u64) << 8 | TRACKDIR_TO_EXITDIR[td as usize] as u64
}

/// The destination: a tile, a station, or any depot.
enum Destination {
    Tile { tile: TileIndex, trackdirs: u16 },
    Station { station: u16, station_type: u8, non_artic: bool, closest: TileIndex },
    AnyDepot,
}

struct RoadSearch<'a> {
    h: &'a RoadPfHost,
    q: &'a RoadPfQuery,
    f: RoadFollower,
    dest: Destination,
    max_cost: i32,
    bridge_speeds: &'a [u16],
    roadtype_speeds: &'a [u16],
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

impl RoadSearch<'_> {
    /// `PfDetectDestinationTile`.
    fn detect_destination_tile(&self, tile: TileIndex, td: u8) -> bool {
        let m = map();
        match self.dest {
            Destination::AnyDepot => m.is_road_depot_tile(tile),
            Destination::Station { station, station_type, non_artic, .. } => {
                m.is_tile_type(tile, TileType::Station)
                    && m.station_index(tile) == station
                    && m.station_type(tile) == station_type
                    && (non_artic || m.is_drive_through_stop_tile(tile))
            }
            Destination::Tile { tile: dest, trackdirs } => tile == dest && trackdirs & (1 << td) != 0,
        }
    }

    /// `OneTileCost`.
    fn one_tile_cost(&self, m: &MapState, tile: TileIndex, td: u8) -> i32 {
        if td & 7 >= 2 {
            /* Non diagonal trackdir. */
            return YAPF_TILE_CORNER_LENGTH.wrapping_add(self.q.road_curve_penalty as i32);
        }
        let mut cost = YAPF_TILE_LENGTH;
        match TileType::from_bits(m.tile_type(tile)) {
            /* Increase the cost for level crossings. */
            Some(TileType::Road) if m.is_level_crossing_tile(tile) => cost = cost.wrapping_add(self.q.road_crossing_penalty as i32),
            Some(TileType::Station) => cost = cost.wrapping_add(unsafe { (self.h.road_stop_cost)(tile, td) }),
            _ => {}
        }
        cost
    }

    /// `SlopeCost`: going uphill.
    fn slope_cost(&self, tile: TileIndex, next_tile: TileIndex) -> i32 {
        let z1 = unsafe { (self.h.center_z)(tile) };
        let z2 = unsafe { (self.h.center_z)(next_tile) };
        if z2 - z1 > 1 { self.q.road_slope_penalty as i32 } else { 0 }
    }

    /// `PfCalcCost`: walk the segment from the first tile of the node; false when the node is invalid.
    fn calc_cost(&self, y: &Yapf<RoadNode>, n: &mut Node<RoadNode>) -> bool {
        let m = map();
        let mut segment_cost: i32 = 0;
        let mut tiles: u32 = 0;
        let (mut tile, mut trackdir) = (n.data.tile, n.data.td);
        let parent_cost = n.parent.map_or(0, |p| y.node(p).cost);

        loop {
            /* Base tile cost depending on the distance between edges. */
            segment_cost = segment_cost.wrapping_add(self.one_tile_cost(m, tile, trackdir));

            /* The vehicle's destination: the segment ends here to avoid skipping the target. */
            if self.detect_destination_tile(tile, trackdir) {
                break;
            }

            /* Finish if we already exceeded the maximum path cost (when searching for the nearest depot). */
            if self.max_cost > 0 && parent_cost + segment_cost > self.max_cost {
                return false;
            }

            /* Stop if we have just entered the depot: next time we will reverse and leave it. */
            if m.is_road_depot_tile(tile) && trackdir == diagdir_to_diag_trackdir(reverse_diagdir(m.road_depot_direction(tile))) {
                break;
            }

            /* No reachable trackdirs on the new tile: end of the road. */
            let Some(ft) = self.f.follow(m, tile, trackdir) else { break };

            /* More trackdirs available and reachable: end of the segment. */
            if ft.new_td_bits.count_ones() > 1 {
                break;
            }
            let new_td = ft.new_td_bits.trailing_zeros() as u8;

            /* Stop if the vehicle is on a simple loop with no junctions. */
            if ft.new_tile == n.data.tile && new_td == n.data.td {
                return false;
            }

            /* The cost of the skipped tunnel tiles. */
            segment_cost += ft.tiles_skipped as i32 * YAPF_TILE_LENGTH;
            tiles += ft.tiles_skipped + 1;

            /* Hilly terrain penalty. */
            segment_cost = segment_cost.wrapping_add(self.slope_cost(tile, ft.new_tile));

            /* Min/max speed penalties. */
            let max_veh_speed = self.q.max_veh_speed;
            let max_speed = self.f.speed_limit(m, tile, self.bridge_speeds, self.roadtype_speeds);
            let min_speed = 0;
            if max_speed < max_veh_speed {
                segment_cost += YAPF_TILE_LENGTH * (max_veh_speed - max_speed) * (4 + ft.tiles_skipped as i32) / max_veh_speed;
            }
            if min_speed > max_veh_speed {
                segment_cost += YAPF_TILE_LENGTH * (min_speed - max_veh_speed);
            }

            /* Move to the next tile. */
            tile = ft.new_tile;
            trackdir = new_td;
            if tiles > MAX_MAP_SIZE {
                break;
            }
        }

        n.data.segment_last_tile = tile;
        n.data.segment_last_td = trackdir;
        n.cost = parent_cost + segment_cost;
        true
    }

    /// `PfCalcEstimate`.
    fn calc_estimate(&self, n: &mut Node<RoadNode>) {
        let dest_tile = match self.dest {
            Destination::AnyDepot => {
                n.estimate = n.cost;
                return;
            }
            Destination::Station { closest, .. } => closest,
            Destination::Tile { tile, .. } => tile,
        };
        if self.detect_destination_tile(n.data.segment_last_tile, n.data.segment_last_td) {
            n.estimate = n.cost;
            return;
        }
        n.estimate = n.cost + octile_distance_cost(map(), n.data.segment_last_tile, n.data.segment_last_td, dest_tile);
    }
}

/// `DiagDirToDiagTrackdir`.
fn diagdir_to_diag_trackdir(d: u8) -> u8 {
    [0, 1, 8, 9][d as usize]
}

impl Search<RoadNode> for RoadSearch<'_> {
    fn detect_destination(&mut self, y: &Yapf<RoadNode>, n: u32) -> bool {
        let d = y.node(n).data;
        self.detect_destination_tile(d.segment_last_tile, d.segment_last_td)
    }

    fn follow_node(&mut self, y: &mut Yapf<RoadNode>, old: u32) {
        let o = y.node(old).data;
        let Some(ft) = self.f.follow(map(), o.segment_last_tile, o.segment_last_td) else { return };
        /* AddMultipleNodes */
        let is_choice = ft.new_td_bits.count_ones() > 1;
        for td in trackdirs(ft.new_td_bits) {
            let data = RoadNode { tile: ft.new_tile, td, segment_last_tile: ft.new_tile, segment_last_td: td };
            let mut n = Node::new(node_key(ft.new_tile, td), Some(old), is_choice, data);
            if !self.calc_cost(y, &mut n) {
                continue;
            }
            self.calc_estimate(&mut n);
            y.add_new_node(n);
        }
    }
}

fn new_search<'a>(h: &'a RoadPfHost, q: &'a RoadPfQuery, dest: Destination) -> RoadSearch<'a> {
    let bridge_speeds = unsafe { std::slice::from_raw_parts(q.bridge_speeds, q.bridge_speeds_count as usize) };
    let roadtype_speeds = unsafe { std::slice::from_raw_parts(q.roadtype_speeds, 64) };
    RoadSearch {
        h,
        q,
        f: RoadFollower { rtt: q.rtt, owner: q.owner, compatible_roadtypes: q.compatible_roadtypes },
        dest,
        max_cost: 0,
        bridge_speeds,
        roadtype_speeds,
    }
}

/// `SetOrigin`.
fn set_origin(y: &mut Yapf<RoadNode>, tile: TileIndex, origin_trackdirs: u16) {
    let is_choice = origin_trackdirs.count_ones() > 1;
    for td in trackdirs(origin_trackdirs) {
        let data = RoadNode { tile, td, segment_last_tile: tile, segment_last_td: td };
        y.add_startup_node(Node::new(node_key(tile, td), None, is_choice, data));
    }
}

/// `CYapfFollowRoadT::ChooseRoadTrack`, without the special case of the destination tile and the trimming of the
/// path near stations: the trackdir to take on `tile` entered from `enterdir`, or invalid when no path suggestion
/// exists; `path` receives the cached choices as `(trackdir, tile)`, the next one last.
///
/// # Safety
/// `q` and its speed tables must be valid.
pub unsafe fn choose_road_track(h: &RoadPfHost, q: &RoadPfQuery, tile: TileIndex, enterdir: u8, path_found: &mut bool, path: &mut Vec<(u8, TileIndex)>) -> u8 {
    let m = map();
    let dest = if q.to_station {
        Destination::Station { station: q.dest_station, station_type: q.station_type, non_artic: q.non_artic, closest: q.dest_tile }
    } else {
        Destination::Tile { tile: q.dest_tile, trackdirs: m.road_trackdirs(q.dest_tile, q.rtt) }
    };
    let mut s = new_search(h, q, dest);
    let mut y: Yapf<RoadNode> = Yapf::new(q.max_search_nodes as i32);

    /* The origin is the next tile of the vehicle, with the trackdirs reachable from the entry direction. */
    let src_trackdirs = m.trackdir_bits_for_road(tile, q.rtt) & super::track::EXITDIR_REACHES_TRACKDIRS[enterdir as usize];
    set_origin(&mut y, tile, src_trackdirs);

    *path_found = y.find_path(&mut s);

    let Some(mut node) = y.best_node() else { return INVALID_TRACKDIR };
    let mut steps: u32 = 0;
    let mut n = node;
    while let Some(p) = y.node(n).parent {
        steps += 1;
        n = p;
    }

    /* A path was found or at least suggested: walk it back to the origin, caching the choices near it. */
    while let Some(p) = y.node(node).parent {
        steps -= 1;
        let nd = y.node(node);
        if nd.is_choice && steps < PATH_CACHE_SEGMENTS {
            path.push((nd.data.td, nd.data.tile));
        }
        node = p;
    }
    debug_assert_eq!(y.node(node).data.tile, tile);
    y.node(node).data.td
}

/// `CYapfFollowRoadT::FindNearestDepot`: the depot tile and the cost of the path to it from `tile`/`td`, if
/// one is found within `max_distance` (0 for no limit).
///
/// # Safety
/// `q` and its speed tables must be valid.
pub unsafe fn find_nearest_depot(h: &RoadPfHost, q: &RoadPfQuery, tile: TileIndex, td: u8, max_distance: i32) -> Option<(TileIndex, i32)> {
    let mut s = new_search(h, q, Destination::AnyDepot);
    s.max_cost = max_distance;
    let mut y: Yapf<RoadNode> = Yapf::new(q.max_search_nodes as i32);
    set_origin(&mut y, tile, 1 << td);
    if !y.find_path(&mut s) {
        return None;
    }
    let n = y.node(y.best_node().unwrap());
    Some((n.data.segment_last_tile, n.cost))
}

/// A cached path element (`RoadVehPathElement`).
#[repr(C)]
pub struct PathElement {
    pub trackdir: u8,
    pub tile: u32,
}

pub mod ffi {
    use super::*;
    use std::ffi::c_void;

    /// # Safety
    /// See [`choose_road_track`]; `set_path(ctx, elements, len)` receives the path to cache.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_road_choose_track(
        h: *const RoadPfHost,
        q: *const RoadPfQuery,
        tile: u32,
        enterdir: u8,
        path_found: *mut bool,
        set_path: unsafe extern "C" fn(ctx: *mut c_void, elements: *const PathElement, len: usize),
        ctx: *mut c_void,
    ) -> u8 {
        let mut path = Vec::new();
        let td = unsafe { choose_road_track(&*h, &*q, tile, enterdir, &mut *path_found, &mut path) };
        let elements: Vec<PathElement> = path.into_iter().map(|(trackdir, tile)| PathElement { trackdir, tile }).collect();
        unsafe { set_path(ctx, elements.as_ptr(), elements.len()) };
        td
    }

    /// Returns false when no depot was found.
    ///
    /// # Safety
    /// See [`find_nearest_depot`]; `depot` and `cost` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_road_find_nearest_depot(
        h: *const RoadPfHost,
        q: *const RoadPfQuery,
        tile: u32,
        td: u8,
        max_distance: i32,
        depot: *mut u32,
        cost: *mut i32,
    ) -> bool {
        match unsafe { find_nearest_depot(&*h, &*q, tile, td, max_distance) } {
            Some((t, c)) => {
                unsafe {
                    *depot = t;
                    *cost = c;
                }
                true
            }
            None => false,
        }
    }
}
