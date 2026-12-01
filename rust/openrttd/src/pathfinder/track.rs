/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Tracks, track directions and diagonal directions (`src/track_func.h`, `src/table/track_data.h`,
//! `src/direction_func.h`), as plain bit sets: `TrackBits` in the low 6 bits of a `u8`, `TrackdirBits` in a `u16`
//! (bits 0..5 and 8..13).

/// `DiagDirection` values.
pub mod diagdir {
    pub const NE: u8 = 0;
    pub const SE: u8 = 1;
    pub const SW: u8 = 2;
    pub const NW: u8 = 3;
    pub const INVALID: u8 = 0xFF;
}

/// `Track` values.
pub mod track_index {
    pub const X: u8 = 0;
    pub const Y: u8 = 1;
    pub const UPPER: u8 = 2;
    pub const LOWER: u8 = 3;
    pub const LEFT: u8 = 4;
    pub const RIGHT: u8 = 5;
}

/// `TRACK_BIT_ALL`.
pub const TRACK_BIT_ALL: u8 = 0x3F;

/// `TrackdirToExitdir`.
pub const TRACKDIR_TO_EXITDIR: [u8; 14] = [0, 1, 0, 1, 2, 1, 0, 0, 2, 3, 3, 2, 3, 0];

/// `DiagdirReachesTrackdirs`: the trackdirs that can be used when entering a tile in each direction.
pub const EXITDIR_REACHES_TRACKDIRS: [u16; 4] = [1 << 0 | 1 << 3 | 1 << 12, 1 << 1 | 1 << 4 | 1 << 2, 1 << 8 | 1 << 10 | 1 << 5, 1 << 9 | 1 << 13 | 1 << 11];

/// `_track_crosses_trackdirs` by track.
const TRACK_CROSSES_TRACKDIRS: [u16; 6] = [
    1 << 1 | 1 << 9,
    1 << 0 | 1 << 8,
    1 << 13 | 1 << 5 | 1 << 12 | 1 << 4,
    1 << 13 | 1 << 5 | 1 << 12 | 1 << 4,
    1 << 10 | 1 << 2 | 1 << 11 | 1 << 3,
    1 << 10 | 1 << 2 | 1 << 11 | 1 << 3,
];

/// `NextTrackdir`.
pub const NEXT_TRACKDIR: [u8; 14] = [0, 1, 3, 2, 5, 4, 0xFF, 0xFF, 8, 9, 11, 10, 13, 12];

/// `TrackdirCrossesTrackdirs`: the trackdirs making a 90 degree turn with `td`.
pub fn crosses_trackdirs(td: u8) -> u16 {
    TRACK_CROSSES_TRACKDIRS[(td & 7) as usize]
}

/// `TrackBitsToTrackdirBits`.
#[inline]
pub fn track_bits_to_trackdir_bits(bits: u8) -> u16 {
    bits as u16 | (bits as u16) << 8
}

/// `TrackdirBitsToTrackBits`.
#[inline]
pub fn trackdir_bits_to_track_bits(bits: u16) -> u8 {
    ((bits | bits >> 8) & TRACK_BIT_ALL as u16) as u8
}

/// `ReverseDiagDir`.
#[inline]
pub fn reverse_diagdir(d: u8) -> u8 {
    d ^ 2
}

/// `DiagDirToDiagTrack` (also `AxisToTrack` with the axis of the direction).
#[inline]
pub fn diagdir_to_diag_track(d: u8) -> u8 {
    d & 1
}

/// `TrackdirToExitdir`.
#[inline]
pub fn trackdir_to_exitdir(td: u8) -> u8 {
    TRACKDIR_TO_EXITDIR[td as usize]
}

/// The set bits of a `TrackdirBits`, lowest first, like the C++ iteration.
pub fn trackdirs(bits: u16) -> impl Iterator<Item = u8> {
    (0..16u8).filter(move |i| bits & (1 << i) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        assert_eq!(track_bits_to_trackdir_bits(0b100001), 0b0010_0001_0010_0001);
        assert_eq!(trackdir_bits_to_track_bits(1 << 13 | 1 << 2), 0b100100);
        /* Every trackdir reached from a direction leaves the tile away from the entry. */
        for (d, bits) in EXITDIR_REACHES_TRACKDIRS.iter().enumerate() {
            for td in trackdirs(*bits) {
                assert_ne!(trackdir_to_exitdir(td), reverse_diagdir(d as u8));
            }
        }
        assert_eq!(trackdirs(0b1000_0000_0000_0101).collect::<Vec<_>>(), [0, 2, 15]);
    }
}
