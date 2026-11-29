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

/// A pool of zeroed memory blocks of a fixed size, aligned to 8 bytes.
pub struct OpaquePool {
    pool: Pool<Box<[u64]>>,
    words: usize,
}

impl OpaquePool {
    pub fn new(max_size: usize, growth_step: usize, item_size: usize) -> Self {
        Self { pool: Pool::new("opaque", max_size, growth_step), words: item_size.div_ceil(8) }
    }

    fn block(&self) -> Box<[u64]> {
        vec![0u64; self.words].into_boxed_slice()
    }

    fn ptr(b: &mut [u64]) -> *mut u8 {
        b.as_mut_ptr() as *mut u8
    }
}

pub mod ffi {
    use super::OpaquePool;
    use std::ptr::null_mut;

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_opool_new(max_size: usize, growth_step: usize, item_size: usize) -> *mut OpaquePool {
        Box::into_raw(Box::new(OpaquePool::new(max_size, growth_step, item_size)))
    }

    /// # Safety
    /// `p` must come from `rttd_opool_new`; the same applies to all functions below.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_get(p: *mut OpaquePool, index: usize) -> *mut u8 {
        unsafe { (*p).pool.get_mut(index).map_or(null_mut(), |b| OpaquePool::ptr(b)) }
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
            let b = (*p).block();
            match (*p).pool.insert(b) {
                Ok(i) => {
                    *index = i;
                    rttd_opool_get(p, i)
                }
                Err(_) => null_mut(),
            }
        }
    }

    /// Memory of a new item at `index`, or null when out of range or in use.
    ///
    /// # Safety
    /// See `rttd_opool_get`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_insert_at(p: *mut OpaquePool, index: usize) -> *mut u8 {
        unsafe {
            let b = (*p).block();
            match (*p).pool.insert_at(index, b) {
                Ok(i) => rttd_opool_get(p, i),
                Err(_) => null_mut(),
            }
        }
    }

    /// Free the memory of an item; the C++ object must have been destructed.
    ///
    /// # Safety
    /// See `rttd_opool_get`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_remove(p: *mut OpaquePool, index: usize) {
        unsafe {
            (*p).pool.remove(index);
        }
    }

    /// Free all memory; all C++ objects must have been destructed.
    ///
    /// # Safety
    /// See `rttd_opool_get`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_opool_clean(p: *mut OpaquePool) {
        unsafe { (*p).pool.clean() }
    }
}
