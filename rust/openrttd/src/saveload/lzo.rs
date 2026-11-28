/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! LZO1X block codec used by "OTTD" (LZO compressed) savegames.
//!
//! Clean implementation of the LZO1X stream format, written for OpenRTTD so that no C library is
//! needed. The decoder accepts every valid LZO1X stream (as written by `lzo1x_1_compress` in older
//! OpenTTD versions); the encoder emits a valid LZO1X stream using M2, M3 and M4 matches,
//! which `lzo1x_decompress_safe` decodes.

/// Errors reported by the decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LzoError {
    InputOverrun,
    OutputOverrun,
    LookbehindOverrun,
    /// Data after the end-of-stream marker.
    InputNotConsumed,
}

const M2_MAX_OFFSET: usize = 0x0800;
const M3_MAX_OFFSET: usize = 0x4000;
const M4_MAX_OFFSET: usize = 0xBFFF;

/// The Adler-32 variant used by liblzo: `lzo_adler32(adler, ...)`, callers pass 0 as initial value.
pub fn lzo_adler32(adler: u32, data: &[u8]) -> u32 {
    const BASE: u32 = 65521;
    let mut s1 = adler & 0xFFFF;
    let mut s2 = adler >> 16;
    for chunk in data.chunks(5552) {
        for &b in chunk {
            s1 += b as u32;
            s2 += s1;
        }
        s1 %= BASE;
        s2 %= BASE;
    }
    (s2 << 16) | s1
}

struct Input<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Input<'_> {
    fn byte(&mut self) -> Result<usize, LzoError> {
        let b = *self.data.get(self.pos).ok_or(LzoError::InputOverrun)?;
        self.pos += 1;
        Ok(b as usize)
    }

    /// Read an extended length: a run of zero bytes each worth 255, then a non-zero byte.
    fn ext_len(&mut self, base: usize) -> Result<usize, LzoError> {
        let mut t = 0usize;
        loop {
            let b = self.byte()?;
            if b != 0 {
                return Ok(t + base + b);
            }
            t += 255;
        }
    }
}

struct Output<'a> {
    data: &'a mut [u8],
    pos: usize,
}

impl Output<'_> {
    fn literals(&mut self, input: &mut Input, n: usize) -> Result<(), LzoError> {
        let src = input.data.get(input.pos..input.pos + n).ok_or(LzoError::InputOverrun)?;
        let dst = self.data.get_mut(self.pos..self.pos + n).ok_or(LzoError::OutputOverrun)?;
        dst.copy_from_slice(src);
        input.pos += n;
        self.pos += n;
        Ok(())
    }

    /// Copy `n` bytes from `dist` bytes back; overlapping copies repeat the pattern.
    fn copy_match(&mut self, dist: usize, n: usize) -> Result<(), LzoError> {
        if dist == 0 || dist > self.pos {
            return Err(LzoError::LookbehindOverrun);
        }
        if self.pos + n > self.data.len() {
            return Err(LzoError::OutputOverrun);
        }
        let start = self.pos - dist;
        for i in 0..n {
            self.data[self.pos + i] = self.data[start + i];
        }
        self.pos += n;
        Ok(())
    }
}

/// Decompress one LZO1X block (`lzo1x_decompress_safe`). Returns the number of bytes written to `out`.
pub fn decompress(src: &[u8], out: &mut [u8]) -> Result<usize, LzoError> {
    let mut ip = Input { data: src, pos: 0 };
    let mut op = Output { data: out, pos: 0 };

    // Decoder states, mirroring the labels of the reference decoder.
    enum State {
        /// Top of the outer loop: literal run or match.
        Top,
        /// Just after a literal run of 4 or more bytes.
        FirstLiteralRun,
        /// Inside the match loop with instruction `t`.
        Match(usize),
        /// Copy `t` (1..=3) trailing literals, then decode a match.
        MatchNext(usize),
    }

    let mut state = State::Top;
    if src.first().is_some_and(|&b| b > 17) {
        let t = ip.byte()? - 17;
        if t < 4 {
            state = State::MatchNext(t);
        } else {
            op.literals(&mut ip, t)?;
            state = State::FirstLiteralRun;
        }
    }

    loop {
        state = match state {
            State::Top => {
                let mut t = ip.byte()?;
                if t >= 16 {
                    State::Match(t)
                } else {
                    if t == 0 {
                        t = ip.ext_len(15)?;
                    }
                    op.literals(&mut ip, t + 3)?;
                    State::FirstLiteralRun
                }
            }
            State::FirstLiteralRun => {
                let t = ip.byte()?;
                if t >= 16 {
                    State::Match(t)
                } else {
                    let dist = 1 + M2_MAX_OFFSET + (t >> 2) + (ip.byte()? << 2);
                    op.copy_match(dist, 3)?;
                    trailing(&ip)
                }
            }
            State::MatchNext(t) => {
                op.literals(&mut ip, t)?;
                State::Match(ip.byte()?)
            }
            State::Match(t) => {
                if t >= 64 {
                    // M2: length 3..8, distance up to 0x800.
                    let dist = 1 + ((t >> 2) & 7) + (ip.byte()? << 3);
                    op.copy_match(dist, (t >> 5) + 1)?;
                } else if t >= 32 {
                    // M3: distance up to 0x4000.
                    let mut len = t & 31;
                    if len == 0 {
                        len = ip.ext_len(31)?;
                    }
                    let b0 = ip.byte()?;
                    let b1 = ip.byte()?;
                    op.copy_match(1 + (b0 >> 2) + (b1 << 6), len + 2)?;
                } else if t >= 16 {
                    // M4: distance 0x4000..0xBFFF, or end of stream.
                    let mut len = t & 7;
                    if len == 0 {
                        len = ip.ext_len(7)?;
                    }
                    let b0 = ip.byte()?;
                    let b1 = ip.byte()?;
                    let dist = ((t & 8) << 11) + (b0 >> 2) + (b1 << 6);
                    if dist == 0 {
                        return if ip.pos == src.len() { Ok(op.pos) } else { Err(LzoError::InputNotConsumed) };
                    }
                    op.copy_match(dist + 0x4000, len + 2)?;
                } else {
                    // M1: 2 bytes, distance up to 0x400.
                    let dist = 1 + (t >> 2) + (ip.byte()? << 2);
                    op.copy_match(dist, 2)?;
                }
                trailing(&ip)
            }
        };
    }

    /// After a match: the low 2 bits of the second to last instruction byte give the trailing literals.
    fn trailing(ip: &Input) -> State {
        match ip.data[ip.pos - 2] & 3 {
            0 => State::Top,
            t => State::MatchNext(t as usize),
        }
    }
}

/// Worst case size of the compressed form of `len` bytes.
pub const fn compress_bound(len: usize) -> usize {
    len + len / 16 + 64 + 3
}

fn push_ext(out: &mut Vec<u8>, mut rem: usize) {
    while rem > 255 {
        out.push(0);
        rem -= 255;
    }
    out.push(rem as u8);
}

/// Encode the literals `lit` that follow the instruction ending at `last_instr` (or the stream start).
fn emit_literals(out: &mut Vec<u8>, lit: &[u8], last_instr: Option<usize>) {
    let n = lit.len();
    if n == 0 {
        return;
    }
    match last_instr {
        // Up to 3 literals ride in the low bits of the previous match.
        Some(pos) if n <= 3 => out[pos] |= n as u8,
        // At stream start, a first byte above 17 encodes the literal count directly.
        None if n <= 238 => out.push((n + 17) as u8),
        _ => {
            if n <= 18 {
                out.push((n - 3) as u8);
            } else {
                out.push(0);
                push_ext(out, n - 18);
            }
        }
    }
    out.extend_from_slice(lit);
}

/// Encode a match; returns the index of the byte carrying the trailing literal count.
fn emit_match(out: &mut Vec<u8>, dist: usize, len: usize) -> usize {
    debug_assert!(len >= 3 && (1..=M4_MAX_OFFSET).contains(&dist));
    if len <= 8 && dist <= M2_MAX_OFFSET {
        let d = dist - 1;
        out.push((((len - 1) << 5) | ((d & 7) << 2)) as u8);
        out.push((d >> 3) as u8);
        return out.len() - 2;
    }
    let d = if dist <= M3_MAX_OFFSET {
        if len - 2 <= 31 {
            out.push(32 | (len - 2) as u8);
        } else {
            out.push(32);
            push_ext(out, len - 2 - 31);
        }
        dist - 1
    } else {
        let d = dist - 0x4000;
        let hi = ((d & 0x4000) >> 11) as u8;
        if len - 2 <= 7 {
            out.push(16 | hi | (len - 2) as u8);
        } else {
            out.push(16 | hi);
            push_ext(out, len - 2 - 7);
        }
        d & 0x3FFF
    };
    out.push(((d & 63) << 2) as u8);
    out.push((d >> 6) as u8);
    out.len() - 2
}

/// Compress one block into a valid LZO1X stream.
pub fn compress(src: &[u8]) -> Vec<u8> {
    const HASH_BITS: u32 = 14;
    const MIN_MATCH: usize = 3;
    let mut out = Vec::with_capacity(compress_bound(src.len()));
    let mut table = vec![usize::MAX; 1 << HASH_BITS];
    let hash = |p: usize| -> usize {
        let v = u32::from_le_bytes([src[p], src[p + 1], src[p + 2], 0]);
        (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    };

    let mut last_instr: Option<usize> = None;
    let mut lit_start = 0;
    let mut ip = 0;
    while ip + MIN_MATCH <= src.len() {
        let h = hash(ip);
        let cand = table[h];
        table[h] = ip;
        if cand != usize::MAX && ip - cand <= M4_MAX_OFFSET && src[cand..cand + MIN_MATCH] == src[ip..ip + MIN_MATCH] {
            let mut len = MIN_MATCH;
            while ip + len < src.len() && src[cand + len] == src[ip + len] {
                len += 1;
            }
            emit_literals(&mut out, &src[lit_start..ip], last_instr);
            last_instr = Some(emit_match(&mut out, ip - cand, len));
            ip += len;
            lit_start = ip;
        } else {
            ip += 1;
        }
    }
    emit_literals(&mut out, &src[lit_start..], last_instr);
    // End of stream marker: an M4 match with distance 0.
    out.extend_from_slice(&[0x11, 0x00, 0x00]);
    out
}

pub mod ffi {
    use std::slice;

    /// `lzo_adler32`.
    ///
    /// # Safety
    /// `buf` must be valid for `len` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lzo_adler32(adler: u32, buf: *const u8, len: usize) -> u32 {
        unsafe { super::lzo_adler32(adler, slice::from_raw_parts(buf, len)) }
    }

    /// Decompress a block; returns false on corrupt data. `*out_len` receives the decompressed size.
    ///
    /// # Safety
    /// `src` must be valid for `src_len` bytes and `out` for `out_cap` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lzo_decompress(src: *const u8, src_len: usize, out: *mut u8, out_cap: usize, out_len: *mut usize) -> bool {
        let (src, out) = unsafe { (slice::from_raw_parts(src, src_len), slice::from_raw_parts_mut(out, out_cap)) };
        match super::decompress(src, out) {
            Ok(n) => {
                unsafe { *out_len = n };
                true
            }
            Err(_) => false,
        }
    }

    /// Compress a block; `out` must hold at least `compress_bound(src_len)` bytes. Returns the compressed size.
    ///
    /// # Safety
    /// `src` must be valid for `src_len` bytes and `out` for `out_cap` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lzo_compress(src: *const u8, src_len: usize, out: *mut u8, out_cap: usize) -> usize {
        let src = unsafe { slice::from_raw_parts(src, src_len) };
        let packed = super::compress(src);
        assert!(packed.len() <= out_cap, "LZO output buffer too small");
        unsafe { std::ptr::copy_nonoverlapping(packed.as_ptr(), out, packed.len()) };
        packed.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(data: &[u8]) {
        let packed = compress(data);
        assert!(packed.len() <= compress_bound(data.len()), "{} > bound", packed.len());
        let mut out = vec![0u8; data.len() + 16];
        let n = decompress(&packed, &mut out).expect("decompress");
        assert_eq!(&out[..n], data);
    }

    fn pseudo_random(n: usize, seed: u32, alphabet: u32) -> Vec<u8> {
        let mut r = crate::core::random::Randomizer::with_seed(seed);
        (0..n).map(|_| (r.next() % alphabet) as u8).collect()
    }

    #[test]
    fn roundtrips() {
        roundtrip(&[]);
        roundtrip(b"a");
        roundtrip(b"abc");
        roundtrip(b"abcd");
        roundtrip(&[0u8; 8192]);
        roundtrip(&b"OpenTTD OpenRTTD ".repeat(500));
        for (seed, alphabet) in [(1, 256), (2, 4), (3, 2), (4, 16)] {
            for n in [1, 2, 3, 4, 5, 17, 18, 19, 255, 256, 300, 4000, 8192] {
                roundtrip(&pseudo_random(n, seed, alphabet));
            }
        }
        // Long distances (M4) and long matches.
        let mut v = pseudo_random(0x9000, 7, 256);
        let head = v[..2000].to_vec();
        v.extend_from_slice(&head);
        roundtrip(&v);
    }

    #[test]
    fn known_stream() {
        // Hand-assembled stream: first-byte literal run "ab", then M2 match dist 2 len 4, end marker.
        let stream = [17 + 2, b'a', b'b', ((4 - 1) << 5) | (1 << 2), 0, 0x11, 0, 0];
        let mut out = [0u8; 16];
        let n = decompress(&stream, &mut out).unwrap();
        assert_eq!(&out[..n], b"ababab");
    }

    #[test]
    fn corrupt() {
        let mut out = [0u8; 16];
        assert_eq!(decompress(&[], &mut out), Err(LzoError::InputOverrun));
        assert_eq!(decompress(&[0x40, 0x10], &mut out), Err(LzoError::InputOverrun)); // first byte > 17: 47 literals
        assert_eq!(decompress(&[17 + 1, b'x', 0x40, 0x10, 0x11, 0, 0], &mut out), Err(LzoError::LookbehindOverrun));
        assert_eq!(decompress(&[0x11, 0, 0, 1], &mut out), Err(LzoError::InputNotConsumed));
        let big = compress(&[7u8; 100]);
        assert_eq!(decompress(&big, &mut out), Err(LzoError::OutputOverrun));
    }

    #[test]
    fn adler() {
        assert_eq!(lzo_adler32(1, b"Wikipedia"), 0x11E6_0398);
        assert_eq!(lzo_adler32(0, b""), 0);
    }
}
