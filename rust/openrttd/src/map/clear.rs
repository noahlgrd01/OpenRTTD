/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/clear_map.h` and of the tile loop of clear tiles in `src/clear_cmd.cpp` (grass growth,
//! snow, desert and farm fields).

use super::tile::{OWNER_NONE, TileType, tropic_zone, water_class};
use super::{MapState, TileBase, TileExtended, TileIndex};
use crate::core::random::Randomizer;

/// Ground of a clear tile (`ClearGround`).
pub mod ground {
    pub const GRASS: u8 = 0;
    pub const ROUGH: u8 = 1;
    pub const ROCKS: u8 = 2;
    pub const FIELDS: u8 = 3;
    pub const DESERT: u8 = 5;
}

/// `IndustryID::Invalid()`.
const INVALID_INDUSTRY: u16 = 0xFFFF;

/// `LandscapeType` values.
pub mod landscape {
    pub const TEMPERATE: u8 = 0;
    pub const ARCTIC: u8 = 1;
    pub const TROPIC: u8 = 2;
    pub const TOYLAND: u8 = 3;
}

impl MapState {
    fn base_mut(&mut self, t: TileIndex) -> &mut TileBase {
        assert!(t < self.size);
        // SAFETY: `t` is on the map, whose array has `size` elements.
        unsafe { &mut *self.base_tiles.add(t as usize) }
    }

    fn ext_mut(&mut self, t: TileIndex) -> &mut TileExtended {
        assert!(t < self.size);
        // SAFETY: as above.
        unsafe { &mut *self.extended_tiles.add(t as usize) }
    }

    /// `IsSnowTile`.
    pub fn is_snow_tile(&self, t: TileIndex) -> bool {
        self.base(t).m3 & (1 << 4) != 0
    }

    /// `GetClearGround`.
    pub fn clear_ground(&self, t: TileIndex) -> u8 {
        (self.base(t).m5 >> 2) & 7
    }

    /// `GetClearDensity`.
    pub fn clear_density(&self, t: TileIndex) -> u8 {
        self.base(t).m5 & 3
    }

    /// `AddClearDensity`: plain addition on m5, like the C++ code.
    pub fn add_clear_density(&mut self, t: TileIndex, d: i32) {
        let m5 = &mut self.base_mut(t).m5;
        *m5 = (*m5 as i32 + d) as u8;
    }

    /// `SetClearDensity`.
    pub fn set_clear_density(&mut self, t: TileIndex, d: u8) {
        let m5 = &mut self.base_mut(t).m5;
        *m5 = (*m5 & !3) | (d & 3);
    }

    /// `GetClearCounter`.
    pub fn clear_counter(&self, t: TileIndex) -> u8 {
        self.base(t).m5 >> 5
    }

    /// `AddClearCounter`.
    pub fn add_clear_counter(&mut self, t: TileIndex, c: i32) {
        let m5 = &mut self.base_mut(t).m5;
        *m5 = (*m5 as i32 + (c << 5)) as u8;
    }

    /// `SetClearCounter`.
    pub fn set_clear_counter(&mut self, t: TileIndex, c: u8) {
        let m5 = &mut self.base_mut(t).m5;
        *m5 = (*m5 & 0x1F) | ((c & 7) << 5);
    }

    /// `SetClearGroundDensity` (also resets the counter).
    pub fn set_clear_ground_density(&mut self, t: TileIndex, g: u8, density: u8) {
        self.base_mut(t).m5 = (g << 2) | density;
    }

    /// `GetFieldType`.
    pub fn field_type(&self, t: TileIndex) -> u8 {
        self.base(t).m3 & 0xF
    }

    /// `SetFieldType`.
    pub fn set_field_type(&mut self, t: TileIndex, f: u8) {
        let m3 = &mut self.base_mut(t).m3;
        *m3 = (*m3 & !0xF) | (f & 0xF);
    }

    /// `GetIndustryIndexOfField`.
    pub fn industry_index_of_field(&self, t: TileIndex) -> u16 {
        self.base(t).m2
    }

    /// `GetFence`; `dir` is a `DiagDirection` (NE, SE, SW, NW).
    pub fn fence(&self, t: TileIndex, dir: usize) -> u8 {
        let b = self.base(t);
        match dir {
            0 => (b.m3 >> 5) & 7,
            1 => (b.m4 >> 2) & 7,
            2 => (b.m4 >> 5) & 7,
            3 => (self.extended_tiles()[t as usize].m6 >> 2) & 7,
            _ => unreachable!("invalid direction"),
        }
    }

    /// `SetFence`.
    pub fn set_fence(&mut self, t: TileIndex, dir: usize, h: u8) {
        let set = |v: &mut u8, shift: u8| *v = (*v & !(7 << shift)) | ((h & 7) << shift);
        match dir {
            0 => set(&mut self.base_mut(t).m3, 5),
            1 => set(&mut self.base_mut(t).m4, 2),
            2 => set(&mut self.base_mut(t).m4, 5),
            3 => set(&mut self.ext_mut(t).m6, 2),
            _ => unreachable!("invalid direction"),
        }
    }

    /// `MakeClear`.
    pub fn make_clear(&mut self, t: TileIndex, g: u8, density: u8) {
        let b = self.base_mut(t);
        b.type_ = (b.type_ & 0x0F) | ((TileType::Clear as u8) << 4);
        b.m1 = OWNER_NONE;
        b.m2 = 0;
        b.m3 = 0;
        b.m4 = 0;
        b.m5 = (g << 2) | density;
        let e = self.ext_mut(t);
        *e = TileExtended::default();
    }

    /// `MakeSnow`.
    pub fn make_snow(&mut self, t: TileIndex, density: u8) {
        debug_assert!(!self.is_snow_tile(t));
        self.base_mut(t).m3 |= 1 << 4;
        if self.clear_ground(t) == ground::FIELDS {
            self.set_clear_ground_density(t, ground::GRASS, density);
        } else {
            self.set_clear_density(t, density);
        }
    }

    /// `ClearSnow`.
    pub fn clear_snow(&mut self, t: TileIndex) {
        debug_assert!(self.is_snow_tile(t));
        self.base_mut(t).m3 &= !(1 << 4);
        self.set_clear_density(t, 3);
    }

    fn is_field(&self, t: TileIndex) -> bool {
        t < self.size && self.is_tile_type(t, TileType::Clear) && self.clear_ground(t) == ground::FIELDS
    }
}

/// What the clear tile loop needs from the rest of the game; layout identical to `RttdClearLoopEnv` in
/// clear_cmd.cpp.
#[repr(C)]
pub struct ClearLoopEnv {
    /// `LandscapeType` of the game.
    pub landscape: u8,
    /// The scenario editor is running.
    pub editor: bool,
    /// The game random generator (`_random`).
    pub random: *mut Randomizer,
    /// `GetSnowLine`.
    pub snow_line: extern "C" fn() -> u8,
    /// `MarkTileDirtyByTile`.
    pub mark_dirty: extern "C" fn(TileIndex),
}

/// `UpdateFences`: put fences on the sides of a field that do not border another field.
fn update_fences(m: &mut MapState, env: &ClearLoopEnv, t: TileIndex) {
    debug_assert!(m.is_field(t));
    let mut dirty = false;
    for dir in 0..4 {
        if m.fence(t, dir) != 0 {
            continue;
        }
        if m.is_field(m.tile_add_diagdir(t, dir)) {
            continue;
        }
        m.set_fence(t, dir, 3);
        dirty = true;
    }
    if dirty {
        (env.mark_dirty)(t);
    }
}

/// `TileLoopClearAlps`: convert to or from snowy tiles.
fn tile_loop_alps(m: &mut MapState, env: &ClearLoopEnv, t: TileIndex) {
    let k = m.tile_z(t) - (env.snow_line)() as i32 + 1;

    if !m.is_snow_tile(t) {
        // At or above the snow line, start snow at density 0 so it gradually reaches the required density.
        if k >= 0 {
            m.make_snow(t, 0);
            (env.mark_dirty)(t);
        }
        return;
    }

    let current = m.clear_density(t) as u32;
    let required = if k < 0 { 0 } else { (k as u32).min(3) };
    if current == required {
        if k >= 0 {
            return;
        }
        m.clear_snow(t);
    } else {
        m.add_clear_density(t, if current < required { 1 } else { -1 });
    }
    (env.mark_dirty)(t);
}

/// `NeighbourIsNormal`: at least one surrounding tile is not desert.
fn neighbour_is_normal(m: &MapState, t: TileIndex) -> bool {
    (0..4).any(|dir| {
        let n = m.tile_add_diagdir(t, dir);
        m.is_valid_tile(n) && (m.tropic_zone(n) != tropic_zone::DESERT || (m.has_water_class(n) && m.water_class(n) == water_class::SEA))
    })
}

/// `TileLoopClearDesert`.
fn tile_loop_desert(m: &mut MapState, env: &ClearLoopEnv, t: TileIndex) {
    let g = m.clear_ground(t);
    // Current desert level, 0 if it is not desert.
    let current = if g == ground::DESERT || g == ground::ROCKS { m.clear_density(t) } else { 0 };
    // Expected desert level, 0 if it should not be desert.
    let expected = if m.tropic_zone(t) == tropic_zone::DESERT { if neighbour_is_normal(m, t) { 1 } else { 3 } } else { 0 };
    if current == expected {
        return;
    }
    if g == ground::ROCKS {
        m.set_clear_ground_density(t, ground::ROCKS, expected);
    } else if expected == 0 {
        m.set_clear_ground_density(t, ground::GRASS, 3);
    } else {
        // Transition from clear to desert is not smooth (after clearing a desert tile).
        m.set_clear_ground_density(t, ground::DESERT, expected);
    }
    (env.mark_dirty)(t);
}

/// `TileLoop_Clear` (without the ambient sound, which stays in C++).
pub fn tile_loop_clear(m: &mut MapState, env: &ClearLoopEnv, t: TileIndex) {
    match env.landscape {
        landscape::TROPIC => tile_loop_desert(m, env, t),
        landscape::ARCTIC => tile_loop_alps(m, env, t),
        _ => {}
    }

    if m.is_snow_tile(t) {
        return;
    }

    match m.clear_ground(t) {
        ground::GRASS => {
            if m.clear_density(t) == 3 {
                return;
            }
            if !env.editor {
                if m.clear_counter(t) < 7 {
                    m.add_clear_counter(t, 1);
                    return;
                }
                m.set_clear_counter(t, 0);
                m.add_clear_density(t, 1);
            } else {
                // SAFETY: the C++ side passes its live `_random`.
                let r = unsafe { (*env.random).next() };
                m.set_clear_ground_density(t, if (r & 0xFF) > 21 { ground::GRASS } else { ground::ROUGH }, 3);
            }
        }
        ground::FIELDS => {
            update_fences(m, env, t);
            if env.editor {
                return;
            }
            if m.clear_counter(t) < 7 {
                m.add_clear_counter(t, 1);
                return;
            }
            m.set_clear_counter(t, 0);

            if m.industry_index_of_field(t) == INVALID_INDUSTRY && m.field_type(t) >= 7 {
                // This farm field is no longer a farm field: make it grass again.
                m.make_clear(t, ground::GRASS, 2);
            } else {
                let ft = m.field_type(t);
                m.set_field_type(t, if ft < 8 { ft + 1 } else { 0 });
            }
        }
        _ => return,
    }
    (env.mark_dirty)(t);
}

pub mod ffi {
    use super::ClearLoopEnv;
    use crate::map::rttd_map;

    /// # Safety
    /// `env` must be valid; called from the game loop thread.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_tile_loop_clear(tile: u32, env: *const ClearLoopEnv) {
        unsafe { super::tile_loop_clear(&mut *(&raw mut rttd_map), &*env, tile) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static DIRTY: AtomicU32 = AtomicU32::new(0);
    extern "C" fn mark_dirty(_: TileIndex) {
        DIRTY.fetch_add(1, Ordering::Relaxed);
    }
    extern "C" fn snow_line() -> u8 {
        2
    }

    fn env(landscape: u8, random: &mut Randomizer) -> ClearLoopEnv {
        ClearLoopEnv { landscape, editor: false, random, snow_line, mark_dirty }
    }

    fn new_map() -> MapState {
        let mut m = MapState::empty();
        m.allocate(64, 64).unwrap();
        for t in 0..m.size {
            m.make_clear(t, ground::GRASS, 3);
        }
        m
    }

    #[test]
    fn grass_grows_every_eight_loops() {
        let mut m = new_map();
        let mut r = Randomizer::with_seed(1);
        let e = env(landscape::TEMPERATE, &mut r);
        let t = m.tile_xy(5, 5);
        m.make_clear(t, ground::GRASS, 0);
        for _ in 0..8 {
            tile_loop_clear(&mut m, &e, t);
        }
        assert_eq!((m.clear_density(t), m.clear_counter(t)), (1, 0));
        for _ in 0..16 {
            tile_loop_clear(&mut m, &e, t);
        }
        assert_eq!(m.clear_density(t), 3);
        tile_loop_clear(&mut m, &e, t);
        assert_eq!((m.clear_density(t), m.clear_counter(t)), (3, 0));
    }

    #[test]
    fn snow_follows_the_snow_line() {
        let mut m = new_map();
        let mut r = Randomizer::with_seed(1);
        let e = env(landscape::ARCTIC, &mut r);
        let t = m.tile_xy(10, 10);
        for (x, y) in [(10, 10), (11, 10), (10, 11), (11, 11)] {
            let i = m.tile_xy(x, y) as usize;
            m.base_mut(i as u32).height = 4;
        }
        // Tile z 4, snow line 2: k = 3, snow appears then densifies to 3.
        tile_loop_clear(&mut m, &e, t);
        assert!(m.is_snow_tile(t));
        assert_eq!(m.clear_density(t), 0);
        for _ in 0..3 {
            tile_loop_clear(&mut m, &e, t);
        }
        assert_eq!(m.clear_density(t), 3);
    }

    #[test]
    fn fields_get_fences_and_rotate() {
        let mut m = new_map();
        let mut r = Randomizer::with_seed(1);
        let e = env(landscape::TEMPERATE, &mut r);
        let (a, b) = (m.tile_xy(20, 20), m.tile_xy(21, 20));
        for t in [a, b] {
            m.make_clear(t, ground::FIELDS, 3);
            m.base_mut(t).m2 = 7;
        }
        tile_loop_clear(&mut m, &e, a);
        // The SW neighbour (x + 1) is a field: no fence there, fences on the 3 other sides.
        assert_eq!([m.fence(a, 0), m.fence(a, 1), m.fence(a, 2), m.fence(a, 3)], [3, 3, 0, 3]);
        for _ in 0..7 {
            tile_loop_clear(&mut m, &e, a);
        }
        assert_eq!(m.field_type(a), 1);
        // A field type >= 7 without industry turns back into grass.
        m.base_mut(a).m2 = INVALID_INDUSTRY;
        m.set_field_type(a, 7);
        for _ in 0..8 {
            tile_loop_clear(&mut m, &e, a);
        }
        assert_eq!((m.clear_ground(a), m.clear_density(a)), (ground::GRASS, 2));
    }

    #[test]
    fn desert_follows_tropic_zone() {
        let mut m = new_map();
        let mut r = Randomizer::with_seed(1);
        let e = env(landscape::TROPIC, &mut r);
        for t in 0..m.size {
            m.base_mut(t).type_ |= tropic_zone::DESERT;
        }
        let t = m.tile_xy(30, 30);
        tile_loop_clear(&mut m, &e, t);
        assert_eq!((m.clear_ground(t), m.clear_density(t)), (ground::DESERT, 3));
        let n = m.tile_xy(31, 30);
        m.base_mut(n).type_ &= !3;
        tile_loop_clear(&mut m, &e, t);
        assert_eq!(m.clear_density(t), 1);
    }
}
