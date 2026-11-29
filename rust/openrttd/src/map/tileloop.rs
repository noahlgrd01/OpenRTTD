/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `RunTileLoop` (`src/landscape.cpp`): every tick, a part of the map is updated, in a pseudo random
//! order given by a Galois LFSR, so every tile is updated every 256 ticks. Clear and tree tiles are handled in
//! Rust; the other tile types are handed to their C++ `tile_loop_proc`.

use super::clear::{ClearLoopEnv, tile_loop_clear};
use super::tile::TileType;
use super::trees::{TreeLoopEnv, tile_loop_trees};
use super::{MIN_MAP_SIZE_BITS, MapState, TileIndex};

/// log2 of the number of ticks between two updates of a tile (`TILE_UPDATE_FREQUENCY_LOG`).
pub const TILE_UPDATE_FREQUENCY_LOG: u32 = 8;

/// Maximal length LFSR feedback terms, from 12 bits (64x64 maps) to 24 bits (4096x4096 maps).
const FEEDBACKS: [u32; 13] = [0xD8F, 0x1296, 0x2496, 0x4357, 0x8679, 0x1030E, 0x206CD, 0x403FE, 0x807B8, 0x1004B2, 0x2006A8, 0x4004B2, 0x800B87];

/// Next tile of the LFSR sequence.
#[inline]
fn next_tile(tile: TileIndex, feedback: u32) -> TileIndex {
    (tile >> 1) ^ ((-((tile & 1) as i32)) as u32 & feedback)
}

/// Update the next batch of tiles, starting at `tile`; returns the tile to start at next time.
pub fn run_tile_loop(
    m: &mut MapState,
    mut tile: TileIndex,
    tick_counter: u64,
    clear: &ClearLoopEnv,
    trees: &TreeLoopEnv,
    other: &mut dyn FnMut(TileIndex),
) -> TileIndex {
    let feedback = FEEDBACKS[(m.log_x + m.log_y - 2 * MIN_MAP_SIZE_BITS) as usize];
    let mut count: u32 = 1 << (m.log_x + m.log_y - TILE_UPDATE_FREQUENCY_LOG);
    debug_assert!(tile != 0, "the LFSR cannot have a zeroed state");

    let mut dispatch = |m: &mut MapState, t: TileIndex| match TileType::from_bits(m.tile_type(t)) {
        Some(TileType::Clear) => tile_loop_clear(m, clear, t),
        Some(TileType::Trees) => tile_loop_trees(m, trees, t),
        _ => other(t),
    };

    // Tile 0 is never reached by the LFSR: update it every TILE_UPDATE_FREQUENCY ticks.
    if tick_counter % (1 << TILE_UPDATE_FREQUENCY_LOG) == 0 {
        dispatch(m, 0);
        count -= 1;
    }
    while count > 0 {
        count -= 1;
        dispatch(m, tile);
        tile = next_tile(tile, feedback);
    }
    tile
}

pub mod ffi {
    use super::{ClearLoopEnv, TreeLoopEnv, run_tile_loop};
    use crate::map::rttd_map;

    /// `RunTileLoop`; `other(tile)` runs the C++ tile loop of tiles that are neither clear nor trees.
    ///
    /// # Safety
    /// The environments must be valid; called from the game loop thread.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_run_tile_loop(
        tile: u32,
        tick_counter: u64,
        clear: *const ClearLoopEnv,
        trees: *const TreeLoopEnv,
        other: extern "C" fn(u32),
    ) -> u32 {
        #[allow(clippy::deref_addrof)]
        let m = unsafe { &mut *(&raw mut rttd_map) };
        unsafe { run_tile_loop(m, tile, tick_counter, &*clear, &*trees, &mut |t| other(t)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfsr_visits_every_tile_once() {
        // The C++ sequence: all tiles but 0, exactly once per 256 ticks.
        for (lx, ly) in [(6u32, 6u32), (8, 7), (10, 10)] {
            let feedback = FEEDBACKS[(lx + ly - 2 * MIN_MAP_SIZE_BITS) as usize];
            let size = 1u32 << (lx + ly);
            let mut seen = vec![false; size as usize];
            let mut tile = 1u32;
            for _ in 0..size - 1 {
                assert!(!seen[tile as usize]);
                seen[tile as usize] = true;
                tile = next_tile(tile, feedback);
            }
            assert_eq!(tile, 1);
            assert!(!seen[0]);
        }
    }
}
