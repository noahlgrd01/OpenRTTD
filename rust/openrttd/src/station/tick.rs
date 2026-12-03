/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the periodic station handling of `src/station_cmd.cpp`: the per tick loop body of `OnTick_Station`,
//! `StationHandleSmallTick`, `UpdateStationRating`, `TruncateCargo`, `StationHandleBigTick`,
//! `UpdateStationAcceptance` and `GetAcceptanceMask`. Deleting stations, the acceptance of the tiles around a
//! station, the watched cargo callbacks of houses, the removal of stale links, the animations, the NewGRF rating
//! callback, news and redraws are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::rating::{RatingInput, update_rating};
use crate::core::random::Randomizer;
use crate::objects::cargolist::StationCargoList;
use std::collections::BTreeMap;
use std::ffi::c_void;

/// `NUM_CARGO`.
pub const NUM_CARGO: usize = 64;
/// `INITIAL_STATION_RATING`.
const INITIAL_STATION_RATING: u8 = 175;
/// `MAX_STATION_RATING`.
const MAX_STATION_RATING: u8 = 255;
/// `Ticks::DAY_TICKS`.
const DAY_TICKS: u64 = 74;
/// `Ticks::STATION_RATING_TICKS`.
const STATION_RATING_TICKS: u8 = 185;
/// `Ticks::STATION_ACCEPTANCE_TICKS`.
const STATION_ACCEPTANCE_TICKS: u64 = 250;
/// `Ticks::STATION_LINKGRAPH_TICKS`.
const STATION_LINKGRAPH_TICKS: u64 = 504;

/// `GoodsEntry::State` bits.
pub const GES_ACCEPTANCE: u8 = 1 << 0;
pub const GES_RATING: u8 = 1 << 1;
pub const GES_ACCEPTED_BIGTICK: u8 = 1 << 5;

/// `StationFacility` bits.
pub const FACIL_IN_USE: u8 = 0x1F;
pub const FACIL_WAYPOINT: u8 = 1 << 7;

/// `StationFacility` bits that can accept passengers, other cargo.
const FACIL_ACCEPT_PASSENGERS: u8 = 1 << 0 | 1 << 2 | 1 << 3 | 1 << 4;
const FACIL_ACCEPT_OTHER: u8 = 1 << 0 | 1 << 1 | 1 << 3 | 1 << 4;
/// Big ticks without use before a station is deleted.
const DELETE_BIG_TICKS: u8 = 8;
/// `LinkGraphID::Invalid()`.
const INVALID_LINK_GRAPH: u16 = 0xFFFF;

/// `VehicleType::Ship`.
const VEH_SHIP: u8 = 2;

static mut HOST: Option<TickHost> = None;

fn host() -> &'static TickHost {
    // SAFETY: written once at start-up, before the game runs.
    unsafe { (*(&raw const HOST)).as_ref().expect("station tick host not initialised") }
}

macro_rules! call {
    ($f:ident($($a:expr),*)) => {
        unsafe { (host().$f)($($a),*) }
    };
}

/// The C++ `GoodsEntry`, with the same layout (checked in C++). `data` and `stats` are the `std::unique_ptr` of the
/// optional cargo data and history.
#[repr(C)]
pub struct Goods {
    pub max_waiting_cargo: u32,
    pub node: u16,
    pub link_graph: u16,
    pub status: u8,
    pub time_since_pickup: u8,
    pub rating: u8,
    pub last_speed: u8,
    pub last_age: u8,
    pub amount_fract: u8,
    pub accumulated_rating: u16,
    /// `GoodsEntryData`, whose first member is the `StationCargoList`, whose only data member that matters here
    /// is the pointer to the Rust list.
    pub data: *mut *mut StationCargoList,
    pub stats: *mut c_void,
}

/// The counters of `GoodsEntry::CargoHistoryData` after the history itself.
#[repr(C)]
pub struct HistoryCounters {
    pub accumulated_waiting: u32,
    pub supply: u32,
    pub lost: u32,
    pub accepted: u32,
}

impl Goods {
    /// The waiting cargo, if there is any data.
    #[allow(clippy::mut_from_ref)]
    pub fn cargo(&self) -> Option<&mut StationCargoList> {
        // SAFETY: the data and the list are live C++/Rust objects owned by the station.
        if self.data.is_null() { None } else { Some(unsafe { &mut **self.data }) }
    }

    pub fn has_rating(&self) -> bool {
        self.status & GES_RATING != 0
    }

    /// `AvailableCount`.
    pub fn available_count(&self) -> u32 {
        self.cargo().map_or(0, |c| c.count)
    }

    /// `TotalCount`.
    pub fn total_count(&self) -> u32 {
        self.cargo().map_or(0, |c| c.count.wrapping_add(c.reserved_count))
    }

    /// `GetOrCreateHistory`.
    #[allow(clippy::mut_from_ref)]
    pub fn history(&self) -> &mut HistoryCounters {
        // SAFETY: C++ returns the counters of the (created) history of this goods entry.
        unsafe { &mut *(host().goods_history)(self as *const Goods as *mut Goods) }
    }
}

/// A station for the periodic handling, pointing into the C++ `BaseStation`/`Station`.
#[repr(C)]
pub struct TickStation {
    pub st: *mut c_void,
    /// `Station::goods`, `NUM_CARGO` entries; null for waypoints.
    pub goods: *mut Goods,
    pub facilities: *const u8,
    pub delete_ctr: *mut u8,
    pub time_since_load: *mut u8,
    pub time_since_unload: *mut u8,
    pub last_vehicle_type: *const u8,
    pub index: u16,
    /// The owner is a company with a statue in the town of the station.
    pub statue: bool,
}

/// What the periodic station handling needs from C++, set once at start-up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TickHost {
    /// The valid cargo specs, a bit per cargo (`CargoSpec::Iterate`).
    pub cargo_specs: unsafe extern "C" fn() -> u64,
    /// The rating of the NewGRF rating callback of the cargo (`CBID_CARGO_STATION_RATING_CALC`), or `i32::MIN`
    /// when the cargo has no such callback or it failed.
    pub rating_callback: unsafe extern "C" fn(st: *mut c_void, cargo: u8) -> i32,
    /// `GoodsEntry::GetOrCreateHistory`: the counters of the history.
    pub goods_history: unsafe extern "C" fn(ge: *mut Goods) -> *mut HistoryCounters,
    /// The goods entry of a cargo of a station (`Station::GetIfValid`), or null.
    pub station_goods: unsafe extern "C" fn(station: u16, cargo: u8) -> *mut Goods,
    /// `SetWindowDirty` of the station view (`whole`), or only its rating list.
    pub view_dirty: unsafe extern "C" fn(station: u16, whole: bool),
    /// `DeleteStaleLinks`.
    pub delete_stale_links: unsafe extern "C" fn(st: *mut c_void),
    /// `delete st`.
    pub delete_station: unsafe extern "C" fn(st: *mut c_void),
    /// `TriggerWatchedCargoCallbacks` for the cargo accepted since the last big tick.
    pub watched_cargo: unsafe extern "C" fn(st: *mut c_void, cargoes: u64),
    /// The acceptance of the catchment tiles of a station (`GetAcceptanceAroundStation`), which also sets
    /// `always_accepted`; false when the station has no tiles.
    pub acceptance_around: unsafe extern "C" fn(st: *mut c_void, acceptance: *mut u32) -> bool,
    /// The cargo types of the passengers class, a bit per cargo.
    pub passenger_cargoes: unsafe extern "C" fn() -> u64,
    /// The nodes and edges of a link graph, or null when it is not valid.
    pub lg_graph: unsafe extern "C" fn(lg: u16) -> *mut crate::linkgraph::graph::Graph,
    /// News about accepted and rejected cargo, and the redraw after a change of the acceptance.
    pub acceptance_changed: unsafe extern "C" fn(st: *mut c_void, show_msg: bool, accepts: u64, rejects: u64),
    /// The acceptance tick animation triggers.
    pub animate: unsafe extern "C" fn(st: *mut c_void),
    /// `_settings_game.order.selectgoods`.
    pub selectgoods: *const bool,
    /// `_cheats.station_rating.value`.
    pub cheat_rating: *const bool,
    /// `TimerGameTick::counter`.
    pub tick_counter: *const u64,
    /// `_random`.
    pub random: *mut Randomizer,
}

/// `byte_inc_sat`.
fn byte_inc_sat(p: &mut u8) {
    let b = p.wrapping_add(1);
    if b != 0 {
        *p = b;
    }
}

/// `TruncateCargo`: truncate the waiting cargo, and punish the source stations to decrease the incoming cargo.
fn truncate_cargo(cargo: u8, ge: &Goods, amount: u32) {
    let Some(list) = ge.cargo() else { return };
    let mut per_source = BTreeMap::new();
    list.truncate(amount, Some(&mut per_source));
    for (source, waiting) in per_source {
        let source_ge = call!(station_goods(source, cargo));
        if source_ge.is_null() {
            continue;
        }
        // SAFETY: a live goods entry of another (or the same) station.
        let source_ge = unsafe { &mut *source_ge };
        source_ge.max_waiting_cargo = source_ge.max_waiting_cargo.max(waiting);
    }
}

impl TickStation {
    #[allow(clippy::mut_from_ref)]
    fn goods(&self, cargo: usize) -> &mut Goods {
        // SAFETY: the goods array of a live station.
        unsafe { &mut *self.goods.add(cargo) }
    }

    fn facilities(&self) -> u8 {
        unsafe { *self.facilities }
    }

    fn is_station(&self) -> bool {
        !self.goods.is_null()
    }

    /// `UpdateStationRating`.
    fn update_rating(&self) {
        let mut waiting_changed = false;
        // SAFETY: fields of the live station.
        unsafe {
            byte_inc_sat(&mut *self.time_since_load);
            byte_inc_sat(&mut *self.time_since_unload);
        }

        let specs = call!(cargo_specs());
        for cargo in 0..NUM_CARGO {
            if specs & (1 << cargo) == 0 {
                continue;
            }
            let ge = self.goods(cargo);

            // The station might not currently be moving this cargo.
            if !ge.has_rating() {
                // Slowly increase the rating back to its original level, e.g. after a failed bribe.
                if ge.rating < INITIAL_STATION_RATING {
                    ge.rating += 1;
                }
                continue;
            }

            byte_inc_sat(&mut ge.time_since_pickup);

            // If this cargo hasn't been picked up in a long time, get rid of it.
            if ge.time_since_pickup == 255 && unsafe { *host().selectgoods } {
                ge.status &= !GES_RATING;
                ge.last_speed = 0;
                let total = ge.total_count();
                let h = ge.history();
                h.lost = h.lost.wrapping_add(total);
                truncate_cargo(cargo as u8, ge, u32::MAX);
                waiting_changed = true;
                continue;
            }

            let mut skip = false;
            let mut rating = 0;
            let mut waiting = ge.available_count();
            // At least 1 with any cargo, as no next hop is a destination too.
            let num_dests = ge.cargo().map_or(0, |c| c.packets.len() as u32);
            // Average amount of cargo per next hop, preferring stations with few next hops.
            let waiting_avg = waiting / (num_dests + 1);

            if unsafe { *host().cheat_rating } {
                ge.rating = MAX_STATION_RATING;
                rating = MAX_STATION_RATING as i32;
                skip = true;
            } else {
                let r = call!(rating_callback(self.st, cargo as u8));
                if r != i32::MIN {
                    skip = true;
                    rating = r;
                }
            }

            let old_waiting = waiting;
            let input = RatingInput {
                rating,
                skip,
                ship: unsafe { *self.last_vehicle_type } == VEH_SHIP,
                statue: self.statue,
                last_speed: ge.last_speed,
                time_since_pickup: ge.time_since_pickup,
                last_age: ge.last_age,
                old_rating: ge.rating,
                max_waiting_cargo: ge.max_waiting_cargo,
                waiting,
                num_dests,
            };
            // SAFETY: the game random generator.
            let out = update_rating(&input, unsafe { &mut *host().random });
            ge.rating = out.rating;
            waiting = out.waiting;
            waiting_changed |= out.waiting_changed;

            // Reserved cargo can't be truncated.
            if waiting_changed && waiting < old_waiting {
                // Feed back the exact own waiting cargo for the next rating calculation.
                ge.max_waiting_cargo = 0;
                let h = ge.history();
                h.lost = h.lost.wrapping_add(old_waiting - waiting);
                truncate_cargo(cargo as u8, ge, old_waiting - waiting);
            } else {
                // If the average number per next hop is low, be more forgiving.
                ge.max_waiting_cargo = waiting_avg;
            }
        }

        call!(view_dirty(self.index, waiting_changed));
    }

    /// `StationHandleSmallTick`.
    fn small_tick(&self) {
        let f = self.facilities();
        if f & FACIL_WAYPOINT != 0 || f & FACIL_IN_USE == 0 {
            return;
        }
        // SAFETY: field of the live station.
        let ctr = unsafe { &mut *self.delete_ctr };
        let mut b = ctr.wrapping_add(1);
        if b >= STATION_RATING_TICKS {
            b = 0;
        }
        *ctr = b;
        if b == 0 {
            self.update_rating();
        }
    }

    /// `GetAcceptanceMask`.
    fn acceptance_mask(&self) -> u64 {
        (0..NUM_CARGO).filter(|&c| self.goods(c).status & GES_ACCEPTANCE != 0).fold(0, |m, c| m | 1 << c)
    }

    /// `UpdateStationAcceptance`.
    pub fn update_acceptance(&self, show_msg: bool) {
        // Old accepted goods types.
        let old_acc = self.acceptance_mask();

        // And retrieve the acceptance.
        let mut acceptance = [0u32; NUM_CARGO];
        call!(acceptance_around(self.st, acceptance.as_mut_ptr()));

        // Adjust in case the station only accepts fewer kinds of goods.
        let passengers = call!(passenger_cargoes());
        let f = self.facilities();
        for (cargo, &amt) in acceptance.iter().enumerate() {
            // Make sure the station can accept the goods type.
            let mask = if passengers & (1 << cargo) != 0 { FACIL_ACCEPT_PASSENGERS } else { FACIL_ACCEPT_OTHER };
            let amt = if f & mask == 0 { 0 } else { amt };

            let ge = self.goods(cargo);
            if amt >= 8 {
                ge.status |= GES_ACCEPTANCE;
            } else {
                ge.status &= !GES_ACCEPTANCE;
            }
            if ge.link_graph != INVALID_LINK_GRAPH {
                let g = call!(lg_graph(ge.link_graph));
                if !g.is_null() {
                    // SAFETY: the Rust storage of a live link graph.
                    let g = unsafe { &mut *g };
                    g.nodes[ge.node as usize].hdr.demand = amt / 8;
                }
            }
        }

        // Only show a message in case the acceptance was actually changed.
        let new_acc = self.acceptance_mask();
        if old_acc == new_acc {
            return;
        }
        call!(acceptance_changed(self.st, show_msg, new_acc & !old_acc, !new_acc & old_acc));
    }

    /// `StationHandleBigTick`: false when the station was deleted.
    fn big_tick(&self) -> bool {
        let f = self.facilities();
        if f & FACIL_IN_USE == 0 {
            // SAFETY: field of the live station.
            let ctr = unsafe { &mut *self.delete_ctr };
            *ctr = ctr.wrapping_add(1);
            if *ctr >= DELETE_BIG_TICKS {
                call!(delete_station(self.st));
            }
            return false;
        }

        if self.is_station() {
            // Collect cargoes accepted since the last big tick.
            let cargoes = (0..NUM_CARGO).filter(|&c| self.goods(c).status & GES_ACCEPTED_BIGTICK != 0).fold(0u64, |m, c| m | 1 << c);
            if cargoes != 0 {
                call!(watched_cargo(self.st, cargoes));
            }
            for cargo in 0..NUM_CARGO {
                self.goods(cargo).status &= !GES_ACCEPTED_BIGTICK;
            }
        }

        if f & FACIL_WAYPOINT == 0 {
            self.update_acceptance(true);
        }
        true
    }

    /// The body of the station loop of `OnTick_Station`.
    pub fn tick(&self) {
        self.small_tick();

        let counter = unsafe { *host().tick_counter };
        let phase = counter.wrapping_add(self.index as u64);

        // Clean up the link graph about once a week.
        if self.is_station() && phase % STATION_LINKGRAPH_TICKS == 0 {
            call!(delete_stale_links(self.st));
        }

        if self.is_station() && phase % DAY_TICKS == 0 {
            for cargo in 0..NUM_CARGO {
                let ge = self.goods(cargo);
                ge.accumulated_rating = ge.accumulated_rating.wrapping_add(ge.rating as u16);
                if !ge.data.is_null() {
                    let total = ge.total_count();
                    let h = ge.history();
                    h.accumulated_waiting = h.accumulated_waiting.wrapping_add(total);
                }
            }
        }

        // Spread out the big tick and the animations over STATION_ACCEPTANCE_TICKS ticks.
        if phase % STATION_ACCEPTANCE_TICKS == 0 {
            // Stop processing this station if it was deleted.
            if !self.big_tick() {
                return;
            }
            call!(animate(self.st));
        }
    }
}

/// The C ABI of the periodic station handling.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// Install the C++ callbacks of the periodic station handling.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_station_tick_init(h: TickHost) {
        unsafe { *(&raw mut HOST) = Some(h) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_station_tick(st: *const TickStation) {
        unsafe { (*st).tick() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_station_update_acceptance(st: *const TickStation, show_msg: bool) {
        unsafe { (*st).update_acceptance(show_msg) }
    }
}
