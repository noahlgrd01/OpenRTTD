/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! The airport state machines (`AirportFTAClass`, `src/airport.cpp`) and the movement of aircraft through them
//! (`src/aircraft_cmd.cpp`): moving to the next position, reserving and freeing the blocks of the airport, and
//! choosing a free terminal, helipad or landing runway. The state handlers stay in C++.

/// `AirportMovementStates` used here.
pub mod state {
    pub const TO_ALL: u8 = 0;
    pub const TERMGROUP: u8 = 255;
}

/// `AirportBlock` bits used here.
pub mod block {
    pub const RUNWAY_IN: u64 = 1 << 8;
    pub const NOTHING: u64 = 1 << 30;
    pub const ZEPPELINER: u64 = 1 << 62;
}

/// `MAX_TERMINALS`.
const MAX_TERMINALS: usize = 8;

/// The states heading for each terminal and helipad, with their block (`_airport_terminal_mapping`).
const TERMINAL_MAPPING: [(u8, u64); 11] =
    [(2, 1 << 0), (3, 1 << 1), (4, 1 << 2), (5, 1 << 3), (6, 1 << 4), (7, 1 << 5), (19, 1 << 22), (20, 1 << 23), (8, 1 << 6), (9, 1 << 7), (21, 1 << 24)];

/// One movement choice of a position; layout identical to `RttdAirportFtaEntry`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FtaEntry {
    pub blocks: u64,
    pub position: u8,
    pub next_position: u8,
    pub heading: u8,
}

/// A state machine: the choices of each position are consecutive entries.
#[derive(Debug)]
pub struct Fta {
    entries: Vec<FtaEntry>,
    /// Index of the first entry of each position, plus the end.
    start: Vec<usize>,
    /// End of the choices of the position of each entry.
    end: Vec<usize>,
    /// Number of terminal groups followed by the terminals of each group (`None`: heliports).
    terminals: Option<Vec<u8>>,
    num_helipads: u8,
}

/// Result of [`Fta::move_aircraft`].
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveResult {
    /// The aircraft is at a position for its state: the state handler runs.
    AtHeading = 0,
    /// The aircraft moved to the next position.
    Moved = 1,
    /// The next block is busy; the aircraft stops.
    Blocked = 2,
    /// No choice matches the state.
    Stuck = 3,
}

impl Fta {
    /// Build from the entries of all positions in order; `counts[p]` is the number of choices of position `p`.
    pub fn new(entries: Vec<FtaEntry>, counts: &[u8], terminals: Option<Vec<u8>>, num_helipads: u8) -> Self {
        let mut start = Vec::with_capacity(counts.len() + 1);
        let mut s = 0;
        for &c in counts {
            start.push(s);
            s += c as usize;
        }
        start.push(s);
        assert_eq!(s, entries.len());
        let end = (0..counts.len()).flat_map(|p| std::iter::repeat_n(start[p + 1], counts[p] as usize)).collect();
        Fta { entries, start, end, terminals, num_helipads }
    }

    fn head(&self, pos: u8) -> usize {
        self.start[pos as usize]
    }

    /// The heading of the first choice of a position (`layout[pos].heading`).
    pub fn heading(&self, pos: u8) -> u8 {
        self.entries[self.head(pos)].heading
    }

    /// The next position of the first choice of a position (`layout[pos].next_position`).
    pub fn next_position(&self, pos: u8) -> u8 {
        self.entries[self.head(pos)].next_position
    }

    /// `num_helipads`.
    pub fn num_helipads(&self) -> u8 {
        self.num_helipads
    }

    /// `AirportHasBlock` for the first choice of a position.
    pub fn has_block_at(&self, pos: u8, blocks: u64) -> bool {
        self.has_block(pos, self.head(pos), blocks)
    }

    /// Index of the next choice of the same position, if any.
    fn next(&self, idx: usize) -> Option<usize> {
        (idx + 1 < self.end[idx]).then_some(idx + 1)
    }

    fn blocks_at(&self, pos: u8) -> u64 {
        self.entries[self.head(pos)].blocks
    }

    /// `AirportClearBlock`: free the block left behind when entering another block.
    pub fn clear_block(&self, previous_pos: u8, pos: u8, blocks: &mut u64) {
        let prev = self.blocks_at(previous_pos);
        if prev != self.blocks_at(pos) {
            if *blocks & block::ZEPPELINER != 0 && prev == block::RUNWAY_IN {
                return;
            }
            *blocks &= !prev;
        }
    }

    /// `AirportHasBlock`: whether the blocks ahead of choice `cur` are busy (the aircraft must stop then).
    pub fn has_block(&self, pos: u8, cur: usize, blocks: u64) -> bool {
        let c = &self.entries[cur];
        let next = &self.entries[self.head(c.next_position)];
        if self.blocks_at(c.position) != next.blocks {
            let mut b = next.blocks;
            if cur != self.head(pos) && c.blocks != block::NOTHING {
                b |= c.blocks;
            }
            if blocks & b != 0 {
                return true;
            }
        }
        false
    }

    /// `AirportSetBlocks`: reserve the blocks ahead of choice `cur`; false when they are busy.
    pub fn set_blocks(&self, pos: u8, cur: usize, blocks: &mut u64) -> bool {
        let c = &self.entries[cur];
        let next = &self.entries[self.head(c.next_position)];
        let here = self.blocks_at(c.position);
        if here & next.blocks != next.blocks {
            let mut b = next.blocks;
            /* Add the blocks of the first further choice with the same heading. */
            let mut other = if cur == self.head(pos) { self.next(cur) } else { Some(cur) };
            while let Some(o) = other {
                let e = &self.entries[o];
                if e.heading == c.heading && e.blocks != 0 {
                    b |= e.blocks;
                    break;
                }
                other = self.next(o);
            }
            /* The block of the next position was set by the aircraft before. */
            if c.blocks == next.blocks {
                b ^= next.blocks;
            }
            if *blocks & b != 0 {
                return false;
            }
            if next.blocks != block::NOTHING {
                *blocks |= b;
            }
        }
        true
    }

    /// `AirportMove` without the state handlers.
    pub fn move_aircraft(&self, pos: &mut u8, previous_pos: &mut u8, state: u8, blocks: &mut u64) -> MoveResult {
        let head = self.head(*pos);
        if self.entries[head].heading == state {
            return MoveResult::AtHeading;
        }
        *previous_pos = *pos;

        let mut cur = Some(head);
        if self.next(head).is_none() {
            /* Only one choice. */
            return self.take(*pos, head, pos, blocks);
        }
        while let Some(c) = cur {
            let e = &self.entries[c];
            if state == e.heading || e.heading == state::TO_ALL {
                return self.take(*pos, c, pos, blocks);
            }
            cur = self.next(c);
        }
        MoveResult::Stuck
    }

    fn take(&self, at: u8, cur: usize, pos: &mut u8, blocks: &mut u64) -> MoveResult {
        if self.set_blocks(at, cur, blocks) {
            *pos = self.entries[cur].next_position;
            MoveResult::Moved
        } else {
            MoveResult::Blocked
        }
    }

    /// `FreeTerminal`: occupy the first free terminal or helipad in `i..last`.
    fn free_terminal(state: &mut u8, blocks: &mut u64, i: usize, last: usize) -> bool {
        assert!(last <= TERMINAL_MAPPING.len());
        for &(s, b) in &TERMINAL_MAPPING[i.min(last)..last] {
            if *blocks & b == 0 {
                *state = s;
                *blocks |= b;
                return true;
            }
        }
        false
    }

    fn terminals(&self) -> &[u8] {
        self.terminals.as_deref().expect("airport without terminals")
    }

    /// `AirportFindFreeTerminal`: the first free terminal of the first free terminal group.
    pub fn find_free_terminal(&self, pos: u8, state: &mut u8, blocks: &mut u64) -> bool {
        let t = self.terminals();
        if t[0] > 1 {
            let mut temp = self.next(self.head(pos));
            while let Some(idx) = temp {
                let e = &self.entries[idx];
                if e.heading != state::TERMGROUP {
                    /* The groups are exhausted. */
                    return false;
                }
                if *blocks & e.blocks == 0 {
                    let target_group = e.next_position as usize + 1;
                    let group_start: usize = t[1..target_group].iter().map(|&n| n as usize).sum();
                    let group_end = group_start + t[target_group] as usize;
                    if Self::free_terminal(state, blocks, group_start, group_end) {
                        return true;
                    }
                }
                temp = self.next(idx);
            }
        }
        let num: usize = t[1..=t[0] as usize].iter().map(|&n| n as usize).sum();
        Self::free_terminal(state, blocks, 0, num)
    }

    /// `AirportFindFreeHelipad`.
    pub fn find_free_helipad(&self, pos: u8, state: &mut u8, blocks: &mut u64) -> bool {
        if self.num_helipads == 0 {
            return self.find_free_terminal(pos, state, blocks);
        }
        Self::free_terminal(state, blocks, MAX_TERMINALS, self.num_helipads as usize + MAX_TERMINALS)
    }

    /// The landing part of `AircraftEventHandler_Flying`: take the first free runway of the choices of `pos`
    /// heading for `landing`, moving there and occupying its block.
    pub fn choose_landing(&self, pos: &mut u8, landing: u8, blocks: &mut u64) -> bool {
        let mut cur = self.next(self.head(*pos));
        while let Some(c) = cur {
            let e = &self.entries[c];
            if e.heading == landing && !self.has_block(*pos, c, *blocks) {
                *pos = e.next_position;
                *blocks |= self.blocks_at(*pos);
                return true;
            }
            cur = self.next(c);
        }
        false
    }
}

pub mod ffi {
    use super::*;

    /// # Safety
    /// `entries` must hold the sum of the `n` `counts`; `terminals` is null or holds `terminals[0] + 1` values.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_fta_new(entries: *const FtaEntry, counts: *const u8, n: usize, terminals: *const u8, num_helipads: u8) -> *mut Fta {
        unsafe {
            let counts = std::slice::from_raw_parts(counts, n);
            let total: usize = counts.iter().map(|&c| c as usize).sum();
            let entries = std::slice::from_raw_parts(entries, total).to_vec();
            let terminals = (!terminals.is_null()).then(|| std::slice::from_raw_parts(terminals, *terminals as usize + 1).to_vec());
            Box::into_raw(Box::new(Fta::new(entries, counts, terminals, num_helipads)))
        }
    }

    /// # Safety
    /// `f` must come from [`rttd_airport_fta_new`].
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_fta_delete(f: *mut Fta) {
        if !f.is_null() {
            drop(unsafe { Box::from_raw(f) });
        }
    }

    /// # Safety
    /// The pointers must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_move(f: *const Fta, pos: *mut u8, previous_pos: *mut u8, state: u8, blocks: *mut u64) -> u8 {
        unsafe { (*f).move_aircraft(&mut *pos, &mut *previous_pos, state, &mut *blocks) as u8 }
    }

    /// # Safety
    /// The pointers must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_clear_block(f: *const Fta, previous_pos: u8, pos: u8, blocks: *mut u64) {
        unsafe { (*f).clear_block(previous_pos, pos, &mut *blocks) }
    }

    /// Whether the blocks ahead of the first choice of `pos` are busy.
    ///
    /// # Safety
    /// `f` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_has_block(f: *const Fta, pos: u8, blocks: u64) -> bool {
        unsafe { (*f).has_block(pos, (*f).head(pos), blocks) }
    }

    /// # Safety
    /// The pointers must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_find_free_terminal(f: *const Fta, pos: u8, helipad: bool, state: *mut u8, blocks: *mut u64) -> bool {
        unsafe { if helipad { (*f).find_free_helipad(pos, &mut *state, &mut *blocks) } else { (*f).find_free_terminal(pos, &mut *state, &mut *blocks) } }
    }

    /// # Safety
    /// The pointers must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_airport_choose_landing(f: *const Fta, pos: *mut u8, landing: u8, blocks: *mut u64) -> bool {
        unsafe { (*f).choose_landing(&mut *pos, landing, &mut *blocks) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(position: u8, heading: u8, blocks: u64, next_position: u8) -> FtaEntry {
        FtaEntry { blocks, position, next_position, heading }
    }

    #[test]
    fn terminals_and_blocks() {
        /* 0: hangar -> 1; 1: termgroup choices; 2: terminal area. */
        let entries =
            vec![e(0, 1, block::NOTHING, 1), e(1, 0, 1 << 13, 2), e(1, state::TERMGROUP, 1 << 14, 0), e(1, state::TERMGROUP, 1 << 15, 1), e(2, 2, 1 << 0, 1)];
        let fta = Fta::new(entries, &[1, 3, 1], Some(vec![2, 2, 3]), 0);
        let mut blocks = 1 << 14 | 1 << 0;
        let mut st = 0;
        /* Group 1 is blocked, group 2 starts at terminal 3. */
        assert!(fta.find_free_terminal(1, &mut st, &mut blocks));
        assert_eq!(st, 4);
        assert_ne!(blocks & 1 << 2, 0);

        let (mut pos, mut prev) = (0u8, 0u8);
        let mut blocks = 0;
        assert_eq!(fta.move_aircraft(&mut pos, &mut prev, 2, &mut blocks), MoveResult::Moved);
        assert_eq!((pos, prev), (1, 0));
        assert_eq!(blocks, 1 << 13);
        fta.clear_block(prev, pos, &mut blocks);
        assert_eq!(blocks, 1 << 13);
        assert_eq!(fta.move_aircraft(&mut pos, &mut prev, 1, &mut blocks), MoveResult::Moved);
        assert_eq!(pos, 2);
    }
}
