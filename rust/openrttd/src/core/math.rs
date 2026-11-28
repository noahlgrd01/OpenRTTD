/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/core/math_func.cpp`.
//!
//! C++ signed overflow is undefined behaviour; in practice the compilers used by OpenTTD wrap,
//! so wrapping arithmetic is used here to stay bit-identical.

/// Deterministic approximate division (`DivideApprox`): returns a/b or a/b rounded away from zero,
/// cancelling out integer division errors over multiple runs.
pub fn divide_approx(a: i32, b: i32) -> i32 {
    let random_like = a.wrapping_add(b).wrapping_mul(a.wrapping_sub(b)).wrapping_rem(b);
    let remainder = a.wrapping_rem(b);
    let mut ret = a.wrapping_div(b);
    if random_like.wrapping_abs() < remainder.wrapping_abs() {
        ret += if (a < 0) ^ (b < 0) { -1 } else { 1 };
    }
    ret
}

/// Rounded integer square root (`IntSqrt`).
pub fn int_sqrt(mut num: u32) -> u32 {
    let mut res: u32 = 0;
    let mut bit: u32 = 1 << 30;
    while bit > num {
        bit >>= 2;
    }
    while bit != 0 {
        if num >= res + bit {
            num -= res + bit;
            res = (res >> 1) + bit;
        } else {
            res >>= 1;
        }
        bit >>= 2;
    }
    if num > res {
        res += 1;
    }
    res
}

pub mod ffi {
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_divide_approx(a: i32, b: i32) -> i32 {
        super::divide_approx(a, b)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_int_sqrt(num: u32) -> u32 {
        super::int_sqrt(num)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Same expectations as src/tests/math_func.cpp.
    #[test]
    fn divide_approx_values() {
        assert_eq!(divide_approx(-5, 2), -2);
        assert_eq!(divide_approx(-5, -2), 2);
        assert_eq!(divide_approx(-66, 80), -1);
        assert_eq!(divide_approx(5, 2), 2);
        assert_eq!(divide_approx(80, 30), 3);
        assert_eq!(divide_approx(8, 3), 3);
        assert_eq!(divide_approx(3, 8), 0);
    }

    #[test]
    fn int_sqrt_values() {
        assert_eq!(int_sqrt(0), 0);
        assert_eq!(int_sqrt(25), 5);
        assert_eq!(int_sqrt(100), 10);
        assert_eq!(int_sqrt(88), 9);
        assert_eq!(int_sqrt(2876278), 1696);
        assert_eq!(int_sqrt(1), 1);
        assert_eq!(int_sqrt(2), 1);
        assert_eq!(int_sqrt(3), 2);
        assert_eq!(int_sqrt(4), 2);
        assert_eq!(int_sqrt(1_000_000), 1000);
        assert_eq!(int_sqrt(u32::MAX), 65536);
        for n in (0u32..2_000_000).step_by(7) {
            let exact = (n as f64).sqrt().round() as u32;
            assert_eq!(int_sqrt(n), exact, "n = {n}");
        }
    }
}
