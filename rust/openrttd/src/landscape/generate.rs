/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Map based steps of the landscape generation: `FixSlopes` (heightmap.cpp), `ConvertGroundTilesIntoWaterTiles`
//! (water_cmd.cpp), and `CalculateCoverageLine` and the desert/rainforest zones of `CreateDesertOrRainForest`
//! (landscape.cpp).

// `(*(&raw mut rttd_map))` is the required way to access a `static mut` without creating a reference to it.
#![allow(clippy::deref_addrof)]

use crate::core::random::{Randomizer, scale_to_limit};
use crate::map::clear::ground;
use crate::map::tile::{TileType, slope, tropic_zone, water_class};
use crate::map::{INVALID_TILE, MapState, TileIndex};

include!(concat!(env!("OUT_DIR"), "/genland.rs"));

/// `MAX_TILE_HEIGHT`.
const MAX_TILE_HEIGHT: u32 = 255;
/// `OWNER_WATER`.
const OWNER_WATER: u8 = 0x11;
/// `WaterTileType` values.
const WATER_TILE_CLEAR: u8 = 0;
const WATER_TILE_COAST: u8 = 1;

/// Offsets of the neighbour in each direction N, NE, E, SE, S, SW, W, NW (`_tileoffs_by_dir`).
const DIR_OFFSETS: [(i32, i32); 8] = [(-1, -1), (-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1)];

/// Directions from which a tile with a given (non steep) slope can be flooded (`_flood_from_dirs`), as
/// bitsets of `Direction`.
const FLOOD_FROM_DIRS: [u8; 15] = {
    const N: u8 = 1 << 0;
    const NE: u8 = 1 << 1;
    const E: u8 = 1 << 2;
    const SE: u8 = 1 << 3;
    const S: u8 = 1 << 4;
    const SW: u8 = 1 << 5;
    const W: u8 = 1 << 6;
    const NW: u8 = 1 << 7;
    [
        NW | SW | SE | NE, // SLOPE_FLAT
        NE | SE,           // SLOPE_W
        NW | NE,           // SLOPE_S
        NE,                // SLOPE_SW
        NW | SW,           // SLOPE_E
        0,                 // SLOPE_EW
        NW,                // SLOPE_SE
        N | NW | NE,       // SLOPE_WSE, SLOPE_STEEP_S
        SW | SE,           // SLOPE_N
        SE,                // SLOPE_NW
        0,                 // SLOPE_NS
        E | NE | SE,       // SLOPE_NWS, SLOPE_STEEP_W
        SW,                // SLOPE_NE
        S | SW | SE,       // SLOPE_ENW, SLOPE_STEEP_N
        W | SW | NW,       // SLOPE_SEN, SLOPE_STEEP_E
    ]
};

impl MapState {
    /// `SetTileHeight`.
    pub fn set_tile_height(&mut self, t: TileIndex, h: u8) {
        self.base_mut(t).height = h;
    }

    /// `SetTropicZone`.
    pub fn set_tropic_zone(&mut self, t: TileIndex, zone: u8) {
        let b = self.base_mut(t);
        b.type_ = (b.type_ & !3) | (zone & 3);
    }

    /// `IsInnerTile`: not on the map border (nor on the north border with freeform edges).
    pub fn is_inner_tile(&self, t: TileIndex, freeform_edges: bool) -> bool {
        let (x, y) = (self.tile_x(t), self.tile_y(t));
        x < self.max_x() && y < self.max_y() && ((x > 0 && y > 0) || !freeform_edges)
    }

    /// `AddTileIndexDiffCWrap`: tile at an offset, or `INVALID_TILE` outside the map.
    pub fn add_tile_index_diff_wrap(&self, t: TileIndex, (dx, dy): (i32, i32)) -> TileIndex {
        let x = self.tile_x(t) as i32 + dx;
        let y = self.tile_y(t) as i32 + dy;
        if x as u32 >= self.size_x || y as u32 >= self.size_y {
            return INVALID_TILE;
        }
        self.tile_xy(x as u32, y as u32)
    }

    /// `MakeWater` with owner water and sea class (`MakeSea`), or `MakeShore`.
    fn make_sea_or_shore(&mut self, t: TileIndex, shore: bool) {
        let b = self.base_mut(t);
        b.type_ = (b.type_ & 0x0F) | ((TileType::Water as u8) << 4);
        // Owner, water class sea, no docking tile.
        b.m1 = OWNER_WATER | (water_class::SEA << 5);
        b.m2 = 0;
        b.m3 = 0;
        b.m4 = 0;
        b.m5 = (if shore { WATER_TILE_COAST } else { WATER_TILE_CLEAR }) << 4;
        let e = self.ext_mut(t);
        e.m6 &= 0x03;
        e.m7 = 0;
        e.m8 = 0;
    }

    /// `MakeSea`.
    pub fn make_sea(&mut self, t: TileIndex) {
        self.make_sea_or_shore(t, false);
    }

    /// `MakeShore` (without rocks).
    pub fn make_shore(&mut self, t: TileIndex) {
        self.make_sea_or_shore(t, true);
    }
}

/// `IsSlopeWithOneCornerRaised`.
fn one_corner_raised(s: u8) -> bool {
    matches!(s, slope::W | slope::S | slope::E | slope::N)
}

/// `FixSlopes`: limit height differences to one level, turning some changed tiles into rocks.
pub fn fix_slopes(m: &mut MapState, random: &mut Randomizer, max_height: u8, freeform_edges: bool) {
    let (width, height) = (m.size_x as i32, m.size_y as i32);
    let mut fix = |m: &mut MapState, col: i32, row: i32, neighbours: [Option<(i32, i32)>; 2]| {
        let mut current = MAX_TILE_HEIGHT as u8;
        if let Some((c, r)) = neighbours[0] {
            current = m.tile_height(m.tile_xy(c as u32, r as u32)) as u8;
        }
        if let Some((c, r)) = neighbours[1] {
            let h = m.tile_height(m.tile_xy(c as u32, r as u32)) as u8;
            if h < current {
                current = h;
            }
        }
        let t = m.tile_xy(col as u32, row as u32);
        if m.tile_height(t) >= current as u32 + 2 {
            m.set_tile_height(t, current + 1);
            // More likely at higher altitude, the changed tile turns into rocks.
            if m.is_inner_tile(t, freeform_edges) && scale_to_limit(random.next(), max_height as u32) <= current as u32 {
                m.make_clear(t, ground::ROCKS, 3);
            }
        }
    };

    // Top and left edge.
    for row in 0..height {
        for col in 0..width {
            fix(m, col, row, [(col != 0).then_some((col - 1, row)), (row != 0).then_some((col, row - 1))]);
        }
    }
    // Bottom and right edge.
    for row in (0..height).rev() {
        for col in (0..width).rev() {
            fix(m, col, row, [(col != width - 1).then_some((col + 1, row)), (row != height - 1).then_some((col, row + 1))]);
        }
    }
}

/// `ConvertGroundTilesIntoWaterTiles`: clear tiles at height 0 become sea, or shore when sloped.
pub fn convert_ground_tiles_into_water_tiles(m: &mut MapState) {
    for t in 0..m.size {
        let (s, z) = m.tile_slope_z(t);
        if !m.is_tile_type(t, TileType::Clear) || z != 0 {
            continue;
        }
        match s {
            slope::FLAT => m.make_sea(t),
            slope::N | slope::E | slope::S | slope::W => m.make_shore(t),
            _ => {
                let dirs = FLOOD_FROM_DIRS[(s & !slope::STEEP) as usize];
                for (dir, &(dx, dy)) in DIR_OFFSETS.iter().enumerate() {
                    if dirs & (1 << dir) == 0 {
                        continue;
                    }
                    let dest = t.wrapping_add((dy * m.size_x as i32 + dx) as u32);
                    if dest >= m.size {
                        continue;
                    }
                    let slope_dest = m.tile_slope_z(dest).0 & !slope::STEEP;
                    if slope_dest == slope::FLAT || one_corner_raised(slope_dest) || m.is_tile_type(dest, TileType::Void) {
                        m.make_shore(t);
                        break;
                    }
                }
            }
        }
    }
}

/// `CalculateCoverageLine`: height above which `coverage` percent of the land is.
pub fn coverage_line(m: &MapState, coverage: u32, edge_multiplier: u32) -> u32 {
    let mut histogram = [0i32; MAX_TILE_HEIGHT as usize + 1];
    let mut edge_histogram = [0i32; MAX_TILE_HEIGHT as usize + 1];
    for t in 0..m.size {
        let h = m.tile_height(t) as usize;
        histogram[h] += 1;
        if edge_multiplier != 0 {
            for &d in &crate::map::tile::DIAGDIR_OFFSETS {
                let n = m.add_tile_index_diff_wrap(t, d);
                if m.is_valid_tile(n) && (m.tile_height(n) as usize) < h {
                    edge_histogram[h] += 1;
                }
            }
        }
    }

    // The land is the map minus the first (sea) layer.
    let land_tiles = m.size - histogram[0] as u32;
    let mut best_score = land_tiles as i32;
    let goal_tiles = (land_tiles.wrapping_mul(coverage) / 100) as i32;

    let mut best_h = MAX_TILE_HEIGHT;
    let mut current_tiles = 0i32;
    for h in (1..=MAX_TILE_HEIGHT).rev() {
        current_tiles += histogram[h as usize];
        let mut score = goal_tiles - current_tiles;
        // Tropic grows from water and mountains into the desert.
        if edge_multiplier != 0 && h > 1 {
            score -= edge_histogram[1] * edge_multiplier as i32;
            score -= edge_histogram[h as usize] * edge_multiplier as i32;
        }
        if score.abs() < best_score.abs() {
            best_score = score;
            best_h = h;
        }
    }
    best_h
}

/// First pass of `CreateDesertOrRainForest`: desert zone where the surroundings are low and dry. `progress`
/// is called every quarter of the map and returns false to abort.
pub fn make_desert_zones(m: &mut MapState, desert_tropic_line: u32, mut progress: impl FnMut() -> bool) -> bool {
    let update_freq = m.size / 4;
    for t in 0..m.size {
        if t % update_freq == 0 && !progress() {
            return false;
        }
        if !m.is_valid_tile(t) {
            continue;
        }
        let allows_desert = MAKE_DESERT_OR_RAINFOREST_DATA.iter().all(|&d| {
            let n = m.add_tile_index_diff_wrap(t, d);
            n == INVALID_TILE || (m.tile_height(n) < desert_tropic_line && !m.is_tile_type(n, TileType::Water))
        });
        if allows_desert {
            m.set_tropic_zone(t, tropic_zone::DESERT);
        }
    }
    true
}

/// Last pass of `CreateDesertOrRainForest`: rainforest zone where no desert ground is around.
pub fn make_rainforest_zones(m: &mut MapState, mut progress: impl FnMut() -> bool) -> bool {
    let update_freq = m.size / 4;
    for t in 0..m.size {
        if t % update_freq == 0 && !progress() {
            return false;
        }
        if !m.is_valid_tile(t) {
            continue;
        }
        let allows_rainforest = MAKE_DESERT_OR_RAINFOREST_DATA.iter().all(|&d| {
            let n = m.add_tile_index_diff_wrap(t, d);
            n == INVALID_TILE || !m.is_tile_type(n, TileType::Clear) || m.clear_ground(n) != ground::DESERT
        });
        if allows_rainforest {
            m.set_tropic_zone(t, tropic_zone::RAINFOREST);
        }
    }
    true
}

pub mod ffi {
    use super::*;
    use crate::map::{map, rttd_map};
    use std::ffi::c_void;

    /// # Safety
    /// `random` must be valid; called from the world generation thread, which owns the map.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fix_slopes(random: *mut Randomizer, max_height: u8, freeform_edges: bool) {
        unsafe { fix_slopes(&mut *(&raw mut rttd_map), &mut *random, max_height, freeform_edges) }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_convert_ground_tiles_into_water_tiles() {
        // SAFETY: called from the world generation thread, which owns the map.
        unsafe { convert_ground_tiles_into_water_tiles(&mut *(&raw mut rttd_map)) }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_coverage_line(coverage: u32, edge_multiplier: u32) -> u32 {
        // SAFETY: read-only map access.
        unsafe { coverage_line(map(), coverage, edge_multiplier) }
    }

    /// Desert zones (`rainforest` false) or rainforest zones (true); returns false when aborted.
    ///
    /// # Safety
    /// `progress` follows its contract; called from the world generation thread, which owns the map.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_make_tropic_zones(
        rainforest: bool,
        desert_tropic_line: u32,
        progress: unsafe extern "C" fn(*mut c_void) -> bool,
        ctx: *mut c_void,
    ) -> bool {
        unsafe {
            let m = &mut *(&raw mut rttd_map);
            if rainforest { make_rainforest_zones(m, || progress(ctx)) } else { make_desert_zones(m, desert_tropic_line, || progress(ctx)) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_map() -> MapState {
        let mut m = MapState::empty();
        m.allocate(64, 64).unwrap();
        for t in 0..m.size {
            m.make_clear(t, ground::GRASS, 3);
            m.set_tile_height(t, 1);
        }
        m
    }

    #[test]
    fn slopes_are_fixed() {
        let mut m = flat_map();
        let t = m.tile_xy(20, 20);
        m.set_tile_height(t, 9);
        fix_slopes(&mut m, &mut Randomizer::with_seed(3), 30, true);
        assert_eq!(m.tile_height(t), 2);
    }

    #[test]
    fn water_and_coverage() {
        let mut m = flat_map();
        // A hole at height 0: the flat bottom becomes sea, its slopes shore.
        for (x, y) in [(10, 10), (11, 10), (10, 11), (11, 11)] {
            let t = m.tile_xy(x, y);
            m.set_tile_height(t, 0);
        }
        convert_ground_tiles_into_water_tiles(&mut m);
        assert!(m.is_tile_type(m.tile_xy(10, 10), TileType::Water));
        assert_eq!(m.water_tile_type(m.tile_xy(10, 10)), WATER_TILE_CLEAR);
        assert_eq!(m.water_tile_type(m.tile_xy(9, 9)), WATER_TILE_COAST);
        assert!(m.is_tile_type(m.tile_xy(30, 30), TileType::Clear));
        assert_eq!(coverage_line(&m, 50, 0), 255); // flat land: no height level improves the score
        assert_eq!(MAKE_DESERT_OR_RAINFOREST_DATA.len(), 149);
    }

    #[test]
    fn tropic_zones() {
        let mut m = flat_map();
        assert!(make_desert_zones(&mut m, 5, || true));
        assert_eq!(m.tropic_zone(m.tile_xy(30, 30)), tropic_zone::DESERT);
        for t in 0..m.size {
            m.set_clear_ground_density(t, ground::DESERT, 3);
        }
        let t = m.tile_xy(30, 30);
        assert!(make_rainforest_zones(&mut m, || true));
        assert_eq!(m.tropic_zone(t), tropic_zone::DESERT);
        assert!(!make_desert_zones(&mut m, 5, || false));
    }
}
