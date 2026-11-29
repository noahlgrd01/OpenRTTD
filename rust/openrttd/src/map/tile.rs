/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/tile_map.h` / `src/tile_map.cpp` and the water class accessors of `src/water_map.h`:
//! basic accessors of the tile array, slopes and heights.

use super::{MapState, TileBase, TileExtended, TileIndex};

/// Type of a tile (`TileType`), stored in bits 4..7 of `TileBase::type_`.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileType {
    Clear = 0,
    Railway = 1,
    Road = 2,
    House = 3,
    Trees = 4,
    Station = 5,
    Water = 6,
    Void = 7,
    Industry = 8,
    TunnelBridge = 9,
    Object = 10,
}

impl TileType {
    pub fn from_bits(v: u8) -> Option<Self> {
        use TileType::*;
        Some(match v {
            0 => Clear,
            1 => Railway,
            2 => Road,
            3 => House,
            4 => Trees,
            5 => Station,
            6 => Water,
            7 => Void,
            8 => Industry,
            9 => TunnelBridge,
            10 => Object,
            _ => return None,
        })
    }
}

/// Tropic zone of a tile (`TropicZone`).
pub mod tropic_zone {
    pub const NORMAL: u8 = 0;
    pub const DESERT: u8 = 1;
    pub const RAINFOREST: u8 = 2;
}

/// Water class (`WaterClass`).
pub mod water_class {
    pub const SEA: u8 = 0;
    pub const CANAL: u8 = 1;
    pub const RIVER: u8 = 2;
    pub const INVALID: u8 = 3;
}

/// Slope bits (`Slope`).
pub mod slope {
    pub const FLAT: u8 = 0x00;
    pub const W: u8 = 0x01;
    pub const S: u8 = 0x02;
    pub const E: u8 = 0x04;
    pub const N: u8 = 0x08;
    pub const STEEP: u8 = 0x10;
}

/// Owner of tiles without owner (`OWNER_NONE`).
pub const OWNER_NONE: u8 = 0x10;

/// Height of a height level in world coordinates (`TILE_HEIGHT`).
pub const TILE_HEIGHT: i32 = 8;

/// Offsets of the neighbour in each diagonal direction NE, SE, SW, NW (`_tileoffs_by_diagdir`).
pub const DIAGDIR_OFFSETS: [(i32, i32); 4] = [(-1, 0), (0, 1), (1, 0), (0, -1)];

impl MapState {
    /// Mutable base data of a tile (hot path of the tile loops: no slice construction).
    #[inline]
    pub(crate) fn base_mut(&mut self, t: TileIndex) -> &mut TileBase {
        debug_assert!(t < self.size);
        // SAFETY: tiles are only addressed with indices on the map, whose array has \`size\` elements; the C++
        // code relies on the same invariant.
        unsafe { &mut *self.base_tiles.add(t as usize) }
    }

    /// Mutable extended data of a tile.
    #[inline]
    pub(crate) fn ext_mut(&mut self, t: TileIndex) -> &mut TileExtended {
        debug_assert!(t < self.size);
        // SAFETY: as above.
        unsafe { &mut *self.extended_tiles.add(t as usize) }
    }

    /// Base data of a tile.
    #[inline]
    pub fn base(&self, t: TileIndex) -> &TileBase {
        debug_assert!(t < self.size);
        // SAFETY: as above.
        unsafe { &*self.base_tiles.add(t as usize) }
    }

    /// Extended data of a tile.
    #[inline]
    pub fn ext(&self, t: TileIndex) -> &TileExtended {
        debug_assert!(t < self.size);
        // SAFETY: as above.
        unsafe { &*self.extended_tiles.add(t as usize) }
    }

    /// Tile type bits (`GetTileType`).
    #[inline]
    pub fn tile_type(&self, t: TileIndex) -> u8 {
        self.base(t).type_ >> 4
    }

    #[inline]
    pub fn is_tile_type(&self, t: TileIndex, ty: TileType) -> bool {
        self.tile_type(t) == ty as u8
    }

    /// `IsValidTile`: on the map and not a void tile.
    pub fn is_valid_tile(&self, t: TileIndex) -> bool {
        t < self.size && !self.is_tile_type(t, TileType::Void)
    }

    /// `TileHeight`.
    #[inline]
    pub fn tile_height(&self, t: TileIndex) -> u32 {
        self.base(t).height as u32
    }

    /// `TileHeightOutsideMap`: height of the nearest tile on the map.
    pub fn tile_height_outside_map(&self, x: i32, y: i32) -> u32 {
        let cx = x.clamp(0, self.max_x() as i32) as u32;
        let cy = y.clamp(0, self.max_y() as i32) as u32;
        self.tile_height(self.tile_xy(cx, cy))
    }

    /// `GetTileOwner`.
    pub fn tile_owner(&self, t: TileIndex) -> u8 {
        self.base(t).m1 & 0x1F
    }

    /// `GetTropicZone`.
    pub fn tropic_zone(&self, t: TileIndex) -> u8 {
        self.base(t).type_ & 3
    }

    /// `HasTileWaterClass`.
    pub fn has_water_class(&self, t: TileIndex) -> bool {
        matches!(TileType::from_bits(self.tile_type(t)), Some(TileType::Water | TileType::Station | TileType::Industry | TileType::Object | TileType::Trees))
    }

    /// `GetWaterClass` (only meaningful when `has_water_class`).
    pub fn water_class(&self, t: TileIndex) -> u8 {
        (self.base(t).m1 >> 5) & 3
    }

    /// `TileOffsByDiagDir` added to a tile, wrapping like the C++ unsigned arithmetic.
    pub fn tile_add_diagdir(&self, t: TileIndex, dir: usize) -> TileIndex {
        let (dx, dy) = DIAGDIR_OFFSETS[dir];
        t.wrapping_add((dy * self.size_x as i32 + dx) as u32)
    }

    /// Heights of the four corners N, W, E, S of a tile.
    fn corner_heights(&self, t: TileIndex) -> [i32; 4] {
        let x1 = self.tile_x(t);
        let y1 = self.tile_y(t);
        let x2 = (x1 + 1).min(self.max_x());
        let y2 = (y1 + 1).min(self.max_y());
        [
            self.tile_height(t) as i32,
            self.tile_height(self.tile_xy(x2, y1)) as i32,
            self.tile_height(self.tile_xy(x1, y2)) as i32,
            self.tile_height(self.tile_xy(x2, y2)) as i32,
        ]
    }

    /// `GetTileSlopeZ`: slope and height of the lowest corner.
    pub fn tile_slope_z(&self, t: TileIndex) -> (u8, i32) {
        let [n, w, e, s] = self.corner_heights(t);
        slope_given_height(n, w, e, s)
    }

    /// `GetTilePixelSlopeOutsideMap`.
    pub fn tile_pixel_slope_outside_map(&self, x: i32, y: i32) -> (u8, i32) {
        let n = self.tile_height_outside_map(x, y) as i32;
        let w = self.tile_height_outside_map(x + 1, y) as i32;
        let e = self.tile_height_outside_map(x, y + 1) as i32;
        let s = self.tile_height_outside_map(x + 1, y + 1) as i32;
        let (slope, h) = slope_given_height(n, w, e, s);
        (slope, h * TILE_HEIGHT)
    }

    /// `GetTileZ`: height of the lowest corner.
    pub fn tile_z(&self, t: TileIndex) -> i32 {
        self.corner_heights(t).into_iter().min().unwrap()
    }

    /// `GetTileMaxZ`: height of the highest corner.
    pub fn tile_max_z(&self, t: TileIndex) -> i32 {
        self.corner_heights(t).into_iter().max().unwrap()
    }

    /// `IsTileFlat`: the height when all corners are at the same height.
    pub fn tile_flat_height(&self, t: TileIndex) -> Option<i32> {
        let [n, w, e, s] = self.corner_heights(t);
        (n == w && n == e && n == s).then_some(n)
    }
}

/// `GetTileSlopeGivenHeight`: slope of a tile from its corner heights, and the lowest height.
pub fn slope_given_height(hnorth: i32, hwest: i32, heast: i32, hsouth: i32) -> (u8, i32) {
    let hmin = hnorth.min(hwest).min(heast.min(hsouth));
    let hmax = hnorth.max(hwest).max(heast.max(hsouth));
    let mut r = slope::FLAT;
    if hnorth != hmin {
        r |= slope::N;
    }
    if hwest != hmin {
        r |= slope::W;
    }
    if heast != hmin {
        r |= slope::E;
    }
    if hsouth != hmin {
        r |= slope::S;
    }
    if hmax - hmin == 2 {
        r |= slope::STEEP;
    }
    (r, hmin)
}

pub mod ffi {
    use crate::map::map;

    /// `GetTileSlopeZ`; the height is written to `*z`.
    ///
    /// # Safety
    /// `z` must be valid; `tile` must be on the map.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_tile_slope_z(tile: u32, z: *mut i32) -> u8 {
        let (s, h) = unsafe { map().tile_slope_z(tile) };
        unsafe { *z = h };
        s
    }

    /// `GetTilePixelSlopeOutsideMap`; the pixel height is written to `*z`.
    ///
    /// # Safety
    /// `z` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_tile_pixel_slope_outside_map(x: i32, y: i32, z: *mut i32) -> u8 {
        let (s, h) = unsafe { map().tile_pixel_slope_outside_map(x, y) };
        unsafe { *z = h };
        s
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_tile_z(tile: u32) -> i32 {
        // SAFETY: read-only map access.
        unsafe { map().tile_z(tile) }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_tile_max_z(tile: u32) -> i32 {
        // SAFETY: read-only map access.
        unsafe { map().tile_max_z(tile) }
    }

    /// `IsTileFlat`; returns the height, or -1 when the tile is not flat.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_tile_flat_height(tile: u32) -> i32 {
        // SAFETY: read-only map access.
        unsafe { map().tile_flat_height(tile).unwrap_or(-1) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slopes() {
        assert_eq!(slope_given_height(1, 1, 1, 1), (slope::FLAT, 1));
        assert_eq!(slope_given_height(2, 1, 1, 1), (slope::N, 1));
        assert_eq!(slope_given_height(1, 2, 2, 3), (slope::W | slope::E | slope::S | slope::STEEP, 1));
        assert_eq!(slope_given_height(0, 1, 1, 0), (slope::W | slope::E, 0));
    }

    #[test]
    fn heights_and_types() {
        let mut m = MapState::empty();
        m.allocate(64, 64).unwrap();
        let t = m.tile_xy(10, 10);
        unsafe {
            (*m.base_tiles.add(t as usize)).height = 3;
            (*m.base_tiles.add(m.tile_xy(11, 10) as usize)).height = 4;
            (*m.base_tiles.add(t as usize)).type_ = (TileType::Water as u8) << 4 | tropic_zone::DESERT;
            (*m.base_tiles.add(t as usize)).m1 = (water_class::RIVER << 5) | OWNER_NONE;
        }
        // N corner at 3, W corner (11,10) at 4, others 0.
        assert_eq!(m.tile_slope_z(t), (slope::N | slope::W, 0));
        assert_eq!(m.tile_max_z(t), 4);
        assert_eq!(m.tile_z(m.tile_xy(30, 30)), 0);
        assert_eq!(m.tile_flat_height(m.tile_xy(30, 30)), Some(0));
        assert!(m.is_tile_type(t, TileType::Water) && m.has_water_class(t));
        assert_eq!((m.water_class(t), m.tropic_zone(t), m.tile_owner(t)), (water_class::RIVER, tropic_zone::DESERT, OWNER_NONE));
        assert_eq!(m.tile_add_diagdir(0, 0), u32::MAX); // NE of tile 0 wraps, like the C++ code
        assert!(!m.is_valid_tile(u32::MAX));
        assert_eq!(m.tile_height_outside_map(-5, 100), m.tile_height(m.tile_xy(0, 63)));
    }
}
