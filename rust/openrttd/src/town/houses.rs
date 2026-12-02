/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the house placement of `src/town_cmd.cpp` (`TryBuildTownHouse`, `GetTownRadiusGroup` and the checks of
//! the house footprints and the town layout): choosing a house by probability among those allowed in the zone,
//! climate and year, and finding where a multi-tile house fits. The house specs, the NewGRF construction callback
//! and building the house are C++ callbacks.

use super::growth::{add_diagdir, map, random, random_range, reverse_diagdir, road_types_allow_house_here, tile_slope};
use crate::map::TileIndex;
use std::ffi::c_void;

/// `BuildingFlag` bits.
const BF_NOT_SLOPED: u8 = 1 << 1;
const BF_SIZE_2X1: u8 = 1 << 2;
const BF_SIZE_1X2: u8 = 1 << 3;
const BF_SIZE_2X2: u8 = 1 << 4;
const BF_IS_CHURCH: u8 = 1 << 6;
const BF_IS_STADIUM: u8 = 1 << 7;
/// `TownFlag` bits.
const TF_HAS_CHURCH: u8 = 1 << 1;
const TF_HAS_STADIUM: u8 = 1 << 2;
/// `TownExpandMode` bits.
use super::growth::{TEM_BUILDINGS, TEM_ROADS};
/// `HouseZone` values: the town zones 0-4 and the climates.
const HZ_TOWN_CENTRE: u16 = 4;
const HZ_TOWN_EDGE: u16 = 0;
const HZ_SUBARCTIC_ABOVE_SNOW: u16 = 11;
const HZ_TEMPERATE: u16 = 12;
const HZ_SUBARCTIC_BELOW_SNOW: u16 = 13;
const HZ_SUBTROPIC: u16 = 14;
const HZ_TOYLAND: u16 = 15;
/// `TownLayout` values of the grids.
const TL_2X2_GRID: u8 = 2;
const TL_3X3_GRID: u8 = 3;
/// `GameMode::Editor`.
const GM_EDITOR: u8 = 2;
const SLOPE_FLAT: u8 = 0;
const SLOPE_STEEP: u8 = 0x10;
/// `DiagDirection` values.
const DIAGDIR_SE: u8 = 1;
const DIAGDIR_SW: u8 = 2;
const DIAGDIR_END: u8 = 4;

/// The properties of a house spec used to choose houses.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HouseInfo {
    pub min_year: i32,
    pub max_year: i32,
    /// `HouseZones`.
    pub availability: u16,
    /// `BuildingFlags`.
    pub building_flags: u8,
    pub probability: u8,
    pub enabled: bool,
    /// `grf_prop.override_id != INVALID_HOUSE_ID`.
    pub overridden: bool,
    /// `HouseExtraFlag::BuildingIsHistorical`.
    pub historical: bool,
    /// `HouseCallbackMask::AllowConstruction`.
    pub allow_construction_callback: bool,
}

/// What the house placement needs from C++, set once at start-up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HouseHost {
    /// `HouseSpec::Specs().size()`.
    pub num_houses: unsafe extern "C" fn() -> u32,
    pub house_info: unsafe extern "C" fn(house: u16) -> HouseInfo,
    /// Whether the building counter of the house (its class, or the house without class) of a town is full.
    pub counter_full: unsafe extern "C" fn(town: *mut c_void, house: u16) -> bool,
    /// The NewGRF construction callback: whether the house may be built.
    pub allow_construction: unsafe extern "C" fn(town: *mut c_void, house: u16, tile: u32, random_bits: u8) -> bool,
    /// `BuildTownHouse(t, tile, hs, house, random_bits, false, false)`.
    pub build_house: unsafe extern "C" fn(town: *mut c_void, tile: u32, house: u16, random_bits: u8),
    /// Test `Command<Commands::LandscapeClear>` with `Auto` and `NoWater`.
    pub landscape_clear_test: unsafe extern "C" fn(tile: u32) -> bool,
    /// `HighestSnowLine`.
    pub highest_snow_line: unsafe extern "C" fn() -> u8,
    /// `_settings_game.game_creation.landscape`.
    pub landscape: *const u8,
    /// `TimerGameCalendar::year`.
    pub calendar_year: *const i32,
    /// `_generating_world`.
    pub generating_world: *const bool,
    /// `_game_mode`.
    pub game_mode: *const u8,
}

/// The town a house is built for.
#[repr(C)]
pub struct HouseTown {
    pub town: *mut c_void,
    /// `Town::flags`, updated for churches and stadiums.
    pub flags: *mut u8,
    pub squared_town_zone_radius: [u32; 5],
    pub xy: u32,
    pub layout: u8,
    pub fund_buildings_months: u8,
}

static mut HOST: Option<HouseHost> = None;

fn host() -> &'static HouseHost {
    // SAFETY: written once at start-up, before the game runs.
    unsafe { (*(&raw const HOST)).as_ref().expect("house host not initialised") }
}

macro_rules! call {
    ($f:ident($($a:expr),*)) => {
        unsafe { (host().$f)($($a),*) }
    };
}

/// `GetTownRadiusGroup`: the town zone of a tile.
pub fn town_radius_group(t: &HouseTown, tile: TileIndex) -> u16 {
    let dist = map().distance_square(tile, t.xy);
    if t.fund_buildings_months != 0 && dist <= 25 {
        return HZ_TOWN_CENTRE;
    }
    let mut smallest = HZ_TOWN_EDGE;
    for (i, &r) in t.squared_town_zone_radius.iter().enumerate() {
        if dist < r {
            smallest = i as u16;
        }
    }
    smallest
}

/// The vector from a tile to downtown (`TileIndexToTileIndexDiffC(t->xy, tile)`).
fn grid_pos(t: &HouseTown, tile: TileIndex) -> (i32, i32) {
    let m = map();
    let x = m.tile_x(t.xy).wrapping_sub(m.tile_x(tile)) as i16 as i32;
    let y = m.tile_y(t.xy).wrapping_sub(m.tile_y(tile)) as i16 as i32;
    (x, y)
}

/// `TownLayoutAllowsHouseHere`: houses are not built on the roads of the grids.
fn layout_allows_house_here(t: &HouseTown, tile: TileIndex, modes: u8) -> bool {
    if modes & TEM_BUILDINGS == 0 {
        return false;
    }
    // Anywhere when no roads are built.
    if modes & TEM_ROADS == 0 {
        return true;
    }
    let (x, y) = grid_pos(t, tile);
    match t.layout {
        TL_2X2_GRID => x % 3 != 0 && y % 3 != 0,
        TL_3X3_GRID => x % 4 != 0 && y % 4 != 0,
        _ => true,
    }
}

/// `TownLayoutAllows2x2HouseHere`.
fn layout_allows_2x2_house_here(t: &HouseTown, tile: TileIndex, modes: u8) -> bool {
    if modes & TEM_BUILDINGS == 0 {
        return false;
    }
    if modes & TEM_ROADS == 0 {
        return true;
    }
    // Positive offsets are towards the north.
    let (x, y) = grid_pos(t, tile);
    match t.layout {
        TL_2X2_GRID => {
            let (x, y) = ((x % 3) as i16, (y % 3) as i16);
            (x == 2 || x == -1) && (y == 2 || y == -1)
        }
        TL_3X3_GRID => (x & 3) >= 2 && (y & 3) >= 2,
        _ => true,
    }
}

/// `CanBuildHouseHere`: slope, roads around, bridges and clearing the land allow a house.
fn can_build_house_here(tile: TileIndex, noslope: bool) -> bool {
    let slope = tile_slope(tile);
    if (noslope && slope != SLOPE_FLAT) || slope & SLOPE_STEEP != 0 {
        return false;
    }
    if !road_types_allow_house_here(tile) {
        return false;
    }
    if map().is_bridge_above(tile) {
        return false;
    }
    call!(landscape_clear_test(tile))
}

/// `CheckBuildHouseSameZ`: a house part with foundations flattened to the given height.
fn check_build_house_same_z(tile: TileIndex, z: i32, noslope: bool) -> bool {
    can_build_house_here(tile, noslope) && map().tile_max_z(tile) == z
}

/// `CheckFree2x2Area`.
fn check_free_2x2_area(mut tile: TileIndex, z: i32, noslope: bool) -> bool {
    if !check_build_house_same_z(tile, z, noslope) {
        return false;
    }
    for d in DIAGDIR_SE..DIAGDIR_END {
        tile = add_diagdir(tile, d);
        if !check_build_house_same_z(tile, z, noslope) {
            return false;
        }
    }
    true
}

/// `CheckTownBuild2House`: a 2x1 or 1x2 house on this tile and the next one in either direction.
fn check_build_2_house(tile: &mut TileIndex, t: &HouseTown, maxz: i32, noslope: bool, second: u8, modes: u8) -> bool {
    let tile2 = add_diagdir(*tile, second);
    if layout_allows_house_here(t, tile2, modes) && check_build_house_same_z(tile2, maxz, noslope) {
        return true;
    }
    let tile2 = add_diagdir(*tile, reverse_diagdir(second));
    if layout_allows_house_here(t, tile2, modes) && check_build_house_same_z(tile2, maxz, noslope) {
        *tile = tile2;
        return true;
    }
    false
}

/// `CheckTownBuild2x2House`: the four 2x2 positions covering this tile, clockwise.
fn check_build_2x2_house(tile: &mut TileIndex, t: &HouseTown, maxz: i32, noslope: bool, modes: u8) -> bool {
    let mut tile2 = *tile;
    let mut d = DIAGDIR_SE;
    loop {
        if layout_allows_2x2_house_here(t, tile2, modes) && check_free_2x2_area(tile2, maxz, noslope) {
            *tile = tile2;
            return true;
        }
        if d == DIAGDIR_END {
            return false;
        }
        tile2 = add_diagdir(tile2, reverse_diagdir(d));
        d += 1;
    }
}

/// `TryBuildTownHouse`: build a random house allowed on this tile; false when none can be built.
pub fn try_build_town_house(t: &HouseTown, mut tile: TileIndex, modes: u8) -> bool {
    if !layout_allows_house_here(t, tile, modes) {
        return false;
    }
    if !can_build_house_here(tile, false) {
        return false;
    }

    let m = map();
    let slope = tile_slope(tile);
    let maxz = m.tile_max_z(tile);

    // The zone of the tile and the climate, to compare with the availability of the houses.
    let mut zones: u16 = 1 << town_radius_group(t, tile);
    zones |= 1
        << match unsafe { *host().landscape } {
            0 => HZ_TEMPERATE,
            1 => {
                if maxz > call!(highest_snow_line()) as i32 {
                    HZ_SUBARCTIC_ABOVE_SNOW
                } else {
                    HZ_SUBARCTIC_BELOW_SNOW
                }
            }
            2 => HZ_SUBTROPIC,
            _ => HZ_TOYLAND,
        };

    // All houses that could be built.
    let mut probs: Vec<(u16, u32)> = Vec::new();
    let mut probability_max: u32 = 0;
    for house in 0..call!(num_houses()) as u16 {
        let hs = call!(house_info(house));
        if hs.availability & zones != zones || !hs.enabled || hs.overridden {
            continue;
        }
        // Don't let the building counters overflow.
        if call!(counter_full(t.town, house)) {
            continue;
        }
        probability_max += hs.probability as u32;
        probs.push((house, hs.probability as u32));
    }

    let base_tile = tile;
    // SAFETY: pointers to live C++ globals.
    let (generating_world, editor, year) = unsafe { (*host().generating_world, *host().game_mode == GM_EDITOR, *host().calendar_year) };

    while probability_max > 0 {
        // A multi-tile house may have moved the tile; start from the base tile again.
        tile = base_tile;

        let mut r = random_range(probability_max);
        let mut i = 0;
        while i < probs.len() {
            if probs[i].1 > r {
                break;
            }
            r -= probs[i].1;
            i += 1;
        }
        let house = probs[i].0;
        probability_max -= probs[i].1;
        // Remove the tested house.
        probs.swap_remove(i);

        let hs = call!(house_info(house));
        if !generating_world && !editor && hs.historical {
            continue;
        }
        if year < hs.min_year || year > hs.max_year {
            continue;
        }

        // Houses there can be only one of.
        let oneof = if hs.building_flags & BF_IS_CHURCH != 0 {
            TF_HAS_CHURCH
        } else if hs.building_flags & BF_IS_STADIUM != 0 {
            TF_HAS_STADIUM
        } else {
            0
        };
        // SAFETY: points into the C++ town.
        if unsafe { *t.flags } & oneof != 0 {
            continue;
        }

        let noslope = hs.building_flags & BF_NOT_SLOPED != 0;
        if noslope && slope != SLOPE_FLAT {
            continue;
        }

        let fits = if hs.building_flags & BF_SIZE_2X2 != 0 {
            check_build_2x2_house(&mut tile, t, maxz, noslope, modes)
        } else if hs.building_flags & BF_SIZE_2X1 != 0 {
            check_build_2_house(&mut tile, t, maxz, noslope, DIAGDIR_SW, modes)
        } else if hs.building_flags & BF_SIZE_1X2 != 0 {
            check_build_2_house(&mut tile, t, maxz, noslope, DIAGDIR_SE, modes)
        } else {
            // The 1x1 checks are already done.
            true
        };
        if !fits {
            continue;
        }

        let random_bits = random() as u8;
        if hs.allow_construction_callback && !call!(allow_construction(t.town, house, tile, random_bits)) {
            continue;
        }

        unsafe { *t.flags |= oneof };
        call!(build_house(t.town, tile, house, random_bits));
        return true;
    }
    false
}

/// The C ABI of the house placement.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// Install the C++ callbacks of the house placement.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_town_houses_init(h: HouseHost) {
        unsafe { *(&raw mut HOST) = Some(h) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_try_build_house(t: *const HouseTown, tile: u32, modes: u8) -> bool {
        try_build_town_house(unsafe { &*t }, tile, modes)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_radius_group(t: *const HouseTown, tile: u32) -> u16 {
        town_radius_group(unsafe { &*t }, tile)
    }
}
