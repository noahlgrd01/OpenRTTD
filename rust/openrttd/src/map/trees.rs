/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/tree_map.h` and of the tile loop of tree tiles in `src/tree_cmd.cpp` (ground under trees,
//! growth, spreading and death).

use super::clear::{ground, landscape};
use super::tile::{OWNER_NONE, TileType, slope, tropic_zone, water_class};
use super::{MapState, TileIndex};
use crate::core::random::{Randomizer, chance16i, scale_to_limit};

/// Ground under trees (`TreeGround`).
pub mod tree_ground {
    pub const GRASS: u8 = 0;
    pub const ROUGH: u8 = 1;
    pub const SNOW_OR_DESERT: u8 = 2;
    pub const SHORE: u8 = 3;
    pub const ROUGH_SNOW: u8 = 4;
}

/// Growth stages (`TreeGrowthStage`).
pub mod growth {
    pub const GROWING_1: u8 = 0;
    pub const GROWN: u8 = 3;
    pub const DEAD: u8 = 6;
}

/// `TREE_CACTUS`.
pub const TREE_CACTUS: u8 = 0x1B;

/// `ExtraTreePlacement`.
pub mod extra_tree_placement {
    pub const NO_SPREAD: u8 = 0;
    pub const SPREAD_RAINFOREST: u8 = 1;
    pub const SPREAD_ALL: u8 = 2;
    pub const NO_GROWTH_NO_SPREAD: u8 = 3;
}

/// `WaterTileType::Coast`.
const WATER_TILE_COAST: u8 = 1;

/// Offsets of the neighbour in each direction N, NE, E, SE, S, SW, W, NW (`_tileoffs_by_dir`).
const DIR_OFFSETS: [(i32, i32); 8] = [(-1, -1), (-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1)];

impl MapState {
    /// `GetTreeType`.
    pub fn tree_type(&self, t: TileIndex) -> u8 {
        self.base(t).m3
    }

    /// `GetTreeGround`.
    pub fn tree_ground(&self, t: TileIndex) -> u8 {
        ((self.base(t).m2 >> 6) & 7) as u8
    }

    /// `GetTreeDensity`.
    pub fn tree_density(&self, t: TileIndex) -> u8 {
        ((self.base(t).m2 >> 4) & 3) as u8
    }

    /// `SetWaterClass` (`SB(m1, 5, 2, wc)`).
    pub fn set_water_class(&mut self, t: TileIndex, wc: u8) {
        let m1 = &mut self.base_mut(t).m1;
        *m1 = (*m1 & !(3 << 5)) | ((wc & 3) << 5);
    }

    /// `SetTreeGroundDensity`.
    pub fn set_tree_ground_density(&mut self, t: TileIndex, g: u8, d: u8) {
        let m2 = &mut self.base_mut(t).m2;
        *m2 = (*m2 & !(3 << 4)) | (((d & 3) as u16) << 4);
        *m2 = (*m2 & !(7 << 6)) | (((g & 7) as u16) << 6);
        self.set_water_class(t, if g == tree_ground::SHORE { water_class::SEA } else { water_class::INVALID });
    }

    /// `GetTreeCount`.
    pub fn tree_count(&self, t: TileIndex) -> u8 {
        (self.base(t).m5 >> 6) + 1
    }

    /// `AddTreeCount`.
    pub fn add_tree_count(&mut self, t: TileIndex, c: i32) {
        let m5 = &mut self.base_mut(t).m5;
        *m5 = (*m5 as i32 + (c << 6)) as u8;
    }

    /// `GetTreeGrowth`.
    pub fn tree_growth(&self, t: TileIndex) -> u8 {
        self.base(t).m5 & 7
    }

    /// `AddTreeGrowth`.
    pub fn add_tree_growth(&mut self, t: TileIndex, a: i32) {
        let m5 = &mut self.base_mut(t).m5;
        *m5 = (*m5 as i32 + a) as u8;
    }

    /// `SetTreeGrowth`.
    pub fn set_tree_growth(&mut self, t: TileIndex, g: u8) {
        let m5 = &mut self.base_mut(t).m5;
        *m5 = (*m5 & !7) | (g & 7);
    }

    /// `MakeTree`.
    pub fn make_tree(&mut self, t: TileIndex, tree_type: u8, count: u8, growth: u8, g: u8, density: u8) {
        let b = self.base_mut(t);
        b.type_ = (b.type_ & 0x0F) | ((TileType::Trees as u8) << 4);
        b.m1 = (b.m1 & !0x1F) | OWNER_NONE;
        self.set_water_class(t, if g == tree_ground::SHORE { water_class::SEA } else { water_class::INVALID });
        let b = self.base_mut(t);
        b.m2 = ((g as u16) << 6) | ((density as u16) << 4);
        b.m3 = tree_type;
        b.m4 = 0;
        b.m5 = (count << 6) | growth;
        let e = self.ext_mut(t);
        e.m6 &= 0x03;
        e.m7 = 0;
        e.m8 = 0;
    }

    /// `IsBridgeAbove`.
    pub fn is_bridge_above(&self, t: TileIndex) -> bool {
        (self.base(t).type_ >> 2) & 3 != 0
    }

    /// `GetWaterTileType`.
    pub fn water_tile_type(&self, t: TileIndex) -> u8 {
        (self.base(t).m5 >> 4) & 0xF
    }

    /// Neighbour in a `Direction`, wrapping like the C++ unsigned arithmetic.
    fn tile_add_dir(&self, t: TileIndex, dir: usize) -> TileIndex {
        let (dx, dy) = DIR_OFFSETS[dir];
        t.wrapping_add((dy * self.size_x as i32 + dx) as u32)
    }

    /// `CanPlantTreesOnTile`: clear ground without farms or rocks, or plain coast.
    pub fn can_plant_trees_on_tile(&self, t: TileIndex, allow_desert: bool) -> bool {
        if t >= self.size {
            return false;
        }
        match TileType::from_bits(self.tile_type(t)) {
            // Consistency with normal rocky tiles: coast with rocks is not eligible for trees.
            Some(TileType::Water) => {
                !self.is_bridge_above(t) && self.water_tile_type(t) == WATER_TILE_COAST && !is_slope_with_one_corner_raised(self.tile_slope_z(t).0)
            }
            Some(TileType::Clear) => {
                let g = self.clear_ground(t);
                !self.is_bridge_above(t) && g != ground::FIELDS && g != ground::ROCKS && (allow_desert || g != ground::DESERT)
            }
            _ => false,
        }
    }
}

/// `IsSlopeWithOneCornerRaised`.
fn is_slope_with_one_corner_raised(s: u8) -> bool {
    matches!(s, slope::W | slope::S | slope::E | slope::N)
}

/// What the tree tile loop needs from the rest of the game; layout identical to `RttdTreeLoopEnv` in
/// tree_cmd.cpp.
#[repr(C)]
pub struct TreeLoopEnv {
    /// `LandscapeType` of the game.
    pub landscape: u8,
    /// `ExtraTreePlacement` setting.
    pub extra_tree_placement: u8,
    /// Ambient sounds are enabled (client setting; only decides whether the sound callback is called).
    pub ambient_sounds: bool,
    /// The NewGRF ambient sound callback is enabled (\`HasGrfMiscBit(GrfMiscBit::AmbientSoundCallback)\`);
    /// \`ambient_sound\` is only called then. It uses the game random generator.
    pub ambient_sound_callback: bool,
    /// `TimerGameTick::counter`.
    pub tick_counter: u64,
    /// The game random generator (`_random`).
    pub random: *mut Randomizer,
    /// `GetSnowLine`.
    pub snow_line: extern "C" fn() -> u8,
    /// `MarkTileDirtyByTile`.
    pub mark_dirty: extern "C" fn(TileIndex),
    /// `TileLoop_Water` (trees on shores also flood).
    pub tile_loop_water: extern "C" fn(TileIndex),
    /// `AmbientSoundEffect`.
    pub ambient_sound: extern "C" fn(TileIndex),
    /// Play a tree ambient sound: `kind` 0 = rainforest (`variant` 0..3), 1 = arctic snow (`variant` 0..1).
    pub play_sound: extern "C" fn(kind: u8, variant: u8, TileIndex),
    /// `ClearNeighbourNonFloodingStates`.
    pub clear_neighbour_non_flooding_states: extern "C" fn(TileIndex),
    /// `MakeShore`.
    pub make_shore: extern "C" fn(TileIndex),
}

impl TreeLoopEnv {
    fn random(&self) -> u32 {
        // SAFETY: the C++ side passes its live `_random`.
        unsafe { (*self.random).next() }
    }
}

/// `PlantTreesOnTile`: create a tree tile, keeping the ground type and density.
fn plant_trees_on_tile(m: &mut MapState, env: &TreeLoopEnv, t: TileIndex, tree_type: u8, count: u8, growth: u8) {
    debug_assert!(m.can_plant_trees_on_tile(t, true));
    let mut density = 3;
    let g = match TileType::from_bits(m.tile_type(t)) {
        Some(TileType::Water) => {
            (env.clear_neighbour_non_flooding_states)(t);
            tree_ground::SHORE
        }
        Some(TileType::Clear) => {
            let cg = m.clear_ground(t);
            let g = if m.is_snow_tile(t) {
                if cg == ground::ROUGH { tree_ground::ROUGH_SNOW } else { tree_ground::SNOW_OR_DESERT }
            } else {
                match cg {
                    ground::GRASS => tree_ground::GRASS,
                    ground::ROUGH => tree_ground::ROUGH,
                    _ => tree_ground::SNOW_OR_DESERT,
                }
            };
            if cg != ground::ROUGH {
                density = m.clear_density(t);
            }
            g
        }
        _ => unreachable!("trees can only be planted on clear and coast tiles"),
    };
    m.make_tree(t, tree_type, count, growth, g, density);
}

/// `TileLoopTreesDesert`.
fn tile_loop_desert(m: &mut MapState, env: &TreeLoopEnv, t: TileIndex) {
    match m.tropic_zone(t) {
        tropic_zone::DESERT => {
            if m.tree_ground(t) != tree_ground::SNOW_OR_DESERT {
                m.set_tree_ground_density(t, tree_ground::SNOW_OR_DESERT, 3);
                (env.mark_dirty)(t);
            }
        }
        tropic_zone::RAINFOREST => {
            let r = env.random();
            if chance16i(1, 200, r) && env.ambient_sounds {
                (env.play_sound)(0, ((r >> 16) & 3) as u8, t);
            }
        }
        _ => {}
    }
}

/// `TileLoopTreesAlps`.
fn tile_loop_alps(m: &mut MapState, env: &TreeLoopEnv, t: TileIndex) {
    let k = m.tile_z(t) - (env.snow_line)() as i32 + 1;
    let g = m.tree_ground(t);
    if k < 0 {
        match g {
            tree_ground::SNOW_OR_DESERT => m.set_tree_ground_density(t, tree_ground::GRASS, 3),
            tree_ground::ROUGH_SNOW => m.set_tree_ground_density(t, tree_ground::ROUGH, 3),
            _ => return,
        }
    } else {
        let density = (k as u32).min(3) as u8;
        if g != tree_ground::SNOW_OR_DESERT && g != tree_ground::ROUGH_SNOW {
            let tg = if g == tree_ground::ROUGH { tree_ground::ROUGH_SNOW } else { tree_ground::SNOW_OR_DESERT };
            m.set_tree_ground_density(t, tg, density);
        } else if m.tree_density(t) != density {
            m.set_tree_ground_density(t, g, density);
        } else {
            if m.tree_density(t) == 3 {
                let r = env.random();
                if chance16i(1, 200, r) && env.ambient_sounds {
                    (env.play_sound)(1, (r >> 31) as u8, t);
                }
            }
            return;
        }
    }
    (env.mark_dirty)(t);
}

/// `TreesOnTileCanSpread`: trees allowed to spread are also allowed to die.
fn trees_can_spread(m: &MapState, env: &TreeLoopEnv, t: TileIndex) -> bool {
    use extra_tree_placement::*;
    if env.landscape == landscape::TROPIC {
        return match m.tropic_zone(t) {
            // Cacti never spread.
            tropic_zone::DESERT => false,
            tropic_zone::RAINFOREST => env.extra_tree_placement == SPREAD_ALL || env.extra_tree_placement == SPREAD_RAINFOREST,
            _ => env.extra_tree_placement == SPREAD_ALL,
        };
    }
    env.extra_tree_placement == SPREAD_ALL
}

/// `TileLoop_Trees`.
pub fn tile_loop_trees(m: &mut MapState, env: &TreeLoopEnv, mut t: TileIndex) {
    if m.tree_ground(t) == tree_ground::SHORE {
        (env.tile_loop_water)(t);
    } else {
        match env.landscape {
            landscape::TROPIC => tile_loop_desert(m, env, t),
            landscape::ARCTIC => tile_loop_alps(m, env, t),
            _ => {}
        }
    }

    if env.ambient_sound_callback {
        (env.ambient_sound)(t);
    }

    // The tick counter grows by 256 between two calls; a simple hash spreads the updates over the map.
    let cycle = (11u32.wrapping_mul(m.tile_x(t))).wrapping_add(9u32.wrapping_mul(m.tile_y(t))).wrapping_add((env.tick_counter >> 8) as u32);

    // Grass under trees grows every 8th call, like on clear tiles.
    if cycle & 7 == 7 && m.tree_ground(t) == tree_ground::GRASS {
        let density = m.tree_density(t);
        if density < 3 {
            m.set_tree_ground_density(t, tree_ground::GRASS, density + 1);
            (env.mark_dirty)(t);
        }
    }

    if env.extra_tree_placement == extra_tree_placement::NO_GROWTH_NO_SPREAD {
        return;
    }

    // How many tile updates happen for one tree update.
    const TREE_UPDATE_FREQUENCY: u32 = 16;
    if cycle % TREE_UPDATE_FREQUENCY != TREE_UPDATE_FREQUENCY - 1 {
        return;
    }

    match m.tree_growth(t) {
        growth::GROWN => {
            if env.landscape == landscape::TROPIC && m.tree_type(t) != TREE_CACTUS && m.tropic_zone(t) == tropic_zone::DESERT {
                m.add_tree_growth(t, 1);
            } else {
                let action = env.random() & 7;
                let mut spread_to_neighbour = false;
                match action {
                    // Start dying.
                    0 => m.add_tree_growth(t, 1),
                    // Add a tree on this tile, or else fall through to planting a neighbour.
                    1 => {
                        if m.tree_count(t) < 4 && trees_can_spread(m, env, t) {
                            m.add_tree_count(t, 1);
                            m.set_tree_growth(t, growth::GROWING_1);
                        } else {
                            spread_to_neighbour = true;
                        }
                    }
                    2 => spread_to_neighbour = true,
                    _ => return,
                }
                if spread_to_neighbour {
                    if !trees_can_spread(m, env, t) {
                        (env.mark_dirty)(t);
                        return;
                    }
                    let tree_type = m.tree_type(t);
                    let dir = scale_to_limit(env.random(), 8) as usize;
                    t = m.tile_add_dir(t, dir);

                    if !m.can_plant_trees_on_tile(t, false) {
                        return;
                    }
                    // Do not plant trees if the ground was freshly cleared.
                    if m.is_tile_type(t, TileType::Clear) && m.clear_ground(t) == ground::GRASS && !m.is_snow_tile(t) && m.clear_density(t) != 3 {
                        return;
                    }
                    plant_trees_on_tile(m, env, t, tree_type, 0, growth::GROWING_1);
                }
            }
        }
        growth::DEAD => {
            if !trees_can_spread(m, env, t) {
                // Trees cannot spread: plant a new one to prevent deforestation.
                m.set_tree_growth(t, growth::GROWING_1);
            } else if m.tree_count(t) > 1 {
                m.add_tree_count(t, -1);
                m.set_tree_growth(t, growth::GROWN);
            } else {
                // Just one tree: the tile becomes clear again.
                match m.tree_ground(t) {
                    tree_ground::SHORE => (env.make_shore)(t),
                    tree_ground::GRASS => {
                        let d = m.tree_density(t);
                        m.make_clear(t, ground::GRASS, d);
                    }
                    tree_ground::ROUGH => m.make_clear(t, ground::ROUGH, 3),
                    tree_ground::ROUGH_SNOW => {
                        let d = m.tree_density(t);
                        m.make_clear(t, ground::ROUGH, 3);
                        m.make_snow(t, d);
                    }
                    // Snow or desert.
                    _ => {
                        if env.landscape == landscape::TROPIC {
                            let d = m.tree_density(t);
                            m.make_clear(t, ground::DESERT, d);
                        } else {
                            let d = m.tree_density(t);
                            m.make_clear(t, ground::GRASS, 3);
                            m.make_snow(t, d);
                        }
                    }
                }
            }
        }
        _ => m.add_tree_growth(t, 1),
    }

    (env.mark_dirty)(t);
}

pub mod ffi {
    use super::TreeLoopEnv;
    use crate::map::{map, rttd_map};

    /// \`CanPlantTreesOnTile\`.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_can_plant_trees_on_tile(tile: u32, allow_desert: bool) -> bool {
        // SAFETY: read-only map access.
        unsafe { map().can_plant_trees_on_tile(tile, allow_desert) }
    }

    /// # Safety
    /// `env` must be valid; called from the game loop thread.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_tile_loop_trees(tile: u32, env: *const TreeLoopEnv) {
        unsafe { super::tile_loop_trees(&mut *(&raw mut rttd_map), &*env, tile) }
    }
}
