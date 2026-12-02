/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the industry generation of `src/industry_cmd.cpp`: the industries of a new map (`GenerateIndustries`,
//! `PlaceIndustry`), the planning of new industries during the game (`IndustryBuildData`) and the daily choice
//! between creating an industry and changing the production of one. The probabilities of the industry types
//! (specs and NewGRF callbacks), creating an industry at a tile and changing a production are C++ callbacks.

use crate::core::random::{Randomizer, chance16i};
use std::ffi::c_void;

/// `NUM_INDUSTRYTYPES`.
pub const NUM_INDUSTRYTYPES: usize = 240;
/// `IndustryAvailabilityCallType` values.
const IACT_MAPGENERATION: u8 = 0;
const IACT_RANDOMCREATION: u8 = 1;
/// `IndustryDensity::FundedOnly`.
const ID_FUND_ONLY: u8 = 0;
/// `IndustryDensity::Custom`.
const ID_CUSTOM: u8 = 6;

/// `IndustryTypeBuildData`, same layout as the C++ struct.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct IndustryTypeBuildData {
    pub probability: u32,
    pub min_number: u8,
    pub target_count: u16,
    pub max_wait: u16,
    pub wait_count: u16,
}

/// `IndustryBuildData`, same layout as the C++ struct (`_industry_builder`).
#[repr(C)]
pub struct IndustryBuildData {
    pub builddata: [IndustryTypeBuildData; NUM_INDUSTRYTYPES],
    /// Number of wanted industries (bits 31-16), and a fraction (bits 15-0).
    pub wanted_inds: u32,
}

const _: () = assert!(std::mem::size_of::<IndustryTypeBuildData>() == 12);

/// What the industry generation needs from C++, set once at start-up.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct IndustryBuildHost {
    /// The game random generator (`_random`).
    pub random: *mut Randomizer,
    /// `GetScaledIndustryGenerationProbability(it, water, &force_at_least_one)`.
    pub generation_probability: unsafe extern "C" fn(it: u8, water: bool, force_at_least_one: *mut bool) -> u32,
    /// `GetIndustryGamePlayProbability(it, &min_number)`.
    pub game_play_probability: unsafe extern "C" fn(it: u8, min_number: *mut u8) -> u32,
    /// `GetNumberOfIndustries`.
    pub number_of_industries: unsafe extern "C" fn() -> u32,
    /// `Map::ScaleByLandProportion`.
    pub scale_by_land_proportion: unsafe extern "C" fn(n: u32) -> u32,
    /// `SetGeneratingWorldProgress` of the land or water industries.
    pub set_generating_progress: unsafe extern "C" fn(water: bool, total: u32),
    /// `IncreaseGeneratingWorldProgress` of the land or water industries.
    pub increase_generating_progress: unsafe extern "C" fn(water: bool),
    /// `CreateNewIndustry(tile, type, creation_type)`, as company `OWNER_NONE` when asked; the industry or null.
    pub create_new_industry: unsafe extern "C" fn(tile: u32, it: u8, creation_type: u8, as_owner_none: bool) -> *mut c_void,
    /// `AdvertiseIndustryOpening`.
    pub advertise_opening: unsafe extern "C" fn(industry: *mut c_void),
    /// `Industry::GetIndustryTypeCount`.
    pub type_count: unsafe extern "C" fn(it: u8) -> u16,
    /// `GetCurrentTotalNumberOfIndustries`.
    pub total_industries: unsafe extern "C" fn() -> u32,
    /// `EconomyIsInRecession`.
    pub in_recession: unsafe extern "C" fn() -> bool,
    /// Change the production of a random industry (`Industry::GetRandom` and `ChangeIndustryProduction(i, false)`).
    pub change_random_industry: unsafe extern "C" fn(),
    /// `Map::ScaleBySize`.
    pub scale_by_size: unsafe extern "C" fn(n: u32) -> u32,
    /// `_settings_game.difficulty.industry_density`.
    pub industry_density: *const u8,
    /// `_game_mode`.
    pub game_mode: *const u8,
}

static mut HOST: Option<IndustryBuildHost> = None;

fn host() -> &'static IndustryBuildHost {
    // SAFETY: written once at start-up, before the game runs.
    unsafe { (*(&raw const HOST)).as_ref().expect("industry build host not initialised") }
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

fn density() -> u8 {
    unsafe { *host().industry_density }
}

fn editor() -> bool {
    unsafe { *host().game_mode == 2 }
}

/// `RandomTile`.
fn random_tile() -> u32 {
    let m = unsafe { crate::map::map() };
    random() & m.tile_mask
}

/// `PlaceIndustry`: try a number of random tiles; the industry or null.
fn place_industry(it: u8, creation_type: u8, try_hard: bool, as_owner_none: bool) -> *mut c_void {
    let tries = if try_hard { 10000 } else { 2000 };
    for _ in 0..tries {
        let tile = random_tile();
        let ind = call!(create_new_industry(tile, it, creation_type, as_owner_none));
        if !ind.is_null() {
            return ind;
        }
    }
    std::ptr::null_mut()
}

/// `PlaceInitialIndustry`.
fn place_initial_industry(it: u8, water: bool, try_hard: bool) {
    call!(increase_generating_progress(water));
    place_industry(it, IACT_MAPGENERATION, try_hard, true);
}

/// `IndustryGenerationProbabilities`.
struct Probabilities {
    probs: Vec<u32>,
    force_one: Vec<bool>,
    total: u64,
    num_forced: u32,
}

/// `GetScaledProbabilities`.
fn scaled_probabilities(water: bool) -> Probabilities {
    let mut p = Probabilities { probs: vec![0; NUM_INDUSTRYTYPES], force_one: vec![false; NUM_INDUSTRYTYPES], total: 0, num_forced: 0 };
    for it in 0..NUM_INDUSTRYTYPES {
        let mut force = false;
        p.probs[it] = call!(generation_probability(it as u8, water, &mut force));
        p.force_one[it] = force;
        p.total += p.probs[it] as u64;
        if force {
            p.num_forced += 1;
        }
    }
    p
}

impl IndustryTypeBuildData {
    /// `IndustryTypeBuildData::Reset`.
    fn reset(&mut self) {
        *self = IndustryTypeBuildData { probability: 0, min_number: 0, target_count: 0, max_wait: 1, wait_count: 0 };
    }

    /// `IndustryTypeBuildData::GetIndustryTypeData`: whether the probability or minimal number changed.
    fn update_type_data(&mut self, it: u8) -> bool {
        let mut min_number = 0u8;
        let probability = call!(game_play_probability(it, &mut min_number));
        let changed = min_number != self.min_number || probability != self.probability;
        self.min_number = min_number;
        self.probability = probability;
        changed
    }
}

impl IndustryBuildData {
    /// `IndustryBuildData::Reset`.
    pub fn reset(&mut self) {
        self.wanted_inds = call!(total_industries()) << 16;
        for b in &mut self.builddata {
            b.reset();
        }
    }

    /// `IndustryBuildData::EconomyMonthlyLoop`: add a fraction of a new industry each month while the
    /// construction keeps up.
    pub fn economy_monthly_loop(&mut self) {
        // 3.5 industries per decade; the lower 16 bits are a fraction.
        const NEWINDS_PER_MONTH: u32 = 0x38000 / (10 * 12);
        if density() == ID_FUND_ONLY {
            return;
        }
        let max_behind = 1 + 99u32.min(call!(scale_by_size(3)));
        if call!(total_industries()) + max_behind >= (self.wanted_inds >> 16) {
            self.wanted_inds = self.wanted_inds.wrapping_add(call!(scale_by_size(NEWINDS_PER_MONTH)));
        }
    }

    /// `IndustryBuildData::SetupTargetCount`: how many industries of each type are wanted.
    fn setup_target_count(&mut self) {
        let mut changed = false;
        let mut num_planned: u32 = 0;
        for it in 0..NUM_INDUSTRYTYPES {
            changed |= self.builddata[it].update_type_data(it as u8);
            num_planned += self.builddata[it].target_count as u32;
        }
        let mut total_amount = self.wanted_inds >> 16;
        changed |= num_planned != total_amount;
        // Still the same industries: no new random targets.
        if !changed {
            return;
        }

        let mut force_build: u32 = 0;
        let mut total_prob: u32 = 0;
        for b in &mut self.builddata {
            force_build += b.min_number as u32;
            b.target_count = b.min_number as u16;
            total_prob = total_prob.wrapping_add(b.probability);
        }
        if total_prob == 0 {
            return;
        }

        // The forced industries are not available for the weighted choice.
        total_amount = total_amount.saturating_sub(force_build);
        while total_amount > 0 {
            let mut r = random_range(total_prob);
            let mut it = 0;
            while r >= self.builddata[it].probability {
                r -= self.builddata[it].probability;
                it += 1;
                assert!(it < NUM_INDUSTRYTYPES);
            }
            assert!(self.builddata[it].probability > 0);
            self.builddata[it].target_count += 1;
            total_amount -= 1;
        }
    }

    /// `IndustryBuildData::TryBuildNewIndustry`: try to create a random industry during the game.
    pub fn try_build_new_industry(&mut self) {
        self.setup_target_count();

        let count_of = |it: usize| call!(type_count(it as u8)) as i32;
        let mut missing: i32 = 0;
        let mut count: u32 = 0;
        let mut total_prob: u32 = 0;
        let mut forced_build = NUM_INDUSTRYTYPES;
        for it in 0..NUM_INDUSTRYTYPES {
            let difference = self.builddata[it].target_count as i32 - count_of(it);
            missing += difference;
            // This type may not be built now.
            if self.builddata[it].wait_count > 0 {
                continue;
            }
            if difference > 0 {
                if count_of(it) == 0 && self.builddata[it].min_number > 0 {
                    // A type that should exist at least once is missing: force the most needed one.
                    if forced_build == NUM_INDUSTRYTYPES || difference > self.builddata[forced_build].target_count as i32 - count_of(forced_build) {
                        forced_build = it;
                    }
                }
                total_prob = total_prob.wrapping_add(difference as u32);
                count += 1;
            }
        }

        if call!(in_recession()) || (forced_build == NUM_INDUSTRYTYPES && (missing <= 0 || total_prob == 0)) {
            count = 0;
        }

        if count >= 1 {
            let it = if forced_build != NUM_INDUSTRYTYPES {
                forced_build
            } else {
                // A weighted random type; no random number with a single candidate.
                let mut r = if count > 1 { random_range(total_prob) } else { 0 };
                let mut it = 0;
                while it < NUM_INDUSTRYTYPES {
                    if self.builddata[it].wait_count == 0 {
                        let difference = self.builddata[it].target_count as i32 - count_of(it);
                        if difference > 0 {
                            if count == 1 || r < difference as u32 {
                                break;
                            }
                            r -= difference as u32;
                        }
                    }
                    it += 1;
                }
                assert!(it < NUM_INDUSTRYTYPES && self.builddata[it].target_count as i32 > count_of(it));
                it
            };

            let ind = place_industry(it as u8, IACT_RANDOMCREATION, false, false);
            let b = &mut self.builddata[it];
            if ind.is_null() {
                // Compensate for the decrement below.
                b.wait_count = b.max_wait + 1;
                b.max_wait = 1000.min(b.max_wait + 2);
            } else {
                call!(advertise_opening(ind));
                b.max_wait = (b.max_wait / 2).max(1);
            }
        }

        for b in &mut self.builddata {
            if b.wait_count > 0 {
                b.wait_count -= 1;
            }
        }
    }

    /// The industry part of the daily economy loop: create industries or change productions.
    pub fn daily_changes(&mut self, change_loop: u16) {
        // Between 3% and 9% chance of creating a new industry.
        let mut perc: u32 = 3;
        let wanted = self.wanted_inds >> 16;
        let total = call!(total_industries());
        if wanted > total {
            perc = 9u32.min(perc + wanted - total);
        }
        for _ in 0..change_loop {
            if chance16i(perc, 100, random()) {
                self.try_build_new_industry();
            } else {
                call!(change_random_industry());
            }
        }
    }
}

/// `GenerateIndustries`: the industries of a new map, land and water based ones in turn.
pub fn generate_industries(builder: &mut IndustryBuildData) {
    if !editor() && density() == ID_FUND_ONLY {
        return;
    }

    // All probabilities first: the totals of both are needed for scaling.
    let lprob = scaled_probabilities(false);
    let wprob = scaled_probabilities(true);

    for water in [false, true] {
        let p = if water { &wprob } else { &lprob };

        // The total number of industries scaled by the land/water proportion.
        let mut total_amount: u32 = 0;
        if lprob.total + wprob.total > 0 {
            total_amount = (p.total * call!(number_of_industries()) as u64 / (lprob.total + wprob.total)) as u32;
        }
        // Land industries scale to the land proportion, unless a custom number is set.
        if !water && density() != ID_CUSTOM {
            total_amount = call!(scale_by_land_proportion(total_amount));
        }
        // The forced industries are generated even if the scaled amount is too low.
        if p.total == 0 || total_amount < p.num_forced {
            total_amount = p.num_forced;
        }

        call!(set_generating_progress(water, total_amount));

        // One industry per forced type, independent of the probabilities.
        for it in 0..NUM_INDUSTRYTYPES {
            if p.force_one[it] {
                assert!(total_amount > 0);
                total_amount -= 1;
                place_initial_industry(it as u8, water, true);
            }
        }

        // The remaining industries by their probabilities.
        for _ in 0..total_amount {
            let mut r = random_range(p.total as u32) as u64;
            let mut it = 0;
            while r >= p.probs[it] as u64 {
                r -= p.probs[it] as u64;
                it += 1;
                assert!(it < NUM_INDUSTRYTYPES);
            }
            assert!(p.probs[it] > 0);
            place_initial_industry(it as u8, water, false);
        }
    }

    builder.reset();
}

/// The C ABI of the industry generation.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    /// Install the C++ callbacks of the industry generation.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_industry_build_init(h: IndustryBuildHost) {
        unsafe { *(&raw mut HOST) = Some(h) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_industry_generate(builder: *mut IndustryBuildData) {
        generate_industries(unsafe { &mut *builder })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_industry_builder_reset(builder: *mut IndustryBuildData) {
        unsafe { (*builder).reset() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_industry_builder_monthly(builder: *mut IndustryBuildData) {
        unsafe { (*builder).economy_monthly_loop() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_industry_builder_try_build(builder: *mut IndustryBuildData) {
        unsafe { (*builder).try_build_new_industry() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_industry_builder_daily(builder: *mut IndustryBuildData, change_loop: u16) {
        unsafe { (*builder).daily_changes(change_loop) }
    }
}
