/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/map.cpp` / `src/map_func.h`: map dimensions, tile storage and distances.
//!
//! The map storage is owned by Rust. It is exported to C++ as the global `rttd_map`, whose
//! layout matches `RttdMapState` in `src/rust/rttd_ffi.h`, so the C++ inline tile accessors
//! keep reading the arrays directly without any call overhead.

// \`(*(&raw mut rttd_map))\` is the required way to access a \`static mut\` without creating a reference to it.
#![allow(clippy::deref_addrof)]

use std::ptr;

pub mod clear;
pub mod rail_ground;
pub mod road;
pub mod tile;
pub mod tileloop;
pub mod trees;
pub mod water;

/// Smallest supported map edge (`MIN_MAP_SIZE`).
pub const MIN_MAP_SIZE_BITS: u32 = 6;
/// Largest supported map edge (`MAX_MAP_SIZE`).
pub const MAX_MAP_SIZE_BITS: u32 = 12;
pub const MIN_MAP_SIZE: u32 = 1 << MIN_MAP_SIZE_BITS;
pub const MAX_MAP_SIZE: u32 = 1 << MAX_MAP_SIZE_BITS;

/// Size of a tile in world (virtual) units (`TILE_SIZE`).
pub const TILE_SIZE: i32 = 16;

/// Index of a tile on the map.
pub type TileIndex = u32;
/// Invalid tile (`INVALID_TILE`).
pub const INVALID_TILE: TileIndex = u32::MAX;

/// Base data of a tile; layout identical to the C++ `Tile::TileBase`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileBase {
    /// The type (bits 4..7), bridges (2..3), rainforest/desert (0..1).
    pub type_: u8,
    /// The height of the northern corner.
    pub height: u8,
    /// Primarily used for indices to towns, industries and stations.
    pub m2: u16,
    /// Primarily used for ownership information.
    pub m1: u8,
    pub m3: u8,
    pub m4: u8,
    pub m5: u8,
}

/// Extended data of a tile; layout identical to the C++ `Tile::TileExtended`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileExtended {
    pub m6: u8,
    /// Primarily used for NewGRF support.
    pub m7: u8,
    pub m8: u16,
}

const _: () = assert!(size_of::<TileBase>() == 8);
const _: () = assert!(size_of::<TileExtended>() == 4);

/// The map: dimensions and tile arrays.
#[repr(C)]
#[derive(Debug)]
pub struct MapState {
    pub log_x: u32,
    pub log_y: u32,
    pub size_x: u32,
    pub size_y: u32,
    pub size: u32,
    pub tile_mask: u32,
    /// Initial number of land tiles on the map.
    pub initial_land_count: u32,
    pub base_tiles: *mut TileBase,
    pub extended_tiles: *mut TileExtended,
}

/// Error returned when a map size is not supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidMapSize;

fn valid_edge(size: u32) -> bool {
    (MIN_MAP_SIZE..=MAX_MAP_SIZE).contains(&size) && size.is_power_of_two()
}

impl MapState {
    /// An empty, unallocated map.
    pub const fn empty() -> Self {
        Self {
            log_x: 0,
            log_y: 0,
            size_x: 0,
            size_y: 0,
            size: 0,
            tile_mask: 0,
            initial_land_count: 0,
            base_tiles: ptr::null_mut(),
            extended_tiles: ptr::null_mut(),
        }
    }

    /// (Re)allocate a map of the given dimensions; all tiles are zeroed (`Map::Allocate`).
    pub fn allocate(&mut self, size_x: u32, size_y: u32) -> Result<(), InvalidMapSize> {
        if !valid_edge(size_x) || !valid_edge(size_y) {
            return Err(InvalidMapSize);
        }
        self.free();
        self.log_x = size_x.trailing_zeros();
        self.log_y = size_y.trailing_zeros();
        self.size_x = size_x;
        self.size_y = size_y;
        self.size = size_x * size_y;
        self.tile_mask = self.size - 1;
        let n = self.size as usize;
        self.base_tiles = Box::into_raw(vec![TileBase::default(); n].into_boxed_slice()).cast();
        self.extended_tiles = Box::into_raw(vec![TileExtended::default(); n].into_boxed_slice()).cast();
        Ok(())
    }

    /// Release the tile arrays.
    pub fn free(&mut self) {
        let n = self.size as usize;
        // SAFETY: the pointers were created by `allocate` from boxed slices of exactly `n` elements.
        unsafe {
            if !self.base_tiles.is_null() {
                drop(Box::from_raw(ptr::slice_from_raw_parts_mut(self.base_tiles, n)));
            }
            if !self.extended_tiles.is_null() {
                drop(Box::from_raw(ptr::slice_from_raw_parts_mut(self.extended_tiles, n)));
            }
        }
        self.base_tiles = ptr::null_mut();
        self.extended_tiles = ptr::null_mut();
    }

    pub fn is_initialized(&self) -> bool {
        !self.base_tiles.is_null()
    }

    pub fn max_x(&self) -> u32 {
        self.size_x - 1
    }

    pub fn max_y(&self) -> u32 {
        self.size_y - 1
    }

    /// X coordinate of a tile (`TileX`).
    pub fn tile_x(&self, tile: TileIndex) -> u32 {
        tile & self.max_x()
    }

    /// Y coordinate of a tile (`TileY`).
    pub fn tile_y(&self, tile: TileIndex) -> u32 {
        tile >> self.log_x
    }

    /// Tile at the given coordinates (`TileXY`).
    pub fn tile_xy(&self, x: u32, y: u32) -> TileIndex {
        (y << self.log_x).wrapping_add(x)
    }

    /// Base tile data, as a slice.
    pub fn base_tiles(&self) -> &[TileBase] {
        if self.base_tiles.is_null() {
            return &[];
        }
        // SAFETY: allocated with `size` elements by `allocate`.
        unsafe { std::slice::from_raw_parts(self.base_tiles, self.size as usize) }
    }

    /// Extended tile data, as a slice.
    pub fn extended_tiles(&self) -> &[TileExtended] {
        if self.extended_tiles.is_null() {
            return &[];
        }
        // SAFETY: allocated with `size` elements by `allocate`.
        unsafe { std::slice::from_raw_parts(self.extended_tiles, self.size as usize) }
    }

    /// Tile from virtual XY coordinates, clamped to the map (`TileVirtXYClampedToMap`).
    pub fn tile_virt_xy_clamped(&self, x: i32, y: i32) -> TileIndex {
        let cy = (y / TILE_SIZE).clamp(0, self.max_y() as i32) as u32;
        let cx = (x / TILE_SIZE).clamp(0, self.max_x() as i32) as u32;
        (cy << self.log_x) + cx
    }

    /// Add an offset to a tile, returning `INVALID_TILE` when wrapping around an edge (`TileAddWrap`).
    pub fn tile_add_wrap(&self, tile: TileIndex, addx: i32, addy: i32, freeform_edges: bool) -> TileIndex {
        let x = self.tile_x(tile).wrapping_add(addx as u32);
        let y = self.tile_y(tile).wrapping_add(addy as u32);
        if (x == 0 || y == 0) && freeform_edges {
            return INVALID_TILE;
        }
        if x >= self.max_x() || y >= self.max_y() {
            return INVALID_TILE;
        }
        self.tile_xy(x, y)
    }

    fn deltas(&self, t0: TileIndex, t1: TileIndex) -> (u32, u32) {
        (self.tile_x(t0).abs_diff(self.tile_x(t1)), self.tile_y(t0).abs_diff(self.tile_y(t1)))
    }

    /// L1 norm (`DistanceManhattan`).
    pub fn distance_manhattan(&self, t0: TileIndex, t1: TileIndex) -> u32 {
        let (dx, dy) = self.deltas(t0, t1);
        dx + dy
    }

    /// Squared L2 norm (`DistanceSquare`).
    pub fn distance_square(&self, t0: TileIndex, t1: TileIndex) -> u32 {
        let dx = (self.tile_x(t0) as i32).wrapping_sub(self.tile_x(t1) as i32);
        let dy = (self.tile_y(t0) as i32).wrapping_sub(self.tile_y(t1) as i32);
        dx.wrapping_mul(dx).wrapping_add(dy.wrapping_mul(dy)) as u32
    }

    /// L-infinity norm (`DistanceMax`).
    pub fn distance_max(&self, t0: TileIndex, t1: TileIndex) -> u32 {
        let (dx, dy) = self.deltas(t0, t1);
        dx.max(dy)
    }

    /// Twice the biggest component plus the smallest (`DistanceMaxPlusManhattan`).
    pub fn distance_max_plus_manhattan(&self, t0: TileIndex, t1: TileIndex) -> u32 {
        let (dx, dy) = self.deltas(t0, t1);
        if dx > dy { 2 * dx + dy } else { 2 * dy + dx }
    }

    /// Minimum distance to any edge (`DistanceFromEdge`).
    pub fn distance_from_edge(&self, tile: TileIndex) -> u32 {
        let xl = self.tile_x(tile);
        let yl = self.tile_y(tile);
        let xh = self.size_x - 1 - xl;
        let yh = self.size_y - 1 - yl;
        xl.min(yl).min(xh.min(yh))
    }

    /// Distance to the edge in a diagonal direction (`DistanceFromEdgeDir`).
    /// `dir`: 0 = NE, 1 = SE, 2 = SW, 3 = NW. Returns `None` for an invalid direction.
    pub fn distance_from_edge_dir(&self, tile: TileIndex, dir: u8, freeform_edges: bool) -> Option<u32> {
        let ff = freeform_edges as u32;
        Some(match dir {
            0 => self.tile_x(tile).wrapping_sub(ff),
            3 => self.tile_y(tile).wrapping_sub(ff),
            2 => self.max_x().wrapping_sub(self.tile_x(tile)).wrapping_sub(1),
            1 => self.max_y().wrapping_sub(self.tile_y(tile)).wrapping_sub(1),
            _ => return None,
        })
    }
}

/// The global map, shared with C++.
#[unsafe(no_mangle)]
pub static mut rttd_map: MapState = MapState::empty();

/// Shared access to the global map.
///
/// # Safety
/// Like in the C++ code, the map is only mutated from the game loop thread; callers must not
/// hold the returned reference across a call that may reallocate the map.
pub unsafe fn map() -> &'static MapState {
    unsafe { &*(&raw const rttd_map) }
}

pub mod ffi {
    use super::{TileIndex, map, rttd_map};

    /// Returns false when the size is invalid; the map is then left untouched.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_map_allocate(size_x: u32, size_y: u32) -> bool {
        // SAFETY: called from the game loop thread only, like `Map::Allocate`.
        unsafe { (*(&raw mut rttd_map)).allocate(size_x, size_y).is_ok() }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_map_free() {
        // SAFETY: as above.
        unsafe { (*(&raw mut rttd_map)).free() }
    }

    macro_rules! map_fn {
        ($name:ident($($arg:ident : $ty:ty),*) -> $ret:ty => $method:ident) => {
            #[unsafe(no_mangle)]
            pub extern "C" fn $name($($arg: $ty),*) -> $ret {
                // SAFETY: read-only access to the allocated map.
                unsafe { map().$method($($arg),*) }
            }
        };
    }

    map_fn!(rttd_tile_virt_xy_clamped(x: i32, y: i32) -> TileIndex => tile_virt_xy_clamped);
    map_fn!(rttd_tile_add_wrap(tile: TileIndex, addx: i32, addy: i32, freeform_edges: bool) -> TileIndex => tile_add_wrap);
    map_fn!(rttd_distance_manhattan(t0: TileIndex, t1: TileIndex) -> u32 => distance_manhattan);
    map_fn!(rttd_distance_square(t0: TileIndex, t1: TileIndex) -> u32 => distance_square);
    map_fn!(rttd_distance_max(t0: TileIndex, t1: TileIndex) -> u32 => distance_max);
    map_fn!(rttd_distance_max_plus_manhattan(t0: TileIndex, t1: TileIndex) -> u32 => distance_max_plus_manhattan);
    map_fn!(rttd_distance_from_edge(tile: TileIndex) -> u32 => distance_from_edge);

    /// `dir` must be a valid `DiagDirection` (0..=3); otherwise `u32::MAX` is returned.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_distance_from_edge_dir(tile: TileIndex, dir: u8, freeform_edges: bool) -> u32 {
        // SAFETY: read-only access to the allocated map.
        unsafe { map().distance_from_edge_dir(tile, dir, freeform_edges).unwrap_or(u32::MAX) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map_256x128() -> MapState {
        let mut m = MapState::empty();
        m.allocate(256, 128).unwrap();
        m
    }

    #[test]
    fn allocation() {
        let mut m = MapState::empty();
        assert_eq!(m.allocate(100, 64), Err(InvalidMapSize));
        assert_eq!(m.allocate(32, 64), Err(InvalidMapSize));
        assert_eq!(m.allocate(64, 8192), Err(InvalidMapSize));
        assert!(!m.is_initialized());
        m.allocate(256, 128).unwrap();
        assert_eq!((m.log_x, m.log_y, m.size, m.tile_mask), (8, 7, 32768, 32767));
        assert_eq!(m.base_tiles().len(), 32768);
        assert!(m.base_tiles().iter().all(|t| *t == TileBase::default()));
        m.allocate(64, 64).unwrap();
        assert_eq!(m.extended_tiles().len(), 4096);
        m.free();
        assert!(!m.is_initialized());
    }

    #[test]
    fn coordinates_and_distances() {
        let m = map_256x128();
        let a = m.tile_xy(10, 20);
        let b = m.tile_xy(13, 16);
        assert_eq!((m.tile_x(a), m.tile_y(a)), (10, 20));
        assert_eq!(m.distance_manhattan(a, b), 7);
        assert_eq!(m.distance_square(a, b), 25);
        assert_eq!(m.distance_max(a, b), 4);
        assert_eq!(m.distance_max_plus_manhattan(a, b), 11);
        assert_eq!(m.distance_from_edge(a), 10);
        assert_eq!(m.distance_from_edge(m.tile_xy(250, 120)), 5);
        assert_eq!(m.distance_from_edge_dir(a, 0, true), Some(9));
        assert_eq!(m.distance_from_edge_dir(a, 2, false), Some(244));
        assert_eq!(m.distance_from_edge_dir(a, 1, false), Some(106));
    }

    #[test]
    fn add_wrap() {
        let m = map_256x128();
        let t = m.tile_xy(10, 2);
        assert_eq!(m.tile_add_wrap(t, 3, -4, false), INVALID_TILE);
        assert_eq!(m.tile_add_wrap(t, 3, 4, false), m.tile_xy(13, 6));
        assert_eq!(m.tile_add_wrap(t, -10, 0, true), INVALID_TILE);
        assert_eq!(m.tile_add_wrap(t, -10, 0, false), m.tile_xy(0, 2));
        assert_eq!(m.tile_add_wrap(t, 245, 0, false), INVALID_TILE);
    }

    #[test]
    fn clamped() {
        let m = map_256x128();
        assert_eq!(m.tile_virt_xy_clamped(-50, -50), 0);
        assert_eq!(m.tile_virt_xy_clamped(16 * 5 + 3, 16 * 7), m.tile_xy(5, 7));
        assert_eq!(m.tile_virt_xy_clamped(1 << 20, 1 << 20), m.tile_xy(255, 127));
    }
}
