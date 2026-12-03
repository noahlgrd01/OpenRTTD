/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the tile loop of houses (`TileLoop_Town`, `AdvanceHouseConstruction` and
//! `AdvanceSingleHouseConstruction` in `src/town_cmd.cpp`) and of the house map accessors they use
//! (`src/town_map.h`): construction stages, lifts, cargo generation and the rebuild of old houses. House specs,
//! NewGRF callbacks, the town, clearing and building houses are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::cargo::{TownCargo, TownCargoSink, generate_binomial, generate_original};
use crate::core::random::{Randomizer, chance16i};
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// `BuildingFlag` bits.
const SIZE_1X1: u8 = 1 << 0;
const SIZE_2X1: u8 = 1 << 2;
const SIZE_1X2: u8 = 1 << 3;
const SIZE_2X2: u8 = 1 << 4;
const IS_ANIMATED: u8 = 1 << 5;
const BUILDING_HAS_1_TILE: u8 = SIZE_1X1 | SIZE_2X1 | SIZE_1X2 | SIZE_2X2;
const BUILDING_HAS_2_TILES: u8 = SIZE_2X1 | SIZE_1X2 | SIZE_2X2;
const BUILDING_2_TILES_X: u8 = SIZE_2X1 | SIZE_2X2;
const BUILDING_2_TILES_Y: u8 = SIZE_1X2 | SIZE_2X2;
/// `TOWN_HOUSE_COMPLETED`.
const TOWN_HOUSE_COMPLETED: u8 = 3;
/// `TownExpandMode` bits.
const TEM_BUILDINGS: u8 = 1 << 0;
const TEM_ROADS: u8 = 1 << 1;

/// The properties of the house on a tile (`HouseSpec`).
#[repr(C)]
#[derive(Default)]
pub struct HouseTileInfo {
    /// The house is a NewGRF house (`house_id >= NEW_HOUSE_OFFSET`).
    pub newgrf: bool,
    pub building_flags: u8,
    pub population: u8,
    pub mail_generation: u8,
    pub minimum_life: u8,
    /// The house has the cargo production callback.
    pub produce_callback: bool,
}

/// The town of a house.
#[repr(C)]
pub struct HouseTownInfo {
    pub town: *mut c_void,
    pub xy: u32,
    /// `TownFlag::IsGrowing`.
    pub growing: bool,
    pub time_until_rebuild: *mut u16,
}

/// The settings and C++ parts of the house tile loop.
#[repr(C)]
pub struct TownTileHost {
    /// `_settings_game.economy.town_cargogen_mode` (0 original, 1 bitcount) and `allow_town_roads`.
    pub cargogen_mode: u8,
    pub allow_town_roads: bool,
    /// `TimerGameTick::counter`.
    pub tick_counter: u64,
    /// The cargo produced by the passengers and mail effects.
    pub passengers: *const TownCargo,
    pub n_passengers: usize,
    pub mail: *const TownCargo,
    pub n_mail: usize,
    /// `HouseSpec` of the house on a tile.
    pub house_info: unsafe extern "C" fn(tile: u32, info: *mut HouseTileInfo),
    /// `NewHouseTileLoop`: false when the house is gone.
    pub newgrf_tile_loop: unsafe extern "C" fn(tile: u32) -> bool,
    /// `TriggerHouseAnimation_ConstructionStageChanged`.
    pub construction_stage_changed: unsafe extern "C" fn(tile: u32),
    /// `ChangePopulation` of the town by the population of the house.
    pub completed: unsafe extern "C" fn(tile: u32),
    /// `AddAnimatedTile`.
    pub add_animated: unsafe extern "C" fn(tile: u32),
    /// The town of the house.
    pub town: unsafe extern "C" fn(tile: u32, info: *mut HouseTownInfo),
    /// The cargo production callback of NewGRF houses with the random value; each cargo goes to `sink`.
    pub newgrf_cargo: unsafe extern "C" fn(tile: u32, r: u32, sink: *const TownCargoSink),
    /// `CanDeleteHouse`, `ClearTownHouse` and `TryBuildTownHouse` as the town.
    pub can_delete: unsafe extern "C" fn(tile: u32) -> bool,
    pub clear_house: unsafe extern "C" fn(town: *mut c_void, tile: u32),
    pub try_build_house: unsafe extern "C" fn(town: *mut c_void, tile: u32, modes: u8),
    /// `MarkTileDirtyByTile`.
    pub mark_dirty: unsafe extern "C" fn(tile: u32),
}

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

impl MapState {
    /// `IsHouseCompleted`.
    pub fn is_house_completed(&self, t: TileIndex) -> bool {
        self.base(t).m3 & 0x80 != 0
    }

    /// `IncHouseConstructionTick`: the construction counter and stage, completing the house after the last stage.
    fn inc_house_construction_tick(&mut self, t: TileIndex) {
        let m5 = self.base(t).m5;
        let m5 = (m5 & !0x1F) | (m5.wrapping_add(1) & 0x1F);
        self.base_mut(t).m5 = m5;
        if (m5 >> 3) & 3 == TOWN_HOUSE_COMPLETED {
            self.base_mut(t).m3 |= 0x80;
        }
    }

    /// `GetHouseConstructionTick`.
    fn house_construction_tick(&self, t: TileIndex) -> u8 {
        if self.is_house_completed(t) { 0 } else { self.base(t).m5 & 7 }
    }

    /// `GetHouseAge`.
    fn house_age(&self, t: TileIndex) -> u8 {
        if self.is_house_completed(t) { self.base(t).m5 } else { 0 }
    }
}

/// `AdvanceSingleHouseConstruction`.
fn advance_single(tile: TileIndex, h: &TownTileHost) {
    let m = map();
    // Progress in construction stages.
    m.inc_house_construction_tick(tile);
    if m.house_construction_tick(tile) != 0 {
        return;
    }
    unsafe { (h.construction_stage_changed)(tile) };
    if m.is_house_completed(tile) {
        // Now that construction is complete, add the population of the building to the town.
        unsafe { (h.completed)(tile) };
        // `ResetHouseAge`.
        map().base_mut(tile).m5 = 0;
    }
    unsafe { (h.mark_dirty)(tile) };
}

/// `TileLoop_Town`.
pub fn tile_loop_town(tile: TileIndex, h: &TownTileHost, sink: &TownCargoSink, random: &mut Randomizer) {
    let mut hs = HouseTileInfo::default();
    unsafe { (h.house_info)(tile, &mut hs) };

    // `NewHouseTileLoop` returns false if the house doesn't exist any more.
    if hs.newgrf && !unsafe { (h.newgrf_tile_loop)(tile) } {
        return;
    }

    let m = map();
    if !m.is_house_completed(tile) {
        // Construction is not completed, so advance a construction stage (`AdvanceHouseConstruction`).
        let row = m.size_x;
        let f = hs.building_flags;
        if f & BUILDING_HAS_1_TILE != 0 {
            advance_single(tile, h);
        }
        if f & BUILDING_2_TILES_Y != 0 {
            advance_single(tile + row, h);
        }
        if f & BUILDING_2_TILES_X != 0 {
            advance_single(tile + 1, h);
        }
        if f & SIZE_2X2 != 0 {
            advance_single(tile + row + 1, h);
        }
        return;
    }

    // If the lift has a destination, it is already an animated tile.
    if hs.building_flags & IS_ANIMATED != 0 && !hs.newgrf && m.ext(tile).m7 & 1 == 0 && chance16i(1, 2, random.next()) {
        unsafe { (h.add_animated)(tile) };
    }

    let mut t = HouseTownInfo { town: std::ptr::null_mut(), xy: 0, growing: false, time_until_rebuild: std::ptr::null_mut() };
    unsafe { (h.town)(tile, &mut t) };
    let r = random.next();

    if hs.produce_callback {
        unsafe { (h.newgrf_cargo)(tile, r, sink) };
    } else {
        // SAFETY: the cargo lists of C++.
        let (pax, mail) = unsafe {
            (
                if h.n_passengers == 0 { &[][..] } else { std::slice::from_raw_parts(h.passengers, h.n_passengers) },
                if h.n_mail == 0 { &[][..] } else { std::slice::from_raw_parts(h.mail, h.n_mail) },
            )
        };
        if h.cargogen_mode == 0 {
            // Original (quadratic) cargo generation algorithm.
            generate_original(sink, pax, hs.population, random);
            generate_original(sink, mail, hs.mail_generation, random);
        } else if (h.tick_counter >> 8) & 3 == (tile & 3) as u64 {
            // Binomial distribution per tick, reduced to a quarter using the tile bits to spread it out (the tick
            // counter is incremented by 256 between each call, so its lower 8 bits are ignored).
            generate_binomial(sink, pax, hs.population, random);
            generate_binomial(sink, mail, hs.mail_generation, random);
        }
    }

    // Rebuild old houses of growing towns.
    let m = map();
    if hs.building_flags & BUILDING_HAS_1_TILE != 0 && t.growing && unsafe { (h.can_delete)(tile) } && m.house_age(tile) >= hs.minimum_life && {
        let until = unsafe { &mut *t.time_until_rebuild };
        *until = until.wrapping_sub(1);
        *until == 0
    } {
        unsafe { *t.time_until_rebuild = ((r >> 16) & 0xFF) as u16 + 192 };
        unsafe { (h.clear_house)(t.town, tile) };

        // Rebuild with another house?
        if (r >> 24) & 0xFF >= 12 {
            let mut tile = tile;
            // For multi-tile houses, replace the house closest to the city centre: houses tend to wander away from
            // roads and other houses otherwise. House tiles are always the most north tile; move the new house to
            // the south if it is north of the city centre.
            if hs.building_flags & BUILDING_HAS_2_TILES != 0 {
                let m = map();
                let x = (m.tile_x(t.xy) as i32 - m.tile_x(tile) as i32).clamp(0, 1) as u32;
                let y = (m.tile_y(t.xy) as i32 - m.tile_y(tile) as i32).clamp(0, 1) as u32;
                if hs.building_flags & SIZE_2X2 != 0 {
                    tile += m.tile_xy(x, y);
                } else if hs.building_flags & SIZE_1X2 != 0 {
                    tile += m.tile_xy(0, y);
                } else if hs.building_flags & SIZE_2X1 != 0 {
                    tile += x;
                }
            }
            let modes = TEM_BUILDINGS | if h.allow_town_roads { TEM_ROADS } else { 0 };
            unsafe { (h.try_build_house)(t.town, tile, modes) };
        }
    }
}

/// The C ABI of the house tile loop.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_tile_loop_town(tile: u32, h: *const TownTileHost, sink: *const TownCargoSink, random: *mut Randomizer) {
        unsafe { tile_loop_town(tile, &*h, &*sink, &mut *random) }
    }
}
