/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the airport state handlers of aircraft in `src/aircraft_cmd.cpp`: `AircraftEventHandler_*` (hangar,
//! terminals and helipads, take off, flying, landing), `AirportMove`, `AirportGoToNextPosition`,
//! `AirportHasBlock`, `AirportFindFree*` and the decisions of `AircraftEventHandler`. The movement through the
//! airport uses the state machines of [`super::fta`]; orders, hangars, loading, sounds, servicing, the aircraft
//! controller and the range check are C++ callbacks.

use super::fta::{Fta, MoveResult};
use std::ffi::c_void;

/// Airport states (`AirportMovementStates`).
const HANGAR: u8 = 1;
const TAKEOFF: u8 = 10;
const STARTTAKEOFF: u8 = 11;
const ENDTAKEOFF: u8 = 12;
const HELITAKEOFF: u8 = 13;
const FLYING: u8 = 14;
const LANDING: u8 = 15;
const ENDLANDING: u8 = 16;
const HELILANDING: u8 = 17;
const HELIENDLANDING: u8 = 18;
/// `AircraftSubType::AIR_HELICOPTER`.
const AIR_HELICOPTER: u8 = 0;
/// `VehicleAirFlag` bits.
const VAF_DEST_TOO_FAR: u8 = 1 << 0;
const VAF_HELICOPTER_DIRECT_DESCENT: u8 = 1 << 3;
/// `OrderType`.
const OT_NOTHING: u8 = 0;
const OT_GOTO_STATION: u8 = 1;
const OT_GOTO_DEPOT: u8 = 2;
const OT_LOADING: u8 = 3;
const OT_LEAVESTATION: u8 = 4;
const OT_CONDITIONAL: u8 = 7;

/// An aircraft, pointing into the C++ `Aircraft`.
#[repr(C)]
pub struct AircraftView {
    pub v: *mut c_void,
    pub subtype: u8,
    pub state: *mut u8,
    pub pos: *mut u8,
    pub previous_pos: *mut u8,
    pub cur_speed: *mut u16,
    pub subspeed: *mut u8,
    /// `VehicleAirFlags`.
    pub flags: *mut u8,
    pub targetairport: *mut u16,
}

/// The C++ parts of the airport state handlers.
#[repr(C)]
pub struct AircraftStateHost {
    /// The state machine of the airport of a station, its blocks and whether it has a hangar.
    pub fta: unsafe extern "C" fn(station: u16) -> *const Fta,
    pub blocks: unsafe extern "C" fn(station: u16) -> *mut u64,
    pub has_hangar: unsafe extern "C" fn(station: u16) -> bool,
    /// The type and destination of the current order.
    pub order_type: unsafe extern "C" fn(v: *mut c_void) -> u8,
    pub order_destination: unsafe extern "C" fn(v: *mut c_void) -> u16,
    /// `Order::Free` of the current order.
    pub free_order: unsafe extern "C" fn(v: *mut c_void),
    /// The aircraft is stopped (`VehState::Stopped`) and crashed (`VehState::Crashed`).
    pub stopped: unsafe extern "C" fn(v: *mut c_void) -> bool,
    pub crashed: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// `IsWaitingForUnbunching`.
    pub waiting_for_unbunching: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// `AircraftEntersTerminal`, `VehicleEnterDepot`.
    pub enters_terminal: unsafe extern "C" fn(v: *mut c_void),
    pub enter_depot: unsafe extern "C" fn(v: *mut c_void),
    /// The service of a helicopter landing on a helipad (with `serviceathelipad`).
    pub helipad_service: unsafe extern "C" fn(v: *mut c_void),
    /// `AircraftLeaveHangar` towards the exit of the hangar.
    pub leave_hangar: unsafe extern "C" fn(v: *mut c_void),
    /// `PlayAircraftSound`, `UpdateDeltaXY`, `AircraftNextAirportPos_and_Order`.
    pub play_sound: unsafe extern "C" fn(v: *mut c_void),
    pub update_delta_xy: unsafe extern "C" fn(v: *mut c_void),
    pub next_airport_pos: unsafe extern "C" fn(v: *mut c_void),
    /// Send the aircraft to a hangar when it needs automatic servicing.
    pub automatic_servicing: unsafe extern "C" fn(v: *mut c_void),
    /// The aircraft may land at its target airport (station use, owner, not closed).
    pub may_land: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// `AircraftLandAirplane`.
    pub land_airplane: unsafe extern "C" fn(v: *mut c_void),
    /// `UpdateAircraftCache`.
    pub update_cache: unsafe extern "C" fn(v: *mut c_void),
    /// `AircraftController`: false when the aircraft is not at its position yet.
    pub controller: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// `HandleCrashedAircraft`: false when the aircraft was deleted.
    pub handle_crashed: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// `HandleBreakdown`, `HandleAircraftSmoke`, `ProcessOrders`, `HandleLoading`.
    pub handle_breakdown: unsafe extern "C" fn(v: *mut c_void),
    pub smoke: unsafe extern "C" fn(v: *mut c_void, mode: bool),
    pub process_orders: unsafe extern "C" fn(v: *mut c_void),
    pub handle_loading: unsafe extern "C" fn(v: *mut c_void, mode: bool),
    /// `AircraftHandleDestTooFar(v, false)`, and the range check against the next destination.
    pub clear_dest_too_far: unsafe extern "C" fn(v: *mut c_void),
    pub check_range: unsafe extern "C" fn(v: *mut c_void),
    /// `_settings_game.order.serviceathelipad`.
    pub service_at_helipad: bool,
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

impl AircraftView {
    #[allow(clippy::mut_from_ref)]
    fn f<T>(&self, p: *mut T) -> &mut T {
        // SAFETY: fields of the live aircraft.
        unsafe { &mut *p }
    }

    fn target(&self) -> u16 {
        *self.f(self.targetairport)
    }

    #[allow(clippy::mut_from_ref)]
    fn blocks(&self, h: &AircraftStateHost) -> &mut u64 {
        // SAFETY: the blocks of the live target airport.
        unsafe { &mut *(h.blocks)(self.target()) }
    }

    fn stop(&self) {
        *self.f(self.cur_speed) = 0;
        *self.f(self.subspeed) = 0;
    }

    /// `AirportHasBlock`: the block of the next position is busy; the aircraft stops.
    fn airport_has_block(&self, h: &AircraftStateHost, apc: &Fta) -> bool {
        if apc.has_block_at(*self.f(self.pos), *self.blocks(h)) {
            self.stop();
            return true;
        }
        false
    }

    /// `AirportFindFree`: a free terminal or helipad, which the aircraft heads for.
    fn find_free(&self, h: &AircraftStateHost, apc: &Fta, helipad: bool) -> bool {
        let mut state = *self.f(self.state);
        let mut blocks = *self.blocks(h);
        let pos = *self.f(self.pos);
        let found = if helipad { apc.find_free_helipad(pos, &mut state, &mut blocks) } else { apc.find_free_terminal(pos, &mut state, &mut blocks) };
        if !found {
            return false;
        }
        *self.f(self.state) = state;
        *self.blocks(h) = blocks;
        true
    }

    fn enter_hangar(&self, h: &AircraftStateHost, apc: &Fta) {
        cb!(h.enter_depot(self.v));
        *self.f(self.state) = apc.heading(*self.f(self.pos));
    }

    fn in_hangar(&self, h: &AircraftStateHost, apc: &Fta) {
        let v = self.v;
        // If we just arrived, execute EnterHangar first.
        if *self.f(self.previous_pos) != *self.f(self.pos) {
            self.enter_hangar(h, apc);
            return;
        }
        let order = cb!(h.order_type(v));
        // If we were sent to the depot, stay there.
        if order == OT_GOTO_DEPOT && cb!(h.stopped(v)) {
            cb!(h.free_order(v));
            return;
        }
        // Check if we should wait here for unbunching.
        if cb!(h.waiting_for_unbunching(v)) {
            return;
        }
        if order != OT_GOTO_STATION && order != OT_GOTO_DEPOT {
            return;
        }
        // Leaving a hangar, but have to go to the exact same one: re-enter.
        let dest = cb!(h.order_destination(v));
        if order == OT_GOTO_DEPOT && dest == self.target() {
            cb!(h.enter_depot(v));
            return;
        }
        // If the block of the next position is busy, stay put.
        if self.airport_has_block(h, apc) {
            return;
        }
        if dest == self.target() {
            // Already at the target airport: find a terminal (helicopters a helipad).
            if !self.find_free(h, apc, self.subtype == AIR_HELICOPTER) {
                return;
            }
        } else {
            // Prepare for launch: airplanes take off, helicopters take off as helicopters.
            *self.f(self.state) = if self.subtype == AIR_HELICOPTER { HELITAKEOFF } else { TAKEOFF };
        }
        cb!(h.leave_hangar(v));
        self.airport_move(h, apc);
    }

    fn at_terminal(&self, h: &AircraftStateHost, apc: &Fta) {
        let v = self.v;
        // If we just arrived, execute EnterTerminal first.
        if *self.f(self.previous_pos) != *self.f(self.pos) {
            cb!(h.enters_terminal(v));
            *self.f(self.state) = apc.heading(*self.f(self.pos));
            // On an airport with helipads, a helicopter always lands there, so it is serviced there.
            if h.service_at_helipad && self.subtype == AIR_HELICOPTER && apc.num_helipads() > 0 {
                cb!(h.helipad_service(v));
            }
            return;
        }

        if cb!(h.order_type(v)) == OT_NOTHING {
            return;
        }
        // If the block of the next position is busy, stay put.
        if self.airport_has_block(h, apc) {
            return;
        }

        // The airport road is free: go to another airport, or to the hangar.
        let go_to_hangar = match cb!(h.order_type(v)) {
            // Ready to fly to another airport.
            OT_GOTO_STATION => false,
            // Visit the hangar for servicing, sale, etc.
            OT_GOTO_DEPOT => cb!(h.order_destination(v)) == self.target(),
            // With a conditional order just wait a tick.
            OT_CONDITIONAL => return,
            // Orders have been deleted: go to the depot.
            _ => {
                cb!(h.free_order(v));
                true
            }
        };

        *self.f(self.state) = if go_to_hangar && cb!(h.has_hangar(self.target())) {
            HANGAR
        } else if self.subtype == AIR_HELICOPTER {
            HELITAKEOFF
        } else {
            TAKEOFF
        };
        self.airport_move(h, apc);
    }

    fn flying(&self, h: &AircraftStateHost, apc: &Fta) {
        // Runway busy, not allowed to use this airport or closed: circle.
        if cb!(h.may_land(self.v)) {
            let landing = if self.subtype == AIR_HELICOPTER { HELILANDING } else { LANDING };
            let mut blocks = *self.blocks(h);
            if apc.choose_landing(self.f(self.pos), landing, &mut blocks) {
                // The position is the runway taken, and its block is occupied.
                *self.blocks(h) = blocks;
                *self.f(self.state) = landing;
                if landing == HELILANDING {
                    *self.f(self.flags) |= VAF_HELICOPTER_DIRECT_DESCENT;
                }
                return;
            }
        }
        *self.f(self.state) = FLYING;
        let pos = self.f(self.pos);
        *pos = apc.next_position(*pos);
    }

    /// The handler of the state of the aircraft (`_aircraft_state_handlers`).
    fn state_handler(&self, h: &AircraftStateHost, apc: &Fta) {
        let v = self.v;
        let state = self.f(self.state);
        match *state {
            HANGAR => self.in_hangar(h, apc),
            2..=9 | 19..=21 => self.at_terminal(h, apc),
            TAKEOFF => {
                cb!(h.play_sound(v));
                *state = STARTTAKEOFF;
            }
            STARTTAKEOFF => {
                *state = ENDTAKEOFF;
                cb!(h.update_delta_xy(v));
            }
            ENDTAKEOFF => {
                *state = FLYING;
                // Get the next position to go to, differs per airport.
                cb!(h.next_airport_pos(v));
            }
            HELITAKEOFF => {
                *state = FLYING;
                cb!(h.update_delta_xy(v));
                cb!(h.next_airport_pos(v));
                // Send the helicopter to a hangar if needed for replacement.
                cb!(h.automatic_servicing(v));
            }
            FLYING => self.flying(h, apc),
            LANDING => {
                *state = ENDLANDING;
                // Maybe crash the airplane.
                cb!(h.land_airplane(v));
                // Send the aircraft to a hangar if it needs to be replaced or renewed.
                cb!(h.automatic_servicing(v));
            }
            ENDLANDING => {
                // Next block busy: wait.
                if self.airport_has_block(h, apc) {
                    return;
                }
                // Going to a terminal: choose one.
                if cb!(h.order_type(v)) == OT_GOTO_STATION && self.find_free(h, apc, false) {
                    return;
                }
                *self.f(self.state) = HANGAR;
            }
            HELILANDING => {
                *state = HELIENDLANDING;
                cb!(h.update_delta_xy(v));
            }
            HELIENDLANDING => {
                // Next block busy: wait.
                if self.airport_has_block(h, apc) {
                    return;
                }
                // Going to a helipad: choose one; without helipads, a terminal.
                if cb!(h.order_type(v)) == OT_GOTO_STATION && self.find_free(h, apc, true) {
                    return;
                }
                *self.f(self.state) = if cb!(h.has_hangar(self.target())) { HANGAR } else { HELITAKEOFF };
            }
            s => unreachable!("invalid aircraft state {s}"),
        }
    }

    /// `AirportMove`: move to the next position; true when a state handler ran.
    fn airport_move(&self, h: &AircraftStateHost, apc: &Fta) -> bool {
        let prev_pos = *self.f(self.pos);
        let mut blocks = *self.blocks(h);
        let res = apc.move_aircraft(self.f(self.pos), self.f(self.previous_pos), *self.f(self.state), &mut blocks);
        *self.blocks(h) = blocks;
        match res {
            MoveResult::AtHeading => {
                // Arrived in an important state (terminal, hangar, ...).
                let prev_state = *self.f(self.state);
                self.state_handler(h, apc);
                if *self.f(self.state) != FLYING {
                    *self.f(self.previous_pos) = prev_pos;
                }
                if *self.f(self.state) != prev_state || *self.f(self.pos) != prev_pos {
                    cb!(h.update_cache(self.v));
                }
                true
            }
            MoveResult::Moved => {
                cb!(h.update_cache(self.v));
                false
            }
            MoveResult::Blocked => {
                // The next block is busy, wait until it is free.
                self.stop();
                false
            }
            MoveResult::Stuck => panic!("aircraft cannot move further on its airport (pos {prev_pos}, state {})", *self.f(self.state)),
        }
    }

    /// `AirportGoToNextPosition`.
    fn go_to_next_position(&self, h: &AircraftStateHost) {
        // If the aircraft is not in position, wait until it is.
        if !cb!(h.controller(self.v)) {
            return;
        }
        // SAFETY: the state machine of the live target airport.
        let apc = unsafe { &*(h.fta)(self.target()) };
        // The previous block was left and the new one entered: free the previous block.
        let mut blocks = *self.blocks(h);
        apc.clear_block(*self.f(self.previous_pos), *self.f(self.pos), &mut blocks);
        *self.blocks(h) = blocks;
        self.airport_move(h, apc);
    }

    /// `AircraftEventHandler`: false when the aircraft was deleted.
    pub fn event_handler(&self, h: &AircraftStateHost, mode: bool) -> bool {
        let v = self.v;
        if cb!(h.crashed(v)) {
            return cb!(h.handle_crashed(v));
        }
        if cb!(h.stopped(v)) {
            return true;
        }

        cb!(h.handle_breakdown(v));
        cb!(h.smoke(v, mode));
        cb!(h.process_orders(v));
        cb!(h.handle_loading(v, mode));

        let order = cb!(h.order_type(v));
        if order == OT_LOADING || order == OT_LEAVESTATION {
            return true;
        }

        if (ENDTAKEOFF..=HELIENDLANDING).contains(self.f(self.state)) {
            // If we are flying, unconditionally clear the 'dest too far' state.
            cb!(h.clear_dest_too_far(v));
        } else {
            // Check the distance to the next destination.
            cb!(h.check_range(v));
        }

        if *self.f(self.flags) & VAF_DEST_TOO_FAR == 0 {
            self.go_to_next_position(h);
        }
        true
    }
}

/// The C ABI of the airport state handlers.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_aircraft_event_handler(v: *const AircraftView, h: *const AircraftStateHost, mode: bool) -> bool {
        unsafe { (*v).event_handler(&*h, mode) }
    }
}
