/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/pathfinder/water_regions.cpp`: the map is divided into square regions of 16 x 16 tiles, in which
//! the connected patches of water are labelled (connected component labelling with the ship track follower), with
//! the edge tiles a ship can cross into the neighbouring regions. The high level ship pathfinder searches over
//! these patches. Regions are recomputed lazily after being invalidated.

// `(*(&raw mut REGIONS))` is the required way to access a `static mut` without creating a reference to it.
#![allow(clippy::deref_addrof)]

use super::track::{reverse_diagdir, track_bits_to_trackdir_bits, trackdirs};
use super::water::follow;
use crate::map::tile::DIAGDIR_OFFSETS;
use crate::map::{MapState, TileIndex};

pub const EDGE_LENGTH: u32 = 16;
pub const NUMBER_OF_TILES: usize = (EDGE_LENGTH * EDGE_LENGTH) as usize;
/// `INVALID_WATER_REGION_PATCH`: no water.
pub const INVALID_PATCH: u8 = 0;
const FIRST_LABEL: u8 = 1;

/// The data of one region (`WaterRegionData`).
#[derive(Default, Clone)]
struct RegionData {
    /// By side (`DiagDirection`): the edge tiles through which a ship can leave the region.
    edge_traversability_bits: [u16; 4],
    /// The label of each tile; `None` in the trivial cases (no water, or a single patch covering all tiles).
    tile_patch_labels: Option<Box<[u8; NUMBER_OF_TILES]>>,
    has_cross_region_aqueducts: bool,
    /// 0 = no water, 1 = one single patch of water, etc.
    number_of_patches: u8,
}

/// All regions of the map.
#[derive(Default)]
pub struct WaterRegions {
    data: Vec<RegionData>,
    valid: Vec<bool>,
    size_x: u32,
    size_y: u32,
    /// Scratch stack of the labelling.
    to_check: Vec<TileIndex>,
}

/// A patch of water in a region (`WaterRegionPatchDesc`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatchDesc {
    pub x: i32,
    pub y: i32,
    pub label: u8,
}

fn region_x(m: &MapState, tile: TileIndex) -> u32 {
    m.tile_x(tile) / EDGE_LENGTH
}

fn region_y(m: &MapState, tile: TileIndex) -> u32 {
    m.tile_y(tile) / EDGE_LENGTH
}

/// The tile at a local coordinate of a region.
fn local_tile(m: &MapState, rx: u32, ry: u32, lx: u32, ly: u32) -> TileIndex {
    debug_assert!(lx < EDGE_LENGTH && ly < EDGE_LENGTH);
    m.tile_xy(EDGE_LENGTH * rx + lx, EDGE_LENGTH * ry + ly)
}

/// `GetEdgeTileCoordinate`.
fn edge_tile(m: &MapState, rx: u32, ry: u32, side: u8, x_or_y: u32) -> TileIndex {
    match side {
        0 => local_tile(m, rx, ry, 0, x_or_y),
        2 => local_tile(m, rx, ry, EDGE_LENGTH - 1, x_or_y),
        3 => local_tile(m, rx, ry, x_or_y, 0),
        1 => local_tile(m, rx, ry, x_or_y, EDGE_LENGTH - 1),
        _ => unreachable!(),
    }
}

impl RegionData {
    /// `WaterRegion::GetLabel`.
    fn label(&self, m: &MapState, rx: u32, ry: u32, tile: TileIndex) -> u8 {
        match &self.tile_patch_labels {
            None => {
                if self.number_of_patches == 0 {
                    INVALID_PATCH
                } else {
                    FIRST_LABEL
                }
            }
            Some(labels) => {
                let (lx, ly) = (m.tile_x(tile) - rx * EDGE_LENGTH, m.tile_y(tile) - ry * EDGE_LENGTH);
                debug_assert!(lx < EDGE_LENGTH && ly < EDGE_LENGTH);
                labels[(lx + EDGE_LENGTH * ly) as usize]
            }
        }
    }
}

impl WaterRegions {
    /// `AllocateWaterRegions`.
    pub fn allocate(&mut self, m: &MapState) {
        self.size_x = m.size_x / EDGE_LENGTH;
        self.size_y = m.size_y / EDGE_LENGTH;
        let n = (self.size_x * self.size_y) as usize;
        self.data.clear();
        self.data.resize(n, RegionData::default());
        self.valid.clear();
        self.valid.resize(n, false);
    }

    fn index(&self, rx: u32, ry: u32) -> usize {
        (self.size_x * ry + rx) as usize
    }

    /// `WaterRegion::ForceUpdate`: label the patches of a region.
    fn force_update(&mut self, m: &MapState, rx: u32, ry: u32) {
        let idx = self.index(rx, ry);
        let mut labels = self.data[idx].tile_patch_labels.take().unwrap_or_else(|| Box::new([INVALID_PATCH; NUMBER_OF_TILES]));
        labels.fill(INVALID_PATCH);
        let mut edge = [0u16; 4];
        let mut has_cross_region_aqueducts = false;

        let (x0, y0) = (rx * EDGE_LENGTH, ry * EDGE_LENGTH);
        let contains = |t: TileIndex| {
            let (x, y) = (m.tile_x(t), m.tile_y(t));
            x >= x0 && x < x0 + EDGE_LENGTH && y >= y0 && y < y0 + EDGE_LENGTH
        };
        let local = |t: TileIndex| ((m.tile_x(t) - x0) + EDGE_LENGTH * (m.tile_y(t) - y0)) as usize;

        let mut current_label = FIRST_LABEL;
        let mut highest_assigned_label = INVALID_PATCH;
        let to_check = &mut self.to_check;

        /* Connected component labelling: flood each patch from the tiles in order. Only tiles inside the region are considered. */
        for ly in 0..EDGE_LENGTH {
            for lx in 0..EDGE_LENGTH {
                to_check.clear();
                to_check.push(m.tile_xy(x0 + lx, y0 + ly));

                let mut increase_label = false;
                while let Some(tile) = to_check.pop() {
                    let valid_dirs = track_bits_to_trackdir_bits(m.water_tracks(tile));
                    if valid_dirs == 0 {
                        continue;
                    }
                    let l = local(tile);
                    if labels[l] != INVALID_PATCH {
                        continue;
                    }
                    labels[l] = current_label;
                    highest_assigned_label = current_label;
                    increase_label = true;

                    for dir in trackdirs(valid_dirs) {
                        /* By using the track follower we "play by the same rules" as the actual ship pathfinder. */
                        let Some(ft) = follow(m, tile, dir) else { continue };
                        if contains(ft.new_tile) {
                            to_check.push(ft.new_tile);
                        } else if !ft.is_bridge {
                            debug_assert_eq!(m.distance_manhattan(ft.new_tile, tile), 1);
                            let side = ft.exitdir;
                            let local_x_or_y = if side & 1 == 0 { m.tile_y(tile) - y0 } else { m.tile_x(tile) - x0 };
                            edge[side as usize] |= 1 << local_x_or_y;
                        } else {
                            has_cross_region_aqueducts = true;
                        }
                    }
                }

                if increase_label {
                    current_label = current_label.wrapping_add(1);
                }
            }
        }

        let d = &mut self.data[idx];
        d.edge_traversability_bits = edge;
        d.has_cross_region_aqueducts = has_cross_region_aqueducts;
        d.number_of_patches = highest_assigned_label;
        let trivial = highest_assigned_label == 0 || (highest_assigned_label == 1 && labels.iter().all(|&l| l == FIRST_LABEL));
        /* No need for patch storage in the trivial cases. */
        d.tile_patch_labels = if trivial { None } else { Some(labels) };
    }

    /// `GetUpdatedWaterRegion`.
    fn updated(&mut self, m: &MapState, rx: u32, ry: u32) -> &RegionData {
        let idx = self.index(rx, ry);
        if !self.valid[idx] {
            self.force_update(m, rx, ry);
            self.valid[idx] = true;
        }
        &self.data[idx]
    }

    /// `GetWaterRegionPatchInfo`.
    pub fn patch_info(&mut self, m: &MapState, tile: TileIndex) -> PatchDesc {
        let (rx, ry) = (region_x(m, tile), region_y(m, tile));
        let label = self.updated(m, rx, ry).label(m, rx, ry, tile);
        PatchDesc { x: rx as i32, y: ry as i32, label }
    }

    /// `InvalidateWaterRegion`.
    pub fn invalidate(&mut self, m: &MapState, tile: TileIndex) {
        if !m.is_valid_tile(tile) {
            return;
        }
        let region_of = |t: TileIndex| self.index(region_x(m, t), region_y(m, t));
        let own = region_of(tile);
        let mut to_invalidate = [own; 5];
        /* Updating a region looks into the first tile of the adjacent regions to determine the edge traversability,
         * so invalidating an edge tile may change the traversability of the adjacent region too. */
        for (i, (dx, dy)) in DIAGDIR_OFFSETS.iter().enumerate() {
            let (x, y) = (m.tile_x(tile) as i32 + dx, m.tile_y(tile) as i32 + dy);
            /* AddTileIndexDiffCWrap */
            if x < 0 || y < 0 || x >= m.size_x as i32 || y >= m.size_y as i32 {
                continue;
            }
            let adjacent = region_of(m.tile_xy(x as u32, y as u32));
            if adjacent != own {
                to_invalidate[i + 1] = adjacent;
            }
        }
        for r in to_invalidate {
            self.valid[r] = false;
        }
    }

    /// `VisitAdjacentWaterRegionPatchNeighbours`: the patches reachable from `patch` through one side.
    fn adjacent_neighbours(&mut self, m: &MapState, patch: PatchDesc, side: u8, out: &mut Vec<PatchDesc>) {
        if patch.label == INVALID_PATCH {
            return;
        }
        let (rx, ry) = (patch.x as u32, patch.y as u32);
        self.updated(m, rx, ry);

        let (dx, dy) = DIAGDIR_OFFSETS[side as usize];
        let (nx, ny) = (patch.x + dx, patch.y + dy);
        if nx < 0 || ny < 0 || nx >= self.size_x as i32 || ny >= self.size_y as i32 {
            return;
        }
        let (nxu, nyu) = (nx as u32, ny as u32);
        self.updated(m, nxu, nyu);
        let opposite = reverse_diagdir(side);
        let current = &self.data[self.index(rx, ry)];
        let neighbour = &self.data[self.index(nxu, nyu)];

        /* Via which local x or y coordinates we can cross over into the adjacent region. */
        let traversability_bits = current.edge_traversability_bits[side as usize] & neighbour.edge_traversability_bits[opposite as usize];
        if traversability_bits == 0 {
            return;
        }

        if current.number_of_patches == 1 && neighbour.number_of_patches == 1 {
            /* No further checks needed because we know there is just one patch for both adjacent regions. */
            out.push(PatchDesc { x: nx, y: ny, label: FIRST_LABEL });
            return;
        }

        /* Multiple water patches can be reached from the current patch: check each edge tile. */
        let first = out.len();
        for x_or_y in 0..EDGE_LENGTH {
            if traversability_bits & (1 << x_or_y) == 0 {
                continue;
            }
            let current_edge_tile = edge_tile(m, rx, ry, side, x_or_y);
            if current.label(m, rx, ry, current_edge_tile) != patch.label {
                continue;
            }
            let neighbour_edge_tile = edge_tile(m, nxu, nyu, opposite, x_or_y);
            let neighbour_label = neighbour.label(m, nxu, nyu, neighbour_edge_tile);
            assert_ne!(neighbour_label, INVALID_PATCH);
            if !out[first..].iter().any(|p| p.label == neighbour_label) {
                out.push(PatchDesc { x: nx, y: ny, label: neighbour_label });
            }
        }
    }

    /// `VisitWaterRegionPatchNeighbours`: all patches reachable from `patch` in each direction, then through aqueducts.
    pub fn neighbours(&mut self, m: &MapState, patch: PatchDesc, out: &mut Vec<PatchDesc>) {
        if patch.label == INVALID_PATCH {
            return;
        }
        let (rx, ry) = (patch.x as u32, patch.y as u32);
        self.updated(m, rx, ry);

        for side in 0..4 {
            self.adjacent_neighbours(m, patch, side, out);
        }

        /* Patches reachable through aqueducts crossing the region boundaries. */
        if self.data[self.index(rx, ry)].has_cross_region_aqueducts {
            for ly in 0..EDGE_LENGTH {
                for lx in 0..EDGE_LENGTH {
                    let tile = local_tile(m, rx, ry, lx, ly);
                    if self.patch_info(m, tile) == patch && m.is_aqueduct_tile(tile) {
                        let other = m.other_bridge_end(tile);
                        if (region_x(m, other), region_y(m, other)) != (rx, ry) {
                            out.push(self.patch_info(m, other));
                        }
                    }
                }
            }
        }
    }

    /// The labels, edges and number of patches of the region of `tile`, for the debug output.
    pub fn debug_info(&mut self, m: &MapState, tile: TileIndex) -> ([u8; NUMBER_OF_TILES], [u16; 4], u8) {
        let (rx, ry) = (region_x(m, tile), region_y(m, tile));
        let d = self.updated(m, rx, ry).clone();
        let mut labels = [0u8; NUMBER_OF_TILES];
        for ly in 0..EDGE_LENGTH {
            for lx in 0..EDGE_LENGTH {
                labels[(lx + EDGE_LENGTH * ly) as usize] = d.label(m, rx, ry, local_tile(m, rx, ry, lx, ly));
            }
        }
        (labels, d.edge_traversability_bits, d.number_of_patches)
    }
}

static mut REGIONS: WaterRegions = WaterRegions { data: Vec::new(), valid: Vec::new(), size_x: 0, size_y: 0, to_check: Vec::new() };

/// The regions of the map.
///
/// # Safety
/// Game loop thread only; the reference must not be held across another call returning it.
#[allow(clippy::mut_from_ref)]
pub unsafe fn regions() -> &'static mut WaterRegions {
    unsafe { &mut *(&raw mut REGIONS) }
}

fn map() -> &'static MapState {
    unsafe { crate::map::map() }
}

pub mod ffi {
    use super::*;
    use std::ffi::c_void;

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_water_regions_allocate() {
        unsafe { regions().allocate(map()) }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_water_region_invalidate(tile: u32) {
        unsafe { regions().invalidate(map(), tile) }
    }

    /// `GetWaterRegionPatchInfo`.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_water_region_patch_info(tile: u32) -> PatchDesc {
        unsafe { regions().patch_info(map(), tile) }
    }

    /// `VisitWaterRegionPatchNeighbours`: `visit(ctx, patch)` for each neighbour.
    ///
    /// # Safety
    /// `visit` must be callable with `ctx`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_water_region_visit_neighbours(
        patch: PatchDesc,
        visit: unsafe extern "C" fn(ctx: *mut c_void, patch: PatchDesc),
        ctx: *mut c_void,
    ) {
        let mut out = Vec::new();
        unsafe { regions().neighbours(map(), patch, &mut out) };
        for p in out {
            unsafe { visit(ctx, p) };
        }
    }

    /// The labels (by local index), the edge traversability bits (by side) and the number of patches of the
    /// region of `tile`.
    ///
    /// # Safety
    /// `labels` must hold 256 bytes and `edges` 4 values.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_water_region_debug_info(tile: u32, labels: *mut u8, edges: *mut u16) -> u8 {
        let (l, e, n) = unsafe { regions().debug_info(map(), tile) };
        unsafe {
            std::ptr::copy_nonoverlapping(l.as_ptr(), labels, NUMBER_OF_TILES);
            std::ptr::copy_nonoverlapping(e.as_ptr(), edges, 4);
        }
        n
    }
}
