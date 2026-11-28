/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Self-describing "table" chunks: header parsing (`SlTableHeader`) and generic decoding of
//! elements, without knowing the C++ structures they come from.

use super::container::{Error, Reader};
use std::fmt;

/// File type of a field (`VarFileType`); value stored in the low 4 bits of the type byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    I8 = 1,
    U8 = 2,
    I16 = 3,
    U16 = 4,
    I32 = 5,
    U32 = 6,
    I64 = 7,
    U64 = 8,
    StringId = 9,
    String = 10,
    Struct = 11,
}

impl FileType {
    fn from_u8(v: u8) -> Option<Self> {
        use FileType::*;
        Some(match v {
            1 => I8,
            2 => U8,
            3 => I16,
            4 => U16,
            5 => I32,
            6 => U32,
            7 => I64,
            8 => U64,
            9 => StringId,
            10 => String,
            11 => Struct,
            _ => return None,
        })
    }
}

/// Bit of the type byte telling the field is preceded by a length (`SavegameFileType::HAS_FIELD_LENGTH_BIT`).
const HAS_FIELD_LENGTH: u8 = 1 << 4;

/// A field of a table header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: FileType,
    /// The field is a list (array, vector, string, struct list) preceded by its length.
    pub has_length: bool,
    /// Fields of a struct field.
    pub sub: Vec<Field>,
}

/// A decoded value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    UInt(u64),
    Str(Vec<u8>),
    List(Vec<Value>),
    Struct(Vec<Value>),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Int(v) => write!(f, "{v}"),
            Value::UInt(v) => write!(f, "{v}"),
            Value::Str(s) => write!(f, "{:?}", String::from_utf8_lossy(s)),
            Value::List(l) => write!(f, "[{} items]", l.len()),
            Value::Struct(s) => write!(f, "{{{} fields}}", s.len()),
        }
    }
}

fn read_string(r: &mut Reader) -> Result<Vec<u8>, Error> {
    let len = r.gamma()? as usize;
    Ok(r.bytes(len)?.to_vec())
}

fn parse_fields(r: &mut Reader) -> Result<Vec<Field>, Error> {
    let mut fields = Vec::new();
    loop {
        let t = r.byte()?;
        if t == 0 {
            break;
        }
        let ty = FileType::from_u8(t & 0x0F).ok_or_else(|| Error::Corrupt(format!("unknown field type {t:#x}")))?;
        let name = String::from_utf8_lossy(&read_string(r)?).into_owned();
        fields.push(Field { name, ty, has_length: t & HAS_FIELD_LENGTH != 0, sub: Vec::new() });
    }
    // Sub-tables follow, depth first, in field order.
    for f in fields.iter_mut().filter(|f| f.ty == FileType::Struct) {
        f.sub = parse_fields(r)?;
    }
    Ok(fields)
}

/// Parse a table header.
pub fn parse_header(header: &[u8]) -> Result<Vec<Field>, Error> {
    let mut r = Reader::new(header);
    let fields = parse_fields(&mut r)?;
    if !r.is_empty() {
        return Err(Error::Corrupt("trailing bytes after table header".into()));
    }
    Ok(fields)
}

fn read_scalar(r: &mut Reader, ty: FileType) -> Result<Value, Error> {
    let be = |b: &[u8]| b.iter().fold(0u64, |acc, &x| (acc << 8) | x as u64);
    Ok(match ty {
        FileType::I8 => Value::Int(r.byte()? as i8 as i64),
        FileType::U8 => Value::UInt(r.byte()? as u64),
        FileType::I16 => Value::Int(be(r.bytes(2)?) as u16 as i16 as i64),
        FileType::U16 | FileType::StringId => Value::UInt(be(r.bytes(2)?)),
        FileType::I32 => Value::Int(be(r.bytes(4)?) as u32 as i32 as i64),
        FileType::U32 => Value::UInt(be(r.bytes(4)?)),
        FileType::I64 => Value::Int(be(r.bytes(8)?) as i64),
        FileType::U64 => Value::UInt(be(r.bytes(8)?)),
        FileType::String => Value::Str(read_string(r)?),
        FileType::Struct => unreachable!("structs are decoded by decode_fields"),
    })
}

fn decode_fields(r: &mut Reader, fields: &[Field]) -> Result<Vec<Value>, Error> {
    fields
        .iter()
        .map(|f| match (f.ty, f.has_length) {
            (FileType::Struct, _) => {
                let n = r.gamma()?;
                (0..n).map(|_| decode_fields(r, &f.sub).map(Value::Struct)).collect::<Result<_, _>>().map(Value::List)
            }
            (FileType::String, _) => read_scalar(r, FileType::String),
            (ty, true) => {
                let n = r.gamma()?;
                (0..n).map(|_| read_scalar(r, ty)).collect::<Result<_, _>>().map(Value::List)
            }
            (ty, false) => read_scalar(r, ty),
        })
        .collect()
}

/// Decode one element of a table chunk. Returns the values and the number of trailing bytes that
/// were not described by the header (some chunk handlers append extra data).
pub fn decode_element(fields: &[Field], data: &[u8]) -> Result<(Vec<Value>, usize), Error> {
    let mut r = Reader::new(data);
    let values = decode_fields(&mut r, fields)?;
    Ok((values, data.len() - r.pos()))
}

/// Compare two decoded elements; calls `report(path, a, b)` for every differing leaf.
pub fn diff_values(prefix: &str, fields: &[Field], a: &[Value], b: &[Value], report: &mut dyn FnMut(&str, &Value, &Value)) {
    for ((f, va), vb) in fields.iter().zip(a).zip(b) {
        let path = format!("{prefix}.{}", f.name);
        diff_value(&path, f, va, vb, report);
    }
}

fn diff_value(path: &str, f: &Field, a: &Value, b: &Value, report: &mut dyn FnMut(&str, &Value, &Value)) {
    match (a, b) {
        (Value::List(la), Value::List(lb)) if la.len() == lb.len() => {
            for (i, (ea, eb)) in la.iter().zip(lb).enumerate() {
                diff_value(&format!("{path}[{i}]"), f, ea, eb, report);
            }
        }
        (Value::Struct(sa), Value::Struct(sb)) => diff_values(path, &f.sub, sa, sb, report),
        _ if a != b => report(path, a, b),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::saveload::container::write_gamma;

    fn push_field(h: &mut Vec<u8>, t: u8, name: &str) {
        h.push(t);
        write_gamma(h, name.len() as u32);
        h.extend_from_slice(name.as_bytes());
    }

    #[test]
    fn header_and_element() {
        let mut h = Vec::new();
        push_field(&mut h, 5, "date");
        push_field(&mut h, 10 | HAS_FIELD_LENGTH, "id");
        push_field(&mut h, 11 | HAS_FIELD_LENGTH, "subs");
        push_field(&mut h, 4 | HAS_FIELD_LENGTH, "arr");
        h.push(0);
        push_field(&mut h, 2, "x");
        h.push(0);
        let fields = parse_header(&h).unwrap();
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[2].sub[0].name, "x");

        let mut e = vec![0xFF, 0xFF, 0xFF, 0xFE];
        e.extend_from_slice(&[3, b'a', b'b', b'c']);
        e.extend_from_slice(&[2, 7, 8]);
        e.extend_from_slice(&[1, 0x12, 0x34]);
        e.push(0xAA);
        let (v, rest) = decode_element(&fields, &e).unwrap();
        assert_eq!(rest, 1);
        assert_eq!(v[0], Value::Int(-2));
        assert_eq!(v[1], Value::Str(b"abc".to_vec()));
        assert_eq!(v[2], Value::List(vec![Value::Struct(vec![Value::UInt(7)]), Value::Struct(vec![Value::UInt(8)])]));
        assert_eq!(v[3], Value::List(vec![Value::UInt(0x1234)]));

        let mut v2 = v.clone();
        v2[2] = Value::List(vec![Value::Struct(vec![Value::UInt(7)]), Value::Struct(vec![Value::UInt(9)])]);
        let mut diffs = Vec::new();
        diff_values("T", &fields, &v, &v2, &mut |p, _, _| diffs.push(p.to_owned()));
        assert_eq!(diffs, vec!["T.subs[1].x"]);
    }
}
