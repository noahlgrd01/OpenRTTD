/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the construction commands. A command returns a [`CmdResult`]: a cost, or an error that is either one of
//! the error messages of the command (translated by C++) or the error of a C++ check or sub-command, which C++ keeps
//! in its command context.

pub mod autoreplace;
pub mod company;
pub mod group;
pub mod landscape;
pub mod misc;
pub mod object;
pub mod rail;
pub mod road;
pub mod road_convert;
pub mod station;
pub mod station_build;
pub mod tree;
pub mod tunnelbridge;
pub mod vehicle;
pub mod water;
pub mod waypoint;

/// The outcome of a command.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CmdResult {
    /// 0: success with `cost`; 1: the error kept by the C++ context; 2: the error message `error`; 3: `CMD_ERROR`.
    pub status: u8,
    /// The error message of the command, by command.
    pub error: u8,
    pub cost: i64,
}

impl CmdResult {
    pub fn ok(cost: i64) -> Self {
        CmdResult { status: 0, error: 0, cost }
    }
    pub fn context_error() -> Self {
        CmdResult { status: 1, error: 0, cost: 0 }
    }
    pub fn error(e: u8) -> Self {
        CmdResult { status: 2, error: e, cost: 0 }
    }
    pub fn cmd_error() -> Self {
        CmdResult { status: 3, error: 0, cost: 0 }
    }
}
