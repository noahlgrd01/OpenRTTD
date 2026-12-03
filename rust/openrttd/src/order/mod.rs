/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the order processing of `src/order_cmd.cpp` (`ProcessOrders`, `UpdateOrderDest`,
//! `ProcessConditionalOrder`, the order predicates) and of the order index handling of `Vehicle`
//! (`IncrementImplicitOrderIndex`, `IncrementRealOrderIndex`, `UpdateRealOrderIndex`).
//! The order lists stay C++ (`OrderList` holds a `std::vector<Order>`); C++ hands over a view of them.

// `(*(&raw mut HOST))` is the required way to access a `static mut` without creating a reference to it.
#![allow(clippy::deref_addrof)]

use crate::map::tile::TileType;
use std::ffi::c_void;

pub const OT_NOTHING: u8 = 0;
pub const OT_GOTO_STATION: u8 = 1;
pub const OT_GOTO_DEPOT: u8 = 2;
pub const OT_LOADING: u8 = 3;
pub const OT_LEAVESTATION: u8 = 4;
pub const OT_DUMMY: u8 = 5;
pub const OT_GOTO_WAYPOINT: u8 = 6;
pub const OT_CONDITIONAL: u8 = 7;
pub const OT_IMPLICIT: u8 = 8;

/// `OrderNonStopFlag` bits of `Order::GetNonStopType`.
pub const ONSF_NON_STOP: u8 = 1 << 0;
pub const ONSF_GO_VIA: u8 = 1 << 1;
/// `OrderDepotTypeFlag` bits of `Order::GetDepotOrderType`.
pub const ODTF_SERVICE: u8 = 1 << 0;
pub const ODTF_PART_OF_ORDERS: u8 = 1 << 1;
/// `OrderDepotActionFlag` bits of `Order::GetDepotActionType`.
pub const ODATF_NEAREST_DEPOT: u8 = 1 << 1;
/// `OrderLoadType` / `OrderUnloadType` values.
pub const OLFB_NO_LOAD: u8 = 4;
pub const OUFB_UNLOAD: u8 = 1;
pub const OUFB_TRANSFER: u8 = 2;
pub const OUFB_NO_UNLOAD: u8 = 4;

pub const INVALID_VEH_ORDER_ID: u8 = 0xFF;
pub const INVALID_TILE: u32 = u32::MAX;
/// `VehicleType`.
pub const VEH_TRAIN: u8 = 0;
pub const VEH_ROAD: u8 = 1;
pub const VEH_SHIP: u8 = 2;
pub const VEH_AIRCRAFT: u8 = 3;
/// `Ticks::DAY_TICKS`.
const DAY_TICKS: u32 = 74;
/// `VIWD_MODIFY_ORDERS`.
const VIWD_MODIFY_ORDERS: i32 = -2;

/// `Order`, same layout as the C++ struct.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Order {
    /// The type of order (bits 0-3), the stop location (bits 4-5) and the non-stop flags (bits 6-7); the condition
    /// comparator of conditional orders is in bits 5-7.
    pub type_: u8,
    /// Load/unload types, depot order/action types; the order to skip to of conditional orders.
    pub flags: u8,
    /// The destination; the condition variable (bits 11-15) and value (bits 0-10) of conditional orders.
    pub dest: u16,
    pub refit_cargo: u8,
    pub wait_time: u16,
    pub travel_time: u16,
    pub max_speed: u16,
}

const _: () = assert!(std::mem::size_of::<Order>() == 12);

impl Order {
    #[inline]
    pub fn kind(&self) -> u8 {
        self.type_ & 0x0F
    }
    #[inline]
    pub fn is_type(&self, t: u8) -> bool {
        self.kind() == t
    }
    pub fn is_goto_order(&self) -> bool {
        matches!(self.kind(), OT_GOTO_WAYPOINT | OT_GOTO_DEPOT | OT_GOTO_STATION)
    }
    pub fn non_stop_type(&self) -> u8 {
        self.type_ >> 6
    }
    pub fn load_type(&self) -> u8 {
        (self.flags >> 4) & 7
    }
    pub fn unload_type(&self) -> u8 {
        self.flags & 7
    }
    pub fn depot_order_type(&self) -> u8 {
        self.flags & 7
    }
    pub fn depot_action_type(&self) -> u8 {
        (self.flags >> 3) & 0x0F
    }
    pub fn condition_variable(&self) -> u8 {
        (self.dest >> 11) as u8
    }
    pub fn condition_comparator(&self) -> u8 {
        self.type_ >> 5
    }
    pub fn condition_skip_to_order(&self) -> u8 {
        self.flags
    }
    pub fn condition_value(&self) -> u16 {
        self.dest & 0x7FF
    }
    pub fn is_travel_timetabled(&self) -> bool {
        if self.is_type(OT_CONDITIONAL) { self.travel_time > 0 } else { self.flags & 0x80 != 0 }
    }
    pub fn timetabled_travel(&self) -> u16 {
        if self.is_travel_timetabled() { self.travel_time } else { 0 }
    }
    pub fn is_wait_timetabled(&self) -> bool {
        if self.is_type(OT_CONDITIONAL) { self.wait_time > 0 } else { self.flags & 0x08 != 0 }
    }
    pub fn timetabled_wait(&self) -> u16 {
        if self.is_wait_timetabled() { self.wait_time } else { 0 }
    }

    /// `Order::IsRefit`: a refit to a cargo or an automatic refit.
    pub fn is_refit(&self) -> bool {
        self.refit_cargo < 64 || self.refit_cargo == 0xFD
    }

    /// `Order::Free`: type, flags and destination are cleared, the timetable is kept.
    pub fn free(&mut self) {
        self.type_ = OT_NOTHING;
        self.flags = 0;
        self.dest = 0;
    }

    /// `Order::Equals`.
    pub fn equals(&self, other: &Order) -> bool {
        // Go to nearest depot orders only compare the flags without the nearest depot bit, as that and the
        // destination are filled in while the order is evaluated.
        if self.is_type(OT_GOTO_DEPOT)
            && self.type_ == other.type_
            && (self.depot_action_type() & ODATF_NEAREST_DEPOT != 0 || other.depot_action_type() & ODATF_NEAREST_DEPOT != 0)
        {
            return self.depot_order_type() == other.depot_order_type()
                && self.depot_action_type() & !ODATF_NEAREST_DEPOT == other.depot_action_type() & !ODATF_NEAREST_DEPOT;
        }
        self.type_ == other.type_ && self.flags == other.flags && self.dest == other.dest
    }

    /// `Order::ShouldStopAtStation`.
    pub fn should_stop_at_station(&self, last_station_visited: u16, station: u16) -> bool {
        let is_dest_station = self.is_type(OT_GOTO_STATION) && self.dest == station;
        (!self.is_type(OT_GOTO_DEPOT) || self.depot_order_type() & ODTF_PART_OF_ORDERS != 0)
            && last_station_visited != station
            && self.non_stop_type() & (if is_dest_station { ONSF_GO_VIA } else { ONSF_NON_STOP }) == 0
    }

    /// `Order::CanLoadOrUnload`.
    pub fn can_load_or_unload(&self) -> bool {
        (self.is_type(OT_GOTO_STATION) || self.is_type(OT_IMPLICIT))
            && self.non_stop_type() & ONSF_GO_VIA == 0
            && (self.load_type() != OLFB_NO_LOAD || self.unload_type() != OUFB_NO_UNLOAD)
    }

    /// `Order::CanLeaveWithCargo`.
    pub fn can_leave_with_cargo(&self, has_cargo: bool) -> bool {
        self.load_type() != OLFB_NO_LOAD || (has_cargo && self.unload_type() != OUFB_UNLOAD && self.unload_type() != OUFB_TRANSFER)
    }
}

/// The order state of a vehicle, pointing into the C++ `Vehicle`.
#[repr(C)]
pub struct OrderVehicle {
    pub v: *mut c_void,
    pub current_order: *mut Order,
    pub dest_tile: *const u32,
    pub current_order_time: *mut i32,
    pub last_station_visited: *mut u16,
    pub cur_real_order_index: *mut u8,
    pub cur_implicit_order_index: *mut u8,
    pub lateness_counter: *mut i32,
    pub timetable_start: *mut u64,
    /// `VehicleFlags`.
    pub vehicle_flags: *mut u16,
    pub last_loading_station: *mut u16,
    pub last_loading_tick: *mut u64,
    pub index: u32,
    pub vtype: u8,
    /// The orders of the order list, kept up to date by C++ (`OrderList::GetRustSpan`).
    pub span: *const OrderSpan,
}

/// The orders of a vehicle's order list (`OrderList::GetOrders`); empty without an order list.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct OrderSpan {
    pub orders: *mut Order,
    pub num_orders: u8,
    pub num_manual_orders: u8,
}

impl OrderSpan {
    /// The order at an index of this snapshot of the order list (`Vehicle::GetOrder`).
    fn get(&self, index: u8) -> Option<Order> {
        if self.orders.is_null() || index >= self.num_orders {
            return None;
        }
        // SAFETY: index is within the C++ vector, which is not changed while the snapshot is used.
        Some(unsafe { *self.orders.add(index as usize) })
    }

    fn is_implicit(&self, index: u8) -> bool {
        self.get(index).is_some_and(|o| o.is_type(OT_IMPLICIT))
    }
}

/// `ClosestDepot`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClosestDepot {
    pub location: u32,
    pub destination: u16,
    pub reverse: bool,
    pub found: bool,
}

/// What the order processing needs from C++, set once at start-up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct OrderHost {
    /// The orders of the vehicle's order list.
    pub orders: Option<unsafe extern "C" fn(v: *mut c_void) -> OrderSpan>,
    /// `Vehicle::SetDestTile` (virtual).
    pub set_dest_tile: Option<unsafe extern "C" fn(v: *mut c_void, tile: u32)>,
    /// `Vehicle::GetOrderStationLocation` (virtual).
    pub station_location: Option<unsafe extern "C" fn(v: *mut c_void, station: u16) -> u32>,
    /// `Vehicle::NeedsServicing`.
    pub needs_servicing: Option<unsafe extern "C" fn(v: *mut c_void) -> bool>,
    /// `ChangeTimetable(v, order, val, mtf, timetabled)` with `MTF_WAIT_TIME` (0) or `MTF_TRAVEL_TIME` (1).
    pub change_timetable: Option<unsafe extern "C" fn(v: *mut c_void, order: u8, val: u16, mtf: u8, timetabled: bool)>,
    /// `SetWindowDirty(WindowClass::VehicleTimetable, v->index)`.
    pub timetable_dirty: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// `SetWindowDirty(WindowClass::VehicleTimetable, ...)` for all vehicles sharing the orders of `v`.
    pub shared_timetable_dirty: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// `OrderList::GetTimetableTotalDuration`.
    pub timetable_total_duration: Option<unsafe extern "C" fn(v: *mut c_void) -> i32>,
    /// `InvalidateVehicleOrder`.
    pub invalidate_order: Option<unsafe extern "C" fn(v: *mut c_void, data: i32)>,
    /// `Vehicle::FindClosestDepot` (virtual).
    pub find_closest_depot: Option<unsafe extern "C" fn(v: *mut c_void) -> ClosestDepot>,
    /// `Command<Commands::ReverseTrainDirection>::Do` on a train heading for a depot behind it.
    pub reverse_train: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// An aircraft found its nearest hangar: retarget a flying aircraft heading for another airport.
    pub aircraft_nearest_depot: Option<unsafe extern "C" fn(v: *mut c_void, destination: u16)>,
    /// An aircraft follows a hangar order: retarget it when heading for another airport.
    pub aircraft_depot_order: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// `Depot::Get(depot)->xy`.
    pub depot_location: Option<unsafe extern "C" fn(depot: u16) -> u32>,
    /// `Waypoint::Get(waypoint)->xy`.
    pub waypoint_location: Option<unsafe extern "C" fn(waypoint: u16) -> u32>,
    /// The value of an `OrderConditionVariable` for the vehicle (other than `Unconditionally`).
    pub condition_value: Option<unsafe extern "C" fn(v: *mut c_void, variable: u8) -> i32>,
    /// Set `GroundVehicleFlag::SuppressImplicitOrders` of a road vehicle or train.
    pub suppress_implicit_orders: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// Whether `GroundVehicleFlag::SuppressImplicitOrders` is set (false for other vehicles).
    pub suppresses_implicit_orders: Option<unsafe extern "C" fn(v: *mut c_void) -> bool>,
    /// Reset `GroundVehicleFlag::SuppressImplicitOrders`.
    pub clear_suppress_implicit_orders: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// `DeleteOrder(v, index)`.
    pub delete_order: Option<unsafe extern "C" fn(v: *mut c_void, index: u8)>,
    /// Whether an order can be added: `OrderList::CanAllocateItem()` without an order list, true otherwise.
    pub can_add_order: Option<unsafe extern "C" fn(v: *mut c_void) -> bool>,
    /// `InsertOrder` of an implicit order to the station at the index.
    pub insert_implicit_order: Option<unsafe extern "C" fn(v: *mut c_void, station: u16, index: u8)>,
    /// `delete this->cargo_payment`.
    pub delete_cargo_payment: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// `ResetRefitCaps` and `LinkRefresher::Run`.
    pub refresh_links: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// The rest of `LeaveStation` after the order became a leave station order: cargo reservations, the station's
    /// loading vehicles, filling percentage, trip occupancy, NewGRF triggers and redraw.
    pub left_station: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// `Vehicle::PlayLeaveStationSound` (virtual).
    pub play_leave_station_sound: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// `HandleMissingAircraftOrders`.
    pub missing_aircraft_orders: Option<unsafe extern "C" fn(v: *mut c_void)>,
    /// `SetWindowClassesDirty(GetWindowClassForVehicleType(type))`.
    pub vehicle_lists_dirty: Option<unsafe extern "C" fn(vtype: u8)>,
    /// `Station::Get(station)->ship_station.IsEmpty()`.
    pub ship_station_empty: Option<unsafe extern "C" fn(station: u16) -> bool>,
    /// The tile of `Vehicle::GetMovingFront`.
    pub moving_front_tile: Option<unsafe extern "C" fn(v: *mut c_void) -> u32>,
    /// `TimerGameEconomy::date_fract`.
    pub date_fract: *const u16,
    /// `TimerGameTick::counter`.
    pub tick_counter: *const u64,
}

static mut HOST: Option<OrderHost> = None;

fn host() -> &'static OrderHost {
    // SAFETY: written once at start-up, before the game runs.
    unsafe { (*(&raw const HOST)).as_ref().expect("order host not initialised") }
}

macro_rules! call {
    ($f:ident($($a:expr),*)) => {
        unsafe { (host().$f.expect(concat!("order host: ", stringify!($f))))($($a),*) }
    };
}

/// Access to the order state of one vehicle.
pub struct Veh<'a>(pub(crate) &'a OrderVehicle);

impl Veh<'_> {
    pub(crate) fn span(&self) -> OrderSpan {
        // SAFETY: C++ keeps the span of the order list in step with its orders.
        unsafe { *self.0.span }
    }
    pub(crate) fn num_orders(&self) -> u8 {
        self.span().num_orders
    }
    /// `Vehicle::GetOrder`.
    pub(crate) fn order(&self, index: u8) -> Option<Order> {
        self.span().get(index)
    }
    #[allow(clippy::mut_from_ref)] // The state lives in the C++ vehicle, not in self.
    pub(crate) fn current_order(&self) -> &mut Order {
        unsafe { &mut *self.0.current_order }
    }
    fn dest_tile(&self) -> u32 {
        unsafe { *self.0.dest_tile }
    }
    fn set_dest_tile(&self, tile: u32) {
        call!(set_dest_tile(self.0.v, tile))
    }
    #[allow(clippy::mut_from_ref)] // The state lives in the C++ vehicle, not in self.
    pub(crate) fn real(&self) -> &mut u8 {
        unsafe { &mut *self.0.cur_real_order_index }
    }
    #[allow(clippy::mut_from_ref)] // The state lives in the C++ vehicle, not in self.
    fn implicit(&self) -> &mut u8 {
        unsafe { &mut *self.0.cur_implicit_order_index }
    }
    fn invalidate(&self, data: i32) {
        call!(invalidate_order(self.0.v, data))
    }
    fn update_timetable(&self, travelling: bool) {
        timetable::update_vehicle_timetable(self, travelling)
    }

    /// `Vehicle::SkipToNextRealOrderIndex`: advance the real order index, the implicit one is not touched.
    fn skip_to_next_real_order_index(&self) {
        let s = self.span();
        if s.num_manual_orders > 0 {
            loop {
                *self.real() += 1;
                if *self.real() >= s.num_orders {
                    *self.real() = 0;
                }
                if !s.is_implicit(*self.real()) {
                    break;
                }
            }
        } else {
            *self.real() = 0;
        }
    }

    /// `Vehicle::IncrementImplicitOrderIndex`.
    pub fn increment_implicit_order_index(&self) {
        if *self.implicit() == *self.real() {
            self.skip_to_next_real_order_index();
        }
        let s = self.span();
        let n = s.num_orders;
        debug_assert!(*self.real() == 0 || *self.real() < n);
        loop {
            *self.implicit() += 1;
            if *self.implicit() >= n {
                *self.implicit() = 0;
            }
            if *self.implicit() == *self.real() || s.is_implicit(*self.implicit()) {
                break;
            }
        }
        self.invalidate(0);
    }

    /// `Vehicle::IncrementRealOrderIndex`.
    pub fn increment_real_order_index(&self) {
        if *self.implicit() == *self.real() {
            self.increment_implicit_order_index();
        } else {
            self.skip_to_next_real_order_index();
            self.invalidate(0);
        }
    }

    /// `Vehicle::UpdateRealOrderIndex`: skip implicit orders until the real order index is a real order.
    pub fn update_real_order_index(&self) {
        let s = self.span();
        if *self.real() >= s.num_orders {
            *self.real() = 0;
        }
        if s.num_manual_orders > 0 {
            while s.is_implicit(*self.real()) {
                *self.real() += 1;
                if *self.real() >= s.num_orders {
                    *self.real() = 0;
                }
            }
        } else {
            *self.real() = 0;
        }
    }

    /// `CheckForValidOrders`: whether an aircraft has an order with a real destination.
    fn has_valid_orders(&self) -> bool {
        let s = self.span();
        (0..s.num_orders).filter_map(|i| s.get(i)).any(|o| o.is_goto_order() && (!o.is_type(OT_GOTO_DEPOT) || o.depot_action_type() & ODATF_NEAREST_DEPOT == 0))
    }

    /// The current real order, or `None` when there is none or only implicit orders.
    fn current_real_order(&self) -> Option<Order> {
        let order = self.order(*self.real());
        if order.is_some_and(|o| o.is_type(OT_IMPLICIT)) {
            debug_assert_eq!(self.span().num_manual_orders, 0);
            return None;
        }
        order
    }
}

/// `OrderList::GetNextDecisionNode`: the next order, from `next` on, where the vehicle loads or unloads, is refit
/// or takes a real decision (a conditional order); `INVALID_VEH_ORDER_ID` without one within the hops.
pub fn next_decision_node(orders: &[Order], next: u8, hops: u32) -> u8 {
    let num = orders.len() as u32;
    if hops > num || next as u32 >= num {
        return INVALID_VEH_ORDER_ID;
    }
    let order = &orders[next as usize];
    if order.is_type(OT_CONDITIONAL) {
        const UNCONDITIONALLY: u8 = 5;
        if order.condition_variable() != UNCONDITIONALLY {
            return next;
        }
        // Trivial conditions are evaluated right away, like regular order progression.
        return next_decision_node(orders, order.condition_skip_to_order(), hops + 1);
    }
    if order.is_type(OT_GOTO_DEPOT) {
        const ODATF_HALT: u8 = 1 << 0;
        if order.depot_action_type() & ODATF_HALT != 0 {
            return INVALID_VEH_ORDER_ID;
        }
        if order.is_refit() {
            return next;
        }
    }
    if !order.can_load_or_unload() {
        return next_decision_node(orders, ((next as u32 + 1) % num) as u8, hops + 1);
    }
    next
}

/// `OrderConditionCompare`.
fn condition_compare(occ: u8, variable: i32, value: i32) -> bool {
    match occ {
        0 => variable == value,
        1 => variable != value,
        2 => variable < value,
        3 => variable <= value,
        4 => variable > value,
        5 => variable >= value,
        6 => variable != 0,
        7 => variable == 0,
        _ => unreachable!("invalid order condition comparator {occ}"),
    }
}

/// `ProcessConditionalOrder`: the order to jump to, or `INVALID_VEH_ORDER_ID` to take the next order.
pub fn process_conditional_order(v: &Veh, order: &Order) -> u8 {
    if !order.is_type(OT_CONDITIONAL) {
        return INVALID_VEH_ORDER_ID;
    }
    const UNCONDITIONALLY: u8 = 5;
    let variable = order.condition_variable();
    let skip = if variable == UNCONDITIONALLY {
        true
    } else {
        assert!(variable <= 8, "invalid order condition variable {variable}");
        let value = call!(condition_value(v.0.v, variable));
        condition_compare(order.condition_comparator(), value, order.condition_value() as i32)
    };
    if skip { order.condition_skip_to_order() } else { INVALID_VEH_ORDER_ID }
}

/// `UpdateOrderDest`: update the destination tile from an order; whether the order allows reversing.
pub fn update_order_dest(v: &Veh, order: Order, conditional_depth: i32, pbs_look_ahead: bool) -> bool {
    if conditional_depth > v.num_orders() as i32 {
        v.current_order().free();
        v.set_dest_tile(INVALID_TILE);
        return false;
    }

    match order.kind() {
        OT_GOTO_STATION => {
            let tile = call!(station_location(v.0.v, order.dest));
            v.set_dest_tile(tile);
            return true;
        }
        OT_GOTO_DEPOT => {
            if order.depot_order_type() & ODTF_SERVICE != 0 && !call!(needs_servicing(v.0.v)) {
                assert!(!pbs_look_ahead);
                v.update_timetable(true);
                v.increment_real_order_index();
            } else if v.current_order().depot_action_type() & ODATF_NEAREST_DEPOT != 0 {
                // Delay the next search of a vehicle that cannot find its destination, spread over the vehicles.
                let date_fract = unsafe { *host().date_fract } as u32;
                if v.dest_tile() == INVALID_TILE && date_fract != v.0.index % DAY_TICKS {
                    // break
                } else {
                    let closest = call!(find_closest_depot(v.0.v));
                    if closest.found {
                        // PBS reservations cannot reverse.
                        if pbs_look_ahead && closest.reverse {
                            return false;
                        }
                        v.set_dest_tile(closest.location);
                        v.current_order().dest = closest.destination;
                        // Reverse automatically when there is no depot in front (trains only).
                        if v.0.vtype == VEH_TRAIN && closest.reverse {
                            call!(reverse_train(v.0.v));
                        }
                        if v.0.vtype == VEH_AIRCRAFT {
                            call!(aircraft_nearest_depot(v.0.v, closest.destination));
                        }
                        return true;
                    }
                    // Without a depot PBS cannot be helped either.
                    if pbs_look_ahead {
                        return false;
                    }
                    v.update_timetable(true);
                    v.increment_real_order_index();
                }
            } else {
                if v.0.vtype != VEH_AIRCRAFT {
                    let tile = call!(depot_location(order.dest));
                    v.set_dest_tile(tile);
                } else {
                    call!(aircraft_depot_order(v.0.v));
                }
                return true;
            }
        }
        OT_GOTO_WAYPOINT => {
            let tile = call!(waypoint_location(order.dest));
            v.set_dest_tile(tile);
            return true;
        }
        OT_CONDITIONAL => {
            assert!(!pbs_look_ahead);
            let next_order = process_conditional_order(v, &order);
            if next_order != INVALID_VEH_ORDER_ID {
                // Jump to next_order: the implicit order index becomes exactly that order, the real one might
                // come after it.
                v.update_timetable(false);
                *v.implicit() = next_order;
                *v.real() = next_order;
                v.update_real_order_index();
                let travel = v.order(*v.real()).expect("real order").timetabled_travel();
                // SAFETY: points into the vehicle.
                unsafe { *v.0.current_order_time += travel as i32 };
                // Implicit orders cannot be created: the conditional orders would have to point to them.
                if v.0.vtype == VEH_TRAIN || v.0.vtype == VEH_ROAD {
                    call!(suppress_implicit_orders(v.0.v));
                }
            } else {
                v.update_timetable(true);
                v.increment_real_order_index();
            }
        }
        _ => {
            v.set_dest_tile(INVALID_TILE);
            return false;
        }
    }

    debug_assert!(*v.implicit() < v.num_orders());
    debug_assert!(*v.real() < v.num_orders());

    let Some(order) = v.current_real_order() else {
        v.current_order().free();
        v.set_dest_tile(INVALID_TILE);
        return false;
    };
    *v.current_order() = order;
    update_order_dest(v, order, conditional_depth + 1, pbs_look_ahead)
}

/// `ProcessOrders`: handle the orders of a vehicle and determine where to go next; whether the vehicle may reverse
/// (only just after leaving a station).
pub fn process_orders(v: &Veh) -> bool {
    let current = *v.current_order();
    match current.kind() {
        // A depot order in the order list may interrupt.
        OT_GOTO_DEPOT if current.depot_order_type() & ODTF_PART_OF_ORDERS == 0 => return false,
        OT_LOADING => return false,
        OT_LEAVESTATION if v.0.vtype != VEH_AIRCRAFT => return false,
        _ => {}
    }

    // Only after OT_LEAVESTATION the current order is reset to nothing.
    let may_reverse = current.is_type(OT_NOTHING);

    // A 'via' destination is reached.
    if (current.is_type(OT_GOTO_STATION) && current.non_stop_type() & ONSF_GO_VIA != 0) || current.is_type(OT_GOTO_WAYPOINT) {
        let front_tile = call!(moving_front_tile(v.0.v));
        let map = unsafe { crate::map::map() };
        if map.is_tile_type(front_tile, TileType::Station) && current.dest == map.base(front_tile).m2 {
            stop::delete_unreached_implicit_orders(v);
            // Not stopping at this 'via' station when the next order is a no-non-stop order.
            unsafe { *v.0.last_station_visited = current.dest };
            v.update_timetable(true);
            v.increment_implicit_order_index();
        }
    }

    debug_assert!(*v.implicit() == 0 || *v.implicit() < v.num_orders());
    v.update_real_order_index();

    let order = v.current_real_order();

    // Without an order, do nothing.
    let order = match order {
        Some(o) if v.0.vtype != VEH_AIRCRAFT || v.has_valid_orders() => o,
        _ => {
            if v.0.vtype == VEH_AIRCRAFT {
                // Aircraft do something vastly different here.
                call!(missing_aircraft_orders(v.0.v));
                return false;
            }
            v.current_order().free();
            v.set_dest_tile(INVALID_TILE);
            return false;
        }
    };

    // Keep an unchanged order.
    if order.equals(v.current_order())
        && (v.0.vtype == VEH_AIRCRAFT || v.dest_tile() != INVALID_TILE)
        && (v.0.vtype != VEH_SHIP || !order.is_type(OT_GOTO_STATION) || !call!(ship_station_empty(order.dest)))
    {
        return false;
    }

    // Otherwise set it, and determine the destination tile.
    *v.current_order() = order;
    v.invalidate(VIWD_MODIFY_ORDERS);
    match v.0.vtype {
        VEH_ROAD | VEH_TRAIN => {}
        VEH_AIRCRAFT | VEH_SHIP => call!(vehicle_lists_dirty(v.0.vtype)),
        t => unreachable!("vehicle type {t} has no orders"),
    }

    update_order_dest(v, order, 0, false) && may_reverse
}

// After `call!`, which they use.
pub mod stop;
pub mod timetable;

/// The pointers passed by C++ point to a live vehicle (`RttdOrderVehicle`, built by `Vehicle::RttdOrderView`) and
/// to valid orders.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// Install the C++ callbacks of the order processing.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_order_init(h: OrderHost) {
        unsafe { *(&raw mut HOST) = Some(h) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_process(v: *const OrderVehicle) -> bool {
        process_orders(&Veh(unsafe { &*v }))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_update_dest(v: *const OrderVehicle, order: *const Order, conditional_depth: i32, pbs_look_ahead: bool) -> bool {
        update_order_dest(&Veh(unsafe { &*v }), unsafe { *order }, conditional_depth, pbs_look_ahead)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_process_conditional(v: *const OrderVehicle, order: *const Order) -> u8 {
        process_conditional_order(&Veh(unsafe { &*v }), unsafe { &*order })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_increment_implicit(v: *const OrderVehicle) {
        Veh(unsafe { &*v }).increment_implicit_order_index()
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_increment_real(v: *const OrderVehicle) {
        Veh(unsafe { &*v }).increment_real_order_index()
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_update_real(v: *const OrderVehicle) {
        Veh(unsafe { &*v }).update_real_order_index()
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_update_timetable(v: *const OrderVehicle, travelling: bool) {
        timetable::update_vehicle_timetable(&Veh(unsafe { &*v }), travelling)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_delete_unreached_implicit(v: *const OrderVehicle) {
        stop::delete_unreached_implicit_orders(&Veh(unsafe { &*v }))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_begin_loading(v: *const OrderVehicle) {
        stop::begin_loading(&Veh(unsafe { &*v }))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_leave_station(v: *const OrderVehicle) {
        stop::leave_station(&Veh(unsafe { &*v }))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_handle_loading(v: *const OrderVehicle, mode: bool) {
        stop::handle_loading(&Veh(unsafe { &*v }), mode)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_next_decision_node(orders: *const Order, num_orders: u8, next: u8, hops: u32) -> u8 {
        let orders = if orders.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(orders, num_orders as usize) } };
        next_decision_node(orders, next, hops)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_equals(a: *const Order, b: *const Order) -> bool {
        unsafe { (*a).equals(&*b) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_should_stop_at_station(o: *const Order, last_station_visited: u16, station: u16) -> bool {
        unsafe { (*o).should_stop_at_station(last_station_visited, station) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_can_load_or_unload(o: *const Order) -> bool {
        unsafe { (*o).can_load_or_unload() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_order_can_leave_with_cargo(o: *const Order, has_cargo: bool) -> bool {
        unsafe { (*o).can_leave_with_cargo(has_cargo) }
    }
}
