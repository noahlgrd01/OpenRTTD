/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! OpenRTTD: progressive Rust port of OpenTTD.
//!
//! While the port is in progress the crate is built as a static library and linked into the
//! C++ executable. Every function exported to C++ lives in an `ffi` submodule and is prefixed
//! with `rttd_`; its C declaration is in `src/rust/rttd_ffi.h` on the C++ side.

pub mod command;
pub mod core;
pub mod economy;
pub mod industry;
pub mod ini;
pub mod landscape;
pub mod linkgraph;
pub mod map;
pub mod objects;
pub mod order;
pub mod pathfinder;
pub mod rail;
pub mod saveload;
pub mod station;
pub mod strgen;
pub mod string;
pub mod town;
pub mod townname;
pub mod vehicle;
