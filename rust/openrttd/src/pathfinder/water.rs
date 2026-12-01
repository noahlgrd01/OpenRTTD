/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Ship tracks on the map: `GetTileTrackStatus(tile, TransportType::Water)` (the water, station, rail and
//! tunnel/bridge tile procs), bridge ends, and the water track follower `CFollowTrackWater`
//! (`src/pathfinder/follow_track.hpp`).

use super::track::{
    EXITDIR_REACHES_TRACKDIRS, TRACK_BIT_ALL, diagdir_to_diag_track, reverse_diagdir, track_bits_to_trackdir_bits, track_index, trackdir_to_exitdir,
};
use crate::map::tile::{TileType, slope};
use crate::map::{MapState, TileIndex};

const WATER_TILE_CLEAR: u8 = 0;
const WATER_TILE_COAST: u8 = 1;
const WATER_TILE_LOCK: u8 = 2;
const WATER_TILE_DEPOT: u8 = 3;

const STATION_BUOY: u8 = 6;
const RAIL_GROUND_HALF_TILE_WATER: u8 = 13;
const TRANSPORT_WATER: u8 = 2;

/// `TRACK_BIT_3WAY_NE`.
const TRACK_BIT_3WAY_NE: u8 = 1 << track_index::X | 1 << track_index::UPPER | 1 << track_index::RIGHT;
/// The tracks touching the NW edge.
const TRACK_BITS_NW_EDGE: u8 = 1 << track_index::Y | 1 << track_index::LEFT | 1 << track_index::UPPER;

impl MapState {
    /// `IsTunnel` of a tunnel/bridge tile.
    pub fn is_tunnel(&self, t: TileIndex) -> bool {
        self.base(t).m5 & 0x80 == 0
    }

    /// `IsBridgeTile`.
    pub fn is_bridge_tile(&self, t: TileIndex) -> bool {
        self.is_tile_type(t, TileType::TunnelBridge) && !self.is_tunnel(t)
    }

    /// `GetTunnelBridgeDirection`.
    pub fn tunnel_bridge_direction(&self, t: TileIndex) -> u8 {
        self.base(t).m5 & 3
    }

    /// `GetTunnelBridgeTransportType`.
    pub fn tunnel_bridge_transport_type(&self, t: TileIndex) -> u8 {
        (self.base(t).m5 >> 2) & 3
    }

    /// `GetOtherBridgeEnd`.
    pub fn other_bridge_end(&self, tile: TileIndex) -> TileIndex {
        let dir = self.tunnel_bridge_direction(tile);
        let back = reverse_diagdir(dir);
        let mut t = tile;
        loop {
            t = self.tile_add_diagdir(t, dir as usize);
            if self.is_bridge_tile(t) && self.tunnel_bridge_direction(t) == back {
                return t;
            }
        }
    }

    /// `GetOtherTunnelEnd`.
    pub fn other_tunnel_end(&self, tile: TileIndex) -> TileIndex {
        let dir = self.tunnel_bridge_direction(tile);
        let back = reverse_diagdir(dir);
        let z = self.tile_z(tile);
        let mut t = tile;
        loop {
            t = self.tile_add_diagdir(t, dir as usize);
            if self.is_tile_type(t, TileType::TunnelBridge) && self.is_tunnel(t) && self.tunnel_bridge_direction(t) == back && self.tile_z(t) == z {
                return t;
            }
        }
    }

    /// `GetTunnelBridgeLength`: the number of tiles between the two ends.
    pub fn tunnel_bridge_length(&self, begin: TileIndex, end: TileIndex) -> u32 {
        let (x1, y1) = (self.tile_x(begin) as i32, self.tile_y(begin) as i32);
        let (x2, y2) = (self.tile_x(end) as i32, self.tile_y(end) as i32);
        ((x2 + y2 - x1 - y1).abs() - 1) as u32
    }

    /// The ship tracks of a tile (`TrackdirBitsToTrackBits(GetTileTrackStatus(tile, TransportType::Water).trackdirs)`).
    pub fn water_tracks(&self, tile: TileIndex) -> u8 {
        let b = self.base(tile);
        match TileType::from_bits(self.tile_type(tile)) {
            Some(TileType::Water) => {
                let mut ts = match b.m5 >> 4 {
                    WATER_TILE_CLEAR => {
                        if self.tile_flat_height(tile).is_some() {
                            TRACK_BIT_ALL
                        } else {
                            0
                        }
                    }
                    WATER_TILE_COAST => match self.tile_slope_z(tile).0 & 0x0F {
                        slope::W => 1 << track_index::RIGHT,
                        slope::S => 1 << track_index::UPPER,
                        slope::E => 1 << track_index::LEFT,
                        slope::N => 1 << track_index::LOWER,
                        _ => 0,
                    },
                    WATER_TILE_LOCK => 1 << diagdir_to_diag_track(b.m5 & 3),
                    WATER_TILE_DEPOT => 1 << ((b.m5 >> 1) & 1),
                    _ => return 0,
                };
                /* NE and NW borders: remove the tracks connecting to the edge. */
                if self.tile_x(tile) == 0 {
                    ts &= !TRACK_BIT_3WAY_NE;
                }
                if self.tile_y(tile) == 0 {
                    ts &= !TRACK_BITS_NW_EDGE;
                }
                ts
            }
            Some(TileType::Station) => {
                /* A buoy is coded as a station, it is always on open water. */
                if (self.ext(tile).m6 >> 3) & 0x0F != STATION_BUOY {
                    return 0;
                }
                let mut ts = TRACK_BIT_ALL;
                if self.tile_x(tile) == 0 {
                    ts &= !TRACK_BIT_3WAY_NE;
                }
                if self.tile_y(tile) == 0 {
                    ts &= !TRACK_BITS_NW_EDGE;
                }
                ts
            }
            Some(TileType::Railway) => {
                /* Half tile slope with water. */
                let plain = b.m5 >> 6 <= 1;
                if !plain || b.m4 & 0x0F != RAIL_GROUND_HALF_TILE_WATER {
                    return 0;
                }
                if !matches!(self.tile_slope_z(tile).0, slope::W | slope::S | slope::E | slope::N) {
                    return 0;
                }
                match b.m5 & TRACK_BIT_ALL {
                    x if x == 1 << track_index::UPPER => 1 << track_index::LOWER,
                    x if x == 1 << track_index::LOWER => 1 << track_index::UPPER,
                    x if x == 1 << track_index::LEFT => 1 << track_index::RIGHT,
                    x if x == 1 << track_index::RIGHT => 1 << track_index::LEFT,
                    _ => unreachable!("half tile water rail with tracks {:#x}", b.m5 & TRACK_BIT_ALL),
                }
            }
            Some(TileType::TunnelBridge) => {
                if self.tunnel_bridge_transport_type(tile) != TRANSPORT_WATER {
                    return 0;
                }
                1 << diagdir_to_diag_track(self.tunnel_bridge_direction(tile))
            }
            _ => 0,
        }
    }

    /// `IsAqueductTile`.
    pub fn is_aqueduct_tile(&self, t: TileIndex) -> bool {
        self.is_bridge_tile(t) && self.tunnel_bridge_transport_type(t) == TRANSPORT_WATER
    }
}

/// The result of a successful [`follow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Followed {
    /// The tile entered.
    pub new_tile: TileIndex,
    /// The trackdirs available on it.
    pub new_td_bits: u16,
    /// The direction the old tile was left in.
    pub exitdir: u8,
    /// An aqueduct was crossed.
    pub is_bridge: bool,
    /// The number of tiles skipped on an aqueduct.
    pub tiles_skipped: u32,
}

/// `CFollowTrackWater::Follow`: follow `old_td` from `old_tile` onto the next tile; `None` when there is no way.
pub fn follow(m: &MapState, old_tile: TileIndex, old_td: u8) -> Option<Followed> {
    let exitdir = trackdir_to_exitdir(old_td);

    /* FollowTileExit: an aqueduct in our direction is crossed in one go. */
    let (new_tile, is_bridge, is_tunnel, tiles_skipped) = if m.is_tile_type(old_tile, TileType::TunnelBridge) && m.tunnel_bridge_direction(old_tile) == exitdir
    {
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
    let mut new_td_bits = track_bits_to_trackdir_bits(m.water_tracks(new_tile));
    if new_td_bits == 0 {
        return None;
    }
    new_td_bits &= EXITDIR_REACHES_TRACKDIRS[exitdir as usize];
    if new_td_bits == 0 {
        return None;
    }

    /* CanEnterNewTile: tunnel holes and bridge ramps can be entered only from the proper direction. */
    if m.is_tile_type(new_tile, TileType::TunnelBridge) {
        let crossed = if m.is_tunnel(new_tile) { is_tunnel } else { is_bridge };
        if !crossed && m.tunnel_bridge_direction(new_tile) != exitdir {
            return None;
        }
    }

    Some(Followed { new_tile, new_td_bits, exitdir, is_bridge, tiles_skipped })
}
