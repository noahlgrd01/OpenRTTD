/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the main loop of trains in `src/train_cmd.cpp`: `TrainLocoHandler` (crashes, breakdowns, reversing,
//! orders, loading, depots, stuck trains waiting for a path, speed and the movement steps of a tick) and the
//! decisions of `Train::Tick`. The steps themselves (orders, loading, path reservation, the train controller,
//! collisions, signals, news and redraws) are C++ callbacks.

use std::ffi::c_void;

/// `VehState` bits.
const VS_STOPPED: u8 = 1 << 1;
const VS_CRASHED: u8 = 1 << 7;
/// `VehicleRailFlag` bits.
const VRF_REVERSING: u16 = 1 << 0;
const VRF_STUCK: u16 = 1 << 8;
const VRF_LEAVING_STATION: u16 = 1 << 9;
/// `TFP_NONE`.
const TFP_NONE: u8 = 0;
/// `Ticks::DAY_TICKS`.
const DAY_TICKS: i32 = 74;
/// `OrderType`.
const OT_NOTHING: u8 = 0;
const OT_LOADING: u8 = 3;
const OT_LEAVESTATION: u8 = 4;
const OT_CONDITIONAL: u8 = 7;

/// The state of the front engine of a train, pointing into the C++ `Train`.
#[repr(C)]
pub struct LocoView {
    pub v: *mut c_void,
    pub vehstatus: *mut u8,
    pub flags: *mut u16,
    pub force_proceed: *mut u8,
    pub cur_speed: *mut u16,
    pub subspeed: *mut u8,
    pub wait_counter: *mut u16,
    pub progress: *mut u8,
}

/// The settings and the C++ steps of `TrainLocoHandler`.
#[repr(C)]
pub struct LocoHost {
    /// `_settings_game.pf.wait_for_pbs_path`, `reverse_at_signals` and `path_backoff_interval`.
    pub wait_for_pbs_path: u8,
    pub reverse_at_signals: bool,
    pub path_backoff_interval: u8,
    /// The type of the current order.
    pub order_type: unsafe extern "C" fn(v: *mut c_void) -> u8,
    /// `HandleCrashedTrain`: false when the train was deleted.
    pub handle_crashed: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// Redraw the start/stop button of the vehicle view.
    pub dirty_button: unsafe extern "C" fn(v: *mut c_void),
    /// `Vehicle::HandleBreakdown`.
    pub handle_breakdown: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// `ReverseTrainDirection`.
    pub reverse: unsafe extern "C" fn(v: *mut c_void),
    /// `ProcessOrders`.
    pub process_orders: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// `CheckReverseTrain`.
    pub check_reverse: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// The path reservation when leaving a station (signals of the segment ahead, `TryPathReserve`).
    pub leaving_station: unsafe extern "C" fn(v: *mut c_void),
    /// `Vehicle::HandleLoading(mode)`.
    pub handle_loading: unsafe extern "C" fn(v: *mut c_void, mode: bool),
    /// `CheckTrainStayInDepot`.
    pub stay_in_depot: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// `Vehicle::ShowVisualEffect`.
    pub visual_effect: unsafe extern "C" fn(v: *mut c_void),
    /// `CheckNextTrainTile`.
    pub check_next_tile: unsafe extern "C" fn(v: *mut c_void),
    /// `TryPathReserve(v)`.
    pub try_path_reserve: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// The news about a stuck train.
    pub stuck_news: unsafe extern "C" fn(v: *mut c_void),
    /// `Order::Free` of the current order.
    pub free_order: unsafe extern "C" fn(v: *mut c_void),
    /// `Train::UpdateSpeed`.
    pub update_speed: unsafe extern "C" fn(v: *mut c_void) -> i32,
    /// `InvalidateWindowData` of the vehicle view.
    pub invalidate_view: unsafe extern "C" fn(v: *mut c_void),
    /// `GetAdvanceDistance` of the moving front.
    pub advance_distance: unsafe extern "C" fn(v: *mut c_void) -> i32,
    /// `SetLastSpeed`.
    pub set_last_speed: unsafe extern "C" fn(v: *mut c_void),
    /// `TrainCheckIfLineEnds` of the moving front: false when the train reversed.
    pub check_line_ends: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// `TrainController` on the moving front, then `CheckTrainCollision`: true when the train crashed.
    pub controller_step: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// `ProcessOrders` when passing a 'via' waypoint or station of the current order at full speed.
    pub via_orders: unsafe extern "C" fn(v: *mut c_void),
    /// `UpdateViewport` of the visible parts.
    pub update_viewports: unsafe extern "C" fn(v: *mut c_void),
}

impl LocoView {
    #[allow(clippy::mut_from_ref)]
    fn f<T>(&self, p: *mut T) -> &mut T {
        // SAFETY: fields of the live train.
        unsafe { &mut *p }
    }

    fn flags(&self) -> u16 {
        *self.f(self.flags)
    }

    fn reset_flag(&self, flag: u16) {
        *self.f(self.flags) &= !flag;
    }
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// `TrainLocoHandler`: false when the train was deleted.
pub fn loco_handler(t: &LocoView, h: &LocoHost, mode: bool) -> bool {
    let v = t.v;

    // Train has crashed?
    if *t.f(t.vehstatus) & VS_CRASHED != 0 {
        return mode || cb!(h.handle_crashed(v));
    }

    if *t.f(t.force_proceed) != TFP_NONE {
        t.reset_flag(VRF_STUCK);
        cb!(h.dirty_button(v));
    }

    // Train is broken down?
    if cb!(h.handle_breakdown(v)) {
        return true;
    }

    if t.flags() & VRF_REVERSING != 0 && *t.f(t.cur_speed) == 0 {
        cb!(h.reverse(v));
    }

    // Exit if train is stopped.
    if *t.f(t.vehstatus) & VS_STOPPED != 0 && *t.f(t.cur_speed) == 0 {
        return true;
    }

    let order = cb!(h.order_type(v));
    let valid_order = order != OT_NOTHING && order != OT_CONDITIONAL;
    if cb!(h.process_orders(v)) && cb!(h.check_reverse(v)) {
        *t.f(t.wait_counter) = 0;
        *t.f(t.cur_speed) = 0;
        *t.f(t.subspeed) = 0;
        t.reset_flag(VRF_LEAVING_STATION);
        cb!(h.reverse(v));
        return true;
    } else if t.flags() & VRF_LEAVING_STATION != 0 {
        // Try to reserve a path when leaving the station, e.g. when an overlength train got turned around.
        cb!(h.leaving_station(v));
        t.reset_flag(VRF_LEAVING_STATION);
    }

    cb!(h.handle_loading(v, mode));

    if cb!(h.order_type(v)) == OT_LOADING {
        return true;
    }

    if cb!(h.stay_in_depot(v)) {
        return true;
    }

    if !mode {
        cb!(h.visual_effect(v));
    }

    // We had no order but have an order now, do look ahead.
    if !valid_order && cb!(h.order_type(v)) != OT_NOTHING {
        cb!(h.check_next_tile(v));
    }

    // Handle stuck trains.
    if !mode && t.flags() & VRF_STUCK != 0 {
        let wait = t.f(t.wait_counter);
        *wait = wait.wrapping_add(1);
        let pbs_wait = h.wait_for_pbs_path as i32 * DAY_TICKS;

        // Should we try reversing this tick if still stuck?
        let turn_around = *t.f(t.wait_counter) as i32 % pbs_wait == 0 && h.reverse_at_signals;

        if !turn_around && *t.f(t.wait_counter) as i32 % h.path_backoff_interval as i32 != 0 && *t.f(t.force_proceed) == TFP_NONE {
            return true;
        }
        if !cb!(h.try_path_reserve(v)) {
            // Still stuck.
            if turn_around {
                cb!(h.reverse(v));
            }
            if t.flags() & VRF_STUCK != 0 && *t.f(t.wait_counter) as i32 > 2 * pbs_wait {
                // Show message to player.
                cb!(h.stuck_news(v));
                *t.f(t.wait_counter) = 0;
            }
            // Exit if force proceed not pressed, else reset stuck flag anyway.
            if *t.f(t.force_proceed) == TFP_NONE {
                return true;
            }
            t.reset_flag(VRF_STUCK);
            *t.f(t.wait_counter) = 0;
            cb!(h.dirty_button(v));
        }
    }

    if cb!(h.order_type(v)) == OT_LEAVESTATION {
        cb!(h.free_order(v));
        cb!(h.dirty_button(v));
        return true;
    }

    let mut j = cb!(h.update_speed(v));

    // Invalidate the widget when stopping from 'Stopping 0 km/h' to 'Stopped'.
    if *t.f(t.cur_speed) == 0 && *t.f(t.vehstatus) & VS_STOPPED != 0 {
        // If we manually stopped, we're not force-proceeding anymore.
        *t.f(t.force_proceed) = TFP_NONE;
        cb!(h.invalidate_view(v));
    }

    let mut adv_spd = cb!(h.advance_distance(v));
    if j < adv_spd {
        // If the vehicle has speed 0, update the last_speed field.
        if *t.f(t.cur_speed) == 0 {
            cb!(h.set_last_speed(v));
        }
    } else if !cb!(h.check_line_ends(v)) {
        // Train reversed, discard any further motion, to prevent uncommanded movement in the reverse direction.
        j = 0;
    } else {
        // Loop until the train has finished moving.
        loop {
            j -= adv_spd;
            // Don't continue to move if the train crashed.
            if cb!(h.controller_step(v)) {
                break;
            }
            // Determine distance to next map position.
            adv_spd = cb!(h.advance_distance(v));
            // No more moving this tick.
            if j < adv_spd || *t.f(t.cur_speed) == 0 {
                break;
            }
            // Do not skip waypoints (incl. 'via' stations) when passing through at full speed.
            cb!(h.via_orders(v));
        }
        cb!(h.set_last_speed(v));
    }

    cb!(h.update_viewports(v));

    // Save unused speed for next time, if the train controller didn't set the progress.
    let progress = t.f(t.progress);
    if *progress == 0 {
        *progress = j as u8;
    }
    true
}

/// The C ABI of the main loop of trains.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_train_loco_handler(t: *const LocoView, h: *const LocoHost, mode: bool) -> bool {
        unsafe { loco_handler(&*t, &*h, mode) }
    }
}
