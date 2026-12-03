/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the tile loop of road tiles (`TileLoop_Road` in `src/road_cmd.cpp`) and of the road map accessors it
//! uses (`src/road_map.h`): snow and desert under roads, road works of towns and the roadside decorations by the
//! distance to the town centre. The closest town, vehicles on the tile, foundations, removing road pieces, town road
//! types, sounds and effects are C++ callbacks. Also the snow and desert of tunnels and bridges
//! (`TileLoop_TunnelBridge` in `src/tunnelbridge_cmd.cpp`).

#![allow(clippy::deref_addrof)]

use super::{MapState, TileIndex};
use crate::core::random::{Randomizer, chance16i};

/// `Roadside`.
const ROADSIDE_BARREN: u8 = 0;
const ROADSIDE_GRASS: u8 = 1;
const ROADSIDE_PAVED: u8 = 2;
const ROADSIDE_STREET_LIGHTS: u8 = 3;
const ROADSIDE_TREES: u8 = 5;
const ROADSIDE_GRASS_ROAD_WORKS: u8 = 6;
const ROADSIDE_PAVED_ROAD_WORKS: u8 = 7;

/// `_town_road_types` and `_town_road_types_2` (toyland): the desired roadside and its pre-type by house zone.
const TOWN_ROAD_TYPES: [[u8; 2]; 5] = [
    [ROADSIDE_GRASS, ROADSIDE_GRASS],
    [ROADSIDE_PAVED, ROADSIDE_PAVED],
    [ROADSIDE_PAVED, ROADSIDE_PAVED],
    [ROADSIDE_TREES, ROADSIDE_TREES],
    [ROADSIDE_STREET_LIGHTS, ROADSIDE_PAVED],
];
const TOWN_ROAD_TYPES_2: [[u8; 2]; 5] = [
    [ROADSIDE_GRASS, ROADSIDE_GRASS],
    [ROADSIDE_PAVED, ROADSIDE_PAVED],
    [ROADSIDE_STREET_LIGHTS, ROADSIDE_PAVED],
    [ROADSIDE_STREET_LIGHTS, ROADSIDE_PAVED],
    [ROADSIDE_STREET_LIGHTS, ROADSIDE_PAVED],
];

/// `LandscapeType`.
const LANDSCAPE_ARCTIC: u8 = 1;
const LANDSCAPE_TROPIC: u8 = 2;
const LANDSCAPE_TOYLAND: u8 = 3;
/// `TropicZone::Desert`.
const TROPIC_DESERT: u8 = 1;

impl MapState {
    /// `GetAllRoadBits` of a normal road.
    fn all_road_bits(&self, t: TileIndex) -> u8 {
        (self.base(t).m5 & 0xF) | (self.base(t).m3 & 0xF)
    }

    /// `GetRoadside`.
    pub fn roadside(&self, t: TileIndex) -> u8 {
        (self.ext(t).m6 >> 3) & 7
    }

    /// `SetRoadside`.
    pub fn set_roadside(&mut self, t: TileIndex, s: u8) {
        let m6 = &mut self.ext_mut(t).m6;
        *m6 = (*m6 & !(7 << 3)) | ((s & 7) << 3);
    }

    /// `HasRoadWorks`.
    pub fn has_road_works(&self, t: TileIndex) -> bool {
        self.roadside(t) >= ROADSIDE_GRASS_ROAD_WORKS
    }

    /// `IsOnSnowOrDesert` of a road.
    fn road_on_snow_or_desert(&self, t: TileIndex) -> bool {
        self.ext(t).m7 & (1 << 5) != 0
    }

    /// `ToggleSnowOrDesert` of a road.
    fn toggle_road_snow_or_desert(&mut self, t: TileIndex) {
        self.ext_mut(t).m7 ^= 1 << 5;
    }

    /// `StartRoadWorks`: remove any trees or lamps for the road works.
    fn start_road_works(&mut self, t: TileIndex) {
        let s = if matches!(self.roadside(t), ROADSIDE_BARREN | ROADSIDE_GRASS) { ROADSIDE_GRASS_ROAD_WORKS } else { ROADSIDE_PAVED_ROAD_WORKS };
        self.set_roadside(t, s);
    }

    /// `IncreaseRoadWorksCounter`: true when the road works are finished.
    fn increase_road_works_counter(&mut self, t: TileIndex) -> bool {
        let m7 = &mut self.ext_mut(t).m7;
        *m7 = (*m7 & !0xF) | (m7.wrapping_add(1) & 0xF);
        *m7 & 0xF == 15
    }

    /// `TerminateRoadWorks`.
    fn terminate_road_works(&mut self, t: TileIndex) {
        let s = if self.roadside(t) == ROADSIDE_GRASS_ROAD_WORKS { ROADSIDE_GRASS } else { ROADSIDE_PAVED };
        self.set_roadside(t, s);
        self.ext_mut(t).m7 &= !0xF;
    }
}

/// The settings and C++ parts of the road tile loop.
#[repr(C)]
pub struct RoadLoopHost {
    /// `_settings_game.game_creation.landscape`, `GetSnowLine()` and `_settings_game.economy.mod_road_rebuild`.
    pub landscape: u8,
    pub snow_line: u8,
    pub mod_road_rebuild: bool,
    /// The foundation of the tile is flat (`GetFoundationSlope(tile) == SLOPE_FLAT`).
    pub foundation_flat: unsafe extern "C" fn(tile: u32) -> bool,
    /// The closest town (`ClosestTownFromTile(tile, UINT_MAX)`): false without town, else its centre, its months of
    /// road reconstruction and the house zone of the tile (`GetTownRadiusGroup`).
    pub town: unsafe extern "C" fn(tile: u32, xy: *mut u32, road_build_months: *mut u8, zone: *mut u8) -> bool,
    /// `EnsureNoVehicleOnGround(tile).Succeeded()`.
    pub no_vehicle: unsafe extern "C" fn(tile: u32) -> bool,
    /// The sound and bulldozer of starting road works.
    pub road_works_started: unsafe extern "C" fn(tile: u32),
    /// `CleanUpRoadBits` and `RemoveRoad` of `mod_road_rebuild`: true when no road is left on the tile.
    pub clean_up_road: unsafe extern "C" fn(tile: u32) -> bool,
    /// The town road type for town owned roads.
    pub update_road_type: unsafe extern "C" fn(tile: u32),
    /// `MarkTileDirtyByTile`.
    pub mark_dirty: unsafe extern "C" fn(tile: u32),
}

fn map() -> &'static mut MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &mut *(&raw mut super::rttd_map) }
}

/// `TileLoop_Road`.
pub fn tile_loop_road(tile: TileIndex, h: &RoadLoopHost, random: &mut Randomizer) {
    let m = map();
    match h.landscape {
        LANDSCAPE_ARCTIC => {
            // Roads use the snow level of their maximum height minus one, unless flat.
            let max_z = m.tile_max_z(tile);
            let tile_z = if unsafe { (h.foundation_flat)(tile) } { max_z } else { max_z - 1 };
            if m.road_on_snow_or_desert(tile) != (tile_z > h.snow_line as i32) {
                m.toggle_road_snow_or_desert(tile);
                unsafe { (h.mark_dirty)(tile) };
            }
        }
        LANDSCAPE_TROPIC if m.tropic_zone(tile) == TROPIC_DESERT && !m.road_on_snow_or_desert(tile) => {
            m.toggle_road_snow_or_desert(tile);
            unsafe { (h.mark_dirty)(tile) };
        }
        _ => {}
    }

    // Road depots.
    if m.road_tile_type(tile) == 2 {
        return;
    }

    let (mut xy, mut months, mut zone) = (0u32, 0u8, 0u8);
    let has_town = unsafe { (h.town)(tile, &mut xy, &mut months, &mut zone) };
    if !m.has_road_works(tile) {
        let grp = if has_town { zone } else { 0 };
        if has_town {
            // Show an animation to indicate road work.
            if months != 0
                && (m.distance_manhattan(xy, tile) < 8 || grp != 0)
                && m.road_tile_type(tile) == 0
                && m.all_road_bits(tile).count_ones() > 1
                && unsafe { (h.foundation_flat)(tile) }
                && unsafe { (h.no_vehicle)(tile) }
                && chance16i(1, 40, random.next())
            {
                m.start_road_works(tile);
                unsafe { (h.road_works_started)(tile) };
                unsafe { (h.mark_dirty)(tile) };
                return;
            }
        }

        // Adjust the roadside by the distance to the centre.
        let new_rs = if h.landscape == LANDSCAPE_TOYLAND { TOWN_ROAD_TYPES_2[grp as usize] } else { TOWN_ROAD_TYPES[grp as usize] };
        let cur = m.roadside(tile);
        // The desired type: nothing to do.
        if cur == new_rs[0] {
            return;
        }
        let next = if cur == new_rs[1] {
            // The pre-type of the desired type: switch to the desired type.
            new_rs[0]
        } else if cur == ROADSIDE_BARREN {
            // Barren land: install the pre-type.
            new_rs[1]
        } else {
            // Totally off limits: remove any installation and make barren land.
            ROADSIDE_BARREN
        };
        m.set_roadside(tile, next);
        unsafe { (h.mark_dirty)(tile) };
    } else if m.increase_road_works_counter(tile) {
        m.terminate_road_works(tile);
        // Generate a nicer town surface; no road left means the tile is not a road anymore.
        if h.mod_road_rebuild && unsafe { (h.clean_up_road)(tile) } {
            unsafe { (h.mark_dirty)(tile) };
            return;
        }
        // Possibly change road type.
        unsafe { (h.update_road_type)(tile) };
        unsafe { (h.mark_dirty)(tile) };
    }
}

/// `TileLoop_TunnelBridge`: snow on tunnel and bridge heads (the highest corner for bridges), desert.
pub fn tile_loop_tunnel_bridge(tile: TileIndex, landscape: u8, snow_line: u8, mark_dirty: unsafe extern "C" fn(tile: u32)) {
    let m = map();
    let snow_or_desert = m.ext(tile).m7 & (1 << 5) != 0;
    let set = match landscape {
        LANDSCAPE_ARCTIC => {
            // As long as there is no snow density, use the density of the highest corner for bridges.
            let z = if m.is_tunnel(tile) { m.tile_slope_z(tile).1 } else { m.tile_max_z(tile) };
            let snow = z > snow_line as i32;
            (snow != snow_or_desert).then_some(snow)
        }
        LANDSCAPE_TROPIC => (m.tropic_zone(tile) == TROPIC_DESERT && !snow_or_desert).then_some(true),
        _ => None,
    };
    if let Some(b) = set {
        let m7 = &mut m.ext_mut(tile).m7;
        *m7 = (*m7 & !(1 << 5)) | ((b as u8) << 5);
        unsafe { mark_dirty(tile) };
    }
}

/// The C ABI of the road tile loop.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_tile_loop_tunnel_bridge(tile: u32, landscape: u8, snow_line: u8, mark_dirty: unsafe extern "C" fn(tile: u32)) {
        tile_loop_tunnel_bridge(tile, landscape, snow_line, mark_dirty);
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_tile_loop_road(tile: u32, h: *const RoadLoopHost, random: *mut Randomizer) {
        tile_loop_road(tile, unsafe { &*h }, unsafe { &mut *random });
    }
}
