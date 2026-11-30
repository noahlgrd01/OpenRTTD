/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Vehicle data shared in place with C++: the C++ vehicle classes inherit from these structures
//! (`src/rust/rttd_motion.h`), so the Rust controllers read and write the fields without copies.

/// Where a vehicle is and how fast it moves; layout identical to `RttdVehicleMotion`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VehicleMotion {
    pub tile: u32,
    pub x_pos: i32,
    pub y_pos: i32,
    pub z_pos: i32,
    pub cur_speed: u16,
    pub direction: u8,
    pub subspeed: u8,
    pub progress: u8,
}

/// The movement state of a road vehicle; layout identical to `RttdRoadVehicleMotion`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RoadVehicleMotion {
    pub blocked_ctr: u16,
    pub crashed_ctr: u16,
    pub state: u8,
    pub frame: u8,
    pub overtaking: u8,
    pub overtaking_ctr: u8,
    pub reverse_ctr: u8,
}

/// The movement state of a train; layout identical to `RttdTrainMotion`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrainMotion {
    pub wait_counter: u16,
    /// `TrackBits`.
    pub track: u8,
}

/// The movement state of a ship; layout identical to `RttdShipMotion`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShipMotion {
    pub rotation_x_pos: i16,
    pub rotation_y_pos: i16,
    /// `TrackBits`.
    pub state: u8,
    /// Visible direction.
    pub rotation: u8,
}

const _: () = assert!(std::mem::size_of::<ShipMotion>() == 6);
const _: () = assert!(std::mem::size_of::<TrainMotion>() == 4);
const _: () = assert!(std::mem::size_of::<VehicleMotion>() == 24);
const _: () = assert!(std::mem::size_of::<RoadVehicleMotion>() == 10);
const _: () = assert!(std::mem::offset_of!(VehicleMotion, cur_speed) == 16 && std::mem::offset_of!(VehicleMotion, progress) == 20);
const _: () = assert!(std::mem::offset_of!(RoadVehicleMotion, state) == 4 && std::mem::offset_of!(RoadVehicleMotion, reverse_ctr) == 8);
