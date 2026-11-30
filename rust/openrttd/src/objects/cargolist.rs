/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Cargo lists of vehicles and stations (`VehicleCargoList`, `StationCargoList` in `src/cargopacket.cpp`) and the
//! cargo actions moving packets between them (`src/cargoaction.cpp`).
//!
//! The order of the packets and of the random draws is the one of the C++ code, including its quirks: the C++
//! `std::list` of a vehicle is a `VecDeque`, the `MultiMap` of a station is a `BTreeMap` of `VecDeque`s whose
//! entries are removed when they become empty through an erase, as `MultiMap::erase` does.
//!
//! The payment of transfers and deliveries, the link graph flows and the random numbers stay C++; they are reached
//! through the callbacks registered with [`ffi::rttd_cargo_set_callbacks`].

// The context pointers (payment, flows, goods entry) are opaque C++ objects only handed back to the callbacks.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use super::cargopacket::{self, CargoPacket, INVALID_STATION, INVALID_TILE};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::ptr::NonNull;

type Cp = NonNull<CargoPacket>;

/// `MoveToAction::Transfer`.
pub const TRANSFER: usize = 0;
/// `MoveToAction::Deliver`.
pub const DELIVER: usize = 1;
/// `MoveToAction::Keep`.
pub const KEEP: usize = 2;
/// `MoveToAction::Load`.
pub const LOAD: usize = 3;

/// `OrderUnloadType::Unload`.
const UNLOAD_TYPE_UNLOAD: u8 = 1;
/// `OrderUnloadType::Transfer`.
const UNLOAD_TYPE_TRANSFER: u8 = 2;
/// `OrderUnloadType::NoUnload`.
const UNLOAD_TYPE_NO_UNLOAD: u8 = 4;

/// Modes of [`Callbacks::stage_flow`].
pub mod stage_flow {
    /// Forced transfer: next hop of the flow of the packet excluding the current and the next stations.
    pub const FORCED_TRANSFER: u8 = 0;
    /// Next hop of the flow of the packet (`GetViaWithRestricted`), after rewriting an invalid source station.
    pub const NORMAL: u8 = 1;
    /// Next hop of the flow of the packet ignoring restrictions (`GetVia`).
    pub const UNRESTRICTED: u8 = 2;
}

/// The C++ parts used by the cargo lists.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Callbacks {
    /// `CargoPayment::PayTransfer(cargo, cp, count, tile)`.
    pub pay_transfer: unsafe extern "C" fn(payment: *mut c_void, cargo: u8, cp: *mut CargoPacket, count: u32, tile: u32) -> i64,
    /// `CargoPayment::PayFinalDelivery(cargo, cp, count, tile)`.
    pub pay_final_delivery: unsafe extern "C" fn(payment: *mut c_void, cargo: u8, cp: *mut CargoPacket, count: u32, tile: u32),
    /// Flow lookup of `VehicleCargoList::Stage`; `ctx` is the C++ stage context.
    pub stage_flow: unsafe extern "C" fn(ctx: *mut c_void, cp: *mut CargoPacket, mode: u8, restricted: *mut bool) -> u16,
    /// `GoodsEntry::GetVia(source, avoid, avoid2)`.
    pub reroute_via: unsafe extern "C" fn(ge: *const c_void, source: u16, avoid: u16, avoid2: u16) -> u16,
    /// `RandomRange(limit)`.
    pub random_range: unsafe extern "C" fn(limit: u32) -> u32,
}

static mut CALLBACKS: Option<Callbacks> = None;

#[allow(clippy::deref_addrof)]
fn cb() -> Callbacks {
    // SAFETY: set once at start-up, before any game state exists.
    unsafe { (*(&raw const CALLBACKS)).expect("cargo callbacks not registered") }
}

#[inline]
fn pk<'a>(cp: Cp) -> &'a mut CargoPacket {
    // SAFETY: the lists only hold live packets of the pool, and game state is single threaded.
    unsafe { &mut *cp.as_ptr() }
}

#[allow(clippy::deref_addrof)]
fn tile_xy(tile: u32) -> (u32, u32) {
    // SAFETY: the map is only touched from the game loop thread.
    let m = unsafe { &*(&raw const crate::map::rttd_map) };
    (m.tile_x(tile), m.tile_y(tile))
}

/// `CargoPacket::UpdateLoadingTile`.
fn update_loading_tile(cp: &mut CargoPacket, tile: u32) {
    if cp.source_xy == INVALID_TILE {
        cp.source_xy = tile;
    }
    cp.in_vehicle = true;
    let (x, y) = tile_xy(tile);
    cp.travelled.x = (cp.travelled.x as i32).wrapping_add(x as i32) as i16;
    cp.travelled.y = (cp.travelled.y as i32).wrapping_add(y as i32) as i16;
}

/// `CargoPacket::UpdateUnloadingTile`.
fn update_unloading_tile(cp: &mut CargoPacket, tile: u32) {
    cp.in_vehicle = false;
    let (x, y) = tile_xy(tile);
    cp.travelled.x = (cp.travelled.x as i32).wrapping_sub(x as i32) as i16;
    cp.travelled.y = (cp.travelled.y as i32).wrapping_sub(y as i32) as i16;
}

/// `CargoList::TryMerge`: merge `cp` into `icp` when possible.
fn try_merge(icp: Cp, cp: Cp) -> bool {
    let (i, c) = (pk(icp), pk(cp));
    if i.mergeable(c) && i.count as u32 + c.count as u32 <= u16::MAX as u32 {
        cargopacket::merge(i, cp);
        true
    } else {
        false
    }
}

/// `CargoMovement::Preprocess`: the packet to move, split off when only a part of it may move.
fn movement_preprocess(max_move: &mut u32, cp: Cp) -> Option<Cp> {
    let count = pk(cp).count as u32;
    if *max_move < count {
        let r = cargopacket::split(pk(cp), *max_move);
        *max_move = 0;
        r
    } else {
        *max_move -= count;
        Some(cp)
    }
}

/// `CargoRemoval::Preprocess`: the amount to remove from the packet.
fn removal_preprocess(max_move: &mut u32, cp: Cp) -> u32 {
    let count = pk(cp).count as u32;
    if *max_move >= count {
        *max_move -= count;
        count
    } else {
        let r = *max_move;
        *max_move = 0;
        r
    }
}

/// `CargoRemoval::Postprocess`: delete or reduce the packet; true when it was deleted.
fn removal_postprocess(cp: Cp, remove: u32) -> bool {
    if remove == pk(cp).count as u32 {
        cargopacket::delete(cp);
        true
    } else {
        pk(cp).reduce(remove);
        false
    }
}

/// `VehicleCargoList`; the cached values come first so C++ can read them (`RttdVehicleCargoHeader`).
#[repr(C)]
#[derive(Debug, Default)]
pub struct VehicleCargoList {
    /// Number of cargo entities.
    pub count: u32,
    /// Counts of cargo to be transferred, delivered, kept and loaded.
    pub action_counts: [u32; 4],
    /// Sum of the cargo aging periods in transit of each entity.
    pub cargo_periods_in_transit: u64,
    /// Feeder share of all packets (`Money`).
    pub feeder_share: i64,
    /// The packets.
    pub packets: VecDeque<Cp>,
}

impl VehicleCargoList {
    fn add_to_cache(&mut self, cp: &CargoPacket) {
        self.feeder_share = self.feeder_share.saturating_add(cp.feeder_share);
        self.count = self.count.wrapping_add(cp.count as u32);
        self.cargo_periods_in_transit = self.cargo_periods_in_transit.wrapping_add(cp.periods_in_transit as u64 * cp.count as u64);
    }

    fn remove_from_cache(&mut self, cp: &CargoPacket, count: u32) {
        self.feeder_share = self.feeder_share.saturating_sub(cp.feeder_share_of(count));
        self.count = self.count.wrapping_sub(count);
        self.cargo_periods_in_transit = self.cargo_periods_in_transit.wrapping_sub(cp.periods_in_transit as u64 * count as u64);
    }

    fn add_to_meta(&mut self, cp: &CargoPacket, action: usize) {
        self.add_to_cache(cp);
        self.action_counts[action] = self.action_counts[action].wrapping_add(cp.count as u32);
    }

    fn remove_from_meta(&mut self, cp: &CargoPacket, action: usize, count: u32) {
        debug_assert!(count <= self.action_counts[action]);
        self.remove_from_cache(cp, count);
        self.action_counts[action] = self.action_counts[action].wrapping_sub(count);
    }

    fn try_remove_from_meta(&mut self, cp: &CargoPacket, action: usize, count: u32) -> u32 {
        let remove = self.action_counts[action].min(count);
        if remove > 0 {
            self.remove_from_meta(cp, action, remove);
        }
        remove
    }

    /// `VehicleCargoList::Append`: append a packet designated for `action` (Keep or Load), merging when possible.
    pub fn append(&mut self, cp: Cp, action: usize) {
        self.add_to_meta(pk(cp), action);
        if self.count == pk(cp).count as u32 {
            self.packets.push_back(cp);
            return;
        }
        let mut sum = pk(cp).count as u32;
        for k in (0..self.packets.len()).rev() {
            let icp = self.packets[k];
            if try_merge(icp, cp) {
                return;
            }
            sum = sum.wrapping_add(pk(icp).count as u32);
            if sum >= self.action_counts[action] {
                self.packets.push_back(cp);
                return;
            }
        }
        panic!("VehicleCargoList::Append: inconsistent designation counts");
    }

    /// `ShiftCargo`: apply `action` to the packets from the front, removing those it fully handles.
    fn shift_cargo(&mut self, max_move: &mut u32, mut action: impl FnMut(&mut Self, &mut u32, Cp) -> bool) {
        while let Some(&cp) = self.packets.front() {
            if *max_move == 0 || !action(self, max_move, cp) {
                break;
            }
            self.packets.pop_front();
        }
    }

    /// `PopCargo`: apply `action` to the packets from the back, removing those it fully handles.
    fn pop_cargo(&mut self, max_move: &mut u32, mut action: impl FnMut(&mut Self, &mut u32, Cp) -> bool) {
        while *max_move > 0 {
            let Some(&cp) = self.packets.back() else { break };
            if !action(self, max_move, cp) {
                break;
            }
            self.packets.pop_back();
        }
    }

    /// `AgeCargo`.
    pub fn age_cargo(&mut self) {
        for &cp in &self.packets {
            let p = pk(cp);
            if p.periods_in_transit == u16::MAX {
                continue;
            }
            p.periods_in_transit += 1;
            self.cargo_periods_in_transit = self.cargo_periods_in_transit.wrapping_add(p.count as u64);
        }
    }

    /// `InvalidateCache`.
    pub fn invalidate_cache(&mut self) {
        self.feeder_share = 0;
        self.count = 0;
        self.cargo_periods_in_transit = 0;
        let packets = std::mem::take(&mut self.packets);
        for &cp in &packets {
            self.add_to_cache(pk(cp));
        }
        self.packets = packets;
    }

    /// `KeepAll`.
    pub fn keep_all(&mut self) {
        self.action_counts = [0, 0, self.count, 0];
    }

    /// `ChooseAction`.
    fn choose_action(cp: &CargoPacket, cargo_next: u16, current_station: u16, accepted: bool, next_station: &[u16]) -> usize {
        if cargo_next == INVALID_STATION {
            if accepted && cp.first_station != current_station { DELIVER } else { KEEP }
        } else if cargo_next == current_station {
            DELIVER
        } else if next_station.contains(&cargo_next) {
            KEEP
        } else {
            TRANSFER
        }
    }

    /// `Stage`: designate every packet for transfer, delivery or keeping at the current station; the transfers are
    /// paid immediately. Returns whether anything is to be unloaded.
    #[allow(clippy::too_many_arguments)]
    pub fn stage(
        &mut self,
        accepted: bool,
        current_station: u16,
        next_station: &[u16],
        unload_type: u8,
        flow_ctx: *mut c_void,
        cargo: u8,
        payment: *mut c_void,
        current_tile: u32,
    ) -> bool {
        let cb = cb();
        debug_assert!(self.action_counts[LOAD] == 0);
        self.action_counts[TRANSFER] = 0;
        self.action_counts[DELIVER] = 0;
        self.action_counts[KEEP] = 0;

        let force_keep = unload_type == UNLOAD_TYPE_NO_UNLOAD;
        let force_unload = unload_type == UNLOAD_TYPE_UNLOAD;
        let force_transfer = unload_type == UNLOAD_TYPE_TRANSFER || unload_type == UNLOAD_TYPE_UNLOAD;

        // The C++ takes the packets from the front; transfers are pushed to the front, deliveries are inserted
        // before the first kept packet and kept packets are appended.
        let mut rest = std::mem::take(&mut self.packets);
        let mut transfers: Vec<Cp> = Vec::new();
        let mut delivers: Vec<Cp> = Vec::new();
        let mut keeps: Vec<Cp> = Vec::new();
        let mut sum: u32 = 0;
        while sum < self.count {
            let cp = rest.pop_front().expect("VehicleCargoList::Stage: inconsistent count");
            let p = pk(cp);
            let mut cargo_next = INVALID_STATION;
            let action;
            if force_keep {
                action = KEEP;
            } else if force_unload && accepted && p.first_station != current_station {
                action = DELIVER;
            } else if force_transfer {
                action = TRANSFER;
                let mut restricted = false;
                cargo_next = unsafe { (cb.stage_flow)(flow_ctx, cp.as_ptr(), stage_flow::FORCED_TRANSFER, &mut restricted) };
            } else {
                let mut restricted = false;
                cargo_next = unsafe { (cb.stage_flow)(flow_ctx, cp.as_ptr(), stage_flow::NORMAL, &mut restricted) };
                let mut a = Self::choose_action(p, cargo_next, current_station, accepted, next_station);
                if restricted && a == TRANSFER {
                    // The flow is restricted; choose an unrestricted one instead.
                    cargo_next = unsafe { (cb.stage_flow)(flow_ctx, cp.as_ptr(), stage_flow::UNRESTRICTED, &mut restricted) };
                    a = Self::choose_action(p, cargo_next, current_station, accepted, next_station);
                }
                action = a;
            }

            match action {
                KEEP => keeps.push(cp),
                DELIVER => delivers.push(cp),
                _ => {
                    transfers.push(cp);
                    let share = unsafe { (cb.pay_transfer)(payment, cargo, cp.as_ptr(), p.count as u32, current_tile) };
                    p.feeder_share = p.feeder_share.saturating_add(share);
                    self.feeder_share = self.feeder_share.saturating_add(share);
                    p.next_hop = cargo_next;
                }
            }
            self.action_counts[action] = self.action_counts[action].wrapping_add(p.count as u32);
            sum = sum.wrapping_add(p.count as u32);
        }

        let mut packets = VecDeque::with_capacity(transfers.len() + rest.len() + delivers.len() + keeps.len());
        packets.extend(transfers.into_iter().rev());
        packets.extend(rest);
        packets.extend(delivers);
        packets.extend(keeps);
        self.packets = packets;

        self.action_counts[DELIVER] > 0 || self.action_counts[TRANSFER] > 0
    }

    /// `Reassign<from, to>` between neighbouring actions; Deliver to Transfer also clears the next hops.
    pub fn reassign(&mut self, from: usize, to: usize, max_move: u32) -> u32 {
        let max_move = self.action_counts[from].min(max_move);
        if from == DELIVER && to == TRANSFER {
            let transfer = self.action_counts[TRANSFER];
            let mut sum: u32 = 0;
            let mut k = 0;
            while sum < transfer.wrapping_add(max_move) {
                let cp = self.packets[k];
                k += 1;
                sum = sum.wrapping_add(pk(cp).count as u32);
                if sum <= transfer {
                    continue;
                }
                if sum > transfer.wrapping_add(max_move) {
                    // The size is computed as in C++, operator precedence included.
                    let cp_split = cargopacket::split(pk(cp), sum.wrapping_sub(transfer).wrapping_add(max_move)).expect("cargo packet pool full");
                    sum = sum.wrapping_sub(pk(cp_split).count as u32);
                    // Inserted before the C++ iterator, which already points past it: it is not visited.
                    self.packets.insert(k, cp_split);
                    k += 1;
                }
                pk(cp).next_hop = INVALID_STATION;
            }
        }
        self.action_counts[from] -= max_move;
        self.action_counts[to] = self.action_counts[to].wrapping_add(max_move);
        max_move
    }

    /// `Return`: return reserved cargo to the station.
    pub fn return_cargo(&mut self, max_move: u32, dest: &mut StationCargoList, next: u16, current_tile: u32) -> u32 {
        let max_move = self.action_counts[LOAD].min(max_move);
        let mut mm = max_move;
        self.pop_cargo(&mut mm, |src, mm, cp| {
            let cp_new = movement_preprocess(mm, cp).unwrap_or(cp);
            let n = pk(cp_new);
            debug_assert!(n.count as u32 <= dest.reserved_count);
            update_unloading_tile(n, current_tile);
            src.remove_from_meta(n, LOAD, n.count as u32);
            dest.reserved_count = dest.reserved_count.wrapping_sub(n.count as u32);
            dest.append(cp_new, next);
            cp_new == cp
        });
        max_move
    }

    /// `Shift`: move kept cargo to another vehicle.
    pub fn shift(&mut self, max_move: u32, dest: &mut VehicleCargoList) -> u32 {
        let max_move = self.count.min(max_move);
        let mut mm = max_move;
        self.pop_cargo(&mut mm, |src, mm, cp| {
            let cp_new = movement_preprocess(mm, cp).unwrap_or(cp);
            let n = pk(cp_new);
            src.remove_from_meta(n, KEEP, n.count as u32);
            dest.append(cp_new, KEEP);
            cp_new == cp
        });
        max_move
    }

    /// `Unload`: transfer cargo to the station, then deliver.
    pub fn unload(&mut self, max_move: u32, dest: &mut StationCargoList, cargo: u8, payment: *mut c_void, current_tile: u32) -> u32 {
        let mut moved = 0;
        if self.action_counts[TRANSFER] > 0 {
            let mv = self.action_counts[TRANSFER].min(max_move);
            let mut mm = mv;
            self.shift_cargo(&mut mm, |src, mm, cp| {
                let Some(cp_new) = movement_preprocess(mm, cp) else { return false };
                let n = pk(cp_new);
                update_unloading_tile(n, current_tile);
                src.remove_from_meta(n, TRANSFER, n.count as u32);
                // No transfer credits here as they were already granted during Stage().
                dest.append(cp_new, n.next_hop);
                cp_new == cp
            });
            moved += mv;
        }
        if self.action_counts[TRANSFER] == 0 && self.action_counts[DELIVER] > 0 && moved < max_move {
            let mv = self.action_counts[DELIVER].min(max_move - moved);
            let mut mm = mv;
            let cb = cb();
            self.shift_cargo(&mut mm, |src, mm, cp| {
                let remove = removal_preprocess(mm, cp);
                src.remove_from_meta(pk(cp), DELIVER, remove);
                unsafe { (cb.pay_final_delivery)(payment, cargo, cp.as_ptr(), remove, current_tile) };
                removal_postprocess(cp, remove)
            });
            moved += mv;
        }
        moved
    }

    /// `Truncate`: remove cargo from the back.
    pub fn truncate(&mut self, max_move: u32) -> u32 {
        let max_move = self.count.min(max_move);
        let mut mm = max_move;
        self.pop_cargo(&mut mm, |src, mm, cp| {
            let remove = removal_preprocess(mm, cp);
            let mut remaining = remove;
            for action in [KEEP, TRANSFER, DELIVER, LOAD] {
                remaining -= src.try_remove_from_meta(pk(cp), action, remaining);
                if remaining == 0 {
                    break;
                }
            }
            debug_assert!(remaining == 0);
            removal_postprocess(cp, remove)
        });
        max_move
    }

    /// `Reroute`: give the transfers headed for `avoid` or `avoid2` a new next hop, moving them to `dest`
    /// (`None`: this list).
    pub fn reroute(&mut self, max_move: u32, mut dest: Option<&mut VehicleCargoList>, avoid: u16, avoid2: u16, ge: *const c_void) -> u32 {
        let cb = cb();
        let max_move = self.action_counts[TRANSFER].min(max_move);
        let mut mm = max_move;
        // Packets are pushed to the front of the destination; with the same list they end up before the
        // packets not handled yet, in reverse order.
        let mut front: Vec<Cp> = Vec::new();
        while let Some(&cp) = self.packets.front() {
            if mm == 0 {
                break;
            }
            let cp_new = movement_preprocess(&mut mm, cp).unwrap_or(cp);
            let n = pk(cp_new);
            if n.next_hop == avoid || n.next_hop == avoid2 {
                // As in C++, the next hop is set on the original packet.
                let via = unsafe { (cb.reroute_via)(ge, n.first_station, avoid, avoid2) };
                pk(cp).next_hop = via;
            }
            match dest.as_deref_mut() {
                Some(d) => {
                    self.remove_from_meta(n, TRANSFER, n.count as u32);
                    d.add_to_meta(n, TRANSFER);
                    d.packets.push_front(cp_new);
                }
                None => front.push(cp_new),
            }
            if cp_new != cp {
                break;
            }
            self.packets.pop_front();
        }
        for cp in front {
            self.packets.push_front(cp);
        }
        max_move
    }

    /// Delete all packets (the C++ destructor).
    pub fn delete_packets(&mut self) {
        for cp in self.packets.drain(..) {
            cargopacket::delete(cp);
        }
    }
}

/// `StationCargoList`; the cached values come first so C++ can read them (`RttdStationCargoHeader`).
#[repr(C)]
#[derive(Debug, Default)]
pub struct StationCargoList {
    /// Number of cargo entities available for loading.
    pub count: u32,
    /// Amount of cargo being reserved for loading.
    pub reserved_count: u32,
    /// Sum of the cargo aging periods in transit of each entity.
    pub cargo_periods_in_transit: u64,
    /// The packets by next hop.
    pub packets: BTreeMap<u16, VecDeque<Cp>>,
}

impl StationCargoList {
    fn add_to_cache(&mut self, cp: &CargoPacket) {
        self.count = self.count.wrapping_add(cp.count as u32);
        self.cargo_periods_in_transit = self.cargo_periods_in_transit.wrapping_add(cp.periods_in_transit as u64 * cp.count as u64);
    }

    fn remove_from_cache(&mut self, cp: &CargoPacket, count: u32) {
        self.count = self.count.wrapping_sub(count);
        self.cargo_periods_in_transit = self.cargo_periods_in_transit.wrapping_sub(cp.periods_in_transit as u64 * count as u64);
    }

    /// `Append`: add a packet headed for `next`, merging when possible.
    pub fn append(&mut self, cp: Cp, next: u16) {
        self.add_to_cache(pk(cp));
        let list = self.packets.entry(next).or_default();
        for &icp in list.iter().rev() {
            if try_merge(icp, cp) {
                return;
            }
        }
        list.push_back(cp);
    }

    /// `InvalidateCache`.
    pub fn invalidate_cache(&mut self) {
        self.count = 0;
        self.cargo_periods_in_transit = 0;
        let packets = std::mem::take(&mut self.packets);
        for list in packets.values() {
            for &cp in list {
                self.add_to_cache(pk(cp));
            }
        }
        self.packets = packets;
    }

    /// `ShiftCargo` for one next hop: false when the action stopped before the end of the packets.
    fn shift_cargo_for(&mut self, max_move: &mut u32, next: u16, action: &mut impl FnMut(&mut Self, &mut u32, Cp) -> bool) -> bool {
        loop {
            let Some(&cp) = self.packets.get(&next).and_then(|l| l.front()) else { return true };
            if *max_move == 0 {
                return false;
            }
            if !action(self, max_move, cp) {
                return false;
            }
            // MultiMap::erase of the first element of a list removes the list when it becomes empty.
            let list = self.packets.get_mut(&next).unwrap();
            list.pop_front();
            if list.is_empty() {
                self.packets.remove(&next);
            }
        }
    }

    /// `ShiftCargo` over the next hops (in reverse order) and optionally the packets without next hop.
    fn shift_cargo(&mut self, max_move: &mut u32, next: &[u16], include_invalid: bool, mut action: impl FnMut(&mut Self, &mut u32, Cp) -> bool) -> u32 {
        let start = *max_move;
        for &n in next.iter().rev() {
            self.shift_cargo_for(max_move, n, &mut action);
            if *max_move == 0 {
                break;
            }
        }
        if include_invalid && *max_move > 0 {
            self.shift_cargo_for(max_move, INVALID_STATION, &mut action);
        }
        start - *max_move
    }

    /// `Truncate`: remove cargo, randomly spread over the packets; `per_source` receives the cargo per source
    /// station as the C++ `cargo_per_source` map (wrapping additions).
    pub fn truncate(&mut self, max_move: u32, mut per_source: Option<&mut BTreeMap<u16, u32>>) -> u32 {
        let cb = cb();
        let max_move = max_move.min(self.count);
        let prev_count = self.count;
        let mut moved: u32 = 0;
        let mut pass: u32 = 0;
        let add = |m: &mut Option<&mut BTreeMap<u16, u32>>, k: u16, v: u32, sub: bool| {
            if let Some(m) = m.as_deref_mut() {
                let e = m.entry(k).or_insert(0);
                *e = if sub { e.wrapping_sub(v) } else { e.wrapping_add(v) };
            }
        };
        while max_move > moved {
            let keys: Vec<u16> = self.packets.keys().copied().collect();
            for key in keys {
                let mut idx = 0;
                while let Some(list) = self.packets.get(&key) {
                    if idx >= list.len() {
                        break;
                    }
                    let cp = list[idx];
                    let p = pk(cp);
                    if prev_count > max_move && unsafe { (cb.random_range)(prev_count) } < prev_count - max_move {
                        if pass == 0 {
                            add(&mut per_source, p.first_station, p.count as u32, false);
                        }
                        idx += 1;
                        continue;
                    }
                    let diff = max_move - moved;
                    if p.count as u32 > diff {
                        if diff > 0 {
                            self.remove_from_cache(p, diff);
                            p.reduce(diff);
                            moved += diff;
                        }
                        if pass > 0 {
                            add(&mut per_source, p.first_station, diff, true);
                            return moved;
                        } else {
                            add(&mut per_source, p.first_station, p.count as u32, false);
                            idx += 1;
                        }
                    } else {
                        let list = self.packets.get_mut(&key).unwrap();
                        list.remove(idx);
                        if idx == 0 && list.is_empty() {
                            self.packets.remove(&key);
                        }
                        if pass > 0 {
                            add(&mut per_source, p.first_station, p.count as u32, true);
                        }
                        moved += p.count as u32;
                        self.remove_from_cache(p, p.count as u32);
                        cargopacket::delete(cp);
                    }
                }
            }
            pass += 1;
        }
        moved
    }

    /// `Reserve`: reserve cargo for loading into `dest`.
    pub fn reserve(&mut self, max_move: u32, dest: &mut VehicleCargoList, next_station: &[u16], current_tile: u32) -> u32 {
        let mut mm = max_move;
        self.shift_cargo(&mut mm, next_station, true, |src, mm, cp| {
            let Some(cp_new) = movement_preprocess(mm, cp) else { return false };
            let n = pk(cp_new);
            update_loading_tile(n, current_tile);
            src.reserved_count = src.reserved_count.wrapping_add(n.count as u32);
            src.remove_from_cache(n, n.count as u32);
            dest.append(cp_new, LOAD);
            cp_new == cp
        })
    }

    /// `Load`: load reserved cargo, or else cargo from the station, into `dest`.
    pub fn load(&mut self, max_move: u32, dest: &mut VehicleCargoList, next_station: &[u16], current_tile: u32) -> u32 {
        let mv = dest.action_counts[LOAD].min(max_move);
        if mv > 0 {
            self.reserved_count = self.reserved_count.wrapping_sub(mv);
            dest.reassign(LOAD, KEEP, mv);
            return mv;
        }
        let mut mm = max_move;
        self.shift_cargo(&mut mm, next_station, true, |src, mm, cp| {
            let Some(cp_new) = movement_preprocess(mm, cp) else { return false };
            let n = pk(cp_new);
            update_loading_tile(n, current_tile);
            src.remove_from_cache(n, n.count as u32);
            dest.append(cp_new, KEEP);
            cp_new == cp
        })
    }

    /// `Reroute`: move the packets headed for `avoid` to new next hops in `dest` (`None`: this list).
    pub fn reroute(&mut self, max_move: u32, mut dest: Option<&mut StationCargoList>, avoid: u16, avoid2: u16, ge: *const c_void) -> u32 {
        let cb = cb();
        let mut mm = max_move;
        self.shift_cargo(&mut mm, &[avoid], false, |src, mm, cp| {
            let cp_new = movement_preprocess(mm, cp).unwrap_or(cp);
            let n = pk(cp_new);
            let next = unsafe { (cb.reroute_via)(ge, n.first_station, avoid, avoid2) };
            debug_assert!(next != avoid && next != avoid2);
            let d: &mut StationCargoList = match dest.as_deref_mut() {
                Some(d) => {
                    src.remove_from_cache(n, n.count as u32);
                    d.add_to_cache(n);
                    d
                }
                None => src,
            };
            d.packets.entry(next).or_default().push_back(cp_new);
            cp_new == cp
        })
    }

    /// `HasCargoFor`.
    pub fn has_cargo_for(&self, next: &[u16]) -> bool {
        next.iter().any(|n| self.packets.contains_key(n)) || self.packets.contains_key(&INVALID_STATION)
    }

    /// `GetFirstStation`.
    pub fn first_station(&self) -> u16 {
        if self.count == 0 {
            return INVALID_STATION;
        }
        self.packets.values().next().and_then(|l| l.front()).map_or(INVALID_STATION, |&cp| pk(cp).first_station)
    }

    /// Delete all packets (the C++ destructor).
    pub fn delete_packets(&mut self) {
        for (_, list) in std::mem::take(&mut self.packets) {
            for cp in list {
                cargopacket::delete(cp);
            }
        }
    }
}

pub mod ffi {
    use super::*;

    fn span<'a, T>(p: *const T, n: usize) -> &'a [T] {
        if n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p, n) } }
    }

    #[inline]
    fn nn(cp: *mut CargoPacket) -> Cp {
        NonNull::new(cp).expect("null cargo packet")
    }

    /// Register the C++ callbacks.
    ///
    /// # Safety
    /// `cb` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cargo_set_callbacks(c: *const Callbacks) {
        unsafe { CALLBACKS = Some(*c) };
    }

    // Vehicle cargo lists. All pointers must be valid lists created by rttd_vcl_new / rttd_scl_new.

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_vcl_new() -> *mut VehicleCargoList {
        Box::into_raw(Box::default())
    }

    /// Free the list, deleting its packets.
    ///
    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_delete(l: *mut VehicleCargoList) {
        let mut b = unsafe { Box::from_raw(l) };
        b.delete_packets();
    }

    /// Forget the packets without deleting them (the pools are being cleaned).
    ///
    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_clear(l: *mut VehicleCargoList) {
        unsafe { (*l).packets.clear() };
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_append(l: *mut VehicleCargoList, cp: *mut CargoPacket, action: u8) {
        unsafe { (*l).append(nn(cp), action as usize) };
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_age_cargo(l: *mut VehicleCargoList) {
        unsafe { (*l).age_cargo() };
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_invalidate_cache(l: *mut VehicleCargoList) {
        unsafe { (*l).invalidate_cache() };
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_keep_all(l: *mut VehicleCargoList) {
        unsafe { (*l).keep_all() };
    }

    /// # Safety
    /// See above; `next` must hold `n` stations.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_stage(
        l: *mut VehicleCargoList,
        accepted: bool,
        current_station: u16,
        next: *const u16,
        n: usize,
        unload_type: u8,
        flow_ctx: *mut c_void,
        cargo: u8,
        payment: *mut c_void,
        current_tile: u32,
    ) -> bool {
        unsafe { (*l).stage(accepted, current_station, span(next, n), unload_type, flow_ctx, cargo, payment, current_tile) }
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_reassign(l: *mut VehicleCargoList, from: u8, to: u8, max_move: u32) -> u32 {
        unsafe { (*l).reassign(from as usize, to as usize, max_move) }
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_return(l: *mut VehicleCargoList, max_move: u32, dest: *mut StationCargoList, next: u16, tile: u32) -> u32 {
        unsafe { (*l).return_cargo(max_move, &mut *dest, next, tile) }
    }

    /// # Safety
    /// See above; `dest` must differ from `l`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_shift(l: *mut VehicleCargoList, max_move: u32, dest: *mut VehicleCargoList) -> u32 {
        assert!(l != dest);
        unsafe { (*l).shift(max_move, &mut *dest) }
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_unload(
        l: *mut VehicleCargoList,
        max_move: u32,
        dest: *mut StationCargoList,
        cargo: u8,
        payment: *mut c_void,
        tile: u32,
    ) -> u32 {
        unsafe { (*l).unload(max_move, &mut *dest, cargo, payment, tile) }
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_truncate(l: *mut VehicleCargoList, max_move: u32) -> u32 {
        unsafe { (*l).truncate(max_move) }
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_reroute(
        l: *mut VehicleCargoList,
        max_move: u32,
        dest: *mut VehicleCargoList,
        avoid: u16,
        avoid2: u16,
        ge: *const c_void,
    ) -> u32 {
        unsafe {
            let d = if dest == l { None } else { Some(&mut *dest) };
            (*l).reroute(max_move, d, avoid, avoid2, ge)
        }
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_len(l: *const VehicleCargoList) -> usize {
        unsafe { (*l).packets.len() }
    }

    /// # Safety
    /// See above; `i` must be below the length.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_at(l: *const VehicleCargoList, i: usize) -> *mut CargoPacket {
        unsafe { (&(*l).packets)[i].as_ptr() }
    }

    /// Append a loaded packet without touching the caches (savegame loading).
    ///
    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_vcl_push_loaded(l: *mut VehicleCargoList, cp: *mut CargoPacket) {
        unsafe { (*l).packets.push_back(nn(cp)) };
    }

    // Station cargo lists.

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_scl_new() -> *mut StationCargoList {
        Box::into_raw(Box::default())
    }

    /// Free the list, deleting its packets.
    ///
    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_delete(l: *mut StationCargoList) {
        let mut b = unsafe { Box::from_raw(l) };
        b.delete_packets();
    }

    /// Forget the packets without deleting them (the pools are being cleaned).
    ///
    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_clear(l: *mut StationCargoList) {
        unsafe { (*l).packets.clear() };
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_append(l: *mut StationCargoList, cp: *mut CargoPacket, next: u16) {
        unsafe { (*l).append(nn(cp), next) };
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_invalidate_cache(l: *mut StationCargoList) {
        unsafe { (*l).invalidate_cache() };
    }

    /// Truncate; when `per_source` is given it is called for each source station with the amount to add
    /// (wrapping) to the C++ `cargo_per_source` map, in station order.
    ///
    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_truncate(
        l: *mut StationCargoList,
        max_move: u32,
        per_source: Option<unsafe extern "C" fn(ctx: *mut c_void, station: u16, amount: u32)>,
        ctx: *mut c_void,
    ) -> u32 {
        let mut map = BTreeMap::new();
        let moved = unsafe { (*l).truncate(max_move, per_source.map(|_| &mut map)) };
        if let Some(f) = per_source {
            for (k, v) in map {
                unsafe { f(ctx, k, v) };
            }
        }
        moved
    }

    /// # Safety
    /// See above; `next` must hold `n` stations.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_reserve(
        l: *mut StationCargoList,
        max_move: u32,
        dest: *mut VehicleCargoList,
        next: *const u16,
        n: usize,
        tile: u32,
    ) -> u32 {
        unsafe { (*l).reserve(max_move, &mut *dest, span(next, n), tile) }
    }

    /// # Safety
    /// See above; `next` must hold `n` stations.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_load(l: *mut StationCargoList, max_move: u32, dest: *mut VehicleCargoList, next: *const u16, n: usize, tile: u32) -> u32 {
        unsafe { (*l).load(max_move, &mut *dest, span(next, n), tile) }
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_reroute(
        l: *mut StationCargoList,
        max_move: u32,
        dest: *mut StationCargoList,
        avoid: u16,
        avoid2: u16,
        ge: *const c_void,
    ) -> u32 {
        unsafe {
            let d = if dest == l { None } else { Some(&mut *dest) };
            (*l).reroute(max_move, d, avoid, avoid2, ge)
        }
    }

    /// # Safety
    /// See above; `next` must hold `n` stations.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_has_cargo_for(l: *const StationCargoList, next: *const u16, n: usize) -> bool {
        unsafe { (*l).has_cargo_for(span(next, n)) }
    }

    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_first_station(l: *const StationCargoList) -> u16 {
        unsafe { (*l).first_station() }
    }

    /// Number of next hops with a list (`MultiMap::MapSize`).
    ///
    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_map_size(l: *const StationCargoList) -> usize {
        unsafe { (*l).packets.len() }
    }

    /// Call `f` for each list (all of them, or only the one of `only` when it is not negative), in next hop order,
    /// with its packets; the list must not be changed meanwhile.
    ///
    /// # Safety
    /// See above.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_for_each_list(
        l: *const StationCargoList,
        only: i32,
        f: unsafe extern "C" fn(ctx: *mut c_void, next: u16, packets: *const *mut CargoPacket, n: usize),
        ctx: *mut c_void,
    ) {
        let mut buf: Vec<*mut CargoPacket> = Vec::new();
        for (&k, list) in unsafe { &(*l).packets } {
            if only >= 0 && k as i32 != only {
                continue;
            }
            buf.clear();
            buf.extend(list.iter().map(|p| p.as_ptr()));
            unsafe { f(ctx, k, buf.as_ptr(), buf.len()) };
        }
    }

    /// Add loaded packets to the list of `next`, creating it even when empty, without touching the caches
    /// (savegame loading).
    ///
    /// # Safety
    /// See above; `packets` must hold `n` valid packets.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scl_push_loaded(l: *mut StationCargoList, next: u16, packets: *const *mut CargoPacket, n: usize) {
        let list = unsafe { (*l).packets.entry(next).or_default() };
        list.extend(span(packets, n).iter().map(|&p| nn(p)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static DELIVERED: AtomicU32 = AtomicU32::new(0);

    unsafe extern "C" fn pay_transfer(_: *mut c_void, _: u8, _: *mut CargoPacket, count: u32, _: u32) -> i64 {
        10 * count as i64
    }
    unsafe extern "C" fn pay_final_delivery(_: *mut c_void, _: u8, _: *mut CargoPacket, count: u32, _: u32) {
        DELIVERED.fetch_add(count, Ordering::Relaxed);
    }
    /// Packets from station 1 go to 7 (the current station: delivered), from 2 to 8 (next station: kept),
    /// from 3 to 9 (transferred).
    unsafe extern "C" fn stage_flow(_: *mut c_void, cp: *mut CargoPacket, _: u8, restricted: *mut bool) -> u16 {
        unsafe {
            *restricted = false;
            (*cp).first_station + 6
        }
    }
    unsafe extern "C" fn reroute_via(_: *const c_void, source: u16, _: u16, _: u16) -> u16 {
        source + 20
    }
    unsafe extern "C" fn random_range(_: u32) -> u32 {
        u32::MAX
    }

    fn packet(count: u16, first_station: u16, source_xy: u32) -> Cp {
        #[allow(clippy::deref_addrof)]
        let pool = unsafe { &mut *(&raw mut cargopacket::CARGO_PACKETS) };
        let i = pool.insert(Box::new(CargoPacket { count, first_station, source_xy, feeder_share: 0, ..Default::default() })).unwrap();
        let b = pool.get_mut(i).unwrap();
        b.index = i as u32;
        NonNull::from(&mut **b)
    }

    fn counts(v: &VehicleCargoList) -> Vec<u16> {
        v.packets.iter().map(|&p| pk(p).count).collect()
    }

    #[test]
    fn lists_and_actions() {
        let c = Callbacks { pay_transfer, pay_final_delivery, stage_flow, reroute_via, random_range };
        unsafe { ffi::rttd_cargo_set_callbacks(&c) };
        // Loading and unloading update the travelled distance with the tile coordinates.
        assert!(crate::map::ffi::rttd_map_allocate(64, 64));

        // Station list: packets merge per next hop when they come from the same place.
        let mut st = StationCargoList::default();
        st.append(packet(5, 1, 100), INVALID_STATION);
        st.append(packet(3, 1, 100), INVALID_STATION);
        st.append(packet(4, 2, 200), INVALID_STATION);
        st.append(packet(6, 3, 300), 50);
        assert_eq!(st.count, 18);
        assert_eq!(st.packets[&INVALID_STATION].len(), 2);
        assert!(st.has_cargo_for(&[]));
        assert_eq!(st.first_station(), 3);

        // Reserve 10 for a vehicle going to 50: the packets for 50 first, then those without next hop.
        let mut v = VehicleCargoList::default();
        assert_eq!(st.reserve(10, &mut v, &[50], 0), 10);
        assert_eq!((st.count, st.reserved_count), (8, 10));
        assert_eq!(v.action_counts, [0, 0, 0, 10]);
        assert!(!st.packets.contains_key(&50));
        // Loading takes the reservation.
        assert_eq!(st.load(100, &mut v, &[50], 0), 10);
        assert_eq!((st.reserved_count, v.action_counts), (0, [0, 0, 10, 0]));
        // Then the rest of the station.
        assert_eq!(st.load(100, &mut v, &[50], 0), 8);
        assert_eq!(st.count, 0);
        assert!(st.packets.is_empty());
        assert_eq!(v.count, 18);

        // Stage at station 7 going to 8: from 1 delivered, from 2 kept, from 3 transferred.
        let accepted = true;
        assert!(v.stage(accepted, 7, &[8], 0, std::ptr::null_mut(), 0, std::ptr::null_mut(), 0));
        assert_eq!(v.action_counts, [6, 8, 4, 0]);
        assert_eq!(v.feeder_share, 60);
        // Transfers first, then deliveries, then kept cargo.
        assert_eq!(counts(&v), vec![6, 8, 4]);
        assert_eq!(pk(v.packets[0]).next_hop, 9);

        // Unload: transfers go to the station by next hop, then deliveries are paid.
        let mut st2 = StationCargoList::default();
        assert_eq!(v.unload(100, &mut st2, 0, std::ptr::null_mut(), 0), 14);
        assert_eq!(st2.packets[&9].len(), 1);
        assert_eq!(DELIVERED.load(Ordering::Relaxed), 8);
        assert_eq!(v.count, 4);
        assert_eq!(v.action_counts, [0, 0, 4, 0]);

        // Reroute the station cargo headed for 9.
        assert_eq!(st2.reroute(u32::MAX, None, 9, INVALID_STATION, std::ptr::null()), 6);
        assert_eq!(st2.packets.keys().copied().collect::<Vec<_>>(), vec![23]);
        assert_eq!(st2.count, 6);

        // Truncate: the random draw never spares a packet.
        assert_eq!(st2.truncate(2, None), 2);
        assert_eq!(st2.count, 4);
        let mut per_source = BTreeMap::new();
        assert_eq!(st2.truncate(u32::MAX, Some(&mut per_source)), 4);
        assert!(st2.packets.is_empty());

        // Shift between vehicles, truncate and age.
        let mut v2 = VehicleCargoList::default();
        assert_eq!(v.shift(3, &mut v2), 3);
        assert_eq!((v.count, v2.count), (1, 3));
        v2.age_cargo();
        assert_eq!(v2.cargo_periods_in_transit, 3);
        assert_eq!(v2.truncate(u32::MAX), 3);
        v.delete_packets();
    }
}
