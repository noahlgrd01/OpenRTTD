/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `ChangeIndustryProduction` (`src/industry_cmd.cpp`): the monthly and random production changes of an
//! industry in the original and smooth economies, the results of the NewGRF production change callbacks, and
//! closures. The NewGRF callback itself, the produced cargo slots, recomputing the multipliers and the news are C++
//! callbacks.

use crate::core::random::{Randomizer, chance16i};
use std::ffi::c_void;

/// `PRODLEVEL_*`.
const PRODLEVEL_CLOSURE: u8 = 0x00;
const PRODLEVEL_MINIMUM: u8 = 0x04;
const PRODLEVEL_MAXIMUM: u8 = 0x80;
/// `IndustryControlFlag` bits.
const ICF_NO_PRODUCTION_DECREASE: u8 = 1 << 0;
const ICF_NO_PRODUCTION_INCREASE: u8 = 1 << 1;
const ICF_NO_CLOSURE: u8 = 1 << 2;
const ICF_EXTERNAL_PROD_LEVEL: u8 = 1 << 3;
/// `IndustryLifeType` bits.
const ILT_EXTRACTIVE: u8 = 1 << 0;
const ILT_ORGANIC: u8 = 1 << 1;
const ILT_PROCESSING: u8 = 1 << 2;
/// `EconomyType` values.
const ECONOMY_SMOOTH: u8 = 1;
const ECONOMY_FROZEN: u8 = 2;
/// `LandscapeType::Temperate`.
const LT_TEMPERATE: u8 = 0;
const PERCENT_TRANSPORTED_60: u8 = 153;
const PERCENT_TRANSPORTED_80: u8 = 204;
/// `PROCESSING_INDUSTRY_ABANDONMENT_YEARS`.
const PROCESSING_INDUSTRY_ABANDONMENT_YEARS: i32 = 5;
/// `STR_NULL`.
const STR_NULL: u32 = 0;
/// `CALLBACK_FAILED`.
const CALLBACK_FAILED: u16 = 0xFFFF;

/// The industry spec properties used by the production changes.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProductionSpec {
    pub production_up_text: u32,
    pub production_down_text: u32,
    pub closure_text: u32,
    /// `IndustryLifeTypes`.
    pub life_type: u8,
    /// `IndustrySpec::UsesOriginalEconomy`.
    pub original_economy: bool,
    /// `IndustryCallbackMask::MonthlyProdChange`.
    pub monthly_callback: bool,
    /// `IndustryCallbackMask::ProductionChange`.
    pub random_callback: bool,
    /// `IndustryBehaviour::DontIncrProd`.
    pub dont_increase_production: bool,
    /// `IndustryBehaviour::NoPaxProdClamp`.
    pub no_pax_production_clamp: bool,
}

/// A produced cargo slot of an industry.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProducedSlot {
    pub cargo: u8,
    pub valid: bool,
    pub passengers: bool,
    pub rate: u8,
    /// `history[LAST_MONTH].PctTransported()`.
    pub pct_transported_last_month: u8,
}

/// The industry whose production changes.
#[repr(C)]
pub struct ProductionIndustry {
    pub industry: *mut c_void,
    pub prod_level: *mut u8,
    pub last_prod_year: i32,
    /// `IndustryControlFlags`.
    pub ctlflags: u8,
    pub num_produced: u8,
    pub spec: ProductionSpec,
}

/// What the production changes need from C++, set once at start-up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProductionHost {
    /// The game random generator (`_random`).
    pub random: *mut Randomizer,
    /// The NewGRF production change callback (monthly or random): its result or `CALLBACK_FAILED`, the custom
    /// message (or `STR_NULL`) and the production level of result 0xF.
    pub grf_callback: unsafe extern "C" fn(industry: *mut c_void, monthly: bool, custom_str: *mut u32, level: *mut u8) -> u16,
    /// A produced cargo slot (`Industry::GetProduced`).
    pub produced: unsafe extern "C" fn(industry: *mut c_void, slot: u8) -> ProducedSlot,
    pub set_rate: unsafe extern "C" fn(industry: *mut c_void, slot: u8, rate: u8),
    /// `ReportNewsProductionChangeIndustry`.
    pub report_change: unsafe extern "C" fn(industry: *mut c_void, cargo: u8, percent: i32),
    /// `Industry::RecomputeProductionMultipliers`.
    pub recompute_multipliers: unsafe extern "C" fn(industry: *mut c_void),
    /// `CheckIndustryCloseDownProtection`.
    pub close_down_protected: unsafe extern "C" fn(industry: *mut c_void) -> bool,
    /// The industry is closing: redraw its window.
    pub closing: unsafe extern "C" fn(industry: *mut c_void),
    /// The news of a production change or closure, with its script events.
    pub news: unsafe extern "C" fn(industry: *mut c_void, str: u32, closeit: bool),
    /// `_settings_game.economy.type`.
    pub economy_type: *const u8,
    /// `_settings_game.game_creation.landscape`.
    pub landscape: *const u8,
    /// `TimerGameEconomy::year`.
    pub economy_year: *const i32,
}

static mut HOST: Option<ProductionHost> = None;

fn host() -> &'static ProductionHost {
    // SAFETY: written once at start-up, before the game runs.
    unsafe { (*(&raw const HOST)).as_ref().expect("industry production host not initialised") }
}

macro_rules! call {
    ($f:ident($($a:expr),*)) => {
        unsafe { (host().$f)($($a),*) }
    };
}

fn random() -> u32 {
    // SAFETY: the live C++ generator, used from the game loop only.
    unsafe { (*host().random).next() }
}

fn random_range(limit: u32) -> u32 {
    unsafe { (*host().random).next_limit(limit) }
}

fn chance16(a: u32, b: u32) -> bool {
    chance16i(a, b, random())
}

/// `ChangeIndustryProduction`: change the production of an industry, or close it.
/// `monthly`: the monthly call, else the random one.
pub fn change_production(i: &ProductionIndustry, monthly: bool) {
    let ind = i.industry;
    let spec = &i.spec;
    // SAFETY: points into the live C++ industry.
    let prod_level = unsafe { &mut *i.prod_level };
    let (economy_type, landscape, economy_year) = unsafe { (*host().economy_type, *host().landscape, *host().economy_year) };

    let mut str = STR_NULL;
    let mut closeit = false;
    let mut standard = false;
    let mut suppress_message = false;
    // Reinitialise the production rates to match the production level.
    let mut recalculate_multipliers = false;
    // Industries with production related callbacks use the original economy.
    let original_economy = spec.original_economy;
    let mut div: u8 = 0;
    let mut mul: u8 = 0;
    let mut increment: i8 = 0;

    let callback_enabled = if monthly { spec.monthly_callback } else { spec.random_callback };
    if callback_enabled {
        let mut custom_str = STR_NULL;
        let mut level = 0u8;
        let res = call!(grf_callback(ind, monthly, &mut custom_str, &mut level));
        // A failed callback means "do nothing".
        if res != CALLBACK_FAILED {
            suppress_message = res & (1 << 7) != 0;
            if res & (1 << 8) != 0 {
                str = custom_str;
            }
            match res & 0x0F {
                // Do nothing, but show the custom message if any.
                0x0 => {}
                // Halve the production; at a quarter of the default it closes instead.
                0x1 => div = 1,
                // Double the production if below eight times the original.
                0x2 => mul = 1,
                // Announce the imminent closure.
                0x3 => closeit = true,
                // The standard random change, as for a primary industry.
                0x4 => standard = true,
                // Divide by 4, 8, 16, 32.
                r @ 0x5..=0x8 => div = (r - 0x3) as u8,
                // Multiply by 4, 8, 16, 32.
                r @ 0x9..=0xC => mul = (r - 0x7) as u8,
                0xD => increment = -1,
                0xE => increment = 1,
                // Set the production level to the third byte of register 0x100.
                _ => {
                    *prod_level = level.clamp(PRODLEVEL_MINIMUM, PRODLEVEL_MAXIMUM);
                    recalculate_multipliers = true;
                }
            }
        }
    } else {
        if monthly == original_economy {
            return;
        }
        if !original_economy && economy_type == ECONOMY_FROZEN {
            return;
        }
        // Black holes (power plants, banks) do not change.
        if spec.life_type == 0 {
            return;
        }
    }

    if standard || (!callback_enabled && spec.life_type & (ILT_ORGANIC | ILT_EXTRACTIVE) != 0) {
        let only_decrease = spec.dont_increase_production && landscape == LT_TEMPERATE;

        if original_economy {
            if only_decrease || chance16(1, 3) {
                // More than 60% transported: 66% chance of an increase, else 33%.
                let pct = call!(produced(ind, 0)).pct_transported_last_month;
                if !only_decrease && (pct > PERCENT_TRANSPORTED_60) != chance16(1, 3) {
                    mul = 1;
                } else {
                    div = 1;
                }
            }
        } else if economy_type == ECONOMY_SMOOTH {
            closeit = i.ctlflags & (ICF_NO_CLOSURE | ICF_NO_PRODUCTION_DECREASE) == 0;
            for slot in 0..i.num_produced {
                let p = call!(produced(ind, slot));
                if !p.valid {
                    continue;
                }
                let r = random();
                let old_prod = p.rate as i32;
                let mut new_prod = old_prod;

                // A 1 in 22 chance to change, up or down depending on the transported part last month.
                if chance16i(1, 22, r >> 16) {
                    let direction = if only_decrease {
                        -1
                    } else if p.pct_transported_last_month <= PERCENT_TRANSPORTED_60 {
                        if chance16i(1, 3, r) { 1 } else { -1 }
                    } else if p.pct_transported_last_month <= PERCENT_TRANSPORTED_80 {
                        if chance16i(2, 3, r) { 1 } else { -1 }
                    } else if chance16i(5, 6, r) {
                        1
                    } else {
                        -1
                    };
                    let step = (((random_range(50) + 10) * old_prod as u32) >> 8).max(1);
                    new_prod += direction * step as i32;
                }

                // No overflow, and no over-production of oil rig passengers.
                new_prod = new_prod.clamp(1, 255);
                if p.passengers && !spec.no_pax_production_clamp {
                    new_prod = new_prod.clamp(0, 16);
                }

                // The override flags prevent a decided change.
                if i.ctlflags & ICF_NO_PRODUCTION_DECREASE != 0 && new_prod < old_prod {
                    continue;
                }
                if i.ctlflags & ICF_NO_PRODUCTION_INCREASE != 0 && new_prod > old_prod {
                    continue;
                }

                // Keep closing an industry at the lowest possible production rate.
                if new_prod == old_prod && old_prod > 1 {
                    closeit = false;
                    continue;
                }

                let percent = if old_prod == 0 { 100 } else { new_prod * 100 / old_prod - 100 };
                call!(set_rate(ind, slot, new_prod as u8));

                // Close the industry at the lowest possible production rate.
                if new_prod > 1 {
                    closeit = false;
                }
                if percent.abs() >= 10 {
                    call!(report_change(ind, p.cargo, percent));
                }
            }
        }
    }

    // The override flags prevent a decided change.
    if i.ctlflags & ICF_NO_PRODUCTION_DECREASE != 0 && (div > 0 || increment < 0) {
        return;
    }
    if i.ctlflags & ICF_NO_PRODUCTION_INCREASE != 0 && (mul > 0 || increment > 0) {
        return;
    }
    if i.ctlflags & ICF_EXTERNAL_PROD_LEVEL != 0 {
        div = 0;
        mul = 0;
        increment = 0;
    }

    if !callback_enabled
        && spec.life_type & ILT_PROCESSING != 0
        && economy_year - i.last_prod_year >= PROCESSING_INDUSTRY_ABANDONMENT_YEARS
        && chance16(1, if original_economy { 2 } else { 180 })
    {
        closeit = true;
    }

    // Increase if needed.
    while mul != 0 && *prod_level < PRODLEVEL_MAXIMUM {
        mul -= 1;
        *prod_level = ((*prod_level as u32) * 2).min(PRODLEVEL_MAXIMUM as u32) as u8;
        recalculate_multipliers = true;
        if str == STR_NULL {
            str = spec.production_up_text;
        }
    }

    // Decrease if needed.
    while div != 0 && !closeit {
        div -= 1;
        if *prod_level == PRODLEVEL_MINIMUM {
            closeit = true;
            break;
        }
        *prod_level = (*prod_level / 2).max(PRODLEVEL_MINIMUM);
        recalculate_multipliers = true;
        if str == STR_NULL {
            str = spec.production_down_text;
        }
    }

    // Increase or decrease the production level if needed.
    if increment != 0 {
        if increment < 0 && *prod_level == PRODLEVEL_MINIMUM {
            closeit = true;
        } else {
            *prod_level = (*prod_level as i32 + increment as i32).clamp(PRODLEVEL_MINIMUM as i32, PRODLEVEL_MAXIMUM as i32) as u8;
            recalculate_multipliers = true;
        }
    }

    // Keep the production rates synchronised with the production level.
    if recalculate_multipliers {
        call!(recompute_multipliers(ind));
    }

    // Close if needed and allowed.
    if closeit && !call!(close_down_protected(ind)) && i.ctlflags & ICF_NO_CLOSURE == 0 {
        *prod_level = PRODLEVEL_CLOSURE;
        call!(closing(ind));
        str = spec.closure_text;
    }

    if !suppress_message && str != STR_NULL {
        call!(news(ind, str, closeit));
    }
}

/// The C ABI of the production changes.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// Install the C++ callbacks of the production changes.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_industry_production_init(h: ProductionHost) {
        unsafe { *(&raw mut HOST) = Some(h) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_industry_change_production(i: *const ProductionIndustry, monthly: bool) {
        change_production(unsafe { &*i }, monthly)
    }
}
