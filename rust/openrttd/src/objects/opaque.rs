/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Rust owned pools of opaque C++ objects: Rust allocates the indices (with the C++ pool order) and the memory;
//! C++ constructs and destructs its objects (with strings and other C++ members) in it. Used through
//! `RustOpaquePool` / `RustOpaquePoolItem` in `src/rust/rust_pool.h`.

use crate::core::pool::Pool;
use std::ptr::NonNull;

/// Memory of one item (a thin pointer, so `Option<Block>` is a nullable pointer for C++).
#[repr(transparent)]
pub struct Block(NonNull<u64>);

/// What C++ reads directly for fast lookups (`RttdOpaquePoolView` in rust_pool.h); kept up to date after
/// every change of the pool.
#[repr(C)]
pub struct View {
    /// Item pointers, null for free indices; valid below `first_unused`.
    pub data: *const *mut u8,
    /// One past the highest used index.
    pub first_unused: usize,
    /// Number of items.
    pub items: usize,
}

const _: () = assert!(size_of::<Option<Block>>() == size_of::<*mut u8>());

/// A pool of zeroed memory blocks aligned to 8 bytes. Items of one pool may have different sizes (C++ derived
/// classes such as `Station` and `Waypoint`), so the size of each block is remembered to free it.
pub struct OpaquePool {
    pool: Pool<Block>,
    /// Size in words of the block at each index.
    sizes: Vec<usize>,
    view: View,
}

impl OpaquePool {
    pub fn new(max_size: usize, growth_step: usize) -> Self {
        let view = View { data: std::ptr::null(), first_unused: 0, items: 0 };
        let mut p = Self { pool: Pool::new("opaque", max_size, growth_step), sizes: Vec::new(), view };
        p.refresh();
        p
    }

    fn refresh(&mut self) {
        self.view = View { data: self.pool.slots_ptr() as *const *mut u8, first_unused: self.pool.pool_size(), items: self.pool.items };
    }

    fn words(size: usize) -> usize {
        size.div_ceil(8).max(1)
    }

    fn alloc(words: usize) -> Block {
        let b: Box<[u64]> = vec![0u64; words].into_boxed_slice();
        Block(NonNull::new(Box::into_raw(b) as *mut u64).unwrap())
    }

    fn free(b: Block, words: usize) {
        // SAFETY: the block was allocated by `alloc` with `words` elements.
        unsafe { drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(b.0.as_ptr(), words))) };
    }

    fn set_size(&mut self, index: usize, words: usize) {
        if self.sizes.len() <= index {
            self.sizes.resize(index + 1, 0);
        }
        self.sizes[index] = words;
    }

    fn get(&self, index: usize) -> *mut u8 {
        self.pool.get(index).map_or(std::ptr::null_mut(), |b| b.0.as_ptr() as *mut u8)
    }

    /// Allocate and store a block for an item of `size` bytes, at `index` or at the first free index.
    fn insert(&mut self, index: Option<usize>, size: usize) -> Option<(usize, *mut u8)> {
        let words = Self::words(size);
        let b = Self::alloc(words);
        let ptr = b.0.as_ptr() as *mut u8;
        let r = match index {
            Some(i) => self.pool.insert_at(i, b),
            None => self.pool.insert(b),
        };
        let r = match r {
            Ok(i) => {
                self.set_size(i, words);
                Some((i, ptr))
            }
            Err(_) => {
                // The failed insert dropped the block handle without freeing the memory.
                Self::free(Block(NonNull::new(ptr as *mut u64).unwrap()), words);
                None
            }
        };
        self.refresh();
        r
    }

    fn remove(&mut self, index: usize) {
        if let Some(b) = self.pool.remove(index) {
            Self::free(b, self.sizes[index]);
        }
        self.refresh();
    }

    fn clean(&mut self) {
        let indices: Vec<usize> = self.pool.iter().map(|(i, _)| i).collect();
        for i in indices {
            if let Some(b) = self.pool.remove(i) {
                Self::free(b, self.sizes[i]);
            }
        }
        self.pool.clean();
        self.sizes.clear();
        self.refresh();
    }
}

pub mod ffi {
    use super::{OpaquePool, View};
    use std::ptr::null_mut;

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_opool_new(max_size: usize, growth_step: usize) -> *mut OpaquePool {
        Box::into_raw(Box::new(OpaquePool::new(max_size, growth_step)))
    }

    /// The view C++ reads for fast lookups; its address is stable for the life of the pool.
    ///
    /// # Safety
    /// `p` must come from `rttd_opool_new`; the same applies to all functions below.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_view(p: *const OpaquePool) -> *const View {
        unsafe { &(*p).view }
    }

    /// # Safety
    /// See `rttd_opool_view`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_get(p: *mut OpaquePool, index: usize) -> *mut u8 {
        unsafe { (*p).get(index) }
    }

    /// # Safety
    /// See `rttd_opool_view`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_pool_size(p: *const OpaquePool) -> usize {
        unsafe { (*p).pool.pool_size() }
    }

    /// # Safety
    /// See `rttd_opool_view`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_num_items(p: *const OpaquePool) -> usize {
        unsafe { (*p).pool.items }
    }

    /// # Safety
    /// See `rttd_opool_view`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_can_allocate(p: *const OpaquePool, n: usize) -> bool {
        unsafe { (*p).pool.can_allocate(n) }
    }

    /// Memory for a new item of `size` bytes at the first free index, or null when full.
    ///
    /// # Safety
    /// See `rttd_opool_view`; `index` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_insert(p: *mut OpaquePool, size: usize, index: *mut usize) -> *mut u8 {
        unsafe {
            match (*p).insert(None, size) {
                Some((i, ptr)) => {
                    *index = i;
                    ptr
                }
                None => null_mut(),
            }
        }
    }

    /// Memory for a new item of `size` bytes at `index`, or null when out of range or in use.
    ///
    /// # Safety
    /// See `rttd_opool_view`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_insert_at(p: *mut OpaquePool, index: usize, size: usize) -> *mut u8 {
        unsafe { (*p).insert(Some(index), size).map_or(null_mut(), |(_, ptr)| ptr) }
    }

    /// Free the memory of an item; its C++ object must have been destructed.
    ///
    /// # Safety
    /// See `rttd_opool_view`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_remove(p: *mut OpaquePool, index: usize) {
        unsafe { (*p).remove(index) }
    }

    /// Free all memory; all C++ objects must have been destructed.
    ///
    /// # Safety
    /// See `rttd_opool_view`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_clean(p: *mut OpaquePool) {
        unsafe { (*p).clean() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_view() {
        let mut p = OpaquePool::new(100, 4);
        let (a, pa) = p.insert(None, 24).unwrap();
        let (b, _) = p.insert(None, 200).unwrap();
        assert_eq!((a, b), (0, 1));
        assert_eq!(p.sizes[..2], [3, 25]);
        assert_eq!(p.view.first_unused, 2);
        // SAFETY: the view points to the pool slots, valid below first_unused.
        assert_eq!(unsafe { *p.view.data }, pa);
        p.remove(0);
        assert!(unsafe { (*p.view.data).is_null() });
        assert_eq!(p.insert(Some(1), 8), None);
        assert_eq!(p.insert(None, 8).unwrap().0, 0);
        p.clean();
        assert_eq!(p.view.items, 0);
    }
}
