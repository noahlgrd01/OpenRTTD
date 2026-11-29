/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/tgp.cpp`: the "TerraGenesis Perlin" terrain generator.
//!
//! The generated heights must be bit-identical to the C++ generator, so the integer promotions and
//! truncations of the original are reproduced: heights are 16 bit fixed point (`Height`, stored as `i16`
//! and truncated on every store), intermediate computations are done in 32 bits (C++ `int`), and the
//! floating point code keeps the original mix of `float` and `double` and operation order.
//!
//! The C++ side still applies the result to the map (`GenerateTerrainPerlin` in tgp.cpp).

use crate::core::random::{Randomizer, scale_to_limit};
use std::f64::consts::FRAC_PI_2;

/// Fixed point height (`Height`).
type Height = i16;
const HEIGHT_DECIMAL_BITS: i32 = 4;
/// Fixed point amplitude (`Amplitude`).
type Amplitude = i32;
const AMPLITUDE_DECIMAL_BITS: i32 = 10;

const MAX_TGP_FREQUENCIES: i32 = 10;
const WATER_PERCENT_FACTOR: i64 = 1024;
/// Desired water percentage (100% == 1024), indexed by `quantity_sea_lakes`.
const WATER_PERCENT: [i64; 4] = [70, 170, 270, 420];
const CUSTOM_SEA_LEVEL_NUMBER_DIFFICULTY: u32 = 4;
const MIN_MAP_SIZE_BITS: u32 = crate::map::MIN_MAP_SIZE_BITS;

/// `GenworldMaxHeight::Custom`.
const TERRAIN_TYPE_CUSTOM: u32 = 5;

/// Border flags (`BorderFlag` bits).
const BORDER_NE: u32 = 1 << 0;
const BORDER_SE: u32 = 1 << 1;
const BORDER_SW: u32 = 1 << 2;
const BORDER_NW: u32 = 1 << 3;
const BORDER_RANDOM: u32 = 1 << 4;

/// Settings used by the generator; layout identical to `RttdTgpParams` in tgp.cpp.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct TgpParams {
    pub generation_seed: u32,
    pub log_x: u32,
    pub log_y: u32,
    /// `GenworldMaxHeight`.
    pub terrain_type: u32,
    pub custom_terrain_type: u32,
    pub map_height_limit: u32,
    pub tgen_smoothness: u32,
    pub quantity_sea_lakes: u32,
    pub custom_sea_level: u32,
    /// Water borders: the setting when freeform edges are enabled, otherwise all borders.
    pub water_borders: u32,
    pub variety: u32,
    /// `GenworldAverageHeight`.
    pub average_height: u32,
    /// `LandscapeType`.
    pub landscape: u32,
}

/// Convert tile height to fixed point (`I2H`).
fn i2h(i: i32) -> Height {
    (i << HEIGHT_DECIMAL_BITS) as Height
}

/// Convert fixed point to tile height (`H2I`).
fn h2i(i: Height) -> i32 {
    (i as i32) >> HEIGHT_DECIMAL_BITS
}

/// Convert an amplitude to fixed point height (`A2H`).
fn a2h(i: Amplitude) -> Height {
    (i >> (AMPLITUDE_DECIMAL_BITS - HEIGHT_DECIMAL_BITS)) as Height
}

/// Maximum height of the generated map (`TGPGetMaxHeight`).
pub fn max_height(p: &TgpParams) -> Height {
    if p.terrain_type == TERRAIN_TYPE_CUSTOM {
        // TGP never reaches this height, hence the + 1, reduced by 1 to stay in range.
        return (i2h(p.custom_terrain_type as i32 + 1) as i32 - 1) as Height;
    }
    // Desired maximum height, indexed by terrain type and min(log_x, log_y) - MIN_MAP_SIZE_BITS.
    const MAX_HEIGHT: [[i32; 7]; 5] = [
        [3, 3, 3, 3, 4, 5, 7],        // Very flat
        [5, 7, 8, 9, 14, 19, 31],     // Flat
        [8, 9, 10, 15, 23, 37, 61],   // Hilly
        [10, 11, 17, 19, 49, 63, 73], // Mountainous
        [12, 19, 25, 31, 67, 75, 87], // Alpinist
    ];
    let bucket = (p.log_x.min(p.log_y) - MIN_MAP_SIZE_BITS) as usize;
    let mut h = MAX_HEIGHT[p.terrain_type as usize][bucket];
    if p.map_height_limit != 0 {
        h = (h as u32).min(p.map_height_limit) as i32;
    }
    i2h(h)
}

/// Estimated highest tile height (`GetEstimationTGPMapHeight`).
pub fn estimated_map_height(p: &TgpParams) -> u32 {
    h2i(max_height(p)) as u32
}

/// Amplitude for a noise frequency (`GetAmplitude`).
fn amplitude(p: &TgpParams, frequency: i32) -> Amplitude {
    // Base noise amplitudes (multiplied by 1024), indexed by smoothness and log2(frequency).
    const AMPLITUDES: [[Amplitude; 7]; 4] = [
        [16000, 5600, 1968, 688, 240, 16, 16],        // Very smooth
        [24000, 12800, 6400, 2700, 1024, 128, 16],    // Smooth
        [32000, 19200, 12800, 8000, 3200, 256, 64],   // Rough
        [48000, 24000, 19200, 16000, 8000, 512, 320], // Very rough
    ];
    const EXTRAPOLATION_FACTORS: [f64; 4] = [3.3, 2.8, 2.3, 1.8];

    let smoothness = p.tgen_smoothness as usize;
    let mut index = frequency - MAX_TGP_FREQUENCIES + 7;
    let mut amplitude = AMPLITUDES[smoothness][index.max(0) as usize];
    if index >= 0 {
        return amplitude;
    }

    // Extrapolate the amplitude.
    let factor = EXTRAPOLATION_FACTORS[smoothness];
    let mut height_range = i2h(16) as i32;
    loop {
        amplitude = (factor * amplitude as f64) as Amplitude;
        height_range <<= 1;
        index += 1;
        if index >= 0 {
            break;
        }
    }
    ((max_height(p) as i32 - height_range) / height_range).clamp(0, 1) * amplitude
}

/// The height map: (size_x + 1) * (size_y + 1) heights (`HeightMap`).
struct HeightMap {
    h: Vec<Height>,
    dim_x: i32,
    size_x: i32,
    size_y: i32,
}

impl HeightMap {
    fn new(size_x: i32, size_y: i32) -> Self {
        Self { h: vec![0; ((size_x + 1) * (size_y + 1)) as usize], dim_x: size_x + 1, size_x, size_y }
    }

    #[inline]
    fn idx(&self, x: i32, y: i32) -> usize {
        (x + y * self.dim_x) as usize
    }

    #[inline]
    fn get(&self, x: i32, y: i32) -> Height {
        self.h[self.idx(x, y)]
    }

    #[inline]
    fn set(&mut self, x: i32, y: i32, v: Height) {
        let i = self.idx(x, y);
        self.h[i] = v;
    }

    fn is_valid_xy(&self, x: i32, y: i32) -> bool {
        x >= 0 && x < self.size_x && y >= 0 && y < self.size_y
    }
}

/// Generator state: settings, height map and the game random generator.
struct Tgp<'a> {
    p: &'a TgpParams,
    hm: HeightMap,
    random: &'a mut Randomizer,
}

/// The progress callback asked to abort the generation.
pub struct Aborted;

impl Tgp<'_> {
    fn random_range(&mut self, limit: u32) -> u32 {
        scale_to_limit(self.random.next(), limit)
    }

    /// Random height in -r_max..+r_max (`RandomHeight`).
    fn random_height(&mut self, r_max: Amplitude) -> Height {
        let r = self.random_range((2 * r_max + 1) as u32).wrapping_sub(r_max as u32);
        a2h(r as i32)
    }

    /// Base Perlin noise (`HeightMapGenerate`).
    fn generate(&mut self) {
        let start = (MAX_TGP_FREQUENCIES - self.p.log_x.min(self.p.log_y) as i32).max(0);
        let mut first = true;
        let (sx, sy) = (self.hm.size_x, self.hm.size_y);

        for frequency in start..MAX_TGP_FREQUENCIES {
            let amp = amplitude(self.p, frequency);
            // A zero amplitude means the map is not high enough for this frequency.
            if amp == 0 {
                continue;
            }
            let step = 1 << (MAX_TGP_FREQUENCIES - frequency - 1);

            if first {
                // Establish base heights.
                let mut y = 0;
                while y <= sy {
                    let mut x = 0;
                    while x <= sx {
                        let h = if amp > 0 { self.random_height(amp) } else { 0 };
                        self.hm.set(x, y, h);
                        x += step;
                    }
                    y += step;
                }
                first = false;
                continue;
            }

            // Interpolate height values at odd x, even y tiles.
            let mut y = 0;
            while y <= sy {
                let mut x = 0;
                while x <= sx - 2 * step {
                    let h00 = self.hm.get(x, y) as i32;
                    let h02 = self.hm.get(x + 2 * step, y) as i32;
                    self.hm.set(x + step, y, ((h00 + h02) / 2) as Height);
                    x += 2 * step;
                }
                y += 2 * step;
            }

            // Interpolate height values at odd y tiles.
            let mut y = 0;
            while y <= sy - 2 * step {
                let mut x = 0;
                while x <= sx {
                    let h00 = self.hm.get(x, y) as i32;
                    let h20 = self.hm.get(x, y + 2 * step) as i32;
                    self.hm.set(x, y + step, ((h00 + h20) / 2) as Height);
                    x += step;
                }
                y += 2 * step;
            }

            // Add noise for the next higher frequency.
            let mut y = 0;
            while y <= sy {
                let mut x = 0;
                while x <= sx {
                    let r = self.random_height(amp);
                    let v = self.hm.get(x, y) as i32 + r as i32;
                    self.hm.set(x, y, v as Height);
                    x += step;
                }
                y += step;
            }
        }
    }

    /// Height histogram redistribution by sine wave (`HeightMapSineTransform`).
    fn sine_transform(&mut self, h_min: Height, h_max: Height) {
        for i in 0..self.hm.h.len() {
            let h = self.hm.h[i];
            if h < h_min {
                continue;
            }
            // Transform height into 0..1 space.
            let mut fheight = (h as i32 - h_min as i32) as f64 / (h_max as i32 - h_min as i32) as f64;
            fheight = match self.p.average_height {
                // Auto: depends on the landscape.
                0 => match self.p.landscape {
                    0 | 3 => sine_transform_normal(fheight),
                    2 => sine_transform_lowlands(fheight),
                    1 => sine_transform_plateaus(fheight),
                    _ => unreachable!("invalid landscape"),
                },
                1 => sine_transform_lowlands(fheight),
                2 => sine_transform_normal(fheight),
                3 => sine_transform_plateaus(fheight),
                _ => unreachable!("invalid average height"),
            };
            // Transform it back into h_min..h_max space.
            let mut nh = (fheight * (h_max as i32 - h_min as i32) as f64 + h_min as f64) as Height;
            if nh < 0 {
                nh = i2h(0);
            }
            if nh >= h_max {
                nh = (h_max as i32 - 1) as Height;
            }
            self.hm.h[i] = nh;
        }
    }

    /// Different curve maps on different parts of the map (`HeightMapCurves`).
    fn curves(&mut self, level: u32) {
        let mh = (max_height(self.p) as i32 - i2h(1) as i32) as Height; // height levels above sea level only
        let f = |fraction: f64| (fraction * mh as f64) as Height;
        // Control points (x, y): scale height x to height y, interpolated in between.
        let curve_maps: [Vec<(Height, Height)>; 4] = [
            vec![(f(0.0), f(0.0)), (f(0.8), f(0.13)), (f(1.0), f(0.4))],
            vec![(f(0.0), f(0.0)), (f(0.53), f(0.13)), (f(0.8), f(0.27)), (f(1.0), f(0.6))],
            vec![(f(0.0), f(0.0)), (f(0.53), f(0.27)), (f(0.8), f(0.57)), (f(1.0), f(0.8))],
            vec![(f(0.0), f(0.0)), (f(0.4), f(0.3)), (f(0.7), f(0.8)), (f(0.92), f(0.99)), (f(1.0), f(0.99))],
        ];
        let mut ht: [Height; 4] = [0; 4];

        // Grid choosing the curve maps by location; attempt a somewhat square grid.
        let (size_x, size_y) = (self.hm.size_x, self.hm.size_y);
        let factor: f32 = (size_x as f32 / size_y as f32).sqrt();
        let sx = ((((1i32 << level) as f32 * factor) as f64 + 0.5) as i32).clamp(1, 128) as u32;
        let sy = ((((1i32 << level) as f32 / factor) as f64 + 0.5) as i32).clamp(1, 128) as u32;
        let mut c = vec![0u8; (sx * sy) as usize];
        for v in c.iter_mut() {
            *v = self.random_range(curve_maps.len() as u32) as u8;
        }

        // Smoothed bi-linear ratio along one axis.
        let ratio = |f: f32, i: u32| -> f32 {
            let mut r: f32 = 2.0f32 * (f - i as f32) - 1.0f32;
            r = ((r as f64) * FRAC_PI_2).sin() as f32;
            r = ((r as f64) * FRAC_PI_2).sin() as f32;
            0.5f32 * (r + 1.0f32)
        };

        for x in 0..size_x {
            // X grid positions and bi-linear ratio.
            let fx: f32 = (sx.wrapping_mul(x as u32)) as f32 / size_x as f32 + 1.0f32;
            let mut x1 = fx as u32;
            let mut x2 = x1;
            let xr = ratio(fx, x1);
            let xri = 1.0f32 - xr;
            if x1 > 0 {
                x1 -= 1;
                if x2 >= sx {
                    x2 -= 1;
                }
            }

            for y in 0..size_y {
                let fy: f32 = (sy.wrapping_mul(y as u32)) as f32 / size_y as f32 + 1.0f32;
                let mut y1 = fy as u32;
                let mut y2 = y1;
                let yr = ratio(fy, y1);
                let yri = 1.0f32 - yr;
                if y1 > 0 {
                    y1 -= 1;
                    if y2 >= sy {
                        y2 -= 1;
                    }
                }

                let corner_a = c[(x1 + sx * y1) as usize] as usize;
                let corner_b = c[(x1 + sx * y2) as usize] as usize;
                let corner_c = c[(x2 + sx * y1) as usize] as usize;
                let corner_d = c[(x2 + sx * y2) as usize] as usize;
                // Curve maps used on this tile.
                let corner_bits = (1u32 << corner_a) | (1 << corner_b) | (1 << corner_c) | (1 << corner_d);

                let mut h = self.hm.get(x, y);
                // Do not touch sea level.
                if h < i2h(1) {
                    continue;
                }
                // Only scale above sea level.
                h = (h as i32 - i2h(1) as i32) as Height;

                for (t, cm) in curve_maps.iter().enumerate() {
                    if corner_bits & (1 << t) == 0 {
                        continue;
                    }
                    for w in cm.windows(2) {
                        let ((p1x, p1y), (p2x, p2y)) = (w[0], w[1]);
                        if h >= p1x && h < p2x {
                            ht[t] = (p1y as i32 + (h as i32 - p1x as i32) * (p2y as i32 - p1y as i32) / (p2x as i32 - p1x as i32)) as Height;
                            break;
                        }
                    }
                }

                // Interpolation of the curve map results.
                let v: f32 = (ht[corner_a] as f32 * yri + ht[corner_b] as f32 * yr) * xri + (ht[corner_c] as f32 * yri + ht[corner_d] as f32 * yr) * xr;
                h = v as Height;
                // Re-add sea level.
                h = (h as i32 + i2h(1) as i32) as Height;
                self.hm.set(x, y, h);
            }
        }
    }

    /// Adjust heights to get the required amount of water tiles (`HeightMapAdjustWaterLevel`).
    fn adjust_water_level(&mut self, water_percent: i64, h_max_new: Height) {
        let h_min = *self.hm.h.iter().min().unwrap();
        let h_max = *self.hm.h.iter().max().unwrap();

        let mut hist = vec![0i32; (h_max as i32 - h_min as i32 + 1) as usize];
        for &h in &self.hm.h {
            hist[(h as i32 - h_min as i32) as usize] += 1;
        }

        let desired_water_tiles = water_percent * self.hm.size_x as i64 * self.hm.size_y as i64 / WATER_PERCENT_FACTOR;

        // Raise the water level until we have the required number of water tiles.
        let mut h_water_level = h_min;
        let mut water_tiles: i64 = 0;
        while h_water_level < h_max {
            water_tiles += hist[(h_water_level as i32 - h_min as i32) as usize] as i64;
            if water_tiles >= desired_water_tiles {
                break;
            }
            h_water_level += 1;
        }

        // Transform h_water_level..h_max into 0..h_max_new (lower values clamp to 0).
        for h in self.hm.h.iter_mut() {
            let scaled = (h_max_new as i32 * (*h as i32 - h_water_level as i32) / (h_max as i32 - h_water_level as i32)) as Height;
            let mut nh = (scaled as i32 + i2h(1) as i32) as Height;
            if nh < 0 {
                nh = i2h(0);
            }
            if nh >= h_max_new {
                nh = (h_max_new as i32 - 1) as Height;
            }
            *h = nh;
        }
    }

    /// Sculpt irregular coast lines in from the water borders (`HeightMapCoastLines`).
    fn coast_lines(&mut self, water_borders: u32) {
        let (size_x, size_y) = (self.hm.size_x, self.hm.size_y);
        let smallest_size = size_x.min(size_y);
        let map_ratio = size_x.max(size_y) / smallest_size;
        let jagged_distance = (12 + (smallest_size * smallest_size / 4096) + map_ratio.min(16)).min(64);
        let smooth_distance = (smallest_size / 32).min(32);
        let seed = self.p.generation_seed;

        // Distance of the coast from the edge at position x (1D noise); p1..p3 are small primes.
        let get_depth = |x: i32, p1: i32, p2: i32, p3: i32| -> f64 {
            let xf = x as f64;
            2.0 + smooth_distance as f64 * (1.0 + perlin_coast_noise_2d(xf, xf, 0.2, p1, seed))
                + jagged_distance as f64 * perlin_coast_noise_2d(xf, xf, 0.5, p2, seed).abs()
                + 8.0 * perlin_coast_noise_2d(xf, xf, 0.8, p3, seed).abs()
        };

        for y in 0..=size_y {
            if water_borders & BORDER_NE != 0 {
                let depth = get_depth(y, 67, 179, 53);
                let mut x = 0;
                while (x as f64) < depth {
                    self.hm.set(x, y, 0);
                    x += 1;
                }
            }
            if water_borders & BORDER_SW != 0 {
                let limit = (size_x - 1) as f64 - get_depth(y, 199, 67, 101);
                let mut x = size_x;
                while (x as f64) > limit {
                    self.hm.set(x, y, 0);
                    x -= 1;
                }
            }
        }

        for x in 0..=size_x {
            if water_borders & BORDER_NW != 0 {
                let depth = get_depth(x, 179, 211, 167);
                let mut y = 0;
                while (y as f64) < depth {
                    self.hm.set(x, y, 0);
                    y += 1;
                }
            }
            if water_borders & BORDER_SE != 0 {
                let limit = (size_y - 1) as f64 - get_depth(x, 101, 193, 71);
                let mut y = size_y;
                while (y as f64) > limit {
                    self.hm.set(x, y, 0);
                    y -= 1;
                }
            }
        }
    }

    /// Find the coast from an edge and soften its slope (`HeightMapSmoothCoastInDirection`).
    fn smooth_coast_in_direction(&mut self, org_x: i32, org_y: i32, dir_x: i32, dir_y: i32) {
        const MAX_COAST_DIST_FROM_EDGE: i32 = 100;
        const MAX_COAST_SMOOTH_DEPTH: i32 = 35;
        debug_assert!(self.hm.is_valid_xy(org_x, org_y));

        let (mut x, mut y, mut ed) = (org_x, org_y, 0);
        // Search for the coast (first non-water tile).
        while self.hm.is_valid_xy(x, y) && ed < MAX_COAST_DIST_FROM_EDGE {
            if self.hm.get(x, y) >= i2h(1) {
                break;
            }
            if self.hm.is_valid_xy(x + dir_y, y + dir_x) && self.hm.get(x + dir_y, y + dir_x) > 0 {
                break;
            }
            if self.hm.is_valid_xy(x - dir_y, y - dir_x) && self.hm.get(x - dir_y, y - dir_x) > 0 {
                break;
            }
            x += dir_x;
            y += dir_y;
            ed += 1;
        }

        // Soften the coast slope.
        let mut h_prev: Height = i2h(1);
        let mut depth = 0;
        while self.hm.is_valid_xy(x, y) && depth <= MAX_COAST_SMOOTH_DEPTH {
            let h = self.hm.get(x, y);
            let h = (h as i32 as u32).min((h_prev as i32 + (4 + depth)) as u32) as Height;
            self.hm.set(x, y, h);
            h_prev = h;
            depth += 1;
            x += dir_x;
            y += dir_y;
        }
    }

    /// `HeightMapSmoothCoasts`.
    fn smooth_coasts(&mut self, water_borders: u32) {
        let (size_x, size_y) = (self.hm.size_x, self.hm.size_y);
        for x in 0..size_x {
            if water_borders & BORDER_NW != 0 {
                self.smooth_coast_in_direction(x, 0, 0, 1);
            }
            if water_borders & BORDER_SE != 0 {
                self.smooth_coast_in_direction(x, size_y - 1, 0, -1);
            }
        }
        for y in 0..size_y {
            if water_borders & BORDER_NE != 0 {
                self.smooth_coast_in_direction(0, y, 1, 0);
            }
            if water_borders & BORDER_SW != 0 {
                self.smooth_coast_in_direction(size_x - 1, y, -1, 0);
            }
        }
    }

    /// Limit the height difference between neighbours to `dh_max` (`HeightMapSmoothSlopes`).
    fn smooth_slopes(&mut self, dh_max: Height) {
        let (size_x, size_y) = (self.hm.size_x, self.hm.size_y);
        for y in 0..=size_y {
            for x in 0..=size_x {
                let a = self.hm.get(if x > 0 { x - 1 } else { x }, y);
                let b = self.hm.get(x, if y > 0 { y - 1 } else { y });
                let h_max = a.min(b) as i32 + dh_max as i32;
                if self.hm.get(x, y) as i32 > h_max {
                    self.hm.set(x, y, h_max as Height);
                }
            }
        }
        for y in (0..=size_y).rev() {
            for x in (0..=size_x).rev() {
                let a = self.hm.get(if x < size_x { x + 1 } else { x }, y);
                let b = self.hm.get(x, if y < size_y { y + 1 } else { y });
                let h_max = a.min(b) as i32 + dh_max as i32;
                if self.hm.get(x, y) as i32 > h_max {
                    self.hm.set(x, y, h_max as Height);
                }
            }
        }
    }

    /// Post processing: water level, coasts, slopes, sine transform, curves (`HeightMapNormalize`).
    fn normalize(&mut self) {
        let p = self.p;
        let water_percent = if p.quantity_sea_lakes != CUSTOM_SEA_LEVEL_NUMBER_DIFFICULTY {
            WATER_PERCENT[p.quantity_sea_lakes as usize]
        } else {
            p.custom_sea_level as i64 * WATER_PERCENT_FACTOR / 100
        };
        let h_max_new = max_height(p);
        let roughness = (7 + 3 * p.tgen_smoothness as i32) as Height;

        self.adjust_water_level(water_percent, h_max_new);

        let mut water_borders = p.water_borders;
        if water_borders == BORDER_RANDOM {
            water_borders = self.random.next() & 0xF;
        }

        self.coast_lines(water_borders);
        self.smooth_slopes(roughness);

        self.smooth_coasts(water_borders);
        self.smooth_slopes(roughness);

        self.sine_transform(i2h(1), h_max_new);

        if p.variety > 0 {
            self.curves(p.variety);
        }
    }
}

/// `SineTransformLowlands`: lowlands on average (tropic landscape).
fn sine_transform_lowlands(fheight: f64) -> f64 {
    let mut height = fheight;
    // Half of the tiles should be at the lowest (0..25%) heights.
    let sine_lower_limit = 0.5;
    let linear_compression = 2.0;
    if height <= sine_lower_limit {
        height /= linear_compression;
    } else {
        let m = sine_lower_limit / linear_compression;
        height = 2.0 * ((height - sine_lower_limit) / (1.0 - sine_lower_limit)) - 1.0;
        height = (height * FRAC_PI_2).sin();
        height = 0.5 * ((1.0 - m) * height + (1.0 + m));
    }
    height
}

/// `SineTransformNormal`: normal average height (temperate and toyland).
fn sine_transform_normal(fheight: f64) -> f64 {
    let mut height = fheight;
    height = 2.0 * height - 1.0;
    height = (height * FRAC_PI_2).sin();
    0.5 * (height + 1.0)
}

/// `SineTransformPlateaus`: plateaus on average (arctic landscape).
fn sine_transform_plateaus(fheight: f64) -> f64 {
    let mut height = fheight;
    let sine_upper_limit = 0.75;
    let linear_compression = 2.0;
    if height >= sine_upper_limit {
        height = 1.0 - (1.0 - height) / linear_compression;
    } else {
        let m = 1.0 - (1.0 - sine_upper_limit) / linear_compression;
        height = 2.0 * height / sine_upper_limit - 1.0;
        height = (height * FRAC_PI_2).sin();
        height = 0.5 * (height + 1.0) * m;
    }
    height
}

/// Pseudo random noise from large primes (`IntNoise`).
///
/// The C++ code uses `long`, 64 bits on Linux and 32 bits on Windows; only the low 31 bits of the result
/// are used and they do not depend on the width of the wrapping arithmetic, so 64 bits are used here.
fn int_noise(x: i64, y: i64, prime: i32, seed: u32) -> f64 {
    let mut n: i64 = x.wrapping_add(y.wrapping_mul(prime as i64)).wrapping_add(seed as i64);
    n = n.wrapping_shl(13) ^ n;
    let v = n.wrapping_mul(n.wrapping_mul(n).wrapping_mul(15731).wrapping_add(789221)).wrapping_add(1376312589) & 0x7fff_ffff;
    1.0 - v as f64 / 1073741824.0
}

/// `LinearInterpolate`.
#[inline]
fn linear_interpolate(a: f64, b: f64, x: f64) -> f64 {
    a + x * (b - a)
}

/// `InterpolatedNoise`.
fn interpolated_noise(x: f64, y: f64, prime: i32, seed: u32) -> f64 {
    let integer_x = x as i32;
    let integer_y = y as i32;
    let fractional_x = x - integer_x as f64;
    let fractional_y = y - integer_y as f64;

    let v1 = int_noise(integer_x as i64, integer_y as i64, prime, seed);
    let v2 = int_noise(integer_x as i64 + 1, integer_y as i64, prime, seed);
    let v3 = int_noise(integer_x as i64, integer_y as i64 + 1, prime, seed);
    let v4 = int_noise(integer_x as i64 + 1, integer_y as i64 + 1, prime, seed);

    let i1 = linear_interpolate(v1, v2, fractional_x);
    let i2 = linear_interpolate(v3, v4, fractional_x);
    linear_interpolate(i1, i2, fractional_y)
}

/// Perlin noise for coast lines, in -1..1 (`PerlinCoastNoise2D`).
fn perlin_coast_noise_2d(x: f64, y: f64, p: f64, prime: i32, seed: u32) -> f64 {
    const OCTAVES: i32 = 6;
    const INITIAL_FREQUENCY: f64 = (1 << OCTAVES) as f64;
    let mut total = 0.0;
    let mut max_value = 0.0;
    let mut frequency = 1.0 / INITIAL_FREQUENCY;
    let mut amplitude = 1.0;
    for _ in 0..OCTAVES {
        total += interpolated_noise(x * frequency, y * frequency, prime, seed) * amplitude;
        max_value += amplitude;
        frequency *= 2.0;
        amplitude *= p;
    }
    total / max_value
}

/// Generate the terrain. `progress` is called twice (after the noise and after the normalisation) and
/// returns false to abort. On success, `out` (size_x * size_y entries, row major) receives the tile
/// heights, already clamped to 0..=max height.
pub fn generate(p: &TgpParams, random: &mut Randomizer, mut progress: impl FnMut() -> bool, out: &mut [u8]) -> Result<(), Aborted> {
    let (size_x, size_y) = (1i32 << p.log_x, 1i32 << p.log_y);
    let mut tgp = Tgp { p, hm: HeightMap::new(size_x, size_y), random };

    tgp.generate();
    if !progress() {
        return Err(Aborted);
    }
    tgp.normalize();
    if !progress() {
        return Err(Aborted);
    }

    let max = h2i(max_height(p));
    for y in 0..size_y {
        for x in 0..size_x {
            out[(y * size_x + x) as usize] = h2i(tgp.hm.get(x, y)).clamp(0, max) as u8;
        }
    }
    Ok(())
}

pub mod ffi {
    use super::{Randomizer, TgpParams};
    use std::ffi::c_void;

    /// `GetEstimationTGPMapHeight`.
    ///
    /// # Safety
    /// `p` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_tgp_estimated_map_height(p: *const TgpParams) -> u32 {
        unsafe { super::estimated_map_height(&*p) }
    }

    /// Generate the terrain into `out` (size_x * size_y bytes). `progress(ctx)` returns false to abort;
    /// the function then returns false.
    ///
    /// # Safety
    /// `p` and `random` must be valid, `out` must hold size_x * size_y bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_tgp_generate(
        p: *const TgpParams,
        random: *mut Randomizer,
        progress: unsafe extern "C" fn(*mut c_void) -> bool,
        ctx: *mut c_void,
        out: *mut u8,
    ) -> bool {
        unsafe {
            let p = &*p;
            let n = (1usize << p.log_x) << p.log_y;
            super::generate(p, &mut *random, || progress(ctx), std::slice::from_raw_parts_mut(out, n)).is_ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> TgpParams {
        TgpParams {
            generation_seed: 12345,
            log_x: 6,
            log_y: 7,
            terrain_type: 2,
            tgen_smoothness: 1,
            quantity_sea_lakes: 1,
            water_borders: BORDER_RANDOM,
            variety: 2,
            ..Default::default()
        }
    }

    #[test]
    fn max_heights() {
        let mut p = params();
        assert_eq!(estimated_map_height(&p), 8); // Hilly, smallest edge 64
        p.map_height_limit = 5;
        assert_eq!(estimated_map_height(&p), 5);
        p.terrain_type = TERRAIN_TYPE_CUSTOM;
        p.custom_terrain_type = 30;
        assert_eq!(max_height(&p), i2h(31) - 1);
    }

    #[test]
    fn deterministic_and_in_range() {
        let p = params();
        let run = || {
            let mut r = Randomizer::with_seed(42);
            let mut out = vec![0u8; 64 * 128];
            assert!(generate(&p, &mut r, || true, &mut out).is_ok());
            (out, r)
        };
        let (a, ra) = run();
        let (b, rb) = run();
        assert_eq!(a, b);
        assert_eq!(ra, rb);
        assert!(a.iter().all(|&h| h as u32 <= estimated_map_height(&p)));
        // Hilly terrain with seas: both water level and higher ground exist.
        assert!(a.contains(&0) && a.iter().any(|&h| h > 2));
    }

    #[test]
    fn abort() {
        let mut r = Randomizer::with_seed(1);
        let mut out = vec![0u8; 64 * 128];
        let mut calls = 0;
        assert!(
            generate(
                &params(),
                &mut r,
                || {
                    calls += 1;
                    false
                },
                &mut out
            )
            .is_err()
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn noise_matches_reference_values() {
        // Low 31 bits must not depend on the width of the arithmetic (C++ long is 32 bits on Windows).
        for (x, y, prime) in [(0i64, 0i64, 67), (5, 5, 179), (1000, 1000, 211), (4096, 4096, 53)] {
            let wide = int_noise(x, y, prime, 0xDEAD_BEEF);
            let n32 = (x as i32).wrapping_add((y as i32).wrapping_mul(prime)).wrapping_add(0xDEAD_BEEFu32 as i32);
            let n32 = n32.wrapping_shl(13) ^ n32;
            let v32 = n32.wrapping_mul(n32.wrapping_mul(n32).wrapping_mul(15731).wrapping_add(789221)).wrapping_add(1376312589) & 0x7fff_ffff;
            assert_eq!(wide, 1.0 - v32 as f64 / 1073741824.0);
        }
    }
}
