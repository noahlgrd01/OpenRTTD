/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the farm fields of `src/industry_cmd.cpp`: `PlantRandomFarmField`, `PlantFarmField`,
//! `IsSuitableForFarmField`, `SetupFarmFieldFence` and `MakeField` (`src/clear_map.h`), on the map. Redrawing the
//! tiles is a C++ callback.

#![allow(clippy::deref_addrof)]

use crate::core::random::{Randomizer, chance16i};
use crate::map::tile::TileType;
use crate::map::{MapState, TileExtended, TileIndex};

/// `INVALID_TILE`.
const INVALID_TILE: TileIndex = 0xFFFF_FFFF;
/// `OWNER_NONE`.
const OWNER_NONE: u8 = 0x10;
/// `ClearGround`.
const CLEAR_ROUGH: u8 = 1;
const CLEAR_FIELDS: u8 = 3;
const CLEAR_DESERT: u8 = 5;
/// `TreeGround`.
const TREE_ROUGH: u8 = 1;
const TREE_SHORE: u8 = 3;
/// `LandscapeType`.
const LANDSCAPE_ARCTIC: u8 = 1;
const LANDSCAPE_TROPIC: u8 = 2;
/// `_plantfarmfield_type`: fence types of temperate fields.
const PLANT_FARM_FIELD_TYPE: [u8; 16] = [1, 1, 1, 1, 1, 3, 3, 4, 4, 4, 5, 5, 5, 6, 6, 6];

/// The environment of the farm fields.
#[repr(C)]
pub struct FieldEnv {
    /// `_settings_game.game_creation.landscape`.
    pub landscape: u8,
    /// `GetSnowLine()`.
    pub snow_line: u8,
    /// `_settings_game.construction.freeform_edges`.
    pub freeform_edges: bool,
    /// `MarkTileDirtyByTile`.
    pub mark_dirty: unsafe extern "C" fn(tile: u32),
}

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

fn is_fields(m: &MapState, t: TileIndex) -> bool {
    m.is_tile_type(t, TileType::Clear) && m.clear_ground(t) == CLEAR_FIELDS
}

/// `IsSuitableForFarmField`.
fn suitable(m: &MapState, t: TileIndex, allow_fields: bool, allow_rough: bool) -> bool {
    match TileType::from_bits(m.tile_type(t)) {
        Some(TileType::Clear) => {
            if m.is_snow_tile(t) {
                return false;
            }
            match m.clear_ground(t) {
                CLEAR_DESERT => false,
                CLEAR_ROUGH => allow_rough,
                CLEAR_FIELDS => allow_fields,
                _ => true,
            }
        }
        Some(TileType::Trees) => {
            let g = m.tree_ground(t);
            g != TREE_SHORE && (allow_rough || g != TREE_ROUGH)
        }
        _ => false,
    }
}

/// `MakeField`.
fn make_field(m: &mut MapState, t: TileIndex, field_type: u8, industry: u16) {
    let b = m.base_mut(t);
    b.type_ = (b.type_ & 0x0F) | ((TileType::Clear as u8) << 4);
    b.m1 = OWNER_NONE;
    b.m2 = industry;
    b.m3 = field_type;
    b.m4 = 0;
    b.m5 = (CLEAR_FIELDS << 2) | 3;
    let e = m.ext_mut(t);
    *e = TileExtended { m6: e.m6 & 3, m7: 0, m8: 0 };
}

/// `SetupFarmFieldFence`: fences along a side of a field.
fn setup_fence(m: &mut MapState, mut tile: TileIndex, size: u32, fence_type: u8, side: usize, random: &mut Randomizer) {
    let sx = m.size_x;
    // Along the other axis of the side, and towards the side.
    let diff: u32 = if side % 2 == 0 { sx } else { 1 };
    let neighbour_diff: u32 = match side {
        0 => u32::MAX,
        1 => sx,
        2 => 1,
        _ => sx.wrapping_neg(),
    };
    let mask = m.size_x * m.size_y - 1;
    for _ in 0..size {
        tile &= mask;
        if is_fields(m, tile) {
            let neighbour = tile.wrapping_add(neighbour_diff);
            // Add a fence unless the neighbouring tile already has one in the same position.
            if !is_fields(m, neighbour) || m.fence(neighbour, (side + 2) % 4) == 0 {
                let mut or = fence_type;
                if or == 1 && chance16i(1, 7, random.next()) {
                    or = 2;
                }
                m.set_fence(tile, side, or);
            }
        }
        tile = tile.wrapping_add(diff);
    }
}

/// `PlantFarmField`: a field of fields around `tile` for an industry.
pub fn plant_farm_field(tile: TileIndex, industry: u16, env: &FieldEnv, random: &mut Randomizer) {
    let m = map();
    if env.landscape == LANDSCAPE_ARCTIC && m.tile_slope_z(tile).1 + 2 >= env.snow_line as i32 {
        return;
    }

    // Determine field size.
    let mut r = (random.next() & 0x303) + 0x404;
    if env.landscape == LANDSCAPE_ARCTIC {
        r += 0x404;
    }
    let size_x = r & 0xFF;
    let size_y = (r >> 8) & 0xFF;

    let (tx, ty) = (m.tile_x(tile), m.tile_y(tile));
    let start = tile.wrapping_sub(m.tile_xy(tx.min(size_x / 2), ty.min(size_y / 2)));
    // `ClampToMap`.
    let w = size_x.min(m.size_x - m.tile_x(start));
    let h = size_y.min(m.size_y - m.tile_y(start));
    if w == 0 || h == 0 {
        return;
    }
    let log_x = m.size_x.trailing_zeros();
    let area = |x: u32, y: u32| start + ((y << log_x) + x);

    // Check the amount of bad tiles.
    let mut count = 0;
    for y in 0..h {
        for x in 0..w {
            count += suitable(m, area(x, y), false, false) as u32;
        }
    }
    if count * 2 < w * h {
        return;
    }

    // Determine type of field.
    let r = random.next();
    let counter = ((r >> 5) & 7) as u8;
    let field_type = ((((r >> 8) & 0xFF) * 9) >> 8) as u8;

    // Make field.
    for y in 0..h {
        for x in 0..w {
            let t = area(x, y);
            if suitable(m, t, true, true) {
                make_field(m, t, field_type, industry);
                m.set_clear_counter(t, counter);
                unsafe { (env.mark_dirty)(t) };
            }
        }
    }

    let fence_type =
        if env.landscape != LANDSCAPE_ARCTIC && env.landscape != LANDSCAPE_TROPIC { PLANT_FARM_FIELD_TYPE[(random.next() & 0xF) as usize] } else { 3 };
    setup_fence(m, start, h, fence_type, 0, random);
    setup_fence(m, start, w, fence_type, 3, random);
    setup_fence(m, start + (w - 1), h, fence_type, 2, random);
    setup_fence(m, start + m.tile_xy(0, h - 1), w, fence_type, 1, random);
}

/// `PlantRandomFarmField`: a field at a random place around an industry.
pub fn plant_random_farm_field(location: TileIndex, w: u16, h: u16, industry: u16, env: &FieldEnv, random: &mut Randomizer) {
    let x = (w / 2) as i32 + (random.next() % 31) as i32 - 16;
    let y = (h / 2) as i32 + (random.next() % 31) as i32 - 16;
    let tile = map().tile_add_wrap(location, x, y, env.freeform_edges);
    if tile != INVALID_TILE {
        plant_farm_field(tile, industry, env, random);
    }
}

/// The C ABI of the farm fields.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_plant_farm_field(tile: u32, industry: u16, env: *const FieldEnv, random: *mut Randomizer) {
        plant_farm_field(tile, industry, unsafe { &*env }, unsafe { &mut *random });
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_plant_random_farm_field(location: u32, w: u16, h: u16, industry: u16, env: *const FieldEnv, random: *mut Randomizer) {
        plant_random_farm_field(location, w, h, industry, unsafe { &*env }, unsafe { &mut *random });
    }
}
