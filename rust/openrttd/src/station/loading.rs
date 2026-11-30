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

/// One vehicle of a consist as seen by the loading code; layout identical to `RttdConsistPart`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ConsistPart {
    pub cargo: *mut VehicleCargoList,
    /// `GetCargoTile()`.
    pub tile: u32,
    /// Index of the other head of a multiheaded train engine, or -1.
    pub other_multihead: i32,
    /// Refit mask of the engine.
    pub refit_mask: u64,
    pub cargo_cap: u16,
    pub cargo_type: u8,
    /// `PART_*` flags.
    pub flags: u8,
}

/// `IsArticulatedPart()`.
pub const PART_ARTICULATED: u8 = 1 << 0;
/// `HasArticulatedPart()`.
pub const PART_HAS_ARTICULATED: u8 = 1 << 1;
/// A train that `IsRearDualheaded()`.
pub const PART_REAR_DUALHEADED: u8 = 1 << 2;
/// An aircraft that `IsNormalAircraft()`.
pub const PART_NORMAL_AIRCRAFT: u8 = 1 << 3;
pub const PART_AIRCRAFT: u8 = 1 << 4;
pub const PART_TRAIN: u8 = 1 << 5;

/// The station cargo list of a cargo type, created when missing (`GoodsEntry::GetOrCreateData`).
pub type StationListFn = unsafe extern "C" fn(ctx: *mut c_void, cargo: u8) -> *mut StationCargoList;

/// The station a consist loads at, as far as the reservation code needs it.
pub struct LoadingStation<'a> {
    pub ctx: *mut c_void,
    pub list: StationListFn,
    pub next_station: &'a [u16],
}

impl LoadingStation<'_> {
    #[allow(clippy::mut_from_ref)] // The list lives in C++, not in self.
    fn goods(&self, cargo: u8) -> &mut StationCargoList {
        unsafe { &mut *(self.list)(self.ctx, cargo) }
    }
}

#[allow(clippy::mut_from_ref)] // The list lives in C++, not in the part.
fn vcl(p: &ConsistPart) -> &mut VehicleCargoList {
    unsafe { &mut *p.cargo }
}

fn remaining(p: &ConsistPart) -> u32 {
    let l = vcl(p);
    l.action_counts[KEEP].wrapping_add(l.action_counts[LOAD])
}

/// `IterateVehicleParts`: the articulated parts from `start`, the other heads of multiheaded engines and the
/// shadow of a normal aircraft; stops at the first part for which `action` returns false.
pub fn iterate_vehicle_parts(parts: &[ConsistPart], start: usize, mut action: impl FnMut(&ConsistPart) -> bool) -> bool {
    let mut w = start;
    loop {
        if !action(&parts[w]) {
            return false;
        }
        if parts[w].flags & PART_TRAIN != 0 && parts[w].other_multihead >= 0 && !action(&parts[parts[w].other_multihead as usize]) {
            return false;
        }
        if parts[w].flags & PART_HAS_ARTICULATED == 0 {
            break;
        }
        w += 1;
    }
    if parts[start].flags & (PART_AIRCRAFT | PART_NORMAL_AIRCRAFT) == PART_AIRCRAFT | PART_NORMAL_AIRCRAFT {
        return action(&parts[start + 1]);
    }
    true
}

fn reserve_part(st: &LoadingStation, p: &ConsistPart, amount: u32) {
    st.goods(p.cargo_type).reserve(amount, vcl(p), st.next_station, p.tile);
}

/// `ReserveConsist`: reserve cargo for the free capacity of the consist, and add up the capacity left.
/// `refit_cargo` is the refit cargo of the order (only used when `must_reserve` is false).
pub fn reserve_consist(parts: &[ConsistPart], st: &LoadingStation, must_reserve: bool, refit_cargo: u8, may_load: bool, mut capleft: Option<&mut [u32]>) {
    for (k, v) in parts.iter().enumerate() {
        assert!(v.cargo_cap as u32 >= remaining(v));
        if v.flags & PART_ARTICULATED == 0
            && v.flags & (PART_TRAIN | PART_REAR_DUALHEADED) != PART_TRAIN | PART_REAR_DUALHEADED
            && (v.flags & PART_AIRCRAFT == 0 || v.flags & PART_NORMAL_AIRCRAFT != 0)
            && (must_reserve || refit_cargo == v.cargo_type)
        {
            iterate_vehicle_parts(parts, k, |w| {
                let rem = remaining(w);
                if w.cargo_cap as u32 > rem && may_load {
                    reserve_part(st, w, w.cargo_cap as u32 - rem);
                }
                true
            });
        }
        let Some(capleft) = capleft.as_deref_mut() else { continue };
        if v.cargo_cap == 0 {
            continue;
        }
        let c = &mut capleft[v.cargo_type as usize];
        *c = c.wrapping_add((v.cargo_cap as u32).wrapping_sub(remaining(v)));
    }
}

/// `IsEmptyAction` over the parts from `start`.
pub fn parts_empty(parts: &[ConsistPart], start: usize) -> bool {
    iterate_vehicle_parts(parts, start, |w| {
        let l = vcl(w);
        l.count.wrapping_sub(l.action_counts[LOAD]) == 0
    })
}

/// `PrepareRefitAction`: remove the free capacity from `capleft` and collect the refit masks.
pub fn prepare_refit(parts: &[ConsistPart], start: usize, capleft: &mut [u32], refit_mask: &mut u64) {
    iterate_vehicle_parts(parts, start, |w| {
        let c = &mut capleft[w.cargo_type as usize];
        *c = c.wrapping_sub((w.cargo_cap as u32).wrapping_sub(vcl(w).action_counts[LOAD]));
        *refit_mask |= w.refit_mask;
        true
    });
}

/// `ReturnCargoAction`: return all reserved cargo of the parts to the station, headed for `next_hop`.
pub fn return_reserved(parts: &[ConsistPart], start: usize, st: &LoadingStation, next_hop: u16) {
    iterate_vehicle_parts(parts, start, |w| {
        vcl(w).return_cargo(u32::MAX, st.goods(w.cargo_type), next_hop, w.tile);
        true
    });
}

/// `FinalizeRefitAction`: reserve cargo (when `do_reserve`) and add the free capacity to `capleft`.
pub fn finalize_refit(parts: &[ConsistPart], start: usize, st: &LoadingStation, do_reserve: bool, capleft: &mut [u32]) {
    iterate_vehicle_parts(parts, start, |w| {
        if do_reserve {
            reserve_part(st, w, (w.cargo_cap as u32).wrapping_sub(remaining(w)));
        }
        let c = &mut capleft[w.cargo_type as usize];
        *c = c.wrapping_add((w.cargo_cap as u32).wrapping_sub(remaining(w)));
        true
    });
}

/// Number of cargo types (`NUM_CARGO`), the length of a `CargoArray`.
pub const NUM_CARGO: usize = 64;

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
    /// `parts` must hold `n` parts with valid lists, `next` `n_next` stations, `capleft` null or `NUM_CARGO` values.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn rttd_loading_reserve_consist(
        parts: *const ConsistPart,
        n: usize,
        ctx: *mut c_void,
        list: StationListFn,
        next: *const u16,
        n_next: usize,
        must_reserve: bool,
        refit_cargo: u8,
        may_load: bool,
        capleft: *mut u32,
    ) {
        unsafe {
            let st = LoadingStation { ctx, list, next_station: slice(next, n_next) };
            let capleft = if capleft.is_null() { None } else { Some(std::slice::from_raw_parts_mut(capleft, NUM_CARGO)) };
            reserve_consist(slice(parts, n), &st, must_reserve, refit_cargo, may_load, capleft);
        }
    }

    /// Steps of `HandleStationRefit` on the parts from `start`: 0 = is empty, 1 = prepare (subtract capacity and
    /// collect `refit_mask`), 2 = return reserved cargo to `next_hop`, 3 = finalize without and 4 = with reserving.
    ///
    /// # Safety
    /// As [`rttd_loading_reserve_consist`]; `capleft` must hold `NUM_CARGO` values for steps 1, 3 and 4.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "C" fn rttd_loading_refit_step(
        step: u8,
        parts: *const ConsistPart,
        n: usize,
        start: usize,
        ctx: *mut c_void,
        list: StationListFn,
        next: *const u16,
        n_next: usize,
        next_hop: u16,
        capleft: *mut u32,
        refit_mask: *mut u64,
    ) -> bool {
        unsafe {
            let parts = slice(parts, n);
            let st = LoadingStation { ctx, list, next_station: slice(next, n_next) };
            let capleft = || std::slice::from_raw_parts_mut(capleft, NUM_CARGO);
            match step {
                0 => return parts_empty(parts, start),
                1 => prepare_refit(parts, start, capleft(), &mut *refit_mask),
                2 => return_reserved(parts, start, &st, next_hop),
                3 | 4 => finalize_refit(parts, start, &st, step == 4, capleft()),
                _ => unreachable!(),
            }
            true
        }
    }

    unsafe fn slice<'a, T>(p: *const T, n: usize) -> &'a [T] {
        if n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p, n) } }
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
