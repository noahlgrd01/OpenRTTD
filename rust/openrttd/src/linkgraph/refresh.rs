/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `LinkRefresher` (`src/linkgraph/refresh.cpp`): predicting the next stops of a vehicle from its orders,
//! with the capacities it will have after refits, and refreshing the links between them. Updating the statistics
//! of one link (`RefreshStats`, which calls `IncreaseStats`) and the capacities after a refit are C++ callbacks.

use crate::order::{INVALID_VEH_ORDER_ID, OT_CONDITIONAL, OT_GOTO_DEPOT, OT_GOTO_STATION, OT_IMPLICIT, Order, next_decision_node};
use std::collections::HashSet;
use std::ffi::c_void;

/// `NUM_CARGO`.
const NUM_CARGO: usize = 64;
/// `CARGO_AUTO_REFIT`.
const CARGO_AUTO_REFIT: u8 = 0xFD;
/// `INVALID_CARGO`.
const INVALID_CARGO: u8 = 0xFF;

/// `RefreshFlag` bits.
const USE_NEXT: u8 = 1 << 0;
const HAS_CARGO: u8 = 1 << 1;
const WAS_REFIT: u8 = 1 << 2;
const RESET_REFIT: u8 = 1 << 3;
const IN_AUTOREFIT: u8 = 1 << 4;

/// One part of the consist.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RefreshPart {
    /// The C++ `Vehicle` of this part.
    pub v: *mut c_void,
    pub cargo_type: u8,
    pub cargo_cap: u16,
    pub refit_cap: u16,
}

/// What the link refresher needs from C++ for one run.
#[repr(C)]
pub struct RefreshHost {
    /// The front vehicle.
    pub v: *mut c_void,
    /// The parts of the consist.
    pub parts: *const RefreshPart,
    pub num_parts: u32,
    /// The orders of the vehicle.
    pub orders: *const Order,
    pub num_orders: u8,
    /// Bit `c` set when `CargoSpec::Get(c)->IsValid()`.
    pub valid_cargoes: u64,
    /// Whether the vehicle is an aircraft (its second part carries the mail).
    pub is_aircraft: bool,
    /// Whether link graphs may be merged.
    pub allow_merge: bool,
    /// Whether the vehicle is full loading.
    pub is_full_loading: bool,
    /// The capacity of a part refit to a cargo, with the mail capacity of aircraft; -1 when its engine cannot be
    /// refit to the cargo.
    pub refit_capacity: unsafe extern "C" fn(part: *mut c_void, cargo: u8, mail_capacity: *mut u16) -> i64,
    /// `LinkRefresher::RefreshStats(cur, next)` with the capacities per cargo (`NUM_CARGO` values).
    pub refresh_stats: unsafe extern "C" fn(v: *mut c_void, cur: u8, next: u8, capacities: *const u32, allow_merge: bool, is_full_loading: bool),
}

/// `LinkRefresher::RefitDesc`.
#[derive(Clone, Copy)]
struct RefitDesc {
    cargo: u8,
    capacity: u16,
    remaining: u16,
}

/// `LinkRefresher::Hop`.
type Hop = (u8, u8, u8);

/// `LinkRefresher`; copies of it are made for branches, the seen hops are shared.
#[derive(Clone)]
struct Refresher<'a> {
    host: &'a RefreshHost,
    /// Indexed by cargo type; the C++ `CargoArray` has `NUM_CARGO` entries, the rest only absorbs invalid types.
    capacities: [u32; 256],
    refit_capacities: Vec<RefitDesc>,
    cargo: u8,
}

impl<'a> Refresher<'a> {
    fn new(host: &'a RefreshHost) -> Self {
        let mut r = Refresher { host, capacities: [0; 256], refit_capacities: Vec::new(), cargo: INVALID_CARGO };
        for p in parts(host) {
            r.refit_capacities.push(RefitDesc { cargo: p.cargo_type, capacity: p.cargo_cap, remaining: p.refit_cap });
            if p.refit_cap > 0 {
                assert!((p.cargo_type as usize) < NUM_CARGO);
                r.capacities[p.cargo_type as usize] += p.refit_cap as u32;
            }
        }
        r
    }

    fn order(&self, i: u8) -> &Order {
        // SAFETY: C++ passes the orders of the vehicle, alive during the run.
        unsafe { &*self.host.orders.add(i as usize) }
    }

    fn orders(&self) -> &[Order] {
        unsafe { std::slice::from_raw_parts(self.host.orders, self.host.num_orders as usize) }
    }

    fn cap(&mut self, cargo: u8) -> &mut u32 {
        &mut self.capacities[cargo as usize]
    }

    /// `LinkRefresher::HandleRefit`: the capacities after refitting to a cargo; whether any part can be refit.
    fn handle_refit(&mut self, refit_cargo: u8) -> bool {
        self.cargo = refit_cargo;
        let mut idx = 0;
        let mut any_refit = false;
        for p in parts(self.host) {
            let mut mail_capacity: u16 = 0;
            // SAFETY: callback given by C++ for this run.
            let amount = unsafe { (self.host.refit_capacity)(p.v, self.cargo, &mut mail_capacity) };
            if amount < 0 {
                idx += 1;
                continue;
            }
            let amount = amount as u32;
            any_refit = true;

            // Skip on next refit.
            let r = self.refit_capacities[idx];
            if self.cargo != r.cargo && r.remaining > 0 {
                *self.cap(r.cargo) = self.capacities[r.cargo as usize].wrapping_sub(r.remaining as u32);
                self.refit_capacities[idx].remaining = 0;
            } else if amount < r.remaining as u32 {
                *self.cap(r.cargo) = self.capacities[r.cargo as usize].wrapping_sub(r.remaining as u32 - amount);
                self.refit_capacities[idx].remaining = amount as u16;
            }
            self.refit_capacities[idx].capacity = amount as u16;
            self.refit_capacities[idx].cargo = self.cargo;

            idx += 1;

            // Special case for aircraft with mail.
            if self.host.is_aircraft {
                let r = self.refit_capacities[idx];
                if (mail_capacity as u32) < r.remaining as u32 {
                    *self.cap(r.cargo) = self.capacities[r.cargo as usize].wrapping_sub((r.remaining - mail_capacity) as u32);
                    self.refit_capacities[idx].remaining = mail_capacity;
                }
                self.refit_capacities[idx].capacity = mail_capacity;
                // Aircraft have only one vehicle.
                break;
            }
        }
        any_refit
    }

    /// `LinkRefresher::ResetRefit`: restore the capacities from before the refits.
    fn reset_refit(&mut self) {
        for i in 0..self.refit_capacities.len() {
            let it = self.refit_capacities[i];
            if it.remaining == it.capacity {
                continue;
            }
            *self.cap(it.cargo) = self.capacities[it.cargo as usize].wrapping_add(it.capacity.wrapping_sub(it.remaining) as u32);
            self.refit_capacities[i].remaining = it.capacity;
        }
    }

    /// `LinkRefresher::PredictNextOrder`: the next order to stop at, following conditional orders in branches.
    fn predict_next_order(&mut self, seen: &mut HashSet<Hop>, cur: u8, mut next: u8, mut flags: u8, mut num_hops: u32) -> u8 {
        let num_orders = self.host.num_orders;
        while next < num_orders && (flags & USE_NEXT == 0 || self.order(next).is_type(OT_CONDITIONAL)) {
            // After the first step any further non-conditional order is good.
            flags |= USE_NEXT;

            if self.order(next).is_type(OT_CONDITIONAL) {
                let skip_to = next_decision_node(self.orders(), self.order(next).condition_skip_to_order(), num_hops);
                if skip_to != INVALID_VEH_ORDER_ID && num_hops < num_orders as u32 {
                    // Follow the jump on a copy of the capacity tracking.
                    let mut branch = self.clone();
                    branch.refresh_links(seen, cur, skip_to, flags, num_hops + 1);
                }
            }

            // The following stop: a station or a depot (OrderList::GetNext).
            let following = ((next as u32 + 1) % num_orders as u32) as u8;
            next = next_decision_node(self.orders(), following, num_hops);
            num_hops += 1;
        }
        next
    }

    /// `LinkRefresher::RefreshLinks`: iterate the orders and refresh the links between stops.
    fn refresh_links(&mut self, seen: &mut HashSet<Hop>, mut cur: u8, mut next: u8, mut flags: u8, num_hops: u32) {
        while next < self.host.num_orders {
            let next_order = *self.order(next);

            if (next_order.is_type(OT_GOTO_DEPOT) || next_order.is_type(OT_GOTO_STATION)) && next_order.is_refit() {
                flags |= WAS_REFIT;
                if next_order.refit_cargo != CARGO_AUTO_REFIT {
                    self.handle_refit(next_order.refit_cargo);
                } else if flags & IN_AUTOREFIT == 0 {
                    flags |= IN_AUTOREFIT;
                    let backup = self.clone();
                    for cargo in 0..NUM_CARGO as u8 {
                        if self.host.valid_cargoes & (1 << cargo) != 0 && self.handle_refit(cargo) {
                            self.refresh_links(seen, cur, next, flags, num_hops);
                            *self = backup.clone();
                        }
                    }
                }
            }

            // Only reset the refit capacities if the "previous" next is a station: the consist could load there.
            if flags & WAS_REFIT != 0 && (next_order.is_type(OT_GOTO_STATION) || next_order.is_type(OT_IMPLICIT)) {
                flags |= RESET_REFIT;
            } else {
                flags &= !RESET_REFIT;
            }

            next = self.predict_next_order(seen, cur, next, flags, num_hops);
            if next == INVALID_VEH_ORDER_ID {
                break;
            }
            if !seen.insert((cur, next, self.cargo)) {
                break;
            }

            let next_order = *self.order(next);

            // Don't use the same order again, but choose a new one in the next round.
            flags &= !USE_NEXT;

            // Skip resetting and link refreshing if the next order won't do anything with cargo.
            if !next_order.is_type(OT_GOTO_STATION) && !next_order.is_type(OT_IMPLICIT) {
                continue;
            }

            if flags & RESET_REFIT != 0 {
                self.reset_refit();
                flags &= !(RESET_REFIT | WAS_REFIT);
            }

            let cur_order = *self.order(cur);
            if cur_order.is_type(OT_GOTO_STATION) || cur_order.is_type(OT_IMPLICIT) {
                if cur_order.can_leave_with_cargo(flags & HAS_CARGO != 0) {
                    flags |= HAS_CARGO;
                    let h = self.host;
                    // SAFETY: callback given by C++ for this run.
                    unsafe { (h.refresh_stats)(h.v, cur, next, self.capacities.as_ptr(), h.allow_merge, h.is_full_loading) };
                } else {
                    flags &= !HAS_CARGO;
                }
            }

            // "cur" is only assigned here if the stop is a station, so the link is refreshed from the last station.
            cur = next;
        }
    }
}

fn parts(host: &RefreshHost) -> &[RefreshPart] {
    // SAFETY: C++ passes the parts of the consist, alive during the run.
    unsafe { std::slice::from_raw_parts(host.parts, host.num_parts as usize) }
}

/// `LinkRefresher::Run`: refresh the links of a vehicle with orders, starting at its current implicit order.
pub fn run(host: &RefreshHost, cur_implicit_order_index: u8, has_cargo: bool) {
    if host.num_orders == 0 {
        return;
    }
    // SAFETY: as above.
    let orders = unsafe { std::slice::from_raw_parts(host.orders, host.num_orders as usize) };
    // The first order has to be a useful one.
    let first = next_decision_node(orders, cur_implicit_order_index, 0);
    if first == INVALID_VEH_ORDER_ID {
        return;
    }
    let mut seen = HashSet::new();
    let mut refresher = Refresher::new(host);
    refresher.refresh_links(&mut seen, first, first, if has_cargo { HAS_CARGO } else { 0 }, 0);
}

pub mod ffi {
    use super::*;

    /// Refresh the links of a vehicle.
    ///
    /// # Safety
    /// `host` describes the vehicle's parts, orders and callbacks for the duration of the call.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_linkgraph_refresh(host: *const RefreshHost, cur_implicit_order_index: u8, has_cargo: bool) {
        run(unsafe { &*host }, cur_implicit_order_index, has_cargo)
    }
}
