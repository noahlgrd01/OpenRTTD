/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Income of a cargo delivery (`GetTransportedGoodsIncome` without the NewGRF profit callback).
//!
//! `Money` is an `OverflowSafeInt64`: every multiplication saturates instead of wrapping, which
//! `i64::saturating_mul` reproduces.

const MIN_TIME_FACTOR: i32 = 31;
const MAX_TIME_FACTOR: i32 = 255;
const TIME_FACTOR_FRAC_BITS: i32 = 4;
const TIME_FACTOR_FRAC: i32 = 1 << TIME_FACTOR_FRAC_BITS;

/// Income for `num_pieces` of a cargo with payment rate `current_payment` (inflation included) carried over
/// `dist` tiles in `transit_periods` (already scaled by the cargo aging rate). `periods1` and `periods2` are
/// the `transit_periods` of the cargo spec.
pub fn transported_goods_income(current_payment: i64, dist: u32, num_pieces: u32, transit_periods: u16, periods1: u8, periods2: u8) -> i64 {
    let transit = transit_periods as i32;
    let (periods1, periods2) = (periods1 as i32, periods2 as i32);
    let over_periods1 = (transit - periods1).max(0);
    let over_periods2 = (over_periods1 - periods2).max(0);
    let mut over_max = MIN_TIME_FACTOR - MAX_TIME_FACTOR;
    if periods2 > -over_max {
        over_max += transit - periods1;
    } else {
        over_max += 2 * (transit - periods1) - periods2;
    }

    // The time factor is constant for fast transits, then decreases with a slope of -1, then -2, and after
    // MIN_TIME_FACTOR it decreases asymptotically to 1 with a scaled 1/(x+1) function.
    let pay = |time_factor: i32| current_payment.saturating_mul(dist as i64).saturating_mul(time_factor as i64).saturating_mul(num_pieces as i64);
    if over_max > 0 {
        let time_factor = (2 * MIN_TIME_FACTOR * TIME_FACTOR_FRAC * TIME_FACTOR_FRAC / (over_max + 2 * TIME_FACTOR_FRAC)).max(1);
        pay(time_factor) >> (21 + TIME_FACTOR_FRAC_BITS)
    } else {
        let time_factor = (MAX_TIME_FACTOR - over_periods1 - over_periods2).max(MIN_TIME_FACTOR);
        pay(time_factor) >> 21
    }
}

pub mod ffi {
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_transported_goods_income(current_payment: i64, dist: u32, num_pieces: u32, transit_periods: u16, periods1: u8, periods2: u8) -> i64 {
        super::transported_goods_income(current_payment, dist, num_pieces, transit_periods, periods1, periods2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn income_curve() {
        // Passengers of the base set: transit periods 0 and 24, payment 3185 << 8 with no inflation.
        let pay = 3185i64 << 8;
        let fast = transported_goods_income(pay, 20, 30, 0, 0, 24);
        assert_eq!(fast, (pay * 20 * 255 * 30) >> 21);
        // Slower deliveries earn less, and the income never becomes negative.
        let mut prev = fast;
        for t in [10u16, 30, 60, 120, 255, 1000, 65535] {
            let v = transported_goods_income(pay, 20, 30, t, 0, 24);
            assert!(v <= prev && v > 0, "t = {t}");
            prev = v;
        }
        // Saturation instead of wrapping.
        assert_eq!(transported_goods_income(i64::MAX / 2, u32::MAX, u32::MAX, 0, 0, 0), i64::MAX >> 21);
    }
}
