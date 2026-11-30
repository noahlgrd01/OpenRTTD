/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Core of `LoadUnloadVehicle` (`src/economy.cpp`): unloading and loading one vehicle part, and deciding at the
//! end of a round how long to wait and whether loading is finished. The loop over the parts, refitting, the
//! statistics of the goods entry and all NewGRF triggers stay in C++, which calls in here in the original order.

use crate::objects::cargolist::{DELIVER, KEEP, LOAD, StationCargoList, TRANSFER, VehicleCargoList};
use std::ffi::c_void;

/// `OrderUnloadType::Unload`.
const UNLOAD_TYPE_UNLOAD: u8 = 1;
/// `OrderUnloadType::Transfer`.
const UNLOAD_TYPE_TRANSFER: u8 = 2;

/// `VehicleType::Train`.
const VEH_TRAIN: u8 = 0;
/// `VehicleType::Aircraft`.
const VEH_AIRCRAFT: u8 = 3;

/// Ticks of one gradual loading round by vehicle type (values of TTDPatch).
const GRADUAL_LOADING_WAIT_TIME: [i32; 4] = [40, 20, 10, 20];

/// `TILE_SIZE`.
const TILE_SIZE: u32 = 16;

/// The state of one loading round of a consist; layout identical to `RttdLoadUnloadState`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadUnloadState {
    pub new_load_unload_ticks: i32,
    pub dirty_vehicle: bool,
    pub dirty_station: bool,
    pub completely_emptied: bool,
    pub anything_unloaded: bool,
    pub anything_loaded: bool,
    /// Cargo types of which the maximum possible amount was loaded.
    pub full_load_amount: u64,
    pub cargo_not_full: u64,
    pub cargo_full: u64,
    /// Cargo types with reservations left to load.
    pub reservation_left: u64,
}

impl Default for LoadUnloadState {
    fn default() -> Self {
        Self {
            new_load_unload_ticks: 0,
            dirty_vehicle: false,
            dirty_station: false,
            completely_emptied: true,
            anything_unloaded: false,
            anything_loaded: false,
            full_load_amount: 0,
            cargo_not_full: 0,
            cargo_full: 0,
            reservation_left: 0,
        }
    }
}

/// Result of unloading one part.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnloadResult {
    /// Amount unloaded.
    pub unloaded: u32,
    /// Cargo is transferred: the goods entry needs a rating (C++ sets it when it has none).
    pub transferring: bool,
    /// The part still has cargo to unload here (keep `VehicleFlag::CargoUnloading`).
    pub still_unloading: bool,
}

/// Unload one vehicle part. `limit` is the load amount with gradual loading, `u32::MAX` otherwise.
#[allow(clippy::too_many_arguments)]
pub fn unload_part(
    state: &mut LoadUnloadState,
    v: &mut VehicleCargoList,
    st: &mut StationCargoList,
    cargo_cap: u32,
    cargo: u8,
    accepts: bool,
    unload_type: u8,
    gradual: bool,
    limit: u32,
    payment: *mut c_void,
    tile: u32,
) -> UnloadResult {
    let unload_count = v.action_counts[TRANSFER].wrapping_add(v.action_counts[DELIVER]);
    let amount = if gradual { unload_count.min(limit) } else { unload_count };

    if !accepts && v.action_counts[DELIVER] > 0 {
        /* The station does not accept our goods anymore. */
        if unload_type == UNLOAD_TYPE_TRANSFER || unload_type == UNLOAD_TYPE_UNLOAD {
            /* Transfer instead of delivering. */
            v.reassign(DELIVER, TRANSFER, v.action_counts[DELIVER]);
        } else {
            let remaining = v.action_counts[KEEP].wrapping_add(v.action_counts[LOAD]);
            let new_remaining = remaining.wrapping_add(v.action_counts[DELIVER]);
            if cargo_cap < new_remaining {
                /* Return some of the reserved cargo to not overload the vehicle. */
                v.return_cargo(new_remaining - cargo_cap, st, crate::objects::cargopacket::INVALID_STATION, tile);
            }
            /* Keep instead of delivering; count it as unloaded so loading is retried next round. */
            v.reassign(DELIVER, KEEP, v.action_counts[DELIVER]);
            state.anything_unloaded = true;
        }
    }

    let transferring = v.action_counts[TRANSFER] > 0;
    if transferring {
        /* Mark the station dirty if we transfer, but not if we only deliver. */
        state.dirty_station = true;
    }

    let unloaded = v.unload(amount, st, cargo, payment, tile);
    let still_unloading = v.action_counts[TRANSFER].wrapping_add(v.action_counts[DELIVER]) > 0;
    if unloaded > 0 {
        state.dirty_vehicle = true;
        state.anything_unloaded = true;
        state.new_load_unload_ticks = state.new_load_unload_ticks.wrapping_add(unloaded as i32);
    }

    let still_unloading = gradual && still_unloading;
    if still_unloading {
        state.completely_emptied = false;
    }
    UnloadResult { unloaded, transferring, still_unloading }
}

/// Result of loading one part.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadResult {
    pub loaded: u32,
    /// The station has no cargo of this type left (the "cargo taken" triggers).
    pub station_emptied: bool,
}

/// Load at most `cap_left` into one vehicle part from the station.
#[allow(clippy::too_many_arguments)]
pub fn load_part(
    state: &mut LoadUnloadState,
    v: &mut VehicleCargoList,
    st: &mut StationCargoList,
    cap_left: u32,
    cargo: u8,
    next_station: &[u16],
    tile: u32,
) -> LoadResult {
    let bit = 1u64 << cargo;
    let loaded = st.load(cap_left, v, next_station, tile);
    if v.action_counts[LOAD] > 0 {
        /* Remember reservations left so loading doesn't stop before they're loaded. */
        state.reservation_left |= bit;
    }
    if loaded == cap_left {
        state.full_load_amount |= bit;
    } else {
        state.full_load_amount &= !bit;
    }
    let mut station_emptied = false;
    if loaded > 0 {
        state.completely_emptied = false;
        state.anything_loaded = true;
        station_emptied = st.count.wrapping_add(st.reserved_count) == 0;
        state.new_load_unload_ticks = state.new_load_unload_ticks.wrapping_add(loaded as i32);
        state.dirty_vehicle = true;
        state.dirty_station = true;
    }
    LoadResult { loaded, station_emptied }
}

/// Record whether a part that may load is full.
pub fn part_fill(state: &mut LoadUnloadState, stored: u32, cargo_cap: u32, cargo: u8) {
    let bit = 1u64 << cargo;
    if stored >= cargo_cap {
        state.cargo_full |= bit;
    } else {
        state.cargo_not_full |= bit;
    }
}

/// Inputs of the end of a round; layout identical to `RttdLoadUnloadFinishInput`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FinishInput {
    pub current_order_time: i32,
    pub lateness_counter: i32,
    pub timetabled_wait: u16,
    pub vehicle_type: u8,
    pub gradual: bool,
    pub full_load: bool,
    /// `OrderLoadType::FullLoadAny`.
    pub full_load_any: bool,
    /// An aircraft carrying passengers that is not full.
    pub aircraft_passengers_not_full: bool,
    /// `station_length_loading_penalty` applies (trains only).
    pub length_penalty: bool,
    pub cached_total_length: u16,
    pub platform_length: u32,
}

/// Decisions at the end of a round; layout identical to `RttdLoadUnloadFinishOutput`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FinishOutput {
    pub load_unload_ticks: i32,
    /// Nothing was unloaded: the cargo payment is deleted.
    pub delete_payment: bool,
    pub stop_loading: bool,
    /// Nothing moved: `VehicleFlag::LoadingFinished` is set to `finished_loading`.
    pub set_finished: bool,
    pub finished_loading: bool,
    /// Refresh the links of a full loading vehicle.
    pub link_refresh: bool,
    pub completely_emptied: bool,
}

/// `UpdateLoadUnloadTicks`: wait time adjusted for the overhang of trains, at least 1.
pub fn load_unload_ticks(i: &FinishInput, ticks: i32) -> i32 {
    let mut ticks = ticks;
    if i.vehicle_type == VEH_TRAIN && i.length_penalty {
        /* Each platform tile is worth 2 rail vehicles; C++ computes this in unsigned arithmetic. */
        let overhang = (i.cached_total_length as u32).wrapping_sub(i.platform_length.wrapping_mul(TILE_SIZE)) as i32;
        if overhang > 0 {
            ticks = ticks.wrapping_shl(1);
            ticks = ticks.wrapping_add(overhang.wrapping_mul(ticks) / 8);
        }
    }
    ticks.max(1)
}

/// The end of a round of `LoadUnloadVehicle`.
pub fn finish(state: &mut LoadUnloadState, i: &FinishInput) -> FinishOutput {
    let mut o = FinishOutput::default();
    /* Only set completely_emptied, if we just unloaded all remaining cargo. */
    state.completely_emptied &= state.anything_unloaded;
    o.completely_emptied = state.completely_emptied;
    o.delete_payment = !state.anything_unloaded;

    if state.anything_loaded || state.anything_unloaded {
        let ticks = if i.gradual { GRADUAL_LOADING_WAIT_TIME[i.vehicle_type as usize] } else { state.new_load_unload_ticks };
        /* Less than possible was loaded for all cargo types, it's no full load and there's no need to wait longer. */
        let wait = (i.timetabled_wait as i32).wrapping_sub(i.lateness_counter).max(0);
        o.stop_loading = !state.anything_unloaded && state.full_load_amount == 0 && state.reservation_left == 0 && !i.full_load && i.current_order_time >= wait;
        o.load_unload_ticks = load_unload_ticks(i, ticks);
    } else {
        /* We need the ticks for link refreshing. */
        o.load_unload_ticks = load_unload_ticks(i, 20);
        let mut finished = true;
        if i.full_load {
            if i.full_load_any {
                /* An aircraft with passengers that isn't full keeps loading, whatever the mail; otherwise only while
                 * some cargo type is not full in any vehicle. */
                if (i.vehicle_type == VEH_AIRCRAFT && i.aircraft_passengers_not_full)
                    || (state.cargo_not_full != 0 && state.cargo_full & !state.cargo_not_full == 0)
                {
                    finished = false;
                }
            } else if state.cargo_not_full != 0 {
                finished = false;
            }
            o.link_refresh = !finished;
        }
        o.set_finished = true;
        o.finished_loading = finished;
    }
    o
}

/// `GetLoadAmount` without the NewGRF callback: `callback` is its valid non-zero result, or 0.
pub fn load_amount(base: u32, air_mail: bool, callback: u32, no_default_multiplier: bool, multiplier: u32) -> u32 {
    let mut amount = base;
    if air_mail {
        amount = amount.div_ceil(4);
    }
    if callback != 0 {
        amount = callback;
    }
    if no_default_multiplier && !air_mail {
        amount = amount.wrapping_mul(multiplier).wrapping_add(0xFF) / 0x100;
    }
    amount.max(1)
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// The pointers must be valid; `state` and `out` are written.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn rttd_loading_unload_part(
        state: *mut LoadUnloadState,
        v: *mut VehicleCargoList,
        st: *mut StationCargoList,
        cargo_cap: u32,
        cargo: u8,
        accepts: bool,
        unload_type: u8,
        gradual: bool,
        limit: u32,
        payment: *mut c_void,
        tile: u32,
        out: *mut UnloadResult,
    ) {
        unsafe {
            *out = unload_part(&mut *state, &mut *v, &mut *st, cargo_cap, cargo, accepts, unload_type, gradual, limit, payment, tile);
        }
    }

    /// # Safety
    /// The pointers must be valid; `next` must hold `n` stations.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn rttd_loading_load_part(
        state: *mut LoadUnloadState,
        v: *mut VehicleCargoList,
        st: *mut StationCargoList,
        cap_left: u32,
        cargo: u8,
        next: *const u16,
        n: usize,
        tile: u32,
        out: *mut LoadResult,
    ) {
        unsafe {
            let next = if n == 0 { &[][..] } else { std::slice::from_raw_parts(next, n) };
            *out = load_part(&mut *state, &mut *v, &mut *st, cap_left, cargo, next, tile);
        }
    }

    /// # Safety
    /// `state` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_loading_part_fill(state: *mut LoadUnloadState, stored: u32, cargo_cap: u32, cargo: u8) {
        unsafe { part_fill(&mut *state, stored, cargo_cap, cargo) }
    }

    /// # Safety
    /// The pointers must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_loading_finish(state: *mut LoadUnloadState, i: *const FinishInput, out: *mut FinishOutput) {
        unsafe { *out = finish(&mut *state, &*i) }
    }

    /// # Safety
    /// `i` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_loading_ticks(i: *const FinishInput, ticks: i32) -> i32 {
        unsafe { load_unload_ticks(&*i, ticks) }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_loading_load_amount(base: u32, air_mail: bool, callback: u32, no_default_multiplier: bool, multiplier: u32) -> u32 {
        load_amount(base, air_mail, callback, no_default_multiplier, multiplier)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> FinishInput {
        FinishInput { vehicle_type: 1, ..Default::default() }
    }

    #[test]
    fn ticks_and_overhang() {
        let mut i = input();
        assert_eq!(load_unload_ticks(&i, 0), 1);
        assert_eq!(load_unload_ticks(&i, 33), 33);
        i.vehicle_type = VEH_TRAIN;
        i.length_penalty = true;
        i.cached_total_length = 40;
        i.platform_length = 2;
        /* overhang 8: 33 -> 66 + 8 * 66 / 8 */
        assert_eq!(load_unload_ticks(&i, 33), 132);
        i.platform_length = 3;
        assert_eq!(load_unload_ticks(&i, 33), 33);
    }

    #[test]
    fn finish_decisions() {
        let i = FinishInput { full_load: true, ..input() };
        let mut s = LoadUnloadState { cargo_not_full: 1, ..Default::default() };
        let o = finish(&mut s, &i);
        assert!(o.set_finished && !o.finished_loading && o.link_refresh && o.delete_payment && !o.completely_emptied);
        assert_eq!(o.load_unload_ticks, 20);

        /* Full load any: done as soon as one cargo type is full in all parts. */
        let i = FinishInput { full_load: true, full_load_any: true, ..input() };
        let mut s = LoadUnloadState { cargo_not_full: 1, cargo_full: 2, ..Default::default() };
        assert!(finish(&mut s, &i).finished_loading);

        let i = FinishInput { gradual: true, current_order_time: 10, timetabled_wait: 20, lateness_counter: 15, ..input() };
        let mut s = LoadUnloadState { anything_loaded: true, completely_emptied: false, ..Default::default() };
        let o = finish(&mut s, &i);
        assert!(o.stop_loading && !o.set_finished);
        assert_eq!(o.load_unload_ticks, 20);
    }

    #[test]
    fn amounts() {
        assert_eq!(load_amount(5, true, 0, false, 0x100), 2);
        assert_eq!(load_amount(5, false, 7, true, 0x180), 11);
        assert_eq!(load_amount(0, false, 0, false, 0x100), 1);
    }
}
