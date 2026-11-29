/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of string helpers of `src/string.cpp` and `src/core/utf8.cpp`.

/// `DecodeUtf8`: decode one character; returns its length and value, or `None` for an invalid sequence.
pub fn decode_utf8(buf: &[u8]) -> Option<(usize, u32)> {
    let part = |b: u8| b & 0xC0 == 0x80;
    let b0 = *buf.first()?;
    if b0 & 0x80 == 0 {
        return Some((1, b0 as u32));
    }
    if buf.len() >= 2 && b0 >> 5 == 6 {
        if part(buf[1]) {
            let c = ((b0 as u32 & 0x1F) << 6) | (buf[1] as u32 & 0x3F);
            if c >= 0x80 {
                return Some((2, c));
            }
        }
    } else if buf.len() >= 3 && b0 >> 4 == 14 {
        if part(buf[1]) && part(buf[2]) {
            let c = ((b0 as u32 & 0x0F) << 12) | ((buf[1] as u32 & 0x3F) << 6) | (buf[2] as u32 & 0x3F);
            if c >= 0x800 {
                return Some((3, c));
            }
        }
    } else if buf.len() >= 4 && b0 >> 3 == 30 && part(buf[1]) && part(buf[2]) && part(buf[3]) {
        let c = ((b0 as u32 & 0x07) << 18) | ((buf[1] as u32 & 0x3F) << 12) | ((buf[2] as u32 & 0x3F) << 6) | (buf[3] as u32 & 0x3F);
        if (0x10000..=0x10FFFF).contains(&c) {
            return Some((4, c));
        }
    }
    None
}

/// `EncodeUtf8` (`StringBuilder::PutUtf8`); surrogates are encoded like any other code point.
pub fn encode_utf8(out: &mut Vec<u8>, c: u32) {
    if c < 0x80 {
        out.push(c as u8);
    } else if c < 0x800 {
        out.extend_from_slice(&[0xC0 | (c >> 6) as u8, 0x80 | (c & 0x3F) as u8]);
    } else if c < 0x10000 {
        out.extend_from_slice(&[0xE0 | (c >> 12) as u8, 0x80 | ((c >> 6) & 0x3F) as u8, 0x80 | (c & 0x3F) as u8]);
    } else {
        out.extend_from_slice(&[0xF0 | (c >> 18) as u8, 0x80 | ((c >> 12) & 0x3F) as u8, 0x80 | ((c >> 6) & 0x3F) as u8, 0x80 | (c & 0x3F) as u8]);
    }
}

/// `IsPrintable`.
pub fn is_printable(c: u32) -> bool {
    !(c < 0x20 || (0xE000..0xE200).contains(&c))
}

/// First character of the sprite control codes (`SCC_SPRITE_START`).
const SCC_SPRITE_START: u32 = 0xE200;
const SCC_SPRITE_END: u32 = SCC_SPRITE_START + 0xFF;

/// `StrMakeValid` with the default settings (`ReplaceWithQuestionMark`): invalid UTF-8 sequences are dropped
/// byte by byte, non printable characters become '?', and a NUL character ends the string.
pub fn str_make_valid(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let Some((len, c)) = decode_utf8(&s[i..]) else {
            i += 1;
            continue;
        };
        i += len;
        if c == 0 {
            break;
        }
        if is_printable(c) && !(SCC_SPRITE_START..=SCC_SPRITE_END).contains(&c) {
            encode_utf8(&mut out, c);
        } else {
            out.push(b'?');
        }
    }
    out
}

/// `StrTrimView`: remove the given characters at both ends.
pub fn trim<'a>(s: &'a [u8], chars: &[u8]) -> &'a [u8] {
    let Some(first) = s.iter().position(|c| !chars.contains(c)) else {
        return &[];
    };
    let last = s.iter().rposition(|c| !chars.contains(c)).unwrap();
    &s[first..=last]
}

/// `StringConsumer::WHITESPACE_NO_NEWLINE`.
pub const WHITESPACE_NO_NEWLINE: &[u8] = b"\t\x0b\x0c\r ";
/// `StringConsumer::WHITESPACE_OR_NEWLINE`.
pub const WHITESPACE_OR_NEWLINE: &[u8] = b"\t\n\x0b\x0c\r ";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn make_valid() {
        assert_eq!(str_make_valid(b"abc"), b"abc");
        assert_eq!(str_make_valid(b"a\tb"), b"a?b");
        assert_eq!(str_make_valid(b"a\xffb"), b"ab");
        assert_eq!(str_make_valid(b"a\0b"), b"a");
        assert_eq!(str_make_valid("\u{e9}t\u{e9}".as_bytes()), "\u{e9}t\u{e9}".as_bytes());
        assert_eq!(str_make_valid("\u{e210}".as_bytes()), b"?");
        assert_eq!(trim(b" \t x y \r\n", WHITESPACE_OR_NEWLINE), b"x y");
        assert_eq!(trim(b"   ", WHITESPACE_OR_NEWLINE), b"");
    }
}
