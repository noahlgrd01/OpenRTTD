/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Cargo packets (`CargoPacket` in `src/cargopacket.h`): their pool and the logic of a single packet
//! (split, merge, reduce, feeder share, distance travelled, invalidation of sources and stations).
//! `Money` is `OverflowSafeInt64`, which saturates; the `saturating_*` operations reproduce it.

use super::subsidy::Source;
use crate::core::pool::Pool;
use crate::map::MapState;
use std::ptr::NonNull;

/// `INVALID_TILE`.
pub const INVALID_TILE: u32 = u32::MAX;
/// `StationID::Invalid()`.
pub const INVALID_STATION: u16 = 0xFFFF;

/// Vector between the unload and load tiles (`Coord2D<int16_t>`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Travelled {
    pub x: i16,
    pub y: i16,
}

/// A packet of cargo; layout identical to the C++ `CargoPacket`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CargoPacket {
    /// Index in the pool (`CargoPacketID`).
    pub index: u32,
    /// Amount of cargo in this packet.
    pub count: u16,
    /// Cargo aging periods this packet has been in transit.
    pub periods_in_transit: u16,
    /// Value of feeder pickup to be paid for on delivery of cargo (`Money`).
    pub feeder_share: i64,
    /// Origin of the cargo (`TileIndex`).
    pub source_xy: u32,
    /// In a station: vector from the unload tile to the source tile; in a vehicle: an intermediate value.
    pub travelled: Travelled,
    /// Source of the cargo, for subsidies.
    pub source: Source,
    /// Whether the cargo is in a vehicle (only checked by builds with asserts).
    pub in_vehicle: bool,
    /// Station where the cargo was loaded first.
    pub first_station: u16,
    /// Station where the cargo wants to go next.
    pub next_hop: u16,
}

const _: () = assert!(size_of::<CargoPacket>() == 40);

impl Default for CargoPacket {
    fn default() -> Self {
        CargoPacket {
            index: u32::MAX,
            count: 0,
            periods_in_transit: 0,
            feeder_share: 0,
            source_xy: INVALID_TILE,
            travelled: Travelled::default(),
            source: Source { id: super::subsidy::INVALID_SOURCE, kind: 0 },
            in_vehicle: false,
            first_station: INVALID_STATION,
            next_hop: INVALID_STATION,
        }
    }
}

impl CargoPacket {
    /// `GetFeederShare(part)`: feeder share of `part` items of this packet.
    #[inline]
    pub fn feeder_share_of(&self, part: u32) -> i64 {
        self.feeder_share.saturating_mul(part as i64) / self.count as i64
    }

    /// `Reduce`: remove `count` items (fewer than the packet holds) with their feeder share.
    pub fn reduce(&mut self, count: u32) {
        debug_assert!(count < self.count as u32);
        self.feeder_share = self.feeder_share.saturating_sub(self.feeder_share_of(count));
        self.count = (self.count as u32).wrapping_sub(count) as u16;
    }

    /// The part of `Split` changing this packet: returns the count and feeder share of the new packet.
    pub fn split_off(&mut self, new_size: u32) -> i64 {
        let fs = self.feeder_share_of(new_size);
        self.feeder_share = self.feeder_share.saturating_sub(fs);
        self.count = (self.count as u32).wrapping_sub(new_size) as u16;
        fs
    }

    /// A new packet with `count` items and `feeder_share` copying the rest from this one.
    pub fn split_copy(&self, count: u16, feeder_share: i64) -> CargoPacket {
        CargoPacket { count, feeder_share, ..*self }
    }

    /// The part of `Merge` changing this packet; the merged packet is deleted by the caller.
    pub fn absorb(&mut self, other: &CargoPacket) {
        self.count = self.count.wrapping_add(other.count);
        self.feeder_share = self.feeder_share.saturating_add(other.feeder_share);
    }

    /// `AreMergable`.
    pub fn mergeable(&self, other: &CargoPacket) -> bool {
        self.source_xy == other.source_xy
            && self.periods_in_transit == other.periods_in_transit
            && self.first_station == other.first_station
            && self.source == other.source
    }

    /// `GetDistance`: tiles travelled in vehicles, capped by the distance from the source to `current_tile`.
    pub fn distance(&self, m: &MapState, current_tile: u32) -> u32 {
        let x = (self.travelled.x as i32).wrapping_sub(m.tile_x(current_tile) as i32) as i16;
        let y = (self.travelled.y as i32).wrapping_sub(m.tile_y(current_tile) as i32) as i16;
        let distance_travelled = (x as i32).unsigned_abs() + (y as i32).unsigned_abs();
        let distance_source_dest = m.distance_manhattan(self.source_xy, current_tile);
        distance_travelled.min(distance_source_dest)
    }
}

/// `CargoPacketPool`: 0xFFF000 packets, growing by 1024.
pub static mut CARGO_PACKETS: Pool<Box<CargoPacket>> = Pool::new("CargoPacket", 0xFFF000, 1024);

#[allow(clippy::deref_addrof)]
fn packets() -> &'static mut Pool<Box<CargoPacket>> {
    // SAFETY: game state is only touched from the game loop thread.
    unsafe { &mut *(&raw mut CARGO_PACKETS) }
}

/// `CargoPacket::Split`: split `new_size` items off `cp` into a new packet; `None` when the pool is full.
pub fn split(cp: &mut CargoPacket, new_size: u32) -> Option<NonNull<CargoPacket>> {
    let pool = packets();
    if !pool.can_allocate(1) {
        return None;
    }
    let fs = cp.feeder_share_of(new_size);
    let new = cp.split_copy(new_size as u16, fs);
    cp.feeder_share = cp.feeder_share.saturating_sub(fs);
    cp.count = (cp.count as u32).wrapping_sub(new_size) as u16;
    let i = pool.insert(Box::new(new)).ok()?;
    let b = pool.get_mut(i).unwrap();
    b.index = i as u32;
    Some(NonNull::from(&mut **b))
}

/// Delete a packet (`delete cp`).
pub fn delete(cp: NonNull<CargoPacket>) {
    // SAFETY: packets handed around are live members of the pool.
    let index = unsafe { cp.as_ref().index };
    packets().remove(index as usize);
}

/// `CargoPacket::Merge`: merge `other` into `cp` and delete it.
pub fn merge(cp: &mut CargoPacket, other: NonNull<CargoPacket>) {
    // SAFETY: as for delete.
    cp.absorb(unsafe { other.as_ref() });
    delete(other);
}

/// `CargoPacket::InvalidateAllFrom(Source)`.
pub fn invalidate_source(pool: &mut Pool<Box<CargoPacket>>, src: Source) {
    for i in 0..pool.pool_size() {
        if let Some(cp) = pool.get_mut(i)
            && cp.source == src
        {
            cp.source.id = super::subsidy::INVALID_SOURCE;
        }
    }
}

/// `CargoPacket::InvalidateAllFrom(StationID)`.
pub fn invalidate_station(pool: &mut Pool<Box<CargoPacket>>, sid: u16) {
    for i in 0..pool.pool_size() {
        if let Some(cp) = pool.get_mut(i)
            && cp.first_station == sid
        {
            cp.first_station = INVALID_STATION;
        }
    }
}

pub mod logic_ffi {
    use super::*;

    /// # Safety
    /// `cp` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cargopacket_reduce(cp: *mut CargoPacket, count: u32) {
        unsafe { (*cp).reduce(count) }
    }

    /// Split `new_size` items off `cp` into a new packet; null when the pool is full.
    ///
    /// # Safety
    /// `cp` must be a valid packet of the pool.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cargopacket_split(cp: *mut CargoPacket, new_size: u32) -> *mut CargoPacket {
        split(unsafe { &mut *cp }, new_size).map_or(std::ptr::null_mut(), |p| p.as_ptr())
    }

    /// # Safety
    /// `cp` and `other` must be valid packets of the pool; `other` is removed.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cargopacket_merge(cp: *mut CargoPacket, other: *mut CargoPacket) {
        merge(unsafe { &mut *cp }, unsafe { NonNull::new_unchecked(other) });
    }

    /// # Safety
    /// `a` and `b` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_cargopacket_mergeable(a: *const CargoPacket, b: *const CargoPacket) -> bool {
        unsafe { (*a).mergeable(&*b) }
    }

    /// # Safety
    /// `cp` must be valid.
    #[unsafe(no_mangle)]
    #[allow(clippy::deref_addrof)]
    pub unsafe extern "C" fn rttd_cargopacket_distance(cp: *const CargoPacket, current_tile: u32) -> u32 {
        unsafe { (*cp).distance(&*(&raw const crate::map::rttd_map), current_tile) }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_cargopacket_invalidate_source(src: Source) {
        invalidate_source(packets(), src)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_cargopacket_invalidate_station(sid: u16) {
        invalidate_station(packets(), sid)
    }
}

pub mod ffi {
    use super::{CARGO_PACKETS, CargoPacket};
    crate::object_pool_ffi!(CARGO_PACKETS: CargoPacket;
        rttd_cargopacket_get, rttd_cargopacket_pool_size, rttd_cargopacket_num_items, rttd_cargopacket_can_allocate,
        rttd_cargopacket_insert, rttd_cargopacket_insert_at, rttd_cargopacket_remove, rttd_cargopacket_clean);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_logic() {
        let mut cp = CargoPacket { count: 10, feeder_share: 1000, ..Default::default() };
        assert_eq!(cp.feeder_share_of(3), 300);
        let fs = cp.split_off(3);
        assert_eq!((fs, cp.count, cp.feeder_share), (300, 7, 700));
        cp.reduce(2);
        assert_eq!((cp.count, cp.feeder_share), (5, 500));
        let other = CargoPacket { count: 4, feeder_share: i64::MAX, ..Default::default() };
        cp.absorb(&other);
        assert_eq!((cp.count, cp.feeder_share), (9, i64::MAX));
        // Saturating multiplication as OverflowSafeInt64.
        assert_eq!(cp.feeder_share_of(2), i64::MAX / 9);
        assert!(cp.mergeable(&other));
        assert!(!cp.mergeable(&CargoPacket { periods_in_transit: 1, ..other }));
    }

    #[test]
    fn invalidation() {
        let mut p: Pool<Box<CargoPacket>> = Pool::new("CargoPacket", 0xFFF000, 1024);
        let src = Source { id: 3, kind: 1 };
        p.insert(Box::new(CargoPacket { source: src, first_station: 5, ..Default::default() })).unwrap();
        p.insert(Box::new(CargoPacket { first_station: 6, ..Default::default() })).unwrap();
        invalidate_source(&mut p, src);
        invalidate_station(&mut p, 5);
        assert_eq!(p.get(0).unwrap().source.id, super::super::subsidy::INVALID_SOURCE);
        assert_eq!(p.get(0).unwrap().first_station, INVALID_STATION);
        assert_eq!(p.get(1).unwrap().first_station, 6);
    }
}
