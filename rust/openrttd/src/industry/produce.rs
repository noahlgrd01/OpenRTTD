/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the production of industries in `src/industry_cmd.cpp`: `ProduceIndustryGoodsHelper` (cargo produced
//! into the waiting amounts) and `TransportIndustryGoods` (waiting cargo moved to the stations around, halved in
//! recessions). Moving the cargo to the stations is a C++ callback.

use crate::core::random::Randomizer;
use crate::town::cargo::{CargoScale, scale_by_cargo_scale};
use std::ffi::c_void;

/// `INVALID_CARGO`.
const INVALID_CARGO: u8 = 0xFF;
/// `HISTORY_RECORDS`.
const HISTORY_RECORDS: usize = 61;
/// `THIS_MONTH`.
const THIS_MONTH: usize = 0;

/// `Industry::ProducedHistory`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ProducedHistory {
    pub production: u16,
    pub transported: u16,
}

/// `Industry::ProducedCargo`, with the same layout (checked in C++).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ProducedCargo {
    pub cargo: u8,
    pub waiting: u16,
    pub rate: u8,
    pub history: [ProducedHistory; HISTORY_RECORDS],
}

/// `ProduceIndustryGoodsHelper`: add the production rates to the waiting cargo, scaled by the cargo scale when
/// `scale` is set.
pub fn produce(slots: &mut [ProducedCargo], scale: bool, cargo_scale: &CargoScale, random: &mut Randomizer) {
    for p in slots.iter_mut().filter(|p| p.cargo != INVALID_CARGO) {
        let mut amount = p.rate as u16;
        if scale {
            amount = scale_by_cargo_scale(amount as u32, cargo_scale, random) as u16;
        }
        p.waiting = (p.waiting as u32 + amount as u32).min(u16::MAX as u32) as u16;
    }
}

/// Where the cargo of an industry goes.
#[repr(C)]
pub struct IndustryCargoSink {
    pub ctx: *mut c_void,
    /// `MoveGoodsToStation` from the industry: the amount moved.
    pub move_goods: unsafe extern "C" fn(ctx: *mut c_void, cargo: u8, amount: u32) -> u32,
}

/// `TransportIndustryGoods`: move the waiting cargo above the minimum to the stations; true when some cargo moved.
pub fn transport(slots: &mut [ProducedCargo], minimal_cargo: u8, recession: bool, sink: &IndustryCargoSink) -> bool {
    let mut moved_cargo = false;
    for p in slots.iter_mut() {
        let mut cw = p.waiting.min(u8::MAX as u16) as u32;
        if cw > minimal_cargo as u32 && p.cargo != INVALID_CARGO {
            p.waiting -= cw as u16;
            // Fluctuating economy?
            if recession {
                cw = cw.div_ceil(2);
            }
            let h = &mut p.history[THIS_MONTH];
            h.production = h.production.wrapping_add(cw as u16);
            let am = unsafe { (sink.move_goods)(sink.ctx, p.cargo, cw) };
            let h = &mut p.history[THIS_MONTH];
            h.transported = h.transported.wrapping_add(am as u16);
            moved_cargo |= am != 0;
        }
    }
    moved_cargo
}

/// The C ABI of the industry production.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    fn slots<'a>(p: *mut ProducedCargo, n: usize) -> &'a mut [ProducedCargo] {
        if n == 0 { &mut [] } else { unsafe { std::slice::from_raw_parts_mut(p, n) } }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_industry_produce(p: *mut ProducedCargo, n: usize, scale: bool, cargo_scale: *const CargoScale, random: *mut Randomizer) {
        produce(slots(p, n), scale, unsafe { &*cargo_scale }, unsafe { &mut *random });
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_industry_transport(
        p: *mut ProducedCargo,
        n: usize,
        minimal_cargo: u8,
        recession: bool,
        sink: *const IndustryCargoSink,
    ) -> bool {
        transport(slots(p, n), minimal_cargo, recession, unsafe { &*sink })
    }
}
