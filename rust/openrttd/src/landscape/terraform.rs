/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the landscape model of `CmdTerraformLand` (`src/terraform_cmd.cpp`): the new heights of the corners
//! raised or lowered, propagated to the neighbouring corners so that no slope is steeper than one level
//! (`TerraformTileHeight`), with the tiles to check and redraw and the cost. Checking the tiles (bridges, tunnels,
//! tile types) and changing the map stay C++.

#![allow(clippy::deref_addrof)]

use crate::map::{MapState, TileIndex};
use std::collections::{BTreeMap, BTreeSet};

/// `INVALID_TILE`.
const INVALID_TILE: TileIndex = 0xFFFF_FFFF;

/// Errors of the model.
pub const ERR_NONE: u8 = 0;
/// `STR_ERROR_ALREADY_AT_SEA_LEVEL`.
pub const ERR_SEA_LEVEL: u8 = 1;
/// `STR_ERROR_TOO_HIGH`.
pub const ERR_TOO_HIGH: u8 = 2;
/// `CMD_ERROR`: the height does not change.
pub const ERR_SAME_HEIGHT: u8 = 3;
/// `STR_ERROR_TOO_CLOSE_TO_EDGE_OF_MAP`.
pub const ERR_EDGE: u8 = 4;

/// The terraform state (`TerraformerState`) and the settings of the model.
pub struct Terraformer {
    /// The tiles that need to be checked and redrawn.
    pub dirty_tiles: BTreeSet<TileIndex>,
    /// The tiles whose height changes.
    pub new_heights: BTreeMap<TileIndex, i32>,
    /// The same, as a list for C++.
    heights_list: Vec<TerraformHeight>,
    dirty_list: Vec<TileIndex>,
    height_limit: i32,
    freeform_edges: bool,
    price: i64,
}

/// A new height, for C++.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerraformHeight {
    pub tile: u32,
    pub height: i32,
}

/// The outcome of the model.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerraformResult {
    pub error: u8,
    pub error_tile: u32,
    pub cost: i64,
}

fn map() -> &'static MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &*(&raw const crate::map::rttd_map) }
}

impl Terraformer {
    /// `TerraformGetHeightOfTile`.
    pub fn height(&self, tile: TileIndex) -> i32 {
        self.new_heights.get(&tile).copied().unwrap_or_else(|| map().tile_height(tile) as i32)
    }

    /// `TerraformAddDirtyTileAround`.
    fn add_dirty_around(&mut self, tile: TileIndex) {
        let m = map();
        let (x, y) = (m.tile_x(tile), m.tile_y(tile));
        if y >= 1 {
            self.dirty_tiles.insert(m.tile_xy(x, y - 1));
        }
        if y >= 1 && x >= 1 {
            self.dirty_tiles.insert(m.tile_xy(x - 1, y - 1));
        }
        if x >= 1 {
            self.dirty_tiles.insert(m.tile_xy(x - 1, y));
        }
        self.dirty_tiles.insert(tile);
    }

    /// `TerraformTileHeight`: the cost, or the error and its tile.
    fn tile_height(&mut self, tile: TileIndex, height: i32) -> Result<i64, (u8, TileIndex)> {
        let m = map();
        // Check range of destination height.
        if height < 0 {
            return Err((ERR_SEA_LEVEL, INVALID_TILE));
        }
        if height > self.height_limit {
            return Err((ERR_TOO_HIGH, INVALID_TILE));
        }
        // Already at the height: this can only happen when the recursion meets a modified corner.
        if height == self.height(tile) {
            return Err((ERR_SAME_HEIGHT, INVALID_TILE));
        }
        // Check "too close to edge of map". Only possible when freeform-edges is off.
        let (mut x, mut y) = (m.tile_x(tile), m.tile_y(tile));
        if !self.freeform_edges && (x <= 1 || y <= 1 || x >= m.max_x() - 1 || y >= m.max_y() - 1) {
            // Highlight the tile lowered or raised indirectly at the edge.
            if x == 1 {
                x = 0;
            }
            if y == 1 {
                y = 0;
            }
            return Err((ERR_EDGE, m.tile_xy(x, y)));
        }

        // Mark incident tiles that are involved in the terraforming, and store the height modification.
        self.add_dirty_around(tile);
        self.new_heights.insert(tile, height);

        let mut total = self.price;
        // Recurse to neighboured corners if the height difference is larger than 1.
        const DIRS: [(i32, i32); 4] = [(-1, 0), (0, 1), (1, 0), (0, -1)];
        for (dx, dy) in DIRS {
            // `AddTileIndexDiffCWrap`; tiles of the void border are changed too.
            let (nx, ny) = (m.tile_x(tile) as i32 + dx, m.tile_y(tile) as i32 + dy);
            if nx as u32 > m.max_x() || ny as u32 > m.max_y() {
                continue;
            }
            let neighbour = m.tile_xy(nx as u32, ny as u32);
            let r = self.height(neighbour);
            let mut height_diff = height - r;
            if height_diff.abs() > 1 {
                // Terraform the neighboured corner. The resulting height difference should be 1.
                height_diff += if height_diff < 0 { 1 } else { -1 };
                total = total.saturating_add(self.tile_height(neighbour, r + height_diff)?);
            }
        }
        Ok(total)
    }
}

/// `SLOPE_W`, `SLOPE_S`, `SLOPE_E` and `SLOPE_N`.
const SLOPE_W: u8 = 1;
const SLOPE_S: u8 = 2;
const SLOPE_E: u8 = 4;
const SLOPE_N: u8 = 8;

/// The model of `CmdTerraformLand` for the corners of `slope` of `tile`.
pub fn model(tile: TileIndex, slope: u8, dir_up: bool, height_limit: i32, freeform_edges: bool, price: i64) -> (Box<Terraformer>, TerraformResult) {
    let m = map();
    let mut ts = Box::new(Terraformer {
        dirty_tiles: BTreeSet::new(),
        new_heights: BTreeMap::new(),
        heights_list: Vec::new(),
        dirty_list: Vec::new(),
        height_limit,
        freeform_edges,
        price,
    });
    let direction = if dir_up { 1 } else { -1 };
    let size = m.size_x * m.size_y;
    let mut total = 0i64;
    for (corner, dx, dy) in [(SLOPE_W, 1, 0), (SLOPE_S, 1, 1), (SLOPE_E, 0, 1), (SLOPE_N, 0, 0)] {
        if slope & corner == 0 {
            continue;
        }
        let t = tile.wrapping_add(m.tile_xy(dx, dy));
        // The north corner is always on the map, the others may be past its end.
        if corner != SLOPE_N && t >= size {
            continue;
        }
        let h = m.tile_height(t) as i32 + direction;
        match ts.tile_height(t, h) {
            Ok(c) => total = total.saturating_add(c),
            Err((error, error_tile)) => return (ts, TerraformResult { error, error_tile, cost: 0 }),
        }
    }
    ts.heights_list = ts.new_heights.iter().map(|(&tile, &height)| TerraformHeight { tile, height }).collect();
    ts.dirty_list = ts.dirty_tiles.iter().copied().collect();
    (ts, TerraformResult { error: ERR_NONE, error_tile: INVALID_TILE, cost: total })
}

/// The C ABI of the terraform model.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// Run the model; the state must be freed with `rttd_terraform_free`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_terraform_model(
        tile: u32,
        slope: u8,
        dir_up: bool,
        height_limit: i32,
        freeform_edges: bool,
        price: i64,
        result: *mut TerraformResult,
    ) -> *mut Terraformer {
        let (ts, r) = model(tile, slope, dir_up, height_limit, freeform_edges, price);
        unsafe { *result = r };
        Box::into_raw(ts)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_terraform_free(ts: *mut Terraformer) {
        drop(unsafe { Box::from_raw(ts) });
    }

    /// `TerraformGetHeightOfTile`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_terraform_height(ts: *const Terraformer, tile: u32) -> i32 {
        unsafe { (*ts).height(tile) }
    }

    /// The tiles to check and redraw, in tile order.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_terraform_dirty(ts: *const Terraformer, len: *mut usize) -> *const u32 {
        let ts = unsafe { &*ts };
        unsafe { *len = ts.dirty_list.len() };
        ts.dirty_list.as_ptr()
    }

    /// The new heights, as (tile, height) pairs in tile order.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_terraform_heights(ts: *const Terraformer, len: *mut usize) -> *const TerraformHeight {
        let ts = unsafe { &*ts };
        unsafe { *len = ts.heights_list.len() };
        ts.heights_list.as_ptr()
    }
}
