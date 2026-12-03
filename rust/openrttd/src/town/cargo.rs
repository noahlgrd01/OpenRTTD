/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the cargo generation of town houses (`TownGenerateCargo`, `TownGenerateCargoOriginal` and
//! `TownGenerateCargoBinomial` in `src/town_cmd.cpp`) and of the cargo scale (`ScaleByCargoScale` and
//! `ScaleByInverseCargoScale` in `src/economy_func.h`). Moving the cargo to the stations and the town statistics
//! are a C++ callback.

use crate::core::random::{Randomizer, chance16i};
use std::ffi::c_void;

/// `TOWN_PRODUCTION_DIVISOR`.
const TOWN_PRODUCTION_DIVISOR: u32 = 256;

/// The cargo scale settings and state needed to scale cargo amounts.
#[repr(C)]
pub struct CargoScale {
    /// `_settings_game.economy.town_cargo_scale` or `industry_cargo_scale`.
    pub percentage: u16,
    /// `_game_mode == GameMode::Menu`.
    pub menu: bool,
}

/// `ScaleByInverseCargoScale`: never 0.
fn scale_by_inverse_cargo_scale(num: u32, percentage: u16) -> u32 {
    if percentage == 100 {
        return num;
    }
    (num.wrapping_mul(100) / percentage as u32).max(1)
}

/// `ScaleByCargoScale`: may be 0; amounts rounded down to 0 become 1 with a chance of about the scale.
pub fn scale_by_cargo_scale(num: u32, s: &CargoScale, random: &mut Randomizer) -> u32 {
    // Don't bother scaling in the menu: the settings don't exist yet.
    if s.menu || num == 0 || s.percentage == 100 {
        return num;
    }
    let scaled = num.wrapping_mul(s.percentage as u32) / 100;
    if scaled == 0 && chance16i(1, scale_by_inverse_cargo_scale(1, s.percentage), random.next()) {
        return 1;
    }
    scaled
}

/// A cargo produced by a town production effect, with its multiplier.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TownCargo {
    pub cargo: u8,
    pub multiplier: u16,
}

/// Where generated town cargo goes.
#[repr(C)]
pub struct TownCargoSink {
    pub ctx: *mut c_void,
    /// Record the production and move the cargo to the stations around.
    pub generate: unsafe extern "C" fn(ctx: *mut c_void, cargo: u8, amount: u32),
    /// `EconomyIsInRecession()`.
    pub recession: bool,
    pub scale: CargoScale,
}

/// `TownGenerateCargo`.
pub fn generate_cargo(sink: &TownCargoSink, cargo: u8, amount: u32, affected_by_recession: bool, random: &mut Randomizer) {
    if amount == 0 {
        return;
    }
    // All production is halved during a recession (except for NewGRF-supplied town cargo).
    let amount = if affected_by_recession && sink.recession { (amount + 1) >> 1 } else { amount };
    // Scale by cargo scale setting.
    let amount = scale_by_cargo_scale(amount, &sink.scale, random);
    if amount == 0 {
        return;
    }
    unsafe { (sink.generate)(sink.ctx, cargo, amount) };
}

/// `TownGenerateCargoOriginal`: the original (quadratic) cargo generation.
pub fn generate_original(sink: &TownCargoSink, cargoes: &[TownCargo], rate: u8, random: &mut Randomizer) {
    for c in cargoes {
        let r = random.next();
        if r & 0xFF < rate as u32 {
            let amt = ((r & 0xFF) * c.multiplier as u32 / TOWN_PRODUCTION_DIVISOR) / 8 + 1;
            generate_cargo(sink, c.cargo, amt, true, random);
        }
    }
}

/// `TownGenerateCargoBinomial`: a binomial distribution per tick, by a series of coin flips.
pub fn generate_binomial(sink: &TownCargoSink, cargoes: &[TownCargo], rate: u8, random: &mut Randomizer) {
    for c in cargoes {
        let r = random.next();
        // Make a bitmask with up to 32 bits set, one for each potential pax.
        let genmax = (rate as u32).div_ceil(8);
        let genmask = if genmax >= 32 { u32::MAX } else { (1 << genmax) - 1 };
        // Mask random value by potential pax and count number of actual pax.
        let amt = (r & genmask).count_ones() * c.multiplier as u32 / TOWN_PRODUCTION_DIVISOR;
        generate_cargo(sink, c.cargo, amt, true, random);
    }
}

/// The passengers and mail of a company headquarters of a size level (1 to 5), from `TileLoop_Object`
/// (`src/object_cmd.cpp`): `sink` receives each amount with the cargo `passengers` or `mail` (`INVALID_CARGO`
/// when the cargo does not exist).
pub fn headquarters_cargo(sink: &TownCargoSink, level: u32, passengers: u8, mail: u8, random: &mut Randomizer) {
    const INVALID_CARGO: u8 = 0xFF;
    let r = random.next();
    // Top town buildings generate 250, so the top HQ type makes 256; the top town building generates 90 mail, the
    // HQ up to 196.
    for (cargo, part, max) in [(passengers, r & 0xFF, 256), (mail, (r >> 8) & 0xFF, 196)] {
        if cargo == INVALID_CARGO || part >= max / 4 / (6 - level) {
            continue;
        }
        let mut amt = part / 8 / 4 + 1;
        // Production is halved during recessions.
        if sink.recession {
            amt = (amt + 1) >> 1;
        }
        // Scale by cargo scale setting.
        let amt = scale_by_cargo_scale(amt, &sink.scale, random);
        unsafe { (sink.generate)(sink.ctx, cargo, amt) };
    }
}

/// The C ABI of the town cargo generation.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_scale_by_cargo_scale(num: u32, s: *const CargoScale, random: *mut Randomizer) -> u32 {
        unsafe { scale_by_cargo_scale(num, &*s, &mut *random) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_headquarters_cargo(sink: *const TownCargoSink, level: u32, passengers: u8, mail: u8, random: *mut Randomizer) {
        unsafe { headquarters_cargo(&*sink, level, passengers, mail, &mut *random) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_generate_cargo(
        sink: *const TownCargoSink,
        cargo: u8,
        amount: u32,
        affected_by_recession: bool,
        random: *mut Randomizer,
    ) {
        unsafe { generate_cargo(&*sink, cargo, amount, affected_by_recession, &mut *random) }
    }

    /// `binomial`: `TownGenerateCargoBinomial`, else `TownGenerateCargoOriginal`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_town_generate_house_cargo(
        sink: *const TownCargoSink,
        cargoes: *const TownCargo,
        n: usize,
        rate: u8,
        binomial: bool,
        random: *mut Randomizer,
    ) {
        let cargoes = if n == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(cargoes, n) } };
        if binomial {
            unsafe { generate_binomial(&*sink, cargoes, rate, &mut *random) }
        } else {
            unsafe { generate_original(&*sink, cargoes, rate, &mut *random) }
        }
    }
}
