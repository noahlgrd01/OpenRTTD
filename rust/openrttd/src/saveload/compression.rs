/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Streaming zlib ("OTTZ") and LZMA ("OTTX") codecs for savegames, replacing the direct use of
//! zlib and liblzma by the C++ load/save filters in `src/saveload/saveload.cpp`.

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use liblzma::stream::{Action, Check, Stream};

/// Compression method of a savegame.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Zlib = 1,
    Lzma = 2,
}

/// Result of one step of a codec.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepResult {
    /// Progress was made, more data can follow.
    Ok = 0,
    /// The end of the stream was reached.
    StreamEnd = 1,
    /// Corrupt data or internal error.
    Error = -1,
}

/// A streaming encoder or decoder.
pub struct Codec {
    kind: Kind,
    /// Set once the end of the stream was reached; further steps are no-ops.
    finished: bool,
}

enum Kind {
    ZlibDecode(Decompress),
    ZlibEncode(Compress),
    LzmaDecode(Stream),
    LzmaEncode(Stream),
}

/// Memory limit for the LZMA decoder: saves up to 256 MB uncompressed, as in the C++ code.
const LZMA_MEMLIMIT: u64 = 1 << 28;

impl Codec {
    /// Create a codec. `level` is only used for encoders.
    pub fn new(method: Method, encode: bool, level: u8) -> Option<Self> {
        let kind = match (method, encode) {
            (Method::Zlib, false) => Kind::ZlibDecode(Decompress::new(true)),
            (Method::Zlib, true) => Kind::ZlibEncode(Compress::new(Compression::new(level.min(9) as u32), true)),
            (Method::Lzma, false) => Kind::LzmaDecode(Stream::new_auto_decoder(LZMA_MEMLIMIT, 0).ok()?),
            (Method::Lzma, true) => Kind::LzmaEncode(Stream::new_easy_encoder(level.min(9) as u32, Check::Crc32).ok()?),
        };
        Some(Codec { kind, finished: false })
    }

    fn totals(&self) -> (u64, u64) {
        match &self.kind {
            Kind::ZlibDecode(z) => (z.total_in(), z.total_out()),
            Kind::ZlibEncode(z) => (z.total_in(), z.total_out()),
            Kind::LzmaDecode(s) | Kind::LzmaEncode(s) => (s.total_in(), s.total_out()),
        }
    }

    /// Process as much of `input` into `output` as possible. `finish` flushes an encoder.
    /// Returns the result and the number of bytes consumed and produced.
    pub fn step(&mut self, input: &[u8], output: &mut [u8], finish: bool) -> (StepResult, usize, usize) {
        if self.finished {
            return (StepResult::StreamEnd, 0, 0);
        }
        let (in0, out0) = self.totals();
        let res = match &mut self.kind {
            Kind::ZlibDecode(z) => match z.decompress(input, output, FlushDecompress::None) {
                Ok(Status::StreamEnd) => StepResult::StreamEnd,
                Ok(Status::Ok) => StepResult::Ok,
                // No progress possible: truncated stream, like Z_BUF_ERROR in the C++ code.
                Ok(Status::BufError) | Err(_) => StepResult::Error,
            },
            Kind::ZlibEncode(z) => {
                let flush = if finish { FlushCompress::Finish } else { FlushCompress::None };
                match z.compress(input, output, flush) {
                    Ok(Status::StreamEnd) => StepResult::StreamEnd,
                    Ok(_) => StepResult::Ok,
                    Err(_) => StepResult::Error,
                }
            }
            Kind::LzmaDecode(s) | Kind::LzmaEncode(s) => {
                let action = if finish { Action::Finish } else { Action::Run };
                match s.process(input, output, action) {
                    Ok(liblzma::stream::Status::StreamEnd) => StepResult::StreamEnd,
                    // The crate reports LZMA_BUF_ERROR (no progress possible, e.g. truncated input) as MemNeeded;
                    // the C++ code treated it as an error.
                    Ok(liblzma::stream::Status::MemNeeded) | Err(_) => StepResult::Error,
                    Ok(_) => StepResult::Ok,
                }
            }
        };
        self.finished = res == StepResult::StreamEnd;
        let (in1, out1) = self.totals();
        let (consumed, produced) = ((in1 - in0) as usize, (out1 - out0) as usize);
        // A decoder given no input that makes no progress will never finish: the stream is truncated.
        let decoding = matches!(self.kind, Kind::ZlibDecode(_) | Kind::LzmaDecode(_));
        if decoding && res == StepResult::Ok && input.is_empty() && produced == 0 && !output.is_empty() {
            return (StepResult::Error, consumed, produced);
        }
        (res, consumed, produced)
    }
}

pub mod ffi {
    use super::{Codec, Method, StepResult};
    use std::slice;

    /// Create a codec; `method`: 1 = zlib, 2 = lzma. Returns null on failure.
    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_codec_new(method: u8, encode: bool, level: u8) -> *mut Codec {
        let method = match method {
            1 => Method::Zlib,
            2 => Method::Lzma,
            _ => return std::ptr::null_mut(),
        };
        Codec::new(method, encode, level).map_or(std::ptr::null_mut(), |c| Box::into_raw(Box::new(c)))
    }

    /// Run one codec step. Returns 0 (ok), 1 (end of stream) or -1 (error).
    ///
    /// # Safety
    /// `codec` must come from `rttd_codec_new`; `input` must be valid for `in_len` bytes (it may be
    /// null when `in_len` is 0) and `output` for `out_len` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_codec_step(
        codec: *mut Codec,
        input: *const u8,
        in_len: usize,
        consumed: *mut usize,
        output: *mut u8,
        out_len: usize,
        produced: *mut usize,
        finish: bool,
    ) -> i32 {
        unsafe {
            let input = if in_len == 0 { &[][..] } else { slice::from_raw_parts(input, in_len) };
            let output = slice::from_raw_parts_mut(output, out_len);
            let (res, c, p) = (*codec).step(input, output, finish);
            *consumed = c;
            *produced = p;
            res as i32
        }
    }

    /// # Safety
    /// `codec` must come from `rttd_codec_new` (or be null) and not be used afterwards.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_codec_free(codec: *mut Codec) {
        if !codec.is_null() {
            drop(unsafe { Box::from_raw(codec) });
        }
    }

    const _: () = assert!(StepResult::StreamEnd as i32 == 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drive an encoder or decoder with small buffers, the way the C++ filters do.
    fn run(codec: &mut Codec, data: &[u8], encode: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = [0u8; 333];
        let mut pos = 0;
        loop {
            let chunk = &data[pos..(pos + 100).min(data.len())];
            let finish = encode && pos + chunk.len() == data.len();
            let (res, c, p) = codec.step(chunk, &mut buf, finish);
            out.extend_from_slice(&buf[..p]);
            pos += c;
            match res {
                StepResult::StreamEnd => return out,
                StepResult::Error => panic!("codec error"),
                StepResult::Ok => {}
            }
        }
    }

    #[test]
    fn roundtrip_all_methods() {
        let data: Vec<u8> = (0..50_000u32).map(|i| (i * 7 % 251) as u8 ^ (i / 1000) as u8).collect();
        for method in [Method::Zlib, Method::Lzma] {
            let packed = run(&mut Codec::new(method, true, 6).unwrap(), &data, true);
            assert!(packed.len() < data.len());
            let unpacked = run(&mut Codec::new(method, false, 0).unwrap(), &packed, false);
            assert_eq!(unpacked, data, "{method:?}");
        }
    }

    #[test]
    fn truncated_streams_are_errors() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i * 31 % 247) as u8).collect();
        for method in [Method::Zlib, Method::Lzma] {
            let packed = run(&mut Codec::new(method, true, 6).unwrap(), &data, true);
            let mut dec = Codec::new(method, false, 0).unwrap();
            let mut out = vec![0u8; 1 << 20];
            let (res, consumed, _) = dec.step(&packed[..packed.len() / 2], &mut out, false);
            assert_eq!(res, StepResult::Ok, "{method:?}");
            assert_eq!(consumed, packed.len() / 2);
            // The source is exhausted: every following step must fail rather than loop forever.
            let (res, _, _) = dec.step(&[], &mut out, false);
            assert_eq!(res, StepResult::Error, "{method:?}");
        }
    }

    #[test]
    fn truncated_zlib_is_error() {
        let data = vec![42u8; 10_000];
        let packed = run(&mut Codec::new(Method::Zlib, true, 6).unwrap(), &data, true);
        let mut dec = Codec::new(Method::Zlib, false, 0).unwrap();
        let mut out = vec![0u8; 20_000];
        let (res, _, _) = dec.step(&packed[..packed.len() / 2], &mut out, false);
        assert_eq!(res, StepResult::Ok);
        let (res, _, _) = dec.step(&[], &mut out, false);
        assert_eq!(res, StepResult::Error);
    }
}
