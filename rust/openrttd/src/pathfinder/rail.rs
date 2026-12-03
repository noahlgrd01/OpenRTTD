/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Railways on the map for trains: rail, signal and reservation accessors (`src/rail_map.h`, rail parts of
//! `src/station_map.h`, `src/road_map.h`, `src/tunnelbridge_map.h`, `GetReservedTrackbits` of `src/pbs.cpp`),
//! `GetTileTrackStatus(tile, TransportType::Rail)` without the signal states, the platform lengths, and the rail
//! track follower `CFollowTrackRail` with its variants (`src/pathfinder/follow_track.hpp`).

use super::track::{
    EXITDIR_REACHES_TRACKDIRS, crosses_trackdirs, diagdir_to_diag_track, reverse_diagdir, track_bits_to_trackdir_bits, trackdir_bits_to_track_bits,
    trackdir_to_exitdir,
};
use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};

pub const INVALID_RAILTYPE: u8 = 0xFF;

const RAIL_TILE_NORMAL: u8 = 0;
const RAIL_TILE_SIGNALS: u8 = 1;
const RAIL_TILE_DEPOT: u8 = 3;
const STATION_RAIL: u8 = 0;
const STATION_RAIL_WAYPOINT: u8 = 7;
const TRANSPORT_RAIL: u8 = 0;

/// `SignalType` values.
pub mod signal_type {
    pub const BLOCK: u8 = 0;
    pub const ENTRY: u8 = 1;
    pub const EXIT: u8 = 2;
    pub const COMBO: u8 = 3;
    pub const PATH: u8 = 4;
    pub const PATH_ONE_WAY: u8 = 5;
}

/// `IsPbsSignal`.
pub fn is_pbs_signal(s: u8) -> bool {
    s == signal_type::PATH || s == signal_type::PATH_ONE_WAY
}

/// `_signal_along_trackdir`.
const SIGNAL_ALONG_TRACKDIR: [u8; 14] = [0x8, 0x8, 0x8, 0x2, 0x4, 0x1, 0, 0, 0x4, 0x4, 0x4, 0x1, 0x8, 0x2];

/// `TrackToOppositeTrack`.
fn opposite_track(t: u8) -> u8 {
    [0, 1, 3, 2, 5, 4][t as usize]
}

/// `TracksOverlap`: more than one track, except the two parallel horizontal or vertical tracks.
pub fn tracks_overlap(bits: u8) -> bool {
    if bits == 0x0C || bits == 0x30 {
        return false;
    }
    bits & bits.wrapping_sub(1) != 0
}

/// `bits` when `cond`, else none.
fn only_if(cond: bool, bits: u8) -> u8 {
    if cond { bits } else { 0 }
}

/// `ReverseTrackdir`.
pub fn reverse_trackdir(td: u8) -> u8 {
    td ^ 8
}

impl MapState {
    /// `GetRailTileType` of a rail tile.
    pub fn rail_tile_type(&self, t: TileIndex) -> u8 {
        self.base(t).m5 >> 6
    }

    /// `IsPlainRailTile`.
    pub fn is_plain_rail_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Railway) && self.rail_tile_type(t) <= RAIL_TILE_SIGNALS
    }

    /// `IsRailDepotTile`.
    pub fn is_rail_depot_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Railway) && self.rail_tile_type(t) == RAIL_TILE_DEPOT
    }

    /// `GetTrackBits` of a plain rail tile.
    pub fn track_bits(&self, t: TileIndex) -> u8 {
        self.base(t).m5 & 0x3F
    }

    /// `GetRailDepotDirection`.
    pub fn rail_depot_direction(&self, t: TileIndex) -> u8 {
        self.base(t).m5 & 3
    }

    /// `GetRailType` (rail, crossing, station and tunnel/bridge tiles).
    pub fn rail_type(&self, t: TileIndex) -> u8 {
        (self.ext(t).m8 & 0x3F) as u8
    }

    /// `HasStationRail` of a station tile: a rail station or waypoint.
    pub fn has_station_rail(&self, t: TileIndex) -> bool {
        matches!(self.station_type(t), STATION_RAIL | STATION_RAIL_WAYPOINT)
    }

    /// `HasStationTileRail`.
    pub fn has_station_tile_rail(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Station) && self.has_station_rail(t)
    }

    /// `IsRailStationTile`.
    pub fn is_rail_station_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Station) && self.station_type(t) == STATION_RAIL
    }

    /// `IsRailWaypointTile`.
    pub fn is_rail_waypoint_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::Station) && self.station_type(t) == STATION_RAIL_WAYPOINT
    }

    /// `IsStationTileBlocked`.
    pub fn is_station_tile_blocked(&self, t: TileIndex) -> bool {
        self.base(t).m3 & 1 != 0
    }

    /// `GetRailStationTrack` (the axis of the station gfx).
    pub fn rail_station_track(&self, t: TileIndex) -> u8 {
        self.base(t).m5 & 1
    }

    /// `HasStationReservation`.
    pub fn has_station_reservation(&self, t: TileIndex) -> bool {
        self.ext(t).m6 & 0x04 != 0
    }

    /// `GetCrossingRailTrack`.
    pub fn crossing_rail_track(&self, t: TileIndex) -> u8 {
        1 - (self.base(t).m5 & 1)
    }

    /// `GetTileRailType`.
    pub fn tile_rail_type(&self, t: TileIndex) -> u8 {
        match TileType::from_bits(self.tile_type(t)) {
            Some(TileType::Railway) => self.rail_type(t),
            Some(TileType::Road) if self.is_level_crossing_tile(t) => self.rail_type(t),
            Some(TileType::Station) if self.has_station_rail(t) => self.rail_type(t),
            Some(TileType::TunnelBridge) if self.tunnel_bridge_transport_type(t) == TRANSPORT_RAIL => self.rail_type(t),
            _ => INVALID_RAILTYPE,
        }
    }

    /// `GetTileTrackStatus(tile, TransportType::Rail).trackdirs`.
    pub fn rail_trackdirs(&self, t: TileIndex) -> u16 {
        let tracks = match TileType::from_bits(self.tile_type(t)) {
            Some(TileType::Railway) => match self.rail_tile_type(t) {
                RAIL_TILE_NORMAL | RAIL_TILE_SIGNALS => self.track_bits(t),
                RAIL_TILE_DEPOT => 1 << diagdir_to_diag_track(self.rail_depot_direction(t)),
                _ => unreachable!(),
            },
            Some(TileType::Road) if self.is_level_crossing_tile(t) => 1 << self.crossing_rail_track(t),
            Some(TileType::Station) if self.has_station_rail(t) && !self.is_station_tile_blocked(t) => 1 << self.rail_station_track(t),
            Some(TileType::TunnelBridge) if self.tunnel_bridge_transport_type(t) == TRANSPORT_RAIL => {
                1 << diagdir_to_diag_track(self.tunnel_bridge_direction(t))
            }
            _ => 0,
        };
        track_bits_to_trackdir_bits(tracks)
    }

    /// `GetReservedTrackbits`.
    pub fn reserved_trackbits(&self, t: TileIndex) -> u8 {
        let b = self.base(t);
        match TileType::from_bits(self.tile_type(t)) {
            Some(TileType::Railway) => {
                if self.rail_tile_type(t) == RAIL_TILE_DEPOT {
                    only_if(b.m5 & 0x10 != 0, 1 << diagdir_to_diag_track(self.rail_depot_direction(t)))
                } else if self.rail_tile_type(t) <= RAIL_TILE_SIGNALS {
                    let track_b = ((b.m2 >> 8) & 7) as u8;
                    if track_b == 0 {
                        return 0;
                    }
                    let track = track_b - 1;
                    let opposite = if b.m2 & (1 << 11) != 0 { 1 << opposite_track(track) } else { 0 };
                    opposite | 1 << track
                } else {
                    0
                }
            }
            Some(TileType::Road) if self.is_level_crossing_tile(t) => only_if(b.m5 & 0x10 != 0, 1 << self.crossing_rail_track(t)),
            Some(TileType::Station) if self.has_station_rail(t) => only_if(self.has_station_reservation(t), 1 << self.rail_station_track(t)),
            Some(TileType::TunnelBridge) if self.tunnel_bridge_transport_type(t) == TRANSPORT_RAIL => {
                only_if(b.m5 & 0x10 != 0, 1 << diagdir_to_diag_track(self.tunnel_bridge_direction(t)))
            }
            _ => 0,
        }
    }

    /// `HasSignalOnTrackdir`.
    pub fn has_signal_on_trackdir(&self, t: TileIndex, td: u8) -> bool {
        self.rail_tile_type(t) == RAIL_TILE_SIGNALS && (self.base(t).m3 >> 4) & SIGNAL_ALONG_TRACKDIR[td as usize] != 0
    }

    /// `GetSignalType`.
    pub fn signal_type(&self, t: TileIndex, track: u8) -> u8 {
        let pos = if track == 3 || track == 5 { 4 } else { 0 };
        ((self.base(t).m2 >> pos) & 7) as u8
    }

    /// `GetSignalStateByTrackdir`: true when green.
    pub fn signal_green(&self, t: TileIndex, td: u8) -> bool {
        (self.base(t).m4 >> 4) & SIGNAL_ALONG_TRACKDIR[td as usize] != 0
    }

    /// `IsOnewaySignal`.
    pub fn is_oneway_signal(&self, t: TileIndex, track: u8) -> bool {
        self.signal_type(t, track) != signal_type::PATH
    }

    /// `HasOnewaySignalBlockingTrackdir`.
    pub fn has_oneway_signal_blocking_trackdir(&self, t: TileIndex, td: u8) -> bool {
        self.is_tile_type(t, TileType::Railway)
            && self.has_signal_on_trackdir(t, reverse_trackdir(td))
            && !self.has_signal_on_trackdir(t, td)
            && self.is_oneway_signal(t, td & 7)
    }

    /// `IsCompatibleTrainStationTile(test, station)`.
    pub fn is_compatible_train_station_tile(&self, test: TileIndex, station: TileIndex, compatible: &[u64; 64]) -> bool {
        self.is_rail_station_tile(test)
            && !self.is_station_tile_blocked(test)
            && compatible[self.rail_type(test) as usize] & (1u64 << self.rail_type(station)) != 0
            && self.rail_station_track(test) == self.rail_station_track(station)
            && self.station_index(test) == self.station_index(station)
    }

    /// `BaseStation::GetPlatformLength(tile, dir)`: 1 for waypoints.
    pub fn platform_length(&self, tile: TileIndex, dir: u8, compatible: &[u64; 64]) -> u32 {
        if self.is_rail_waypoint_tile(tile) {
            return 1;
        }
        let mut t = tile;
        let mut length = 0;
        loop {
            length += 1;
            t = self.tile_add_diagdir(t, dir as usize);
            if !self.is_compatible_train_station_tile(t, tile, compatible) {
                return length;
            }
        }
    }
}

/// Why a rail follow failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowError {
    /// Incompatible rail type (`ErrorCode::RailRoadType`).
    RailType,
    /// No way on (`ErrorCode::NoWay`): no reachable track, wrong side of a depot, tunnel or bridge, other owner.
    Other,
    /// Only 90 degree turns left (`ErrorCode::SharpTurn`).
    SharpTurn,
}

/// The result of a successful rail follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RailFollowed {
    pub old_tile: TileIndex,
    pub new_tile: TileIndex,
    pub new_td_bits: u16,
    pub exitdir: u8,
    pub is_station: bool,
    pub is_tunnel: bool,
    pub is_bridge: bool,
    pub tiles_skipped: u32,
}

/// The rail types and settings the follower works with.
#[derive(Debug, Clone, Copy)]
pub struct RailFollower<'a> {
    pub owner: u8,
    /// Rail types the train can use (empty: any).
    pub railtypes: u64,
    /// 90 degree turns are allowed by the pathfinder variant (`!forbid_90_deg`).
    pub allow_90deg: bool,
    /// For each rail type, the rail types compatible with it (`RailTypeInfo::compatible_railtypes`).
    pub compatible: &'a [u64; 64],
    /// For each rail type: bit 0 `RailTypeFlag::Allow90Deg`, bit 1 `RailTypeFlag::Disallow90Deg`.
    pub flags_90deg: &'a [u8; 64],
}

impl RailFollower<'_> {
    /// `Rail90DegTurnDisallowed(rt1, rt2, def)`.
    pub fn turn_90deg_disallowed(&self, rt1: u8, rt2: u8, def: bool) -> bool {
        if rt1 == INVALID_RAILTYPE || rt2 == INVALID_RAILTYPE {
            return def;
        }
        let disallowed = |rt: u8| {
            let f = self.flags_90deg[rt as usize];
            f & 2 != 0 || (f & 1 == 0 && def)
        };
        disallowed(rt1) || disallowed(rt2)
    }

    /// `CFollowTrackRail::Follow`.
    pub fn follow(&self, m: &MapState, old_tile: TileIndex, old_td: u8) -> Result<RailFollowed, FollowError> {
        let exitdir = trackdir_to_exitdir(old_td);

        /* ForcedReverse: rail depots cause reversing. */
        if m.is_rail_depot_tile(old_tile) {
            let depot_dir = m.rail_depot_direction(old_tile);
            if depot_dir != exitdir {
                return Ok(RailFollowed {
                    old_tile,
                    new_tile: old_tile,
                    new_td_bits: 1 << reverse_trackdir(old_td),
                    exitdir: depot_dir,
                    is_station: false,
                    is_tunnel: false,
                    is_bridge: false,
                    tiles_skipped: 0,
                });
            }
        }

        /* FollowTileExit */
        let (mut new_tile, is_bridge, is_tunnel, mut tiles_skipped) =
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
        let is_station = !is_bridge && !is_tunnel && m.has_station_tile_rail(new_tile);

        /* QueryNewTileTrackStatus */
        let mut new_td_bits = if m.is_plain_rail_tile(new_tile) { track_bits_to_trackdir_bits(m.track_bits(new_tile)) } else { m.rail_trackdirs(new_tile) };
        if new_td_bits == 0 {
            return Err(FollowError::Other);
        }
        new_td_bits &= EXITDIR_REACHES_TRACKDIRS[exitdir as usize];
        if new_td_bits == 0 {
            return Err(FollowError::Other);
        }

        /* CanEnterNewTile */
        if m.is_rail_depot_tile(new_tile) && reverse_diagdir(m.rail_depot_direction(new_tile)) != exitdir {
            return Err(FollowError::Other);
        }
        /* Rail transport is possible only on tiles with the same owner as the vehicle. */
        if m.tile_owner(new_tile) != self.owner {
            return Err(FollowError::Other);
        }
        /* Rail transport is possible only on compatible rail types. */
        if self.railtypes != 0 {
            let rt = m.tile_rail_type(new_tile);
            if rt == INVALID_RAILTYPE || self.railtypes & (1u64 << rt) == 0 {
                return Err(FollowError::RailType);
            }
        }
        /* Tunnel holes and bridge ramps can be entered only from the proper direction. */
        if m.is_tile_type(new_tile, TileType::TunnelBridge) {
            let crossed = if m.is_tunnel(new_tile) { is_tunnel } else { is_bridge };
            if !crossed && m.tunnel_bridge_direction(new_tile) != exitdir {
                return Err(FollowError::Other);
            }
        }
        /* Rail stations: go to the end of the platform. */
        if is_station {
            let length = m.platform_length(new_tile, trackdir_to_exitdir(old_td), self.compatible);
            tiles_skipped = length - 1;
            for _ in 0..tiles_skipped {
                new_tile = m.tile_add_diagdir(new_tile, exitdir as usize);
            }
        }

        /* 90 degree turns. */
        if self.turn_90deg_disallowed(m.tile_rail_type(old_tile), m.tile_rail_type(new_tile), !self.allow_90deg) {
            new_td_bits &= !crosses_trackdirs(old_td);
            if new_td_bits == 0 {
                return Err(FollowError::SharpTurn);
            }
        }
        Ok(RailFollowed { old_tile, new_tile, new_td_bits, exitdir, is_station, is_tunnel, is_bridge, tiles_skipped })
    }

    /// `MaskReservedTracks`: remove the reserved trackdirs and those crossing a reservation; false when none
    /// is left.
    pub fn mask_reserved_tracks(&self, m: &MapState, f: &mut RailFollowed) -> bool {
        if f.is_station {
            /* Check the skipped station tiles as well. */
            let back = reverse_diagdir(f.exitdir) as usize;
            let mut t = f.new_tile;
            for _ in 0..f.tiles_skipped {
                t = m.tile_add_diagdir(t, back);
                if m.has_station_reservation(t) {
                    f.new_td_bits = 0;
                    return false;
                }
            }
        }
        let reserved = m.reserved_trackbits(f.new_tile);
        f.new_td_bits &= !track_bits_to_trackdir_bits(reserved);
        let tracks = trackdir_bits_to_track_bits(f.new_td_bits);
        for t in 0..6u8 {
            if tracks & (1 << t) != 0 && tracks_overlap(reserved | 1 << t) {
                f.new_td_bits &= !track_bits_to_trackdir_bits(1 << t);
            }
        }
        f.new_td_bits != 0
    }

    /// `GetSpeedLimit` on the old tile of a follow: bridges and rail types; `i32::MAX` without limit.
    pub fn speed_limit(m: &MapState, old_tile: TileIndex, bridge_speeds: &[u16], railtype_speeds: &[u16; 64]) -> i32 {
        let mut max_speed = i32::MAX;
        if m.is_bridge_tile(old_tile) {
            max_speed = max_speed.min(bridge_speeds[m.bridge_type(old_tile) as usize] as i32);
        }
        let rail_speed = railtype_speeds[m.rail_type(old_tile) as usize];
        if rail_speed > 0 {
            max_speed = max_speed.min(rail_speed as i32);
        }
        max_speed
    }
}
