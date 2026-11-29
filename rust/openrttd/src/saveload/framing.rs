/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Chunk framing of savegames: chunk headers, array elements and lengths (`SlIterateArray`,
//! `SlSkipArray`, `SlSetLength`, `SlSetArrayIndex` and the parts of `SlLoadChunk`/`SlSaveChunk` around the
//! chunk handlers in `src/saveload/saveload.cpp`).
//!
//! The state is shared with C++ (`RttdFrameState` in saveload.cpp), which still reads it directly.

use super::stream::{MemoryDumper, ReadBuffer, Source, StreamError, gamma_length};

/// `ChunkType` values.
pub mod chunk_type {
    pub const RIFF: u8 = 0;
    pub const ARRAY: u8 = 1;
    pub const SPARSE_ARRAY: u8 = 2;
    pub const TABLE: u8 = 3;
    pub const SPARSE_TABLE: u8 = 4;
    /// Mask of the type in the chunk type byte (`ChunkType::FileTypeMask`).
    pub const FILE_TYPE_MASK: u8 = 0x0F;
}

/// `NeedLength` values.
pub mod need_length {
    /// Not working in NeedLength mode.
    pub const NONE: u8 = 0;
    /// Writing length and data.
    pub const WANT: u8 = 1;
    /// Only calculating the length.
    pub const CALC: u8 = 2;
}

use chunk_type::*;

/// Errors of the framing layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    Stream(StreamError),
    /// An array element did not end where its length said (`next_offs` is left untouched for the message).
    BadChunkSize,
    TableWithoutHeader,
    InvalidChunkType,
    /// `iterate_array` called while not in an array chunk.
    NotAnArray,
    /// Broken internal invariant (an assertion in the C++ code).
    Internal,
}

impl From<StreamError> for FrameError {
    fn from(e: StreamError) -> Self {
        FrameError::Stream(e)
    }
}

/// Framing state; layout identical to `RttdFrameState` in saveload.cpp.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameState {
    /// Type of the chunk being read or written.
    pub chunk_type: u8,
    /// Length calculation mode while saving.
    pub need_length: u8,
    /// A table header is expected next.
    pub expect_table_header: bool,
    /// Current array index.
    pub array_index: i32,
    /// Last array index written (saving dense arrays).
    pub last_array_index: i32,
    /// Length of the current object.
    pub obj_len: usize,
    /// Position the current array element ends at while loading; 0 outside elements.
    pub next_offs: usize,
}

fn is_table(t: u8) -> bool {
    t == TABLE || t == SPARSE_TABLE
}

impl FrameState {
    /// Read the next array element header (`SlIterateArray`). Returns the element index, -1 at the end of
    /// the array, or `i32::MAX` for a table header.
    pub fn iterate_array<S: Source>(&mut self, rb: &mut ReadBuffer<S>) -> Result<i32, FrameError> {
        // After reading the whole element we must be at its end.
        if self.next_offs != 0 && rb.size() != self.next_offs {
            return Err(FrameError::BadChunkSize);
        }
        loop {
            let mut length = rb.read_gamma()? as usize;
            if length == 0 {
                if self.expect_table_header {
                    return Err(FrameError::Internal);
                }
                self.next_offs = 0;
                return Ok(-1);
            }
            length -= 1;
            self.obj_len = length;
            self.next_offs = rb.size() + length;

            if self.expect_table_header {
                self.expect_table_header = false;
                return Ok(i32::MAX);
            }

            let index = match self.chunk_type {
                SPARSE_TABLE | SPARSE_ARRAY => rb.read_gamma()? as i32,
                TABLE | ARRAY => {
                    self.array_index += 1;
                    self.array_index - 1
                }
                _ => return Err(FrameError::NotAnArray),
            };
            if length != 0 {
                return Ok(index);
            }
        }
    }

    /// Skip the rest of an array (`SlSkipArray`).
    pub fn skip_array<S: Source>(&mut self, rb: &mut ReadBuffer<S>) -> Result<(), FrameError> {
        while self.iterate_array(rb)? != -1 {
            rb.skip(self.next_offs - rb.size())?;
        }
        Ok(())
    }

    /// `SlSetArrayIndex`.
    pub fn set_array_index(&mut self, index: u32) {
        self.need_length = need_length::WANT;
        self.array_index = index as i32;
    }

    /// Write the length of the object about to be saved (`SlSetLength`).
    pub fn set_length(&mut self, d: &mut MemoryDumper, length: usize) -> Result<(), FrameError> {
        match self.need_length {
            need_length::WANT => {
                self.need_length = need_length::NONE;
                if is_table(self.chunk_type) && self.expect_table_header {
                    self.expect_table_header = false;
                    d.write_gamma(u32::try_from(length + 1).map_err(|_| FrameError::Internal)?);
                    return Ok(());
                }
                match self.chunk_type {
                    RIFF => {
                        // Ugly encoding of >16M RIFF chunks: the lower 24 bits are normal, the uppermost 4 bits
                        // are bits 24..27.
                        if length >= 1 << 28 {
                            return Err(FrameError::Internal);
                        }
                        d.write_u32(((length & 0xFF_FFFF) | ((length >> 24) << 28)) as u32);
                    }
                    TABLE | ARRAY => {
                        if self.last_array_index > self.array_index {
                            return Err(FrameError::Internal);
                        }
                        // Gaps in dense arrays are written as empty elements.
                        while {
                            self.last_array_index += 1;
                            self.last_array_index <= self.array_index
                        } {
                            d.write_gamma(1);
                        }
                        d.write_gamma(u32::try_from(length + 1).map_err(|_| FrameError::Internal)?);
                    }
                    SPARSE_TABLE | SPARSE_ARRAY => {
                        let index = self.array_index as u32;
                        d.write_gamma(u32::try_from(length + 1 + gamma_length(index as usize)).map_err(|_| FrameError::Internal)?);
                        d.write_gamma(index);
                    }
                    _ => return Err(FrameError::Internal),
                }
                Ok(())
            }
            need_length::CALC => {
                self.obj_len += length;
                Ok(())
            }
            _ => Err(FrameError::Internal),
        }
    }

    /// Start loading a chunk whose id was just read: chunk type, table header element and RIFF length
    /// (`SlLoadChunk` / `SlLoadCheckChunk` up to the call of the handler).
    pub fn begin_load_chunk<S: Source>(&mut self, rb: &mut ReadBuffer<S>) -> Result<(), FrameError> {
        let m = rb.read_byte()?;
        self.chunk_type = m & FILE_TYPE_MASK;
        self.obj_len = 0;
        self.expect_table_header = is_table(self.chunk_type);

        // The header must be at the start; its length is read here and the handler processes it first.
        if self.expect_table_header && self.iterate_array(rb)? != i32::MAX {
            return Err(FrameError::TableWithoutHeader);
        }

        match self.chunk_type {
            TABLE | ARRAY => self.array_index = 0,
            SPARSE_TABLE | SPARSE_ARRAY => {}
            RIFF => {
                let mut len = ((rb.read_byte()? as usize) << 16) | (((m >> 4) as usize) << 24);
                len += rb.read_u16()? as usize;
                self.obj_len = len;
            }
            _ => return Err(FrameError::InvalidChunkType),
        }
        Ok(())
    }

    /// Start saving a chunk (`SlSaveChunk` up to the call of the handler).
    pub fn begin_save_chunk(&mut self, d: &mut MemoryDumper, id: [u8; 4], chunk: u8) -> Result<(), FrameError> {
        d.write_bytes(&id);
        self.chunk_type = chunk;
        self.expect_table_header = is_table(chunk);
        self.need_length = if self.expect_table_header || chunk == RIFF { need_length::WANT } else { need_length::NONE };
        match chunk {
            RIFF => {}
            TABLE | ARRAY => {
                self.last_array_index = 0;
                d.write_byte(chunk);
            }
            SPARSE_TABLE | SPARSE_ARRAY => d.write_byte(chunk),
            _ => return Err(FrameError::Internal),
        }
        Ok(())
    }

    /// Finish saving a chunk (`SlSaveChunk` after the handler).
    pub fn end_save_chunk(&mut self, d: &mut MemoryDumper) -> Result<(), FrameError> {
        if self.chunk_type != RIFF {
            // Terminate arrays.
            d.write_gamma(0);
        }
        if self.expect_table_header {
            return Err(FrameError::TableWithoutHeader);
        }
        Ok(())
    }
}

pub mod ffi {
    //! C ABI. Status codes: 0 ok, 1-3 stream errors (see stream.rs), 4 bad chunk size, 5 table without
    //! header, 6 invalid chunk type, 7 not an array, 8 internal error.
    use super::{FrameError, FrameState};
    use crate::saveload::stream::{MemoryDumper, StreamError, ffi::RttdReadBuffer};

    fn status(r: Result<(), FrameError>) -> i32 {
        match r {
            Ok(()) => 0,
            Err(FrameError::Stream(StreamError::EndOfStream)) => 1,
            Err(FrameError::Stream(StreamError::Callback)) => 2,
            Err(FrameError::Stream(StreamError::BadGamma)) => 3,
            Err(FrameError::BadChunkSize) => 4,
            Err(FrameError::TableWithoutHeader) => 5,
            Err(FrameError::InvalidChunkType) => 6,
            Err(FrameError::NotAnArray) => 7,
            Err(FrameError::Internal) => 8,
        }
    }

    /// # Safety
    /// `st`, `rb` and `out` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_frame_iterate_array(st: *mut FrameState, rb: *mut RttdReadBuffer, out: *mut i32) -> i32 {
        unsafe {
            status((*st).iterate_array(&mut *rb).map(|i| {
                *out = i;
            }))
        }
    }

    /// # Safety
    /// `st` and `rb` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_frame_skip_array(st: *mut FrameState, rb: *mut RttdReadBuffer) -> i32 {
        unsafe { status((*st).skip_array(&mut *rb)) }
    }

    /// # Safety
    /// `st` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_frame_set_array_index(st: *mut FrameState, index: u32) {
        unsafe { (*st).set_array_index(index) }
    }

    /// # Safety
    /// `st` and `d` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_frame_set_length(st: *mut FrameState, d: *mut MemoryDumper, length: usize) -> i32 {
        unsafe { status((*st).set_length(&mut *d, length)) }
    }

    /// # Safety
    /// `st` and `rb` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_frame_begin_load_chunk(st: *mut FrameState, rb: *mut RttdReadBuffer) -> i32 {
        unsafe { status((*st).begin_load_chunk(&mut *rb)) }
    }

    /// # Safety
    /// `st` and `d` must be valid, `id` must point to 4 bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_frame_begin_save_chunk(st: *mut FrameState, d: *mut MemoryDumper, id: *const u8, chunk_type: u8) -> i32 {
        unsafe {
            let id = [*id, *id.add(1), *id.add(2), *id.add(3)];
            status((*st).begin_save_chunk(&mut *d, id, chunk_type))
        }
    }

    /// # Safety
    /// `st` and `d` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_frame_end_save_chunk(st: *mut FrameState, d: *mut MemoryDumper) -> i32 {
        unsafe { status((*st).end_save_chunk(&mut *d)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::saveload::container::parse_chunks;

    fn dump(d: &MemoryDumper) -> Vec<u8> {
        d.chunks().flatten().copied().collect()
    }

    /// Write the chunks the way SlSaveChunk + handlers do, then parse them with the container reader and
    /// read them back with the framing reader.
    #[test]
    fn save_and_load_chunks() {
        let mut st = FrameState::default();
        let mut d = MemoryDumper::new();

        // RIFF chunk.
        st.begin_save_chunk(&mut d, *b"RIFF", RIFF).unwrap();
        st.set_length(&mut d, 3).unwrap();
        d.write_bytes(&[1, 2, 3]);
        st.end_save_chunk(&mut d).unwrap();

        // Dense array with a gap at index 1.
        st.begin_save_chunk(&mut d, *b"ARRY", ARRAY).unwrap();
        for (i, data) in [(0u32, &b"ab"[..]), (2, &b"c"[..])] {
            st.set_array_index(i);
            st.set_length(&mut d, data.len()).unwrap();
            d.write_bytes(data);
        }
        st.end_save_chunk(&mut d).unwrap();

        // Sparse table with a header.
        st.begin_save_chunk(&mut d, *b"SPTB", SPARSE_TABLE).unwrap();
        st.set_length(&mut d, 2).unwrap();
        d.write_bytes(b"hd");
        st.set_array_index(300);
        st.set_length(&mut d, 1).unwrap();
        d.write_byte(9);
        st.end_save_chunk(&mut d).unwrap();
        d.write_u32(0);

        let bytes = dump(&d);
        let chunks = parse_chunks(&bytes).unwrap();
        assert_eq!(chunks[0].riff, vec![1, 2, 3]);
        assert_eq!(
            chunks[1].elements.iter().map(|e| (e.index, e.data.clone())).collect::<Vec<_>>(),
            vec![(0, b"ab".to_vec()), (1, vec![]), (2, b"c".to_vec())]
        );
        assert_eq!(chunks[2].header.as_deref(), Some(&b"hd"[..]));
        assert_eq!(chunks[2].elements[0].index, 300);

        // Read back with the framing layer.
        let mut rb = ReadBuffer::new(&bytes[..]);
        let mut st = FrameState::default();
        let mut id = [0u8; 4];
        rb.read_bytes(&mut id).unwrap();
        st.begin_load_chunk(&mut rb).unwrap();
        assert_eq!((st.chunk_type, st.obj_len), (RIFF, 3));
        rb.skip(3).unwrap();

        rb.read_bytes(&mut id).unwrap();
        st.begin_load_chunk(&mut rb).unwrap();
        assert_eq!(st.iterate_array(&mut rb), Ok(0));
        rb.skip(2).unwrap();
        assert_eq!(st.iterate_array(&mut rb), Ok(2)); // empty element 1 is skipped
        rb.skip(1).unwrap();
        assert_eq!(st.iterate_array(&mut rb), Ok(-1));

        rb.read_bytes(&mut id).unwrap();
        assert_eq!(&id, b"SPTB");
        st.begin_load_chunk(&mut rb).unwrap();
        assert_eq!(st.obj_len, 2);
        rb.skip(2).unwrap();
        assert_eq!(st.iterate_array(&mut rb), Ok(300));
        // Not consuming the element is detected on the next call.
        assert_eq!(st.iterate_array(&mut rb), Err(FrameError::BadChunkSize));
        rb.skip(1).unwrap();
        assert_eq!(st.iterate_array(&mut rb), Ok(-1));
    }

    #[test]
    fn errors() {
        let mut st = FrameState::default();
        let mut d = MemoryDumper::new();
        st.begin_save_chunk(&mut d, *b"TABL", TABLE).unwrap();
        assert_eq!(st.end_save_chunk(&mut d), Err(FrameError::TableWithoutHeader));

        let mut rb = ReadBuffer::new(&[0x07u8][..]);
        assert_eq!(FrameState::default().begin_load_chunk(&mut rb), Err(FrameError::InvalidChunkType));
        // Table chunk whose first element is the end marker.
        let mut rb = ReadBuffer::new(&[TABLE, 0][..]);
        assert_eq!(FrameState::default().begin_load_chunk(&mut rb), Err(FrameError::Internal));

        let mut st = FrameState { need_length: need_length::CALC, ..Default::default() };
        st.set_length(&mut d, 10).unwrap();
        st.set_length(&mut d, 5).unwrap();
        assert_eq!(st.obj_len, 15);
    }
}
