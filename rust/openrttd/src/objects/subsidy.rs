/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Storage of subsidies (`Subsidy` in `src/subsidy_base.h`). The subsidy logic is still C++.

use crate::core::pool::Pool;

/// Source or destination of cargo (`Source`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    /// Industry, town or company index; `INVALID_SOURCE` if unknown.
    pub id: u16,
    /// `SourceType`: 0 industry, 1 town, 2 headquarters.
    pub kind: u8,
}

/// `Source::Invalid`.
pub const INVALID_SOURCE: u16 = 0xFFFF;

/// A subsidy, offered or awarded; layout identical to the C++ `Subsidy`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subsidy {
    /// Index in the pool (`SubsidyID`).
    pub index: u16,
    /// Subsidised cargo (`CargoType`), `INVALID_CARGO` (0xFF) when invalid.
    pub cargo_type: u8,
    /// Remaining months during which the subsidy is valid.
    pub remaining: u16,
    /// Company the subsidy is awarded to, or `INVALID_COMPANY` (0xFF).
    pub awarded: u8,
    pub src: Source,
    pub dst: Source,
}

impl Default for Subsidy {
    fn default() -> Self {
        let none = Source { id: INVALID_SOURCE, kind: 0 };
        Subsidy { index: 0xFFFF, cargo_type: 0xFF, remaining: 0, awarded: 0xFF, src: none, dst: none }
    }
}

const _: () = assert!(size_of::<Subsidy>() == 16);

/// `SubsidyPool`: 256 subsidies, growing one by one.
pub static mut SUBSIDIES: Pool<Box<Subsidy>> = Pool::new("Subsidy", 256, 1);

#[allow(clippy::deref_addrof)]
fn subsidies() -> &'static mut Pool<Box<Subsidy>> {
    // SAFETY: game state is only touched from the game loop thread.
    unsafe { &mut *(&raw mut SUBSIDIES) }
}

/// \`CheckSubsidyDuplicate\`: a subsidy for this cargo and route already exists.
pub fn is_duplicate(pool: &Pool<Box<Subsidy>>, cargo_type: u8, src: Source, dst: Source) -> bool {
    pool.iter().any(|(_, s)| s.cargo_type == cargo_type && s.src == src && s.dst == dst)
}

/// Indices of the subsidies with \`source\` as source or destination (\`DeleteSubsidyWith\`).
pub fn with_source(pool: &Pool<Box<Subsidy>>, source: Source) -> Vec<usize> {
    pool.iter().filter(|(_, s)| s.src == source || s.dst == source).map(|(i, _)| i).collect()
}

/// Monthly update: decrement the remaining months of every subsidy (\`_economy_subsidies_monthly\`) and
/// return the indices of the expired ones, in index order; they are removed by the caller.
pub fn decrement_months(pool: &mut Pool<Box<Subsidy>>) -> Vec<usize> {
    let indices: Vec<usize> = pool.iter().map(|(i, _)| i).collect();
    let mut expired = Vec::new();
    for i in indices {
        let s = pool.get_mut(i).unwrap();
        s.remaining = s.remaining.wrapping_sub(1);
        if s.remaining == 0 {
            expired.push(i);
        }
    }
    expired
}

pub mod logic_ffi {
    use super::{Source, decrement_months, is_duplicate, subsidies, with_source};

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_subsidy_is_duplicate(cargo_type: u8, src: Source, dst: Source) -> bool {
        is_duplicate(subsidies(), cargo_type, src, dst)
    }

    /// Write up to \`cap\` indices of the subsidies linked to \`source\` to \`out\`; returns their number.
    ///
    /// # Safety
    /// \`out\` must be valid for \`cap\` entries.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_subsidy_with_source(source: Source, out: *mut u16, cap: usize) -> usize {
        let v = with_source(subsidies(), source);
        for (k, &i) in v.iter().take(cap).enumerate() {
            unsafe { *out.add(k) = i as u16 };
        }
        v.len()
    }

    /// Decrement all subsidies; write the expired indices (at most \`cap\`) to \`out\` and return their number.
    ///
    /// # Safety
    /// \`out\` must be valid for \`cap\` entries.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_subsidy_decrement_months(out: *mut u16, cap: usize) -> usize {
        let v = decrement_months(subsidies());
        for (k, &i) in v.iter().take(cap).enumerate() {
            unsafe { *out.add(k) = i as u16 };
        }
        v.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logic() {
        let mut p: Pool<Box<Subsidy>> = Pool::new("Subsidy", 256, 1);
        let town = |id| Source { id, kind: 1 };
        for (i, rem) in [3u16, 1, 2].iter().enumerate() {
            p.insert(Box::new(Subsidy { index: i as u16, cargo_type: 0, remaining: *rem, awarded: 0xFF, src: town(i as u16), dst: town(9) })).unwrap();
        }
        assert!(is_duplicate(&p, 0, town(1), town(9)));
        assert!(!is_duplicate(&p, 1, town(1), town(9)));
        assert_eq!(with_source(&p, town(9)), vec![0, 1, 2]);
        assert_eq!(with_source(&p, town(2)), vec![2]);
        assert_eq!(decrement_months(&mut p), vec![1]);
        assert_eq!(p.get(0).unwrap().remaining, 2);
    }
}

pub mod ffi {
    use super::{SUBSIDIES, Subsidy};
    crate::object_pool_ffi!(SUBSIDIES: Subsidy;
        rttd_subsidy_get, rttd_subsidy_pool_size, rttd_subsidy_num_items, rttd_subsidy_can_allocate,
        rttd_subsidy_insert, rttd_subsidy_insert_at, rttd_subsidy_remove, rttd_subsidy_clean);
}
