/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the parts of `FlowStat` and `FlowStatMap` (`src/station_cmd.cpp`) used while planning flows.

use std::collections::BTreeMap;

/// `StationID::Invalid()`: the share consumed locally.
pub const INVALID_STATION: u16 = u16::MAX;

/// `FlowStat`: the shares of flow sent via other stations (cumulative keys) and the limit of the unrestricted ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowStat {
    pub shares: BTreeMap<u32, u16>,
    pub unrestricted: u32,
}

impl FlowStat {
    /// `FlowStat(st, flow)`.
    pub fn new(st: u16, flow: u32) -> Self {
        debug_assert!(flow > 0);
        FlowStat { shares: BTreeMap::from([(flow, st)]), unrestricted: flow }
    }

    fn last_key(&self) -> u32 {
        *self.shares.keys().next_back().expect("non-empty shares")
    }

    /// `FlowStat::AppendShare` (unrestricted).
    pub fn append_share(&mut self, st: u16, flow: u32) {
        debug_assert!(flow > 0);
        let key = self.last_key().wrapping_add(flow);
        self.shares.insert(key, st);
        self.unrestricted = self.unrestricted.wrapping_add(flow);
    }

    /// `FlowStat::GetShare`.
    pub fn get_share(&self, st: u16) -> u32 {
        let mut prev = 0u32;
        for (&k, &v) in &self.shares {
            if v == st {
                return k.wrapping_sub(prev);
            }
            prev = k;
        }
        0
    }

    /// `FlowStat::ChangeShare`.
    pub fn change_share(&mut self, st: u16, mut flow: i32) {
        debug_assert!(!self.shares.is_empty());
        let mut removed: u32 = 0;
        let mut added: u32 = 0;
        let mut last: u32 = 0;
        let mut new_shares = BTreeMap::new();
        for (&k, &v) in &self.shares {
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
            new_shares.insert(k.wrapping_add(added).wrapping_sub(removed), v);
            last = k;
        }
        if flow > 0 {
            new_shares.insert(last.wrapping_add(flow as u32), st);
            if self.unrestricted < last {
                // On the old shares, as in C++: only the limit of the unrestricted shares is kept from it.
                self.release_share(st);
            } else {
                self.unrestricted = self.unrestricted.wrapping_add(flow as u32);
            }
        }
        self.shares = new_shares;
    }

    /// `FlowStat::ReleaseShare`.
    pub fn release_share(&mut self, st: u16) {
        debug_assert!(!self.shares.is_empty());
        let mut flow: u32 = 0;
        let mut next_share: u32 = 0;
        let mut found = false;
        for (&k, &v) in self.shares.iter().rev() {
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
        let mut new_shares = BTreeMap::new();
        new_shares.insert(flow, st);
        for (&k, &v) in &self.shares {
            if v != st {
                new_shares.insert(flow.wrapping_add(k), v);
            } else {
                flow = 0;
            }
        }
        self.shares = new_shares;
    }

    /// `FlowStat::ScaleToMonthly`.
    pub fn scale_to_monthly(&mut self, runtime: u32) {
        assert!(runtime > 0);
        let mut new_shares = BTreeMap::new();
        let mut share: u32 = 0;
        for (&k, &v) in &self.shares {
            share = share.wrapping_add(1).max(k.wrapping_mul(30) / runtime);
            new_shares.insert(share, v);
            if self.unrestricted == k {
                self.unrestricted = share;
            }
        }
        self.shares = new_shares;
    }
}

/// `FlowStatMap`: flow statistics by origin station.
pub type FlowStatMap = BTreeMap<u16, FlowStat>;

/// `FlowStatMap::AddFlow`.
pub fn add_flow(map: &mut FlowStatMap, origin: u16, via: u16, flow: u32) {
    match map.get_mut(&origin) {
        None => {
            map.insert(origin, FlowStat::new(via, flow));
        }
        Some(fs) => {
            fs.change_share(via, flow as i32);
            debug_assert!(!fs.shares.is_empty());
        }
    }
}

/// `FlowStatMap::PassOnFlow`: pass on flow marked for local consumption.
pub fn pass_on_flow(map: &mut FlowStatMap, origin: u16, via: u16, flow: u32) {
    match map.get_mut(&origin) {
        None => {
            let mut fs = FlowStat::new(via, flow);
            fs.append_share(INVALID_STATION, flow);
            map.insert(origin, fs);
        }
        Some(fs) => {
            fs.change_share(via, flow as i32);
            fs.change_share(INVALID_STATION, flow as i32);
            debug_assert!(!fs.shares.is_empty());
        }
    }
}

/// `FlowStatMap::FinalizeLocalConsumption`: remove the local consumption shares marked as invalid.
pub fn finalize_local_consumption(map: &mut FlowStatMap, self_station: u16) {
    for fs in map.values_mut() {
        let mut local = fs.get_share(INVALID_STATION);
        if local > i32::MAX as u32 {
            fs.change_share(self_station, -i32::MAX);
            fs.change_share(INVALID_STATION, -i32::MAX);
            local -= i32::MAX as u32;
        }
        fs.change_share(self_station, (local as i32).wrapping_neg());
        fs.change_share(INVALID_STATION, (local as i32).wrapping_neg());
        // With the local share used up there must be a share for some remote station.
        debug_assert!(!fs.shares.is_empty());
    }
}
