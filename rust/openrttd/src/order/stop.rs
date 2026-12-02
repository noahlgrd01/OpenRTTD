/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the order handling of a vehicle stopping at a station (`src/vehicle.cpp`): the implicit orders of
//! `Vehicle::BeginLoading` and `Vehicle::DeleteUnreachedImplicitOrders`, `Vehicle::HandleLoading` and
//! `Vehicle::LeaveStation`. Cargo, statistics, link graph, NewGRF triggers and redraws stay C++ callbacks.

use super::{
    INVALID_VEH_ORDER_ID, OLFB_NO_LOAD, OT_DUMMY, OT_GOTO_STATION, OT_IMPLICIT, OT_LEAVESTATION, OT_LOADING, OUFB_NO_UNLOAD, VEH_ROAD, VEH_TRAIN, Veh, host,
};

/// `IMPLICIT_ORDER_ONLY_CAP`.
const IMPLICIT_ORDER_ONLY_CAP: u8 = 32;
/// `MAX_VEH_ORDER_ID`.
const MAX_VEH_ORDER_ID: u8 = INVALID_VEH_ORDER_ID - 1;
/// `StationID::Invalid()`.
const INVALID_STATION: u16 = u16::MAX;

impl Veh<'_> {
    fn is_ground_vehicle(&self) -> bool {
        self.0.vtype == VEH_TRAIN || self.0.vtype == VEH_ROAD
    }
    fn last_station_visited(&self) -> u16 {
        unsafe { *self.0.last_station_visited }
    }
    fn suppress_implicit_orders(&self) -> bool {
        call!(suppresses_implicit_orders(self.0.v))
    }
    fn delete_order(&self, index: u8) {
        call!(delete_order(self.0.v, index))
    }
}

/// `Vehicle::DeleteUnreachedImplicitOrders`: delete the implicit orders up to the current real order.
pub fn delete_unreached_implicit_orders(v: &Veh) {
    if v.is_ground_vehicle() && v.suppress_implicit_orders() {
        // Do not delete orders, only skip them.
        call!(clear_suppress_implicit_orders(v.0.v));
        *v.implicit() = *v.real();
        v.invalidate(0);
        return;
    }

    let mut cur = *v.implicit();
    while cur != INVALID_VEH_ORDER_ID {
        if *v.implicit() == *v.real() {
            break;
        }
        if v.order(cur).expect("implicit order").is_type(OT_IMPLICIT) {
            // DeleteOrder resyncs the order indices.
            v.delete_order(*v.implicit());
        } else {
            // Skip non-implicit orders, e.g. service orders.
            let n = v.num_orders();
            let next = if n == 0 { INVALID_VEH_ORDER_ID } else { ((cur as u32 + 1) % n as u32) as u8 };
            if cur < next {
                *v.implicit() += 1;
            } else {
                // Wrapped around.
                *v.implicit() = 0;
            }
            cur = next;
        }
    }
}

/// The order part of `Vehicle::BeginLoading`: the current order becomes a loading order, and the implicit orders
/// are updated when the vehicle was not scheduled to stop here.
pub fn begin_loading(v: &Veh) {
    let station = v.last_station_visited();
    let current = *v.current_order();
    if current.is_type(OT_GOTO_STATION) && current.dest == station {
        delete_unreached_implicit_orders(v);
        // Both order indices point to the destination station now: start loading.
        v.current_order().type_ = OT_LOADING;
        v.update_timetable(true);
        // Both non-stop flags mark the actual destination (so that e.g. trains arriving at random stations are
        // not marked lost).
        let o = v.current_order();
        o.type_ = (o.type_ & 0x3F) | 0xC0;
        return;
    }

    // Not scheduled to stop here: insert an implicit order to show the stop. Only ground vehicles have implicit
    // orders, but e.g. aircraft might still enter the 'wrong' terminal when skipping orders.
    let in_list = v.order(*v.implicit());
    if v.is_ground_vehicle() && !in_list.is_some_and(|o| o.is_type(OT_IMPLICIT) && o.dest == station) {
        let suppress = v.suppress_implicit_orders();
        let n = v.num_orders();
        // No consecutive duplicates of implicit orders.
        let prev_order = if *v.implicit() > 0 {
            v.order(*v.implicit() - 1)
        } else if n > 1 {
            v.order(n - 1)
        } else {
            None
        };
        if prev_order.is_none_or(|p| (!p.is_type(OT_IMPLICIT) && !p.is_type(OT_GOTO_STATION)) || p.dest != station) {
            // Prefer deleting implicit orders to inserting new ones: look whether the right order follows later.
            // With only implicit orders the last order counts as an explicit one, unless there are too many.
            let manual = v.span().num_manual_orders;
            let mut target = *v.implicit() as i32;
            let mut found = false;
            while target != *v.real() as i32 || manual == 0 {
                let Some(order) = v.order(target as u8) else { break };
                if order.is_type(OT_IMPLICIT) && order.dest == station {
                    found = true;
                    break;
                }
                target += 1;
                if target >= v.num_orders() as i32 {
                    if manual == 0 && v.num_orders() < IMPLICIT_ORDER_ONLY_CAP {
                        break;
                    }
                    target = 0;
                }
                if target == *v.implicit() as i32 {
                    break;
                }
            }

            if found {
                if suppress {
                    // Skip to the found order.
                    *v.implicit() = target as u8;
                    v.invalidate(0);
                } else {
                    // Delete all implicit orders up to the station just reached.
                    let mut order = v.order(*v.implicit()).expect("order");
                    while !order.is_type(OT_IMPLICIT) || order.dest != station {
                        if order.is_type(OT_IMPLICIT) {
                            v.delete_order(*v.implicit());
                        } else {
                            // Skip non-implicit orders, e.g. service orders.
                            *v.implicit() += 1;
                        }
                        order = match v.order(*v.implicit()) {
                            Some(o) => o,
                            None => {
                                // Wrapped around.
                                *v.implicit() = 0;
                                v.order(0).expect("order")
                            }
                        };
                    }
                }
            } else if !suppress && call!(can_add_order(v.0.v)) && v.num_orders() < MAX_VEH_ORDER_ID {
                call!(insert_implicit_order(v.0.v, station, *v.implicit()));
                if *v.implicit() > 0 {
                    *v.implicit() -= 1;
                }
                // InsertOrder disabled creating implicit orders for all vehicles with the same implicit order;
                // re-enable it for this vehicle.
                call!(clear_suppress_implicit_orders(v.0.v));
            }
        }
    }
    // `Order::MakeLoading(false)`.
    let o = v.current_order();
    o.type_ = OT_LOADING;
    o.flags = 0;
}

/// `Vehicle::LeaveStation`: the actions when leaving a station.
pub fn leave_station(v: &Veh) {
    debug_assert!(v.current_order().is_type(OT_LOADING));
    call!(delete_cargo_payment(v.0.v));

    let current = *v.current_order();
    // Only update the timetable if the vehicle was supposed to stop here.
    if current.non_stop_type() != 0 {
        v.update_timetable(false);
    }

    // SAFETY: the view points into a live vehicle.
    let last_loading_station = unsafe { &mut *v.0.last_loading_station };
    if current.load_type() != OLFB_NO_LOAD || current.unload_type() != OUFB_NO_UNLOAD {
        if current.can_leave_with_cargo(*last_loading_station != INVALID_STATION) {
            // Refresh the next hop statistics at least once during the stop, with refit_cap == cargo_cap.
            call!(refresh_links(v.0.v));
            // The vehicle could load here or stop with cargo loaded.
            *last_loading_station = v.last_station_visited();
            unsafe { *v.0.last_loading_tick = *host().tick_counter };
        } else {
            // The vehicle had to unload or transfer everything and leaves empty.
            *last_loading_station = INVALID_STATION;
        }
    }

    // `Order::MakeLeaveStation`.
    let o = v.current_order();
    o.type_ = OT_LEAVESTATION;
    o.flags = 0;
    call!(left_station(v.0.v));
}

/// `Vehicle::HandleLoading`: leave the station when loading is finished, or skip dummy orders.
/// `mode`: whether this is not the first call for this vehicle in this tick.
pub fn handle_loading(v: &Veh, mode: bool) {
    let current = *v.current_order();
    match current.kind() {
        OT_LOADING => {
            // SAFETY: the view points into a live vehicle.
            let (lateness, order_time, flags) = unsafe { (*v.0.lateness_counter, *v.0.current_order_time, *v.0.vehicle_flags) };
            let wait_time = (current.timetabled_wait() as i32 - lateness).max(0);
            const VF_LOADING_FINISHED: u16 = 1 << 0;
            // Not the first call for this tick, or still loading.
            if mode || flags & VF_LOADING_FINISHED == 0 || order_time < wait_time {
                return;
            }
            call!(play_leave_station_sound(v.0.v));
            leave_station(v);

            // Only advance to the next order when just loaded at the current one.
            let station = v.last_station_visited();
            if !v.order(*v.implicit()).is_some_and(|o| (o.is_type(OT_IMPLICIT) || o.is_type(OT_GOTO_STATION)) && o.dest == station) {
                return;
            }
        }
        OT_DUMMY => {}
        _ => return,
    }
    v.increment_implicit_order_index();
}
