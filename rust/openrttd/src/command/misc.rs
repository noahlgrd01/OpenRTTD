/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the small commands (`src/misc_cmd.cpp`, `src/depot_cmd.cpp`, `src/signs_cmd.cpp`, `src/league_cmd.cpp`):
//! the amounts and checks of loans, the pause modes, the names of depots and signs, and the links of league
//! tables. Companies, pools, windows and the execution of the commands are C++.

#![allow(clippy::deref_addrof)]

use super::CmdResult;
use crate::map::MapState;

/// `LOAN_INTERVAL`, `MAX_LOAN_LIMIT` and `COMPANY_MAX_LOAN_DEFAULT`.
const LOAN_INTERVAL: i64 = 10000;
const MAX_LOAN_LIMIT: i64 = 2_000_000_000;
const COMPANY_MAX_LOAN_DEFAULT: i64 = i64::MIN;

/// `LoanCommand`.
const LOAN_INTERVAL_CMD: u8 = 0;
const LOAN_MAX: u8 = 1;
const LOAN_AMOUNT: u8 = 2;

/// The results of the loan commands, with `amount` the loan, or the parameter of the error.
pub const LOAN_OK: u8 = 0;
pub const LOAN_CMD_ERROR: u8 = 1;
pub const LOAN_MAXIMUM_PERMITTED: u8 = 2;
pub const LOAN_ALREADY_REPAID: u8 = 3;
pub const LOAN_CURRENCY_REQUIRED: u8 = 4;

/// The result of a loan command.
#[repr(C)]
pub struct LoanResult {
    pub status: u8,
    pub amount: i64,
}

fn map() -> &'static MapState {
    // SAFETY: the map is only touched from the game loop thread.
    unsafe { &*(&raw const crate::map::rttd_map) }
}

/// `CmdIncreaseLoan`: the loan to take.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_increase_loan(current: i64, max_loan: i64, money: i64, cmd: u8, amount: i64) -> LoanResult {
    if current >= max_loan {
        return LoanResult { status: LOAN_MAXIMUM_PERMITTED, amount: max_loan };
    }
    let err = LoanResult { status: LOAN_CMD_ERROR, amount: 0 };
    let loan = match cmd {
        LOAN_INTERVAL_CMD => LOAN_INTERVAL,
        LOAN_MAX => max_loan.saturating_sub(current),
        LOAN_AMOUNT => {
            if amount < LOAN_INTERVAL || current.saturating_add(amount) > max_loan || amount % LOAN_INTERVAL != 0 {
                return err;
            }
            amount
        }
        _ => return err,
    };
    // Taking and repaying the loan must give the same balance: no overflow of the money.
    if money > i64::MAX.saturating_sub(loan) {
        return err;
    }
    LoanResult { status: LOAN_OK, amount: loan }
}

/// `CmdDecreaseLoan`: the loan to repay.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_decrease_loan(current: i64, available: i64, cmd: u8, amount: i64) -> LoanResult {
    if current == 0 {
        return LoanResult { status: LOAN_ALREADY_REPAID, amount: 0 };
    }
    let err = LoanResult { status: LOAN_CMD_ERROR, amount: 0 };
    let loan = match cmd {
        LOAN_INTERVAL_CMD => current.min(LOAN_INTERVAL),
        LOAN_MAX => {
            let loan = current.min(available).max(LOAN_INTERVAL);
            loan - loan % LOAN_INTERVAL
        }
        LOAN_AMOUNT => {
            if amount % LOAN_INTERVAL != 0 || amount < LOAN_INTERVAL || amount > current {
                return err;
            }
            amount
        }
        _ => return err,
    };
    if available < loan {
        return LoanResult { status: LOAN_CURRENCY_REQUIRED, amount: loan };
    }
    LoanResult { status: LOAN_OK, amount: loan }
}

/// `CmdSetCompanyMaxLoan`: whether the amount is valid, and the amount rounded down to the loan interval.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_company_max_loan(amount: i64) -> LoanResult {
    if amount == COMPANY_MAX_LOAN_DEFAULT {
        return LoanResult { status: LOAN_OK, amount };
    }
    if !(0..=MAX_LOAN_LIMIT).contains(&amount) {
        return LoanResult { status: LOAN_CMD_ERROR, amount: 0 };
    }
    LoanResult { status: LOAN_OK, amount: amount - amount % LOAN_INTERVAL }
}

/// `CmdPause`: whether the pause mode may be changed.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_pause_mode_valid(mode: u8, networking: bool) -> bool {
    match mode {
        // Normal, saving/loading, error, game script, link graph.
        0 | 1 | 3 | 5 | 6 => true,
        // Joining and active clients: only in network games.
        2 | 4 => networking,
        _ => false,
    }
}

/// The checks of a new name: `max_chars` characters (with the terminator), and unique when `unique` is given.
pub fn name_checks(name: &str, max_chars: u32, unique: Option<bool>) -> CmdResult {
    if name.is_empty() {
        return CmdResult::ok(0);
    }
    if name.chars().count() >= max_chars as usize {
        return CmdResult::cmd_error();
    }
    if unique == Some(false) {
        // `STR_ERROR_NAME_MUST_BE_UNIQUE`.
        return CmdResult::error(1);
    }
    CmdResult::ok(0)
}

/// `IsValidLink`, with whether the industry, town, company or story page exists in `exists`.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_valid_link(link_type: u8, target: u32, exists: bool) -> bool {
    match link_type {
        0 => target == 0,
        1 => map().is_valid_tile(target),
        2..=5 => exists,
        _ => false,
    }
}

/// The C ABI of the small commands.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// The checks of a name; `unique` is 0 (not unique), 1 (unique) or 2 (no uniqueness needed).
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_name_checks(name: *const u8, len: usize, max_chars: u32, unique: u8) -> CmdResult {
        let name = unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(name, len)) };
        name_checks(name, max_chars, if unique == 2 { None } else { Some(unique == 1) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn increase_loan() {
        let r = rttd_increase_loan(300_000, 300_000, 0, LOAN_INTERVAL_CMD, 0);
        assert_eq!((r.status, r.amount), (LOAN_MAXIMUM_PERMITTED, 300_000));
        assert_eq!(rttd_increase_loan(0, 300_000, 0, LOAN_INTERVAL_CMD, 0).amount, 10_000);
        assert_eq!(rttd_increase_loan(120_000, 300_000, 0, LOAN_MAX, 0).amount, 180_000);
        assert_eq!(rttd_increase_loan(0, 300_000, 0, LOAN_AMOUNT, 50_000).amount, 50_000);
        assert_eq!(rttd_increase_loan(0, 300_000, 0, LOAN_AMOUNT, 5_000).status, LOAN_CMD_ERROR);
        assert_eq!(rttd_increase_loan(0, 300_000, 0, LOAN_AMOUNT, 15_000).status, LOAN_CMD_ERROR);
        assert_eq!(rttd_increase_loan(290_000, 300_000, 0, LOAN_AMOUNT, 20_000).status, LOAN_CMD_ERROR);
        assert_eq!(rttd_increase_loan(0, 300_000, i64::MAX - 5, LOAN_INTERVAL_CMD, 0).status, LOAN_CMD_ERROR);
        assert_eq!(rttd_increase_loan(0, 300_000, 0, 7, 0).status, LOAN_CMD_ERROR);
    }

    #[test]
    fn decrease_loan() {
        assert_eq!(rttd_decrease_loan(0, 1_000_000, LOAN_INTERVAL_CMD, 0).status, LOAN_ALREADY_REPAID);
        assert_eq!(rttd_decrease_loan(5_000, 1_000_000, LOAN_INTERVAL_CMD, 0).amount, 5_000);
        assert_eq!(rttd_decrease_loan(300_000, 123_456, LOAN_MAX, 0).amount, 120_000);
        // Paying back the maximum without money asks for one interval.
        let r = rttd_decrease_loan(300_000, -50, LOAN_MAX, 0);
        assert_eq!((r.status, r.amount), (LOAN_CURRENCY_REQUIRED, 10_000));
        assert_eq!(rttd_decrease_loan(300_000, 1_000_000, LOAN_AMOUNT, 20_000).amount, 20_000);
        assert_eq!(rttd_decrease_loan(300_000, 1_000_000, LOAN_AMOUNT, 25_000).status, LOAN_CMD_ERROR);
        assert_eq!(rttd_decrease_loan(10_000, 1_000_000, LOAN_AMOUNT, 20_000).status, LOAN_CMD_ERROR);
        assert_eq!(rttd_decrease_loan(300_000, 5_000, LOAN_AMOUNT, 20_000).status, LOAN_CURRENCY_REQUIRED);
    }

    #[test]
    fn max_loan_and_pause() {
        assert_eq!(rttd_company_max_loan(123_456).amount, 120_000);
        assert_eq!(rttd_company_max_loan(i64::MIN).amount, i64::MIN);
        assert_eq!(rttd_company_max_loan(-1).status, LOAN_CMD_ERROR);
        assert_eq!(rttd_company_max_loan(MAX_LOAN_LIMIT + 1).status, LOAN_CMD_ERROR);
        assert!(rttd_pause_mode_valid(0, false) && rttd_pause_mode_valid(6, false));
        assert!(!rttd_pause_mode_valid(2, false) && rttd_pause_mode_valid(4, true));
        assert!(!rttd_pause_mode_valid(7, true));
    }

    #[test]
    fn names() {
        assert_eq!(name_checks("", 32, Some(false)).status, 0);
        assert_eq!(name_checks(&"é".repeat(31), 32, None).status, 0);
        assert_eq!(name_checks(&"é".repeat(32), 32, None).status, 3);
        assert_eq!(name_checks("Depot", 32, Some(false)).status, 2);
        assert_eq!(name_checks("Depot", 32, Some(true)).status, 0);
    }
}
