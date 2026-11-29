/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the town name generators of `src/townname.cpp` (`GenerateTownNameString`); the part tables are
//! generated from `src/table/townname.h` into `tables.rs` by `rust/tools/gen_townname_tables.py`.
//!
//! Names are built as bytes (UTF-8) exactly like the C++ code, including the byte level fix-ups of the
//! English and Finnish generators.

#[allow(clippy::all)]
mod tables;

use tables::*;

/// A Czech adjective (`CzechNameAdj`).
pub struct CzechNameAdj {
    /// `CzechPattern`.
    pub pattern: u8,
    /// `CzechChooseFlags` bits.
    pub choose: u8,
    pub name: &'static str,
}

/// A Czech substantive part (`CzechNameSubst`).
pub struct CzechNameSubst {
    /// `CzechGender`.
    pub gender: u8,
    /// `CzechAllowFlags` bits.
    pub allow: u8,
    /// `CzechChooseFlags` bits.
    pub choose: u8,
    pub name: &'static str,
}

/// Czech genders (`CzechGender`).
mod gender {
    pub const SNEUT: u8 = 2;
    pub const PNEUT: u8 = 5;
    pub const FREE: u8 = 6;
    pub const NFREE: u8 = 7;
}

/// `CzechChooseFlag` bits.
const CZC_POSTFIX: u8 = 2;
const CZC_NO_POSTFIX: u8 = 4;

/// Number of town name generators (languages).
pub const NUM_GENERATORS: usize = 21;

/// `SeedChance`: number in 0..max from 16 bits of the seed.
fn seed_chance(shift_by: u32, max: usize, seed: u32) -> u32 {
    ((seed >> shift_by) & 0xFFFF).wrapping_mul(max.min(u16::MAX as usize) as u32) >> 16
}

/// `SeedModChance`: number in 0..max, better distributed than `seed_chance`.
fn seed_mod_chance(shift_by: u32, max: usize, seed: u32) -> u32 {
    ((seed >> shift_by) as usize % max) as u32
}

/// `SeedChanceBias`: number in -bias..max.
fn seed_chance_bias(shift_by: u32, max: usize, seed: u32, bias: i32) -> i32 {
    (seed_chance(shift_by, max + bias as usize, seed) as i32).wrapping_sub(bias)
}

/// Pick an entry of a table with `seed_chance`.
fn pick(table: &'static [&'static str], shift_by: u32, seed: u32) -> &'static str {
    table[seed_chance(shift_by, table.len(), seed) as usize]
}

/// Pick an entry of a table with `seed_mod_chance`.
fn pick_mod(table: &'static [&'static str], shift_by: u32, seed: u32) -> &'static str {
    table[seed_mod_chance(shift_by, table.len(), seed) as usize]
}

/// `ReplaceWords`: replace `org` by `rep` when the name starting at `start` begins with it.
fn replace_words(org: &str, rep: &str, s: &mut Vec<u8>, start: usize) {
    if s.len() >= start + org.len() && &s[start..start + org.len()] == org.as_bytes() {
        s.splice(start..start + org.len(), rep.bytes());
    }
}

/// `ReplaceEnglishWords`: replace curses and ugly letter combinations.
fn replace_english_words(s: &mut Vec<u8>, start: usize, original: bool) {
    if original {
        replace_words("Ce", "Ke", s, start);
        replace_words("Ci", "Ki", s, start);
    }
    replace_words("Cunt", "East", s, start);
    replace_words("Slag", "Pits", s, start);
    replace_words("Slut", "Edin", s, start);
    if !original {
        replace_words("Fart", "Boot", s, start); // never happens with 'English (Original)'
    }
    replace_words("Drar", "Quar", s, start);
    replace_words("Dreh", "Bash", s, start);
    replace_words("Frar", "Shor", s, start);
    replace_words("Grar", "Aber", s, start);
    replace_words("Brar", "Over", s, start);
    replace_words("Wrar", if original { "Inve" } else { "Stan" }, s, start);
}

fn push(s: &mut Vec<u8>, part: &str) {
    s.extend_from_slice(part.as_bytes());
}

fn english_original(s: &mut Vec<u8>, seed: u32) {
    let start = s.len();
    let i = seed_chance_bias(0, NAME_ORIGINAL_ENGLISH_1.len(), seed, 50);
    if i >= 0 {
        push(s, NAME_ORIGINAL_ENGLISH_1[i as usize]);
    }
    push(s, pick(NAME_ORIGINAL_ENGLISH_2, 4, seed));
    push(s, pick(NAME_ORIGINAL_ENGLISH_3, 7, seed));
    push(s, pick(NAME_ORIGINAL_ENGLISH_4, 10, seed));
    push(s, pick(NAME_ORIGINAL_ENGLISH_5, 13, seed));
    let i = seed_chance_bias(15, NAME_ORIGINAL_ENGLISH_6.len(), seed, 60);
    if i >= 0 {
        push(s, NAME_ORIGINAL_ENGLISH_6[i as usize]);
    }
    replace_english_words(s, start, true);
}

fn english_additional(s: &mut Vec<u8>, seed: u32) {
    let start = s.len();
    let i = seed_chance_bias(0, NAME_ADDITIONAL_ENGLISH_PREFIX.len(), seed, 50);
    if i >= 0 {
        push(s, NAME_ADDITIONAL_ENGLISH_PREFIX[i as usize]);
    }
    if seed_chance(3, 20, seed) >= 14 {
        push(s, pick(NAME_ADDITIONAL_ENGLISH_1A, 6, seed));
    } else {
        push(s, pick(NAME_ADDITIONAL_ENGLISH_1B1, 6, seed));
        push(s, pick(NAME_ADDITIONAL_ENGLISH_1B2, 9, seed));
        if seed_chance(11, 20, seed) >= 4 {
            push(s, pick(NAME_ADDITIONAL_ENGLISH_1B3A, 12, seed));
        } else {
            push(s, pick(NAME_ADDITIONAL_ENGLISH_1B3B, 12, seed));
        }
    }
    push(s, pick(NAME_ADDITIONAL_ENGLISH_2, 14, seed));
    let i = seed_chance_bias(15, NAME_ADDITIONAL_ENGLISH_3.len(), seed, 60);
    if i >= 0 {
        push(s, NAME_ADDITIONAL_ENGLISH_3[i as usize]);
    }
    replace_english_words(s, start, false);
}

fn austrian(s: &mut Vec<u8>, seed: u32) {
    // Bad, Maria, Gross, ...
    let i = seed_chance_bias(0, NAME_AUSTRIAN_A1.len(), seed, 15);
    if i >= 0 {
        push(s, NAME_AUSTRIAN_A1[i as usize]);
    }
    let mut j = 0;
    let i = seed_chance(4, 6, seed) as i32;
    if i >= 4 {
        // Kaisers-kirchen
        push(s, pick(NAME_AUSTRIAN_A2, 7, seed));
        push(s, pick(NAME_AUSTRIAN_A3, 13, seed));
    } else if i >= 2 {
        // St. Johann
        push(s, pick(NAME_AUSTRIAN_A5, 7, seed));
        push(s, pick(NAME_AUSTRIAN_A6, 9, seed));
        j = 1; // More likely to have a " an der " or " am "
    } else {
        // Zell
        push(s, pick(NAME_AUSTRIAN_A4, 7, seed));
    }
    let i = seed_chance(1, 6, seed) as i32;
    if i >= 4 - j {
        // an der Donau (rivers)
        push(s, pick(NAME_AUSTRIAN_F1, 4, seed));
        push(s, pick(NAME_AUSTRIAN_F2, 5, seed));
    } else if i >= 2 - j {
        // am Dachstein (mountains)
        push(s, pick(NAME_AUSTRIAN_B1, 4, seed));
        push(s, pick(NAME_AUSTRIAN_B2, 5, seed));
    }
}

fn german(s: &mut Vec<u8>, seed: u32) {
    let seed_derivative = seed_chance(7, 28, seed);
    if seed_derivative == 12 || seed_derivative == 19 {
        push(s, pick(NAME_GERMAN_PRE, 2, seed));
    }
    let i = seed_chance(3, NAME_GERMAN_REAL.len() + NAME_GERMAN_1.len(), seed) as usize;
    if i < NAME_GERMAN_REAL.len() {
        push(s, NAME_GERMAN_REAL[i]);
    } else {
        push(s, NAME_GERMAN_1[i - NAME_GERMAN_REAL.len()]);
        push(s, pick(NAME_GERMAN_2, 5, seed));
    }
    if seed_derivative == 24 {
        let i = seed_chance(9, NAME_GERMAN_4_AN_DER.len() + NAME_GERMAN_4_AM.len(), seed) as usize;
        if i < NAME_GERMAN_4_AN_DER.len() {
            push(s, NAME_GERMAN_3_AN_DER[0]);
            push(s, NAME_GERMAN_4_AN_DER[i]);
        } else {
            push(s, NAME_GERMAN_3_AM[0]);
            push(s, NAME_GERMAN_4_AM[i - NAME_GERMAN_4_AN_DER.len()]);
        }
    }
}

fn swedish(s: &mut Vec<u8>, seed: u32) {
    let i = seed_chance_bias(0, NAME_SWEDISH_1.len(), seed, 50);
    if i >= 0 {
        push(s, NAME_SWEDISH_1[i as usize]);
    }
    if seed_chance(4, 5, seed) >= 3 {
        push(s, pick(NAME_SWEDISH_2, 7, seed));
    } else {
        push(s, pick(NAME_SWEDISH_2A, 7, seed));
        push(s, pick(NAME_SWEDISH_2B, 10, seed));
        push(s, pick(NAME_SWEDISH_2C, 13, seed));
    }
    push(s, pick(NAME_SWEDISH_3, 16, seed));
}

fn dutch(s: &mut Vec<u8>, seed: u32) {
    let i = seed_chance_bias(0, NAME_DUTCH_1.len(), seed, 50);
    if i >= 0 {
        push(s, NAME_DUTCH_1[i as usize]);
    }
    if seed_chance(6, 9, seed) > 4 {
        push(s, pick(NAME_DUTCH_2, 9, seed));
    } else {
        push(s, pick(NAME_DUTCH_3, 9, seed));
        push(s, pick(NAME_DUTCH_4, 12, seed));
    }
    push(s, pick(NAME_DUTCH_5, 15, seed));
}

fn finnish(s: &mut Vec<u8>, seed: u32) {
    let start = s.len();
    // One or two parts?
    if seed_chance(0, 15, seed) >= 10 {
        push(s, pick(NAME_FINNISH_REAL, 2, seed));
        return;
    }
    if seed_chance(0, 15, seed) >= 5 {
        // _name_finnish_1 + "la"/"lä".
        push(s, pick(NAME_FINNISH_1, 0, seed));
        if s.last() == Some(&b'i') {
            *s.last_mut().unwrap() = b'e';
        }
        if s[start..].iter().any(|c| b"aouAOU".contains(c)) {
            push(s, "la");
        } else {
            push(s, "l\u{e4}");
        }
        return;
    }
    // _name_finnish_{1,2} + _name_finnish_3.
    let sel = seed_chance(2, NAME_FINNISH_1.len() + NAME_FINNISH_2.len(), seed) as usize;
    if sel >= NAME_FINNISH_1.len() {
        push(s, NAME_FINNISH_2[sel - NAME_FINNISH_1.len()]);
    } else {
        push(s, NAME_FINNISH_1[sel]);
    }
    push(s, pick(NAME_FINNISH_3, 10, seed));
}

fn polish(s: &mut Vec<u8>, seed: u32) {
    let (o, m, f, n) = (NAME_POLISH_2_O.len(), NAME_POLISH_2_M.len(), NAME_POLISH_2_F.len(), NAME_POLISH_2_N.len());
    let i = seed_chance(0, o + m + f + n, seed) as usize;
    let j = seed_chance(2, 20, seed);

    if i < o {
        push(s, pick(NAME_POLISH_2_O, 3, seed));
        return;
    }
    let (first, middle, last) = if i < m + o {
        (NAME_POLISH_1_M, NAME_POLISH_2_M, NAME_POLISH_3_M)
    } else if i < f + m + o {
        (NAME_POLISH_1_F, NAME_POLISH_2_F, NAME_POLISH_3_F)
    } else {
        (NAME_POLISH_1_N, NAME_POLISH_2_N, NAME_POLISH_3_N)
    };
    if j < 4 {
        push(s, pick(first, 5, seed));
    }
    push(s, pick(middle, 7, seed));
    if (4..16).contains(&j) {
        push(s, pick(last, 10, seed));
    }
}

fn czech(s: &mut Vec<u8>, seed: u32) {
    // 1:3 chance to use a real name.
    if seed_mod_chance(0, 4, seed) == 0 {
        push(s, pick_mod(NAME_CZECH_REAL, 4, seed));
        return;
    }

    // 0..11 prefix, 12..13 prefix+suffix, 14..17 suffix, 18..31 nothing.
    let prob_tails = seed_mod_chance(2, 32, seed) as i32;
    let mut do_prefix = prob_tails < 12;
    let do_suffix = prob_tails > 11 && prob_tails < 17;

    let mut prefix = 0usize;
    let mut ending = 0usize;
    let mut suffix = 0usize;
    let mut postfix = 0usize;

    if do_prefix {
        prefix = seed_mod_chance(5, NAME_CZECH_ADJ.len() * 12, seed) as usize / 12;
    }
    if do_suffix {
        suffix = seed_mod_chance(7, NAME_CZECH_SUFFIX.len(), seed) as usize;
    }
    // 3:1 chance to use a dynamic substantive.
    let mut stem = seed_mod_chance(9, NAME_CZECH_SUBST_FULL.len() + 3 * NAME_CZECH_SUBST_STEM.len(), seed) as usize;
    let dynamic_subst;
    let mut gender;
    let mut choose;
    if stem < NAME_CZECH_SUBST_FULL.len() {
        dynamic_subst = false;
        gender = NAME_CZECH_SUBST_FULL[stem].gender;
        choose = NAME_CZECH_SUBST_FULL[stem].choose;
    } else {
        dynamic_subst = true;
        stem -= NAME_CZECH_SUBST_FULL.len();
        stem %= NAME_CZECH_SUBST_STEM.len();
        gender = NAME_CZECH_SUBST_STEM[stem].gender;
        choose = NAME_CZECH_SUBST_STEM[stem].choose;
        let allow = NAME_CZECH_SUBST_STEM[stem].allow;

        // 1:1 chance that a postfix will be inserted.
        postfix = seed_mod_chance(14, NAME_CZECH_SUBST_POSTFIX.len() * 2, seed) as usize;
        if choose & CZC_POSTFIX != 0 {
            postfix %= NAME_CZECH_SUBST_POSTFIX.len();
        }
        if choose & CZC_NO_POSTFIX != 0 {
            postfix += NAME_CZECH_SUBST_POSTFIX.len();
        }
        choose |= if postfix < NAME_CZECH_SUBST_POSTFIX.len() { CZC_POSTFIX } else { CZC_NO_POSTFIX };

        // Find the segment of endings with a matching gender.
        let endings = NAME_CZECH_SUBST_ENDING;
        let (mut ending_start, mut ending_stop) = (-1i32, -1i32);
        let mut e = 0;
        while e < endings.len() {
            let g = endings[e].gender;
            if gender == gender::FREE || (gender == gender::NFREE && g != gender::SNEUT && g != gender::PNEUT) || gender == g {
                if ending_start < 0 {
                    ending_start = e as i32;
                }
            } else if ending_start >= 0 {
                ending_stop = e as i32 - 1;
                break;
            }
            e += 1;
        }
        if ending_stop < 0 {
            // All the endings matched.
            ending_stop = e as i32 - 1;
        }

        // Sequential map of the matching endings.
        let map: Vec<usize> =
            (ending_start..=ending_stop).map(|e| e as usize).filter(|&e| endings[e].choose & choose == choose && endings[e].allow & allow != 0).collect();
        assert!(!map.is_empty());

        ending = map[seed_mod_chance(16, map.len(), seed) as usize];
        // Override CZG_*FREE with the real gender of the ending.
        gender = endings[ending].gender;
        assert!(gender != gender::FREE && gender != gender::NFREE);
    }

    if do_prefix && NAME_CZECH_ADJ[prefix].choose & choose != choose {
        // Throw away a non-matching prefix.
        do_prefix = false;
    }

    if do_prefix {
        let adj = &NAME_CZECH_ADJ[prefix];
        push(s, adj.name);
        push(s, NAME_CZECH_PATMOD[gender as usize][adj.pattern as usize]);
        s.push(b' ');
    }

    if dynamic_subst {
        push(s, NAME_CZECH_SUBST_STEM[stem].name);
        if postfix < NAME_CZECH_SUBST_POSTFIX.len() {
            let poststr = NAME_CZECH_SUBST_POSTFIX[postfix].as_bytes();
            let endstr = NAME_CZECH_SUBST_ENDING[ending].name.as_bytes();
            // Kill the "avava" and "Jananna"-like cases.
            if poststr[1] != b'v' || poststr[1] != endstr[1] {
                s.extend_from_slice(poststr);
            }
        }
        push(s, NAME_CZECH_SUBST_ENDING[ending].name);
    } else {
        push(s, NAME_CZECH_SUBST_FULL[stem].name);
    }

    if do_suffix {
        s.push(b' ');
        push(s, NAME_CZECH_SUFFIX[suffix]);
    }
}

fn norwegian(s: &mut Vec<u8>, seed: u32) {
    // 3/16 chance of a real name.
    if seed_chance(0, 15, seed) < 3 {
        push(s, pick(NAME_NORWEGIAN_REAL, 4, seed));
        return;
    }
    push(s, pick(NAME_NORWEGIAN_1, 4, seed));
    push(s, pick(NAME_NORWEGIAN_2, 11, seed));
}

fn hungarian(s: &mut Vec<u8>, seed: u32) {
    if seed_chance(12, 15, seed) < 3 {
        push(s, pick(NAME_HUNGARIAN_REAL, 0, seed));
        return;
    }
    let i = seed_chance(3, NAME_HUNGARIAN_1.len() * 3, seed) as usize;
    if i < NAME_HUNGARIAN_1.len() {
        push(s, NAME_HUNGARIAN_1[i]);
    }
    push(s, pick(NAME_HUNGARIAN_2, 3, seed));
    push(s, pick(NAME_HUNGARIAN_3, 6, seed));
    let i = seed_chance(10, NAME_HUNGARIAN_4.len() * 3, seed) as usize;
    if i < NAME_HUNGARIAN_4.len() {
        push(s, NAME_HUNGARIAN_4[i]);
    }
}

fn danish(s: &mut Vec<u8>, seed: u32) {
    let i = seed_chance_bias(0, NAME_DANISH_1.len(), seed, 50);
    if i >= 0 {
        push(s, NAME_DANISH_1[i as usize]);
    }
    push(s, pick(NAME_DANISH_2, 7, seed));
    push(s, pick(NAME_DANISH_3, 16, seed));
}

fn turkish(s: &mut Vec<u8>, seed: u32) {
    match seed_mod_chance(0, 5, seed) {
        0 => {
            push(s, pick_mod(NAME_TURKISH_PREFIX, 2, seed));
            push(s, pick_mod(NAME_TURKISH_MIDDLE, 4, seed));
            if seed_mod_chance(0, 7, seed) == 0 {
                push(s, pick_mod(NAME_TURKISH_SUFFIX, 10, seed));
            }
        }
        1 | 2 => {
            push(s, pick_mod(NAME_TURKISH_PREFIX, 2, seed));
            push(s, pick_mod(NAME_TURKISH_SUFFIX, 4, seed));
        }
        _ => push(s, pick_mod(NAME_TURKISH_REAL, 4, seed)),
    }
}

fn italian(s: &mut Vec<u8>, seed: u32) {
    if seed_mod_chance(0, 6, seed) == 0 {
        push(s, pick_mod(NAME_ITALIAN_REAL, 4, seed));
        return;
    }
    const MASCUL_FEMIN_ITALIAN: [&str; 2] = ["o", "a"];
    if seed_mod_chance(0, 8, seed) == 0 {
        push(s, pick_mod(NAME_ITALIAN_PREF, 11, seed));
    }
    let i = seed_chance(0, 2, seed) as usize;
    push(s, pick_mod(if i == 0 { NAME_ITALIAN_1M } else { NAME_ITALIAN_1F }, 4, seed));
    if seed_mod_chance(3, 3, seed) == 0 {
        push(s, pick_mod(NAME_ITALIAN_2, 11, seed));
        push(s, MASCUL_FEMIN_ITALIAN[i]);
    } else {
        push(s, pick_mod(NAME_ITALIAN_2I, 16, seed));
    }
    if seed_mod_chance(15, 4, seed) == 0 {
        if seed_mod_chance(5, 2, seed) == 0 {
            push(s, pick_mod(NAME_ITALIAN_3, 4, seed));
        } else {
            push(s, pick_mod(NAME_ITALIAN_RIVER1, 4, seed));
            push(s, pick_mod(NAME_ITALIAN_RIVER2, 16, seed));
        }
    }
}

fn catalan(s: &mut Vec<u8>, seed: u32) {
    if seed_mod_chance(0, 3, seed) == 0 {
        push(s, pick_mod(NAME_CATALAN_REAL, 4, seed));
        return;
    }
    if seed_mod_chance(0, 2, seed) == 0 {
        push(s, pick_mod(NAME_CATALAN_PREF, 11, seed));
    }
    if seed_chance(0, 2, seed) == 0 {
        push(s, pick_mod(NAME_CATALAN_1M, 4, seed));
        push(s, pick_mod(NAME_CATALAN_2M, 11, seed));
    } else {
        push(s, pick_mod(NAME_CATALAN_1F, 4, seed));
        push(s, pick_mod(NAME_CATALAN_2F, 11, seed));
    }
    if seed_mod_chance(15, 5, seed) == 0 {
        if seed_mod_chance(5, 2, seed) == 0 {
            push(s, pick_mod(NAME_CATALAN_3, 4, seed));
        } else {
            push(s, pick_mod(NAME_CATALAN_RIVER1, 4, seed));
        }
    }
}

/// Append the town name for `seed` in language `lang` (`GenerateTownNameString`).
pub fn generate(s: &mut Vec<u8>, lang: usize, seed: u32) {
    match lang {
        0 => english_original(s, seed),
        1 => push(s, pick(NAME_FRENCH_REAL, 0, seed)),
        2 => german(s, seed),
        3 => english_additional(s, seed),
        4 => push(s, pick(NAME_SPANISH_REAL, 0, seed)),
        5 => {
            push(s, pick(NAME_SILLY_1, 0, seed));
            push(s, pick(NAME_SILLY_2, 16, seed));
        }
        6 => swedish(s, seed),
        7 => dutch(s, seed),
        8 => finnish(s, seed),
        9 => polish(s, seed),
        10 => push(s, pick(NAME_SLOVAK_REAL, 0, seed)),
        11 => norwegian(s, seed),
        12 => hungarian(s, seed),
        13 => austrian(s, seed),
        14 => push(s, pick(NAME_ROMANIAN_REAL, 0, seed)),
        15 => czech(s, seed),
        16 => push(s, pick(NAME_SWISS_REAL, 0, seed)),
        17 => danish(s, seed),
        18 => turkish(s, seed),
        19 => italian(s, seed),
        20 => catalan(s, seed),
        _ => panic!("invalid town name language {lang}"),
    }
}

pub mod ffi {
    /// Generate a town name into `out` (capacity `cap`); returns its length. When the length is larger
    /// than `cap`, nothing is written and the caller retries with a larger buffer.
    ///
    /// # Safety
    /// `out` must be valid for `cap` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_generate_town_name(lang: usize, seed: u32, out: *mut u8, cap: usize) -> usize {
        let mut s = Vec::with_capacity(64);
        super::generate(&mut s, lang, seed);
        if s.len() <= cap {
            unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), out, s.len()) };
        }
        s.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_generators_produce_valid_utf8() {
        for lang in 0..NUM_GENERATORS {
            let mut seed = 0x1234_5678u32;
            for _ in 0..20_000 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let mut s = Vec::new();
                generate(&mut s, lang, seed);
                assert!(!s.is_empty());
                assert!(std::str::from_utf8(&s).is_ok(), "lang {lang} seed {seed:#x}: {s:?}");
            }
        }
    }

    #[test]
    fn known_names() {
        let name = |lang, seed| {
            let mut s = Vec::new();
            generate(&mut s, lang, seed);
            String::from_utf8(s).unwrap()
        };
        // Single-table generators are easy to check by hand.
        assert_eq!(name(1, 0), NAME_FRENCH_REAL[0]);
        assert_eq!(name(4, 0xFFFF_FFFF), NAME_SPANISH_REAL[seed_chance(0, NAME_SPANISH_REAL.len(), 0xFFFF_FFFF) as usize]);
        // English: "Ce" at the start of the name is replaced by "Ke".
        let mut s = b"x".to_vec();
        let start = s.len();
        s.extend_from_slice(b"Cearton");
        replace_english_words(&mut s, start, true);
        assert_eq!(s, b"xKearton");
    }
}
