/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the flooding of `src/water_cmd.cpp`: `GetFloodingBehaviour` and the decisions of `TileLoop_Water`
//! (which neighbours are flooded, when a tile stops flooding, when a tile dries up). The foundations of tiles,
//! flooding or drying up a tile, and the ambient sounds are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::tile::TileType;
use super::{MapState, TileIndex};

/// `FloodingBehaviour`.
pub const FLOOD_NONE: u8 = 0;
pub const FLOOD_ACTIVE: u8 = 1;
pub const FLOOD_PASSIVE: u8 = 2;
pub const FLOOD_DRY_OUT: u8 = 3;

/// `WaterClass::Sea`.
const WATER_CLASS_SEA: u8 = 0;
/// `RailGroundType::HalfTileWater`.
const RAIL_GROUND_HALF_TILE_WATER: u8 = 13;
/// `TreeGround::Shore`.
const TREE_GROUND_SHORE: u8 = 3;
/// `StationType::Dock` and `Buoy`.
const STATION_DOCK: u8 = 5;
const STATION_BUOY: u8 = 6;

/// `TileIndexDiffCByDir`, by `Direction`.
const DIR_OFFSETS: [(i32, i32); 8] = [(-1, -1), (-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1)];

/// `Direction` bits.
const N: u8 = 1 << 0;
const NE: u8 = 1 << 1;
const E: u8 = 1 << 2;
const SE: u8 = 1 << 3;
const S: u8 = 1 << 4;
const SW: u8 = 1 << 5;
const W: u8 = 1 << 6;
const NW: u8 = 1 << 7;

/// `_flood_from_dirs`: the directions from which a tile with a slope (without steep and halftile parts) floods.
const FLOOD_FROM_DIRS: [u8; 15] = [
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
];

/// `RemoveSteepSlope(RemoveHalftileSlope(slope))`.
fn plain_slope(slope: u8) -> u8 {
    slope & 0x0F
}

/// `IsSlopeWithOneCornerRaised`.
fn one_corner_raised(slope: u8) -> bool {
    matches!(slope, 1 | 2 | 4 | 8)
}

impl MapState {
    /// `GetFloodingBehaviour`.
    pub fn flooding_behaviour(&self, tile: TileIndex) -> u8 {
        match TileType::from_bits(self.tile_type(tile)) {
            Some(TileType::Water) if matches!(self.water_tile_type(tile), 1 | 5) => {
                // Coast: 'single-corner-raised' coast floods, other coast dries out.
                if one_corner_raised(self.tile_slope_z(tile).0) { FLOOD_ACTIVE } else { FLOOD_DRY_OUT }
            }
            Some(TileType::Water | TileType::Station | TileType::Industry | TileType::Object) => {
                if self.water_class(tile) == WATER_CLASS_SEA {
                    FLOOD_ACTIVE
                } else {
                    FLOOD_NONE
                }
            }
            Some(TileType::Railway) => {
                if self.base(tile).m4 & 0xF == RAIL_GROUND_HALF_TILE_WATER {
                    if one_corner_raised(self.tile_slope_z(tile).0) { FLOOD_ACTIVE } else { FLOOD_DRY_OUT }
                } else {
                    FLOOD_NONE
                }
            }
            Some(TileType::Trees) => {
                if self.tree_ground(tile) == TREE_GROUND_SHORE {
                    FLOOD_DRY_OUT
                } else {
                    FLOOD_NONE
                }
            }
            Some(TileType::Void) => FLOOD_ACTIVE,
            _ => FLOOD_NONE,
        }
    }

    /// `AddTileIndexDiffCWrap(tile, TileIndexDiffCByDir(dir))`.
    fn neighbour(&self, tile: TileIndex, dir: usize) -> Option<TileIndex> {
        let (dx, dy) = DIR_OFFSETS[dir];
        let x = self.tile_x(tile) as i32 + dx;
        let y = self.tile_y(tile) as i32 + dy;
        if x as u32 > self.max_x() || y as u32 > self.max_y() {
            return None;
        }
        Some(self.tile_xy(x as u32, y as u32))
    }
}

/// The C++ parts of the flooding.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FloodHost {
    /// `GetFoundationSlope(tile)`: the slope, and the height in `z`.
    pub foundation_slope: unsafe extern "C" fn(tile: u32, z: *mut i32) -> u8,
    /// `DoFloodTile`.
    pub flood: unsafe extern "C" fn(tile: u32),
    /// `DoDryUp`.
    pub dry_up: unsafe extern "C" fn(tile: u32),
}

fn map() -> &'static MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &*(&raw const super::rttd_map) }
}

/// The flooding part of `TileLoop_Water`, after the non flooding water tiles were skipped.
pub fn tile_loop_water(tile: TileIndex, h: &FloodHost) {
    match map().flooding_behaviour(tile) {
        FLOOD_ACTIVE => {
            let mut continue_flooding = false;
            for dir in 0..8 {
                let m = map();
                // Contrary to drying up, flooding does not consider void tiles.
                let Some(dest) = m.neighbour(tile, dir) else { continue };
                if !m.is_valid_tile(dest) {
                    continue;
                }
                // Do not try to flood water tiles: increases performance a lot.
                if m.is_tile_type(dest, TileType::Water) {
                    continue;
                }
                // Buoys and docks cannot be flooded, and when removed turn into flooding water.
                if m.is_tile_type(dest, TileType::Station) && matches!(m.station_type(dest), STATION_DOCK | STATION_BUOY) {
                    continue;
                }
                // This neighbour tile might be floodable later if the tile is cleared, so allow flooding to continue.
                continue_flooding = true;
                // Shore trees are the sign of a previous flood.
                if m.is_tile_type(dest, TileType::Trees) && m.tree_ground(dest) == TREE_GROUND_SHORE {
                    continue;
                }
                let mut z = 0;
                let slope = unsafe { (h.foundation_slope)(dest, &mut z) };
                if z > 0 {
                    continue;
                }
                // `ReverseDir(dir)`.
                let reverse = (dir + 4) % 8;
                if FLOOD_FROM_DIRS[plain_slope(slope) as usize] & (1 << reverse) == 0 {
                    continue;
                }
                unsafe { (h.flood)(dest) };
            }
            let m = map();
            if !continue_flooding && m.is_tile_type(tile, TileType::Water) {
                // `SetNonFloodingWaterTile(tile, true)`.
                // SAFETY: game loop thread only.
                unsafe { (*(&raw mut super::rttd_map)).base_mut(tile).m3 |= 1 };
            }
        }
        FLOOD_DRY_OUT => {
            let mut z = 0;
            let slope_here = plain_slope(unsafe { (h.foundation_slope)(tile, &mut z) });
            let dirs = FLOOD_FROM_DIRS[slope_here as usize];
            for dir in 0..8 {
                if dirs & (1 << dir) == 0 {
                    continue;
                }
                // Contrary to flooding, drying up does consider void tiles.
                let Some(dest) = map().neighbour(tile, dir) else { continue };
                let b = map().flooding_behaviour(dest);
                if b == FLOOD_ACTIVE || b == FLOOD_PASSIVE {
                    return;
                }
            }
            unsafe { (h.dry_up)(tile) };
        }
        _ => {}
    }
}

/// The C ABI of the flooding.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_flooding_behaviour(tile: u32) -> u8 {
        map().flooding_behaviour(tile)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_tile_loop_water(tile: u32, h: *const FloodHost) {
        tile_loop_water(tile, unsafe { &*h });
    }
}
