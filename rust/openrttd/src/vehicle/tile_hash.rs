/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the tile location hash of vehicles (`_vehicle_tile_hash`, `UpdateVehicleTileHash`, the
//! `VehiclesOnTile` and `VehiclesNearTileXY` iterators of `src/vehicle.cpp`).
//!
//! The hash is a table of 128 x 128 buckets, each one a doubly linked list of the vehicles whose tile
//! falls in it; a vehicle is inserted at the front of its bucket. The links are kept by vehicle index
//! in [`Node`]s instead of in the vehicles. The order of the lists is the one of the C++ version, so
//! code depending on it (despite the warnings) behaves the same.
//!
//! The table is exported to C++ as `rttd_vehicle_tile_hash` (`RttdVehicleTileHash` in
//! `src/rust/rttd_vehicle_hash.h`), whose inline iterators walk it without calls.

// `(*(&raw mut rttd_vehicle_tile_hash))` is the required way to access a `static mut` without creating a reference to it.
#![allow(clippy::deref_addrof)]

use super::motion::VehicleMotion;
use crate::map::{TILE_SIZE, TileIndex};
use std::ffi::c_void;
use std::ptr;

pub const TILE_HASH_BITS: u32 = 7;
pub const TILE_HASH_SIZE: u32 = 1 << TILE_HASH_BITS;
pub const TILE_HASH_MASK: u32 = TILE_HASH_SIZE - 1;
pub const TOTAL_TILE_HASH_SIZE: usize = 1 << (TILE_HASH_BITS * 2);

/// No vehicle; also the bucket of a vehicle outside the hash.
pub const NONE: u32 = u32::MAX;
/// Flag of [`Node::prev`]: the previous link is the head of the bucket in the low bits.
const PREV_HEAD: u32 = 1 << 31;

/// The links of one vehicle.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Node {
    /// The next vehicle in the bucket, or [`NONE`].
    pub next: u32,
    /// The previous vehicle in the bucket, or `PREV_HEAD | bucket` for the first one.
    pub prev: u32,
    /// The bucket holding the vehicle (`hash_tile_current`), or [`NONE`].
    pub bucket: u32,
    /// The `VehicleType` (it never changes).
    pub vtype: u8,
    pub _pad: [u8; 3],
    /// The `Vehicle *`.
    pub veh: *mut c_void,
    /// Its motion fields.
    pub motion: *mut VehicleMotion,
}

const EMPTY_NODE: Node = Node { next: NONE, prev: NONE, bucket: NONE, vtype: 0xFF, _pad: [0; 3], veh: ptr::null_mut(), motion: ptr::null_mut() };

/// The hash, shared with C++.
#[repr(C)]
pub struct TileHash {
    /// The first vehicle of each bucket, or [`NONE`].
    pub heads: [u32; TOTAL_TILE_HASH_SIZE],
    /// The nodes by vehicle index; `nodes_len` entries.
    pub nodes: *mut Node,
    pub nodes_len: u32,
    pub nodes_cap: u32,
}

#[unsafe(no_mangle)]
pub static mut rttd_vehicle_tile_hash: TileHash = TileHash { heads: [NONE; TOTAL_TILE_HASH_SIZE], nodes: ptr::null_mut(), nodes_len: 0, nodes_cap: 0 };

#[inline]
pub fn hash_1d(p: u32) -> u32 {
    p & TILE_HASH_MASK
}

#[inline]
pub fn compose(hx: u32, hy: u32) -> u32 {
    hx | (hy << TILE_HASH_BITS)
}

#[inline]
pub fn tile_hash(x: u32, y: u32) -> u32 {
    compose(hash_1d(x), hash_1d(y))
}

impl TileHash {
    fn nodes(&self) -> &[Node] {
        if self.nodes.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(self.nodes, self.nodes_len as usize) } }
    }

    fn nodes_mut(&mut self) -> &mut [Node] {
        if self.nodes.is_null() { &mut [] } else { unsafe { std::slice::from_raw_parts_mut(self.nodes, self.nodes_len as usize) } }
    }

    /// Make room for vehicle `index`.
    fn reserve(&mut self, index: u32) {
        if index < self.nodes_len {
            return;
        }
        let mut v =
            if self.nodes.is_null() { Vec::new() } else { unsafe { Vec::from_raw_parts(self.nodes, self.nodes_len as usize, self.nodes_cap as usize) } };
        v.resize(index as usize + 1, EMPTY_NODE);
        let mut v = std::mem::ManuallyDrop::new(v);
        self.nodes = v.as_mut_ptr();
        self.nodes_len = v.len() as u32;
        self.nodes_cap = v.capacity() as u32;
    }

    /// `UpdateVehicleTileHash`: move vehicle `index` to `bucket` ([`NONE`] removes it).
    pub fn update(&mut self, index: u32, veh: *mut c_void, motion: *mut VehicleMotion, vtype: u8, bucket: u32) {
        self.reserve(index);
        let old = self.nodes()[index as usize].bucket;
        if old == bucket {
            return;
        }

        /* Remove from the old position in the hash table. */
        if old != NONE {
            let Node { next, prev, .. } = self.nodes()[index as usize];
            let nodes = self.nodes_mut();
            if next != NONE {
                nodes[next as usize].prev = prev;
            }
            if prev & PREV_HEAD != 0 {
                self.heads[(prev & !PREV_HEAD) as usize] = next;
            } else {
                nodes[prev as usize].next = next;
            }
        }

        /* Insert the vehicle at the beginning of the new position. */
        if bucket != NONE {
            let next = self.heads[bucket as usize];
            let nodes = self.nodes_mut();
            if next != NONE {
                nodes[next as usize].prev = index;
            }
            let n = &mut nodes[index as usize];
            n.next = next;
            n.prev = PREV_HEAD | bucket;
            self.heads[bucket as usize] = index;
        }

        let n = &mut self.nodes_mut()[index as usize];
        n.bucket = bucket;
        n.veh = veh;
        n.motion = motion;
        n.vtype = vtype;
    }

    /// `ResetVehicleHash`.
    pub fn reset(&mut self) {
        self.heads.fill(NONE);
        for n in self.nodes_mut() {
            n.bucket = NONE;
        }
    }

    /// The vehicles on `tile` with their index, in the order of the C++ iterator.
    pub fn on_tile(&self, tile: TileIndex, x: u32, y: u32) -> OnTile<'_> {
        OnTile { hash: self, tile, cur: self.heads[tile_hash(x, y) as usize] }
    }

    /// The vehicles (with their index) whose position is within `max_dist` of `(x, y)`, in the order of the C++ iterator.
    pub fn near(&self, x: i32, y: i32, max_dist: u32) -> Near<'_> {
        let rect = ((x - max_dist as i32).max(0), (y - max_dist as i32).max(0), (x + max_dist as i32).max(0), (y + max_dist as i32).max(0));
        let (hxmin, hxmax, hymin, hymax) = if 2 * max_dist < TILE_HASH_MASK * TILE_SIZE as u32 {
            (
                hash_1d((rect.0 / TILE_SIZE) as u32),
                hash_1d((rect.2 / TILE_SIZE) as u32),
                hash_1d((rect.1 / TILE_SIZE) as u32),
                hash_1d((rect.3 / TILE_SIZE) as u32),
            )
        } else {
            (0, TILE_HASH_MASK, 0, TILE_HASH_MASK)
        };
        Near { hash: self, rect, hxmin, hxmax, hymax, hx: hxmin, hy: hymin, cur: self.heads[compose(hxmin, hymin) as usize], started: false }
    }
}

/// See [`TileHash::on_tile`].
pub struct OnTile<'a> {
    hash: &'a TileHash,
    tile: TileIndex,
    cur: u32,
}

impl<'a> Iterator for OnTile<'a> {
    type Item = (u32, &'a Node);

    fn next(&mut self) -> Option<Self::Item> {
        let nodes = self.hash.nodes();
        while self.cur != NONE {
            let index = self.cur;
            let n = &nodes[index as usize];
            self.cur = n.next;
            if unsafe { (*n.motion).tile } == self.tile {
                return Some((index, n));
            }
        }
        None
    }
}

/// See [`TileHash::near`].
pub struct Near<'a> {
    hash: &'a TileHash,
    /// Left, top, right, bottom (inclusive).
    rect: (i32, i32, i32, i32),
    hxmin: u32,
    hxmax: u32,
    hymax: u32,
    hx: u32,
    hy: u32,
    cur: u32,
    started: bool,
}

impl<'a> Iterator for Near<'a> {
    type Item = (u32, &'a Node);

    fn next(&mut self) -> Option<Self::Item> {
        let nodes = self.hash.nodes();
        loop {
            if self.started {
                if self.cur == NONE {
                    return None;
                }
                self.cur = nodes[self.cur as usize].next;
            }
            self.started = true;
            /* Skip empty buckets. */
            while self.cur == NONE {
                if self.hx != self.hxmax {
                    self.hx = (self.hx + 1) & TILE_HASH_MASK;
                } else if self.hy != self.hymax {
                    self.hx = self.hxmin;
                    self.hy = (self.hy + 1) & TILE_HASH_MASK;
                } else {
                    return None;
                }
                self.cur = self.hash.heads[compose(self.hx, self.hy) as usize];
            }
            let n = &nodes[self.cur as usize];
            let (x, y) = unsafe { ((*n.motion).x_pos, (*n.motion).y_pos) };
            if x >= self.rect.0 && x <= self.rect.2 && y >= self.rect.1 && y <= self.rect.3 {
                return Some((self.cur, n));
            }
        }
    }
}

/// The global hash.
///
/// # Safety
/// Only used from the game loop thread; the reference must not be held across an update.
pub unsafe fn hash() -> &'static TileHash {
    unsafe { &*(&raw const rttd_vehicle_tile_hash) }
}

pub mod ffi {
    use super::*;

    /// `UpdateVehicleTileHash(v, remove)`: `(x, y)` are the coordinates of the tile of the vehicle.
    ///
    /// # Safety
    /// `veh` and `motion` must stay valid while the vehicle is in the hash.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vehicle_tile_hash_update(index: u32, veh: *mut c_void, motion: *mut VehicleMotion, vtype: u8, x: u32, y: u32, remove: bool) {
        let bucket = if remove { NONE } else { tile_hash(x, y) };
        unsafe { (*(&raw mut rttd_vehicle_tile_hash)).update(index, veh, motion, vtype, bucket) }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_vehicle_tile_hash_reset() {
        // SAFETY: game loop thread only.
        unsafe { (*(&raw mut rttd_vehicle_tile_hash)).reset() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(tile: u32, x: i32, y: i32) -> Box<VehicleMotion> {
        let mut m: Box<VehicleMotion> = Box::new(unsafe { std::mem::zeroed() });
        m.tile = tile;
        m.x_pos = x;
        m.y_pos = y;
        m
    }

    fn list(h: &TileHash, bucket: u32) -> Vec<u32> {
        let mut out = vec![];
        let mut c = h.heads[bucket as usize];
        while c != NONE {
            out.push(c);
            c = h.nodes()[c as usize].next;
        }
        out
    }

    #[test]
    fn insert_front_move_remove() {
        let mut h = TileHash { heads: [NONE; TOTAL_TILE_HASH_SIZE], nodes: ptr::null_mut(), nodes_len: 0, nodes_cap: 0 };
        let ms: Vec<_> = (0..4).map(|_| motion(0, 0, 0)).collect();
        let p = |i: usize| &*ms[i] as *const _ as *mut VehicleMotion;
        h.update(0, ptr::null_mut(), p(0), 1, 5);
        h.update(3, ptr::null_mut(), p(3), 1, 5);
        h.update(1, ptr::null_mut(), p(1), 1, 5);
        assert_eq!(list(&h, 5), [1, 3, 0]);
        h.update(3, ptr::null_mut(), p(3), 1, 5);
        assert_eq!(list(&h, 5), [1, 3, 0]);
        h.update(3, ptr::null_mut(), p(3), 1, 6);
        assert_eq!(list(&h, 5), [1, 0]);
        assert_eq!(list(&h, 6), [3]);
        h.update(1, ptr::null_mut(), p(1), 1, NONE);
        assert_eq!(list(&h, 5), [0]);
        h.update(0, ptr::null_mut(), p(0), 1, NONE);
        assert_eq!(list(&h, 5), Vec::<u32>::new());
        h.update(2, ptr::null_mut(), p(2), 1, 5);
        assert_eq!(list(&h, 5), [2]);
        h.reset();
        assert_eq!(list(&h, 6), Vec::<u32>::new());
        h.update(3, ptr::null_mut(), p(3), 1, 6);
        assert_eq!(list(&h, 6), [3]);
    }

    #[test]
    fn iterators_filter() {
        let mut h = TileHash { heads: [NONE; TOTAL_TILE_HASH_SIZE], nodes: ptr::null_mut(), nodes_len: 0, nodes_cap: 0 };
        /* Tiles 10 and 10 + 128 share the bucket on a 256-wide map. */
        let a = motion(10, 10 * 16 + 8, 8);
        let b = motion(10 + 128, 138 * 16 + 8, 8);
        let c = motion(11, 11 * 16 + 8, 8);
        let pa = &*a as *const _ as *mut VehicleMotion;
        let pb = &*b as *const _ as *mut VehicleMotion;
        let pc = &*c as *const _ as *mut VehicleMotion;
        h.update(0, ptr::null_mut(), pa, 1, tile_hash(10, 0));
        h.update(1, ptr::null_mut(), pb, 1, tile_hash(138, 0));
        h.update(2, ptr::null_mut(), pc, 1, tile_hash(11, 0));
        let on: Vec<_> = h.on_tile(10, 10, 0).map(|(_, n)| n.motion).collect();
        assert_eq!(on, [pa]);
        let near: Vec<_> = h.near(10 * 16 + 8, 8, 16).map(|(_, n)| n.motion).collect();
        assert_eq!(near, [pa, pc]);
        let all: Vec<_> = h.near(0, 0, 4096).map(|(_, n)| n.motion).collect();
        assert_eq!(all.len(), 3);
    }
}
