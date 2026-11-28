/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/core/random_func.{hpp,cpp}`: the deterministic pseudo random generator.
//!
//! The game state generator must produce exactly the same sequence as the C++ one,
//! otherwise savegames replay differently and network games desync.

/// Pseudo random number generator; layout identical to the C++ `Randomizer`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Randomizer {
    pub state: [u32; 2],
}

impl Randomizer {
    /// Create a generator seeded with `seed`.
    pub const fn with_seed(seed: u32) -> Self {
        Self { state: [seed, seed] }
    }

    /// Generate the next pseudo random number (\`Randomizer::Next\`).
    #[allow(clippy::should_implement_trait)] // Mirrors the C++ name; this is not an iterator.
    pub fn next(&mut self) -> u32 {
        let s = self.state[0];
        let t = self.state[1];
        self.state[0] = s.wrapping_add((t ^ 0x1234_567F).rotate_right(7)).wrapping_add(1);
        self.state[1] = s.rotate_right(3).wrapping_sub(1);
        self.state[1]
    }

    /// Generate the next pseudo random number in `[0, limit)`.
    pub fn next_limit(&mut self, limit: u32) -> u32 {
        scale_to_limit(self.next(), limit)
    }

    /// (Re)set the state of the generator.
    pub fn set_seed(&mut self, seed: u32) {
        *self = Self::with_seed(seed);
    }
}

/// Scale a 32 bit random value to `[0, limit)`.
pub const fn scale_to_limit(value: u32, limit: u32) -> u32 {
    ((value as u64 * limit as u64) >> 32) as u32
}

/// Seed of the interactive generator derived from the game seed, as `SetRandomSeed` does.
pub const fn interactive_seed(seed: u32) -> u32 {
    seed.wrapping_mul(0x1234567)
}

/// Returns true with probability a/b, given the random value `r` (`Chance16I`).
pub fn chance16i(a: u32, b: u32, r: u32) -> bool {
    debug_assert!(b != 0);
    ((r as u16 as u32).wrapping_mul(b).wrapping_add(b / 2) >> 16) < a
}

pub mod ffi {
    use super::Randomizer;

    /// # Safety
    /// `r` must point to a valid, exclusively accessed `Randomizer`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_randomizer_next(r: *mut Randomizer) -> u32 {
        unsafe { (*r).next() }
    }

    /// # Safety
    /// `r` must point to a valid, exclusively accessed `Randomizer`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_randomizer_set_seed(r: *mut Randomizer, seed: u32) {
        unsafe { (*r).set_seed(seed) }
    }

    /// # Safety
    /// Both pointers must be valid and distinct.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_set_random_seed(game: *mut Randomizer, interactive: *mut Randomizer, seed: u32) {
        unsafe {
            (*game).set_seed(seed);
            (*interactive).set_seed(super::interactive_seed(seed));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference implementation written literally after the C++ code.
    fn reference_next(state: &mut [u32; 2]) -> u32 {
        let s = state[0];
        let t = state[1];
        state[0] = s.wrapping_add((t ^ 0x1234567F).rotate_right(7)).wrapping_add(1);
        state[1] = s.rotate_right(3).wrapping_sub(1);
        state[1]
    }

    #[test]
    fn sequence_matches_reference() {
        for seed in [0u32, 1, 0xDEADBEEF, u32::MAX] {
            let mut r = Randomizer::with_seed(seed);
            let mut s = [seed, seed];
            for _ in 0..10_000 {
                assert_eq!(r.next(), reference_next(&mut s));
            }
        }
    }

    #[test]
    fn known_values() {
        // Values produced by the C++ Randomizer with seed 0.
        let mut r = Randomizer::with_seed(0);
        assert_eq!(r.next(), 0xFFFF_FFFF);
        assert_eq!(r.state, [0xFE24_68AD, 0xFFFF_FFFF]);
    }

    #[test]
    fn scale() {
        assert_eq!(scale_to_limit(u32::MAX, 10), 9);
        assert_eq!(scale_to_limit(0, 10), 0);
        assert_eq!(scale_to_limit(0x8000_0000, 10), 5);
    }
}
