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

pub mod ffi {
    use super::{SUBSIDIES, Subsidy};
    crate::object_pool_ffi!(SUBSIDIES: Subsidy;
        rttd_subsidy_get, rttd_subsidy_pool_size, rttd_subsidy_num_items, rttd_subsidy_can_allocate,
        rttd_subsidy_insert, rttd_subsidy_insert_at, rttd_subsidy_remove, rttd_subsidy_clean);
}
