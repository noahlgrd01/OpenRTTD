/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! `IndividualRoadVehicleController` (`src/roadveh_cmd.cpp`): moving one part of a road vehicle by one frame of
//! the drive data of its tile, entering the next tile, turning around, overtaking and stopping. The fields of the
//! vehicle are shared in place ([`super::motion`]); the pathfinder, road stops, tile entry, cache and viewport
//! updates are C++ callbacks.

use super::motion::{RoadVehicleMotion, VehicleMotion};
use super::road::{Candidate, Query, find_blocking_in, sliding_direction};
use super::tile_hash::{self, Node};
use crate::map::MapState;
use crate::map::tile::TileType;
use std::ffi::c_void;

/// An opaque `RoadVehicle *`.
pub type Veh = *mut c_void;

/// `RDE_NEXT_TILE`.
const RDE_NEXT_TILE: u8 = 0x80;
/// `RDE_TURNED`.
const RDE_TURNED: u8 = 0x40;

const RVC_DEFAULT_START_FRAME: u8 = 0;
const RVC_TURN_AROUND_START_FRAME: u8 = 1;
const RVC_START_FRAME_AFTER_LONG_TRAM: u8 = 21;
const RVC_TURN_AROUND_START_FRAME_SHORT_TRAM: u8 = 16;

const RVSB_IN_DEPOT: u8 = 0xFE;
const RVSB_WORMHOLE: u8 = 0xFF;
const RVS_DRIVE_SIDE: u8 = 4;
const RVS_IN_DT_ROAD_STOP: u8 = 6;
const RVSB_IN_ROAD_STOP: u8 = 1 << 5;
const RVSB_IN_DT_ROAD_STOP: u8 = 1 << 6;
/// `Trackdir::End`.
const TRACKDIR_END: u8 = 16;
const RVSB_IN_ROAD_STOP_END: u8 = RVSB_IN_ROAD_STOP + TRACKDIR_END;
const RVSB_IN_DT_ROAD_STOP_END: u8 = RVSB_IN_DT_ROAD_STOP + TRACKDIR_END;
const RVSB_ROAD_STOP_TRACKDIR_MASK: u8 = 0x09;
/// `RV_OVERTAKE_TIMEOUT`.
const RV_OVERTAKE_TIMEOUT: u8 = 35;

/// `Trackdir::Invalid`.
pub const TRACKDIR_INVALID: u8 = 0xFF;
/// `_road_reverse_table`: reversing trackdirs by entry direction.
const ROAD_REVERSE: [u8; 4] = [6, 7, 14, 15];

/// `VehicleEnterTileState` bits.
const VETS_ENTERED_WORMHOLE: u8 = 1 << 1;
const VETS_CANNOT_ENTER: u8 = 1 << 2;

/// Results of [`RoadHost::tram_reverse`].
pub mod tram_reverse {
    /// Take the big corner over the next tile.
    pub const BIG: u8 = 0;
    /// Take the small corner on the current tile.
    pub const SMALL: u8 = 1;
    /// The company can build the track on the next tile: wait for it.
    pub const WAIT: u8 = 2;
}

/// Results of [`RoadHost::at_stop`].
pub mod at_stop {
    /// Go on with the frame.
    pub const CONTINUE: i32 = 0;
    /// The vehicle advanced inside the stop: the step succeeded.
    pub const MOVED: i32 = 1;
    /// The vehicle stops (arrived or waiting): the step failed.
    pub const STOP: i32 = 2;
}

/// One frame of the drive data: position in the tile, or `RDE_*` markers in `x`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoadDriveEntry {
    pub x: u8,
    pub y: u8,
}

/// The C++ side of the controller; every function gets the `RoadVehicle *`.
#[repr(C)]
pub struct RoadHost {
    /// `_road_drive_data`: for road and tram, the frames of each trackdir (with the drive side bit).
    pub drive_data: [*const *const RoadDriveEntry; 2],
    /// `GetOtherTunnelBridgeEnd`.
    pub other_tunnel_bridge_end: unsafe extern "C" fn(tile: u32) -> u32,
    /// A vehicle not in a road stop has `u` in front: overtake, follow, or load when stuck in a drive-through stop.
    pub blocked_in_front: unsafe extern "C" fn(v: Veh, u: Veh),
    /// `VehicleEnterTile`, as `VehicleEnterTileStates` bits.
    pub enter_tile: unsafe extern "C" fn(v: Veh, tile: u32, x: i32, y: i32) -> u8,
    /// `UpdatePosition`.
    pub update_position: unsafe extern "C" fn(v: Veh),
    /// `UpdateInclination(new_tile, update_delta)`: returns the old z.
    pub update_inclination: unsafe extern "C" fn(v: Veh, new_tile: bool, update_delta: bool) -> i32,
    /// `Vehicle::UpdateViewport(true)` (`full` false) or `UpdateViewport(true, true)` (`full` true).
    pub update_viewport: unsafe extern "C" fn(v: Veh, full: bool),
    /// `VehState::Hidden`.
    pub is_hidden: unsafe extern "C" fn(v: Veh) -> bool,
    /// `RoadFindPathToDest`.
    pub find_path: unsafe extern "C" fn(v: Veh, tile: u32, enterdir: u8) -> u8,
    /// `FollowPreviousRoadVehicle`.
    pub follow_previous: unsafe extern "C" fn(v: Veh, prev: Veh, tile: u32, enterdir: u8, already_reversed: bool) -> u8,
    /// `HasTileAnyRoadType(tile, v->compatible_roadtypes)`.
    pub has_compatible_road: unsafe extern "C" fn(v: Veh, tile: u32) -> bool,
    /// How a tram turns around towards `tile` with reversing trackdir `dir` ([`tram_reverse`]).
    pub tram_reverse: unsafe extern "C" fn(v: Veh, tile: u32, dir: u8) -> u8,
    /// A normal road tile with one way roads.
    pub one_way_road: unsafe extern "C" fn(tile: u32) -> bool,
    /// `v->path.emplace_back(dir, tile)`.
    pub push_path: unsafe extern "C" fn(v: Veh, dir: u8, tile: u32),
    /// Leaving or continuing a road stop towards `tile` with `dir`: the trackdir to use, or -1 to wait.
    pub road_stop_transition: unsafe extern "C" fn(v: Veh, tile: u32, dir: u8) -> i32,
    /// The vehicle moved from `old_tile` to its tile: update the caches when the road type changed.
    pub changed_tile: unsafe extern "C" fn(v: Veh, old_tile: u32),
    /// A tram turning around on a tile with a single tram road bit (not a depot).
    pub tram_single_bit: unsafe extern "C" fn(v: Veh) -> bool,
    /// Release the next part from the depot when it is time.
    pub depot_release_next: unsafe extern "C" fn(v: Veh),
    /// The front vehicle at frame position `x`, `y`: arriving at or leaving a road stop ([`at_stop`]).
    pub at_stop: unsafe extern "C" fn(v: Veh, x: i32, y: i32) -> i32,
    /// Free a leave station order in a drive-through stop.
    pub leave_station_dt: unsafe extern "C" fn(v: Veh),
    /// A following part lost its way.
    pub disconnected: unsafe extern "C" fn(v: Veh) -> !,
    /// `UpdateSpeed()` of the front vehicle: the distance to advance.
    pub update_speed: unsafe extern "C" fn(v: Veh) -> i32,
    /// `Next()`, or null.
    pub next: unsafe extern "C" fn(v: Veh) -> Veh,
    /// The controller parameters of a part.
    pub params: unsafe extern "C" fn(v: Veh) -> RoadParams,
    /// `RoadVehCheckTrainCrash`.
    pub check_train_crash: unsafe extern "C" fn(v: Veh) -> bool,
    /// After moving: `SetLastSpeed` and the viewports of the visible parts.
    pub finish_move: unsafe extern "C" fn(v: Veh),
    /// `UpdatePosition`, then `RoadZPosAffectSpeed(v, UpdateInclination(new_tile, true))`.
    pub step_to: unsafe extern "C" fn(v: Veh, new_tile: bool),
    /// Offsets of the motion fields in a `RoadVehicle` (the C++ base class subobjects).
    pub motion_offset: isize,
    pub road_motion_offset: isize,
    /// Offset of `Vehicle::first` in a `Vehicle`.
    pub first_offset: isize,
}

impl RoadHost {
    fn motion_of(&self, v: Veh) -> *mut VehicleMotion {
        unsafe { (v as *mut u8).offset(self.motion_offset) as *mut VehicleMotion }
    }

    fn road_motion_of(&self, v: Veh) -> *mut RoadVehicleMotion {
        unsafe { (v as *mut u8).offset(self.road_motion_offset) as *mut RoadVehicleMotion }
    }

    /// `Vehicle::First()` of any vehicle.
    fn first_of(&self, v: Veh) -> Veh {
        unsafe { *((v as *const u8).offset(self.first_offset) as *const Veh) }
    }
}

const VEH_ROAD: u8 = 1;

/// Blocking vehicles are searched within this distance (`VehiclesNearTileXY(x, y, 8)`).
const CLOSE_DISTANCE: u32 = 8;

/// `RoadVehFindCloseTo`: the road vehicle blocking the front vehicle `v` moving to `(x, y)` in `dir`, or null.
/// After being blocked for 1480 checks (with `update_blocked_ctr`), a vehicle drives through.
///
/// # Safety
/// `v` must be a valid front `RoadVehicle *`; the tile hash must be up to date.
pub unsafe fn find_close_to(h: &RoadHost, v: Veh, x: i32, y: i32, dir: u8, update_blocked_ctr: bool) -> Veh {
    let m = h.motion_of(v);
    let r = h.road_motion_of(v);
    unsafe {
        if (*r).reverse_ctr != 0 {
            return std::ptr::null_mut();
        }

        let candidate = |(index, n): (u32, &Node)| {
            let um = &*n.motion;
            let is_road = n.vtype == VEH_ROAD;
            let c = Candidate {
                x_pos: um.x_pos,
                y_pos: um.y_pos,
                z_pos: um.z_pos,
                index,
                first: h.first_of(n.veh) as usize,
                direction: um.direction,
                is_road,
                in_depot: is_road && (*h.road_motion_of(n.veh)).state == RVSB_IN_DEPOT,
            };
            (c, n.veh)
        };
        let q = Query { x, y, z_pos: (*m).z_pos, first: v as usize, dir };
        let hash = tile_hash::hash();
        let best = if (*r).state == RVSB_WORMHOLE {
            let tile = (*m).tile;
            let other = (h.other_tunnel_bridge_end)(tile);
            let on = |t: u32| hash.on_tile(t, map().tile_x(t), map().tile_y(t));
            // Only road vehicles can block: skip the others before reading their state.
            find_blocking_in(&q, on(tile).chain(on(other)).filter(|(_, n)| n.vtype == VEH_ROAD).map(candidate))
        } else {
            find_blocking_in(&q, hash.near(x, y, CLOSE_DISTANCE).filter(|(_, n)| n.vtype == VEH_ROAD).map(candidate))
        };

        match best {
            None => {
                (*r).blocked_ctr = 0;
                std::ptr::null_mut()
            }
            Some(u) => {
                if update_blocked_ctr {
                    (*r).blocked_ctr = (*r).blocked_ctr.wrapping_add(1);
                    if (*r).blocked_ctr > 1480 {
                        return std::ptr::null_mut();
                    }
                }
                u
            }
        }
    }
}

/// Per call settings and vehicle properties.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoadParams {
    /// The vehicle is the front engine.
    pub front: bool,
    /// The vehicle is a tram (`RoadTramType::Tram`).
    pub tram: bool,
    /// `_settings_game.vehicle.road_side`.
    pub road_side: u8,
    /// `roadveh_acceleration_model == AccelerationModel::Original`.
    pub original_acceleration: bool,
}

/// The fields are shared with C++, which changes them in the callbacks: they are reached through raw pointers
/// and only borrowed for single accesses.
struct Ctl<'a> {
    h: &'a RoadHost,
    v: Veh,
    mp: *mut VehicleMotion,
    rp: *mut RoadVehicleMotion,
    p: RoadParams,
}

fn is_reversing(dir: u8) -> bool {
    dir & 0x07 >= 6
}

fn is_straight(dir: u8) -> bool {
    dir & 0x06 == 0
}

fn inside(v: u8, min: u8, max: u8) -> bool {
    v >= min && v < max
}

/// `GetNewVehiclePos` deltas by direction.
const DELTA: [(i32, i32); 8] = [(-1, -1), (-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1)];

/// The map; the controller only runs while it is allocated and nothing else changes it.
fn map() -> &'static MapState {
    unsafe { crate::map::map() }
}

/// A road tile that is not a depot (`GetRoadTileType`, in bits 6..7 of m5).
fn is_plain_road(tile: u32) -> bool {
    let m = map();
    m.is_tile_type(tile, TileType::Road) && m.base(tile).m5 >> 6 != 2
}

/// `IsRoadDepotTile`.
fn is_road_depot(tile: u32) -> bool {
    let m = map();
    m.is_tile_type(tile, TileType::Road) && m.base(tile).m5 >> 6 == 2
}

fn tile_virt_xy(x: i32, y: i32) -> u32 {
    map().tile_xy((x as u32) >> 4, (y as u32) >> 4)
}

impl Ctl<'_> {
    #[allow(clippy::mut_from_ref)]
    fn m(&self) -> &mut VehicleMotion {
        unsafe { &mut *self.mp }
    }

    #[allow(clippy::mut_from_ref)]
    fn r(&self) -> &mut RoadVehicleMotion {
        unsafe { &mut *self.rp }
    }

    fn drive(&self, index: usize) -> *const RoadDriveEntry {
        unsafe { *self.h.drive_data[self.p.tram as usize].add(index) }
    }

    fn side(&self) -> usize {
        (self.p.road_side as usize) << RVS_DRIVE_SIDE
    }

    fn sliding(&self, x: i32, y: i32) -> u8 {
        sliding_direction(self.m().x_pos, self.m().y_pos, self.m().direction, x, y)
    }

    fn turn_slowdown(&mut self, new_dir: u8) {
        if new_dir != self.m().direction {
            self.m().direction = new_dir;
            if self.p.original_acceleration {
                self.m().cur_speed -= self.m().cur_speed >> 2;
            }
        }
    }

    /// Move to `x`, `y`: position, inclination and its effect on the speed in one call.
    fn step_to(&mut self, x: i32, y: i32, new_tile: bool) {
        self.m().x_pos = x;
        self.m().y_pos = y;
        unsafe { (self.h.step_to)(self.v, new_tile) }
    }

    /// `VehicleEnterTile`; entering a road tile other than a depot does nothing.
    fn enter(&self, tile: u32, x: i32, y: i32) -> u8 {
        if is_plain_road(tile) {
            return 0;
        }
        unsafe { (self.h.enter_tile)(self.v, tile, x, y) }
    }

    fn set_xy(&mut self, x: i32, y: i32) {
        self.m().x_pos = x;
        self.m().y_pos = y;
        unsafe { (self.h.update_position)(self.v) }
    }

    fn wait(&mut self) -> bool {
        self.m().cur_speed = 0;
        false
    }

    /// The front vehicle checks for a vehicle at the position it moves to; true when blocked.
    fn blocked(&mut self, x: i32, y: i32, dir: u8, path: Option<(u8, u32)>) -> bool {
        if !self.p.front {
            return false;
        }
        let u = unsafe { find_close_to(self.h, self.v, x, y, dir, true) };
        if u.is_null() {
            return false;
        }
        self.m().cur_speed = unsafe { (*self.h.motion_of(self.h.first_of(u))).cur_speed };
        if let Some((dir, tile)) = path {
            /* We might be blocked, prevent pathfinding rerun as we already know where we are heading to. */
            unsafe { (self.h.push_path)(self.v, dir, tile) };
        }
        true
    }

    fn run(&mut self, prev: Veh) -> bool {
        let h = self.h;
        let v = self.v;

        if self.r().overtaking != 0 {
            if map().is_tile_type(self.m().tile, TileType::Station) {
                /* Force us to be not overtaking! */
                self.r().overtaking = 0;
            } else {
                self.r().overtaking_ctr = self.r().overtaking_ctr.wrapping_add(1);
                /* Only abort overtaking on straight roads, a corner could leave the vehicle out of bounds. */
                if self.r().overtaking_ctr >= RV_OVERTAKE_TIMEOUT && self.r().state < RVSB_IN_ROAD_STOP && is_straight(self.r().state) {
                    self.r().overtaking = 0;
                }
            }
        }

        /* An articulated part in a depot waits until the previous part activates it. */
        if self.r().state == RVSB_IN_DEPOT {
            return true;
        }

        if self.r().state == RVSB_WORMHOLE {
            /* Entering a depot, or on a bridge or in a tunnel. */
            let (dx, dy) = DELTA[self.m().direction as usize];
            let (x, y) = (self.m().x_pos + dx, self.m().y_pos + dy);
            let new_tile = tile_virt_xy(x, y);

            if self.blocked(x, y, self.m().direction, None) {
                return false;
            }

            if map().is_tile_type(new_tile, TileType::TunnelBridge) && unsafe { (h.enter_tile)(v, new_tile, x, y) } & VETS_ENTERED_WORMHOLE != 0 {
                /* Vehicle has just entered a bridge or tunnel. */
                self.set_xy(x, y);
                unsafe { (h.update_inclination)(v, true, true) };
                return true;
            }

            self.set_xy(x, y);
            if !unsafe { (h.is_hidden)(v) } {
                unsafe { (h.update_viewport)(v, false) };
            }
            return true;
        }

        /* Move data for the next frame; drive-through road stops use the straight road data of their entry. */
        let state = if self.r().state & (1 << RVS_IN_DT_ROAD_STOP) != 0 { self.r().state & RVSB_ROAD_STOP_TRACKDIR_MASK } else { self.r().state };
        let index = (state as usize + self.side()) ^ self.r().overtaking as usize;
        let rd = unsafe { *self.drive(index).add(self.r().frame as usize + 1) };

        if rd.x & RDE_NEXT_TILE != 0 {
            return self.next_tile(prev, rd);
        }
        if rd.x & RDE_TURNED != 0 {
            return self.turned(prev, rd);
        }

        /* Not entering a new tile: maybe release the next part from the depot. */
        if is_road_depot(self.m().tile) {
            unsafe { (h.depot_release_next)(v) };
        }

        let x = (self.m().x_pos & !15) + (rd.x & 15) as i32;
        let y = (self.m().y_pos & !15) + (rd.y & 15) as i32;
        let new_dir = self.sliding(x, y);

        if self.p.front && !inside(self.r().state, RVSB_IN_ROAD_STOP, RVSB_IN_ROAD_STOP_END) {
            /* Not in a road stop: check for a vehicle to overtake. */
            let u = unsafe { find_close_to(h, v, x, y, new_dir, true) };
            if !u.is_null() {
                unsafe { (h.blocked_in_front)(v, u) };
                return false;
            }
        }

        if new_dir != self.m().direction {
            self.turn_slowdown(new_dir);
            /* Curves take one more frame per turning direction, so a following part can keep up. */
            unsafe { (h.update_viewport)(v, true) };
            return true;
        }

        let in_stop =
            inside(self.r().state, RVSB_IN_ROAD_STOP, RVSB_IN_ROAD_STOP_END) || inside(self.r().state, RVSB_IN_DT_ROAD_STOP, RVSB_IN_DT_ROAD_STOP_END);
        match if self.p.front && in_stop { unsafe { (h.at_stop)(v, x, y) } } else { at_stop::CONTINUE } {
            at_stop::MOVED => return true,
            at_stop::STOP => return false,
            _ => {}
        }

        /* Stop position in a depot, entry onto a bridge or into a tunnel. */
        let vets = self.enter(self.m().tile, x, y);
        if vets & VETS_CANNOT_ENTER != 0 {
            return self.wait();
        }
        if map().is_tile_type(self.m().tile, TileType::Station) {
            unsafe { (h.leave_station_dt)(v) };
        }

        /* Next frame, unless at a stop position in a depot or entering a tunnel or bridge. */
        if vets & VETS_ENTERED_WORMHOLE == 0 {
            self.r().frame = self.r().frame.wrapping_add(1);
        }
        self.step_to(x, y, false);
        true
    }

    fn next_tile(&mut self, prev: Veh, rd: RoadDriveEntry) -> bool {
        let h = self.h;
        let v = self.v;
        let diagdir = rd.x & 3;
        let mut tile = map().tile_add_diagdir(self.m().tile, diagdir as usize);

        let mut dir = if self.p.front {
            /* The front engine looks for the right path. */
            if unsafe { (h.has_compatible_road)(v, tile) } { unsafe { (h.find_path)(v, tile, diagdir) } } else { ROAD_REVERSE[diagdir as usize] }
        } else {
            unsafe { (h.follow_previous)(v, prev, tile, diagdir, false) }
        };

        if dir == TRACKDIR_INVALID {
            if !self.p.front {
                unsafe { (h.disconnected)(v) };
            }
            return self.wait();
        }

        loop {
            let mut start_frame = RVC_DEFAULT_START_FRAME;
            if is_reversing(dir) {
                /* When turning around we can't be overtaking. */
                self.r().overtaking = 0;
                if self.p.tram {
                    match unsafe { (h.tram_reverse)(v, tile, dir) } {
                        tram_reverse::BIG => {}
                        tram_reverse::SMALL => {
                            /* Turn around at the end of the track on this tile. */
                            tile = self.m().tile;
                            start_frame = RVC_TURN_AROUND_START_FRAME_SHORT_TRAM;
                        }
                        _ => return self.wait(),
                    }
                } else if unsafe { (h.one_way_road)(self.m().tile) } {
                    return self.wait();
                } else {
                    tile = self.m().tile;
                }
            }

            /* Position of the first frame on the new tile. */
            let rdp = self.drive((dir as usize + self.side()) ^ self.r().overtaking as usize);
            let first = unsafe { *rdp.add(start_frame as usize) };
            let m = map();
            let x = (m.tile_x(tile) * 16) as i32 + first.x as i32;
            let y = (m.tile_y(tile) * 16) as i32 + first.y as i32;

            let new_dir = self.sliding(x, y);
            if self.blocked(x, y, new_dir, Some((dir, tile))) {
                return false;
            }

            let vets = self.enter(tile, x, y);
            if vets & VETS_CANNOT_ENTER != 0 {
                if !m.is_tile_type(tile, TileType::TunnelBridge) {
                    return self.wait();
                }
                /* Try an about turn to re-enter the previous tile. */
                dir = ROAD_REVERSE[diagdir as usize];
                continue;
            }

            if inside(self.r().state, RVSB_IN_ROAD_STOP, RVSB_IN_DT_ROAD_STOP_END) && m.is_tile_type(self.m().tile, TileType::Station) {
                let d = unsafe { (h.road_stop_transition)(v, tile, dir) };
                if d < 0 {
                    return self.wait();
                }
                dir = d as u8;
            }

            if vets & VETS_ENTERED_WORMHOLE == 0 {
                let old_tile = self.m().tile;
                self.m().tile = tile;
                self.r().state = dir;
                self.r().frame = start_frame;
                unsafe { (h.changed_tile)(v, old_tile) };
            }
            self.turn_slowdown(new_dir);
            self.step_to(x, y, true);
            return true;
        }
    }

    fn turned(&mut self, prev: Veh, rd: RoadDriveEntry) -> bool {
        let h = self.h;
        let v = self.v;
        let diagdir = rd.x & 3;
        let mut start_frame = RVC_TURN_AROUND_START_FRAME;

        let dir = if self.p.tram && unsafe { (h.tram_single_bit)(v) } {
            /* A tram that took the big corner on a single tram road bit: advance one frame in the big corner data,
             * with the driving direction set to show the turn properly. */
            start_frame = RVC_START_FRAME_AFTER_LONG_TRAM;
            [14, 15, 6, 7][diagdir as usize]
        } else if self.p.front {
            unsafe { (h.find_path)(v, self.m().tile, diagdir) }
        } else {
            unsafe { (h.follow_previous)(v, prev, self.m().tile, diagdir, true) }
        };

        if dir == TRACKDIR_INVALID {
            return self.wait();
        }

        let rdp = self.drive(self.side() + dir as usize);
        let first = unsafe { *rdp.add(start_frame as usize) };
        let m = map();
        let x = (m.tile_x(self.m().tile) * 16) as i32 + first.x as i32;
        let y = (m.tile_y(self.m().tile) * 16) as i32 + first.y as i32;

        let new_dir = self.sliding(x, y);
        if self.blocked(x, y, new_dir, Some((dir, self.m().tile))) {
            return false;
        }

        let vets = self.enter(self.m().tile, x, y);
        if vets & VETS_CANNOT_ENTER != 0 {
            return self.wait();
        }

        self.r().state = dir;
        self.r().frame = start_frame;
        self.turn_slowdown(new_dir);
        self.step_to(x, y, true);
        true
    }
}

/// `IndividualRoadVehicleController`: move one part one frame; false when blocked.
///
/// # Safety
/// The pointers must be valid; `m` and `r` are the motion fields of the vehicle `v`.
pub unsafe fn individual_controller(h: &RoadHost, v: Veh, prev: Veh, m: *mut VehicleMotion, r: *mut RoadVehicleMotion, p: RoadParams) -> bool {
    let mut c = Ctl { h, v, mp: m, rp: r, p };
    c.run(prev)
}

/// `GetAdvanceDistance`: diagonal directions cross a tile axially, the others its corners.
fn advance_distance(direction: u8) -> i32 {
    if direction & 1 != 0 { 192 } else { 256 }
}

/// The movement part of `RoadVehController`: advance all parts of the front vehicle `v` as far as its speed allows.
///
/// # Safety
/// `v` must be a valid front `RoadVehicle *` and the callbacks must be valid.
pub unsafe fn advance(h: &RoadHost, v: Veh) {
    unsafe {
        let m = h.motion_of(v);
        let mut j = (h.update_speed)(v);
        let mut adv = advance_distance((*m).direction);
        let mut blocked = false;
        while j >= adv {
            j -= adv;
            let mut prev: Veh = std::ptr::null_mut();
            let mut u = v;
            while !u.is_null() {
                if !individual_controller(h, u, prev, h.motion_of(u), h.road_motion_of(u), (h.params)(u)) {
                    blocked = true;
                    break;
                }
                prev = u;
                u = (h.next)(u);
            }
            if blocked {
                break;
            }
            /* Distance to the next map position. */
            adv = advance_distance((*m).direction);
            /* Test for a collision, but only if another movement will occur. */
            if j >= adv && (h.check_train_crash)(v) {
                break;
            }
        }
        (h.finish_move)(v);
        /* A blocked vehicle gets the maximum progress, so it does not accelerate before it can move again. */
        if (*m).progress == 0 {
            (*m).progress = if blocked { adv - 1 } else { j } as u8;
        }
    }
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// See [`individual_controller`].
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_roadveh_individual_controller(
        h: *const RoadHost,
        v: Veh,
        prev: Veh,
        m: *mut VehicleMotion,
        r: *mut RoadVehicleMotion,
        p: RoadParams,
    ) -> bool {
        unsafe { individual_controller(&*h, v, prev, m, r, p) }
    }

    /// # Safety
    /// See [`advance`].
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_roadveh_advance(h: *const RoadHost, v: Veh) {
        unsafe { advance(&*h, v) }
    }

    /// # Safety
    /// See [`find_close_to`].
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_roadveh_find_close_to(h: *const RoadHost, v: Veh, x: i32, y: i32, dir: u8, update_blocked_ctr: bool) -> Veh {
        unsafe { find_close_to(&*h, v, x, y, dir, update_blocked_ctr) }
    }
}
