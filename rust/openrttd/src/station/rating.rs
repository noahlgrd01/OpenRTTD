/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Core of `UpdateStationRating` (`src/station_cmd.cpp`): the rating of one cargo at a station from the speed,
//! waiting time and amount of the cargo, the vehicle age and a statue, and the random loss of waiting cargo.
//! The NewGRF rating callback, the cheat, and the truncation of the cargo itself stay in C++.

use crate::core::random::Randomizer;

/// Inputs of the rating of one cargo; layout identical to `RttdStationRatingInput`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct RatingInput {
    /// Rating from the NewGRF callback or the cheat, when `skip` is set.
    pub rating: i32,
    /// The speed, waiting time and waiting amount parts are skipped (callback or cheat).
    pub skip: bool,
    /// The last vehicle that loaded was a ship (waiting times count less).
    pub ship: bool,
    /// The owner has a statue in the town.
    pub statue: bool,
    pub last_speed: u8,
    pub time_since_pickup: u8,
    pub last_age: u8,
    /// Current rating, before this update.
    pub old_rating: u8,
    pub max_waiting_cargo: u32,
    /// Available cargo.
    pub waiting: u32,
    /// Number of next hops of the cargo.
    pub num_dests: u32,
}

/// Results; layout identical to `RttdStationRatingOutput`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RatingOutput {
    pub rating: u8,
    /// The waiting amount after random losses and capping.
    pub waiting: u32,
    pub waiting_changed: bool,
}

const WAITING_CARGO_THRESHOLD: u32 = 1 << 12;
const WAITING_CARGO_CUT_FACTOR: u32 = 1 << 6;
const MAX_WAITING_CARGO: u32 = 1 << 15;

/// The rating update of one cargo.
pub fn update_rating(i: &RatingInput, random: &mut Randomizer) -> RatingOutput {
    let mut rating = i.rating;
    let mut waiting = i.waiting;
    let mut waiting_changed = false;
    let waiting_avg = waiting / (i.num_dests + 1);

    if !i.skip {
        let b = i.last_speed as i32 - 85;
        if b >= 0 {
            rating += b >> 2;
        }

        let mut waittime = i.time_since_pickup;
        if i.ship {
            waittime >>= 2;
        }
        if waittime <= 21 {
            rating += 25;
        }
        if waittime <= 12 {
            rating += 25;
        }
        if waittime <= 6 {
            rating += 45;
        }
        if waittime <= 3 {
            rating += 35;
        }

        rating -= 90;
        let m = i.max_waiting_cargo;
        if m <= 1500 {
            rating += 55;
        }
        if m <= 1000 {
            rating += 35;
        }
        if m <= 600 {
            rating += 10;
        }
        if m <= 300 {
            rating += 20;
        }
        if m <= 100 {
            rating += 10;
        }
    }

    if i.statue {
        rating += 26;
    }

    let age = i.last_age;
    if age < 3 {
        rating += 10;
    }
    if age < 2 {
        rating += 10;
    }
    if age < 1 {
        rating += 13;
    }

    // Only change the rating in steps of -2..2.
    let or_ = i.old_rating as i32;
    let rating = (or_ + (rating - or_).clamp(-2, 2)).clamp(0, 255);

    // A bad rating with much cargo waiting per destination loses a random amount of cargo.
    if rating <= 64 && waiting_avg >= 100 {
        let mut dec = random.next() & 0x1F;
        if waiting_avg < 200 {
            dec &= 7;
        }
        waiting = waiting.wrapping_sub((dec + 1).wrapping_mul(i.num_dests));
        waiting_changed = true;
    }

    // With a rating up to 127, maybe lose some cargo.
    if rating <= 127 && waiting != 0 {
        let r = random.next();
        if rating <= (r & 0x7F) as i32 {
            waiting = (waiting as i32 - (((r >> 8) & 3) + 1).wrapping_mul(i.num_dests) as i32).max(0) as u32;
            waiting_changed = true;
        }
    }

    // Increasingly aggressive truncation of large amounts.
    if waiting > WAITING_CARGO_THRESHOLD {
        let difference = waiting - WAITING_CARGO_THRESHOLD;
        waiting -= difference / WAITING_CARGO_CUT_FACTOR;
        waiting = waiting.min(MAX_WAITING_CARGO);
        waiting_changed = true;
    }

    RatingOutput { rating: rating as u8, waiting, waiting_changed }
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// All pointers must be valid; `random` is the game random generator.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_station_update_rating(i: *const RatingInput, random: *mut Randomizer, out: *mut RatingOutput) {
        unsafe { *out = update_rating(&*i, &mut *random) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rating_steps_and_losses() {
        let mut r = Randomizer::with_seed(1);
        let good = RatingInput {
            last_speed: 120,
            time_since_pickup: 2,
            last_age: 0,
            old_rating: 175,
            max_waiting_cargo: 50,
            waiting: 50,
            num_dests: 1,
            ..Default::default()
        };
        let out = update_rating(&good, &mut r);
        assert_eq!(out, RatingOutput { rating: 177, waiting: 50, waiting_changed: false });

        // Many packets waiting for a long time with a bad rating: cargo is lost.
        let bad =
            RatingInput { time_since_pickup: 200, last_age: 200, old_rating: 30, max_waiting_cargo: 5000, waiting: 6000, num_dests: 2, ..Default::default() };
        let out = update_rating(&bad, &mut r);
        assert_eq!(out.rating, 28);
        assert!(out.waiting_changed && out.waiting < 6000);
    }
}
