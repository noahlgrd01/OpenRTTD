/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the ship pathfinder (`src/pathfinder/yapf/yapf_ship.cpp`, `yapf_ship_regions.cpp`): a high level search
//! over the patches of water regions gives a corridor and an intermediate destination, then a search over tiles and
//! trackdirs gives the path of the ship. Station, vehicle and random number queries are C++ callbacks.

use super::track::{TRACKDIR_TO_EXITDIR, trackdirs};
use super::water::follow;
use super::water_regions::{EDGE_LENGTH, INVALID_PATCH, NUMBER_OF_TILES, PatchDesc, regions};
use super::yapf::{Node, Search, Yapf};
use crate::map::tile::{TileType, water_class};
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

const YAPF_TILE_LENGTH: i32 = 100;
const YAPF_TILE_CORNER_LENGTH: i32 = 71;
const TILE_HEIGHT: u32 = 8;
pub const INVALID_TRACKDIR: u8 = 0xFF;

const NUMBER_OF_WATER_REGIONS_LOOKAHEAD: usize = 4;
/// 4 possible exit directions per tile.
const MAX_SHIP_PF_NODES: i32 = ((NUMBER_OF_WATER_REGIONS_LOOKAHEAD + 1) * NUMBER_OF_TILES * 4) as i32;
/// The length of the (aimless) path assigned when a ship is lost.
const SHIP_LOST_PATH_LENGTH: usize = 8;

const NODES_PER_REGION: u32 = 4;
const MAX_NUMBER_OF_NODES: u32 = 65536;
const DIRECT_NEIGHBOUR_COST: i32 = 100;

/// `_track_crosses_trackdirs` by track.
const TRACK_CROSSES_TRACKDIRS: [u16; 6] = [
    1 << 1 | 1 << 9,
    1 << 0 | 1 << 8,
    1 << 13 | 1 << 5 | 1 << 12 | 1 << 4,
    1 << 13 | 1 << 5 | 1 << 12 | 1 << 4,
    1 << 10 | 1 << 2 | 1 << 11 | 1 << 3,
    1 << 10 | 1 << 2 | 1 << 11 | 1 << 3,
];
/// `_next_trackdir`.
const NEXT_TRACKDIR: [u8; 14] = [0, 1, 3, 2, 5, 4, 0xFF, 0xFF, 8, 9, 11, 10, 13, 12];

/// `TrackdirCrossesTrackdirs`.
fn crosses(td: u8) -> u16 {
    TRACK_CROSSES_TRACKDIRS[(td & 7) as usize]
}

/// The C++ side of the ship pathfinder.
#[repr(C)]
pub struct ShipPfHost {
    /// `IsShipDestinationTile(tile, station)` of a docking tile.
    pub is_ship_destination: unsafe extern "C" fn(tile: u32, station: u16) -> bool,
    /// The number of visible ships on a docking tile.
    pub docking_ships: unsafe extern "C" fn(tile: u32) -> u32,
    /// `RandomRange(limit)`.
    pub random_range: unsafe extern "C" fn(limit: u32) -> u32,
}

/// The ship, its destination and the settings.
#[repr(C)]
pub struct ShipPfQuery {
    /// `v->tile`.
    pub tile: u32,
    /// `v->GetVehicleTrackdir()`.
    pub vehicle_trackdir: u8,
    /// Going to a station (with docks), else to `dest_tile`.
    pub to_station: bool,
    pub dest_station: u16,
    /// The closest dock tile of the station, or the destination tile (0 when invalid).
    pub dest_tile: u32,
    /// The tiles whose water patches are the origins of the high level search, in the order of the C++ version.
    pub region_origins: *const u32,
    pub region_origins_count: u32,
    /// `ShipVehicleInfo::ocean_speed_frac`, `canal_speed_frac`.
    pub ocean_speed_frac: u8,
    pub canal_speed_frac: u8,
    /// `ApplyWaterClassSpeedFrac(max_speed, false)`.
    pub canal_speed: u32,
    /// `_settings_game.pf.yapf.ship_curve45_penalty`, `ship_curve90_penalty`.
    pub curve45_penalty: u32,
    pub curve90_penalty: u32,
}

fn map() -> &'static MapState {
    unsafe { crate::map::map() }
}

fn patch_info(tile: TileIndex) -> PatchDesc {
    unsafe { regions().patch_info(map(), tile) }
}

fn region_of(tile: TileIndex) -> (i32, i32) {
    let m = map();
    ((m.tile_x(tile) / EDGE_LENGTH) as i32, (m.tile_y(tile) / EDGE_LENGTH) as i32)
}

/// `CalculateWaterRegionPatchHash`, the identity of a patch.
fn patch_key(p: PatchDesc) -> u64 {
    let size_x = map().size_x / EDGE_LENGTH;
    (p.label as u64) | ((size_x as i64 * p.y as i64 + p.x as i64) as u64) << 8
}

/* ---- High level search over water region patches. ---- */

struct RegionSearch {
    dest: u64,
    dest_patch: PatchDesc,
}

fn manhattan(a: PatchDesc, b: PatchDesc) -> i32 {
    ((a.x - b.x).abs() + (a.y - b.y).abs()) * DIRECT_NEIGHBOUR_COST
}

/// `WaterRegionNode::GetDiagDirFromParent`.
fn diagdir_from_parent(y: &Yapf<PatchDesc>, n: PatchDesc, parent: Option<u32>) -> u8 {
    let Some(p) = parent else { return 0xFF };
    let p = y.node(p).data;
    let (dx, dy) = (n.x - p.x, n.y - p.y);
    if dx > 0 && dy == 0 {
        2
    } else if dx < 0 && dy == 0 {
        0
    } else if dx == 0 && dy > 0 {
        1
    } else if dx == 0 && dy < 0 {
        3
    } else {
        0xFF
    }
}

impl Search<PatchDesc> for RegionSearch {
    fn detect_destination(&mut self, y: &Yapf<PatchDesc>, n: u32) -> bool {
        y.node(n).key == self.dest
    }

    fn follow_node(&mut self, y: &mut Yapf<PatchDesc>, old: u32) {
        let mut neighbours = Vec::new();
        unsafe { regions().neighbours(map(), y.node(old).data, &mut neighbours) };
        for patch in neighbours {
            let mut n = Node::new(patch_key(patch), Some(old), false, patch);
            let parent = *y.node(old);

            /* PfCalcCost */
            n.cost = parent.cost + manhattan(patch, parent.data);
            /* Incentivise zigzagging by adding a slight penalty when the search continues in the same direction. */
            if parent.parent.is_some() {
                let d0 = diagdir_from_parent(y, parent.data, parent.parent);
                let d1 = diagdir_from_parent(y, patch, Some(old));
                let diff = (d0 as u32).wrapping_sub(d1 as u32) % 4;
                if diff != 3 && diff != 1 {
                    n.cost += 1;
                }
            }

            /* PfCalcEstimate */
            n.estimate = if n.key == self.dest { n.cost } else { n.cost + manhattan(patch, self.dest_patch) };
            y.add_new_node(n);
        }
    }
}

/// `YapfShipFindWaterRegionPath`: the patches from the one of `start_tile` towards the destination, at most
/// `max_len` long; empty when there is no path.
fn find_water_region_path(q: &ShipPfQuery, start_tile: TileIndex, max_len: usize) -> Vec<PatchDesc> {
    let m = map();
    let start = patch_info(start_tile);
    /* 4 nodes (patches) per water region, capped at 65536 (one node per region for a 4096x4096 map). */
    let node_limit = ((m.size * NODES_PER_REGION) / NUMBER_OF_TILES as u32).min(MAX_NUMBER_OF_NODES) as i32;
    let mut y: Yapf<PatchDesc> = Yapf::new(node_limit);
    let mut s = RegionSearch { dest: patch_key(start), dest_patch: start };

    /* The search runs from the destination of the ship to its position. */
    let origins = if q.region_origins_count == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(q.region_origins, q.region_origins_count as usize) } };
    let mut origin_keys: Vec<u64> = Vec::new();
    for &t in origins {
        let p = patch_info(t);
        if p.label == INVALID_PATCH {
            continue;
        }
        let key = patch_key(p);
        if !origin_keys.contains(&key) {
            origin_keys.push(key);
            y.add_startup_node(Node::new(key, None, false, p));
        }
    }

    /* If origin and destination are the same we simply return that water patch. */
    let mut path = vec![start];
    if origin_keys.contains(&patch_key(start)) {
        return path;
    }

    if !y.find_path(&mut s) {
        return Vec::new();
    }

    let mut node = y.best_node();
    for _ in 0..max_len.saturating_sub(1) {
        if let Some(n) = node {
            node = y.node(n).parent;
            if let Some(p) = node {
                path.push(y.node(p).data);
            }
        }
    }
    path
}

/* ---- Search over tiles and trackdirs. ---- */

#[derive(Debug, Clone, Copy)]
struct ShipNode {
    tile: TileIndex,
    td: u8,
}

/// `CYapfNodeKeyExitDir`: nodes are identified by tile and exit direction.
fn ship_key(tile: TileIndex, td: u8) -> u64 {
    let exitdir = if td == INVALID_TRACKDIR { 0xFF } else { TRACKDIR_TO_EXITDIR[td as usize] };
    (tile as u64) << 8 | exitdir as u64
}

struct ShipSearch<'a> {
    h: &'a ShipPfHost,
    q: &'a ShipPfQuery,
    dest_trackdirs: u16,
    intermediate: Option<(TileIndex, PatchDesc)>,
    corridor: Vec<(i32, i32)>,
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

/// `IsDockingTile`.
fn is_docking_tile(m: &MapState, tile: TileIndex) -> bool {
    matches!(TileType::from_bits(m.tile_type(tile)), Some(TileType::Water | TileType::Railway | TileType::Station | TileType::TunnelBridge))
        && m.base(tile).m1 & 0x80 != 0
}

/// `GetEffectiveWaterClass`.
fn effective_water_class(m: &MapState, tile: TileIndex) -> u8 {
    if m.has_water_class(tile) {
        return m.water_class(tile);
    }
    if m.is_tile_type(tile, TileType::TunnelBridge) {
        return water_class::CANAL;
    }
    assert!(m.is_tile_type(tile, TileType::Railway), "no water class on tile {tile}");
    water_class::SEA
}

/// `IsPreferredShipDirection`: ships keep to one side depending on their direction.
fn is_preferred_ship_direction(m: &MapState, tile: TileIndex, td: u8) -> bool {
    let odd_x = m.tile_x(tile) & 1 != 0;
    let odd_y = m.tile_y(tile) & 1 != 0;
    match td {
        0 => odd_y,
        8 => !odd_y,
        9 => odd_x,
        1 => !odd_x,
        _ => (odd_x ^ odd_y) ^ ((1u16 << 13 | 1 << 4 | 1 << 10 | 1 << 3) & (1 << td) != 0),
    }
}

impl ShipSearch<'_> {
    fn detect_destination_tile(&self, tile: TileIndex, td: u8) -> bool {
        if let Some((_, patch)) = self.intermediate {
            /* The region is much faster to get than the patch, so try that first. */
            if region_of(tile) != (patch.x, patch.y) {
                return false;
            }
            return patch_info(tile) == patch;
        }
        if self.q.to_station {
            return is_docking_tile(map(), tile) && unsafe { (self.h.is_ship_destination)(tile, self.q.dest_station) };
        }
        tile == self.q.dest_tile && self.dest_trackdirs & (1 << td) != 0
    }

    /// `CurveCost`.
    fn curve_cost(&self, td1: u8, td2: u8) -> i32 {
        if crosses(td1) & (1 << td2) != 0 {
            /* 90 degree curve penalty. */
            self.q.curve90_penalty as i32
        } else if td2 != NEXT_TRACKDIR[td1 as usize] {
            /* 45 degree curve penalty. */
            self.q.curve45_penalty as i32
        } else {
            0
        }
    }
}

impl Search<ShipNode> for ShipSearch<'_> {
    fn detect_destination(&mut self, y: &Yapf<ShipNode>, n: u32) -> bool {
        let d = y.node(n).data;
        self.detect_destination_tile(d.tile, d.td)
    }

    fn follow_node(&mut self, y: &mut Yapf<ShipNode>, old: u32) {
        let m = map();
        let o = *y.node(old);
        let Some(ft) = follow(m, o.data.tile, o.data.td) else { return };
        if !self.corridor.is_empty() && !self.corridor.contains(&region_of(ft.new_tile)) {
            return;
        }

        /* AddMultipleNodes */
        let is_choice = ft.new_td_bits.count_ones() > 1;
        for td in trackdirs(ft.new_td_bits) {
            let tile = ft.new_tile;
            let mut n = Node::new(ship_key(tile, td), Some(old), is_choice, ShipNode { tile, td });

            /* PfCalcCost: base tile cost depending on the distance, and curves. */
            let mut c = if td & 7 < 2 { YAPF_TILE_LENGTH } else { YAPF_TILE_CORNER_LENGTH };
            c = c.wrapping_add(self.curve_cost(o.data.td, td));

            if is_docking_tile(m, tile) {
                /* Docking tile occupancy. */
                let count = unsafe { (self.h.docking_ships)(tile) };
                c = c.wrapping_add((count.wrapping_mul(3 * YAPF_TILE_LENGTH as u32)) as i32);
            }

            /* Encourage separation between ships traveling in different directions. */
            if !is_preferred_ship_direction(m, tile, td) {
                c += YAPF_TILE_LENGTH;
            }

            /* Skipped tile cost for aqueducts. */
            let skipped = ft.tiles_skipped as i32;
            c += YAPF_TILE_LENGTH * skipped;

            /* Ocean/canal speed penalty. */
            let speed_frac = if effective_water_class(m, tile) == water_class::SEA { self.q.ocean_speed_frac } else { self.q.canal_speed_frac } as i32;
            if speed_frac > 0 {
                c += YAPF_TILE_LENGTH * (1 + skipped) * speed_frac / (256 - speed_frac);
            }

            /* Lock penalty, proportional to the speed as the ship stops in the lock. */
            let b = m.base(tile);
            if m.is_tile_type(tile, TileType::Water) && b.m5 >> 4 == 2 && (b.m5 >> 2) & 3 == 0 {
                c = c.wrapping_add(((TILE_HEIGHT * YAPF_TILE_LENGTH as u32).wrapping_mul(self.q.canal_speed) / 128) as i32);
            }
            n.cost = o.cost.wrapping_add(c);

            /* PfCalcEstimate */
            let destination_tile = self.intermediate.map_or(self.q.dest_tile, |(t, _)| t);
            n.estimate = if self.detect_destination_tile(tile, td) { n.cost } else { n.cost + octile_distance_cost(m, tile, td, destination_tile) };
            debug_assert!(n.estimate >= o.estimate);

            y.add_new_node(n);
        }
    }
}

/// `GetRandomTrackdir`: always draws a random number, even without choice.
fn random_trackdir(h: &ShipPfHost, bits: u16) -> u8 {
    let r = unsafe { (h.random_range)(bits.count_ones()) };
    trackdirs(bits).nth(r as usize).unwrap_or(INVALID_TRACKDIR)
}

/// `CreateRandomPath`: an aimless path; returns the first trackdir and leaves the rest in `path` (last first).
fn create_random_path(h: &ShipPfHost, q: &ShipPfQuery, path: &mut Vec<u8>, length: usize) -> u8 {
    let m = map();
    let (mut tile, mut dir) = (q.tile, q.vehicle_trackdir);
    for _ in 0..length {
        if dir == INVALID_TRACKDIR {
            break;
        }
        /* GetRandomFollowUpTileTrackdir */
        let Some(ft) = follow(m, tile, dir) else { break };
        /* Exclude 90 degree turns unless there are no other turns. */
        let mut dirs = ft.new_td_bits & !crosses(dir);
        if dirs == 0 {
            dirs = ft.new_td_bits;
        }
        tile = ft.new_tile;
        dir = random_trackdir(h, dirs);
        if dir == INVALID_TRACKDIR {
            break;
        }
        path.push(dir);
    }

    /* Reverse the path so we can take from the end. */
    path.reverse();
    path.pop().unwrap_or(INVALID_TRACKDIR)
}

/// The result of [`choose_ship_track`].
#[repr(C)]
pub struct ShipPfResult {
    /// The trackdir to take, or invalid to reverse.
    pub trackdir: u8,
    pub path_found: bool,
    pub best_origin_dir: u8,
}

/// `CYapfFollowShipT::ChooseShipTrack`: the trackdir to take from `q.tile` (before entering `tile`), and the
/// path to cache in `path` (the next trackdir last).
pub fn choose_ship_track(h: &ShipPfHost, q: &ShipPfQuery, tile: TileIndex, forward_dirs: u16, reverse_dirs: u16, path: &mut Vec<u8>) -> ShipPfResult {
    let mut res = ShipPfResult { trackdir: INVALID_TRACKDIR, path_found: false, best_origin_dir: INVALID_TRACKDIR };
    let high_level_path = find_water_region_path(q, tile, NUMBER_OF_WATER_REGIONS_LOOKAHEAD + 1);
    if high_level_path.is_empty() {
        /* Make the ship move around aimlessly: this prevents repeated pathfinder calls and shows the ship is lost. */
        res.trackdir = create_random_path(h, q, path, SHIP_LOST_PATH_LENGTH);
        return res;
    }

    let dest_trackdirs = if q.to_station { 0xFFFF } else { super::track::track_bits_to_trackdir_bits(map().water_tracks(q.dest_tile)) };

    /* Try once without restricting the search area, which generally results in better and more natural looking
     * paths; then restricted to the corridor of the high level path. */
    for attempt in 0..2 {
        let mut y: Yapf<ShipNode> = Yapf::new(MAX_SHIP_PF_NODES);
        let is_intermediate_destination = high_level_path.len() > NUMBER_OF_WATER_REGIONS_LOOKAHEAD;
        let last = *high_level_path.last().unwrap();
        let intermediate = is_intermediate_destination.then(|| {
            let center = map().tile_xy((last.x as u32) * EDGE_LENGTH + EDGE_LENGTH / 2, (last.y as u32) * EDGE_LENGTH + EDGE_LENGTH / 2);
            (center, last)
        });
        let corridor = if attempt > 0 { high_level_path.iter().map(|p| (p.x, p.y)).collect() } else { Vec::new() };
        let mut s = ShipSearch { h, q, dest_trackdirs, intermediate, corridor };

        /* SetOrigin */
        let origin_dirs = forward_dirs | reverse_dirs;
        let is_choice = origin_dirs.count_ones() > 1;
        for td in trackdirs(origin_dirs) {
            y.add_startup_node(Node::new(ship_key(q.tile, td), None, is_choice, ShipNode { tile: q.tile, td }));
        }

        res.path_found = y.find_path(&mut s);
        if attempt == 0 && !res.path_found {
            continue;
        }
        if !res.path_found {
            res.trackdir = create_random_path(h, q, path, SHIP_LOST_PATH_LENGTH);
            return res;
        }

        /* Return only the path within the current water region if an intermediate destination was returned. If
         * not, cache the entire path to the final destination tile. */
        let mut node = y.best_node().expect("best node");
        let end_water_patch = patch_info(y.node(node).data.tile);
        let start_water_patch = high_level_path[0];
        while let Some(parent) = y.node(node).parent {
            let node_water_patch = patch_info(y.node(node).data.tile);
            let on_high_level_path = high_level_path.contains(&node_water_patch);
            let add_full_path = !is_intermediate_destination && node_water_patch != end_water_patch;

            /* The cached path must always lead to a region patch that's on the high level path. */
            if add_full_path || !on_high_level_path || node_water_patch == start_water_patch {
                path.push(y.node(node).data.td);
            } else {
                path.clear();
            }
            node = parent;
        }
        debug_assert_eq!(y.node(node).data.tile, q.tile);

        /* An invalid trackdir triggers a ship reversal if that is the best option. */
        res.best_origin_dir = y.node(node).data.td;
        if forward_dirs & (1 << res.best_origin_dir) == 0 {
            path.clear();
            res.trackdir = INVALID_TRACKDIR;
            return res;
        }

        /* An empty path means we are already at the destination; the pathfinder should not have been called. */
        if path.is_empty() {
            res.trackdir = create_random_path(h, q, path, 1);
            return res;
        }

        res.trackdir = path.pop().unwrap();

        /* Clear the path cache in the final water region patch, so ships spread over the docking tiles. */
        if start_water_patch == end_water_patch {
            path.clear();
        }
        return res;
    }
    unreachable!()
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// `h`, `q` and its origins must be valid; `set_path(ctx, trackdirs, len)` receives the path to cache.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_ship_choose_track(
        h: *const ShipPfHost,
        q: *const ShipPfQuery,
        tile: u32,
        forward_dirs: u16,
        reverse_dirs: u16,
        set_path: unsafe extern "C" fn(ctx: *mut c_void, trackdirs: *const u8, len: usize),
        ctx: *mut c_void,
    ) -> ShipPfResult {
        let mut path = Vec::new();
        let res = unsafe { choose_ship_track(&*h, &*q, tile, forward_dirs, reverse_dirs, &mut path) };
        unsafe { set_path(ctx, path.as_ptr(), path.len()) };
        res
    }
}

#[cfg(test)]
mod tests {
    use super::super::track::EXITDIR_REACHES_TRACKDIRS;
    use super::*;

    #[test]
    fn tables() {
        for td in [0u8, 1, 2, 3, 4, 5, 8, 9, 10, 11, 12, 13] {
            /* A trackdir never crosses itself, and the next trackdir continues it. */
            assert_eq!(crosses(td) & (1 << td), 0);
            let next = NEXT_TRACKDIR[td as usize];
            assert_ne!(EXITDIR_REACHES_TRACKDIRS[TRACKDIR_TO_EXITDIR[td as usize] as usize] & (1 << next), 0);
        }
    }
}
