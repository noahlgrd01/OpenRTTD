/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Conversion of variables between their memory and savegame representations (`ReadValue`, `WriteValue`,
//! `SlSaveLoadConv` and `SlCopyInternal` in `src/saveload/saveload.cpp`).
//!
//! Only the numeric types are handled here; labels, old string ids and old names need game data and stay
//! in C++.

use super::stream::{MemoryDumper, ReadBuffer, Source, StreamError};

/// `VarFileType` values.
pub mod file_type {
    pub const I8: u8 = 1;
    pub const U8: u8 = 2;
    pub const I16: u8 = 3;
    pub const U16: u8 = 4;
    pub const I32: u8 = 5;
    pub const U32: u8 = 6;
    pub const I64: u8 = 7;
    pub const U64: u8 = 8;
    pub const STRING_ID: u8 = 9;
}

/// `VarMemType` values.
pub mod mem_type {
    pub const BOOL: u8 = 0;
    pub const I8: u8 = 1;
    pub const U8: u8 = 2;
    pub const I16: u8 = 3;
    pub const U16: u8 = 4;
    pub const I32: u8 = 5;
    pub const U32: u8 = 6;
    pub const I64: u8 = 7;
    pub const U64: u8 = 8;
    pub const NULL: u8 = 9;
}

/// Errors of the conversions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvError {
    Stream(StreamError),
    /// A value outside the range of its file type, or a type not handled here (an assertion in C++).
    Internal,
}

impl From<StreamError> for ConvError {
    fn from(e: StreamError) -> Self {
        ConvError::Stream(e)
    }
}

/// Size of a numeric memory type (`SlCalcConvMemLen`).
pub fn mem_size(mem: u8) -> Option<usize> {
    Some(match mem {
        mem_type::BOOL | mem_type::I8 | mem_type::U8 => 1,
        mem_type::I16 | mem_type::U16 => 2,
        mem_type::I32 | mem_type::U32 => 4,
        mem_type::I64 | mem_type::U64 => 8,
        mem_type::NULL => 0,
        _ => return None,
    })
}

/// Size of a numeric file type (`SlCalcConvFileLen`).
pub fn file_size(file: u8) -> Option<usize> {
    Some(match file {
        file_type::I8 | file_type::U8 => 1,
        file_type::I16 | file_type::U16 | file_type::STRING_ID => 2,
        file_type::I32 | file_type::U32 => 4,
        file_type::I64 | file_type::U64 => 8,
        _ => return None,
    })
}

/// Read a variable from memory as a signed 64 bit value (`ReadValue`).
///
/// # Safety
/// `ptr` must point to a valid, suitably aligned value of type `mem`.
pub unsafe fn read_mem(ptr: *const u8, mem: u8) -> Option<i64> {
    unsafe {
        Some(match mem {
            mem_type::BOOL => (*ptr != 0) as i64,
            mem_type::I8 => *(ptr as *const i8) as i64,
            mem_type::U8 => *ptr as i64,
            mem_type::I16 => *(ptr as *const i16) as i64,
            mem_type::U16 => *(ptr as *const u16) as i64,
            mem_type::I32 => *(ptr as *const i32) as i64,
            mem_type::U32 => *(ptr as *const u32) as i64,
            mem_type::I64 => *(ptr as *const i64),
            mem_type::U64 => *(ptr as *const u64) as i64,
            mem_type::NULL => 0,
            _ => return None,
        })
    }
}

/// Write a variable to memory, truncating like a C++ integer conversion (`WriteValue`).
///
/// # Safety
/// `ptr` must point to a valid, suitably aligned, writable value of type `mem`.
pub unsafe fn write_mem(ptr: *mut u8, mem: u8, val: i64) -> bool {
    unsafe {
        match mem {
            mem_type::BOOL => *ptr = (val != 0) as u8,
            mem_type::I8 | mem_type::U8 => *ptr = val as u8,
            mem_type::I16 | mem_type::U16 => *(ptr as *mut u16) = val as u16,
            mem_type::I32 | mem_type::U32 => *(ptr as *mut u32) = val as u32,
            mem_type::I64 | mem_type::U64 => *(ptr as *mut u64) = val as u64,
            mem_type::NULL => {}
            _ => return false,
        }
    }
    true
}

/// Write a value in its file representation, checking its range like the C++ assertions.
pub fn write_file(d: &mut MemoryDumper, file: u8, x: i64) -> Result<(), ConvError> {
    match file {
        file_type::I8 if (-128..=127).contains(&x) => d.write_byte(x as u8),
        file_type::U8 if (0..=255).contains(&x) => d.write_byte(x as u8),
        file_type::I16 if (-32768..=32767).contains(&x) => d.write_u16(x as u16),
        file_type::U16 | file_type::STRING_ID if (0..=65535).contains(&x) => d.write_u16(x as u16),
        file_type::I32 | file_type::U32 => d.write_u32(x as u32),
        file_type::I64 | file_type::U64 => d.write_u64(x as u64),
        _ => return Err(ConvError::Internal),
    }
    Ok(())
}

/// Read a value in its file representation. String ids are returned raw (they are remapped in C++).
pub fn read_file<S: Source>(rb: &mut ReadBuffer<S>, file: u8) -> Result<i64, ConvError> {
    Ok(match file {
        file_type::I8 => rb.read_byte()? as i8 as i64,
        file_type::U8 => rb.read_byte()? as i64,
        file_type::I16 => rb.read_u16()? as i16 as i64,
        file_type::U16 | file_type::STRING_ID => rb.read_u16()? as i64,
        file_type::I32 => rb.read_u32()? as i32 as i64,
        file_type::U32 => rb.read_u32()? as i64,
        file_type::I64 => rb.read_u64()? as i64,
        file_type::U64 => rb.read_u64()? as i64,
        _ => return Err(ConvError::Internal),
    })
}

/// Save `len` variables of memory type `mem` starting at `ptr` as file type `file` (`SlCopyInternal`).
///
/// # Safety
/// `ptr` must point to `len` valid values of type `mem`.
pub unsafe fn save_array(d: &mut MemoryDumper, ptr: *const u8, len: usize, file: u8, mem: u8) -> Result<(), ConvError> {
    let size = mem_size(mem).ok_or(ConvError::Internal)?;
    if file_size(file) == Some(1) && size == 1 && mem != mem_type::BOOL {
        // Same representation in memory and file: plain copy.
        unsafe { d.write_bytes(std::slice::from_raw_parts(ptr, len)) };
        return Ok(());
    }
    for i in 0..len {
        let x = unsafe { read_mem(ptr.add(i * size), mem) }.ok_or(ConvError::Internal)?;
        write_file(d, file, x)?;
    }
    Ok(())
}

/// Load `len` variables stored as file type `file` into memory of type `mem` at `ptr` (`SlCopyInternal`).
/// String ids are not remapped and must not be passed here.
///
/// # Safety
/// `ptr` must point to `len` writable values of type `mem`.
pub unsafe fn load_array<S: Source>(rb: &mut ReadBuffer<S>, ptr: *mut u8, len: usize, file: u8, mem: u8) -> Result<(), ConvError> {
    let size = mem_size(mem).ok_or(ConvError::Internal)?;
    if file == file_type::STRING_ID {
        return Err(ConvError::Internal);
    }
    if file_size(file) == Some(1) && size == 1 && mem != mem_type::BOOL {
        unsafe { rb.read_bytes(std::slice::from_raw_parts_mut(ptr, len))? };
        return Ok(());
    }
    for i in 0..len {
        let x = read_file(rb, file)?;
        if !unsafe { write_mem(ptr.add(i * size), mem, x) } {
            return Err(ConvError::Internal);
        }
    }
    Ok(())
}

pub mod ffi {
    //! C ABI. Status codes: 0 ok, 1-3 stream errors (see stream.rs), 8 internal error.
    use super::*;
    use crate::saveload::stream::ffi::RttdReadBuffer;

    fn status(r: Result<(), ConvError>) -> i32 {
        match r {
            Ok(()) => 0,
            Err(ConvError::Stream(StreamError::EndOfStream)) => 1,
            Err(ConvError::Stream(StreamError::Callback)) => 2,
            Err(ConvError::Stream(StreamError::BadGamma)) => 3,
            Err(ConvError::Internal) => 8,
        }
    }

    /// `ReadValue` for numeric types; `*ok` is false for other types.
    ///
    /// # Safety
    /// See `read_mem`; `ok` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_read_value(ptr: *const u8, mem: u8, ok: *mut bool) -> i64 {
        let v = unsafe { read_mem(ptr, mem) };
        unsafe { *ok = v.is_some() };
        v.unwrap_or(0)
    }

    /// `WriteValue` for numeric types; returns false for other types.
    ///
    /// # Safety
    /// See `write_mem`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_write_value(ptr: *mut u8, mem: u8, val: i64) -> bool {
        unsafe { write_mem(ptr, mem, val) }
    }

    /// # Safety
    /// `d` must be a live dumper; see `save_array`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_conv_save_array(d: *mut MemoryDumper, ptr: *const u8, len: usize, file: u8, mem: u8) -> i32 {
        unsafe { status(save_array(&mut *d, ptr, len, file, mem)) }
    }

    /// # Safety
    /// `rb` must be a live read buffer; see `load_array`.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_conv_load_array(rb: *mut RttdReadBuffer, ptr: *mut u8, len: usize, file: u8, mem: u8) -> i32 {
        unsafe { status(load_array(&mut *rb, ptr, len, file, mem)) }
    }

    /// Read a raw file value (string ids unmapped).
    ///
    /// # Safety
    /// `rb` and `out` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_conv_read_file(rb: *mut RttdReadBuffer, file: u8, out: *mut i64) -> i32 {
        unsafe {
            status(read_file(&mut *rb, file).map(|v| {
                *out = v;
            }))
        }
    }

    /// Write a file value with the range checks of the C++ code.
    ///
    /// # Safety
    /// `d` must be valid.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_conv_write_file(d: *mut MemoryDumper, file: u8, x: i64) -> i32 {
        unsafe { status(write_file(&mut *d, file, x)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_arrays() {
        let src: [i32; 5] = [-3, 0, 7, 1 << 20, -(1 << 30)];
        let mut d = MemoryDumper::new();
        unsafe { save_array(&mut d, src.as_ptr() as *const u8, 5, file_type::I32, mem_type::I32).unwrap() };
        // Memory i32 saved as i64 in the file, loaded back into i64.
        unsafe { save_array(&mut d, src.as_ptr() as *const u8, 5, file_type::I64, mem_type::I32).unwrap() };
        let bytes: [u8; 3] = [1, 200, 255];
        unsafe { save_array(&mut d, bytes.as_ptr(), 3, file_type::U8, mem_type::U8).unwrap() };
        let flags = [true, false];
        unsafe { save_array(&mut d, flags.as_ptr() as *const u8, 2, file_type::I8, mem_type::BOOL).unwrap() };
        let all: Vec<u8> = d.chunks().flatten().copied().collect();
        assert_eq!(all.len(), 5 * 4 + 5 * 8 + 3 + 2);
        assert_eq!(&all[..4], &(-3i32).to_be_bytes());

        let mut rb = ReadBuffer::new(&all[..]);
        let mut a = [0i32; 5];
        let mut b = [0i64; 5];
        let mut c = [0u8; 3];
        let mut f = [false; 2];
        unsafe {
            load_array(&mut rb, a.as_mut_ptr() as *mut u8, 5, file_type::I32, mem_type::I32).unwrap();
            load_array(&mut rb, b.as_mut_ptr() as *mut u8, 5, file_type::I64, mem_type::I64).unwrap();
            load_array(&mut rb, c.as_mut_ptr(), 3, file_type::U8, mem_type::U8).unwrap();
            load_array(&mut rb, f.as_mut_ptr() as *mut u8, 2, file_type::I8, mem_type::BOOL).unwrap();
        }
        assert_eq!(a, src);
        assert_eq!(b, src.map(|v| v as i64));
        assert_eq!(c, bytes);
        assert_eq!(f, flags);
    }

    #[test]
    fn range_checks_and_sign_extension() {
        let mut d = MemoryDumper::new();
        assert_eq!(write_file(&mut d, file_type::U8, 256), Err(ConvError::Internal));
        assert_eq!(write_file(&mut d, file_type::I16, -40000), Err(ConvError::Internal));
        write_file(&mut d, file_type::I16, -2).unwrap();
        write_file(&mut d, file_type::U16, 65535).unwrap();
        let all: Vec<u8> = d.chunks().flatten().copied().collect();
        let mut rb = ReadBuffer::new(&all[..]);
        assert_eq!(read_file(&mut rb, file_type::I16), Ok(-2));
        assert_eq!(read_file(&mut rb, file_type::U16), Ok(65535));
        // U32 file value into an i16 memory field truncates like C++.
        let mut v: i16 = 0;
        assert!(unsafe { write_mem(&mut v as *mut i16 as *mut u8, mem_type::I16, 0x1_FFFF) });
        assert_eq!(v, -1);
    }
}
