/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the town growth of `src/town_cmd.cpp` (`GrowTown`, `GrowTownAtRoad`, `GrowTownInTile` and their
//! helpers): finding a road to grow from, the road layouts, extending roads, bridges and tunnels, levelling land
//! and choosing where to put houses. The commands (building roads, bridges and tunnels, terraforming, clearing),
//! building a house and a few map lookups with many tile types (foundations, water) are C++ callbacks.

use crate::core::random::{Randomizer, chance16i};
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// `RoadBit` values.
const ROAD_NW: u8 = 1;
const ROAD_SW: u8 = 2;
const ROAD_SE: u8 = 4;
const ROAD_NE: u8 = 8;
const ROAD_X: u8 = ROAD_SW | ROAD_NE;
const ROAD_Y: u8 = ROAD_NW | ROAD_SE;
const ROAD_N: u8 = ROAD_NE | ROAD_NW;
const ROAD_E: u8 = ROAD_NE | ROAD_SE;
const ROAD_S: u8 = ROAD_SE | ROAD_SW;
const ROAD_W: u8 = ROAD_NW | ROAD_SW;
const ROAD_ALL: u8 = 0x0F;

/// `Slope` values.
const SLOPE_FLAT: u8 = 0x00;
const SLOPE_W: u8 = 0x01;
const SLOPE_S: u8 = 0x02;
const SLOPE_E: u8 = 0x04;
const SLOPE_N: u8 = 0x08;
const SLOPE_STEEP: u8 = 0x10;
const SLOPE_NW: u8 = SLOPE_N | SLOPE_W;
const SLOPE_SW: u8 = SLOPE_S | SLOPE_W;
const SLOPE_SE: u8 = SLOPE_S | SLOPE_E;
const SLOPE_NE: u8 = SLOPE_N | SLOPE_E;
const SLOPE_ELEVATED: u8 = 0x0F;
const SLOPE_STEEP_W: u8 = SLOPE_STEEP | SLOPE_N | SLOPE_W | SLOPE_S;
const SLOPE_STEEP_S: u8 = SLOPE_STEEP | SLOPE_W | SLOPE_S | SLOPE_E;
const SLOPE_STEEP_E: u8 = SLOPE_STEEP | SLOPE_S | SLOPE_E | SLOPE_N;
const SLOPE_STEEP_N: u8 = SLOPE_STEEP | SLOPE_E | SLOPE_N | SLOPE_W;
const SLOPE_HALFTILE_MASK: u8 = 0xE0;

/// `DiagDirection` values; `DIAGDIR_END` is "no direction".
const DIAGDIR_NE: u8 = 0;
const DIAGDIR_SE: u8 = 1;
const DIAGDIR_SW: u8 = 2;
const DIAGDIR_NW: u8 = 3;
const DIAGDIR_END: u8 = 4;

/// `TownLayout` values.
const TL_ORIGINAL: u8 = 0;
const TL_BETTER_ROADS: u8 = 1;
const TL_2X2_GRID: u8 = 2;
const TL_3X3_GRID: u8 = 3;

/// `TownExpandMode` bits.
pub const TEM_BUILDINGS: u8 = 1 << 0;
pub const TEM_ROADS: u8 = 1 << 1;

/// `TransportType::Road`, `RoadTramType::Road`, owners, `RoadTypeFlag` bits of the callback.
const TRANSPORT_ROAD: u8 = 1;
const RTT_ROAD: u8 = 0;
const RTT_TRAM: u8 = 1;
const OWNER_TOWN: u8 = 0x0F;
const OWNER_NONE: u8 = 0x10;
const ROTF_NO_HOUSES: u8 = 1 << 0;
const ROTF_TOWN_BUILD: u8 = 1 << 1;
const INVALID_ROADTYPE: u8 = 0x3F;

/// Ways of building a road piece (`Command<Commands::BuildRoad>` flags).
const ROAD_TEST: u8 = 0;
const ROAD_EXEC_NO_WATER: u8 = 1;
const ROAD_EXEC: u8 = 2;

/// `_tileoffs_by_dir` in `Direction` order N, NE, E, SE, S, SW, W, NW.
const DIR_OFFSETS: [(i32, i32); 8] = [(-1, -1), (-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1)];
const DIR_N: usize = 0;
const DIR_E: usize = 2;
const DIR_S: usize = 4;
const DIR_W: usize = 6;

/// What the town growth needs from C++, set once at start-up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GrowthHost {
    /// The game random generator (`_random`).
    pub random: *mut Randomizer,
    /// `Command<Commands::BuildRoad>` with the given way (`ROAD_*`); whether it succeeded.
    pub build_road: unsafe extern "C" fn(tile: u32, bits: u8, town: u16, mode: u8) -> bool,
    /// Test `Command<Commands::LandscapeClear>` with `Auto` and `NoWater`; whether it would succeed.
    pub landscape_clear_test: unsafe extern "C" fn(tile: u32) -> bool,
    /// Execute `Command<Commands::TerraformLand>` with `Auto` and `NoWater`; whether it succeeded.
    pub terraform_exec: unsafe extern "C" fn(tile: u32, slope: u8) -> bool,
    /// `TerraformTownTile`: terraform when it is cheap enough; whether it was done.
    pub terraform_town_tile: unsafe extern "C" fn(tile: u32, edges: u8, dir: bool) -> bool,
    /// Test and build a road bridge of the type; whether it was built.
    pub build_bridge: unsafe extern "C" fn(tile: u32, end: u32, bridge_type: u8) -> bool,
    /// Test and build a road tunnel; whether it was built.
    pub build_tunnel: unsafe extern "C" fn(tile: u32) -> bool,
    /// `TryBuildTownHouse`.
    pub try_build_house: unsafe extern "C" fn(town: *mut c_void, tile: u32, modes: u8) -> bool,
    /// `GetFoundationSlope`.
    pub foundation_slope: unsafe extern "C" fn(tile: u32) -> u8,
    /// `HasTileWaterGround`.
    pub has_tile_water_ground: unsafe extern "C" fn(tile: u32) -> bool,
    /// `IsWaterTile`.
    pub is_water_tile: unsafe extern "C" fn(tile: u32) -> bool,
    /// `IsSea`.
    pub is_sea: unsafe extern "C" fn(tile: u32) -> bool,
    /// The flags of a road type: bit 0 `NoHouses`, bit 1 `TownBuild`.
    pub road_type_flags: unsafe extern "C" fn(rt: u8) -> u8,
    /// `GetTownRoadType`.
    pub town_road_type: unsafe extern "C" fn() -> u8,
    /// The population of a town (it may change while growing).
    pub population: unsafe extern "C" fn(town: *mut c_void) -> u32,
    /// `_settings_game.economy.allow_town_level_crossings`.
    pub allow_town_level_crossings: *const bool,
    /// `_settings_game.construction.build_on_slopes`.
    pub build_on_slopes: *const bool,
    /// `_generating_world`.
    pub generating_world: *const bool,
    /// `_game_mode`.
    pub game_mode: *const u8,
}

/// The town to grow.
#[repr(C)]
pub struct GrowthTown {
    pub town: *mut c_void,
    pub xy: u32,
    pub index: u16,
    pub layout: u8,
    pub num_houses: u32,
}

static mut HOST: Option<GrowthHost> = None;

fn host() -> &'static GrowthHost {
    // SAFETY: written once at start-up, before the game runs.
    unsafe { (*(&raw const HOST)).as_ref().expect("town growth host not initialised") }
}

pub(super) fn map() -> &'static MapState {
    // SAFETY: the map is not resized while towns grow.
    unsafe { crate::map::map() }
}

fn map_mut() -> &'static mut MapState {
    // SAFETY: as above; town growth runs in the game loop only.
    unsafe { &mut *(&raw mut crate::map::rttd_map) }
}

pub(super) fn random() -> u32 {
    // SAFETY: the live C++ generator, used from the game loop only.
    unsafe { (*host().random).next() }
}

pub(super) fn random_range(limit: u32) -> u32 {
    unsafe { (*host().random).next_limit(limit) }
}

pub(super) fn chance16(a: u32, b: u32) -> bool {
    chance16i(a, b, random())
}

fn setting(p: *const bool) -> bool {
    // SAFETY: pointers to live C++ settings.
    unsafe { *p }
}

macro_rules! call {
    ($f:ident($($a:expr),*)) => {
        unsafe { (host().$f)($($a),*) }
    };
}

/// `TileAddXY` (no wrap check, as in C++).
pub(super) fn tile_add_xy(tile: TileIndex, x: i32, y: i32) -> TileIndex {
    let m = map();
    (tile as i32).wrapping_add(y.wrapping_mul(m.size_x as i32)).wrapping_add(x) as u32
}

fn diagdir_offset(dir: u8) -> (i32, i32) {
    crate::map::tile::DIAGDIR_OFFSETS[dir as usize]
}

/// `TileAddByDiagDir`.
pub(super) fn add_diagdir(tile: TileIndex, dir: u8) -> TileIndex {
    let (x, y) = diagdir_offset(dir);
    tile_add_xy(tile, x, y)
}

/// `TileAddByDir`.
fn add_dir(tile: TileIndex, dir: usize) -> TileIndex {
    let (x, y) = DIR_OFFSETS[dir];
    tile_add_xy(tile, x, y)
}

pub(super) fn reverse_diagdir(d: u8) -> u8 {
    d ^ 2
}

/// `ChangeDiagDir(d, DiagDirDiff::Right90)` and `Left90`.
fn right90(d: u8) -> u8 {
    (d + 1) & 3
}
fn left90(d: u8) -> u8 {
    (d + 3) & 3
}

/// `DiagDirToAxis`: 0 for X, 1 for Y.
fn diagdir_to_axis(d: u8) -> u8 {
    d & 1
}

/// `DiagDirToRoadBits`.
fn diagdir_to_road_bits(d: u8) -> u8 {
    ROAD_NW << (3 ^ d)
}

/// `AxisToRoadBits`.
fn axis_to_road_bits(a: u8) -> u8 {
    if a == 0 { ROAD_X } else { ROAD_Y }
}

/// `MirrorRoadBits`.
fn mirror_road_bits(r: u8) -> u8 {
    ((r & 3) << 2) | ((r >> 2) & 3)
}

/// `InclinedSlope`.
fn inclined_slope(d: u8) -> u8 {
    match d {
        DIAGDIR_NE => SLOPE_NE,
        DIAGDIR_SE => SLOPE_SE,
        DIAGDIR_SW => SLOPE_SW,
        DIAGDIR_NW => SLOPE_NW,
        _ => unreachable!("invalid diagonal direction"),
    }
}

fn is_steep_slope(s: u8) -> bool {
    s & SLOPE_STEEP != 0
}

fn is_slope_with_one_corner_raised(s: u8) -> bool {
    matches!(s, SLOPE_W | SLOPE_S | SLOPE_E | SLOPE_N)
}

/// `ComplementSlope`.
fn complement_slope(s: u8) -> u8 {
    debug_assert!(!is_steep_slope(s) && s & SLOPE_HALFTILE_MASK == 0);
    s ^ SLOPE_ELEVATED
}

pub(super) fn tile_slope(tile: TileIndex) -> u8 {
    map().tile_slope_z(tile).0
}

impl MapState {
    /// `MayHaveRoad`.
    fn may_have_road(&self, t: TileIndex) -> bool {
        match TileType::from_bits(self.tile_type(t)) {
            Some(TileType::Road) => true,
            Some(TileType::Station) => self.is_any_road_stop_tile(t),
            Some(TileType::TunnelBridge) => self.tunnel_bridge_transport_type(t) == TRANSPORT_ROAD,
            _ => false,
        }
    }

    /// `GetAnyRoadBits`.
    pub(crate) fn any_road_bits(&self, t: TileIndex, rtt: u8, straight_tunnel_bridge_entrance: bool) -> u8 {
        if !self.may_have_road(t) || !self.has_tile_road_type(t, rtt) {
            return 0;
        }
        match TileType::from_bits(self.tile_type(t)) {
            Some(TileType::Road) => match self.road_tile_type(t) {
                1 => axis_to_road_bits(self.base(t).m5 & 1),
                2 => diagdir_to_road_bits(self.road_depot_direction(t)),
                _ => self.road_bits(t, rtt),
            },
            Some(TileType::Station) => {
                if self.is_drive_through_stop_tile(t) {
                    axis_to_road_bits(self.drive_through_stop_axis(t))
                } else {
                    diagdir_to_road_bits(self.bay_road_stop_dir(t))
                }
            }
            Some(TileType::TunnelBridge) => {
                let d = self.tunnel_bridge_direction(t);
                if straight_tunnel_bridge_entrance { axis_to_road_bits(diagdir_to_axis(d)) } else { diagdir_to_road_bits(reverse_diagdir(d)) }
            }
            _ => 0,
        }
    }

    /// `GetTownRoadBits`: the road bits of a tile, ignoring depots and bay road stops.
    fn town_road_bits(&self, t: TileIndex) -> u8 {
        if self.is_road_depot_tile(t) || self.is_bay_road_stop_tile(t) {
            return 0;
        }
        self.any_road_bits(t, RTT_ROAD, true)
    }

    /// `GetOtherTunnelBridgeEnd`.
    fn other_tunnel_bridge_end(&self, t: TileIndex) -> TileIndex {
        if self.is_tunnel(t) { self.other_tunnel_end(t) } else { self.other_bridge_end(t) }
    }

    /// `GetDisallowedRoadDirections` of a normal road tile.
    fn disallowed_road_directions(&self, t: TileIndex) -> u8 {
        (self.base(t).m5 >> 4) & 3
    }

    /// `GetRoadOwner(t, RoadTramType::Road)`.
    fn road_owner(&self, t: TileIndex) -> u8 {
        if self.is_normal_road_tile(t) { self.base(t).m1 & 0x1F } else { self.ext(t).m7 & 0x1F }
    }

    /// `IsPossibleCrossing`.
    fn is_possible_crossing(&self, t: TileIndex, axis: u8) -> bool {
        // `AxisToTrack(OtherAxis(ax))`: track X (bit 0) for axis Y, track Y (bit 1) for axis X.
        let track_bits = if axis == 0 { 2 } else { 1 };
        self.is_tile_type(t, TileType::Railway) && self.rail_tile_type(t) == 0 && self.track_bits(t) == track_bits && call!(foundation_slope(t)) == SLOPE_FLAT
    }
}

/// `CleanUpRoadBits`: remove the planned road bits towards neighbours that cannot be connected.
fn clean_up_road_bits(tile: TileIndex, mut org_rb: u8) -> u8 {
    let m = map();
    if !m.is_valid_tile(tile) {
        return 0;
    }
    for dir in 0..4u8 {
        let neighbour = add_diagdir(tile, dir);
        let target_rb = diagdir_to_road_bits(dir);
        if org_rb & target_rb == 0 {
            continue;
        }
        let mut connective = false;
        let mirrored_rb = mirror_road_bits(target_rb);
        if m.is_valid_tile(neighbour) {
            connective = match TileType::from_bits(m.tile_type(neighbour)) {
                Some(TileType::Clear) | Some(TileType::Trees) => true,
                Some(TileType::TunnelBridge) | Some(TileType::Station) | Some(TileType::Road) => {
                    if m.is_normal_road_tile(neighbour) {
                        true
                    } else {
                        let neighbour_rb = m.any_road_bits(neighbour, RTT_ROAD, false) | m.any_road_bits(neighbour, RTT_TRAM, false);
                        neighbour_rb & mirrored_rb != 0
                    }
                }
                Some(TileType::Railway) => m.is_possible_crossing(neighbour, diagdir_to_axis(dir)),
                // A real water tile is not connective.
                Some(TileType::Water) => m.water_tile_type(neighbour) != 0,
                _ => false,
            };
        }
        if !connective {
            org_rb ^= target_rb;
        }
    }
    org_rb
}

/// `IsNeighbourRoadTile`: whether a road parallel to the direction is near.
fn is_neighbour_road_tile(tile: TileIndex, dir: u8, dist_multi: u32) -> bool {
    let m = map();
    if !m.is_valid_tile(tile) {
        return false;
    }
    let offs = |d: u8| {
        let (x, y) = diagdir_offset(d);
        y * m.size_x as i32 + x
    };
    let tid_lt = [offs(right90(dir)), offs(left90(dir)), offs(reverse_diagdir(dir))];
    let dist_multi = (dist_multi + 1) * 4;
    for pos in 4..dist_multi {
        // Go (pos / 4) tiles to the left or the right, from the current tile or one tile backwards.
        let mut cur = tid_lt[if pos & 1 != 0 { 0 } else { 1 }].wrapping_mul((pos / 4) as i32);
        if pos & 2 != 0 {
            cur = cur.wrapping_add(tid_lt[2]);
        }
        let t = (tile as i32).wrapping_add(cur) as u32;
        // A road bit parallel to dir, facing towards the middle axis.
        let bits = diagdir_to_road_bits(if pos & 2 != 0 { dir } else { reverse_diagdir(dir) });
        if m.is_valid_tile(t) && m.town_road_bits(t) & bits != 0 {
            return true;
        }
    }
    false
}

/// The town being grown, with the C++ town for the callbacks.
struct Grower<'a> {
    t: &'a GrowthTown,
    modes: u8,
}

impl Grower<'_> {
    fn allowed_to_build_roads(&self) -> bool {
        self.modes & TEM_ROADS != 0
    }

    fn population(&self) -> u32 {
        call!(population(self.t.town))
    }

    /// `IsRoadAllowedHere`.
    fn is_road_allowed_here(&self, tile: TileIndex, dir: u8) -> bool {
        let m = map();
        if m.distance_from_edge(tile) == 0 {
            return false;
        }
        // No roads under bridges along the bridge.
        if m.is_bridge_above(tile) && ((m.base(tile).type_ >> 2) & 3) - 1 == diagdir_to_axis(dir) {
            return false;
        }

        // Without a road, make sure one can be built later, possibly after clearing the land.
        if m.town_road_bits(tile) == 0 {
            let bits = if dir == DIAGDIR_NW || dir == DIAGDIR_SE { ROAD_Y } else { ROAD_X };
            if !call!(build_road(tile, bits, self.t.index, ROAD_TEST)) && !call!(landscape_clear_test(tile)) {
                return false;
            }
        }

        let cur_slope = if setting(host().build_on_slopes) { call!(foundation_slope(tile)) } else { tile_slope(tile) };
        let ret = !is_neighbour_road_tile(tile, dir, if self.t.layout == TL_ORIGINAL { 1 } else { 2 });
        if cur_slope == SLOPE_FLAT {
            return ret;
        }

        // Not a slope in the right direction: maybe terraform some.
        let desired_slope = if dir == DIAGDIR_NW || dir == DIAGDIR_SE { SLOPE_NW } else { SLOPE_NE };
        if desired_slope != cur_slope && complement_slope(desired_slope) != cur_slope {
            if chance16(1, 8) {
                let mut failed = true;
                if !setting(host().generating_world) && chance16(1, 10) {
                    let slope = if chance16(1, 16) { cur_slope } else { complement_slope(cur_slope & !SLOPE_HALFTILE_MASK & !SLOPE_STEEP) };
                    failed = !call!(terraform_exec(tile, slope));
                }
                // Building on the slope can be considered, though.
                if failed && chance16(1, 3) {
                    return ret;
                }
            }
            return false;
        }
        ret
    }

    /// `LevelTownLand`: flatten a tile without a house, up or else down.
    fn level_town_land(&self, tile: TileIndex) {
        let m = map();
        assert!(tile < m.size);
        if m.is_tile_type(tile, TileType::House) {
            return;
        }
        let tileh = tile_slope(tile);
        if tileh == SLOPE_FLAT {
            return;
        }
        if !call!(terraform_town_tile(tile, !tileh & SLOPE_ELEVATED, true)) {
            call!(terraform_town_tile(tile, tileh & SLOPE_ELEVATED, false));
        }
    }

    /// `GetTownRoadGridElement`: the road bits of a grid tile for the layout.
    fn road_grid_element(&self, tile: TileIndex, dir: u8) -> u8 {
        let m = map();
        // Vector from the tile to downtown (`TileIndexToTileIndexDiffC(t->xy, tile)`).
        let gx = (m.tile_x(self.t.xy).wrapping_sub(m.tile_x(tile))) as i16 as i32;
        let gy = (m.tile_y(self.t.xy).wrapping_sub(m.tile_y(tile))) as i16 as i32;
        let mut rcmd = 0;
        let period = match self.t.layout {
            TL_2X2_GRID => 3,
            TL_3X3_GRID => 4,
            l => unreachable!("not a grid layout: {l}"),
        };
        if gx % period == 0 {
            rcmd |= ROAD_Y;
        }
        if gy % period == 0 {
            rcmd |= ROAD_X;
        }

        // Optimise only X-junctions.
        if rcmd != ROAD_ALL {
            return rcmd;
        }

        let rb_template = match tile_slope(tile) {
            SLOPE_W => ROAD_NW | ROAD_SW,
            SLOPE_SW => ROAD_Y | ROAD_SW,
            SLOPE_S => ROAD_SW | ROAD_SE,
            SLOPE_SE => ROAD_X | ROAD_SE,
            SLOPE_E => ROAD_SE | ROAD_NE,
            SLOPE_NE => ROAD_Y | ROAD_NE,
            SLOPE_N => ROAD_NE | ROAD_NW,
            SLOPE_NW => ROAD_X | ROAD_NW,
            SLOPE_STEEP_W | SLOPE_STEEP_S | SLOPE_STEEP_E | SLOPE_STEEP_N => 0,
            _ => ROAD_ALL,
        };

        // Stop if the template is compatible to the growth direction, else a straight road in that direction.
        if diagdir_to_road_bits(reverse_diagdir(dir)) & rb_template != 0 {
            return rb_template;
        }
        diagdir_to_road_bits(dir) | diagdir_to_road_bits(reverse_diagdir(dir))
    }

    fn try_build_house(&self, tile: TileIndex) -> bool {
        call!(try_build_house(self.t.town, tile, self.modes))
    }

    /// `GrowTownWithExtraHouse`: a house where enough neighbour tiles have houses.
    fn grow_with_extra_house(&self, tile: TileIndex) -> bool {
        let m = map();
        if m.distance_from_edge(tile) == 0 {
            return false;
        }
        let mut counter = 0;
        for dir in 0..4 {
            // Void tiles count too, so houses get built up to the edge of the map.
            let t = add_diagdir(tile, dir);
            if matches!(TileType::from_bits(m.tile_type(t)), Some(TileType::House) | Some(TileType::Void)) {
                counter += 1;
            }
            if counter >= 3 {
                return self.try_build_house(tile);
            }
        }
        false
    }

    /// `CanRoadContinueIntoNextTile`: road stops, bridges and tunnels have to face the right way.
    fn can_road_continue_into_next_tile(&self, tile: TileIndex, road_dir: u8) -> bool {
        let m = map();
        let next_tile = add_diagdir(tile, road_dir);
        let rcmd = diagdir_to_road_bits(reverse_diagdir(road_dir));

        if !m.is_valid_tile(next_tile) {
            return false;
        }
        if m.is_tile_type(next_tile, TileType::TunnelBridge) {
            return m.tunnel_bridge_transport_type(next_tile) == TRANSPORT_ROAD && m.tunnel_bridge_direction(next_tile) == road_dir;
        }
        if m.is_tile_type(next_tile, TileType::Station) {
            if m.is_drive_through_stop_tile(next_tile) {
                return m.drive_through_stop_axis(next_tile) == diagdir_to_axis(road_dir);
            }
            if m.is_bay_road_stop_tile(next_tile) {
                return m.bay_road_stop_dir(next_tile) == reverse_diagdir(road_dir);
            }
            return false;
        }
        if m.is_tile_type(next_tile, TileType::Road) {
            return m.is_road_depot_tile(next_tile) && m.road_depot_direction(next_tile) == reverse_diagdir(road_dir);
        }
        if m.is_tile_type(next_tile, TileType::Railway) && !setting(host().allow_town_level_crossings) {
            return false;
        }
        call!(build_road(next_tile, rcmd, self.t.index, ROAD_TEST))
    }

    /// `GrowTownWithBridge`.
    fn grow_with_bridge(&self, tile: TileIndex, bridge_dir: u8) -> bool {
        assert!(bridge_dir < DIAGDIR_END);
        let m = map();
        let slope = tile_slope(tile);

        // The slope must not rise towards the bridge.
        if slope != SLOPE_FLAT && slope & inclined_slope(bridge_dir) != 0 {
            return false;
        }
        // The bridge must be connectable to the start side.
        if m.town_road_bits(add_diagdir(tile, reverse_diagdir(bridge_dir))) & diagdir_to_road_bits(bridge_dir) == 0 {
            return false;
        }

        let mut bridge_length: u32 = 0;
        let mut bridge_tile = tile;
        const TOWN_BRIDGE_LENGTH_CAP: u32 = 11;
        let base_bridge_length: u32 = 5;
        let max_bridge_length = (self.population() / 1000 + base_bridge_length).min(TOWN_BRIDGE_LENGTH_CAP);
        let crossable = |t: TileIndex, any_water: bool| {
            let water = call!(is_water_tile(t)) && (any_water || !call!(is_sea(t)));
            water || m.is_plain_rail_tile(t) || (m.is_normal_road_tile(t) && m.disallowed_road_directions(t) != 0)
        };

        if slope == SLOPE_FLAT {
            // Flat bridges only cross rivers, rails or one-way roads.
            loop {
                if bridge_length >= base_bridge_length {
                    return false;
                }
                bridge_length += 1;
                bridge_tile = add_diagdir(bridge_tile, bridge_dir);
                if !(m.is_valid_tile(bridge_tile) && crossable(bridge_tile, false)) {
                    break;
                }
            }
        } else {
            loop {
                if bridge_length >= max_bridge_length {
                    return false;
                }
                bridge_length += 1;
                bridge_tile = add_diagdir(bridge_tile, bridge_dir);
                if !(m.is_valid_tile(bridge_tile) && crossable(bridge_tile, true)) {
                    break;
                }
            }
        }

        // No bridge without a span.
        if bridge_length == 1 {
            return false;
        }
        // The road must continue past the bridge.
        if !self.can_road_continue_into_next_tile(bridge_tile, bridge_dir) {
            return false;
        }

        // A parallel bridge nearby makes this one redundant; flat bridges are not checked.
        if slope != SLOPE_FLAT {
            for search in spiral_tiles(tile, bridge_length) {
                if !m.is_bridge_tile(search) || m.tunnel_bridge_transport_type(search) != TRANSPORT_ROAD {
                    continue;
                }
                if tile_slope(search) & inclined_slope(reverse_diagdir(bridge_dir)) != 0 {
                    return false;
                }
            }
        }

        const MAX_BRIDGES: u32 = 13;
        for _ in 0..=22 {
            let bridge_type = random_range(MAX_BRIDGES - 1) as u8;
            if call!(build_bridge(tile, bridge_tile, bridge_type)) {
                return true;
            }
        }
        // Selecting an appropriate bridge type failed too often.
        false
    }

    /// `GrowTownWithTunnel`.
    fn grow_with_tunnel(&self, tile: TileIndex, tunnel_dir: u8) -> bool {
        assert!(tunnel_dir < DIAGDIR_END);
        let m = map();
        let mut slope = tile_slope(tile);

        // Only from a properly sloped tile, connectable to the start side.
        if slope != inclined_slope(tunnel_dir) {
            return false;
        }
        if m.town_road_bits(add_diagdir(tile, reverse_diagdir(tunnel_dir))) & diagdir_to_road_bits(tunnel_dir) == 0 {
            return false;
        }

        let max_tunnel_length: u32 = if self.can_road_continue_into_next_tile(tile, tunnel_dir) {
            // Under a mountain only when the slope continues for at least 4 tiles.
            let mut slope_tile = tile;
            for _ in 0..4 {
                if !m.is_valid_tile(slope_tile) {
                    return false;
                }
                slope = tile_slope(slope_tile);
                if slope != inclined_slope(tunnel_dir) && !is_steep_slope(slope) && !is_slope_with_one_corner_raised(slope) {
                    return false;
                }
                slope_tile = add_diagdir(slope_tile, tunnel_dir);
            }
            self.population() / 1000 + 7
        } else {
            // Under an obstruction: enough for a four-track railway.
            5
        };

        let mut tunnel_length: u32 = 0;
        let mut tunnel_tile = tile;
        // The tunnel ends where the start and end tiles are at the same height.
        loop {
            if tunnel_length >= max_tunnel_length {
                return false;
            }
            tunnel_length += 1;
            tunnel_tile = add_diagdir(tunnel_tile, tunnel_dir);
            if !(m.is_valid_tile(tunnel_tile) && m.tile_z(tile) != m.tile_z(tunnel_tile)) {
                break;
            }
        }

        if tunnel_length == 1 {
            return false;
        }
        if !self.can_road_continue_into_next_tile(tunnel_tile, tunnel_dir) {
            return false;
        }
        call!(build_tunnel(tile))
    }

    /// `TownCanGrowRoad`: whether the road type of a road tile allows extending it.
    fn can_grow_road(&self, tile: TileIndex) -> bool {
        let m = map();
        if !m.is_tile_type(tile, TileType::Road) {
            return true;
        }
        let rt = m.road_type(tile, RTT_ROAD);
        call!(road_type_flags(rt)) & ROTF_TOWN_BUILD != 0 || call!(town_road_type()) == rt
    }

    /// `GrowTownInTile`.
    fn grow_in_tile(&self, tile_ptr: &mut TileIndex, cur_rb: u8, mut target_dir: u8) -> Growth {
        let m = map();
        let mut rcmd: u8;
        let tile = *tile_ptr;
        assert!(tile < m.size);

        if cur_rb == 0 {
            // No road: this is the last iteration.
            if !self.allowed_to_build_roads() {
                return Growth::SearchStopped;
            }
            if !setting(host().allow_town_level_crossings) && m.is_tile_type(tile, TileType::Railway) {
                return Growth::SearchStopped;
            }

            // Remove hills etc.
            if !setting(host().build_on_slopes) || chance16(1, 6) {
                self.level_town_land(tile);
            }

            match self.t.layout {
                TL_3X3_GRID | TL_2X2_GRID => {
                    rcmd = self.road_grid_element(tile, target_dir);
                    if rcmd == 0 {
                        return Growth::SearchStopped;
                    }
                }
                TL_BETTER_ROADS | TL_ORIGINAL => {
                    if !self.is_road_allowed_here(tile, target_dir) {
                        return Growth::SearchStopped;
                    }
                    let source_dir = reverse_diagdir(target_dir);
                    if chance16(1, 4) {
                        // A random new target direction.
                        loop {
                            target_dir = random_range(4) as u8;
                            if target_dir != source_dir {
                                break;
                            }
                        }
                    }
                    if !self.is_road_allowed_here(add_diagdir(tile, target_dir), target_dir) {
                        // The randomised road cannot continue: no curves, and only with a house on a side.
                        if target_dir != reverse_diagdir(source_dir) {
                            return Growth::SearchStopped;
                        }
                        if !m.is_tile_type(add_diagdir(tile, right90(target_dir)), TileType::House)
                            && !m.is_tile_type(add_diagdir(tile, left90(target_dir)), TileType::House)
                        {
                            return Growth::SearchStopped;
                        }
                    }
                    rcmd = diagdir_to_road_bits(target_dir) | diagdir_to_road_bits(source_dir);
                }
                l => unreachable!("invalid town layout {l}"),
            }
        } else if target_dir < DIAGDIR_END && cur_rb & diagdir_to_road_bits(reverse_diagdir(target_dir)) == 0 {
            if !self.can_grow_road(tile) {
                return Growth::Continue;
            }
            if !self.allowed_to_build_roads() {
                return Growth::SearchStopped;
            }
            // Continue building on a partial road: only the fitting road bits.
            rcmd = match self.t.layout {
                TL_3X3_GRID | TL_2X2_GRID => self.road_grid_element(tile, target_dir),
                TL_BETTER_ROADS | TL_ORIGINAL => diagdir_to_road_bits(reverse_diagdir(target_dir)),
                l => unreachable!("invalid town layout {l}"),
            };
        } else {
            let mut allow_house = true;

            // At a tunnel or bridge continue at its other side, unless it is the starting tile; half the time stay.
            if m.is_tile_type(tile, TileType::TunnelBridge) {
                if m.tunnel_bridge_transport_type(tile) == TRANSPORT_ROAD && (target_dir != DIAGDIR_END || chance16(1, 2)) {
                    *tile_ptr = m.other_tunnel_bridge_end(tile);
                }
                return Growth::Continue;
            }

            // Possibly extend the road in a random direction; bail out if it has a road.
            target_dir = random_range(4) as u8;
            let target_rb = diagdir_to_road_bits(target_dir);
            let house_tile;

            if cur_rb & target_rb != 0 {
                // At a turn possibly a house in the corner; the intersection with a straight road indicates the
                // randomised corner position, with the same chance as a house beside a road.
                if cur_rb & ROAD_X != target_rb {
                    return Growth::Continue;
                }
                house_tile = match cur_rb {
                    ROAD_N => add_dir(tile, DIR_S),
                    ROAD_S => add_dir(tile, DIR_N),
                    ROAD_E => add_dir(tile, DIR_W),
                    ROAD_W => add_dir(tile, DIR_E),
                    // Not a turn.
                    _ => return Growth::Continue,
                };
                target_dir = DIAGDIR_END;
            } else {
                house_tile = add_diagdir(tile, target_dir);
            }

            // Don't walk into water.
            if call!(has_tile_water_ground(house_tile)) {
                return Growth::Continue;
            }
            if !m.is_valid_tile(house_tile) {
                return Growth::Continue;
            }

            let mut result = Growth::Continue;
            rcmd = 0;

            if target_dir != DIAGDIR_END && self.allowed_to_build_roads() {
                match self.t.layout {
                    TL_3X3_GRID | TL_2X2_GRID => {
                        // The 3x3 grid uses the 2x2 grid afterwards.
                        if self.t.layout == TL_3X3_GRID && self.grow_with_extra_house(add_diagdir(house_tile, target_dir)) {
                            result = Growth::Succeed;
                        }
                        rcmd = self.road_grid_element(tile, target_dir);
                        allow_house = rcmd & target_rb == 0;
                    }
                    TL_BETTER_ROADS | TL_ORIGINAL => {
                        // Better roads use the original algorithm afterwards.
                        if self.t.layout == TL_BETTER_ROADS && self.grow_with_extra_house(add_diagdir(house_tile, target_dir)) {
                            result = Growth::Succeed;
                        }
                        // A house at the edge: 60% chance, or always when no road is allowed.
                        rcmd = target_rb;
                        allow_house = !self.is_road_allowed_here(house_tile, target_dir) || chance16(6, 10);
                    }
                    l => unreachable!("invalid town layout {l}"),
                }
            }

            allow_house &= road_types_allow_house_here(house_tile);

            if allow_house {
                // Build a house, but not over a house.
                if !m.is_tile_type(house_tile, TileType::House) {
                    if chance16(1, 6) {
                        self.level_town_land(house_tile);
                    }
                    if self.try_build_house(house_tile) {
                        result = Growth::Succeed;
                    }
                }
                return result;
            }

            if !self.can_grow_road(tile) {
                return result;
            }
        }

        if call!(has_tile_water_ground(tile)) {
            return Growth::SearchStopped;
        }

        // Make the roads look nicer.
        rcmd = clean_up_road_bits(tile, rcmd);
        if rcmd == 0 {
            return Growth::SearchStopped;
        }

        // The target direction (from the layout) is only used for bridges and tunnels, so they connect.
        if self.grow_with_bridge(tile, target_dir) || self.grow_with_tunnel(tile, target_dir) {
            return Growth::Succeed;
        }
        if call!(build_road(tile, rcmd, self.t.index, ROAD_EXEC_NO_WATER)) {
            return Growth::Succeed;
        }
        Growth::SearchStopped
    }

    /// `CanFollowRoad`: whether a road is or can be connected in a direction (trivial cases only).
    fn can_follow_road(&self, tile: TileIndex, dir: u8) -> bool {
        let m = map();
        let target_tile = add_diagdir(tile, dir);
        if !m.is_valid_tile(target_tile) || call!(has_tile_water_ground(target_tile)) {
            return false;
        }
        let target_rb = m.town_road_bits(target_tile);
        if self.allowed_to_build_roads() {
            match TileType::from_bits(m.tile_type(target_tile)) {
                Some(TileType::Road) => target_rb != 0,
                Some(TileType::Station) => m.is_drive_through_stop_tile(target_tile),
                Some(TileType::TunnelBridge) => m.tunnel_bridge_transport_type(target_tile) == TRANSPORT_ROAD,
                Some(TileType::House) | Some(TileType::Industry) | Some(TileType::Object) => false,
                // Void and water were checked before.
                _ => true,
            }
        } else {
            // A road connection exists and leads somewhere else.
            let back_rb = diagdir_to_road_bits(reverse_diagdir(dir));
            target_rb & back_rb != 0 && target_rb & !back_rb != 0
        }
    }

    /// `GrowTownAtRoad`: try to grow from a road tile.
    fn grow_at_road(&self, mut tile: TileIndex) -> bool {
        let m = map();
        let mut target_dir = DIAGDIR_END;
        assert!(tile < m.size);

        // Better roads and the grids grow fast, so they get fewer searches.
        let mut iterations: i32 = match self.t.layout {
            TL_BETTER_ROADS => 10 + (self.t.num_houses * 2 / 9) as i32,
            TL_3X3_GRID | TL_2X2_GRID => 10 + (self.t.num_houses / 9) as i32,
            _ => 10 + (self.t.num_houses * 4 / 9) as i32,
        };

        loop {
            let mut cur_rb = m.town_road_bits(tile);

            match self.grow_in_tile(&mut tile, cur_rb, target_dir) {
                Growth::Succeed => return true,
                Growth::SearchStopped => iterations = 0,
                Growth::Continue => {}
            }

            // Exclude the source position; stop without more road pieces.
            if target_dir < DIAGDIR_END {
                cur_rb &= !diagdir_to_road_bits(reverse_diagdir(target_dir));
            }
            if cur_rb == 0 {
                return false;
            }

            if m.is_tile_type(tile, TileType::TunnelBridge) {
                // Only away from the tunnel or bridge.
                target_dir = reverse_diagdir(m.tunnel_bridge_direction(tile));
            } else {
                // A random bit of the remaining road, followed if possible.
                loop {
                    if cur_rb == 0 {
                        return false;
                    }
                    let mut target_bits;
                    loop {
                        target_dir = random_range(4) as u8;
                        target_bits = diagdir_to_road_bits(target_dir);
                        if cur_rb & target_bits != 0 {
                            break;
                        }
                    }
                    cur_rb &= !target_bits;
                    if self.can_follow_road(tile, target_dir) {
                        break;
                    }
                }
            }
            tile = add_diagdir(tile, target_dir);

            if m.is_tile_type(tile, TileType::Road) && !m.is_road_depot_tile(tile) && m.has_tile_road_type(tile, RTT_ROAD) {
                // Not over the roads of other towns.
                let owner = m.road_owner(tile);
                if owner == OWNER_TOWN && m.base(tile).m2 != self.t.index {
                    return false;
                } else if owner == OWNER_NONE && unsafe { *host().game_mode } == 2 {
                    // In the scenario editor an unowned road piece becomes the town's.
                    let mm = map_mut();
                    if mm.is_normal_road_tile(tile) {
                        mm.base_mut(tile).m1 = (mm.base(tile).m1 & !0x1F) | OWNER_TOWN;
                    } else {
                        mm.ext_mut(tile).m7 = (mm.ext(tile).m7 & !0x1F) | OWNER_TOWN;
                    }
                    mm.base_mut(tile).m2 = self.t.index;
                }
            }

            iterations -= 1;
            if iterations < 0 {
                return false;
            }
        }
    }

    /// `GrowTown`: grow from a road near the centre, or start a road there.
    fn grow(&self) -> bool {
        const TOWN_COORD_MOD: [(i32, i32); 13] =
            [(-1, 0), (1, 1), (1, -1), (-1, -1), (-1, 0), (0, 2), (2, 0), (0, -2), (-1, -1), (-2, 2), (2, 2), (2, -2), (0, 0)];
        let m = map();
        let mut tile = self.t.xy;

        // Find a road to base the construction on.
        for &(x, y) in &TOWN_COORD_MOD {
            if m.town_road_bits(tile) != 0 {
                return self.grow_at_road(tile);
            }
            tile = tile_add_xy(tile, x, y);
        }

        // No road: clear some land and build a random road piece there.
        if self.allowed_to_build_roads() {
            tile = self.t.xy;
            for &(x, y) in &TOWN_COORD_MOD {
                // Only on plain land without a house.
                if !m.is_tile_type(tile, TileType::House) && tile_slope(tile) == SLOPE_FLAT && call!(landscape_clear_test(tile)) {
                    call!(build_road(tile, gen_random_road_bits(), self.t.index, ROAD_EXEC));
                    return true;
                }
                tile = tile_add_xy(tile, x, y);
            }
        }
        false
    }
}

/// `TownGrowthResult`.
enum Growth {
    Succeed,
    SearchStopped,
    Continue,
}

/// `RoadTypesAllowHouseHere`: whether a surrounding road allows a house here (or there is no road around).
pub(super) fn road_types_allow_house_here(t: TileIndex) -> bool {
    const TILES: [(i32, i32); 8] = [(-1, -1), (-1, 0), (-1, 1), (0, -1), (0, 1), (1, -1), (1, 0), (1, 1)];
    let m = map();
    let mut allow = false;
    for &(x, y) in &TILES {
        let cur_tile = tile_add_xy(t, x, y);
        if !m.is_valid_tile(cur_tile) {
            continue;
        }
        if !(m.is_tile_type(cur_tile, TileType::Road) || m.is_any_road_stop_tile(cur_tile)) {
            continue;
        }
        allow = true;
        let road_rt = m.road_type(cur_tile, RTT_ROAD);
        if road_rt != INVALID_ROADTYPE && call!(road_type_flags(road_rt)) & ROTF_NO_HOUSES == 0 {
            return true;
        }
    }
    // Without roads around nothing forbids the house; with roads they all do.
    !allow
}

/// `GenRandomRoadBits`: two random road bits, straight roads somewhat more likely.
fn gen_random_road_bits() -> u8 {
    let r = random();
    let a = r & 3;
    let mut b = (r >> 8) & 3;
    if a == b {
        b ^= 2;
    }
    ((ROAD_NW as u32) << a).wrapping_add((ROAD_NW as u32) << b) as u8
}

/// The tiles of `SpiralTileSequence(start_north, radius, 0, 0)` that are on the map, in its order.
fn spiral_tiles(start_north: TileIndex, radius: u32) -> Vec<TileIndex> {
    assert!(radius > 0);
    let m = map();
    let mut out = Vec::new();
    let mut cur_radius = 0u32;
    let mut dir = 0u8;
    let mut x = m.tile_x(start_north).wrapping_add(1);
    let mut y = m.tile_y(start_north);
    let mut position = cur_radius * 2 + 1;
    let is_end = |cur_radius: u32| cur_radius == radius;
    loop {
        if is_end(cur_radius) {
            break;
        }
        if x < m.size_x && y < m.size_y {
            out.push(m.tile_xy(x, y));
        }
        // `Increment`.
        let (dx, dy) = diagdir_offset(dir);
        x = x.wrapping_add_signed(dx);
        y = y.wrapping_add_signed(dy);
        position -= 1;
        if position > 0 {
            continue;
        }
        dir += 1;
        if dir == DIAGDIR_END {
            // Next circle: one step to the west.
            let (wx, wy) = DIR_OFFSETS[DIR_W];
            x = x.wrapping_add_signed(wx);
            y = y.wrapping_add_signed(wy);
            cur_radius += 1;
            dir = 0;
        }
        position = cur_radius * 2 + 1;
    }
    out
}

/// The C ABI of the town growth.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// Install the C++ callbacks of the town growth.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_town_growth_init(h: GrowthHost) {
        unsafe { *(&raw mut HOST) = Some(h) };
    }

    /// `GrowTown`: grow a town with the given `TownExpandMode` bits; whether a road or house was added.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_grow(t: *const GrowthTown, modes: u8) -> bool {
        Grower { t: unsafe { &*t }, modes }.grow()
    }
}
