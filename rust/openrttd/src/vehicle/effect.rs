/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the effect vehicles of `src/effectvehicle.cpp`: the initialisation and the tick of chimney, steam,
//! diesel, crash and breakdown smoke, electric sparks, explosions, bulldozers and the bubbles of the bubble
//! generator. Deleting the vehicle, its position and viewport, sounds, the industry tile type and animated tiles
//! are C++ callbacks; the sprite numbers are checked in C++.

#![allow(clippy::deref_addrof)]

use crate::core::random::{Randomizer, chance16i};
use crate::map::tile::TileType;
use std::ffi::c_void;

/// Sprites (`table/sprites.h`).
pub const SPR_BULLDOZER_NE: u32 = 1416;
pub const SPR_SMOKE_0: u32 = 2040;
pub const SPR_SMOKE_4: u32 = 2044;
pub const SPR_DIESEL_SMOKE_0: u32 = 3073;
pub const SPR_DIESEL_SMOKE_5: u32 = 3078;
pub const SPR_STEAM_SMOKE_0: u32 = 3079;
pub const SPR_STEAM_SMOKE_4: u32 = 3083;
pub const SPR_ELECTRIC_SPARK_0: u32 = 3084;
pub const SPR_ELECTRIC_SPARK_5: u32 = 3089;
pub const SPR_CHIMNEY_SMOKE_0: u32 = 3701;
pub const SPR_CHIMNEY_SMOKE_7: u32 = 3708;
pub const SPR_EXPLOSION_LARGE_0: u32 = 3709;
pub const SPR_EXPLOSION_LARGE_F: u32 = 3724;
pub const SPR_EXPLOSION_SMALL_0: u32 = 3725;
pub const SPR_EXPLOSION_SMALL_B: u32 = 3736;
pub const SPR_BREAKDOWN_SMOKE_0: u32 = 3737;
pub const SPR_BREAKDOWN_SMOKE_3: u32 = 3740;
pub const SPR_BUBBLE_0: u32 = 4748;
pub const SPR_BUBBLE_GENERATE_0: u32 = 4751;
pub const SPR_BUBBLE_GENERATE_3: u32 = 4754;

/// `EffectVehicleType`.
const EV_CHIMNEY_SMOKE: u8 = 0;
const EV_STEAM_SMOKE: u8 = 1;
const EV_DIESEL_SMOKE: u8 = 2;
const EV_ELECTRIC_SPARK: u8 = 3;
const EV_CRASH_SMOKE: u8 = 4;
const EV_EXPLOSION_LARGE: u8 = 5;
const EV_BREAKDOWN_SMOKE: u8 = 6;
const EV_EXPLOSION_SMALL: u8 = 7;
const EV_BULLDOZER: u8 = 8;
const EV_BUBBLE: u8 = 9;
const EV_BREAKDOWN_SMOKE_AIRCRAFT: u8 = 10;
const EV_COPPER_MINE_SMOKE: u8 = 11;

/// An effect vehicle, pointing into the C++ `EffectVehicle`.
#[repr(C)]
pub struct EffectView {
    pub v: *mut c_void,
    pub subtype: u8,
    pub x_pos: *mut i32,
    pub y_pos: *mut i32,
    pub z_pos: *mut i32,
    pub progress: *mut u8,
    pub animation_state: *mut u16,
    pub animation_substate: *mut u8,
    pub spritenum: *mut u8,
    /// `sprite_cache.sprite_seq.seq[0].sprite`.
    pub sprite: *mut u32,
}

/// The C++ parts of the effect vehicles.
#[repr(C)]
pub struct EffectHost {
    /// `delete v`.
    pub delete: unsafe extern "C" fn(v: *mut c_void),
    /// `UpdatePositionAndViewport`.
    pub update: unsafe extern "C" fn(v: *mut c_void),
    /// The sounds of the bubble generator (`success`), when ambient sounds are on.
    pub bubble_sound: unsafe extern "C" fn(v: *mut c_void, success: bool),
    /// The tile is a bubble catcher of an industry.
    pub is_bubble_catcher: unsafe extern "C" fn(tile: u32) -> bool,
    /// `AddAnimatedTile`.
    pub add_animated: unsafe extern "C" fn(tile: u32),
}

/// A step of the bulldozer: direction, image and duration.
const BULLDOZER_MOVEMENT: [(u8, u8, u8); 20] = [
    (0, 0, 4),
    (3, 3, 4),
    (2, 2, 7),
    (0, 2, 7),
    (1, 1, 3),
    (2, 2, 7),
    (0, 2, 7),
    (1, 1, 3),
    (2, 2, 7),
    (0, 2, 7),
    (3, 3, 6),
    (2, 2, 6),
    (1, 1, 7),
    (3, 1, 7),
    (0, 0, 3),
    (1, 1, 7),
    (3, 1, 7),
    (0, 0, 3),
    (1, 1, 7),
    (3, 1, 7),
];
const INC_BY_DIR: [(i32, i32); 4] = [(-1, 0), (0, 1), (1, 0), (0, -1)];

/// A step of a bubble: movement and image; `y == 4` marks the end of a movement (`x` tells which).
type Bubble = (i8, i8, i8, u8);
const fn mk(x: i8, y: i8, z: i8, i: u8) -> Bubble {
    (x, y, z, i)
}
const fn me(i: i8) -> Bubble {
    (i, 4, 0, 0)
}
const BUBBLE_FLOAT_SW: [Bubble; 5] = [mk(0, 0, 1, 0), mk(1, 0, 1, 1), mk(0, 0, 1, 0), mk(1, 0, 1, 2), me(1)];
const BUBBLE_FLOAT_NE: [Bubble; 5] = [mk(0, 0, 1, 0), mk(-1, 0, 1, 1), mk(0, 0, 1, 0), mk(-1, 0, 1, 2), me(1)];
const BUBBLE_FLOAT_SE: [Bubble; 5] = [mk(0, 0, 1, 0), mk(0, 1, 1, 1), mk(0, 0, 1, 0), mk(0, 1, 1, 2), me(1)];
const BUBBLE_FLOAT_NW: [Bubble; 5] = [mk(0, 0, 1, 0), mk(0, -1, 1, 1), mk(0, 0, 1, 0), mk(0, -1, 1, 2), me(1)];
const BUBBLE_BURST: [Bubble; 5] = [mk(0, 0, 1, 2), mk(0, 0, 1, 7), mk(0, 0, 1, 8), mk(0, 0, 1, 9), me(0)];

/// `_bubble_absorb`: 62 steps of absorption, then the move to the catcher, the burst and the end.
fn bubble_absorb() -> Vec<Bubble> {
    let mut v = Vec::new();
    for k in 0..62 {
        v.push(mk(0, 0, 1, [0, 1, 0, 2][k % 4]));
    }
    v.extend([
        mk(2, 1, 3, 0),
        mk(1, 1, 3, 1),
        mk(2, 1, 3, 0),
        mk(1, 1, 3, 2),
        mk(2, 1, 3, 0),
        mk(1, 1, 3, 1),
        mk(2, 1, 3, 0),
        mk(1, 0, 1, 2),
        mk(0, 0, 1, 0),
        mk(1, 0, 1, 1),
        mk(0, 0, 1, 0),
        mk(1, 0, 1, 2),
        mk(0, 0, 1, 0),
        mk(1, 0, 1, 1),
        mk(0, 0, 1, 0),
        mk(1, 0, 1, 2),
        me(2),
        mk(0, 0, 0, 0xA),
        mk(0, 0, 0, 0xB),
        mk(0, 0, 0, 0xC),
        mk(0, 0, 0, 0xD),
        mk(0, 0, 0, 0xE),
        me(0),
    ]);
    v
}

/// `_bubble_movement[n]`.
fn bubble_movement(n: u8, step: usize) -> Bubble {
    match n {
        0 => BUBBLE_FLOAT_SW[step],
        1 => BUBBLE_FLOAT_NE[step],
        2 => BUBBLE_FLOAT_SE[step],
        3 => BUBBLE_FLOAT_NW[step],
        4 => BUBBLE_BURST[step],
        _ => bubble_absorb()[step],
    }
}

impl EffectView {
    #[allow(clippy::mut_from_ref)]
    fn f<T>(&self, p: *mut T) -> &mut T {
        // SAFETY: fields of the live effect vehicle.
        unsafe { &mut *p }
    }

    /// `IncrementSprite`: the next sprite, false when `last` was reached.
    fn increment_sprite(&self, last: u32) -> bool {
        let s = self.f(self.sprite);
        if *s != last {
            *s += 1;
            true
        } else {
            false
        }
    }

    fn delete(&self, h: &EffectHost) -> bool {
        unsafe { (h.delete)(self.v) };
        false
    }

    fn update(&self, h: &EffectHost) {
        unsafe { (h.update)(self.v) };
    }

    /// The tile under the vehicle (`TileVirtXY`).
    fn tile(&self) -> u32 {
        // SAFETY: the map is only touched from the game loop thread.
        let m = unsafe { &*(&raw const crate::map::rttd_map) };
        let (x, y) = (*self.f(self.x_pos) as u32, *self.f(self.y_pos) as u32);
        ((y >> 4) << m.size_x.trailing_zeros()).wrapping_add(x >> 4)
    }

    /// The initialisation of `CreateEffectVehicle` for the subtype.
    pub fn init(&self, random: &mut Randomizer) {
        let (sprite, progress) = (self.f(self.sprite), self.f(self.progress));
        match self.subtype {
            EV_CHIMNEY_SMOKE => {
                let r = random.next();
                *sprite = SPR_CHIMNEY_SMOKE_0 + (r & 7);
                *progress = ((r >> 16) & 7) as u8;
            }
            EV_STEAM_SMOKE => (*sprite, *progress) = (SPR_STEAM_SMOKE_0, 12),
            EV_DIESEL_SMOKE => (*sprite, *progress) = (SPR_DIESEL_SMOKE_0, 0),
            EV_ELECTRIC_SPARK => (*sprite, *progress) = (SPR_ELECTRIC_SPARK_0, 1),
            EV_CRASH_SMOKE | EV_BREAKDOWN_SMOKE_AIRCRAFT | EV_COPPER_MINE_SMOKE => (*sprite, *progress) = (SPR_SMOKE_0, 12),
            EV_EXPLOSION_LARGE => (*sprite, *progress) = (SPR_EXPLOSION_LARGE_0, 0),
            EV_BREAKDOWN_SMOKE => (*sprite, *progress) = (SPR_BREAKDOWN_SMOKE_0, 0),
            EV_EXPLOSION_SMALL => (*sprite, *progress) = (SPR_EXPLOSION_SMALL_0, 0),
            EV_BULLDOZER => {
                (*sprite, *progress) = (SPR_BULLDOZER_NE, 0);
                *self.f(self.animation_state) = 0;
                *self.f(self.animation_substate) = 0;
            }
            EV_BUBBLE => {
                *sprite = SPR_BUBBLE_GENERATE_0;
                *self.f(self.spritenum) = 0;
                *progress = 0;
            }
            _ => unreachable!("invalid effect vehicle type"),
        }
    }

    /// `EffectVehicle::Tick`: false when the vehicle was deleted.
    pub fn tick(&self, h: &EffectHost, random: &mut Randomizer) -> bool {
        let progress = self.f(self.progress);
        let z = self.f(self.z_pos);
        match self.subtype {
            EV_CHIMNEY_SMOKE => {
                if *progress > 0 {
                    *progress -= 1;
                } else {
                    // SAFETY: the map is only touched from the game loop thread.
                    let m = unsafe { &*(&raw const crate::map::rttd_map) };
                    if !m.is_tile_type(self.tile(), TileType::Industry) {
                        return self.delete(h);
                    }
                    if !self.increment_sprite(SPR_CHIMNEY_SMOKE_7) {
                        *self.f(self.sprite) = SPR_CHIMNEY_SMOKE_0;
                    }
                    *progress = 7;
                    self.update(h);
                }
                true
            }
            EV_STEAM_SMOKE | EV_CRASH_SMOKE | EV_BREAKDOWN_SMOKE_AIRCRAFT | EV_COPPER_MINE_SMOKE => {
                // Steam rises every 8 ticks, smoke every 4.
                let (rise, last) = if self.subtype == EV_STEAM_SMOKE { (7, SPR_STEAM_SMOKE_4) } else { (3, SPR_SMOKE_4) };
                let mut moved = false;
                *progress = progress.wrapping_add(1);
                if *progress & rise == 0 {
                    *z += 1;
                    moved = true;
                }
                if *progress & 0xF == 4 {
                    if !self.increment_sprite(last) {
                        return self.delete(h);
                    }
                    moved = true;
                }
                if moved {
                    self.update(h);
                }
                true
            }
            EV_DIESEL_SMOKE => {
                *progress = progress.wrapping_add(1);
                if *progress & 3 == 0 {
                    *z += 1;
                    self.update(h);
                } else if *progress & 7 == 1 {
                    if !self.increment_sprite(SPR_DIESEL_SMOKE_5) {
                        return self.delete(h);
                    }
                    self.update(h);
                }
                true
            }
            EV_ELECTRIC_SPARK => {
                if *progress < 2 {
                    *progress += 1;
                } else {
                    *progress = 0;
                    if !self.increment_sprite(SPR_ELECTRIC_SPARK_5) {
                        return self.delete(h);
                    }
                    self.update(h);
                }
                true
            }
            EV_EXPLOSION_LARGE | EV_EXPLOSION_SMALL => {
                let last = if self.subtype == EV_EXPLOSION_LARGE { SPR_EXPLOSION_LARGE_F } else { SPR_EXPLOSION_SMALL_B };
                *progress = progress.wrapping_add(1);
                if *progress & 3 == 0 {
                    if !self.increment_sprite(last) {
                        return self.delete(h);
                    }
                    self.update(h);
                }
                true
            }
            EV_BREAKDOWN_SMOKE => {
                *progress = progress.wrapping_add(1);
                if *progress & 7 == 0 {
                    if !self.increment_sprite(SPR_BREAKDOWN_SMOKE_3) {
                        *self.f(self.sprite) = SPR_BREAKDOWN_SMOKE_0;
                    }
                    self.update(h);
                }
                let state = self.f(self.animation_state);
                *state = state.wrapping_sub(1);
                if *state == 0 {
                    return self.delete(h);
                }
                true
            }
            EV_BULLDOZER => {
                *progress = progress.wrapping_add(1);
                if *progress & 7 == 0 {
                    let state = self.f(self.animation_state);
                    let (dir, image, duration) = BULLDOZER_MOVEMENT[*state as usize];
                    *self.f(self.sprite) = SPR_BULLDOZER_NE + image as u32;
                    *self.f(self.x_pos) += INC_BY_DIR[dir as usize].0;
                    *self.f(self.y_pos) += INC_BY_DIR[dir as usize].1;
                    let sub = self.f(self.animation_substate);
                    *sub += 1;
                    if *sub >= duration {
                        *sub = 0;
                        *state += 1;
                        if *state as usize == BULLDOZER_MOVEMENT.len() {
                            return self.delete(h);
                        }
                    }
                    self.update(h);
                }
                true
            }
            EV_BUBBLE => self.bubble_tick(h, random),
            _ => unreachable!("invalid effect vehicle type"),
        }
    }

    /// `BubbleTick`.
    fn bubble_tick(&self, h: &EffectHost, random: &mut Randomizer) -> bool {
        let progress = self.f(self.progress);
        *progress = progress.wrapping_add(1);
        if *progress & 3 != 0 {
            return true;
        }

        let spritenum = self.f(self.spritenum);
        let mut anim_state: usize;
        if *spritenum == 0 {
            let sprite = self.f(self.sprite);
            *sprite += 1;
            if *sprite < SPR_BUBBLE_GENERATE_3 {
                self.update(h);
                return true;
            }
            *spritenum = if *self.f(self.animation_substate) != 0 { (random.next() & 3) as u8 + 1 } else { 6 };
            anim_state = 0;
        } else {
            anim_state = *self.f(self.animation_state) as usize + 1;
        }

        let b = bubble_movement(*spritenum - 1, anim_state);
        if b.1 == 4 && b.0 == 0 {
            return self.delete(h);
        }
        if b.1 == 4 && b.0 == 1 {
            if *self.f(self.z_pos) > 180 || chance16i(1, 96, random.next()) {
                *spritenum = 5;
                unsafe { (h.bubble_sound)(self.v, false) };
            }
            anim_state = 0;
        }
        if b.1 == 4 && b.0 == 2 {
            anim_state += 1;
            unsafe { (h.bubble_sound)(self.v, true) };
            let tile = self.tile();
            if unsafe { (h.is_bubble_catcher)(tile) } {
                unsafe { (h.add_animated)(tile) };
            }
        }

        *self.f(self.animation_state) = anim_state as u16;
        let b = bubble_movement(*spritenum - 1, anim_state);
        *self.f(self.x_pos) += b.0 as i32;
        *self.f(self.y_pos) += b.1 as i32;
        *self.f(self.z_pos) += b.2 as i32;
        *self.f(self.sprite) = SPR_BUBBLE_0 + b.3 as u32;
        self.update(h);
        true
    }
}

/// The C ABI of the effect vehicles.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_effect_init(v: *const EffectView, random: *mut Randomizer) {
        unsafe { (*v).init(&mut *random) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_effect_tick(v: *const EffectView, h: *const EffectHost, random: *mut Randomizer) -> bool {
        unsafe { (*v).tick(&*h, &mut *random) }
    }
}
