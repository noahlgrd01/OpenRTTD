/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the performance rating of `UpdateCompanyRatingAndValue` (`src/economy.cpp`): the score parts from the
//! vehicles, stations, quarterly economy, money and loan of a company, and the total score. Counting the vehicles
//! and stations, the company headquarters and the company value stay C++.

/// `NUM_CARGO`.
const NUM_CARGO: usize = 64;
/// `SCORE_MAX`.
const SCORE_MAX: i64 = 1000;
/// `ScoreID::Total`.
const SCORE_TOTAL: usize = 9;
/// `_score_info`: the score and the amount needed for the perfect score, by `ScoreID`.
const SCORE_INFO: [(i64, i64); 10] = [
    (100, 120),     // Vehicles
    (100, 80),      // Stations
    (100, 10000),   // MinProfit
    (50, 50000),    // MinIncome
    (100, 100000),  // MaxIncome
    (400, 40000),   // Delivered
    (50, 8),        // Cargo
    (50, 10000000), // Money
    (50, 250000),   // Loan
    (0, 0),         // Total
];

/// The C++ `CompanyEconomyEntry`, with the same layout (checked in C++).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct CompanyEconomyEntry {
    pub income: i64,
    pub expenses: i64,
    pub delivered_cargo: [u32; NUM_CARGO],
    pub performance_history: i32,
    pub company_value: i64,
}

/// What C++ counts for the score of a company.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ScoreInput {
    /// Primary vehicles with a profit last year.
    pub profitable_vehicles: u32,
    /// The lowest profit last year of the primary vehicles old enough, or 0.
    pub min_profit: i64,
    /// The facilities of the recently serviced stations.
    pub station_facilities: u32,
    pub num_valid_stat_ent: u32,
    pub money: i64,
    pub current_loan: i64,
}

/// The score parts of a company (`_score_part[owner]`) and its score.
pub fn company_score(i: &ScoreInput, old_economy: &[CompanyEconomyEntry], parts: &mut [i64; 10]) -> i32 {
    parts.fill(0);

    // Count vehicles.
    parts[0] = i.profitable_vehicles as i64;
    // Remove the fract part; don't allow negative min_profit to show.
    let min_profit = i.min_profit >> 8;
    if min_profit > 0 {
        parts[2] = min_profit;
    }

    // Count stations.
    parts[1] = i.station_facilities as i64;

    // Generate statistics depending on recent income statistics.
    let numec = i.num_valid_stat_ent.min(12) as usize;
    if numec != 0 {
        let profits = old_economy[..numec].iter().map(|ce| ce.income.saturating_add(ce.expenses));
        let min_income = profits.clone().min().unwrap();
        let max_income = profits.max().unwrap();
        if min_income > 0 {
            parts[3] = min_income;
        }
        parts[4] = max_income;
    }

    // Generate score depending on amount of transported cargo.
    let numec = i.num_valid_stat_ent.min(4) as usize;
    if numec != 0 {
        parts[5] = old_economy[..numec]
            .iter()
            .map(|ce| ce.delivered_cargo.iter().fold(0i64, |s, &a| s.saturating_add(a as i64)))
            .fold(0i64, |s, a| s.saturating_add(a));
    }

    // Generate score for variety of cargo.
    parts[6] = old_economy[0].delivered_cargo.iter().filter(|&&a| a != 0).count() as i64;

    // Generate score for company's money.
    if i.money > 0 {
        parts[7] = i.money;
    }

    // Generate score for loan.
    parts[8] = SCORE_INFO[8].1.saturating_sub(i.current_loan);

    // Now calculate the score for each item.
    let mut score: i64 = 0;
    let mut total_score: i64 = 0;
    for (k, &(s, needed)) in SCORE_INFO.iter().enumerate() {
        if k == SCORE_TOTAL {
            continue;
        }
        score += (parts[k].clamp(0, needed) * s / needed) as i32 as i64;
        total_score += s;
    }
    parts[SCORE_TOTAL] = score;

    // The score is always scaled to SCORE_MAX (1000).
    if total_score != SCORE_MAX {
        score = score * SCORE_MAX / total_score;
    }
    score as i32
}

/// The C ABI of the performance rating.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_company_score(i: *const ScoreInput, old_economy: *const CompanyEconomyEntry, n: usize, parts: *mut [i64; 10]) -> i32 {
        unsafe { company_score(&*i, std::slice::from_raw_parts(old_economy, n), &mut *parts) }
    }
}
