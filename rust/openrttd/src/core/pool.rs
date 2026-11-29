/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/core/pool_type.hpp` / `pool_func.hpp`: storage of game objects indexed by small integers.
//!
//! The index given to a new item must be the same as in the C++ pool (it is saved and part of the game state),
//! so the allocation algorithm is reproduced: the lowest free index at or after `first_free` is used, and the
//! storage grows in steps of `growth_step` up to `max_size`.

/// Bits per bitmap word (`std::numeric_limits<size_t>::digits`). The allocation result does not depend on it.
const BITMAP_SIZE: usize = usize::BITS as usize;

/// Errors of the pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolError {
    /// No more free items (`FatalError("...: no more free items")`).
    Full,
    /// An explicit index is out of range (savegame loading).
    OutOfRange,
    /// An explicit index is already in use (savegame loading).
    InUse,
}

/// A pool of items (`Pool`).
#[derive(Debug, Clone)]
pub struct Pool<T> {
    pub name: &'static str,
    max_size: usize,
    growth_step: usize,
    /// No item with an index lower than this is free.
    pub first_free: usize,
    /// This and all higher indices are free.
    pub first_unused: usize,
    /// Number of used indices.
    pub items: usize,
    data: Vec<Option<T>>,
    used_bitmap: Vec<usize>,
}

fn align(x: usize, n: usize) -> usize {
    x.div_ceil(n) * n
}

impl<T> Pool<T> {
    pub const fn new(name: &'static str, max_size: usize, growth_step: usize) -> Self {
        Self { name, max_size, growth_step, first_free: 0, first_unused: 0, items: 0, data: Vec::new(), used_bitmap: Vec::new() }
    }

    pub fn max_size(&self) -> usize {
        self.max_size
    }

    /// `GetPoolSize`: one past the highest index ever used.
    pub fn pool_size(&self) -> usize {
        self.first_unused
    }

    /// `CanAllocate`.
    pub fn can_allocate(&self, n: usize) -> bool {
        self.items + n <= self.max_size
    }

    /// `Get`.
    pub fn get(&self, index: usize) -> Option<&T> {
        self.data.get(index).and_then(Option::as_ref)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.data.get_mut(index).and_then(Option::as_mut)
    }

    /// `IsValidID`.
    pub fn is_valid_id(&self, index: usize) -> bool {
        index < self.first_unused && self.data[index].is_some()
    }

    /// The storage: one slot per index below \`capacity()\`, \`None\` for free indices. With a pointer-like
    /// \`T\` (e.g. \`NonNull\`), \`Option<T>\` has the layout of a nullable pointer, so C++ can read the slots.
    pub fn slots_ptr(&self) -> *const Option<T> {
        self.data.as_ptr()
    }

    /// Iterate over the valid items with their index (`Iterate`).
    pub fn iter(&self) -> impl Iterator<Item = (usize, &T)> {
        self.data[..self.first_unused.min(self.data.len())].iter().enumerate().filter_map(|(i, t)| t.as_ref().map(|t| (i, t)))
    }

    fn resize_for(&mut self, index: usize) {
        debug_assert!(index >= self.data.len() && index < self.max_size);
        let old_size = self.data.len();
        let new_size = self.max_size.min(align(index + 1, self.growth_step));
        self.data.resize_with(new_size, || None);
        self.used_bitmap.resize(align(new_size, BITMAP_SIZE) / BITMAP_SIZE, 0);
        if old_size % BITMAP_SIZE != 0 {
            // Bits above the old size that were marked used are now free.
            self.used_bitmap[old_size / BITMAP_SIZE] &= !(usize::MAX << (old_size % BITMAP_SIZE));
        }
        if new_size % BITMAP_SIZE != 0 {
            // Bits above the new size are considered used.
            self.used_bitmap[new_size / BITMAP_SIZE] |= usize::MAX << (new_size % BITMAP_SIZE);
        }
    }

    fn find_first_free(&mut self) -> Option<usize> {
        for (w, &bits) in self.used_bitmap.iter().enumerate().skip(self.first_free / BITMAP_SIZE) {
            let available = !bits;
            if available != 0 {
                return Some(w * BITMAP_SIZE + available.trailing_zeros() as usize);
            }
        }
        debug_assert_eq!(self.first_unused, self.data.len());
        if self.first_unused < self.max_size {
            self.resize_for(self.first_unused);
            return Some(self.first_unused);
        }
        None
    }

    fn allocate_item(&mut self, index: usize, item: T) -> usize {
        debug_assert!(self.data[index].is_none());
        self.first_unused = self.first_unused.max(index + 1);
        self.items += 1;
        self.data[index] = Some(item);
        self.used_bitmap[index / BITMAP_SIZE] |= 1 << (index % BITMAP_SIZE);
        index
    }

    /// `GetNew`: store a new item at the first free index.
    pub fn insert(&mut self, item: T) -> Result<usize, PoolError> {
        let index = self.find_first_free().ok_or(PoolError::Full)?;
        self.first_free = index + 1;
        Ok(self.allocate_item(index, item))
    }

    /// `GetNew(size, index)`: store an item at a given index (savegame loading).
    pub fn insert_at(&mut self, index: usize, item: T) -> Result<usize, PoolError> {
        if index >= self.max_size {
            return Err(PoolError::OutOfRange);
        }
        if index >= self.data.len() {
            self.resize_for(index);
        }
        if self.data[index].is_some() {
            return Err(PoolError::InUse);
        }
        Ok(self.allocate_item(index, item))
    }

    /// `FreeItem`: remove an item, returning it.
    pub fn remove(&mut self, index: usize) -> Option<T> {
        let item = self.data.get_mut(index)?.take()?;
        self.first_free = self.first_free.min(index);
        self.items -= 1;
        self.used_bitmap[index / BITMAP_SIZE] &= !(1 << (index % BITMAP_SIZE));
        Some(item)
    }

    /// `CleanPool`: remove all items.
    pub fn clean(&mut self) {
        self.data = Vec::new();
        self.used_bitmap = Vec::new();
        self.first_unused = 0;
        self.first_free = 0;
        self.items = 0;
    }
}

pub mod ffi {
    //! Test interface: a pool of unit items, to check the allocation sequence against the C++ pool.
    use super::Pool;

    /// # Safety
    /// Returns an owned pool, to free with `rttd_test_pool_free`.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_test_pool_new(max_size: usize, growth_step: usize) -> *mut Pool<()> {
        Box::into_raw(Box::new(Pool::new("test", max_size, growth_step)))
    }

    /// # Safety
    /// `p` must come from `rttd_test_pool_new`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_test_pool_free(p: *mut Pool<()>) {
        drop(unsafe { Box::from_raw(p) });
    }

    /// Allocate; returns the index or `usize::MAX` when full.
    ///
    /// # Safety
    /// `p` must be a live pool.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_test_pool_insert(p: *mut Pool<()>) -> usize {
        unsafe { (*p).insert(()).unwrap_or(usize::MAX) }
    }

    /// # Safety
    /// `p` must be a live pool.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_test_pool_insert_at(p: *mut Pool<()>, index: usize) -> bool {
        unsafe { (*p).insert_at(index, ()).is_ok() }
    }

    /// # Safety
    /// `p` must be a live pool.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_test_pool_remove(p: *mut Pool<()>, index: usize) -> bool {
        unsafe { (*p).remove(index).is_some() }
    }

    /// # Safety
    /// `p` must be a live pool.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_test_pool_clean(p: *mut Pool<()>) {
        unsafe { (*p).clean() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocation_order() {
        let mut p: Pool<u32> = Pool::new("test", 200, 16);
        let ids: Vec<usize> = (0..70).map(|i| p.insert(i).unwrap()).collect();
        assert_eq!(ids, (0..70).collect::<Vec<_>>());
        assert_eq!(p.remove(5), Some(5));
        assert_eq!(p.remove(64), Some(64));
        assert_eq!(p.insert(100), Ok(5));
        assert_eq!(p.insert(101), Ok(64));
        assert_eq!(p.insert(102), Ok(70));
        assert_eq!(p.insert_at(150, 7), Ok(150));
        assert_eq!(p.insert_at(150, 7), Err(PoolError::InUse));
        assert_eq!(p.insert_at(200, 7), Err(PoolError::OutOfRange));
        assert_eq!(p.pool_size(), 151);
        assert_eq!(p.iter().count(), 72);
        // Fill up: 200 items at most.
        while p.insert(0).is_ok() {}
        assert_eq!(p.items, 200);
        p.clean();
        assert_eq!(p.insert(1), Ok(0));
    }
}
