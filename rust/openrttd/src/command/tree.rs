/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of planting and removing trees (`src/tree_cmd.cpp`): the tile loop of `CmdPlantTree` and `ClearTile_Trees`.
//! Sub-commands, town ratings, random tree types, planting and the tree limit of the company are C++ callbacks.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use crate::map::MapState;
use crate::map::tile::TileType;
use crate::map::trees::TREE_CACTUS;
use std::ffi::c_void;

/// The error messages of planting trees, translated by C++; 0 is no message.
pub const ERR_TREE_ALREADY_HERE: u8 = 1;
pub const ERR_TREE_PLANT_LIMIT_REACHED: u8 = 2;
pub const ERR_CAN_T_BUILD_ON_WATER: u8 = 3;
pub const ERR_SITE_UNSUITABLE: u8 = 4;
pub const ERR_TREE_WRONG_TERRAIN_FOR_TREE_TYPE: u8 = 5;

/// Tree types: `TREE_RAINFOREST`, `TREE_SUB_TROPICAL`, `TREE_TOYLAND` and `TREE_INVALID`.
const TREE_RAINFOREST: u8 = 0x14;
const TREE_SUB_TROPICAL: u8 = 0x1C;
const TREE_TOYLAND: u8 = 0x20;
const TREE_INVALID: u8 = 0xFF;
/// `TropicZone`.
const TROPIC_NORMAL: u8 = 0;
const TROPIC_DESERT: u8 = 1;
const TROPIC_RAINFOREST: u8 = 2;
/// `ClearGround::Rocks` and `ClearGround::Fields`.
const CLEAR_ROCKS: u8 = 2;
const CLEAR_FIELDS: u8 = 3;
/// `WaterTileType::Coast` and `WaterTileType::CoastRocks`.
const WATER_COAST: u8 = 1;
const WATER_COAST_ROCKS: u8 = 5;

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// The C++ parts of planting trees.
#[repr(C)]
pub struct PlantTreeHost {
    pub ctx: *mut c_void,
    /// `Command<Commands::LandscapeClear>::Do(flags, tile)`, its cost in `cost`.
    pub landscape_clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, cost: *mut i64) -> bool,
    /// Raise the rating of the closest town for planting trees.
    pub town_rating: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// Plant a tree of the given type, random with `TREE_INVALID`, and use the tree limit.
    pub plant: unsafe extern "C" fn(ctx: *mut c_void, tile: u32, tree_type: u8),
    /// Add a tree to a tile with trees and use the tree limit.
    pub add_tree: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
}

/// The parameters of planting trees.
#[repr(C)]
pub struct PlantTree {
    /// The tiles of the area, in the order of its iterator.
    pub tiles: *const u32,
    pub count: u32,
    pub tree_to_plant: u8,
    pub tropic: bool,
    pub editor: bool,
    /// The tree limit of the company.
    pub limit: i32,
    pub execute: bool,
    /// `Company::IsValidID(_current_company)`, outside the editor.
    pub rate_town: bool,
    pub price: i64,
}

/// `CmdPlantTree` after validating the parameters; its expenses are `ExpensesType::Other`.
pub fn plant_tree(p: &PlantTree, h: &PlantTreeHost) -> CmdResult {
    let ctx = h.ctx;
    let tiles = unsafe { std::slice::from_raw_parts(p.tiles, p.count as usize) };
    let mut msg = 0;
    let mut cost: i64 = 0;
    let mut limit = p.limit;
    for &tile in tiles {
        let m = map();
        let tile_type = m.tile_type(tile);
        let water = tile_type == TileType::Water as u8;
        if tile_type == TileType::Trees as u8 {
            // No more space for trees.
            if m.tree_count(tile) == 4 {
                msg = ERR_TREE_ALREADY_HERE;
                continue;
            }
            limit -= 1;
            if limit < 1 {
                msg = ERR_TREE_PLANT_LIMIT_REACHED;
            } else {
                if p.execute {
                    cb!(h.add_tree(ctx, tile));
                }
                // Twice as expensive to add trees to a tile with trees.
                cost = cost.saturating_add(p.price.saturating_mul(2));
            }
        } else if water || tile_type == TileType::Clear as u8 {
            if water {
                let wtt = m.water_tile_type(tile);
                if !(wtt == WATER_COAST || wtt == WATER_COAST_ROCKS) || matches!(m.tile_slope_z(tile).0, 1 | 2 | 4 | 8) {
                    msg = ERR_CAN_T_BUILD_ON_WATER;
                    continue;
                }
            }
            if m.is_bridge_above(tile) {
                msg = ERR_SITE_UNSUITABLE;
                continue;
            }
            // Be a bit picky about which trees go where.
            let tt = p.tree_to_plant;
            if p.tropic && tt != TREE_INVALID {
                let zone = m.tropic_zone(tile);
                if (tt == TREE_CACTUS && zone != TROPIC_DESERT)
                    || ((TREE_RAINFOREST..TREE_CACTUS).contains(&tt) && zone != TROPIC_RAINFOREST && !p.editor)
                    || ((TREE_SUB_TROPICAL..TREE_TOYLAND).contains(&tt) && zone != TROPIC_NORMAL)
                {
                    msg = ERR_TREE_WRONG_TERRAIN_FOR_TREE_TYPE;
                    continue;
                }
            }
            limit -= 1;
            if limit < 1 {
                msg = ERR_TREE_PLANT_LIMIT_REACHED;
            } else {
                // Fields, rocks and coast with rocks are cleared first.
                let needs_clearing = if water { m.water_tile_type(tile) != WATER_COAST } else { matches!(m.clear_ground(tile), CLEAR_FIELDS | CLEAR_ROCKS) };
                if needs_clearing {
                    let mut c = 0;
                    if !cb!(h.landscape_clear(ctx, tile, &mut c)) {
                        return CmdResult::context_error();
                    }
                    cost = cost.saturating_add(c);
                }
                if p.rate_town {
                    cb!(h.town_rating(ctx, tile));
                }
                if p.execute {
                    cb!(h.plant(ctx, tile, tt));
                }
                cost = cost.saturating_add(p.price);
            }
        } else {
            msg = ERR_SITE_UNSUITABLE;
        }
        // No need to check more when the tree limit is used up.
        if limit < 0 {
            break;
        }
    }
    if cost == 0 { CmdResult::error(msg) } else { CmdResult::ok(cost) }
}

/// The C++ parts of removing trees.
#[repr(C)]
pub struct ClearTreesHost {
    pub ctx: *mut c_void,
    /// Lower the rating of the closest town for removing trees.
    pub town_rating: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    /// Clear the tile, to rocks with `DoCommandFlag::ClearToRocks`.
    pub clear: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
}

/// `ClearTile_Trees`.
pub fn clear_trees(tile: u32, rate_town: bool, execute: bool, price: i64, h: &ClearTreesHost) -> CmdResult {
    let ctx = h.ctx;
    if rate_town {
        cb!(h.town_rating(ctx, tile));
    }
    let m = map();
    let mut num = m.tree_count(tile) as i64;
    // Rainforest trees cost more.
    if (TREE_RAINFOREST..TREE_CACTUS).contains(&m.tree_type(tile)) {
        num *= 4;
    }
    if execute {
        cb!(h.clear(ctx, tile));
    }
    CmdResult::ok(price.saturating_mul(num))
}

/// The C ABI of the tree commands.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cmd_plant_tree(p: *const PlantTree, h: *const PlantTreeHost) -> CmdResult {
        unsafe { plant_tree(&*p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_clear_trees(tile: u32, rate_town: bool, execute: bool, price: i64, h: *const ClearTreesHost) -> CmdResult {
        unsafe { clear_trees(tile, rate_town, execute, price, &*h) }
    }
}
