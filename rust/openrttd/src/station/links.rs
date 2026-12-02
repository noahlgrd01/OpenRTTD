/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the cargo and link handling of stations in `src/station_cmd.cpp`: `MoveGoodsToStation`,
//! `CanMoveGoodsToStation`, `UpdateStationWaiting`, `IncreaseStats`, `DeleteStaleLinks` and `RerouteCargo`.
//! The link graph pool (creating, scheduling, merging, compressing), the order lists and the link refresher of
//! the vehicles, cargo packet creation, the cargo of loading vehicles, NewGRF triggers and redraws are C++
//! callbacks.

#![allow(clippy::deref_addrof)]

use super::flows::FlowStatMap;
use super::tick::{GES_RATING, Goods, NUM_CARGO};
use crate::linkgraph::graph::{Edge, Graph, INVALID_DATE};
use crate::objects::cargolist::StationCargoList;
use crate::objects::cargopacket::CargoPacket;
use std::ffi::c_void;
use std::ptr::NonNull;

/// `INVALID_STATION`.
const INVALID_STATION: u16 = 0xFFFF;
/// `LinkGraphID::Invalid()`.
const INVALID_LINK_GRAPH: u16 = 0xFFFF;
/// `INVALID_OWNER`.
const INVALID_OWNER: u8 = 0xFF;
/// `LinkGraph::MIN_TIMEOUT_DISTANCE`.
const MIN_TIMEOUT_DISTANCE: i32 = 32;
/// `LinkGraph::COMPRESSION_INTERVAL`.
const COMPRESSION_INTERVAL: i32 = 256;
/// `StationFacility::TruckStop` and `BusStop` alone.
const FACIL_TRUCK_STOP: u8 = 1 << 1;
const FACIL_BUS_STOP: u8 = 1 << 2;
/// `EdgeUpdateMode::Increase`.
pub const EUM_INCREASE: u8 = 1 << 0;

/// What the station cargo and link handling needs from C++, set once at start-up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LinksHost {
    /// The goods entry of a cargo of a station (`Station::Get`).
    pub station_goods: unsafe extern "C" fn(station: u16, cargo: u8) -> *mut Goods,
    /// The location of a station.
    pub station_xy: unsafe extern "C" fn(station: u16) -> u32,
    /// `GoodsEntry::GetOrCreateData`: the cargo list.
    pub create_data: unsafe extern "C" fn(ge: *mut Goods) -> *mut StationCargoList,
    /// The flows of a goods entry with data.
    pub goods_flows: unsafe extern "C" fn(ge: *mut Goods) -> *mut FlowStatMap,
    /// `LinkGraph::Create` and `LinkGraphSchedule::Queue`, or an invalid id when no link graph can be allocated.
    pub lg_create: unsafe extern "C" fn(cargo: u8) -> u16,
    /// The nodes and edges of a link graph, or null when it is not valid.
    pub lg_graph: unsafe extern "C" fn(lg: u16) -> *mut Graph,
    /// `LinkGraph::AddNode`.
    pub lg_add_node: unsafe extern "C" fn(lg: u16, station: u16) -> u16,
    /// `LinkGraphSchedule::Dequeue(other)` and `lg->Merge(other)`.
    pub lg_merge: unsafe extern "C" fn(lg: u16, other: u16),
    /// `LinkGraph::LastCompression`.
    pub lg_last_compression: unsafe extern "C" fn(lg: u16) -> i32,
    /// `LinkGraph::Compress`.
    pub lg_compress: unsafe extern "C" fn(lg: u16),
    /// Whether the distribution of a cargo is manual.
    pub manual_distribution: unsafe extern "C" fn(cargo: u8) -> bool,
    /// The first shared vehicles of the order lists that visit both stations, in order list order.
    pub stale_link_vehicles: unsafe extern "C" fn(from: u16, to: u16, ctx: *mut c_void, push: unsafe extern "C" fn(ctx: *mut c_void, v: *mut c_void)),
    /// `LinkRefresher::Run(v, false)` unless the vehicle is stopped in depot for a long time.
    pub refresh_vehicle: unsafe extern "C" fn(v: *mut c_void),
    /// `Vehicle::NextShared`.
    pub next_shared: unsafe extern "C" fn(v: *mut c_void) -> *mut c_void,
    /// The reroute of the cargo in the vehicles loading at a station, part of `RerouteCargo`.
    pub reroute_loading: unsafe extern "C" fn(station: u16, cargo: u8, avoid: u16, avoid2: u16, ge: *const Goods),
    /// `CargoPacket::CanAllocateItem`.
    pub can_allocate_packet: unsafe extern "C" fn() -> bool,
    /// `CargoPacket::Create(station, amount, source)`.
    pub create_packet: unsafe extern "C" fn(station: u16, amount: u16, source_id: u16, source_type: u8) -> *mut CargoPacket,
    /// What follows new cargo at a station: the station list, the NewGRF triggers and redraws.
    pub new_cargo: unsafe extern "C" fn(st: *mut c_void, cargo: u8, first_rating: bool),
    /// `TimerGameEconomy::date`.
    pub date: *const i32,
    /// `_settings_game.order.selectgoods`.
    pub selectgoods: *const bool,
}

static mut HOST: Option<LinksHost> = None;

fn host() -> &'static LinksHost {
    // SAFETY: written once at start-up, before the game runs.
    unsafe { (*(&raw const HOST)).as_ref().expect("station links host not initialised") }
}

macro_rules! call {
    ($f:ident($($a:expr),*)) => {
        unsafe { (host().$f)($($a),*) }
    };
}

fn date() -> i32 {
    unsafe { *host().date }
}

#[allow(clippy::mut_from_ref)]
fn goods<'a>(station: u16, cargo: u8) -> &'a mut Goods {
    // SAFETY: C++ returns the goods entry of a valid station.
    unsafe { &mut *(host().station_goods)(station, cargo) }
}

#[allow(clippy::mut_from_ref)]
fn graph<'a>(lg: u16) -> Option<&'a mut Graph> {
    let g = call!(lg_graph(lg));
    // SAFETY: the Rust storage of a live link graph.
    if g.is_null() { None } else { Some(unsafe { &mut *g }) }
}

#[allow(clippy::mut_from_ref)]
fn flows(ge: &Goods) -> Option<&mut FlowStatMap> {
    if ge.data.is_null() {
        return None;
    }
    // SAFETY: the flows of the data of a live goods entry.
    Some(unsafe { &mut *(host().goods_flows)(ge as *const Goods as *mut Goods) })
}

/// `GoodsEntry::GetVia(source)`.
fn goods_via(ge: &Goods, source: u16) -> u16 {
    flows(ge).and_then(|f| f.get(source).map(|fs| fs.get_via())).unwrap_or(INVALID_STATION)
}

/// `BaseEdge::LastUpdate`.
fn last_update(e: &Edge) -> i32 {
    e.last_unrestricted_update.max(e.last_restricted_update)
}

/// `DistanceManhattan`.
fn distance_manhattan(a: u32, b: u32) -> u32 {
    // SAFETY: the map is only touched from the game loop thread.
    let m = unsafe { &*(&raw const crate::map::rttd_map) };
    m.distance_manhattan(a, b)
}

/// `RerouteCargo`: reroute the cargo of a type at a station or in the vehicles unloading there, avoiding `avoid`
/// and `avoid2` as next hops.
pub fn reroute_cargo(station: u16, cargo: u8, avoid: u16, avoid2: u16) {
    let ge = goods(station, cargo);
    // Reroute cargo in station.
    if let Some(list) = ge.cargo() {
        list.reroute(u32::MAX, None, avoid, avoid2, ge as *const Goods as *const c_void);
    }
    // Reroute cargo staged to be transferred.
    call!(reroute_loading(station, cargo, avoid, avoid2, ge));
}

/// `DeleteStaleLinks`: check the next hops of the cargo at a station for a valid link, rerouting cargo away from
/// dead links and removing timed out links.
pub fn delete_stale_links(from: u16) {
    let from_xy = call!(station_xy(from));
    for cargo in 0..NUM_CARGO as u8 {
        let auto_distributed = !call!(manual_distribution(cargo));
        let ge = goods(from, cargo);
        if graph(ge.link_graph).is_none() {
            continue;
        }
        let lg = ge.link_graph;
        let node = ge.node as usize;
        let mut to_remove = Vec::new();
        // Refreshing links below can insert edges into this node: the edges are visited by index, up to the count
        // at the start.
        let num_edges = graph(lg).unwrap().nodes[node].edges.len();
        let edge = |i: usize| -> &mut Edge { &mut graph(lg).unwrap().nodes[node].edges[i] };
        for edge_index in 0..num_edges {
            let dest_node = edge(edge_index).dest_node;
            let to = graph(lg).unwrap().nodes[dest_node as usize].hdr.station;
            debug_assert_eq!(goods(to, cargo).node, dest_node);
            let now = date();
            assert!(now >= last_update(edge(edge_index)));
            let timeout = MIN_TIMEOUT_DISTANCE + (distance_manhattan(from_xy, call!(station_xy(to))) >> 3) as i32;
            let e = *edge(edge_index);
            if now - last_update(&e) > timeout {
                let mut updated = false;

                if auto_distributed {
                    // Have all vehicles refresh their next hops before deciding to remove the node.
                    unsafe extern "C" fn push(ctx: *mut c_void, v: *mut c_void) {
                        unsafe { (*(ctx as *mut Vec<*mut c_void>)).push(v) };
                    }
                    let mut vehicles: Vec<*mut c_void> = Vec::new();
                    call!(stale_link_vehicles(from, to, &mut vehicles as *mut Vec<*mut c_void> as *mut c_void, push));

                    let mut i = 0;
                    while i < vehicles.len() {
                        let v = vehicles[i];
                        call!(refresh_vehicle(v));
                        if last_update(edge(edge_index)) == date() {
                            updated = true;
                            break;
                        }
                        let next_shared = call!(next_shared(v));
                        if !next_shared.is_null() {
                            vehicles[i] = next_shared;
                            i += 1;
                        } else {
                            vehicles.remove(i);
                        }
                        if i == vehicles.len() {
                            i = 0;
                        }
                    }
                }

                if !updated {
                    // If it's still considered dead remove it.
                    to_remove.push(goods(to, cargo).node);
                    if let Some(f) = flows(ge) {
                        f.delete_flows(to);
                    }
                    reroute_cargo(from, cargo, to, from);
                }
            } else if e.last_unrestricted_update != INVALID_DATE && now - e.last_unrestricted_update > timeout {
                edge(edge_index).last_unrestricted_update = INVALID_DATE;
                if let Some(f) = flows(ge) {
                    f.restrict_flows(to);
                }
                reroute_cargo(from, cargo, to, from);
            } else if e.last_restricted_update != INVALID_DATE && now - e.last_restricted_update > timeout {
                edge(edge_index).last_restricted_update = INVALID_DATE;
            }
        }
        // Remove dead edges.
        for r in to_remove {
            graph(lg).unwrap().nodes[node].remove_edge(r);
        }

        let last_compression = call!(lg_last_compression(lg));
        assert!(date() >= last_compression);
        if date() - last_compression > COMPRESSION_INTERVAL {
            call!(lg_compress(lg));
        }
    }
}

/// `IncreaseStats`: increase the capacity of the link of a cargo from a station to the next, joining or creating
/// the link graphs of both stations.
pub fn increase_stats(station: u16, cargo: u8, next: u16, capacity: u32, usage: u32, time: u32, modes: u8) {
    let ge1 = goods(station, cargo);
    let ge2 = goods(next, cargo);
    let mut lg;
    if ge1.link_graph == INVALID_LINK_GRAPH {
        if ge2.link_graph == INVALID_LINK_GRAPH {
            lg = call!(lg_create(cargo));
            if lg != INVALID_LINK_GRAPH {
                ge2.link_graph = lg;
                ge2.node = call!(lg_add_node(lg, next));
            }
        } else {
            lg = ge2.link_graph;
        }
        if lg != INVALID_LINK_GRAPH {
            ge1.link_graph = lg;
            ge1.node = call!(lg_add_node(lg, station));
        }
    } else if ge2.link_graph == INVALID_LINK_GRAPH {
        lg = ge1.link_graph;
        ge2.link_graph = lg;
        ge2.node = call!(lg_add_node(lg, next));
    } else {
        lg = ge1.link_graph;
        if ge1.link_graph != ge2.link_graph {
            let lg2 = ge2.link_graph;
            if graph(lg).unwrap().nodes.len() < graph(lg2).unwrap().nodes.len() {
                // Updates the goods entries of lg.
                call!(lg_merge(lg2, lg));
                lg = lg2;
            } else {
                call!(lg_merge(lg, lg2));
            }
        }
    }
    if lg != INVALID_LINK_GRAPH {
        let to = ge2.node;
        graph(lg).unwrap().nodes[ge1.node as usize].update_edge(to, capacity, usage, time, modes, date());
    }
}

/// A station that may receive cargo, in the order of the C++ station list.
#[repr(C)]
pub struct MoveStation {
    pub st: *mut c_void,
    pub goods: *mut Goods,
    pub index: u16,
    pub owner: u8,
    pub facilities: u8,
    /// The station is reserved exclusively for another company by its town.
    pub exclusive_other: bool,
}

impl MoveStation {
    #[allow(clippy::mut_from_ref)]
    fn goods(&self, cargo: u8) -> &mut Goods {
        // SAFETY: the goods array of a live station.
        unsafe { &mut *self.goods.add(cargo as usize) }
    }

    /// `CanMoveGoodsToStation`.
    fn can_move_goods(&self, cargo: u8, passengers: bool) -> bool {
        // Is the station reserved exclusively for somebody else?
        if self.exclusive_other {
            return false;
        }
        let ge = self.goods(cargo);
        // Lowest possible rating, better not to give cargo anymore.
        if ge.rating == 0 {
            return false;
        }
        // Selectively servicing stations, and not this one.
        if unsafe { *host().selectgoods } && ge.last_speed == 0 {
            return false;
        }
        // Passengers are never served by just a truck stop, other cargo never by just a bus stop.
        self.facilities != if passengers { FACIL_TRUCK_STOP } else { FACIL_BUS_STOP }
    }

    /// `UpdateStationWaiting`.
    fn update_waiting(&self, cargo: u8, amount: u32, source_id: u16, source_type: u8) -> u32 {
        // Without a cargo packet, just discard the incoming cargo.
        if !call!(can_allocate_packet()) {
            return 0;
        }
        let ge = self.goods(cargo);
        let mut amount = amount.wrapping_add(ge.amount_fract as u32);
        ge.amount_fract = amount as u8;
        amount >>= 8;
        // No new "real" cargo item yet.
        if amount == 0 {
            return 0;
        }

        // Track amount supplied to the station.
        let h = ge.history();
        h.supply = h.supply.wrapping_add(amount);

        let next = goods_via(ge, self.index);
        // SAFETY: C++ returns the cargo list of the (created) data.
        let list = unsafe { &mut *(host().create_data)(ge) };
        let cp = call!(create_packet(self.index, amount as u16, source_id, source_type));
        list.append(NonNull::new(cp).expect("cargo packet"), next);

        let lg = if ge.link_graph == INVALID_LINK_GRAPH {
            let lg = call!(lg_create(cargo));
            if lg != INVALID_LINK_GRAPH {
                ge.link_graph = lg;
                ge.node = call!(lg_add_node(lg, self.index));
            }
            lg
        } else {
            ge.link_graph
        };
        if lg != INVALID_LINK_GRAPH {
            let n = &mut graph(lg).unwrap().nodes[ge.node as usize].hdr;
            n.supply = n.supply.wrapping_add(amount);
            n.last_update = date();
        }

        let first_rating = !ge.has_rating();
        if first_rating {
            ge.status |= GES_RATING;
        }
        call!(new_cargo(self.st, cargo, first_rating));
        amount
    }
}

/// `MoveGoodsToStation`: spread produced cargo over the stations around, by their ratings; the amount moved.
pub fn move_goods_to_station(cargo: u8, amount: u32, source_id: u16, source_type: u8, stations: &[MoveStation], exclusivity: u8, passengers: bool) -> u32 {
    // Return if nothing to do. Also the rounding below fails for 0.
    if stations.is_empty() || amount == 0 {
        return 0;
    }

    let used: Vec<&MoveStation> =
        stations.iter().filter(|st| (exclusivity == INVALID_OWNER || exclusivity == st.owner) && st.can_move_goods(cargo, passengers)).collect();

    // No stations around at all?
    if used.is_empty() {
        return 0;
    }

    if used.len() == 1 {
        let st = used[0];
        let amount = amount.wrapping_mul(st.goods(cargo).rating as u32 + 1);
        return st.update_waiting(cargo, amount, source_id, source_type);
    }

    // Best rating and sum of ratings for each company, including OWNER_NONE.
    let mut company_best = [0u32; 256];
    let mut company_sum = [0u32; 256];
    let mut best_rating = 0u32;
    // Sum of the best ratings of each company.
    let mut best_sum = 0u32;
    for st in &used {
        let owner = st.owner as usize;
        let rating = st.goods(cargo).rating as u32;
        if rating > company_best[owner] {
            best_sum = best_sum.wrapping_add(rating - company_best[owner]);
            company_best[owner] = rating;
            if rating > best_rating {
                best_rating = rating;
            }
        }
        company_sum[owner] = company_sum[owner].wrapping_add(rating);
    }

    // From now on calculate with fractional cargo amounts. First determine how much cargo there really is.
    let amount = amount.wrapping_mul(best_rating + 1);

    let mut moving = 0u32;
    let mut used: Vec<(&MoveStation, u32)> = used
        .into_iter()
        .map(|st| {
            let owner = st.owner as usize;
            // Cargo for the company (company best / sum of the best of each company), then for the station
            // (station rating / sum of the ratings of the company).
            let part = amount.wrapping_mul(company_best[owner]).wrapping_mul(st.goods(cargo).rating as u32) / best_sum / company_sum[owner];
            moving = moving.wrapping_add(part);
            (st, part)
        })
        .collect();

    // Spread the cargo left by rounding among the best rated stations.
    if amount > moving {
        used.sort_by_key(|p| std::cmp::Reverse(p.0.goods(cargo).rating));
        assert!((amount - moving) as usize <= used.len());
        for p in used.iter_mut().take((amount - moving) as usize) {
            p.1 += 1;
        }
    }

    let mut moved = 0u32;
    for (st, part) in used {
        moved = moved.wrapping_add(st.update_waiting(cargo, part, source_id, source_type));
    }
    moved
}

/// The C ABI of the station cargo and link handling.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// Install the C++ callbacks of the station cargo and link handling.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_station_links_init(h: LinksHost) {
        unsafe { *(&raw mut HOST) = Some(h) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_station_reroute_cargo(station: u16, cargo: u8, avoid: u16, avoid2: u16) {
        reroute_cargo(station, cargo, avoid, avoid2);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_station_delete_stale_links(station: u16) {
        delete_stale_links(station);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_station_increase_stats(station: u16, cargo: u8, next: u16, capacity: u32, usage: u32, time: u32, modes: u8) {
        increase_stats(station, cargo, next, capacity, usage, time, modes);
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_station_move_goods(
        cargo: u8,
        amount: u32,
        source_id: u16,
        source_type: u8,
        stations: *const MoveStation,
        n: usize,
        exclusivity: u8,
        passengers: bool,
    ) -> u32 {
        let stations = if n == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(stations, n) } };
        move_goods_to_station(cargo, amount, source_id, source_type, stations, exclusivity, passengers)
    }
}
