/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the rules of the local authority actions in `src/town_cmd.cpp`: `GetMaskOfTownActions`,
//! `GetTownActionCost`, the place of a statue (`TownActionBuildStatue`), the growth counter of funded buildings
//! (`TownActionFundBuildings`), the outcome of a bribe (`TownActionBribe`) and the arithmetic of
//! `ChangeTownRating`. Commands, news, script events and the stations are C++.

#![allow(clippy::deref_addrof)]

use crate::core::random::{Randomizer, chance16i};
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// `INVALID_TILE`.
const INVALID_TILE: TileIndex = 0xFFFF_FFFF;
/// `RATING_BRIBE_MAXIMUM`.
const RATING_BRIBE_MAXIMUM: i32 = 800;
/// `Ticks::TOWN_GROWTH_TICKS`.
const TOWN_GROWTH_TICKS: i32 = 70;

/// `TownAction`.
const ACTION_ROAD_REBUILD: usize = 3;
const ACTION_BUILD_STATUE: usize = 4;
const ACTION_FUND_BUILDINGS: usize = 5;
const ACTION_BUY_RIGHTS: usize = 6;
const ACTION_BRIBE: usize = 7;

/// `GetTownActionCost`: the cost factors of the actions.
pub const ACTION_COSTS: [u8; 8] = [2, 4, 9, 35, 48, 53, 117, 175];

/// What decides which actions a company can perform in a town.
#[repr(C)]
pub struct ActionInput {
    /// The company is the spectator.
    pub spectator: bool,
    /// `_settings_game.economy.bribe`, `exclusive_rights`, `fund_buildings` and `fund_roads`.
    pub bribe: bool,
    pub exclusive_rights: bool,
    pub fund_buildings: bool,
    pub fund_roads: bool,
    /// `Town::unwanted` and `ratings` of the company, its statue in the town.
    pub unwanted: u8,
    pub rating: i16,
    pub has_statue: bool,
    /// `Town::exclusivity` and `exclusive_counter`.
    pub exclusivity: u8,
    pub exclusive_counter: u8,
    /// `_current_company`.
    pub current_company: u8,
    /// `GetAvailableMoney` of the company and `_price[Price::TownAction]`.
    pub available_money: i64,
    pub price: i64,
}

/// `GetMaskOfTownActions`: the actions the company can perform, a bit per `TownAction`.
pub fn action_mask(i: &ActionInput) -> u8 {
    let mut buttons = 0;
    // Spectators and unwanted have no options.
    if i.spectator || (i.bribe && i.unwanted != 0) {
        return 0;
    }
    for (cur, &cost) in ACTION_COSTS.iter().enumerate() {
        // Is the company prohibited from bribing? It can bribe if another company has exclusive transport rights,
        // or if its rating is below the maximum.
        if cur == ACTION_BRIBE {
            if !i.bribe {
                continue;
            }
            if i.rating as i32 >= RATING_BRIBE_MAXIMUM && (i.exclusivity == i.current_company || i.exclusive_counter == 0) {
                continue;
            }
        }
        if cur == ACTION_BUY_RIGHTS && (!i.exclusive_rights || i.exclusive_counter != 0) {
            continue;
        }
        if cur == ACTION_FUND_BUILDINGS && !i.fund_buildings {
            continue;
        }
        if cur == ACTION_ROAD_REBUILD && !i.fund_roads {
            continue;
        }
        if cur == ACTION_BUILD_STATUE && i.has_statue {
            continue;
        }
        if i.available_money >= (cost as i64).saturating_mul(i.price) >> 8 {
            buttons |= 1 << cur;
        }
    }
    buttons
}

/// The growth counter after funding buildings: build a house soon, with a small delay so that the funding
/// shows before the first house.
pub fn fund_grow_counter(grow_counter: u16, growth_rate: u16) -> u16 {
    let delay = 2 * TOWN_GROWTH_TICKS - (growth_rate as i32 - grow_counter as i32) % TOWN_GROWTH_TICKS;
    grow_counter.min(delay as u16)
}

/// Whether a bribe is found out (`Chance16(1, 14)`).
pub fn bribe_fails(random: &mut Randomizer) -> bool {
    chance16i(1, 14, random.next())
}

/// The new rating of `ChangeTownRating`: move by `add`, without passing `max`.
pub fn change_rating(rating: i32, add: i32, max: i32) -> i32 {
    let mut rating = rating;
    if add < 0 {
        if rating > max {
            rating = (rating + add).max(max);
        }
    } else if rating < max {
        rating = (rating + add).min(max);
    }
    rating
}

/// `TownActionBuildStatue`: the place of the statue among the tiles around the town centre (in the spiral order,
/// `SpiralTileSequence(xy, 9)`), preferring open space, then a house of the centre; `INVALID_TILE` when none.
/// `can_clear` tells whether a tile can be cleared (`CheckClearTile`); `ctx` is only passed back to it.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn statue_position(tiles: &[TileIndex], ctx: *mut c_void, can_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool) -> TileIndex {
    // Number of tiles in the center of the city, where houses are protected.
    const STATUE_NUMBER_INNER_TILES: usize = 25;
    // SAFETY: the map is only touched from the game loop thread.
    let m: &MapState = unsafe { &*(&raw const crate::map::rttd_map) };
    let check = |t: TileIndex| unsafe { can_clear(ctx, t) };

    let mut best = INVALID_TILE;
    for (k, &tile) in tiles.iter().enumerate() {
        let tile_count = k + 1;
        // Statues can be built on slopes, just like houses. Only steep slopes are a no go, as is under bridges.
        if m.tile_slope_z(tile).0 & 0x10 != 0 || m.is_bridge_above(tile) {
            continue;
        }
        // A clear-able open space is always preferred.
        if (m.is_tile_type(tile, TileType::Clear) || m.is_tile_type(tile, TileType::Trees)) && check(tile) {
            best = tile;
            break;
        }
        let house = m.is_tile_type(tile, TileType::House);
        // Searching inside the inner circle.
        if tile_count <= STATUE_NUMBER_INNER_TILES {
            // Save first house in inner circle.
            if house && best == INVALID_TILE && check(tile) {
                best = tile;
            }
            // If we have reached the end of the inner circle, and have a saved house, terminate the search.
            if tile_count == STATUE_NUMBER_INNER_TILES && best != INVALID_TILE {
                break;
            }
        }
        // Searching outside the circle, just pick the first possible spot.
        if !house || !check(tile) {
            continue;
        }
        best = tile;
        break;
    }
    best
}

/// The C ABI of the local authority actions.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_action_mask(i: *const ActionInput) -> u8 {
        action_mask(unsafe { &*i })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_town_action_cost(action: u8) -> u8 {
        ACTION_COSTS[action as usize]
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_town_fund_grow_counter(grow_counter: u16, growth_rate: u16) -> u16 {
        fund_grow_counter(grow_counter, growth_rate)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_bribe_fails(random: *mut Randomizer) -> bool {
        bribe_fails(unsafe { &mut *random })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_town_change_rating(rating: i32, add: i32, max: i32) -> i32 {
        change_rating(rating, add, max)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_statue_position(
        tiles: *const u32,
        n: usize,
        ctx: *mut c_void,
        can_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32) -> bool,
    ) -> u32 {
        let tiles = if n == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(tiles, n) } };
        statue_position(tiles, ctx, can_clear)
    }
}
