/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of company money and decisions (`src/company_cmd.cpp`): whether a company can pay (`CheckCompanyHasMoney`),
//! the income and expenses of a payment and the money fractions (`SubtractMoneyFromCompany(Fract)`), the
//! landscaping limits, the colour of new companies (`GenerateCompanyColour`), the takeover of bankrupt companies
//! (`CheckTakeoverVehicleLimit`, `HandleBankruptcyTakeover`) and the checks of `CmdSetCompanyColour` and
//! `CmdGiveMoney`. Companies, news, windows, script events and the network are C++.

use crate::core::random::Randomizer;

/// `ExpensesType`: the revenues of the vehicles, and the running costs, property and loan interest.
const EXPENSES_INCOME: u16 = 0x0780;
const EXPENSES_EXPENSES: u16 = 0x087C;
/// `Colours::End` and `Colours::Invalid`.
const COLOUR_END: u8 = 16;
const COLOUR_INVALID: u8 = 0xFF;
/// `LiveryScheme::Default`.
const LIVERY_DEFAULT: u8 = 0;
/// The maximum amount of money given at once (`CmdGiveMoney`).
const MAX_GIVE_MONEY: i64 = 20_000_000;
/// `MAX_COMPANIES` and the time out of each takeover offer (`TAKE_OVER_TIMEOUT`).
const MAX_COMPANIES: i32 = 15;
const TAKE_OVER_TIMEOUT: i16 = (3 * 30 * 74 / (MAX_COMPANIES - 1)) as i16;

/// The order of the colours of new companies (`_colour_sort`).
const COLOUR_SORT: [u8; 16] = [2, 2, 3, 2, 3, 2, 3, 2, 3, 2, 2, 2, 3, 1, 1, 1];
/// Colours similar to each colour (`_similar_colour`).
const SIMILAR_COLOUR: [&[u8]; 16] = [
    &[8, 5],   // dark blue: blue, light blue
    &[6, 7],   // pale green: green, dark green
    &[],       // pink
    &[12],     // yellow: orange
    &[],       // red
    &[0, 8],   // light blue: dark blue, blue
    &[1, 7],   // green: pale green, dark green
    &[1, 6],   // dark green: pale green, green
    &[0, 5],   // blue: dark blue, light blue
    &[13, 12], // cream: brown, orange
    &[11],     // mauve: purple
    &[10],     // purple: mauve
    &[3, 9],   // orange: yellow, cream
    &[9],      // brown: cream
    &[15],     // grey: white
    &[14],     // white: grey
];

/// `CheckCompanyHasMoney`: whether the current company (`valid`, with `money`) can pay `cost`.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_company_has_money(cost: i64, infinite_money: bool, valid: bool, money: i64) -> bool {
    cost <= 0 || infinite_money || !valid || cost <= money
}

/// Whether an expense type is an income (1), an expense (2) or neither (0) for the economy of the company.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_expense_class(expense: u8) -> u8 {
    if expense >= 16 {
        return 0;
    }
    let bit = 1u16 << expense;
    if EXPENSES_INCOME & bit != 0 {
        1
    } else if EXPENSES_EXPENSES & bit != 0 {
        2
    } else {
        0
    }
}

/// `SubtractMoneyFromCompanyFract`: the whole money to pay, with the new fraction in `fraction`.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_money_fraction(fraction: &mut u8, cost: i64) -> i64 {
    let m = *fraction;
    *fraction = m.wrapping_sub(cost as u8);
    let mut whole = cost >> 8;
    if *fraction > m {
        whole += 1;
    }
    whole
}

/// `UpdateLandscapingLimit`.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_landscaping_limit(limit: u32, per_64k_frames: u64, burst: u64) -> u32 {
    (limit as u64).wrapping_add(per_64k_frames).min(burst << 16) as u32
}

/// `GenerateCompanyColour`, with the colours of the companies in the order of the pool.
pub fn generate_company_colour(random: &mut Randomizer, companies: &[u8]) -> u8 {
    let mut colours: Vec<u8> = (0..COLOUR_END).collect();
    for _ in 0..100 {
        let r = random.next();
        colours.swap((r & 0xF) as usize, (r >> 4 & 0xF) as usize);
    }
    // A stable sort, the most preferred colours first.
    colours.sort_by(|a, b| COLOUR_SORT[*b as usize].cmp(&COLOUR_SORT[*a as usize]));
    // The colours of the companies are not available; similar ones go to the end.
    for &c in companies {
        colours.retain(|&x| x != c);
        if let Some(similar) = SIMILAR_COLOUR.get(c as usize) {
            for &s in *similar {
                if let Some(i) = colours.iter().position(|&x| x == s) {
                    colours[i..].rotate_left(1);
                }
            }
        }
    }
    colours[0]
}

/// The vehicles of a company by type, and the maximum numbers.
#[repr(C)]
pub struct VehicleCounts {
    pub counts: [u32; 4],
}

/// `CheckTakeoverVehicleLimit`: whether the vehicles of both companies stay within the limits.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_takeover_vehicle_limit(big: &VehicleCounts, small: &VehicleCounts, max: &VehicleCounts) -> bool {
    (0..4).all(|i| big.counts[i].wrapping_add(small.counts[i]) <= max.counts[i])
}

/// The state of a bankrupt company.
#[repr(C)]
pub struct Bankruptcy {
    pub timeout: i16,
    /// The companies asked to buy it, and all companies.
    pub asked: u16,
    pub all: u16,
}

/// A company which may buy a bankrupt one.
#[repr(C)]
pub struct TakeoverCandidate {
    pub index: u8,
    /// It is going bankrupt itself.
    pub bankrupt: bool,
    pub performance: i32,
    /// The vehicles of both stay within the limits.
    pub within_limit: bool,
}

/// `HandleBankruptcyTakeover`: the company to ask to buy the bankrupt company now, or `0xFF`.
pub fn bankruptcy_takeover(b: &mut Bankruptcy, candidates: &[TakeoverCandidate]) -> u8 {
    // Still waiting for an answer.
    if b.timeout != 0 {
        b.timeout = b.timeout.wrapping_sub(MAX_COMPANIES as i16);
        if b.timeout <= 0 {
            b.timeout = 0;
        }
        return 0xFF;
    }
    // Everyone was asked.
    if b.asked == b.all {
        return 0xFF;
    }
    // The best performing company first.
    let mut best: Option<u8> = None;
    let mut best_performance = -1;
    for c in candidates {
        if !c.bankrupt && b.asked >> c.index & 1 == 0 && best_performance < c.performance && c.within_limit {
            best_performance = c.performance;
            best = Some(c.index);
        }
    }
    match best {
        Some(i) if best_performance != -1 => {
            b.asked |= 1 << i;
            b.timeout = TAKE_OVER_TIMEOUT;
            i
        }
        _ => {
            b.asked = b.all;
            0xFF
        }
    }
}

/// The checks of `CmdSetCompanyColour`, with the colours of the other companies.
pub fn company_colour_checks(scheme: u8, scheme_end: u8, primary: bool, colour: u8, others: &[u8]) -> bool {
    if scheme >= scheme_end || (colour >= COLOUR_END && colour != COLOUR_INVALID) {
        return false;
    }
    // The default scheme cannot be reset.
    if scheme == LIVERY_DEFAULT && colour == COLOUR_INVALID {
        return false;
    }
    // No two companies with the same primary colour.
    !(scheme == LIVERY_DEFAULT && primary && others.contains(&colour))
}

/// The result of the checks of `CmdGiveMoney`: 0 ok (with the amount), 1 command error, 2 insufficient funds.
#[repr(C)]
pub struct GiveMoney {
    pub status: u8,
    pub amount: i64,
}

/// The checks of `CmdGiveMoney`.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_give_money_checks(enabled: bool, money: i64, company_money: i64, loan: i64, dest_valid: bool) -> GiveMoney {
    if !enabled {
        return GiveMoney { status: 1, amount: 0 };
    }
    let amount = money.min(MAX_GIVE_MONEY);
    // Only the money in excess of the loan.
    if company_money.saturating_sub(loan) < amount || amount < 0 {
        return GiveMoney { status: 2, amount };
    }
    if !dest_valid {
        return GiveMoney { status: 1, amount };
    }
    GiveMoney { status: 0, amount }
}

/// The C ABI of the company decisions.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_generate_company_colour(random: *mut Randomizer, companies: *const u8, count: u32) -> u8 {
        let companies = unsafe { std::slice::from_raw_parts(companies, count as usize) };
        generate_company_colour(unsafe { &mut *random }, companies)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_bankruptcy_takeover(b: *mut Bankruptcy, candidates: *const TakeoverCandidate, count: u32) -> u8 {
        let candidates = unsafe { std::slice::from_raw_parts(candidates, count as usize) };
        bankruptcy_takeover(unsafe { &mut *b }, candidates)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_company_colour_checks(scheme: u8, scheme_end: u8, primary: bool, colour: u8, others: *const u8, count: u32) -> bool {
        let others = unsafe { std::slice::from_raw_parts(others, count as usize) };
        company_colour_checks(scheme, scheme_end, primary, colour, others)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money() {
        let mut f = 200u8;
        assert_eq!(rttd_money_fraction(&mut f, 100), 0);
        assert_eq!(f, 100);
        assert_eq!(rttd_money_fraction(&mut f, 300), 1);
        assert_eq!(f, 56);
        assert_eq!(rttd_expense_class(7), 1);
        assert_eq!(rttd_expense_class(11), 2);
        assert_eq!(rttd_expense_class(12), 0);
        assert_eq!(rttd_expense_class(0xFF), 0);
        assert_eq!(rttd_landscaping_limit(10, 65536, 1), 65536);
        assert_eq!(TAKE_OVER_TIMEOUT, 475);
    }

    #[test]
    fn takeover() {
        let c = |index, bankrupt, performance, within_limit| TakeoverCandidate { index, bankrupt, performance, within_limit };
        let mut b = Bankruptcy { timeout: 0, asked: 0b10, all: 0x7FFF };
        let list = [c(0, false, 300, true), c(1, false, 900, true), c(2, true, 950, true), c(3, false, 400, true), c(4, false, 800, false)];
        assert_eq!(bankruptcy_takeover(&mut b, &list), 3);
        assert_eq!((b.asked, b.timeout), (0b1010, 475));
        assert_eq!(bankruptcy_takeover(&mut b, &list), 0xFF);
        assert_eq!(b.timeout, 460);
        b.timeout = 10;
        bankruptcy_takeover(&mut b, &list);
        assert_eq!(b.timeout, 0);
        assert_eq!(bankruptcy_takeover(&mut b, &list), 0);
        assert_eq!(bankruptcy_takeover(&mut b, &[]), 0xFF);
        b.timeout = 0;
        assert_eq!(bankruptcy_takeover(&mut b, &list), 0xFF);
        assert_eq!(b.asked, 0x7FFF);
    }

    #[test]
    fn colours_and_gifts() {
        assert!(company_colour_checks(0, 30, true, 3, &[4, 5]));
        assert!(!company_colour_checks(0, 30, true, 4, &[4, 5]));
        assert!(company_colour_checks(0, 30, false, 4, &[4, 5]));
        assert!(!company_colour_checks(0, 30, false, COLOUR_INVALID, &[]));
        assert!(company_colour_checks(3, 30, true, COLOUR_INVALID, &[]));
        assert!(!company_colour_checks(30, 30, true, 1, &[]));
        assert!(!company_colour_checks(3, 30, true, 16, &[]));
        assert_eq!(rttd_give_money_checks(true, 50_000_000, 30_000_000, 0, true).amount, MAX_GIVE_MONEY);
        assert_eq!(rttd_give_money_checks(true, 100, 50, 0, true).status, 2);
        assert_eq!(rttd_give_money_checks(true, -1, 50, 0, true).status, 2);
        assert_eq!(rttd_give_money_checks(true, 10, 50, 0, false).status, 1);
        assert_eq!(rttd_give_money_checks(false, 10, 50, 0, true).status, 1);
    }
}
