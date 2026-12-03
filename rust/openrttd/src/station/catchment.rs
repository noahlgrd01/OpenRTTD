/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the catchment geometry of stations (`src/station.cpp`): `GetTileCatchmentRadius`,
//! `Station::GetCatchmentRadius`, `OrthogonalTileArea::Expand` and the tiles covered by `RecomputeCatchment`.
//! The bitmap of the catchment, and the towns and industries near the station, stay C++.

#![allow(clippy::deref_addrof)]

use crate::map::tile::TileType;
use crate::map::{MapState, TileIndex};
use std::ffi::c_void;

/// `CA_NONE`, `CA_BUS`, `CA_TRUCK`, `CA_TRAIN`, `CA_DOCK` and `CA_UNMODIFIED`.
const CA_NONE: u32 = 0;
const CA_BUS: u32 = 3;
const CA_TRUCK: u32 = 3;
const CA_TRAIN: u32 = 4;
const CA_DOCK: u32 = 5;
const CA_UNMODIFIED: u32 = 4;

/// `StationType`.
const STATION_RAIL: u8 = 0;
const STATION_AIRPORT: u8 = 1;
const STATION_TRUCK: u8 = 2;
const STATION_BUS: u8 = 3;
const STATION_OILRIG: u8 = 4;
const STATION_DOCK: u8 = 5;

/// The parts of a station that decide its catchment.
#[repr(C)]
pub struct CatchmentStation {
    pub index: u16,
    /// `BaseStation::spread`.
    pub spread_tile: u32,
    pub spread_w: u16,
    pub spread_h: u16,
    /// `_settings_game.station.modified_catchment`.
    pub modified: bool,
    pub has_bus_stops: bool,
    pub has_truck_stops: bool,
    pub has_train_station: bool,
    pub has_ship_station: bool,
    pub has_airport: bool,
    /// `AirportSpec::catchment` of the airport.
    pub airport_catchment: u8,
}

/// A tile area (`OrthogonalTileArea`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area {
    pub tile: u32,
    pub w: u16,
    pub h: u16,
}

fn map() -> &'static MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &*(&raw const crate::map::rttd_map) }
}

/// `OrthogonalTileArea::Expand`: grow an area by `rad` tiles on each side, within the map.
pub fn expand(m: &MapState, a: Area, rad: u32) -> Area {
    let (x, y) = (m.tile_x(a.tile) as i32, m.tile_y(a.tile) as i32);
    let rad = rad as i32;
    let sx = (x - rad).max(0);
    let sy = (y - rad).max(0);
    let ex = (x + a.w as i32 + rad).min(m.size_x as i32);
    let ey = (y + a.h as i32 + rad).min(m.size_y as i32);
    Area { tile: m.tile_xy(sx as u32, sy as u32), w: (ex - sx) as u16, h: (ey - sy) as u16 }
}

impl CatchmentStation {
    /// `Station::GetCatchmentRadius`.
    pub fn radius(&self) -> u32 {
        let mut ret = CA_NONE;
        if self.modified {
            if self.has_bus_stops {
                ret = ret.max(CA_BUS);
            }
            if self.has_truck_stops {
                ret = ret.max(CA_TRUCK);
            }
            if self.has_train_station {
                ret = ret.max(CA_TRAIN);
            }
            if self.has_ship_station {
                ret = ret.max(CA_DOCK);
            }
            if self.has_airport {
                ret = ret.max(self.airport_catchment as u32);
            }
        } else if self.has_bus_stops || self.has_truck_stops || self.has_train_station || self.has_ship_station || self.has_airport {
            ret = CA_UNMODIFIED;
        }
        ret
    }

    /// `GetTileCatchmentRadius`.
    fn tile_radius(&self, m: &MapState, tile: TileIndex) -> u32 {
        let t = m.station_type(tile);
        if self.modified {
            match t {
                STATION_RAIL => CA_TRAIN,
                STATION_OILRIG => CA_UNMODIFIED,
                STATION_AIRPORT => self.airport_catchment as u32,
                STATION_TRUCK => CA_TRUCK,
                STATION_BUS => CA_BUS,
                STATION_DOCK => CA_DOCK,
                // Buoys and waypoints.
                _ => CA_NONE,
            }
        } else {
            match t {
                STATION_RAIL | STATION_AIRPORT | STATION_TRUCK | STATION_BUS | STATION_OILRIG | STATION_DOCK => CA_UNMODIFIED,
                _ => CA_NONE,
            }
        }
    }

    /// The area of the catchment and its tiles (`RecomputeCatchment`), passed to `add`; the station has tiles.
    pub fn catchment(&self, mut add: impl FnMut(TileIndex)) -> Area {
        let m = map();
        let spread = Area { tile: self.spread_tile, w: self.spread_w, h: self.spread_h };
        let area = expand(m, spread, self.radius());

        // Loop finding all station tiles.
        for dy in 0..spread.h as u32 {
            for dx in 0..spread.w as u32 {
                let tile = spread.tile + m.tile_xy(dx, dy);
                if !m.is_tile_type(tile, TileType::Station) || m.station_index(tile) != self.index {
                    continue;
                }
                let r = self.tile_radius(m, tile);
                if r == CA_NONE {
                    continue;
                }
                // The tiles around are simply added to the catchment.
                let a = expand(m, Area { tile, w: 1, h: 1 }, r);
                for y in 0..a.h as u32 {
                    for x in 0..a.w as u32 {
                        add(a.tile + m.tile_xy(x, y));
                    }
                }
            }
        }
        area
    }
}

/// The C ABI of the catchment geometry.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_station_catchment_radius(s: *const CatchmentStation) -> u32 {
        unsafe { (*s).radius() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_station_catchment(
        s: *const CatchmentStation,
        ctx: *mut c_void,
        add: unsafe extern "C" fn(ctx: *mut c_void, tile: u32),
    ) -> Area {
        unsafe { (*s).catchment(|t| add(ctx, t)) }
    }
}
