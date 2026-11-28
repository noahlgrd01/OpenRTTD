/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Savegame container: file header, decompression and chunk structure
//! (`SaveOrLoad`, `SlLoadChunks`, `SlLoadChunk` and `SlIterateArray` in `src/saveload/saveload.cpp`).
//!
//! This level does not interpret chunk contents; it gives access to the raw elements of each chunk.

use super::compression::{Codec, Method, StepResult};
use super::lzo;
use std::fmt;

/// Compression format of a savegame, identified by the 4 byte tag at the start of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// "OTTD"
    Lzo,
    /// "OTTN"
    None,
    /// "OTTZ"
    Zlib,
    /// "OTTX"
    Lzma,
}

impl Format {
    pub fn from_tag(tag: &[u8]) -> Option<Self> {
        Some(match tag {
            b"OTTD" => Format::Lzo,
            b"OTTN" => Format::None,
            b"OTTZ" => Format::Zlib,
            b"OTTX" => Format::Lzma,
            _ => return None,
        })
    }

    pub fn tag(self) -> &'static [u8; 4] {
        match self {
            Format::Lzo => b"OTTD",
            Format::None => b"OTTN",
            Format::Zlib => b"OTTZ",
            Format::Lzma => b"OTTX",
        }
    }
}

/// Errors while reading a savegame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    UnknownFormat,
    Truncated,
    Corrupt(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnknownFormat => write!(f, "unknown savegame format"),
            Error::Truncated => write!(f, "savegame is truncated"),
            Error::Corrupt(m) => write!(f, "corrupt savegame: {m}"),
        }
    }
}

impl std::error::Error for Error {}

/// Chunk type (`ChunkType`), stored in the low 4 bits of the chunk type byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkType {
    Riff = 0,
    Array = 1,
    SparseArray = 2,
    Table = 3,
    SparseTable = 4,
}

impl ChunkType {
    fn from_byte(m: u8) -> Option<Self> {
        Some(match m & 0xF {
            0 => ChunkType::Riff,
            1 => ChunkType::Array,
            2 => ChunkType::SparseArray,
            3 => ChunkType::Table,
            4 => ChunkType::SparseTable,
            _ => return None,
        })
    }

    pub fn is_table(self) -> bool {
        matches!(self, ChunkType::Table | ChunkType::SparseTable)
    }

    pub fn is_sparse(self) -> bool {
        matches!(self, ChunkType::SparseArray | ChunkType::SparseTable)
    }
}

/// One element of an array chunk.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Element {
    /// Array index (implicit for dense arrays, stored for sparse ones).
    pub index: u32,
    /// Element payload (without the length and sparse index).
    pub data: Vec<u8>,
}

/// A chunk of the savegame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub id: [u8; 4],
    pub kind: ChunkType,
    /// Table header (table chunks only).
    pub header: Option<Vec<u8>>,
    /// Elements of array/table chunks; empty-payload elements are kept (they mark gaps).
    pub elements: Vec<Element>,
    /// Payload of RIFF chunks.
    pub riff: Vec<u8>,
}

impl Chunk {
    pub fn name(&self) -> String {
        String::from_utf8_lossy(&self.id).into_owned()
    }
}

/// A parsed savegame.
#[derive(Debug, Clone)]
pub struct Savegame {
    pub format: Format,
    /// Savegame version (`SaveLoadVersion`).
    pub version: u16,
    pub minor_version: u8,
    pub chunks: Vec<Chunk>,
}

impl Savegame {
    pub fn chunk(&self, id: &[u8; 4]) -> Option<&Chunk> {
        self.chunks.iter().find(|c| &c.id == id)
    }
}

/// Decompress the body of a savegame (everything after the 8 byte header).
pub fn decompress(format: Format, version: u16, body: &[u8]) -> Result<Vec<u8>, Error> {
    match format {
        Format::None => Ok(body.to_vec()),
        Format::Lzo => decompress_lzo(version, body),
        Format::Zlib => decompress_stream(Method::Zlib, body),
        Format::Lzma => decompress_stream(Method::Lzma, body),
    }
}

fn decompress_stream(method: Method, mut body: &[u8]) -> Result<Vec<u8>, Error> {
    let mut codec = Codec::new(method, false, 0).ok_or_else(|| Error::Corrupt("cannot initialise decompressor".into()))?;
    let mut out = Vec::with_capacity(body.len() * 4);
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let (res, consumed, produced) = codec.step(body, &mut buf, false);
        out.extend_from_slice(&buf[..produced]);
        body = &body[consumed..];
        match res {
            StepResult::StreamEnd => return Ok(out),
            StepResult::Error => return Err(if body.is_empty() { Error::Truncated } else { Error::Corrupt("decompression failed".into()) }),
            StepResult::Ok => {}
        }
    }
}

/// LZO savegames are a sequence of blocks: checksum, size, compressed data (`LZOLoadFilter`).
fn decompress_lzo(version: u16, mut body: &[u8]) -> Result<Vec<u8>, Error> {
    const LZO_BUFFER_SIZE: usize = 8192;
    let mut out = Vec::new();
    let mut block = vec![0u8; LZO_BUFFER_SIZE];
    while !body.is_empty() {
        if body.len() < 8 {
            return Err(Error::Truncated);
        }
        let raw_size = [body[4], body[5], body[6], body[7]];
        let (checksum, size) = if version == 0 {
            (u32::from_le_bytes(body[0..4].try_into().unwrap()), u32::from_le_bytes(raw_size) as usize)
        } else {
            (u32::from_be_bytes(body[0..4].try_into().unwrap()), u32::from_be_bytes(raw_size) as usize)
        };
        let data = body.get(8..8 + size).ok_or(Error::Truncated)?;
        // The checksum covers the size field as stored in the file followed by the data.
        let mut summed = raw_size.to_vec();
        summed.extend_from_slice(data);
        if lzo::lzo_adler32(0, &summed) != checksum {
            return Err(Error::Corrupt("bad LZO checksum".into()));
        }
        let n = lzo::decompress(data, &mut block).map_err(|e| Error::Corrupt(format!("LZO: {e:?}")))?;
        out.extend_from_slice(&block[..n]);
        body = &body[8 + size..];
    }
    Ok(out)
}

/// Byte reader over the decompressed savegame.
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    pub fn byte(&mut self) -> Result<u8, Error> {
        let b = *self.data.get(self.pos).ok_or(Error::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let s = self.data.get(self.pos..self.pos + n).ok_or(Error::Truncated)?;
        self.pos += n;
        Ok(s)
    }

    pub fn u16_be(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    pub fn u32_be(&mut self) -> Result<u32, Error> {
        Ok(u32::from_be_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    /// Variable length integer (`SlReadSimpleGamma`).
    pub fn gamma(&mut self) -> Result<u32, Error> {
        let mut i = self.byte()? as u32;
        if i & 0x80 != 0 {
            i &= !0x80;
            if i & 0x40 != 0 {
                i &= !0x40;
                if i & 0x20 != 0 {
                    i &= !0x20;
                    if i & 0x10 != 0 {
                        i &= !0x10;
                        if i & 0x08 != 0 {
                            return Err(Error::Corrupt("unsupported gamma".into()));
                        }
                        i = self.byte()? as u32;
                    }
                    i = (i << 8) | self.byte()? as u32;
                }
                i = (i << 8) | self.byte()? as u32;
            }
            i = (i << 8) | self.byte()? as u32;
        }
        Ok(i)
    }
}

/// Encode a variable length integer (`SlWriteSimpleGamma`).
pub fn write_gamma(out: &mut Vec<u8>, i: u32) {
    if i >= 1 << 7 {
        if i >= 1 << 14 {
            if i >= 1 << 21 {
                if i >= 1 << 28 {
                    out.push(0xF0);
                    out.push((i >> 24) as u8);
                } else {
                    out.push(0xE0 | (i >> 24) as u8);
                }
                out.push((i >> 16) as u8);
            } else {
                out.push(0xC0 | (i >> 16) as u8);
            }
            out.push((i >> 8) as u8);
        } else {
            out.push(0x80 | (i >> 8) as u8);
        }
    }
    out.push(i as u8);
}

fn read_chunk(r: &mut Reader, id: [u8; 4]) -> Result<Chunk, Error> {
    let m = r.byte()?;
    let kind = ChunkType::from_byte(m).ok_or_else(|| Error::Corrupt(format!("invalid chunk type {m:#x} in {}", String::from_utf8_lossy(&id))))?;
    let mut chunk = Chunk { id, kind, header: None, elements: Vec::new(), riff: Vec::new() };
    if kind == ChunkType::Riff {
        let mut len = ((r.byte()? as usize) << 16) | (((m >> 4) as usize) << 24);
        len += r.u16_be()? as usize;
        chunk.riff = r.bytes(len)?.to_vec();
        return Ok(chunk);
    }

    let mut next_index = 0u32;
    let mut first = true;
    loop {
        let length = r.gamma()? as usize;
        if length == 0 {
            if first && kind.is_table() {
                return Err(Error::Corrupt("table chunk without header".into()));
            }
            return Ok(chunk);
        }
        let mut payload = Reader::new(r.bytes(length - 1)?);
        if first && kind.is_table() {
            chunk.header = Some(payload.data.to_vec());
            first = false;
            continue;
        }
        first = false;
        let index = if kind.is_sparse() {
            payload.gamma()?
        } else {
            next_index += 1;
            next_index - 1
        };
        chunk.elements.push(Element { index, data: payload.data[payload.pos..].to_vec() });
    }
}

/// Parse the decompressed chunk stream.
pub fn parse_chunks(data: &[u8]) -> Result<Vec<Chunk>, Error> {
    let mut r = Reader::new(data);
    let mut chunks = Vec::new();
    loop {
        let id: [u8; 4] = r.bytes(4)?.try_into().unwrap();
        if id == [0; 4] {
            return Ok(chunks);
        }
        chunks.push(read_chunk(&mut r, id)?);
    }
}

/// Read a complete savegame file.
pub fn read_savegame(file: &[u8]) -> Result<Savegame, Error> {
    if file.len() < 8 {
        return Err(Error::Truncated);
    }
    let format = Format::from_tag(&file[0..4]).ok_or(Error::UnknownFormat)?;
    let v = u32::from_be_bytes(file[4..8].try_into().unwrap());
    let version = (v >> 16) as u16;
    let minor_version = ((v >> 8) & 0xFF) as u8;
    let data = decompress(format, version, &file[8..])?;
    let chunks = parse_chunks(&data)?;
    Ok(Savegame { format, version, minor_version, chunks })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gamma_roundtrip() {
        for i in [0u32, 1, 127, 128, 16383, 16384, (1 << 21) - 1, 1 << 21, (1 << 28) - 1, 1 << 28, u32::MAX] {
            let mut v = Vec::new();
            write_gamma(&mut v, i);
            let mut r = Reader::new(&v);
            assert_eq!(r.gamma().unwrap(), i);
            assert!(r.is_empty());
        }
    }

    fn element(out: &mut Vec<u8>, payload: &[u8]) {
        write_gamma(out, payload.len() as u32 + 1);
        out.extend_from_slice(payload);
    }

    #[test]
    fn parse_all_chunk_types() {
        let mut d = Vec::new();
        // RIFF chunk of 3 bytes.
        d.extend_from_slice(b"RIFF");
        d.extend_from_slice(&[0x00, 0x00, 0x00, 0x03, 1, 2, 3]);
        // Table with header and two elements.
        d.extend_from_slice(b"TABL");
        d.push(3);
        element(&mut d, b"hdr");
        element(&mut d, b"a");
        element(&mut d, b"bc");
        d.push(0);
        // Sparse array with index 5.
        d.extend_from_slice(b"SPAR");
        d.push(2);
        element(&mut d, &[5, 9, 9]);
        d.push(0);
        d.extend_from_slice(&[0, 0, 0, 0]);

        let chunks = parse_chunks(&d).unwrap();
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].riff, vec![1, 2, 3]);
        assert_eq!(chunks[1].header.as_deref(), Some(&b"hdr"[..]));
        assert_eq!(chunks[1].elements[1], Element { index: 1, data: b"bc".to_vec() });
        assert_eq!(chunks[2].elements[0], Element { index: 5, data: vec![9, 9] });
    }

    #[test]
    fn lzo_container() {
        let payload = b"OpenRTTD savegame payload ".repeat(1000);
        let mut body = Vec::new();
        for block in payload.chunks(8192) {
            let packed = lzo::compress(block);
            let size = (packed.len() as u32).to_be_bytes();
            let mut summed = size.to_vec();
            summed.extend_from_slice(&packed);
            body.extend_from_slice(&lzo::lzo_adler32(0, &summed).to_be_bytes());
            body.extend_from_slice(&size);
            body.extend_from_slice(&packed);
        }
        assert_eq!(decompress(Format::Lzo, 300, &body).unwrap(), payload);
        body[10] ^= 0xFF;
        assert!(decompress(Format::Lzo, 300, &body).is_err());
    }
}
