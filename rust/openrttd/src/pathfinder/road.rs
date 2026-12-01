/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Roads on the map for road vehicles: the road map accessors (`src/road_map.h`, road stops of
//! `src/station_map.h`), `GetTileTrackStatus(tile, TransportType::Road)` with `GetTrackdirBitsForRoad`, and the
//! road track follower `CFollowTrackRoad` (`src/pathfinder/follow_track.hpp`).

use super::track::{EXITDIR_REACHES_TRACKDIRS, diagdir_to_diag_track, reverse_diagdir, track_bits_to_trackdir_bits, trackdir_to_exitdir};
use super::water::Followed;
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};

/// `RoadTramType`.
pub const RTT_ROAD: u8 = 0;
pub const RTT_TRAM: u8 = 1;
/// `INVALID_ROADTYPE`.
pub const INVALID_ROADTYPE: u8 = 63;

const ROAD_TILE_NORMAL: u8 = 0;
const ROAD_TILE_CROSSING: u8 = 1;
const ROAD_TILE_DEPOT: u8 = 2;

const STATION_TRUCK: u8 = 2;
const STATION_BUS: u8 = 3;
const STATION_ROAD_WAYPOINT: u8 = 8;
/// `GFX_TRUCK_BUS_DRIVETHROUGH_OFFSET`.
const GFX_DRIVETHROUGH_OFFSET: u8 = 4;
const TRANSPORT_ROAD: u8 = 1;
/// `Roadside::GrassRoadWorks`.
const ROADSIDE_GRASS_ROAD_WORKS: u8 = 6;

/// `_road_trackbits`: the tracks of each combination of road bits.
const ROAD_TRACKBITS: [u8; 16] = [0, 0, 0, 0x10, 0, 0x02, 0x08, 0x1A, 0, 0x04, 0x01, 0x15, 0x20, 0x26, 0x29, 0x3F];

impl MapState {
    /// `GetRoadTileType` of a road tile.
    pub fn road_tile_type(&self, t: TileIndex) -> u8 {
        self.base(t).m5 >> 6
    }

    /// `IsNormalRoadTile`.
    pub fn is_normal_road_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Road) && self.road_tile_type(t) == ROAD_TILE_NORMAL
    }

    /// `IsLevelCrossingTile`.
    pub fn is_level_crossing_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Road) && self.road_tile_type(t) == ROAD_TILE_CROSSING
    }

    /// `IsRoadDepotTile`.
    pub fn is_road_depot_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Road) && self.road_tile_type(t) == ROAD_TILE_DEPOT
    }

    /// `GetRoadDepotDirection`.
    pub fn road_depot_direction(&self, t: TileIndex) -> u8 {
        self.base(t).m5 & 3
    }

    /// `GetRoadBits` of a normal road tile.
    pub fn road_bits(&self, t: TileIndex, rtt: u8) -> u8 {
        if rtt == RTT_TRAM { self.base(t).m3 & 0x0F } else { self.base(t).m5 & 0x0F }
    }

    /// `GetRoadType` of a tile that may have road.
    pub fn road_type(&self, t: TileIndex, rtt: u8) -> u8 {
        if rtt == RTT_TRAM { ((self.ext(t).m8 >> 6) & 0x3F) as u8 } else { self.base(t).m4 & 0x3F }
    }

    /// `HasTileRoadType`.
    pub fn has_tile_road_type(&self, t: TileIndex, rtt: u8) -> bool {
        self.road_type(t, rtt) != INVALID_ROADTYPE
    }

    /// `GetStationType` of a station tile.
    pub fn station_type(&self, t: TileIndex) -> u8 {
        (self.ext(t).m6 >> 3) & 0x0F
    }

    /// `GetStationIndex`.
    pub fn station_index(&self, t: TileIndex) -> u16 {
        self.base(t).m2
    }

    /// `IsStationRoadStopTile`: a bus or truck stop.
    pub fn is_station_road_stop_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Station) && matches!(self.station_type(t), STATION_TRUCK | STATION_BUS)
    }

    /// `IsAnyRoadStopTile`: a bus or truck stop, or a road waypoint.
    pub fn is_any_road_stop_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Station) && matches!(self.station_type(t), STATION_TRUCK | STATION_BUS | STATION_ROAD_WAYPOINT)
    }

    /// `IsBayRoadStopTile`.
    pub fn is_bay_road_stop_tile(&self, t: TileIndex) -> bool {
        self.is_station_road_stop_tile(t) && self.base(t).m5 < GFX_DRIVETHROUGH_OFFSET
    }

    /// `IsDriveThroughStopTile`.
    pub fn is_drive_through_stop_tile(&self, t: TileIndex) -> bool {
        self.is_any_road_stop_tile(t) && self.base(t).m5 >= GFX_DRIVETHROUGH_OFFSET
    }

    /// `GetBayRoadStopDir`.
    pub fn bay_road_stop_dir(&self, t: TileIndex) -> u8 {
        self.base(t).m5
    }

    /// `GetDriveThroughStopAxis`.
    pub fn drive_through_stop_axis(&self, t: TileIndex) -> u8 {
        self.base(t).m5 - GFX_DRIVETHROUGH_OFFSET
    }

    /// `GetBridgeType` of a bridge head.
    pub fn bridge_type(&self, t: TileIndex) -> u8 {
        (self.ext(t).m6 >> 2) & 0x0F
    }

    /// `GetTileTrackStatus(tile, TransportType::Road, rtt).trackdirs`.
    pub fn road_trackdirs(&self, tile: TileIndex, rtt: u8) -> u16 {
        let b = self.base(tile);
        match TileType::from_bits(self.tile_type(tile)) {
            Some(TileType::Road) => {
                if !self.has_tile_road_type(tile, rtt) {
                    return 0;
                }
                match self.road_tile_type(tile) {
                    ROAD_TILE_NORMAL => {
                        const DRD_TO_MULTIPLIER: [u16; 4] = [0x101, 0x100, 0x1, 0x0];
                        let bits = self.road_bits(tile, rtt);
                        let multiplier = DRD_TO_MULTIPLIER[if rtt == RTT_TRAM { 0 } else { ((b.m5 >> 4) & 3) as usize }];
                        let roadworks = (self.ext(tile).m6 >> 3) & 7 >= ROADSIDE_GRASS_ROAD_WORKS;
                        if roadworks { 0 } else { (ROAD_TRACKBITS[bits as usize] as u16).wrapping_mul(multiplier) }
                    }
                    ROAD_TILE_CROSSING => track_bits_to_trackdir_bits(1 << (b.m5 & 1)),
                    _ => track_bits_to_trackdir_bits(1 << diagdir_to_diag_track(self.road_depot_direction(tile))),
                }
            }
            Some(TileType::Station) => {
                if !self.is_any_road_stop_tile(tile) || !self.has_tile_road_type(tile, rtt) {
                    return 0;
                }
                if self.is_bay_road_stop_tile(tile) {
                    track_bits_to_trackdir_bits(1 << diagdir_to_diag_track(self.bay_road_stop_dir(tile)))
                } else {
                    track_bits_to_trackdir_bits(1 << self.drive_through_stop_axis(tile))
                }
            }
            Some(TileType::TunnelBridge) => {
                if self.tunnel_bridge_transport_type(tile) != TRANSPORT_ROAD || !self.has_tile_road_type(tile, rtt) {
                    return 0;
                }
                track_bits_to_trackdir_bits(1 << diagdir_to_diag_track(self.tunnel_bridge_direction(tile)))
            }
            _ => 0,
        }
    }

    /// `GetTrackdirBitsForRoad`: with the single tram bits trams can reverse on.
    pub fn trackdir_bits_for_road(&self, tile: TileIndex, rtt: u8) -> u16 {
        let bits = self.road_trackdirs(tile, rtt);
        if rtt == RTT_TRAM && bits == 0 && self.is_normal_road_tile(tile) {
            return match self.road_bits(tile, RTT_TRAM) {
                /* NE or SW */
                8 | 2 => 1 << 0 | 1 << 8,
                /* NW or SE */
                1 | 4 => 1 << 9 | 1 << 1,
                _ => 0,
            };
        }
        bits
    }

    /// `GetSingleTramBit`: the direction of a single tram bit on a normal road tile, or none.
    pub fn single_tram_bit(&self, tile: TileIndex) -> Option<u8> {
        if !self.is_normal_road_tile(tile) {
            return None;
        }
        match self.road_bits(tile, RTT_TRAM) {
            1 => Some(3),
            2 => Some(2),
            4 => Some(1),
            8 => Some(0),
            _ => None,
        }
    }
}

/// The road vehicle the follower works for.
#[derive(Debug, Clone, Copy)]
pub struct RoadFollower {
    /// `RoadTramType` of the vehicle.
    pub rtt: u8,
    /// The owner of the vehicle.
    pub owner: u8,
    /// `RoadVehicle::compatible_roadtypes`.
    pub compatible_roadtypes: u64,
}

/// `ReverseTrackdir`.
fn reverse_trackdir(td: u8) -> u8 {
    td ^ 8
}

impl RoadFollower {
    fn is_tram(&self) -> bool {
        self.rtt == RTT_TRAM
    }

    fn reversed(&self, tile: TileIndex, old_td: u8, exitdir: u8) -> Followed {
        Followed { new_tile: tile, new_td_bits: 1 << reverse_trackdir(old_td), exitdir, is_bridge: false, tiles_skipped: 0 }
    }

    /// `TryReverse`: at the end of a road, a road vehicle (not a tram) turns around on the same tile.
    fn try_reverse(&self, m: &MapState, old_tile: TileIndex, exitdir: u8) -> Option<Followed> {
        if self.is_tram() {
            return None;
        }
        let exitdir = reverse_diagdir(exitdir);
        let bits = m.trackdir_bits_for_road(old_tile, self.rtt) & EXITDIR_REACHES_TRACKDIRS[exitdir as usize];
        (bits != 0).then_some(Followed { new_tile: old_tile, new_td_bits: bits, exitdir, is_bridge: false, tiles_skipped: 0 })
    }

    /// `CFollowTrackRoad::Follow`: follow `old_td` from `old_tile`; `None` when there is no way.
    pub fn follow(&self, m: &MapState, old_tile: TileIndex, old_td: u8) -> Option<Followed> {
        let exitdir = trackdir_to_exitdir(old_td);

        /* ForcedReverse: depots, single tram bits and bay road stops cause reversing. */
        if m.is_road_depot_tile(old_tile) {
            let depot_dir = m.road_depot_direction(old_tile);
            if depot_dir != exitdir {
                return Some(self.reversed(old_tile, old_td, depot_dir));
            }
        }
        if (self.is_tram() && m.single_tram_bit(old_tile) == Some(reverse_diagdir(exitdir)))
            || (m.is_bay_road_stop_tile(old_tile) && m.bay_road_stop_dir(old_tile) == reverse_diagdir(exitdir))
        {
            return Some(self.reversed(old_tile, old_td, reverse_diagdir(exitdir)));
        }

        /* CanExitOldTile: bay road stops, single tram bits and depots are left in one direction only. */
        if m.is_bay_road_stop_tile(old_tile) && m.bay_road_stop_dir(old_tile) != exitdir {
            return None;
        }
        if self.is_tram() && m.single_tram_bit(old_tile).is_some_and(|d| d != exitdir) {
            return None;
        }
        if m.is_road_depot_tile(old_tile) && m.road_depot_direction(old_tile) != exitdir {
            return None;
        }

        /* FollowTileExit */
        let (new_tile, is_bridge, is_tunnel, tiles_skipped) =
            if m.is_tile_type(old_tile, TileType::TunnelBridge) && m.tunnel_bridge_direction(old_tile) == exitdir {
                if m.is_tunnel(old_tile) {
                    let t = m.other_tunnel_end(old_tile);
                    (t, false, true, m.tunnel_bridge_length(t, old_tile))
                } else {
                    let t = m.other_bridge_end(old_tile);
                    (t, true, false, m.tunnel_bridge_length(t, old_tile))
                }
            } else {
                (m.tile_add_diagdir(old_tile, exitdir as usize), false, false, 0)
            };

        /* QueryNewTileTrackStatus */
        let mut new_td_bits = m.trackdir_bits_for_road(new_tile, self.rtt);
        if new_td_bits == 0 {
            return self.try_reverse(m, old_tile, exitdir);
        }
        new_td_bits &= EXITDIR_REACHES_TRACKDIRS[exitdir as usize];
        if new_td_bits == 0 || !self.can_enter_new_tile(m, new_tile, exitdir, is_tunnel, is_bridge) {
            /* A road vehicle (not a tram) at the end of the road can reverse. */
            return self.try_reverse(m, old_tile, exitdir);
        }
        Some(Followed { new_tile, new_td_bits, exitdir, is_bridge, tiles_skipped })
    }

    /// `CanEnterNewTile`.
    fn can_enter_new_tile(&self, m: &MapState, new_tile: TileIndex, exitdir: u8, is_tunnel: bool, is_bridge: bool) -> bool {
        /* Bay road stops can be entered from one direction only. */
        if m.is_bay_road_stop_tile(new_tile) && reverse_diagdir(m.bay_road_stop_dir(new_tile)) != exitdir {
            return false;
        }
        /* Single tram bits can only be entered from one direction. */
        if self.is_tram() && m.single_tram_bit(new_tile).is_some_and(|d| d != reverse_diagdir(exitdir)) {
            return false;
        }
        /* Depots can be entered from one direction only, and only our own. */
        if m.is_road_depot_tile(new_tile) {
            if reverse_diagdir(m.road_depot_direction(new_tile)) != exitdir {
                return false;
            }
            if m.tile_owner(new_tile) != self.owner {
                return false;
            }
        }
        /* Road transport is possible only on compatible road types. */
        let rt = m.road_type(new_tile, self.rtt);
        if self.compatible_roadtypes & (1u64 << rt) == 0 {
            return false;
        }
        /* Tunnel holes and bridge ramps can be entered only from the proper direction. */
        if m.is_tile_type(new_tile, TileType::TunnelBridge) {
            let crossed = if m.is_tunnel(new_tile) { is_tunnel } else { is_bridge };
            if !crossed && m.tunnel_bridge_direction(new_tile) != exitdir {
                return false;
            }
        }
        true
    }

    /// `GetSpeedLimit` on the old tile of a follow: bridges and road types; `i32::MAX` without limit.
    pub fn speed_limit(&self, m: &MapState, old_tile: TileIndex, bridge_speeds: &[u16], roadtype_speeds: &[u16]) -> i32 {
        let mut max_speed = i32::MAX;
        if m.is_bridge_tile(old_tile) {
            let spd = bridge_speeds[m.bridge_type(old_tile) as usize] as i32 * 2;
            max_speed = max_speed.min(spd);
        }
        /* The speed of road types is already in road vehicle units. */
        let road_speed = roadtype_speeds[m.road_type(old_tile, self.rtt) as usize];
        if road_speed > 0 {
            max_speed = max_speed.min(road_speed as i32);
        }
        max_speed
    }
}
