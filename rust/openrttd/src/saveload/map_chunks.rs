/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Map chunks (`src/saveload/map_sl.cpp`): MAPS (dimensions) and one RIFF chunk per tile layer.

use super::container::{Error, Savegame};
use super::table::{Value, decode_element, parse_header};
use super::version;
use crate::map::{MapState, TileBase, TileExtended};

/// A per-tile layer of the map and the chunk storing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Type,
    Height,
    M1,
    M2,
    M3,
    M4,
    M5,
    M6,
    M7,
    M8,
}

impl Layer {
    pub const ALL: [Layer; 10] = [Layer::Type, Layer::Height, Layer::M1, Layer::M2, Layer::M3, Layer::M4, Layer::M5, Layer::M6, Layer::M7, Layer::M8];

    /// Chunk id, in the order the chunks are saved.
    pub fn chunk_id(self) -> &'static [u8; 4] {
        match self {
            Layer::Type => b"MAPT",
            Layer::Height => b"MAPH",
            Layer::M1 => b"MAPO",
            Layer::M2 => b"MAP2",
            Layer::M3 => b"M3LO",
            Layer::M4 => b"M3HI",
            Layer::M5 => b"MAP5",
            Layer::M6 => b"MAPE",
            Layer::M7 => b"MAP7",
            Layer::M8 => b"MAP8",
        }
    }

    /// Size of one tile in the current savegame format.
    pub fn width(self) -> usize {
        match self {
            Layer::M2 | Layer::M8 => 2,
            _ => 1,
        }
    }

    fn get(self, b: &TileBase, e: &TileExtended) -> u16 {
        match self {
            Layer::Type => b.type_ as u16,
            Layer::Height => b.height as u16,
            Layer::M1 => b.m1 as u16,
            Layer::M2 => b.m2,
            Layer::M3 => b.m3 as u16,
            Layer::M4 => b.m4 as u16,
            Layer::M5 => b.m5 as u16,
            Layer::M6 => e.m6 as u16,
            Layer::M7 => e.m7 as u16,
            Layer::M8 => e.m8,
        }
    }

    fn set(self, b: &mut TileBase, e: &mut TileExtended, v: u16) {
        match self {
            Layer::Type => b.type_ = v as u8,
            Layer::Height => b.height = v as u8,
            Layer::M1 => b.m1 = v as u8,
            Layer::M2 => b.m2 = v,
            Layer::M3 => b.m3 = v as u8,
            Layer::M4 => b.m4 = v as u8,
            Layer::M5 => b.m5 = v as u8,
            Layer::M6 => e.m6 = v as u8,
            Layer::M7 => e.m7 = v as u8,
            Layer::M8 => e.m8 = v,
        }
    }
}

fn tiles_mut(map: &mut MapState) -> (&mut [TileBase], &mut [TileExtended]) {
    let n = map.size as usize;
    if map.base_tiles.is_null() {
        return (&mut [], &mut []);
    }
    // SAFETY: both arrays were allocated with `size` elements by `MapState::allocate`.
    unsafe { (std::slice::from_raw_parts_mut(map.base_tiles, n), std::slice::from_raw_parts_mut(map.extended_tiles, n)) }
}

/// Serialise a layer as stored in its RIFF chunk (big endian for 16 bit layers).
pub fn encode_layer(map: &MapState, layer: Layer) -> Vec<u8> {
    let mut out = Vec::with_capacity(map.size as usize * layer.width());
    for (b, e) in map.base_tiles().iter().zip(map.extended_tiles()) {
        let v = layer.get(b, e);
        if layer.width() == 2 {
            out.extend_from_slice(&v.to_be_bytes());
        } else {
            out.push(v as u8);
        }
    }
    out
}

/// Load a layer from its RIFF chunk payload, handling older savegame encodings.
pub fn decode_layer(map: &mut MapState, layer: Layer, data: &[u8], sl_version: u16) -> Result<(), Error> {
    let n = map.size as usize;
    let (base, ext) = tiles_mut(map);
    let mismatch = |expected: usize| Error::Corrupt(format!("{} has {} bytes, expected {expected}", String::from_utf8_lossy(layer.chunk_id()), data.len()));
    match layer {
        // Before BigMap, m2 was stored as 8 bits.
        Layer::M2 if sl_version < version::BigMap => {
            if data.len() != n {
                return Err(mismatch(n));
            }
            for i in 0..n {
                base[i].m2 = data[i] as u16;
            }
        }
        // Before BridgeWormhole, m6 was stored as 2 bits per tile, 4 tiles per byte.
        Layer::M6 if sl_version < version::BridgeWormhole => {
            if data.len() * 4 != n {
                return Err(mismatch(n / 4));
            }
            for (i, b) in data.iter().enumerate() {
                for k in 0..4 {
                    ext[i * 4 + k].m6 = (b >> (2 * k)) & 3;
                }
            }
        }
        _ if layer.width() == 2 => {
            if data.len() != n * 2 {
                return Err(mismatch(n * 2));
            }
            for i in 0..n {
                layer.set(&mut base[i], &mut ext[i], u16::from_be_bytes([data[2 * i], data[2 * i + 1]]));
            }
        }
        _ => {
            if data.len() != n {
                return Err(mismatch(n));
            }
            for i in 0..n {
                layer.set(&mut base[i], &mut ext[i], data[i] as u16);
            }
        }
    }
    Ok(())
}

/// Read the map dimensions from the MAPS chunk (table format, `RiffToArray` and later).
pub fn map_dimensions(save: &Savegame) -> Result<(u32, u32), Error> {
    let chunk = save.chunk(b"MAPS").ok_or_else(|| Error::Corrupt("no MAPS chunk".into()))?;
    let header = chunk.header.as_deref().ok_or_else(|| Error::Corrupt("MAPS is not a table (savegame too old for this reader)".into()))?;
    let fields = parse_header(header)?;
    let element = chunk.elements.first().ok_or_else(|| Error::Corrupt("empty MAPS chunk".into()))?;
    let (values, _) = decode_element(&fields, &element.data)?;
    let get = |name: &str| -> Result<u32, Error> {
        match fields.iter().position(|f| f.name == name).map(|i| &values[i]) {
            Some(Value::UInt(v)) => Ok(*v as u32),
            _ => Err(Error::Corrupt(format!("MAPS.{name} missing"))),
        }
    };
    Ok((get("dim_x")?, get("dim_y")?))
}

/// Load the whole map of a savegame into `map`.
pub fn load_map(save: &Savegame, map: &mut MapState) -> Result<(), Error> {
    let (x, y) = map_dimensions(save)?;
    map.allocate(x, y).map_err(|_| Error::Corrupt(format!("invalid map size {x}x{y}")))?;
    for layer in Layer::ALL {
        let chunk = save.chunk(layer.chunk_id()).ok_or_else(|| Error::Corrupt(format!("missing chunk {}", String::from_utf8_lossy(layer.chunk_id()))))?;
        decode_layer(map, layer, &chunk.riff, save.version)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_roundtrip() {
        let mut m = MapState::empty();
        m.allocate(64, 64).unwrap();
        {
            let (b, e) = tiles_mut(&mut m);
            for i in 0..b.len() {
                b[i].type_ = (i % 251) as u8;
                b[i].m2 = (i * 7) as u16;
                e[i].m8 = (i * 13) as u16;
                e[i].m6 = (i % 4) as u8;
            }
        }
        let mut copy = MapState::empty();
        copy.allocate(64, 64).unwrap();
        for layer in Layer::ALL {
            let data = encode_layer(&m, layer);
            assert_eq!(data.len(), 4096 * layer.width());
            decode_layer(&mut copy, layer, &data, version::CURRENT).unwrap();
        }
        assert_eq!(copy.base_tiles(), m.base_tiles());
        assert_eq!(copy.extended_tiles(), m.extended_tiles());

        // Old 2-bit m6 packing.
        let packed: Vec<u8> = (0..1024).map(|_| 0b11_10_01_00).collect();
        decode_layer(&mut copy, Layer::M6, &packed, version::BridgeWormhole - 1).unwrap();
        assert_eq!(copy.extended_tiles()[..4].iter().map(|e| e.m6).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
        assert!(decode_layer(&mut copy, Layer::M5, &[0; 10], version::CURRENT).is_err());
    }
}
