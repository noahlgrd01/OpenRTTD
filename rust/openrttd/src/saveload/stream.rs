/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Byte level savegame streams (`ReadBuffer`, `MemoryDumper` and the `SlRead*`/`SlWrite*` primitives of
//! `src/saveload/saveload.cpp`).
//!
//! The data source (load) and sink (save) are still C++ filter chains (file, network, decompression); they
//! are reached through callbacks. A callback reports failure (e.g. a C++ exception it caught) by returning
//! an error, which is propagated back to C++ instead of unwinding through Rust.

use std::ffi::c_void;

/// Size of the read buffer and of the blocks of the memory dumper (128 KiB, `MEMORY_CHUNK_SIZE`).
pub const MEMORY_CHUNK_SIZE: usize = 128 * 1024;

/// Errors of the byte streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamError {
    /// The source has no more data (`"Unexpected end of chunk"`).
    EndOfStream,
    /// The source or sink callback failed; the C++ side holds the details.
    Callback,
    /// A gamma encoded value with an unsupported length.
    BadGamma,
}

/// Source of bytes: fills `buf` with up to `len` bytes and returns how many were read, 0 at the end,
/// or `usize::MAX` on failure.
pub type ReadFn = unsafe extern "C" fn(ctx: *mut c_void, buf: *mut u8, len: usize) -> usize;

/// Sink of bytes: writes `len` bytes (or finishes the stream when `buf` is null); returns false on failure.
pub type WriteFn = unsafe extern "C" fn(ctx: *mut c_void, buf: *const u8, len: usize) -> bool;

/// Something bytes can be read from; implemented for callback sources and in-memory slices.
pub trait Source {
    fn fill(&mut self, buf: &mut [u8]) -> Result<usize, StreamError>;
}

/// A C callback source.
pub struct CallbackSource {
    pub read: ReadFn,
    pub ctx: *mut c_void,
}

impl Source for CallbackSource {
    fn fill(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        // SAFETY: the callback contract is documented on `ReadFn`.
        match unsafe { (self.read)(self.ctx, buf.as_mut_ptr(), buf.len()) } {
            usize::MAX => Err(StreamError::Callback),
            n => Ok(n.min(buf.len())),
        }
    }
}

impl Source for &[u8] {
    fn fill(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        let n = buf.len().min(self.len());
        buf[..n].copy_from_slice(&self[..n]);
        *self = &self[n..];
        Ok(n)
    }
}

/// Buffered reader of a (decompressed) savegame.
pub struct ReadBuffer<S: Source> {
    buf: Box<[u8]>,
    pos: usize,
    end: usize,
    /// Bytes obtained from the source so far.
    read: usize,
    source: S,
}

impl<S: Source> ReadBuffer<S> {
    pub fn new(source: S) -> Self {
        Self { buf: vec![0; MEMORY_CHUNK_SIZE].into_boxed_slice(), pos: 0, end: 0, read: 0, source }
    }

    fn refill(&mut self) -> Result<(), StreamError> {
        let len = self.source.fill(&mut self.buf)?;
        if len == 0 {
            return Err(StreamError::EndOfStream);
        }
        self.read += len;
        self.pos = 0;
        self.end = len;
        Ok(())
    }

    /// `ReadBuffer::ReadByte`.
    #[inline]
    pub fn read_byte(&mut self) -> Result<u8, StreamError> {
        if self.pos == self.end {
            self.refill()?;
        }
        let b = self.buf[self.pos];
        self.pos += 1;
        Ok(b)
    }

    /// Read exactly `out.len()` bytes.
    pub fn read_bytes(&mut self, out: &mut [u8]) -> Result<(), StreamError> {
        let mut done = 0;
        while done < out.len() {
            if self.pos == self.end {
                self.refill()?;
            }
            let n = (out.len() - done).min(self.end - self.pos);
            out[done..done + n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
            self.pos += n;
            done += n;
        }
        Ok(())
    }

    /// Skip `n` bytes (`SlSkipBytes`).
    pub fn skip(&mut self, mut n: usize) -> Result<(), StreamError> {
        while n > 0 {
            if self.pos == self.end {
                self.refill()?;
            }
            let k = n.min(self.end - self.pos);
            self.pos += k;
            n -= k;
        }
        Ok(())
    }

    pub fn read_u16(&mut self) -> Result<u16, StreamError> {
        Ok(((self.read_byte()? as u16) << 8) | self.read_byte()? as u16)
    }

    pub fn read_u32(&mut self) -> Result<u32, StreamError> {
        Ok(((self.read_u16()? as u32) << 16) | self.read_u16()? as u32)
    }

    pub fn read_u64(&mut self) -> Result<u64, StreamError> {
        Ok(((self.read_u32()? as u64) << 32) | self.read_u32()? as u64)
    }

    /// `SlReadSimpleGamma`.
    pub fn read_gamma(&mut self) -> Result<u32, StreamError> {
        let mut i = self.read_byte()? as u32;
        if i & 0x80 != 0 {
            i &= !0x80;
            if i & 0x40 != 0 {
                i &= !0x40;
                if i & 0x20 != 0 {
                    i &= !0x20;
                    if i & 0x10 != 0 {
                        i &= !0x10;
                        if i & 0x08 != 0 {
                            return Err(StreamError::BadGamma);
                        }
                        i = self.read_byte()? as u32;
                    }
                    i = (i << 8) | self.read_byte()? as u32;
                }
                i = (i << 8) | self.read_byte()? as u32;
            }
            i = (i << 8) | self.read_byte()? as u32;
        }
        Ok(i)
    }

    /// Number of bytes consumed so far (`ReadBuffer::GetSize`).
    pub fn size(&self) -> usize {
        self.read - (self.end - self.pos)
    }
}

/// In-memory dump of a savegame being saved (`MemoryDumper`).
#[derive(Default)]
pub struct MemoryDumper {
    blocks: Vec<Box<[u8]>>,
    /// Write position in the last block.
    pos: usize,
}

impl MemoryDumper {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn write_byte(&mut self, b: u8) {
        if self.blocks.is_empty() || self.pos == MEMORY_CHUNK_SIZE {
            self.blocks.push(vec![0; MEMORY_CHUNK_SIZE].into_boxed_slice());
            self.pos = 0;
        }
        self.blocks.last_mut().unwrap()[self.pos] = b;
        self.pos += 1;
    }

    pub fn write_bytes(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            if self.blocks.is_empty() || self.pos == MEMORY_CHUNK_SIZE {
                self.blocks.push(vec![0; MEMORY_CHUNK_SIZE].into_boxed_slice());
                self.pos = 0;
            }
            let n = data.len().min(MEMORY_CHUNK_SIZE - self.pos);
            self.blocks.last_mut().unwrap()[self.pos..self.pos + n].copy_from_slice(&data[..n]);
            self.pos += n;
            data = &data[n..];
        }
    }

    pub fn write_u16(&mut self, v: u16) {
        self.write_bytes(&v.to_be_bytes());
    }

    pub fn write_u32(&mut self, v: u32) {
        self.write_bytes(&v.to_be_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.write_bytes(&v.to_be_bytes());
    }

    /// `SlWriteSimpleGamma` (values up to 32 bits).
    pub fn write_gamma(&mut self, i: u32) {
        let mut tmp = Vec::with_capacity(5);
        super::container::write_gamma(&mut tmp, i);
        self.write_bytes(&tmp);
    }

    /// Size of the dump so far (`MemoryDumper::GetSize`).
    pub fn size(&self) -> usize {
        if self.blocks.is_empty() { 0 } else { (self.blocks.len() - 1) * MEMORY_CHUNK_SIZE + self.pos }
    }

    /// The dumped bytes, block by block.
    pub fn chunks(&self) -> impl Iterator<Item = &[u8]> {
        let last = self.blocks.len().saturating_sub(1);
        self.blocks.iter().enumerate().map(move |(i, b)| if i == last { &b[..self.pos] } else { &b[..] })
    }

    /// Write the whole dump to a sink, then finish it (`MemoryDumper::Flush`).
    pub fn flush(&self, mut write: impl FnMut(Option<&[u8]>) -> bool) -> Result<(), StreamError> {
        for chunk in self.chunks().filter(|c| !c.is_empty()) {
            if !write(Some(chunk)) {
                return Err(StreamError::Callback);
            }
        }
        if write(None) { Ok(()) } else { Err(StreamError::Callback) }
    }
}

/// Number of bytes of the gamma encoding of `i` (`SlGetGammaLength`).
pub const fn gamma_length(i: usize) -> usize {
    1 + (i >= 1 << 7) as usize + (i >= 1 << 14) as usize + (i >= 1 << 21) as usize + (i >= 1 << 28) as usize
}

pub mod ffi {
    //! C ABI. Status codes: 0 = ok, 1 = end of stream, 2 = callback failure, 3 = bad gamma.
    use super::*;

    pub type RttdReadBuffer = ReadBuffer<CallbackSource>;

    fn status(e: StreamError) -> i32 {
        match e {
            StreamError::EndOfStream => 1,
            StreamError::Callback => 2,
            StreamError::BadGamma => 3,
        }
    }

    macro_rules! read_into {
        ($rb:expr, $out:expr, $op:ident) => {
            // SAFETY: the C++ side passes a live buffer from `rttd_read_buffer_new` and a valid out pointer.
            match unsafe { (*$rb).$op() } {
                Ok(v) => {
                    unsafe { *$out = v };
                    0
                }
                Err(e) => status(e),
            }
        };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_read_buffer_new(read: ReadFn, ctx: *mut c_void) -> *mut RttdReadBuffer {
        Box::into_raw(Box::new(ReadBuffer::new(CallbackSource { read, ctx })))
    }

    /// # Safety
    /// `rb` must come from `rttd_read_buffer_new` (or be null) and not be used afterwards.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_read_buffer_free(rb: *mut RttdReadBuffer) {
        if !rb.is_null() {
            drop(unsafe { Box::from_raw(rb) });
        }
    }

    /// # Safety
    /// `rb` must be a live read buffer and `out` a valid pointer.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_read_byte(rb: *mut RttdReadBuffer, out: *mut u8) -> i32 {
        read_into!(rb, out, read_byte)
    }

    /// # Safety
    /// As `rttd_read_byte`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_read_u16(rb: *mut RttdReadBuffer, out: *mut u16) -> i32 {
        read_into!(rb, out, read_u16)
    }

    /// # Safety
    /// As `rttd_read_byte`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_read_u32(rb: *mut RttdReadBuffer, out: *mut u32) -> i32 {
        read_into!(rb, out, read_u32)
    }

    /// # Safety
    /// As `rttd_read_byte`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_read_u64(rb: *mut RttdReadBuffer, out: *mut u64) -> i32 {
        read_into!(rb, out, read_u64)
    }

    /// # Safety
    /// As `rttd_read_byte`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_read_gamma(rb: *mut RttdReadBuffer, out: *mut u32) -> i32 {
        read_into!(rb, out, read_gamma)
    }

    /// # Safety
    /// `rb` must be a live read buffer and `out` valid for `len` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_read_bytes(rb: *mut RttdReadBuffer, out: *mut u8, len: usize) -> i32 {
        if len == 0 {
            return 0;
        }
        unsafe { (*rb).read_bytes(std::slice::from_raw_parts_mut(out, len)).map_or_else(status, |_| 0) }
    }

    /// # Safety
    /// `rb` must be a live read buffer.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_read_skip(rb: *mut RttdReadBuffer, len: usize) -> i32 {
        unsafe { (*rb).skip(len).map_or_else(status, |_| 0) }
    }

    /// # Safety
    /// `rb` must be a live read buffer.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_read_buffer_size(rb: *const RttdReadBuffer) -> usize {
        unsafe { (*rb).size() }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_dumper_new() -> *mut MemoryDumper {
        Box::into_raw(Box::new(MemoryDumper::new()))
    }

    /// # Safety
    /// `d` must come from `rttd_dumper_new` (or be null) and not be used afterwards.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_dumper_free(d: *mut MemoryDumper) {
        if !d.is_null() {
            drop(unsafe { Box::from_raw(d) });
        }
    }

    /// # Safety
    /// `d` must be a live dumper.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_write_byte(d: *mut MemoryDumper, b: u8) {
        unsafe { (*d).write_byte(b) }
    }

    /// # Safety
    /// `d` must be a live dumper.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_write_u16(d: *mut MemoryDumper, v: u16) {
        unsafe { (*d).write_u16(v) }
    }

    /// # Safety
    /// `d` must be a live dumper.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_write_u32(d: *mut MemoryDumper, v: u32) {
        unsafe { (*d).write_u32(v) }
    }

    /// # Safety
    /// `d` must be a live dumper.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_write_u64(d: *mut MemoryDumper, v: u64) {
        unsafe { (*d).write_u64(v) }
    }

    /// # Safety
    /// `d` must be a live dumper.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_write_gamma(d: *mut MemoryDumper, v: u32) {
        unsafe { (*d).write_gamma(v) }
    }

    /// # Safety
    /// `d` must be a live dumper and `data` valid for `len` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_write_bytes(d: *mut MemoryDumper, data: *const u8, len: usize) {
        if len != 0 {
            unsafe { (*d).write_bytes(std::slice::from_raw_parts(data, len)) }
        }
    }

    /// # Safety
    /// `d` must be a live dumper.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_dumper_size(d: *const MemoryDumper) -> usize {
        unsafe { (*d).size() }
    }

    /// Write the dump to `write`, then call it with a null buffer to finish. Returns false on failure.
    ///
    /// # Safety
    /// `d` must be a live dumper; `write` follows the `WriteFn` contract.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_dumper_flush(d: *const MemoryDumper, write: WriteFn, ctx: *mut c_void) -> bool {
        unsafe {
            (*d).flush(|chunk| match chunk {
                Some(c) => write(ctx, c.as_ptr(), c.len()),
                None => write(ctx, std::ptr::null(), 0),
            })
            .is_ok()
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_gamma_length(i: usize) -> u32 {
        super::gamma_length(i) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dump_and_read_back() {
        let mut d = MemoryDumper::new();
        assert_eq!(d.size(), 0);
        d.write_byte(7);
        d.write_u16(0x1234);
        d.write_u32(0xDEAD_BEEF);
        d.write_u64(0x0102_0304_0506_0708);
        for g in [0u32, 127, 128, 70_000, 1 << 28, u32::MAX] {
            d.write_gamma(g);
        }
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
        d.write_bytes(&big);
        let total = d.size();
        let all: Vec<u8> = d.chunks().flatten().copied().collect();
        assert_eq!(all.len(), total);

        let mut r = ReadBuffer::new(&all[..]);
        assert_eq!(r.read_byte(), Ok(7));
        assert_eq!(r.read_u16(), Ok(0x1234));
        assert_eq!(r.read_u32(), Ok(0xDEAD_BEEF));
        assert_eq!(r.read_u64(), Ok(0x0102_0304_0506_0708));
        for g in [0u32, 127, 128, 70_000, 1 << 28, u32::MAX] {
            assert_eq!(r.read_gamma(), Ok(g));
        }
        assert_eq!(r.size(), total - big.len());
        let mut back = vec![0u8; 1000];
        r.read_bytes(&mut back).unwrap();
        assert_eq!(back, big[..1000]);
        r.skip(big.len() - 1001).unwrap();
        assert_eq!(r.read_byte(), Ok(big[big.len() - 1]));
        assert_eq!(r.size(), total);
        assert_eq!(r.read_byte(), Err(StreamError::EndOfStream));
    }

    #[test]
    fn flush_sends_all_chunks_then_finishes() {
        let mut d = MemoryDumper::new();
        d.write_bytes(&vec![1u8; MEMORY_CHUNK_SIZE + 10]);
        let mut sizes = Vec::new();
        d.flush(|c| {
            sizes.push(c.map(|c| c.len()));
            true
        })
        .unwrap();
        assert_eq!(sizes, vec![Some(MEMORY_CHUNK_SIZE), Some(10), None]);
        assert_eq!(d.flush(|_| false), Err(StreamError::Callback));
    }

    #[test]
    fn gamma_lengths() {
        assert_eq!(gamma_length(127), 1);
        assert_eq!(gamma_length(128), 2);
        assert_eq!(gamma_length(1 << 21), 4);
        assert_eq!(gamma_length(1 << 28), 5);
    }
}
