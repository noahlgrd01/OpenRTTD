/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `UpdateVehicleTimetable` (`src/timetable_cmd.cpp`): measuring travel and waiting times, autofilling
//! the timetable and the lateness of a vehicle.

use super::{OT_CONDITIONAL, OT_IMPLICIT, Veh, host};

/// `VehicleFlag` bits.
const VF_TIMETABLE_STARTED: u16 = 1 << 3;
const VF_AUTOFILL_TIMETABLE: u16 = 1 << 4;
const VF_AUTOFILL_PRES_WAIT_TIME: u16 = 1 << 5;
/// `ModifyTimetableFlags`.
const MTF_WAIT_TIME: u8 = 0;
const MTF_TRAVEL_TIME: u8 = 1;
/// `Ticks::TICKS_PER_SECOND` (1000 / `MILLISECONDS_PER_TICK`).
const TICKS_PER_SECOND: i32 = 1000 / 27;
/// `Ticks::INVALID_TICKS`.
const INVALID_TICKS: i32 = -1;

/// `UpdateVehicleTimetable`: update the timetable of a vehicle that just travelled or waited at a station.
pub fn update_vehicle_timetable(v: &Veh, travelling: bool) {
    let ov = v.0;
    // SAFETY: the view points into a live vehicle.
    let (order_time, lateness, start, flags) =
        unsafe { (&mut *ov.current_order_time, &mut *ov.lateness_counter, &mut *ov.timetable_start, &mut *ov.vehicle_flags) };
    let time_taken = *order_time;
    *order_time = 0;

    // No timetabling of implicit orders.
    if v.current_order().is_type(OT_IMPLICIT) {
        return;
    }
    let real = *v.real();
    if real >= v.num_orders() {
        return;
    }
    let real_order = v.order(real).expect("real order");

    let first_manual_order = (0..v.num_orders()).take_while(|&i| v.order(i).is_some_and(|o| o.is_type(OT_IMPLICIT))).count() as u8;

    let mut just_started = false;

    // Arriving at the first destination of the timetable.
    if real == first_manual_order && travelling {
        // An unset or automatically set start date becomes now, otherwise the lateness is when the vehicle
        // should have arrived.
        just_started = *flags & VF_TIMETABLE_STARTED == 0;
        if *start != 0 {
            // SAFETY: points to the C++ tick counter.
            *lateness = unsafe { *host().tick_counter }.wrapping_sub(*start) as i32;
            *start = 0;
        }
        *flags |= VF_TIMETABLE_STARTED;
        call!(timetable_dirty(ov.v));
    }

    if *flags & VF_TIMETABLE_STARTED == 0 {
        return;
    }

    let autofilling = *flags & VF_AUTOFILL_TIMETABLE != 0;
    let remeasure_wait_time = !real_order.is_wait_timetabled() || (autofilling && *flags & VF_AUTOFILL_PRES_WAIT_TIME == 0);

    if travelling && remeasure_wait_time {
        // Remeasure the loading time: no restrictions for the loading to finish.
        v.current_order().wait_time = 0;
    }

    if just_started {
        return;
    }

    // Before modifying waiting times, check whether bigger ones are to be preserved.
    if !real_order.is_type(OT_CONDITIONAL) && (travelling || time_taken > real_order.wait_time as i32 || remeasure_wait_time) {
        // Rounded up to seconds, and at least one tick between the processing of different orders.
        let time_to_set = (time_taken.max(1) as u32).div_ceil(TICKS_PER_SECOND as u32) * TICKS_PER_SECOND as u32;
        if travelling && (autofilling || !real_order.is_travel_timetabled()) {
            call!(change_timetable(ov.v, real, time_to_set as u16, MTF_TRAVEL_TIME, autofilling));
        } else if !travelling && (autofilling || !real_order.is_wait_timetabled()) {
            call!(change_timetable(ov.v, real, time_to_set as u16, MTF_WAIT_TIME, autofilling));
        }
    }

    if real == first_manual_order && travelling {
        // Not just started, so a round is completed: autofill is turned off again.
        *flags &= !(VF_AUTOFILL_TIMETABLE | VF_AUTOFILL_PRES_WAIT_TIME);
    }

    if autofilling {
        return;
    }

    // The order may have been changed by `ChangeTimetable`.
    let real_order = v.order(real).expect("real order");
    let timetabled = if travelling { real_order.timetabled_travel() } else { real_order.timetabled_wait() } as i32;

    // Vehicles arriving early wait at stations even if not timetabled to wait there; update the lateness then.
    if timetabled == 0 && (travelling || *lateness >= 0) {
        return;
    }

    *lateness -= timetabled - time_taken;

    // Reduce a lateness longer than a full (completely filled) timetable cycle.
    if *lateness > timetabled {
        let cycle = call!(timetable_total_duration(ov.v));
        if cycle != INVALID_TICKS && *lateness > cycle {
            *lateness %= cycle;
        }
    }

    call!(shared_timetable_dirty(ov.v));
}
