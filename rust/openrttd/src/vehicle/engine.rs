/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the reliability of engine models in `src/engine.cpp`: the reliability curve and retirement of
//! `CalcEngineReliability`, and the random parameters of `StartupOneEngine` (introduction date offset,
//! reliabilities and phase durations). Variants, dates, company availability and the lists stay C++.

use crate::core::random::Randomizer;

/// The reliability state of an engine model, pointing into the C++ `Engine`.
#[repr(C)]
pub struct EngineReliability {
    /// The age in months, of the variant whose reliability is synchronised.
    pub age: i32,
    /// Some company can use the engine.
    pub available: bool,
    /// `_settings_game.vehicle.never_expire_vehicles`.
    pub never_expire: bool,
    /// `EngineInfo::base_life` (0xFF: infinite) and `retire_early`.
    pub base_life: i32,
    pub retire_early: i8,
    pub duration_phase_1: u16,
    pub duration_phase_2: u16,
    pub duration_phase_3: u16,
    pub reliability_start: u16,
    pub reliability_max: u16,
    pub reliability_final: u16,
    pub reliability: *mut u16,
}

/// Results of [`calc_reliability`]: the engine retires early, its life ended.
pub const RETIRED_EARLY: u8 = 1 << 0;
pub const EXPIRED: u8 = 1 << 1;

/// `CalcEngineReliability`: update the reliability; the [`RETIRED_EARLY`] and [`EXPIRED`] events.
pub fn calc_reliability(e: &EngineReliability) -> u8 {
    let mut events = 0;
    let age = e.age;
    let infinite_life = e.base_life == 0xFF;

    // Check for early retirement.
    if e.available && !e.never_expire && !infinite_life {
        let retire_early = e.retire_early as i32;
        let retire_early_max_age = e.duration_phase_1 as i32 + e.duration_phase_2 as i32 - retire_early * 12;
        if retire_early != 0 && age >= retire_early_max_age {
            events |= RETIRED_EARLY;
        }
    }

    // SAFETY: field of the live engine.
    let reliability = unsafe { &mut *e.reliability };
    let (p1, p2, p3) = (e.duration_phase_1 as i32, e.duration_phase_2 as i32, e.duration_phase_3 as i32);
    let in_phase_2 = age - p1;
    let in_phase_3 = in_phase_2 - p2;
    if age < p1 {
        let start = e.reliability_start as i32;
        *reliability = (age * (e.reliability_max as i32 - start) / p1 + start) as u16;
    } else if in_phase_2 < p2 || e.never_expire || infinite_life {
        // At the peak of the life of the engine: maximum reliability. Engines without expiry stay here.
        *reliability = e.reliability_max;
    } else if in_phase_3 < p3 {
        // Linearly scale remaining age between the maximum and final reliability.
        let max = e.reliability_max as i32;
        *reliability = (in_phase_3 * (e.reliability_final as i32 - max) / p3 + max) as u16;
    } else {
        // Time's up for this engine: no one may buy it anymore.
        *reliability = e.reliability_final;
        events |= EXPIRED;
    }
    events
}

/// The random parameters of `StartupOneEngine`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineStartup {
    /// The random value for the introduction date.
    pub intro_random: u32,
    pub reliability_start: u16,
    pub reliability_max: u16,
    pub reliability_final: u16,
    pub duration_phase_1: u16,
    pub duration_phase_2: u16,
    pub duration_phase_3: u16,
}

/// The random parameters of `StartupOneEngine`, from the seeds of the introduction and of the reliability.
pub fn startup_random(intro_seed: u32, reliability_seed: u32, base_life: i32) -> EngineStartup {
    // Base reliability defined as a percentage of UINT16_MAX.
    const RELIABILITY_START: u32 = 0x7AE0;
    const RELIABILITY_MAX: u32 = 0xBFFF;
    const RELIABILITY_FINAL: u32 = 0x3FFF;

    let intro_random = Randomizer::with_seed(intro_seed).next();

    let mut random = Randomizer::with_seed(reliability_seed);
    // 14 bits give up to an additional 25%p reliability on top of the base reliability.
    let r = random.next();
    let reliability_start = ((r >> 16) & 0x3FFF) + RELIABILITY_START;
    let reliability_max = (r & 0x3FFF) + RELIABILITY_MAX;
    let r = random.next();
    let reliability_final = ((r >> 16) & 0x3FFF) + RELIABILITY_FINAL;
    let duration_phase_1 = (r & 0x1F) + 7;
    let duration_phase_2 = 0.max(((r >> 5) & 0xF) as i32 + base_life.wrapping_mul(12) - 96);
    let duration_phase_3 = ((r >> 9) & 0x7F) + 120;
    EngineStartup {
        intro_random,
        reliability_start: reliability_start as u16,
        reliability_max: reliability_max as u16,
        reliability_final: reliability_final as u16,
        duration_phase_1: duration_phase_1 as u16,
        duration_phase_2: duration_phase_2 as u16,
        duration_phase_3: duration_phase_3 as u16,
    }
}

/// The C ABI of the engine reliability.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_engine_calc_reliability(e: *const EngineReliability) -> u8 {
        calc_reliability(unsafe { &*e })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_engine_startup_random(intro_seed: u32, reliability_seed: u32, base_life: i32) -> EngineStartup {
        startup_random(intro_seed, reliability_seed, base_life)
    }
}
