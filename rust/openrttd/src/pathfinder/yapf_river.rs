/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the search of the river builder (`src/pathfinder/yapf/yapf_river_builder.cpp`): the course of a river
//! from its start to its end, over tiles where the river flows down, with a random cost per tile. Whether a river
//! flows down and the random numbers are C++ callbacks.

use super::yapf::{Node, Search, Yapf};
use crate::map::tile::DIAGDIR_OFFSETS;
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// The C++ side of the river builder.
#[repr(C)]
pub struct RiverHost {
    /// `RiverFlowsDown(begin, end)`.
    pub flows_down: unsafe extern "C" fn(begin: u32, end: u32) -> bool,
    /// `RandomRange(_settings_game.game_creation.river_route_random)`.
    pub random_cost: unsafe extern "C" fn() -> u32,
}

struct RiverSearch<'a> {
    h: &'a RiverHost,
    end_tile: TileIndex,
}

fn map() -> &'static MapState {
    unsafe { crate::map::map() }
}

/// `CYapfNodeKeyTrackDir` with an invalid trackdir: the tile identifies the node.
fn key(tile: TileIndex) -> u64 {
    (tile as u64) << 4 | 0x0F
}

impl Search<TileIndex> for RiverSearch<'_> {
    fn detect_destination(&mut self, y: &Yapf<TileIndex>, n: u32) -> bool {
        y.node(n).data == self.end_tile
    }

    fn follow_node(&mut self, y: &mut Yapf<TileIndex>, old: u32) {
        let m = map();
        let o = *y.node(old);
        for (dx, dy) in DIAGDIR_OFFSETS {
            let t = o.data.wrapping_add((dy * m.size_x as i32 + dx) as u32);
            if !m.is_valid_tile(t) || !unsafe { (self.h.flows_down)(o.data, t) } {
                continue;
            }
            let mut n = Node::new(key(t), Some(old), true, t);
            /* PfCalcCost */
            n.cost = o.cost.wrapping_add(1).wrapping_add(unsafe { (self.h.random_cost)() } as i32);
            /* PfCalcEstimate */
            n.estimate = n.cost + m.distance_manhattan(self.end_tile, t) as i32;
            y.add_new_node(n);
        }
    }
}

/// The course of a river from `start_tile` to `end_tile`, from the end; empty when none was found.
///
/// # Safety
/// The callbacks must be valid.
pub unsafe fn find_river(h: &RiverHost, start_tile: TileIndex, end_tile: TileIndex, max_search_nodes: i32) -> Vec<TileIndex> {
    let mut y: Yapf<TileIndex> = Yapf::new(max_search_nodes);
    y.add_startup_node(Node::new(key(start_tile), None, false, start_tile));
    let mut s = RiverSearch { h, end_tile };
    if !y.find_path(&mut s) {
        return Vec::new();
    }
    let mut path = Vec::new();
    let mut node = y.best_node();
    while let Some(n) = node {
        path.push(y.node(n).data);
        node = y.node(n).parent;
    }
    path
}

pub mod ffi {
    use super::*;

    /// `visit(ctx, tile)` for each tile of the river course, from the end; false when no course was found.
    ///
    /// # Safety
    /// `h` and `visit` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_river_find_path(
        h: *const RiverHost,
        start_tile: u32,
        end_tile: u32,
        max_search_nodes: i32,
        visit: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
        ctx: *mut c_void,
    ) -> bool {
        let path = unsafe { find_river(&*h, start_tile, end_tile, max_search_nodes) };
        for &t in &path {
            unsafe { visit(ctx, t) };
        }
        !path.is_empty()
    }
}
