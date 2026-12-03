/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the vehicle code.

pub mod aircraft;
pub mod aircraft_states;
pub mod airport;
pub mod breakdown;
pub mod disaster;
pub mod effect;
pub mod engine;
pub mod fta;
pub mod motion;
pub mod physics;
pub mod road;
pub mod road_controller;
pub mod ship_controller;
pub mod tile_hash;
pub mod train_controller;
pub mod train_loco;
pub mod train_speed;
