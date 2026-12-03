/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the start of disasters in `src/disaster_vehicle.cpp`: the delay between disasters
//! (`ResetDisasterDelay`, the daily timer), the choice of a disaster by year (`_disasters`, `DoDisaster`) and their
//! initialisation (`Disaster_*_Init`): where the zeppelin, UFOs, airplane, helicopter and submarines appear, which
//! industry is attacked and where a coal mine subsides. Creating the disaster vehicles, the airports and
//! industries, news and clearing tiles are C++ callbacks.

#![allow(clippy::deref_addrof)]

use crate::core::random::{Randomizer, chance16i};
use crate::map::MapState;
use crate::map::tile::TileType;
use std::ffi::c_void;

/// `TILE_SIZE`.
const TILE_SIZE: i32 = 16;

/// `DisasterSubType`.
const ST_ZEPPELINER: u8 = 0;
const ST_ZEPPELINER_SHADOW: u8 = 1;
const ST_SMALL_UFO: u8 = 2;
const ST_SMALL_UFO_SHADOW: u8 = 3;
const ST_AIRPLANE: u8 = 4;
const ST_AIRPLANE_SHADOW: u8 = 5;
const ST_HELICOPTER: u8 = 6;
const ST_HELICOPTER_SHADOW: u8 = 7;
const ST_HELICOPTER_ROTORS: u8 = 8;
const ST_BIG_UFO: u8 = 9;
const ST_BIG_UFO_SHADOW: u8 = 10;
const ST_SMALL_SUBMARINE: u8 = 13;
const ST_BIG_SUBMARINE: u8 = 14;

/// `Direction`.
const DIR_NE: u8 = 1;
const DIR_SE: u8 = 3;
const DIR_SW: u8 = 5;
const DIR_NW: u8 = 7;

/// The kinds of industries attacked or subsiding.
pub const TARGET_AIRPLANE: u8 = 0;
pub const TARGET_HELICOPTER: u8 = 1;
pub const TARGET_SUBSIDENCE: u8 = 2;

/// An industry that can be targeted.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DisasterIndustry {
    pub industry: *mut c_void,
    /// The north tile of the industry.
    pub tile: u32,
}

/// The C++ parts of starting disasters.
#[repr(C)]
pub struct DisasterHost {
    /// `Vehicle::CanAllocateItem(n)`.
    pub can_allocate: unsafe extern "C" fn(n: u32) -> bool,
    /// `DisasterVehicle::Create(x, y, direction, subtype)`.
    pub create: unsafe extern "C" fn(x: i32, y: i32, direction: u8, subtype: u8) -> *mut c_void,
    /// `v->SetNext(u)`.
    pub set_next: unsafe extern "C" fn(v: *mut c_void, u: *mut c_void),
    /// `v->dest_tile = tile`.
    pub set_dest_tile: unsafe extern "C" fn(v: *mut c_void, tile: u32),
    /// The x tile of the first small or large airport, or -1.
    pub airport_x: unsafe extern "C" fn() -> i32,
    /// The industries in pool order that the airplane or helicopter attack, or that can subside.
    pub industries: unsafe extern "C" fn(kind: u8, ctx: *mut c_void, push: unsafe extern "C" fn(ctx: *mut c_void, i: DisasterIndustry)),
    /// The news about a subsiding coal mine.
    pub subsidence_news: unsafe extern "C" fn(industry: *mut c_void),
    /// `DisasterClearSquare`.
    pub clear_square: unsafe extern "C" fn(tile: u32),
    /// `_settings_game.construction.freeform_edges`.
    pub freeform_edges: bool,
}

fn map() -> &'static MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &*(&raw const crate::map::rttd_map) }
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// `ResetDisasterDelay`: the days until the next disaster.
pub fn reset_delay(random: &mut Randomizer) -> u16 {
    (random.next() & 0x1FF) as u16 + 730
}

/// The disasters by first and last (excluded) year (`_disasters`).
const DISASTERS: [(i32, i32); 8] = [(1930, 1955), (1940, 1970), (1960, 1990), (1970, 2000), (2000, 2100), (1940, 1965), (1975, 2010), (1950, 1985)];

/// The industries of a kind.
fn industries(h: &DisasterHost, kind: u8) -> Vec<DisasterIndustry> {
    unsafe extern "C" fn push(ctx: *mut c_void, i: DisasterIndustry) {
        unsafe { (*(ctx as *mut Vec<DisasterIndustry>)).push(i) };
    }
    let mut v = Vec::new();
    cb!(h.industries(kind, &mut v as *mut Vec<DisasterIndustry> as *mut c_void, push));
    v
}

/// `TileX(RandomTile())`.
fn random_tile_x(random: &mut Randomizer) -> i32 {
    (random.next() & (map().size_x - 1)) as i32
}

/// A disaster vehicle with its shadow.
fn create_pair(h: &DisasterHost, x: i32, y: i32, dir: u8, subtype: u8, shadow: u8) -> (*mut c_void, *mut c_void) {
    let v = cb!(h.create(x, y, dir, subtype));
    let u = cb!(h.create(x, y, dir, shadow));
    cb!(h.set_next(v, u));
    (v, u)
}

/// The attacked industry of the airplane or helicopter: each candidate replaces the previous one with a chance of
/// one in two.
fn attacked_industry(h: &DisasterHost, kind: u8, random: &mut Randomizer) -> Option<DisasterIndustry> {
    let mut found: Option<DisasterIndustry> = None;
    for i in industries(h, kind) {
        if found.is_none() || chance16i(1, 2, random.next()) {
            found = Some(i);
        }
    }
    found
}

/// The centre of the map, the destination of the UFOs.
fn map_centre() -> u32 {
    let m = map();
    m.tile_xy(m.size_x / 2, m.size_y / 2)
}

/// `Disaster_*_Init` of disaster `n` of `_disasters`.
fn init(n: usize, h: &DisasterHost, random: &mut Randomizer) {
    let m = map();
    match n {
        // Zeppeliner: at a random place, unless there is an airport.
        0 => {
            if !cb!(h.can_allocate(2)) {
                return;
            }
            let mut x = random_tile_x(random) * TILE_SIZE + TILE_SIZE / 2;
            let ax = cb!(h.airport_x());
            if ax >= 0 {
                x = (ax + 2) * TILE_SIZE;
            }
            create_pair(h, x, 0, DIR_SE, ST_ZEPPELINER, ST_ZEPPELINER_SHADOW);
        }
        // Small UFO, heading for the centre of the map.
        1 => {
            if !cb!(h.can_allocate(2)) {
                return;
            }
            let x = random_tile_x(random) * TILE_SIZE + TILE_SIZE / 2;
            let v = cb!(h.create(x, 0, DIR_SE, ST_SMALL_UFO));
            cb!(h.set_dest_tile(v, map_centre()));
            let u = cb!(h.create(x, 0, DIR_SE, ST_SMALL_UFO_SHADOW));
            cb!(h.set_next(v, u));
        }
        // Airplane from the south side of the map, towards an oil refinery.
        2 => {
            if !cb!(h.can_allocate(2)) {
                return;
            }
            let Some(found) = attacked_industry(h, TARGET_AIRPLANE, random) else { return };
            let x = (m.size_x as i32 + 9) * TILE_SIZE - 1;
            let y = m.tile_y(found.tile) as i32 * TILE_SIZE + 37;
            create_pair(h, x, y, DIR_NE, ST_AIRPLANE, ST_AIRPLANE_SHADOW);
        }
        // Helicopter from the north side of the map, towards a factory.
        3 => {
            if !cb!(h.can_allocate(3)) {
                return;
            }
            let Some(found) = attacked_industry(h, TARGET_HELICOPTER, random) else { return };
            let x = -16 * TILE_SIZE;
            let y = m.tile_y(found.tile) as i32 * TILE_SIZE + 37;
            let (_, u) = create_pair(h, x, y, DIR_SW, ST_HELICOPTER, ST_HELICOPTER_SHADOW);
            let w = cb!(h.create(x, y, DIR_SW, ST_HELICOPTER_ROTORS));
            cb!(h.set_next(u, w));
        }
        // Big UFO, heading for the centre of the map.
        4 => {
            if !cb!(h.can_allocate(2)) {
                return;
            }
            let x = random_tile_x(random) * TILE_SIZE + TILE_SIZE / 2;
            let y = m.max_x() as i32 * TILE_SIZE - 1;
            let v = cb!(h.create(x, y, DIR_NW, ST_BIG_UFO));
            cb!(h.set_dest_tile(v, map_centre()));
            let u = cb!(h.create(x, y, DIR_NW, ST_BIG_UFO_SHADOW));
            cb!(h.set_next(v, u));
        }
        // Small and big submarines, at the north or south edge of the map on water.
        5 | 6 => {
            if !cb!(h.can_allocate(1)) {
                return;
            }
            let r = random.next();
            let x = (r & (m.size_x - 1)) as i32 * TILE_SIZE + TILE_SIZE / 2;
            let (y, dir) = if r & (1 << 31) != 0 {
                (m.max_y() as i32 * TILE_SIZE - TILE_SIZE / 2 - 1, DIR_NW)
            } else {
                (TILE_SIZE / 2 + if h.freeform_edges { TILE_SIZE } else { 0 }, DIR_SE)
            };
            // `IsWaterTile(TileVirtXY(x, y))`.
            let tile = m.tile_xy(x as u32 >> 4, y as u32 >> 4);
            if !(m.is_tile_type(tile, TileType::Water) && m.water_tile_type(tile) == 0) {
                return;
            }
            cb!(h.create(x, y, dir, if n == 5 { ST_SMALL_SUBMARINE } else { ST_BIG_SUBMARINE }));
        }
        // A coal mine subsides: a line of cleared tiles from the mine.
        7 => {
            let mut index = (random.next() & 0xF) as i32;
            let mines = industries(h, TARGET_SUBSIDENCE);
            for _ in 0..15 {
                for i in &mines {
                    index -= 1;
                    if index < 0 {
                        cb!(h.subsidence_news(i.industry));
                        // `TileOffsByDiagDir`.
                        let step: i32 = match random.next() & 3 {
                            0 => -1,
                            1 => m.size_x as i32,
                            2 => 1,
                            _ => -(m.size_x as i32),
                        };
                        let mut tile = i.tile;
                        for _ in 0..30 {
                            cb!(h.clear_square(tile));
                            tile = tile.wrapping_add_signed(step);
                            if !map().is_valid_tile(tile) {
                                break;
                            }
                        }
                        return;
                    }
                }
            }
        }
        _ => unreachable!("invalid disaster"),
    }
}

/// `DoDisaster`: start a random disaster among those of the year.
pub fn do_disaster(year: i32, h: &DisasterHost, random: &mut Randomizer) {
    let available: Vec<usize> = DISASTERS.iter().enumerate().filter(|(_, r)| year >= r.0 && year < r.1).map(|(n, _)| n).collect();
    if available.is_empty() {
        return;
    }
    let n = available[random.next_limit(available.len() as u32) as usize];
    init(n, h, random);
}

/// The daily disaster timer: count down, and start a disaster when the delay is over and disasters are enabled.
pub fn daily(delay: &mut u16, disasters: bool, year: i32, h: &DisasterHost, random: &mut Randomizer) {
    *delay = delay.wrapping_sub(1);
    if *delay != 0 {
        return;
    }
    *delay = reset_delay(random);
    if disasters {
        do_disaster(year, h, random);
    }
}

/// The C ABI of starting disasters.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_disaster_reset_delay(random: *mut Randomizer) -> u16 {
        reset_delay(unsafe { &mut *random })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_disaster_daily(delay: *mut u16, disasters: bool, year: i32, h: *const DisasterHost, random: *mut Randomizer) {
        unsafe { daily(&mut *delay, disasters, year, &*h, &mut *random) }
    }
}
