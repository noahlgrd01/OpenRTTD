/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the tile loop of rail tiles (`TileLoop_Rail` in `src/rail_cmd.cpp`): the ground under the tracks
//! (snow by the height of the highest track part, desert, grass and the fences towards houses, industries, roads,
//! objects, tunnels, bridges and other owners). Flooded halftiles, rail foundations, object types and redraws are
//! C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::tile::TileType;
use super::{MapState, TileIndex};

/// `RailGroundType`.
const GROUND_BARREN: u8 = 0;
const GROUND_GRASS: u8 = 1;
const GROUND_FENCE_NW: u8 = 2;
const GROUND_FENCE_SE: u8 = 3;
const GROUND_FENCE_SENW: u8 = 4;
const GROUND_FENCE_NE: u8 = 5;
const GROUND_FENCE_SW: u8 = 6;
const GROUND_FENCE_NESW: u8 = 7;
const GROUND_FENCE_VERT1: u8 = 8;
const GROUND_FENCE_VERT2: u8 = 9;
const GROUND_FENCE_HORIZ1: u8 = 10;
const GROUND_FENCE_HORIZ2: u8 = 11;
const GROUND_SNOW_OR_DESERT: u8 = 12;
const GROUND_HALF_TILE_WATER: u8 = 13;
const GROUND_HALF_TILE_SNOW: u8 = 14;

/// `LandscapeType`.
const LANDSCAPE_ARCTIC: u8 = 1;
const LANDSCAPE_TROPIC: u8 = 2;
/// `TropicZone::Desert`.
const TROPIC_DESERT: u8 = 1;
/// `SLOPE_STEEP`.
const SLOPE_STEEP: u8 = 0x10;

/// `Foundation`.
const FOUNDATION_NONE: u8 = 0;
const FOUNDATION_INCLINED_X: u8 = 2;
const FOUNDATION_INCLINED_Y: u8 = 3;
const FOUNDATION_STEEP_LOWER: u8 = 4;
const FOUNDATION_STEEP_BOTH: u8 = 5;
const FOUNDATION_HALF_TILE_END: u8 = 10;

/// The track bits on each edge (`TRACK_BIT_3WAY_NE`, `SE`, `SW`, `NW`).
const DIR_TO_TRACKBITS: [u8; 4] = [1 | 4 | 32, 2 | 8 | 32, 1 | 8 | 16, 2 | 4 | 16];
/// `TileIndexDiffCByDiagDir`.
const DIAGDIR_OFFSETS: [(i32, i32); 4] = [(-1, 0), (0, 1), (1, 0), (0, -1)];

/// The settings and C++ parts of the rail tile loop.
#[repr(C)]
pub struct RailLoopHost {
    /// `_settings_game.game_creation.landscape` and `GetSnowLine()`.
    pub landscape: u8,
    pub snow_line: u8,
    /// `TileLoop_Water`, for flooded halftiles.
    pub tile_loop_water: unsafe extern "C" fn(tile: u32),
    /// `GetRailFoundation(slope, tracks)`.
    pub rail_foundation: unsafe extern "C" fn(slope: u8, tracks: u8) -> u8,
    /// `IsObjectType(tile, OBJECT_OWNED_LAND)`.
    pub is_owned_land: unsafe extern "C" fn(tile: u32) -> bool,
    /// `MarkTileDirtyByTile`.
    pub mark_dirty: unsafe extern "C" fn(tile: u32),
}

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut super::rttd_map) }
}

/// `IsSlopeWithThreeCornersRaised`.
fn three_corners_raised(slope: u8) -> bool {
    slope & SLOPE_STEEP == 0 && matches!(slope & 0xF, 7 | 11 | 13 | 14)
}

/// The fenced ground for the fenced edges (a bit per `DiagDirection`).
fn fence_ground(fences: u8) -> u8 {
    const NE: u8 = 1;
    const SE: u8 = 2;
    const SW: u8 = 4;
    const NW: u8 = 8;
    match fences {
        0 => GROUND_GRASS,
        NE => GROUND_FENCE_NE,
        SE => GROUND_FENCE_SE,
        SW => GROUND_FENCE_SW,
        NW => GROUND_FENCE_NW,
        x if x == NE | SW => GROUND_FENCE_NESW,
        x if x == SE | NW => GROUND_FENCE_SENW,
        x if x == NE | SE => GROUND_FENCE_VERT1,
        x if x == NE | NW => GROUND_FENCE_HORIZ2,
        x if x == SE | SW => GROUND_FENCE_HORIZ1,
        x if x == SW | NW => GROUND_FENCE_VERT2,
        _ => unreachable!("fences on opposite and adjacent edges"),
    }
}

/// The snow or desert ground of a rail tile, if any.
fn snow_or_desert(m: &MapState, tile: TileIndex, h: &RailLoopHost) -> Option<u8> {
    match h.landscape {
        LANDSCAPE_ARCTIC => {
            let (slope, mut z) = m.tile_slope_z(tile);
            let mut half = false;
            // For non-flat track, use the lower part of the track; on a steep slope the track is on the upper part.
            if m.base(tile).m5 >> 6 <= 1 {
                let f = unsafe { (h.rail_foundation)(slope, m.base(tile).m5 & 0x3F) };
                match f {
                    // No foundation: is the track on the upper side of a three corners raised tile?
                    FOUNDATION_NONE => z += three_corners_raised(slope) as i32,
                    // Sloped track: on a steep slope?
                    FOUNDATION_INCLINED_X | FOUNDATION_INCLINED_Y => z += (slope & SLOPE_STEEP != 0) as i32,
                    // Only the lower part of a steep slope.
                    FOUNDATION_STEEP_LOWER => z += 1,
                    // On a steep slope the track is on the higher part.
                    _ => z += 1 + (slope & SLOPE_STEEP != 0) as i32,
                }
                half = (FOUNDATION_STEEP_BOTH..FOUNDATION_HALF_TILE_END).contains(&f);
            } else if slope != 0 {
                // A depot on a non-flat tile.
                z += 1;
            }
            // `z` is now the lowest part of the highest track bit.
            let snow_line = h.snow_line as i32;
            if z > snow_line {
                // Track on a non-continuous foundation: the lower part is not under snow.
                return Some(if half && z - snow_line == 1 { GROUND_HALF_TILE_SNOW } else { GROUND_SNOW_OR_DESERT });
            }
            None
        }
        LANDSCAPE_TROPIC if m.tropic_zone(tile) == TROPIC_DESERT => Some(GROUND_SNOW_OR_DESERT),
        _ => None,
    }
}

/// `TileLoop_Rail`.
pub fn tile_loop_rail(tile: TileIndex, h: &RailLoopHost) {
    let m = map();
    let old_ground = m.base(tile).m4 & 0xF;
    if old_ground == GROUND_HALF_TILE_WATER {
        unsafe { (h.tile_loop_water)(tile) };
        return;
    }

    let new_ground = match snow_or_desert(m, tile, h) {
        Some(g) => g,
        None => {
            // Wait until the bottom is green before adding fences.
            if m.base(tile).m5 >> 6 <= 1 && old_ground != GROUND_BARREN {
                let rail = m.base(tile).m5 & 0x3F;
                let owner = m.tile_owner(tile);
                let mut fences = 0;
                for (d, &(dx, dy)) in DIAGDIR_OFFSETS.iter().enumerate() {
                    // Track bit on this edge: no fence.
                    if rail & DIR_TO_TRACKBITS[d] != 0 {
                        continue;
                    }
                    // `tile + TileOffsByDiagDir(d)`.
                    let tile2 = tile.wrapping_add_signed(dx + dy * m.size_x as i32);
                    // Fences towards houses, industries, roads, objects other than owned land, tunnels and bridges,
                    // or tiles of other owners.
                    let fence = !m.is_valid_tile(tile2)
                        || m.is_tile_type(tile2, TileType::House)
                        || m.is_tile_type(tile2, TileType::Industry)
                        || m.is_tile_type(tile2, TileType::Road)
                        || (m.is_tile_type(tile2, TileType::Object) && !unsafe { (h.is_owned_land)(tile2) })
                        || m.is_tile_type(tile2, TileType::TunnelBridge)
                        || m.tile_owner(tile2) != owner;
                    if fence {
                        fences |= 1 << d;
                    }
                }
                fence_ground(fences)
            } else {
                GROUND_GRASS
            }
        }
    };

    if old_ground != new_ground {
        let m4 = &mut m.base_mut(tile).m4;
        *m4 = (*m4 & !0xF) | new_ground;
        unsafe { (h.mark_dirty)(tile) };
    }
}

/// The C ABI of the rail tile loop.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_tile_loop_rail(tile: u32, h: *const RailLoopHost) {
        tile_loop_rail(tile, unsafe { &*h });
    }
}
