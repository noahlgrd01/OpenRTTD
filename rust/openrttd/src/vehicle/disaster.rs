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

/// Sprites (`table/sprites.h`, checked in C++).
pub const SPR_ROTOR_MOVING_1: u32 = 3902;
pub const SPR_ROTOR_MOVING_3: u32 = 3904;
pub const SPR_BLIMP_CRASHING: u32 = 3906;
pub const SPR_BLIMP_CRASHED: u32 = 3907;
pub const SPR_UFO_SMALL_SCOUT: u32 = 3908;
pub const SPR_UFO_SMALL_SCOUT_DARKER: u32 = 3909;
pub const SPR_F_15_FIRING: u32 = 3919;
pub const SPR_AH_64A_FIRING: u32 = 3923;

/// `EffectVehicleType`.
const EV_CRASH_SMOKE: u8 = 4;
const EV_EXPLOSION_LARGE: u8 = 5;
const EV_EXPLOSION_SMALL: u8 = 7;
/// `ST_BIG_UFO_DESTROYER`.
const ST_BIG_UFO_DESTROYER: u8 = 11;

/// A disaster vehicle, pointing into the C++ `DisasterVehicle`.
#[repr(C)]
pub struct DisasterView {
    pub v: *mut c_void,
    pub subtype: u8,
    pub x_pos: *mut i32,
    pub y_pos: *mut i32,
    pub z_pos: *mut i32,
    pub tick_counter: *mut u8,
    pub state: *mut u16,
    pub age: *mut i32,
    pub image_override: *mut u32,
    pub direction: *mut u8,
    pub tile: *mut u32,
    pub dest_tile: *mut u32,
    pub big_ufo_destroyer_target: u32,
    /// `sprite_cache.sprite_seq.seq[0].sprite`.
    pub sprite: *mut u32,
}

/// A road vehicle targeted by the small UFO.
#[repr(C)]
#[derive(Default)]
pub struct UfoTarget {
    pub x_pos: i32,
    pub y_pos: i32,
    pub z_pos: i32,
    pub hidden: bool,
    pub broken_down: bool,
}

/// The C++ parts of the movement of disaster vehicles.
#[repr(C)]
pub struct DisasterTickHost {
    /// `GetNewVehiclePos`.
    pub new_pos: unsafe extern "C" fn(v: *mut c_void, x: *mut i32, y: *mut i32),
    /// `GetAircraftFlightLevel`.
    pub flight_level: unsafe extern "C" fn(v: *mut c_void) -> i32,
    /// `DisasterVehicle::UpdatePosition`.
    pub update_position: unsafe extern "C" fn(v: *mut c_void, x: i32, y: i32, z: i32),
    /// `UpdatePositionAndViewport`.
    pub update_viewport: unsafe extern "C" fn(v: *mut c_void),
    /// `GetDirectionTowards`.
    pub direction_towards: unsafe extern "C" fn(v: *mut c_void, x: i32, y: i32) -> u8,
    /// `delete v`.
    pub delete: unsafe extern "C" fn(v: *mut c_void),
    /// `GetSlopePixelZ`.
    pub slope_pixel_z: unsafe extern "C" fn(x: i32, y: i32) -> i32,
    /// `CreateEffectVehicleRel` and `CreateEffectVehicleAbove`.
    pub effect_rel: unsafe extern "C" fn(v: *mut c_void, x: i32, y: i32, z: i32, kind: u8),
    pub effect_above: unsafe extern "C" fn(x: i32, y: i32, z: i32, kind: u8),
    /// The explosion sound at a vehicle, when disaster sounds are on.
    pub explosion_sound: unsafe extern "C" fn(v: *mut c_void),
    /// `IsAirportTile`.
    pub is_airport_tile: unsafe extern "C" fn(tile: u32) -> bool,
    /// The news and script event of a zeppelin crashing at an airport.
    pub zeppelin_news: unsafe extern "C" fn(tile: u32),
    /// Block (or release, with the script event) the runway of the airport of a tile.
    pub airport_blocks: unsafe extern "C" fn(tile: u32, block: bool),
    /// The number of road vehicles of the companies.
    pub road_vehicle_count: unsafe extern "C" fn() -> u32,
    /// Target the n-th road vehicle with the UFO (`dest_tile`, `age`, the target's `disaster_vehicle`); false when
    /// it is crashed or already a target.
    pub ufo_pick_target: unsafe extern "C" fn(v: *mut c_void, n: u32) -> bool,
    /// The road vehicle targeted by a UFO (`RoadVehicle::Get(dest_tile)`).
    pub ufo_target: unsafe extern "C" fn(id: u32, t: *mut UfoTarget),
    /// Break down the targeted road vehicle.
    pub ufo_break_down: unsafe extern "C" fn(id: u32),
    /// Crash the targeted road vehicle if it is visible and not crashed, with news and script events.
    pub ufo_crash: unsafe extern "C" fn(id: u32),
    /// The industry under a tile: 0 none, 1 an industry not attacked by `kind`, 2 attacked; its id in `industry`.
    pub industry_at: unsafe extern "C" fn(tile: u32, kind: u8, industry: *mut u32) -> u8,
    /// The north tile of an industry.
    pub industry_tile: unsafe extern "C" fn(industry: u32) -> u32,
    /// `DestructIndustry`, its news and sound.
    pub destruct_industry: unsafe extern "C" fn(industry: u32, kind: u8),
    /// The big UFO lands: breakdowns around, news, the destroyer (false when it cannot be created).
    pub big_ufo_lands: unsafe extern "C" fn(v: *mut c_void) -> bool,
    /// The number of trains targetable by the big UFO, and the tile of the n-th.
    pub train_target_count: unsafe extern "C" fn() -> u32,
    pub train_target_tile: unsafe extern "C" fn(n: u32) -> u32,
    /// The x position of the big UFO targeted by a destroyer.
    pub destroyer_target_x: unsafe extern "C" fn(id: u32) -> i32,
    /// The explosion of the big UFO and its deletion.
    pub destroy_target: unsafe extern "C" fn(id: u32),
    /// `DisasterClearSquare`.
    pub clear_square: unsafe extern "C" fn(tile: u32),
    /// All water tracks of a tile (`GetTileTrackStatus` for water).
    pub water_all_tracks: unsafe extern "C" fn(tile: u32) -> bool,
    /// `_settings_game.construction.freeform_edges`.
    pub freeform_edges: bool,
}

/// `Delta`.
fn delta(a: i32, b: i32) -> i32 {
    (a - b).abs()
}

impl DisasterView {
    #[allow(clippy::mut_from_ref)]
    fn f<T>(&self, p: *mut T) -> &mut T {
        // SAFETY: fields of the live disaster vehicle.
        unsafe { &mut *p }
    }

    fn tick_counter(&self) -> u8 {
        let t = self.f(self.tick_counter);
        *t = t.wrapping_add(1);
        *t
    }

    fn delete(&self, h: &DisasterTickHost) -> bool {
        cb!(h.delete(self.v));
        false
    }

    /// Move a step, at the flight level when `z` is `None`.
    fn step(&self, h: &DisasterTickHost, z: Option<i32>) -> (i32, i32) {
        let (mut x, mut y) = (0, 0);
        cb!(h.new_pos(self.v, &mut x, &mut y));
        let z = z.unwrap_or_else(|| cb!(h.flight_level(self.v)));
        cb!(h.update_position(self.v, x, y, z));
        (x, y)
    }

    fn turn_towards(&self, h: &DisasterTickHost, x: i32, y: i32) {
        *self.f(self.direction) = cb!(h.direction_towards(self.v, x, y));
    }

    /// `DisasterTick_Zeppeliner`.
    fn zeppeliner(&self, h: &DisasterTickHost, random: &mut Randomizer) -> bool {
        let tick = self.tick_counter();
        let (state, age) = (self.f(self.state), self.f(self.age));
        let m = map();

        if *state < 2 {
            if tick & 1 != 0 {
                return true;
            }
            self.step(h, None);
            if *state == 1 {
                *age += 1;
                if *age == 38 {
                    *state = 2;
                    *age = 0;
                }
                if tick & 7 == 0 {
                    cb!(h.effect_rel(self.v, 0, -17, 2, EV_CRASH_SMOKE));
                }
            } else if *state == 0 {
                let tile = *self.f(self.tile);
                if m.is_valid_tile(tile) && cb!(h.is_airport_tile(tile)) {
                    *state = 1;
                    *age = 0;
                    cb!(h.zeppelin_news(tile));
                }
            }
            if *self.f(self.y_pos) >= (m.size_y as i32 + 9) * TILE_SIZE - 1 {
                return self.delete(h);
            }
            return true;
        }

        let tile = *self.f(self.tile);
        let at_airport = || m.is_valid_tile(tile) && cb!(h.is_airport_tile(tile));
        if at_airport() {
            cb!(h.airport_blocks(tile, true));
        }

        if *state > 2 {
            *age += 1;
            if *age <= 13320 {
                return true;
            }
            if at_airport() {
                cb!(h.airport_blocks(tile, false));
            }
            let (x, y) = (*self.f(self.x_pos), *self.f(self.y_pos));
            let z = cb!(h.flight_level(self.v));
            cb!(h.update_position(self.v, x, y, z));
            return self.delete(h);
        }

        let (x, y) = (*self.f(self.x_pos), *self.f(self.y_pos));
        let mut z = cb!(h.slope_pixel_z(x, y));
        if z < *self.f(self.z_pos) {
            z = *self.f(self.z_pos) - 1;
        }
        cb!(h.update_position(self.v, x, y, z));

        *age += 1;
        if *age == 1 {
            cb!(h.effect_rel(self.v, 0, 7, 8, EV_EXPLOSION_LARGE));
            cb!(h.explosion_sound(self.v));
            *self.f(self.image_override) = SPR_BLIMP_CRASHING;
        } else if *age == 70 {
            *self.f(self.image_override) = SPR_BLIMP_CRASHED;
        } else if *age <= 300 {
            if tick & 7 == 0 {
                let r = random.next();
                cb!(h.effect_rel(self.v, (r & 0xF) as i32 - 7, ((r >> 4) & 0xF) as i32 - 7, ((r >> 8) & 7) as i32 + 5, EV_EXPLOSION_SMALL));
            }
        } else if *age == 350 {
            *state = 3;
            *age = 0;
        }
        true
    }

    /// `DisasterTick_Ufo`.
    fn small_ufo(&self, h: &DisasterTickHost, random: &mut Randomizer) -> bool {
        let tick = self.tick_counter();
        *self.f(self.image_override) = if tick & (1 << 3) != 0 { SPR_UFO_SMALL_SCOUT_DARKER } else { SPR_UFO_SMALL_SCOUT };
        let m = map();
        let (state, age) = (self.f(self.state), self.f(self.age));

        if *state == 0 {
            // Fly around randomly.
            let dest = *self.f(self.dest_tile);
            let (x, y) = (m.tile_x(dest) as i32 * TILE_SIZE, m.tile_y(dest) as i32 * TILE_SIZE);
            if delta(x, *self.f(self.x_pos)) + delta(y, *self.f(self.y_pos)) >= TILE_SIZE {
                self.turn_towards(h, x, y);
                self.step(h, None);
                return true;
            }
            *age += 1;
            if *age < 6 {
                // `RandomTile()`.
                *self.f(self.dest_tile) = random.next() & (m.size_x * m.size_y - 1);
                return true;
            }
            *state = 1;

            // If there are no targetable road vehicles, destroy the UFO.
            let n = cb!(h.road_vehicle_count());
            if n == 0 {
                return self.delete(h);
            }
            // Choose one of them; destroy the UFO when it is crashed or already a target.
            let n = random.next_limit(n);
            if !cb!(h.ufo_pick_target(self.v, n)) {
                return self.delete(h);
            }
            return true;
        }

        // Target a vehicle.
        let id = *self.f(self.dest_tile);
        let mut target = UfoTarget::default();
        cb!(h.ufo_target(id, &mut target));
        let dist = delta(*self.f(self.x_pos), target.x_pos) + delta(*self.f(self.y_pos), target.y_pos);
        if dist < TILE_SIZE && !target.hidden && !target.broken_down {
            cb!(h.ufo_break_down(id));
        }

        self.turn_towards(h, target.x_pos, target.y_pos);
        let mut z = *self.f(self.z_pos);
        if dist <= TILE_SIZE && z > target.z_pos {
            z -= 1;
        }
        self.step(h, Some(z));

        // A vehicle hidden in a depot or similar has escaped, so that the UFO does not loop forever.
        if z <= target.z_pos {
            *age += 1;
            cb!(h.ufo_crash(id));
        }

        // Destroy?
        if *age > 50 {
            cb!(h.effect_rel(self.v, 0, 7, 8, EV_EXPLOSION_LARGE));
            cb!(h.explosion_sound(self.v));
            return self.delete(h);
        }
        true
    }

    /// `DisasterTick_Aircraft`: the airplane (`kind` 0) and the helicopter (1) attacking industries.
    fn aircraft(&self, h: &DisasterTickHost, kind: u8, random: &mut Randomizer) -> bool {
        let (image_override, leave_at_top) = if kind == TARGET_AIRPLANE { (SPR_F_15_FIRING, true) } else { (SPR_AH_64A_FIRING, false) };
        let tick = self.tick_counter();
        let (state, age) = (self.f(self.state), self.f(self.age));
        *self.f(self.image_override) = if *state == 1 && tick & (1 << 2) != 0 { image_override } else { 0 };

        let (gx, _) = self.step(h, None);
        let m = map();
        if (leave_at_top && gx < -10 * TILE_SIZE) || (!leave_at_top && gx > (m.size_x as i32 * TILE_SIZE + 9 * TILE_SIZE) - 1) {
            return self.delete(h);
        }

        if *state == 2 {
            if tick & 3 == 0 {
                let t = cb!(h.industry_tile(*self.f(self.dest_tile)));
                let (x, y) = (m.tile_x(t) as i32 * TILE_SIZE, m.tile_y(t) as i32 * TILE_SIZE);
                let r = random.next();
                cb!(h.effect_above((r & 0x3F) as i32 + x, ((r >> 6) & 0x3F) as i32 + y, ((r >> 12) & 0xF) as i32, EV_EXPLOSION_SMALL));
                *age += 1;
                if *age >= 55 {
                    *state = 3;
                }
            }
        } else if *state == 1 {
            *age += 1;
            if *age == 112 {
                *state = 2;
                *age = 0;
                cb!(h.destruct_industry(*self.f(self.dest_tile), kind));
            }
        } else if *state == 0 {
            let x = *self.f(self.x_pos) + if leave_at_top { -15 } else { 15 } * TILE_SIZE;
            let y = *self.f(self.y_pos);
            if x as u32 > m.max_x() * TILE_SIZE as u32 - 1 {
                return true;
            }
            let tile = m.tile_xy(x as u32 >> 4, y as u32 >> 4);
            let mut industry = 0;
            let found = cb!(h.industry_at(tile, kind, &mut industry));
            if found == 0 {
                return true;
            }
            *self.f(self.dest_tile) = industry;
            if found == 2 {
                *state = 1;
                *age = 0;
            }
        }
        true
    }

    /// `DisasterTick_Helicopter_Rotors`.
    fn rotors(&self, h: &DisasterTickHost) -> bool {
        if self.tick_counter() & 1 != 0 {
            return true;
        }
        let s = self.f(self.sprite);
        *s += 1;
        if *s > SPR_ROTOR_MOVING_3 {
            *s = SPR_ROTOR_MOVING_1;
        }
        cb!(h.update_viewport(self.v));
        true
    }

    /// `DisasterTick_Big_Ufo`.
    fn big_ufo(&self, h: &DisasterTickHost, random: &mut Randomizer) -> bool {
        self.tick_counter();
        let m = map();
        let (state, age) = (self.f(self.state), self.f(self.age));
        let dest = *self.f(self.dest_tile);

        if *state == 1 {
            let x = m.tile_x(dest) as i32 * TILE_SIZE + TILE_SIZE / 2;
            let y = m.tile_y(dest) as i32 * TILE_SIZE + TILE_SIZE / 2;
            if delta(*self.f(self.x_pos), x) + delta(*self.f(self.y_pos), y) >= 8 {
                self.turn_towards(h, x, y);
                self.step(h, None);
                return true;
            }
            // Make sure we don't land outside the map.
            if !m.is_valid_tile(dest) {
                return self.delete(h);
            }
            let (vx, vy, vz) = (*self.f(self.x_pos), *self.f(self.y_pos), *self.f(self.z_pos));
            let z = cb!(h.slope_pixel_z(vx, vy));
            if z < vz {
                cb!(h.update_position(self.v, vx, vy, vz - 1));
                return true;
            }
            *state = 2;
            if !cb!(h.big_ufo_lands(self.v)) {
                return self.delete(h);
            }
        } else if *state == 0 {
            let (x, y) = (m.tile_x(dest) as i32 * TILE_SIZE, m.tile_y(dest) as i32 * TILE_SIZE);
            if delta(x, *self.f(self.x_pos)) + delta(y, *self.f(self.y_pos)) >= TILE_SIZE {
                self.turn_towards(h, x, y);
                self.step(h, None);
                return true;
            }
            *age += 1;
            if *age < 6 {
                *self.f(self.dest_tile) = random.next() & (m.size_x * m.size_y - 1);
                return true;
            }
            *state = 1;

            // If there are no targetable trains, destroy the UFO.
            let n = cb!(h.train_target_count());
            if n == 0 {
                return self.delete(h);
            }
            let n = random.next_limit(n);
            *self.f(self.dest_tile) = cb!(h.train_target_tile(n));
            *age = 0;
        }
        true
    }

    /// `DisasterTick_Big_Ufo_Destroyer`.
    fn big_ufo_destroyer(&self, h: &DisasterTickHost, random: &mut Randomizer) -> bool {
        self.tick_counter();
        let (gx, _) = self.step(h, None);
        let m = map();
        if gx > (m.size_x as i32 * TILE_SIZE + 9 * TILE_SIZE) - 1 {
            return self.delete(h);
        }

        let state = self.f(self.state);
        if *state == 0 {
            let target = self.big_ufo_destroyer_target;
            if delta(*self.f(self.x_pos), cb!(h.destroyer_target_x(target))) > TILE_SIZE {
                return true;
            }
            *state = 1;
            cb!(h.destroy_target(target));

            let (vx, vy) = (*self.f(self.x_pos), *self.f(self.y_pos));
            for _ in 0..80 {
                let r = random.next();
                cb!(h.effect_above((r & 0x3F) as i32 + vx - 32, ((r >> 5) & 0x3F) as i32 + vy - 32, 0, EV_EXPLOSION_SMALL));
            }
            let tile = *self.f(self.tile);
            for dy in -3..3 {
                for dx in -3..3 {
                    let t = m.tile_add_wrap(tile, dx, dy, h.freeform_edges);
                    if t != 0xFFFF_FFFF {
                        cb!(h.clear_square(t));
                    }
                }
            }
        }
        true
    }

    /// `DisasterTick_Submarine`.
    fn submarine(&self, h: &DisasterTickHost, random: &mut Randomizer) -> bool {
        let tick = self.tick_counter();
        let age = self.f(self.age);
        *age += 1;
        if *age > 8880 {
            return self.delete(h);
        }
        if tick & 1 == 0 {
            return true;
        }

        let m = map();
        let dir = *self.f(self.direction);
        // `TileOffsByDiagDir(DirToDiagDir(direction))`.
        let (dx, dy) = [(-1, 0), (0, 1), (1, 0), (0, -1)][(dir >> 1) as usize];
        let tile = self.f(self.tile).wrapping_add_signed(dx + dy * m.size_x as i32);
        if m.is_valid_tile(tile) && cb!(h.water_all_tracks(tile)) && !chance16i(1, 90, random.next()) {
            self.step(h, Some(*self.f(self.z_pos)));
            return true;
        }
        let turn = if random.next() & 1 != 0 { 2 } else { 6 };
        *self.f(self.direction) = (dir + turn) % 8;
        true
    }

    /// `DisasterVehicle::Tick`: false when the vehicle was deleted.
    pub fn tick(&self, h: &DisasterTickHost, random: &mut Randomizer) -> bool {
        match self.subtype {
            ST_ZEPPELINER => self.zeppeliner(h, random),
            ST_SMALL_UFO => self.small_ufo(h, random),
            ST_AIRPLANE => self.aircraft(h, TARGET_AIRPLANE, random),
            ST_HELICOPTER => self.aircraft(h, TARGET_HELICOPTER, random),
            ST_HELICOPTER_ROTORS => self.rotors(h),
            ST_BIG_UFO => self.big_ufo(h, random),
            ST_BIG_UFO_DESTROYER => self.big_ufo_destroyer(h, random),
            ST_SMALL_SUBMARINE | ST_BIG_SUBMARINE => self.submarine(h, random),
            _ => true,
        }
    }
}

/// The C ABI of the movement of disaster vehicles.
#[allow(clippy::missing_safety_doc)]
pub mod tick_ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_disaster_tick(v: *const DisasterView, h: *const DisasterTickHost, random: *mut Randomizer) -> bool {
        unsafe { (*v).tick(&*h, &mut *random) }
    }
}
