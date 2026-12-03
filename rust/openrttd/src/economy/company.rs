/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the monthly company statistics of `src/economy.cpp` (`CompaniesGenStatistics`, `CompanyCheckBankrupt`)
//! and of the infrastructure maintenance costs (`RailMaintenanceCost`, `SignalMaintenanceCost`,
//! `RoadMaintenanceCost`, `CanalMaintenanceCost`, `StationMaintenanceCost`). News, script events, company removal,
//! admin updates, the airport costs and the score stay C++.

use super::score::CompanyEconomyEntry;
use crate::core::math::int_sqrt;

/// `MAX_HISTORY_QUARTERS`.
pub const MAX_HISTORY_QUARTERS: usize = 24;

/// The infrastructure of a company and the prices and multipliers of its maintenance.
#[repr(C)]
pub struct MaintenanceInput {
    /// `CompanyInfrastructure::rail`, `road` (by type), `signal`, `water` and `station`.
    pub rail: *const u32,
    pub road: *const u32,
    pub signal: u32,
    pub water: u32,
    pub station: u32,
    /// The maintenance multipliers of the rail and road types.
    pub rail_multipliers: *const u16,
    pub road_multipliers: *const u16,
    /// The road types that are roads (not trams), a bit per type.
    pub road_is_road: u64,
    /// Number of rail and road types.
    pub rail_types: u32,
    pub road_types: u32,
    /// `_price` of `InfrastructureRail`, `InfrastructureRoad`, `InfrastructureWater` and `InfrastructureStation`.
    pub price_rail: i64,
    pub price_road: i64,
    pub price_water: i64,
    pub price_station: i64,
    /// `AirportMaintenanceCost(owner)`.
    pub airport: i64,
}

/// `price * a * b * (1 + IntSqrt(total)) >> shift`, saturating like `OverflowSafeInt64` except for the shift.
fn cost(price: i64, multiplier: i64, num: u32, total: u32, shift: u32) -> i64 {
    price.saturating_mul(multiplier).saturating_mul(num as i64).saturating_mul(1 + int_sqrt(total) as i64) >> shift
}

/// The monthly infrastructure maintenance of a company.
pub fn maintenance(i: &MaintenanceInput) -> i64 {
    // SAFETY: arrays of the given numbers of types.
    let (rail, road, rail_mul, road_mul) = unsafe {
        (
            std::slice::from_raw_parts(i.rail, i.rail_types as usize),
            std::slice::from_raw_parts(i.road, i.road_types as usize),
            std::slice::from_raw_parts(i.rail_multipliers, i.rail_types as usize),
            std::slice::from_raw_parts(i.road_multipliers, i.road_types as usize),
        )
    };
    let mut total = 0i64;
    let rail_total = rail.iter().fold(0u32, |a, &n| a.wrapping_add(n));
    for (rt, &n) in rail.iter().enumerate() {
        if n != 0 {
            // 4 bits fraction for the multiplier and 7 bits scaling.
            total = total.saturating_add(cost(i.price_rail, rail_mul[rt] as i64, n, rail_total, 11));
        }
    }
    // 1 bit fraction for the multiplier and 7 bits scaling.
    total = total.saturating_add(cost(i.price_rail, 15, i.signal, i.signal, 8));
    let (mut road_total, mut tram_total) = (0u32, 0u32);
    for (rt, &n) in road.iter().enumerate() {
        if i.road_is_road & (1 << rt) != 0 {
            road_total = road_total.wrapping_add(n);
        } else {
            tram_total = tram_total.wrapping_add(n);
        }
    }
    for (rt, &n) in road.iter().enumerate() {
        if n != 0 {
            let t = if i.road_is_road & (1 << rt) != 0 { road_total } else { tram_total };
            total = total.saturating_add(cost(i.price_road, road_mul[rt] as i64, n, t, 12));
        }
    }
    // 6 bits scaling.
    total = total.saturating_add(cost(i.price_water, 1, i.water, i.water, 6));
    // 7 bits scaling.
    total = total.saturating_add(cost(i.price_station, 1, i.station, i.station, 7));
    total.saturating_add(i.airport)
}

/// The outcome of a month of `CompanyCheckBankrupt`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BankruptStep {
    /// 0: nothing, 1: the company has money again, 2: warn, 3: offer for sale, 4: remove.
    pub action: u8,
    /// The admin port needs an update.
    pub admin_update: bool,
}

/// `CeilDiv(a, 3)`.
fn ceil_div3(a: i32) -> i32 {
    (a + 2) / 3
}

/// The state change of `CompanyCheckBankrupt` for a month.
pub fn bankrupt_step(infinite_money: bool, money: i64, loan: i64, max_loan: i64, months: &mut u8) -> BankruptStep {
    // If "Infinite money" setting is on, companies should not go bankrupt.
    if infinite_money {
        return BankruptStep { action: 0, admin_update: false };
    }

    // If the company has money again, it does not go bankrupt.
    let neg_max_loan = if max_loan == i64::MIN { i64::MAX } else { -max_loan };
    if money.saturating_sub(loan) >= neg_max_loan {
        let previous = ceil_div3(*months as i32);
        *months = 0;
        return BankruptStep { action: 1, admin_update: previous != 0 };
    }

    *months = months.wrapping_add(1);
    let m = *months as i32;
    let action = match m {
        0..=3 | 5 | 6 | 8 | 9 => 0,
        // Warn about bankruptcy after 3 months.
        4 => 2,
        // Offer company for sale after 6 months.
        7 => 3,
        // Bankrupt company after 6 months (if the company has no value) or latest after 9 months.
        _ => 4,
    };
    BankruptStep { action, admin_update: ceil_div3(m) != ceil_div3(m - 1) }
}

/// The quarterly rotation of the economy history of a company.
pub fn quarter_rollover(old: &mut [CompanyEconomyEntry; MAX_HISTORY_QUARTERS], cur: &mut CompanyEconomyEntry, num_valid: &mut u8) {
    // Drop the oldest history off the end.
    old.copy_within(0..MAX_HISTORY_QUARTERS - 1, 1);
    old[0] = *cur;
    *cur = CompanyEconomyEntry { income: 0, expenses: 0, delivered_cargo: [0; 64], performance_history: 0, company_value: 0 };
    if *num_valid as usize != MAX_HISTORY_QUARTERS {
        *num_valid += 1;
    }
}

/// The C ABI of the monthly company statistics.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_company_maintenance(i: *const MaintenanceInput) -> i64 {
        maintenance(unsafe { &*i })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_company_bankrupt_step(infinite_money: bool, money: i64, loan: i64, max_loan: i64, months: *mut u8) -> BankruptStep {
        bankrupt_step(infinite_money, money, loan, max_loan, unsafe { &mut *months })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_company_quarter_rollover(
        old: *mut [CompanyEconomyEntry; MAX_HISTORY_QUARTERS],
        cur: *mut CompanyEconomyEntry,
        num_valid: *mut u8,
    ) {
        unsafe { quarter_rollover(&mut *old, &mut *cur, &mut *num_valid) }
    }
}
