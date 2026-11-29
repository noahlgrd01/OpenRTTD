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

/// Memory of one item (a thin pointer, so \`Option<Block>\` is a nullable pointer for C++).
#[repr(transparent)]
pub struct Block(NonNull<u64>);

/// What C++ reads directly for fast lookups (\`RttdOpaquePoolView\` in rust_pool.h); kept up to date after
/// every change of the pool.
#[repr(C)]
pub struct View {
    /// Item pointers, null for free indices; valid below \`first_unused\`.
    pub data: *const *mut u8,
    /// One past the highest used index.
    pub first_unused: usize,
    /// Number of items.
    pub items: usize,
}

/// A pool of zeroed memory blocks of a fixed size, aligned to 8 bytes.
pub struct OpaquePool {
    pool: Pool<Block>,
    words: usize,
    view: View,
}

impl OpaquePool {
    pub fn new(max_size: usize, growth_step: usize, item_size: usize) -> Self {
        let mut p = Self {
            pool: Pool::new("opaque", max_size, growth_step),
            words: item_size.div_ceil(8).max(1),
            view: View { data: std::ptr::null(), first_unused: 0, items: 0 },
        };
        p.refresh();
        p
    }

    fn refresh(&mut self) {
        self.view = View { data: self.pool.slots_ptr() as *const *mut u8, first_unused: self.pool.pool_size(), items: self.pool.items };
    }

    fn alloc(&self) -> Block {
        let b: Box<[u64]> = vec![0u64; self.words].into_boxed_slice();
        Block(NonNull::new(Box::into_raw(b) as *mut u64).unwrap())
    }

    fn free(&self, b: Block) {
        // SAFETY: the block was allocated by \`alloc\` with \`words\` elements.
        unsafe { drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(b.0.as_ptr(), self.words))) };
    }

    fn get(&self, index: usize) -> *mut u8 {
        self.pool.get(index).map_or(std::ptr::null_mut(), |b| b.0.as_ptr() as *mut u8)
    }

    fn insert(&mut self) -> Option<(usize, *mut u8)> {
        let b = self.alloc();
        let ptr = b.0.as_ptr() as *mut u8;
        let r = match self.pool.insert(b) {
            Ok(i) => Some((i, ptr)),
            Err(_) => {
                // The block was dropped by the failed insert without being freed: free a fresh handle to it.
                self.free(Block(NonNull::new(ptr as *mut u64).unwrap()));
                None
            }
        };
        self.refresh();
        r
    }

    fn insert_at(&mut self, index: usize) -> *mut u8 {
        let b = self.alloc();
        let ptr = b.0.as_ptr() as *mut u8;
        let r = match self.pool.insert_at(index, b) {
            Ok(_) => ptr,
            Err(_) => {
                self.free(Block(NonNull::new(ptr as *mut u64).unwrap()));
                std::ptr::null_mut()
            }
        };
        self.refresh();
        r
    }

    fn remove(&mut self, index: usize) {
        if let Some(b) = self.pool.remove(index) {
            self.free(b);
        }
        self.refresh();
    }

    fn clean(&mut self) {
        let indices: Vec<usize> = self.pool.iter().map(|(i, _)| i).collect();
        for i in indices {
            if let Some(b) = self.pool.remove(i) {
                self.free(b);
            }
        }
        self.pool.clean();
        self.refresh();
    }
}

const _: () = assert!(size_of::<Option<Block>>() == size_of::<*mut u8>());

pub mod ffi {
    use super::{OpaquePool, View};

    /// The view C++ reads for fast lookups; its address is stable for the life of the pool.
    ///
    /// # Safety
    /// \`p\` must come from \`rttd_opool_new\`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_view(p: *const OpaquePool) -> *const View {
        unsafe { &(*p).view }
    }
    use std::ptr::null_mut;

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_opool_new(max_size: usize, growth_step: usize, item_size: usize) -> *mut OpaquePool {
        Box::into_raw(Box::new(OpaquePool::new(max_size, growth_step, item_size)))
    }

    /// # Safety
    /// `p` must come from `rttd_opool_new`; the same applies to all functions below.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_get(p: *mut OpaquePool, index: usize) -> *mut u8 {
        unsafe { (*p).get(index) }
    }

    /// # Safety
    /// See `rttd_opool_get`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_pool_size(p: *const OpaquePool) -> usize {
        unsafe { (*p).pool.pool_size() }
    }

    /// # Safety
    /// See `rttd_opool_get`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_num_items(p: *const OpaquePool) -> usize {
        unsafe { (*p).pool.items }
    }

    /// # Safety
    /// See `rttd_opool_get`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_can_allocate(p: *const OpaquePool, n: usize) -> bool {
        unsafe { (*p).pool.can_allocate(n) }
    }

    /// Memory of a new item at the first free index, or null when full.
    ///
    /// # Safety
    /// See `rttd_opool_get`; `index` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_insert(p: *mut OpaquePool, index: *mut usize) -> *mut u8 {
        unsafe {
            match (*p).insert() {
                Some((i, ptr)) => {
                    *index = i;
                    ptr
                }
                None => null_mut(),
            }
        }
    }

    /// Memory of a new item at `index`, or null when out of range or in use.
    ///
    /// # Safety
    /// See `rttd_opool_get`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_insert_at(p: *mut OpaquePool, index: usize) -> *mut u8 {
        unsafe { (*p).insert_at(index) }
    }

    /// Free the memory of an item; the C++ object must have been destructed.
    ///
    /// # Safety
    /// See `rttd_opool_get`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_remove(p: *mut OpaquePool, index: usize) {
        unsafe { (*p).remove(index) }
    }

    /// Free all memory; all C++ objects must have been destructed.
    ///
    /// # Safety
    /// See `rttd_opool_get`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_clean(p: *mut OpaquePool) {
        unsafe { (*p).clean() }
    }
}
