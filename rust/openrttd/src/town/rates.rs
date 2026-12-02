/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the town growth rate, growth state and ratings of `src/town_cmd.cpp` (`TownTickHandler`,
//! `UpdateTownGrowCounter`, `GetNormalGrowthRate`, `UpdateTownGrowthRate`, `UpdateTownGrowth`, `UpdateTownRating`).
//! The stations near a town, the cargo goals, the companies, growing the town and redraws are C++ callbacks.

use super::growth::{TEM_BUILDINGS, TEM_ROADS, chance16};
use std::ffi::c_void;

/// `TownFlag` bits.
const TF_IS_GROWING: u8 = 1 << 0;
const TF_CUSTOM_GROWTH: u8 = 1 << 3;
/// `TOWN_GROWTH_RATE_NONE`.
const TOWN_GROWTH_RATE_NONE: u16 = 0xFFFF;
/// `MAX_TOWN_GROWTH_TICKS`.
const MAX_TOWN_GROWTH_TICKS: u16 = 930;
/// `Ticks::TOWN_GROWTH_TICKS`.
const TOWN_GROWTH_TICKS: i32 = 70;
/// Rating constants.
const RATING_MINIMUM: i32 = -1000;
const RATING_MAXIMUM: i32 = 1000;
const RATING_GROWTH_MAXIMUM: i32 = 200;
const RATING_GROWTH_UP_STEP: i32 = 5;
const RATING_STATION_UP_STEP: i32 = 12;
const RATING_STATION_DOWN_STEP: i32 = -15;
/// `MAX_COMPANIES`.
const MAX_COMPANIES: usize = 15;

/// The growth and rating state of a town, pointing into the C++ `Town`.
#[repr(C)]
pub struct RateTown {
    pub town: *mut c_void,
    pub growth_rate: *mut u16,
    pub grow_counter: *mut u16,
    /// `TownFlags`.
    pub flags: *mut u8,
    /// `ratings`, indexed by company.
    pub ratings: *mut i16,
    pub num_houses: u32,
    pub fund_buildings_months: u8,
    pub larger_town: bool,
}

/// A station near a town (in the search order).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NearStation {
    /// `time_since_load <= 20 || time_since_unload <= 20`.
    pub active: bool,
    /// `Company::IsValidID(owner)`.
    pub owner_is_company: bool,
    pub owner: u8,
}

/// What the town rates need from C++, set once at start-up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RatesHost {
    /// The stations near a town (`ForAllStationsNearTown`), passed in order to `f`.
    pub stations_near: unsafe extern "C" fn(town: *mut c_void, ctx: *mut c_void, f: unsafe extern "C" fn(ctx: *mut c_void, st: NearStation)),
    /// Whether the cargo goals of the town are reached (the goal loop of `UpdateTownGrowth`).
    pub goals_reached: unsafe extern "C" fn(town: *mut c_void) -> bool,
    /// The valid companies, a bit per company.
    pub valid_companies: unsafe extern "C" fn() -> u16,
    /// `GrowTown`.
    pub grow: unsafe extern "C" fn(town: *mut c_void, modes: u8) -> bool,
    /// `SetWindowDirty(WindowClass::TownView, ...)`.
    pub view_dirty: unsafe extern "C" fn(town: *mut c_void),
    /// `SetWindowDirty(WindowClass::TownAuthority, ...)`.
    pub authority_dirty: unsafe extern "C" fn(town: *mut c_void),
    /// `_settings_game.economy.town_growth_rate`.
    pub town_growth_rate: *const u8,
    /// `_settings_game.economy.allow_town_roads`.
    pub allow_town_roads: *const bool,
}

static mut HOST: Option<RatesHost> = None;

fn host() -> &'static RatesHost {
    // SAFETY: written once at start-up, before the game runs.
    unsafe { (*(&raw const HOST)).as_ref().expect("town rates host not initialised") }
}

macro_rules! call {
    ($f:ident($($a:expr),*)) => {
        unsafe { (host().$f)($($a),*) }
    };
}

/// The stations near a town, in the search order.
fn stations_near(t: &RateTown) -> Vec<NearStation> {
    unsafe extern "C" fn push(ctx: *mut c_void, st: NearStation) {
        unsafe { (*(ctx as *mut Vec<NearStation>)).push(st) };
    }
    let mut v = Vec::new();
    call!(stations_near(t.town, &mut v as *mut Vec<NearStation> as *mut c_void, push));
    v
}

/// `CountActiveStations`.
fn count_active_stations(t: &RateTown) -> i32 {
    stations_near(t).iter().filter(|s| s.active).count() as i32
}

/// `TownTicksToGameTicks`.
fn town_ticks_to_game_ticks(ticks: u16) -> u16 {
    ((ticks.min(MAX_TOWN_GROWTH_TICKS) as i32 + 1) * TOWN_GROWTH_TICKS - 1) as u16
}

impl RateTown {
    // The state lives in the C++ town, not in self.
    #[allow(clippy::mut_from_ref)]
    fn flags(&self) -> &mut u8 {
        // SAFETY: points into the live C++ town.
        unsafe { &mut *self.flags }
    }
    #[allow(clippy::mut_from_ref)]
    fn growth_rate(&self) -> &mut u16 {
        unsafe { &mut *self.growth_rate }
    }
    #[allow(clippy::mut_from_ref)]
    fn grow_counter(&self) -> &mut u16 {
        unsafe { &mut *self.grow_counter }
    }

    /// `UpdateTownGrowCounter`: keep the relative progress after a growth rate change.
    fn update_grow_counter(&self, prev_growth_rate: u16) {
        let rate = *self.growth_rate();
        if rate == TOWN_GROWTH_RATE_NONE {
            return;
        }
        if prev_growth_rate == TOWN_GROWTH_RATE_NONE {
            *self.grow_counter() = rate.min(*self.grow_counter());
            return;
        }
        // `RoundDivSU`.
        let a = *self.grow_counter() as u32 * (rate as u32 + 1);
        let b = prev_growth_rate as u32 + 1;
        *self.grow_counter() = ((a + b / 2) / b) as u16;
    }

    /// `GetNormalGrowthRate`: the growth rate without a custom one (as Normal when growth is disabled).
    fn normal_growth_rate(&self) -> u16 {
        // Unserviced and unfunded towns get an additional malus in `UpdateTownGrowth`, so 320 is not better than 420.
        const GROW_COUNT_VALUES: [[u16; 6]; 2] = [
            // Fund new buildings has been activated.
            [120, 120, 120, 100, 80, 60],
            // Normal values.
            [320, 420, 300, 220, 160, 100],
        ];
        let n = count_active_stations(self);
        let mut m = GROW_COUNT_VALUES[if self.fund_buildings_months != 0 { 0 } else { 1 }][n.min(5) as usize];
        let setting = unsafe { *host().town_growth_rate } as u32;
        let growth_multiplier = if setting != 0 { setting - 1 } else { 1 };
        m >>= growth_multiplier;
        if self.larger_town {
            m /= 2;
        }
        town_ticks_to_game_ticks((m as u32 / (self.num_houses / 50 + 1)) as u16)
    }

    /// `UpdateTownGrowthRate`.
    pub fn update_growth_rate(&self) {
        if *self.flags() & TF_CUSTOM_GROWTH != 0 {
            return;
        }
        let old_rate = *self.growth_rate();
        *self.growth_rate() = self.normal_growth_rate();
        self.update_grow_counter(old_rate);
        call!(view_dirty(self.town));
    }

    /// `UpdateTownGrowth`: whether the town grows.
    pub fn update_growth(&self) {
        self.update_growth_rate();

        *self.flags() &= !TF_IS_GROWING;
        call!(view_dirty(self.town));

        let setting = unsafe { *host().town_growth_rate };
        if setting == 0 && self.fund_buildings_months == 0 {
            return;
        }
        // Without funding all goals have to be reached.
        if self.fund_buildings_months == 0 && !call!(goals_reached(self.town)) {
            return;
        }

        if *self.flags() & TF_CUSTOM_GROWTH != 0 {
            if *self.growth_rate() != TOWN_GROWTH_RATE_NONE {
                *self.flags() |= TF_IS_GROWING;
            }
            call!(view_dirty(self.town));
            return;
        }

        if self.fund_buildings_months == 0 && count_active_stations(self) == 0 && !chance16(1, 12) {
            return;
        }

        *self.flags() |= TF_IS_GROWING;
        call!(view_dirty(self.town));
    }

    /// `UpdateTownRating`: the monthly change of the company ratings.
    pub fn update_rating(&self) {
        // SAFETY: the C++ array of ratings by company.
        let ratings = unsafe { std::slice::from_raw_parts_mut(self.ratings, MAX_COMPANIES) };
        // Increase low company ratings.
        let companies = call!(valid_companies());
        for (c, r) in ratings.iter_mut().enumerate() {
            if companies & (1 << c) != 0 && (*r as i32) < RATING_GROWTH_MAXIMUM {
                *r = RATING_GROWTH_MAXIMUM.min(*r as i32 + RATING_GROWTH_UP_STEP) as i16;
            }
        }

        for st in stations_near(self) {
            if !st.owner_is_company {
                continue;
            }
            let r = &mut ratings[st.owner as usize];
            if st.active {
                *r = (*r as i32 + RATING_STATION_UP_STEP).min(i16::MAX as i32) as i16;
            } else {
                *r = (*r as i32 + RATING_STATION_DOWN_STEP).max(i16::MIN as i32) as i16;
            }
        }

        // Clamp all ratings to valid values.
        for r in ratings.iter_mut() {
            *r = (*r as i32).clamp(RATING_MINIMUM, RATING_MAXIMUM) as i16;
        }

        call!(authority_dirty(self.town));
    }

    /// `TownTickHandler`: count down to the next growth.
    pub fn tick(&self) {
        if *self.flags() & TF_IS_GROWING == 0 {
            return;
        }
        let mut modes = TEM_BUILDINGS;
        if unsafe { *host().allow_town_roads } {
            modes |= TEM_ROADS;
        }
        let mut i = *self.grow_counter() as i32 - 1;
        if i < 0 {
            i = if call!(grow(self.town, modes)) {
                *self.growth_rate() as i32
            } else {
                // Wait a bit before retrying after a failed growth.
                (*self.growth_rate()).min((TOWN_GROWTH_TICKS - 1) as u16) as i32
            };
        }
        *self.grow_counter() = i as u16;
    }
}

/// The C ABI of the town rates.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// Install the C++ callbacks of the town rates.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_town_rates_init(h: RatesHost) {
        unsafe { *(&raw mut HOST) = Some(h) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_update_growth_rate(t: *const RateTown) {
        unsafe { (*t).update_growth_rate() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_update_growth(t: *const RateTown) {
        unsafe { (*t).update_growth() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_update_rating(t: *const RateTown) {
        unsafe { (*t).update_rating() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_tick(t: *const RateTown) {
        unsafe { (*t).tick() }
    }
}
