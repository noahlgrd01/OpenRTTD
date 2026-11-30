/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Movement helpers of road vehicles (`src/roadveh_cmd.cpp`): search of the vehicle blocking the way,
//! new and sliding directions, bounding box, current maximum speed and the effect of slopes on the speed.

/// `VEHICLE_LENGTH`: length of a full vehicle in eighths of a tile.
pub const VEHICLE_LENGTH: u32 = 8;
/// `RVSB_TRACKDIR_MASK`.
pub const RVSB_TRACKDIR_MASK: u8 = 0x0F;
/// `RVSB_WORMHOLE`: the vehicle is in a tunnel or on a bridge.
pub const RVSB_WORMHOLE: u8 = 0xFF;
/// `Direction::Invalid`.
pub const INVALID_DIRECTION: u8 = 0xFF;

/// `IsDiagonalDirection`.
#[inline]
pub fn is_diagonal_direction(dir: u8) -> bool {
    dir & 1 != 0
}

/// `IsReversingRoadTrackdir`.
#[inline]
pub fn is_reversing_road_trackdir(td: u8) -> bool {
    td & 0x07 >= 6
}

/// Vehicle seen by the blocking search; layout identical to `RttdRoadVehCandidate`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Candidate {
    pub x_pos: i32,
    pub y_pos: i32,
    pub z_pos: i32,
    /// `VehicleID`.
    pub index: u32,
    /// `VehicleID` of the first vehicle of the chain.
    pub first: u32,
    pub direction: u8,
    /// `VehicleType::Road`.
    pub is_road: bool,
    /// `Vehicle::IsInDepot()`.
    pub in_depot: bool,
}

/// Searching vehicle of the blocking search; layout identical to `RttdRoadVehQuery`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Query {
    /// Position the vehicle is about to move to.
    pub x: i32,
    pub y: i32,
    /// Height of the searching vehicle.
    pub z_pos: i32,
    /// `VehicleID` of the first vehicle of the searching chain.
    pub first: u32,
    /// Direction the vehicle is about to move in.
    pub dir: u8,
}

const DIST_X: [i8; 8] = [-4, -8, -4, -1, 4, 8, 4, 1];
const DIST_Y: [i8; 8] = [-4, -1, 4, 8, 4, 1, -4, -8];

fn is_close_on_axis(dist: i32, diff: i32) -> bool {
    if dist < 0 { diff > dist && diff <= 0 } else { diff < dist && diff >= 0 }
}

/// `FindClosestBlockingRoadVeh` over all candidates: index in `candidates` of the closest road vehicle in the way,
/// by distance and then `VehicleID`.
pub fn find_blocking(q: &Query, candidates: &[Candidate]) -> Option<usize> {
    let mut best: Option<usize> = None;
    let mut best_diff = u32::MAX;
    for (i, v) in candidates.iter().enumerate() {
        let x_diff = v.x_pos.wrapping_sub(q.x);
        let y_diff = v.y_pos.wrapping_sub(q.y);

        // Not a close road vehicle when it's not a road vehicle, in the depot, or ourself.
        if !v.is_road || v.in_depot || q.first == v.first {
            continue;
        }
        // Not close when at a different height or when going in a different direction.
        if v.z_pos.wrapping_sub(q.z_pos).wrapping_abs() >= 6 || v.direction != q.dir {
            continue;
        }
        let diff = x_diff.wrapping_abs().wrapping_add(y_diff.wrapping_abs()) as u32;
        if diff > best_diff || (diff == best_diff && best.is_some_and(|b| v.index > candidates[b].index)) {
            continue;
        }
        let d = (v.direction & 7) as usize;
        if is_close_on_axis(DIST_X[d] as i32, x_diff) && is_close_on_axis(DIST_Y[d] as i32, y_diff) {
            best = Some(i);
            best_diff = diff;
        }
    }
    best
}

/// `RoadVehGetNewDirection`: direction towards the position (x, y) one step away, or the current direction.
pub fn new_direction(x_pos: i32, y_pos: i32, direction: u8, x: i32, y: i32) -> u8 {
    const NEW_DIR: [u8; 11] = [0, 7, 6, INVALID_DIRECTION, 1, 0, 5, INVALID_DIRECTION, 2, 3, 4];
    let x = x.wrapping_sub(x_pos).wrapping_add(1);
    let y = y.wrapping_sub(y_pos).wrapping_add(1);
    if x as u32 > 2 || y as u32 > 2 {
        return direction;
    }
    NEW_DIR[(y * 4 + x) as usize]
}

/// `RoadVehGetSlidingDirection`: turn at most 45 degrees towards the new direction.
pub fn sliding_direction(x_pos: i32, y_pos: i32, direction: u8, x: i32, y: i32) -> u8 {
    let new_dir = new_direction(x_pos, y_pos, direction, x, y);
    if new_dir == direction {
        return direction;
    }
    let dirdiff = (new_dir as u32).wrapping_sub(direction as u32) % 8;
    // LimitDirDiff: Left45 (7) when beyond Reverse (4), else Right45 (1).
    let limited = if dirdiff > 4 { 7 } else { 1 };
    ((direction as u32 + limited) % 8) as u8
}

/// `SpriteBounds`; layout identical to the C++ structure.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpriteBounds {
    pub origin: [i8; 3],
    pub extent: [u8; 3],
    pub offset: [i8; 3],
}

/// `RoadVehicle::UpdateDeltaXY`: bounding box of a road vehicle part.
pub fn delta_xy(direction: u8, cached_veh_length: u8) -> SpriteBounds {
    let mut b = SpriteBounds { origin: [-1, -1, 0], extent: [3, 3, 6], offset: [0, 0, 0] };
    let len = cached_veh_length as u32;
    // Unsigned arithmetic as in C++ (VEHICLE_LENGTH is a uint).
    let shortening = VEHICLE_LENGTH.wrapping_sub(len);

    if !is_diagonal_direction(direction) {
        // Direction::N, E, S, W map to the diagonal directions NE, SE, SW, NW of DirToDiagDir.
        const SIGN: [(i32, i32); 4] = [(-1, -1), (-1, 1), (1, 1), (1, -1)];
        let half_shorten = (shortening / 2) as i32;
        let (sx, sy) = SIGN[((direction >> 1) & 3) as usize];
        b.offset[0] = (b.offset[0] as i32).wrapping_sub(half_shorten.wrapping_mul(sx)) as i8;
        b.offset[1] = (b.offset[1] as i32).wrapping_sub(half_shorten.wrapping_mul(sy)) as i8;
    } else {
        match direction {
            1 => {
                // NE
                b.origin[0] = -3;
                b.extent[0] = cached_veh_length;
                b.offset[0] = 1;
            }
            7 => {
                // NW
                b.origin[1] = -3;
                b.extent[1] = cached_veh_length;
                b.offset[1] = 1;
            }
            5 => {
                // SW
                b.origin[0] = (-3i32 as u32).wrapping_add(shortening) as i8;
                b.extent[0] = cached_veh_length;
                b.offset[0] = 1u32.wrapping_sub(shortening) as i8;
            }
            _ => {
                // SE
                b.origin[1] = (-3i32 as u32).wrapping_add(shortening) as i8;
                b.extent[1] = cached_veh_length;
                b.offset[1] = 1u32.wrapping_sub(shortening) as i8;
            }
        }
    }
    b
}

/// One part of a road vehicle for the maximum speed; layout identical to `RttdRoadVehSpeedPart`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SpeedPart {
    pub direction: u8,
    /// The part is on the middle part of a bridge and visible.
    pub on_bridge: bool,
    /// Twice the speed of the bridge when `on_bridge`.
    pub bridge_speed: i32,
}

/// `RoadVehicle::GetCurrentMaxSpeed`.
pub fn current_max_speed(cached_max_track_speed: u16, realistic: bool, front_state: u8, parts: &[SpeedPart], order_max_speed: u16) -> i32 {
    let track = cached_max_track_speed as i32;
    let mut max_speed = track;
    for u in parts {
        if realistic {
            if front_state <= RVSB_TRACKDIR_MASK && is_reversing_road_trackdir(front_state) {
                max_speed = track / 2;
                break;
            } else if !is_diagonal_direction(u.direction) {
                max_speed = track * 3 / 4;
            }
        }
        if u.on_bridge {
            max_speed = max_speed.min(u.bridge_speed);
        }
    }
    max_speed.min(order_max_speed as i32 * 2)
}

/// `RoadZPosAffectSpeed` (original acceleration only): slow down going up, speed up going down.
pub fn z_pos_affect_speed(cur_speed: u16, cached_max_track_speed: u16, old_z: i32, z_pos: i32, original: bool) -> u16 {
    if old_z == z_pos || !original {
        return cur_speed;
    }
    if old_z < z_pos {
        (cur_speed as i32 * 232 / 256) as u16
    } else {
        let spd = cur_speed.wrapping_add(2);
        if spd <= cached_max_track_speed { spd } else { cur_speed }
    }
}

/// `RoadVehicle::UpdateSpeed` in one call: the speed limit of the parts, the acceleration (`accel` is `None`
/// with the original model) and the speed update of the shared motion fields; returns the distance to drive.
#[allow(clippy::too_many_arguments)]
pub fn update_speed(
    m: &mut super::motion::VehicleMotion,
    accel: Option<&super::physics::AccelerationInput>,
    overtaking: bool,
    brake: bool,
    cached_max_track_speed: u16,
    front_state: u8,
    parts: &[SpeedPart],
    order_max_speed: u16,
) -> u32 {
    let max_speed = current_max_speed(cached_max_track_speed, accel.is_some(), front_state, parts, order_max_speed);
    let (acceleration, min_speed) = match accel {
        None => (if overtaking { 512 } else { 256 }, 0),
        Some(i) => (super::physics::ground_acceleration(i).wrapping_add(if overtaking { 256 } else { 0 }) as u32, if brake { 0 } else { 4 }),
    };
    let mut s = super::physics::SpeedState { cur_speed: m.cur_speed, subspeed: m.subspeed, progress: m.progress };
    let advance = super::physics::ground_update_speed(&mut s, acceleration, min_speed, max_speed);
    m.cur_speed = s.cur_speed;
    m.subspeed = s.subspeed;
    m.progress = s.progress;
    advance
}

pub mod ffi {
    /// # Safety
    /// `m` must be valid, `accel` null or valid, `parts` must hold `count` parts.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn rttd_roadveh_update_speed(
        m: *mut super::super::motion::VehicleMotion,
        accel: *const super::super::physics::AccelerationInput,
        overtaking: bool,
        brake: bool,
        cached_max_track_speed: u16,
        front_state: u8,
        parts: *const super::SpeedPart,
        count: usize,
        order_max_speed: u16,
    ) -> u32 {
        unsafe {
            let parts = if count == 0 { &[][..] } else { std::slice::from_raw_parts(parts, count) };
            super::update_speed(&mut *m, accel.as_ref(), overtaking, brake, cached_max_track_speed, front_state, parts, order_max_speed)
        }
    }

    use super::*;

    /// Returns the index in `candidates` of the blocking vehicle, or -1.
    ///
    /// # Safety
    /// `q` must be valid and `candidates` must point to `count` candidates.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_roadveh_find_blocking(q: *const Query, candidates: *const Candidate, count: usize) -> isize {
        let c = if count == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(candidates, count) } };
        unsafe { find_blocking(&*q, c) }.map_or(-1, |i| i as isize)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_roadveh_new_direction(x_pos: i32, y_pos: i32, direction: u8, x: i32, y: i32) -> u8 {
        new_direction(x_pos, y_pos, direction, x, y)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_roadveh_sliding_direction(x_pos: i32, y_pos: i32, direction: u8, x: i32, y: i32) -> u8 {
        sliding_direction(x_pos, y_pos, direction, x, y)
    }

    /// # Safety
    /// `out` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_roadveh_delta_xy(direction: u8, cached_veh_length: u8, out: *mut SpriteBounds) {
        unsafe { *out = delta_xy(direction, cached_veh_length) };
    }

    /// # Safety
    /// `parts` must point to `count` parts.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_roadveh_current_max_speed(
        cached_max_track_speed: u16,
        realistic: bool,
        front_state: u8,
        parts: *const SpeedPart,
        count: usize,
        order_max_speed: u16,
    ) -> i32 {
        let p = if count == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(parts, count) } };
        current_max_speed(cached_max_track_speed, realistic, front_state, p, order_max_speed)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_roadveh_z_pos_affect_speed(cur_speed: u16, cached_max_track_speed: u16, old_z: i32, z_pos: i32, original: bool) -> u16 {
        z_pos_affect_speed(cur_speed, cached_max_track_speed, old_z, z_pos, original)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions() {
        // Moving one step to the north-east (x - 1).
        assert_eq!(new_direction(10, 10, 3, 9, 10), 1);
        assert_eq!(new_direction(10, 10, 3, 12, 10), 3);
        assert_eq!(new_direction(10, 10, 3, 10, 10), 0);
        // From SE (3) towards NE (1): turn left 45 degrees to E (2).
        assert_eq!(sliding_direction(10, 10, 3, 9, 10), 2);
        // From NE (1) towards NW (7): difference 6 > 4, turn left to N (0).
        assert_eq!(sliding_direction(10, 10, 1, 10, 9), 0);
    }

    #[test]
    fn bounds() {
        let b = delta_xy(1, 8);
        assert_eq!(b, SpriteBounds { origin: [-3, -1, 0], extent: [8, 3, 6], offset: [1, 0, 0] });
        let b = delta_xy(5, 6);
        assert_eq!(b, SpriteBounds { origin: [-1, -1, 0], extent: [6, 3, 6], offset: [-1, 0, 0] });
        let b = delta_xy(0, 4);
        assert_eq!(b.offset, [2, 2, 0]);
    }

    #[test]
    fn blocking() {
        let q = Query { x: 100, y: 100, z_pos: 0, first: 1, dir: 1 };
        let mk = |x, index| Candidate { x_pos: x, y_pos: 100, z_pos: 0, index, first: index, direction: 1, is_road: true, in_depot: false };
        // dist_x for NE is -8: vehicles at x in (92, 100] block.
        let c = [mk(95, 7), mk(97, 9), mk(97, 8), mk(91, 2), Candidate { first: 1, ..mk(99, 1) }];
        assert_eq!(find_blocking(&q, &c), Some(2));
        assert_eq!(find_blocking(&q, &c[3..]), None);
    }

    #[test]
    fn max_speed() {
        let straight = SpeedPart { direction: 1, on_bridge: false, bridge_speed: 0 };
        let curve = SpeedPart { direction: 2, on_bridge: false, bridge_speed: 0 };
        assert_eq!(current_max_speed(200, true, 0, &[straight, curve], 1000), 150);
        assert_eq!(current_max_speed(200, true, 6, &[straight, curve], 1000), 100);
        assert_eq!(current_max_speed(200, false, 6, &[curve], 60), 120);
        let bridge = SpeedPart { direction: 1, on_bridge: true, bridge_speed: 64 };
        assert_eq!(current_max_speed(200, true, 0, &[bridge], 1000), 64);
    }
}
