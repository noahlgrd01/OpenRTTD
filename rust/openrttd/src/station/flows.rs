/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the planned flows of a station (`FlowStat` and `FlowStatMap` of `src/station_cmd.cpp`): per origin
//! station, the shares of cargo sent via the next stations, as cumulative keys. The flows are stored here; C++
//! reaches a flow statistic (`FlowStat`) by a stable reference to it and owns a map through a handle.

use crate::core::random::Randomizer;

/// `StationID::Invalid()`: the share consumed locally.
pub const INVALID_STATION: u16 = u16::MAX;

/// A share: the flows up to `key` are sent via `via`. Same layout as the C++ `FlowShare`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    pub key: u32,
    pub via: u16,
}

/// The game random generator (`_random`), set by C++ at start-up.
static mut RANDOM: *mut Randomizer = std::ptr::null_mut();

/// `RandomRange` on the game random generator.
fn random_range(limit: u32) -> u32 {
    // SAFETY: set at start-up to the live C++ generator; only used from the game loop.
    unsafe { (*RANDOM).next_limit(limit) }
}

/// `FlowStat`: the shares sorted by cumulative key, and the limit of the unrestricted ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowStat {
    pub shares: Vec<Share>,
    pub unrestricted: u32,
}

/// Set `key` to `via` in sorted shares, overwriting an existing key (`std::map::operator[]`).
fn set_share(shares: &mut Vec<Share>, key: u32, via: u16) {
    match shares.binary_search_by(|s| s.key.cmp(&key)) {
        Ok(i) => shares[i].via = via,
        Err(i) => shares.insert(i, Share { key, via }),
    }
}

impl FlowStat {
    /// `FlowStat(st, flow, restricted)`.
    pub fn new(st: u16, flow: u32, restricted: bool) -> Self {
        assert!(flow > 0);
        FlowStat { shares: vec![Share { key: flow, via: st }], unrestricted: if restricted { 0 } else { flow } }
    }

    fn last_key(&self) -> u32 {
        self.shares.last().expect("non-empty shares").key
    }

    /// `std::map::upper_bound`: the first share with a key greater than `x`.
    fn upper_bound(&self, x: u32) -> usize {
        self.shares.partition_point(|s| s.key <= x)
    }

    /// `FlowStat::AppendShare`.
    pub fn append_share(&mut self, st: u16, flow: u32, restricted: bool) {
        assert!(flow > 0);
        let key = self.last_key().wrapping_add(flow);
        set_share(&mut self.shares, key, st);
        if !restricted {
            self.unrestricted = self.unrestricted.wrapping_add(flow);
        }
    }

    /// `FlowStat::GetShare`.
    pub fn get_share(&self, st: u16) -> u32 {
        let mut prev = 0u32;
        for s in &self.shares {
            if s.via == st {
                return s.key.wrapping_sub(prev);
            }
            prev = s.key;
        }
        0
    }

    /// `FlowStat::ChangeShare`: add or remove flow of a station; `i32::MIN` removes the whole share.
    pub fn change_share(&mut self, st: u16, mut flow: i32) {
        assert!(!self.shares.is_empty());
        let mut removed: u32 = 0;
        let mut added: u32 = 0;
        let mut last: u32 = 0;
        let mut new_shares = Vec::with_capacity(self.shares.len() + 1);
        for &Share { key: k, via: v } in &self.shares {
            if v == st {
                if flow < 0 {
                    let share = k.wrapping_sub(last);
                    if flow == i32::MIN || flow.unsigned_abs() >= share {
                        removed = removed.wrapping_add(share);
                        if k <= self.unrestricted {
                            self.unrestricted = self.unrestricted.wrapping_sub(share);
                        }
                        if flow != i32::MIN {
                            flow = flow.wrapping_add(share as i32);
                        }
                        last = k;
                        // The whole share is removed.
                        continue;
                    }
                    removed = removed.wrapping_add(flow.unsigned_abs());
                } else {
                    added = added.wrapping_add(flow as u32);
                }
                if k <= self.unrestricted {
                    self.unrestricted = self.unrestricted.wrapping_add_signed(flow);
                }
                // The whole flow has been added or removed.
                flow = 0;
            }
            set_share(&mut new_shares, k.wrapping_add(added).wrapping_sub(removed), v);
            last = k;
        }
        if flow > 0 {
            set_share(&mut new_shares, last.wrapping_add(flow as u32), st);
            if self.unrestricted < last {
                // On the old shares, as in C++: only the limit of the unrestricted shares is kept from it.
                self.release_share(st);
            } else {
                self.unrestricted = self.unrestricted.wrapping_add(flow as u32);
            }
        }
        self.shares = new_shares;
    }

    /// `FlowStat::RestrictShare`: move a station's share behind the unrestricted ones.
    pub fn restrict_share(&mut self, st: u16) {
        assert!(!self.shares.is_empty());
        let mut flow: u32 = 0;
        let mut last_share: u32 = 0;
        let mut new_shares = Vec::with_capacity(self.shares.len());
        for &Share { key: k, via: v } in &self.shares {
            if flow == 0 {
                // Not present or already restricted.
                if k > self.unrestricted {
                    return;
                }
                if v == st {
                    flow = k.wrapping_sub(last_share);
                    self.unrestricted = self.unrestricted.wrapping_sub(flow);
                } else {
                    set_share(&mut new_shares, k, v);
                }
            } else {
                set_share(&mut new_shares, k.wrapping_sub(flow), v);
            }
            last_share = k;
        }
        if flow == 0 {
            return;
        }
        set_share(&mut new_shares, last_share.wrapping_add(flow), st);
        self.shares = new_shares;
        assert!(!self.shares.is_empty());
    }

    /// `FlowStat::ReleaseShare`: move a restricted share of a station into the unrestricted ones.
    pub fn release_share(&mut self, st: u16) {
        assert!(!self.shares.is_empty());
        let mut flow: u32 = 0;
        let mut next_share: u32 = 0;
        let mut found = false;
        for &Share { key: k, via: v } in self.shares.iter().rev() {
            // Not <= as the share may hit the limit.
            if k < self.unrestricted {
                return;
            }
            if found {
                flow = next_share.wrapping_sub(k);
                self.unrestricted = self.unrestricted.wrapping_add(flow);
                break;
            } else {
                // Limit not hit.
                if k == self.unrestricted {
                    return;
                }
                if v == st {
                    found = true;
                }
            }
            next_share = k;
        }
        if flow == 0 {
            return;
        }
        let mut new_shares = Vec::with_capacity(self.shares.len());
        set_share(&mut new_shares, flow, st);
        for &Share { key: k, via: v } in &self.shares {
            if v != st {
                set_share(&mut new_shares, flow.wrapping_add(k), v);
            } else {
                flow = 0;
            }
        }
        self.shares = new_shares;
        assert!(!self.shares.is_empty());
    }

    /// `FlowStat::ScaleToMonthly`.
    pub fn scale_to_monthly(&mut self, runtime: u32) {
        assert!(runtime > 0);
        let mut new_shares = Vec::with_capacity(self.shares.len());
        let mut share: u32 = 0;
        for &Share { key: k, via: v } in &self.shares {
            share = share.wrapping_add(1).max(k.wrapping_mul(30) / runtime);
            set_share(&mut new_shares, share, v);
            if self.unrestricted == k {
                self.unrestricted = share;
            }
        }
        self.shares = new_shares;
    }

    /// `FlowStat::Invalidate`: reduce all flows to the minimum, keeping them for routing remaining cargo.
    pub fn invalidate(&mut self) {
        assert!(!self.shares.is_empty());
        let mut new_shares = Vec::with_capacity(self.shares.len());
        let mut i: u32 = 0;
        for &Share { key: k, via: v } in &self.shares {
            i += 1;
            set_share(&mut new_shares, i, v);
            if k == self.unrestricted {
                self.unrestricted = i;
            }
        }
        self.shares = new_shares;
        assert!(!self.shares.is_empty() && self.unrestricted <= self.last_key());
    }

    /// `FlowStat::GetVia()`: a random unrestricted next hop, or invalid without unrestricted shares.
    pub fn get_via(&self) -> u16 {
        assert!(!self.shares.is_empty());
        if self.unrestricted > 0 { self.shares[self.upper_bound(random_range(self.unrestricted))].via } else { INVALID_STATION }
    }

    /// `FlowStat::GetViaWithRestricted`: a random next hop among all shares, and whether it is restricted.
    pub fn get_via_with_restricted(&self) -> (u16, bool) {
        assert!(!self.shares.is_empty());
        let rand = random_range(self.last_key());
        (self.shares[self.upper_bound(rand)].via, rand >= self.unrestricted)
    }

    /// `FlowStat::GetVia(excluded, excluded2)`: a random unrestricted next hop other than the excluded ones.
    pub fn get_via_excluding(&self, excluded: u16, excluded2: u16) -> u16 {
        if self.unrestricted == 0 {
            return INVALID_STATION;
        }
        assert!(!self.shares.is_empty());
        let it = self.upper_bound(random_range(self.unrestricted));
        assert!(it < self.shares.len() && self.shares[it].key <= self.unrestricted);
        if self.shares[it].via != excluded && self.shares[it].via != excluded2 {
            return self.shares[it].via;
        }

        // One of the excluded stations: draw another share, from outside its range.
        let mut end = self.shares[it].key;
        let mut begin = if it == 0 { 0 } else { self.shares[it - 1].key };
        let mut interval = end.wrapping_sub(begin);
        // Only one station in the map.
        if interval >= self.unrestricted {
            return INVALID_STATION;
        }
        let mut new_max = self.unrestricted - interval;
        let rand = random_range(new_max);
        let it2 = if rand < begin { self.upper_bound(rand) } else { self.upper_bound(rand.wrapping_add(interval)) };
        assert!(it2 < self.shares.len() && self.shares[it2].key <= self.unrestricted);
        if self.shares[it2].via != excluded && self.shares[it2].via != excluded2 {
            return self.shares[it2].via;
        }

        // The second excluded station: the same, a bit more complicated.
        let mut end2 = self.shares[it2].key;
        let mut begin2 = if it2 == 0 { 0 } else { self.shares[it2 - 1].key };
        let mut interval2 = end2.wrapping_sub(begin2);
        // Only the two excluded stations in the map.
        if interval2 >= new_max {
            return INVALID_STATION;
        }
        new_max -= interval2;
        if begin > begin2 {
            std::mem::swap(&mut begin, &mut begin2);
            std::mem::swap(&mut end, &mut end2);
            std::mem::swap(&mut interval, &mut interval2);
        }
        let _ = (end, end2);
        let rand = random_range(new_max);
        let it3 = if rand < begin {
            self.upper_bound(rand)
        } else if rand < begin2.wrapping_sub(interval) {
            self.upper_bound(rand.wrapping_add(interval))
        } else {
            self.upper_bound(rand.wrapping_add(interval).wrapping_add(interval2))
        };
        assert!(it3 < self.shares.len() && self.shares[it3].key <= self.unrestricted);
        self.shares[it3].via
    }
}

/// `FlowStatMap`: the flow statistics of a station by origin station, sorted by origin. Each statistic is boxed so
/// that references to it stay valid while other origins are added or removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowStatMap {
    pub entries: Vec<(u16, Box<FlowStat>)>,
}

impl FlowStatMap {
    fn position(&self, origin: u16) -> Result<usize, usize> {
        self.entries.binary_search_by(|(o, _)| o.cmp(&origin))
    }

    pub fn get(&self, origin: u16) -> Option<&FlowStat> {
        self.position(origin).ok().map(|i| &*self.entries[i].1)
    }

    pub fn get_mut(&mut self, origin: u16) -> Option<&mut FlowStat> {
        self.position(origin).ok().map(|i| &mut *self.entries[i].1)
    }

    /// `std::map::emplace`: insert a statistic unless the origin has one; the statistic of the origin.
    pub fn emplace(&mut self, origin: u16, fs: FlowStat) -> &mut FlowStat {
        let i = match self.position(origin) {
            Ok(i) => i,
            Err(i) => {
                self.entries.insert(i, (origin, Box::new(fs)));
                i
            }
        };
        &mut self.entries[i].1
    }

    /// `std::map::insert_or_assign`.
    pub fn insert_or_assign(&mut self, origin: u16, fs: FlowStat) {
        match self.position(origin) {
            Ok(i) => *self.entries[i].1 = fs,
            Err(i) => self.entries.insert(i, (origin, Box::new(fs))),
        }
    }

    pub fn erase(&mut self, origin: u16) {
        if let Ok(i) = self.position(origin) {
            self.entries.remove(i);
        }
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut FlowStat> {
        self.entries.iter_mut().map(|(_, fs)| &mut **fs)
    }

    /// `FlowStatMap::AddFlow`.
    pub fn add_flow(&mut self, origin: u16, via: u16, flow: u32) {
        match self.get_mut(origin) {
            None => {
                self.emplace(origin, FlowStat::new(via, flow, false));
            }
            Some(fs) => {
                fs.change_share(via, flow as i32);
                assert!(!fs.shares.is_empty());
            }
        }
    }

    /// `FlowStatMap::PassOnFlow`: pass on flow marked for local consumption.
    pub fn pass_on_flow(&mut self, origin: u16, via: u16, flow: u32) {
        match self.get_mut(origin) {
            None => {
                let mut fs = FlowStat::new(via, flow, false);
                fs.append_share(INVALID_STATION, flow, false);
                self.emplace(origin, fs);
            }
            Some(fs) => {
                fs.change_share(via, flow as i32);
                fs.change_share(INVALID_STATION, flow as i32);
                assert!(!fs.shares.is_empty());
            }
        }
    }

    /// `FlowStatMap::FinalizeLocalConsumption`: remove the local consumption shares marked as invalid.
    pub fn finalize_local_consumption(&mut self, self_station: u16) {
        for fs in self.values_mut() {
            let mut local = fs.get_share(INVALID_STATION);
            if local > i32::MAX as u32 {
                fs.change_share(self_station, -i32::MAX);
                fs.change_share(INVALID_STATION, -i32::MAX);
                local -= i32::MAX as u32;
            }
            fs.change_share(self_station, (local as i32).wrapping_neg());
            fs.change_share(INVALID_STATION, (local as i32).wrapping_neg());
            // With the local share used up there must be a share for some remote station.
            assert!(!fs.shares.is_empty());
        }
    }

    /// `FlowStatMap::DeleteFlows`: delete the flows via a station; the origins whose flows became empty.
    pub fn delete_flows(&mut self, via: u16) -> Vec<u16> {
        let mut ret = Vec::new();
        self.entries.retain_mut(|(origin, fs)| {
            fs.change_share(via, i32::MIN);
            if fs.shares.is_empty() {
                ret.push(*origin);
                false
            } else {
                true
            }
        });
        ret
    }

    /// `FlowStatMap::RestrictFlows`.
    pub fn restrict_flows(&mut self, via: u16) {
        for fs in self.values_mut() {
            fs.restrict_share(via);
        }
    }

    /// `FlowStatMap::ReleaseFlows`.
    pub fn release_flows(&mut self, via: u16) {
        for fs in self.values_mut() {
            fs.release_share(via);
        }
    }

    /// `FlowStatMap::GetFlow`: the sum of all flows.
    pub fn get_flow(&self) -> u32 {
        self.entries.iter().fold(0u32, |a, (_, fs)| a.wrapping_add(fs.last_key()))
    }

    /// `FlowStatMap::GetFlowVia`.
    pub fn get_flow_via(&self, via: u16) -> u32 {
        self.entries.iter().fold(0u32, |a, (_, fs)| a.wrapping_add(fs.get_share(via)))
    }

    /// `FlowStatMap::GetFlowFrom`.
    pub fn get_flow_from(&self, from: u16) -> u32 {
        self.get(from).map_or(0, |fs| fs.last_key())
    }

    /// `FlowStatMap::GetFlowFromVia`.
    pub fn get_flow_from_via(&self, from: u16, via: u16) -> u32 {
        self.get(from).map_or(0, |fs| fs.get_share(via))
    }

    /// `insert(other.begin(), other.end())`: add the statistics of origins not present yet.
    pub fn insert_missing(&mut self, other: FlowStatMap) {
        for (origin, fs) in other.entries {
            if let Err(p) = self.position(origin) {
                self.entries.insert(p, (origin, fs));
            }
        }
    }
}

/// The C ABI of the flows. A `FlowStat *` points to a boxed statistic of a map (stable until its origin is
/// erased) or to one made by `rttd_fs_clone`; a `FlowStatMap *` comes from `rttd_fsm_new`/`rttd_fsm_clone`.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_flows_init(random: *mut Randomizer) {
        unsafe { RANDOM = random };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_clone(fs: *const FlowStat) -> *mut FlowStat {
        Box::into_raw(Box::new(unsafe { (*fs).clone() }))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_free(fs: *mut FlowStat) {
        if !fs.is_null() {
            drop(unsafe { Box::from_raw(fs) });
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_shares(fs: *const FlowStat, len: *mut usize) -> *const Share {
        let fs = unsafe { &*fs };
        unsafe { *len = fs.shares.len() };
        fs.shares.as_ptr()
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_unrestricted(fs: *const FlowStat) -> u32 {
        unsafe { (*fs).unrestricted }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_get_share(fs: *const FlowStat, st: u16) -> u32 {
        unsafe { (*fs).get_share(st) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_append_share(fs: *mut FlowStat, st: u16, flow: u32, restricted: bool) {
        unsafe { (*fs).append_share(st, flow, restricted) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_change_share(fs: *mut FlowStat, st: u16, flow: i32) {
        unsafe { (*fs).change_share(st, flow) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_restrict_share(fs: *mut FlowStat, st: u16) {
        unsafe { (*fs).restrict_share(st) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_release_share(fs: *mut FlowStat, st: u16) {
        unsafe { (*fs).release_share(st) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_scale_to_monthly(fs: *mut FlowStat, runtime: u32) {
        unsafe { (*fs).scale_to_monthly(runtime) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_invalidate(fs: *mut FlowStat) {
        unsafe { (*fs).invalidate() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_swap_shares(a: *mut FlowStat, b: *mut FlowStat) {
        unsafe { std::ptr::swap(a, b) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_get_via(fs: *const FlowStat) -> u16 {
        unsafe { (*fs).get_via() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_get_via_with_restricted(fs: *const FlowStat, restricted: *mut bool) -> u16 {
        let (via, r) = unsafe { (*fs).get_via_with_restricted() };
        unsafe { *restricted = r };
        via
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fs_get_via_excluding(fs: *const FlowStat, excluded: u16, excluded2: u16) -> u16 {
        unsafe { (*fs).get_via_excluding(excluded, excluded2) }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_fsm_new() -> *mut FlowStatMap {
        Box::into_raw(Box::default())
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_clone(m: *const FlowStatMap) -> *mut FlowStatMap {
        Box::into_raw(Box::new(unsafe { (*m).clone() }))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_free(m: *mut FlowStatMap) {
        if !m.is_null() {
            drop(unsafe { Box::from_raw(m) });
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_assign(m: *mut FlowStatMap, other: *const FlowStatMap) {
        unsafe { (*m).clone_from(&*other) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_size(m: *const FlowStatMap) -> usize {
        unsafe { (*m).entries.len() }
    }

    /// The `i`-th statistic in origin order, its origin in `origin`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_at(m: *mut FlowStatMap, i: usize, origin: *mut u16) -> *mut FlowStat {
        let e = unsafe { &mut (&mut (*m).entries)[i] };
        unsafe { *origin = e.0 };
        &mut *e.1
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_find(m: *mut FlowStatMap, origin: u16) -> *mut FlowStat {
        match unsafe { (*m).get_mut(origin) } {
            Some(fs) => fs,
            None => std::ptr::null_mut(),
        }
    }

    /// Insert `FlowStat(via, flow, restricted)` for an origin without one (`std::map::emplace`).
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_emplace(m: *mut FlowStatMap, origin: u16, via: u16, flow: u32, restricted: bool) -> *mut FlowStat {
        let m = unsafe { &mut *m };
        if m.get(origin).is_some() {
            return m.get_mut(origin).expect("origin");
        }
        m.emplace(origin, FlowStat::new(via, flow, restricted))
    }

    /// Set the statistic of an origin to the given shares (`insert_or_assign`).
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_assign_shares(m: *mut FlowStatMap, origin: u16, unrestricted: u32, keys: *const u32, vias: *const u16, count: usize) {
        let (keys, vias) = unsafe { (std::slice::from_raw_parts(keys, count), std::slice::from_raw_parts(vias, count)) };
        let shares = keys.iter().zip(vias).map(|(&key, &via)| Share { key, via }).collect();
        unsafe { (*m).insert_or_assign(origin, FlowStat { shares, unrestricted }) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_erase(m: *mut FlowStatMap, origin: u16) {
        unsafe { (*m).erase(origin) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_clear(m: *mut FlowStatMap) {
        unsafe { (*m).entries.clear() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_add_flow(m: *mut FlowStatMap, origin: u16, via: u16, flow: u32) {
        unsafe { (*m).add_flow(origin, via, flow) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_pass_on_flow(m: *mut FlowStatMap, origin: u16, via: u16, flow: u32) {
        unsafe { (*m).pass_on_flow(origin, via, flow) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_finalize_local_consumption(m: *mut FlowStatMap, self_station: u16) {
        unsafe { (*m).finalize_local_consumption(self_station) }
    }

    /// Delete the flows via a station; the origins whose flows became empty are passed to `erased`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_delete_flows(
        m: *mut FlowStatMap,
        via: u16,
        ctx: *mut std::ffi::c_void,
        erased: Option<unsafe extern "C" fn(ctx: *mut std::ffi::c_void, origin: u16)>,
    ) {
        for origin in unsafe { (*m).delete_flows(via) } {
            if let Some(f) = erased {
                unsafe { f(ctx, origin) };
            }
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_restrict_flows(m: *mut FlowStatMap, via: u16) {
        unsafe { (*m).restrict_flows(via) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_release_flows(m: *mut FlowStatMap, via: u16) {
        unsafe { (*m).release_flows(via) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_get_flow(m: *const FlowStatMap) -> u32 {
        unsafe { (*m).get_flow() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_get_flow_via(m: *const FlowStatMap, via: u16) -> u32 {
        unsafe { (*m).get_flow_via(via) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_get_flow_from(m: *const FlowStatMap, from: u16) -> u32 {
        unsafe { (*m).get_flow_from(from) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_get_flow_from_via(m: *const FlowStatMap, from: u16, via: u16) -> u32 {
        unsafe { (*m).get_flow_from_via(from, via) }
    }

    /// Add the statistics of `other` for origins not present yet, taking them (`other` is left empty).
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_fsm_insert_missing(m: *mut FlowStatMap, other: *mut FlowStatMap) {
        let other = std::mem::take(unsafe { &mut *other });
        unsafe { (*m).insert_missing(other) }
    }
}
