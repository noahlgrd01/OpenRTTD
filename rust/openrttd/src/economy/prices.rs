/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the general economy of `src/economy.cpp`: `AddInflation`, the computation of `RecomputePrices`,
//! `HandleEconomyFluctuations` and the amounts of `CompaniesPayInterest`. `Money` is a saturating 64 bit integer
//! (`OverflowSafeInt64`), except for shifts. The cargo payment rates, news, companies and redraws stay C++.

use crate::core::random::Randomizer;

/// `MAX_INFLATION`.
const MAX_INFLATION: u64 = (1 << (63 - 32)) - 1;
/// `CalendarTime::ORIGINAL_BASE_YEAR` and `ORIGINAL_MAX_YEAR`.
const ORIGINAL_BASE_YEAR: i32 = 1920;
const ORIGINAL_MAX_YEAR: i32 = 2090;
/// `LOAN_INTERVAL`.
const LOAN_INTERVAL: u64 = 10000;
/// `PriceCategory::Running` and `Construction`.
const PRICE_CATEGORY_RUNNING: u8 = 1;
const PRICE_CATEGORY_CONSTRUCTION: u8 = 2;

/// The C++ `Economy`, with the same layout (checked in C++).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Economy {
    pub max_loan: i64,
    pub fluct: i16,
    pub interest_rate: u8,
    pub infl_amount: u8,
    pub infl_amount_pr: u8,
    pub industry_daily_change_counter: u32,
    pub industry_daily_increment: u32,
    pub inflation_prices: u64,
    pub inflation_payment: u64,
    pub old_max_loan_unround: i64,
    pub old_max_loan_unround_fract: u16,
}

/// The C++ `PriceBaseSpec`: the start price and category, followed by fields not used here (checked in C++).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PriceBaseSpec {
    pub start_price: i64,
    pub category: u8,
    pub grf_feature: u8,
    pub fallback_price: u8,
}

/// `AddInflation`: apply a month of inflation; true when inflation is over.
pub fn add_inflation(e: &mut Economy, check_year: bool, year: i32) -> bool {
    // The cargo payment inflation differs from the normal inflation, so the relative amount of money you make with a
    // transport decreases slowly over the 170 years. After a few hundred years we reach a level in which the
    // games will become unplayable as the maximum income will be less than the minimum running cost.
    if check_year && !(ORIGINAL_BASE_YEAR..ORIGINAL_MAX_YEAR).contains(&year) {
        return true;
    }
    if e.inflation_prices == MAX_INFLATION || e.inflation_payment == MAX_INFLATION {
        return true;
    }

    // Approximation for (100 + infl_amount)% ** (1 / 12) - 100%
    e.inflation_prices = e.inflation_prices.wrapping_add(e.inflation_prices.wrapping_mul(e.infl_amount as u64).wrapping_mul(54) >> 16);
    e.inflation_payment = e.inflation_payment.wrapping_add(e.inflation_payment.wrapping_mul(e.infl_amount_pr as u64).wrapping_mul(54) >> 16);

    e.inflation_prices = e.inflation_prices.min(MAX_INFLATION);
    e.inflation_payment = e.inflation_payment.min(MAX_INFLATION);
    false
}

/// `ClampTo<int64_t>` of an unsigned value.
fn clamp_to_i64(v: u64) -> i64 {
    v.min(i64::MAX as u64) as i64
}

/// The computation of `RecomputePrices`: the maximum loan and the prices from their base, the difficulty, the
/// inflation and the NewGRF multipliers.
pub fn recompute_prices(
    e: &mut Economy,
    max_loan: u32,
    vehicle_costs: u8,
    construction_cost: u8,
    specs: &[PriceBaseSpec],
    multipliers: &[i8],
    prices: &mut [i64],
) {
    // Setup maximum loan as a rounded down multiple of LOAN_INTERVAL.
    e.max_loan = clamp_to_i64(((max_loan as u64).wrapping_mul(e.inflation_prices) >> 16) / LOAN_INTERVAL * LOAN_INTERVAL);

    for (i, spec) in specs.iter().enumerate() {
        let mut price = spec.start_price;

        // Apply difficulty settings.
        let m = match spec.category {
            PRICE_CATEGORY_RUNNING => vehicle_costs,
            PRICE_CATEGORY_CONSTRUCTION => construction_cost,
            _ => 1,
        };
        price = price.saturating_mul(match m {
            0 => 6,
            1 => 8, // normalised to 1 below
            2 => 9,
            _ => unreachable!("invalid difficulty"),
        });

        // Apply inflation.
        price = price.saturating_mul(clamp_to_i64(e.inflation_prices));

        // Apply newgrf modifiers, remove fractional part of inflation, and normalise on medium difficulty.
        let shift = multipliers[i] as i32 - 16 - 3;
        if shift >= 0 {
            price <<= shift;
        } else {
            price >>= -shift;
        }

        // Make sure the price does not get reduced to zero. Zero breaks quite a few commands that use a zero cost to
        // see if something got changed or not.
        if price == 0 {
            price = spec.start_price.clamp(-1, 1);
            // No base price should be zero, but be sure.
            assert!(price != 0);
        }
        prices[i] = price;
    }
}

/// `HandleEconomyFluctuations`: 0 without news, 1 when a recession begins, 2 when it ends.
pub fn handle_fluctuations(e: &mut Economy, fluctuating: bool, random: &mut Randomizer) -> u8 {
    if fluctuating {
        // When economy is Fluctuating, decrease counter.
        e.fluct = e.fluct.wrapping_sub(1);
    } else if e.fluct <= 0 {
        // When it's Steady and we are in recession, end it now.
        e.fluct = -12;
    } else {
        // No need to do anything else in other cases.
        return 0;
    }

    if e.fluct == 0 {
        e.fluct = -((random.next() & 3) as i16);
        1
    } else if e.fluct == -12 {
        e.fluct = (random.next() & 0xFF) as i16 + 312;
        2
    } else {
        0
    }
}

/// The amounts of `CompaniesPayInterest` for a company: the loan interest of this month and the other costs.
pub fn interest(loan: i64, available_money: i64, interest_rate: u8, month: u8, station_value: i64) -> (i64, i64) {
    // Over a year the paid interest should be "loan * interest percentage", but... as that number is likely not
    // dividable by 12 (pay each month), one needs to account for that in the monthly fee calculations.
    let rate = interest_rate as i64;
    let mut yearly_fee = loan.saturating_mul(rate) / 100;
    if available_money < 0 {
        // `OverflowSafeInt` negation turns the minimum into the maximum.
        let debt = if available_money == i64::MIN { i64::MAX } else { -available_money };
        yearly_fee = yearly_fee.saturating_add(debt.saturating_mul(rate) / 100);
    }
    let up_to_previous_month = yearly_fee.saturating_mul(month as i64) / 12;
    let up_to_this_month = yearly_fee.saturating_mul(month as i64 + 1) / 12;
    (up_to_this_month.saturating_sub(up_to_previous_month), station_value >> 2)
}

/// The C ABI of the general economy.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_economy_add_inflation(e: *mut Economy, check_year: bool, year: i32) -> bool {
        add_inflation(unsafe { &mut *e }, check_year, year)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_economy_recompute_prices(
        e: *mut Economy,
        max_loan: u32,
        vehicle_costs: u8,
        construction_cost: u8,
        specs: *const PriceBaseSpec,
        multipliers: *const i8,
        prices: *mut i64,
        n: usize,
    ) {
        let (specs, multipliers, prices) =
            unsafe { (std::slice::from_raw_parts(specs, n), std::slice::from_raw_parts(multipliers, n), std::slice::from_raw_parts_mut(prices, n)) };
        recompute_prices(unsafe { &mut *e }, max_loan, vehicle_costs, construction_cost, specs, multipliers, prices);
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_economy_fluctuations(e: *mut Economy, fluctuating: bool, random: *mut Randomizer) -> u8 {
        handle_fluctuations(unsafe { &mut *e }, fluctuating, unsafe { &mut *random })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_economy_interest(loan: i64, available_money: i64, interest_rate: u8, month: u8, station_value: i64, other: *mut i64) -> i64 {
        let (fee, o) = interest(loan, available_money, interest_rate, month, station_value);
        unsafe { *other = o };
        fee
    }
}
