/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the string compiler (`src/strgen/strgen_base.cpp`, `src/strgen/strgen.cpp`): reads english.txt and
//! the translations, checks them, and writes `table/strings.h` and the binary `.lng` language packs.

pub mod tables;

use crate::string::{WHITESPACE_NO_NEWLINE, WHITESPACE_OR_NEWLINE, decode_utf8, encode_utf8, trim};
use std::collections::HashMap;
use std::fmt::Write as _;
use tables::control_codes::*;
use tables::{CASE, CMD_STRUCTS, DONT_COUNT, GENDER, PLURAL_FORMS, Proc};

/// Number of strings per tab (`TAB_SIZE`).
pub const TAB_SIZE: usize = 1 << 11;
/// Number of tabs of the game strings (`TEXT_TAB_END`).
pub const TEXT_TAB_END: usize = 32;
const MAX_NUM_GENDERS: usize = 8;
const MAX_NUM_CASES: usize = 16;
const CASE_GENDER_LEN: usize = 16;
/// Maximum number of parameters of a string.
const MAX_ARGS: usize = 32;

/// A fatal error; the message has already been printed.
#[derive(Debug)]
pub struct Fatal {
    /// Exit status of the C++ tool: 2 for both `StrgenFatal` and `FatalError`.
    pub code: u8,
}

pub type Result<T> = std::result::Result<T, Fatal>;

/// `LanguagePackHeader` (572 bytes, little endian).
#[derive(Clone)]
pub struct LanguagePackHeader {
    pub name: [u8; 32],
    pub own_name: [u8; 32],
    pub isocode: [u8; 16],
    pub offsets: [u16; TEXT_TAB_END],
    pub digit_group_separator: [u8; 8],
    pub digit_group_separator_currency: [u8; 8],
    pub digit_decimal_separator: [u8; 8],
    pub missing: u16,
    pub plural_form: u8,
    pub text_dir: u8,
    pub winlangid: u16,
    pub newgrflangid: u8,
    pub num_genders: u8,
    pub num_cases: u8,
    pub genders: [[u8; CASE_GENDER_LEN]; MAX_NUM_GENDERS],
    pub cases: [[u8; CASE_GENDER_LEN]; MAX_NUM_CASES],
}

fn cstr<const N: usize>(s: &[u8]) -> [u8; N] {
    let mut a = [0u8; N];
    a[..s.len()].copy_from_slice(s);
    a
}

/// The part of a NUL terminated buffer before the NUL.
fn until_nul(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]
}

impl Default for LanguagePackHeader {
    fn default() -> Self {
        Self {
            name: [0; 32],
            own_name: [0; 32],
            isocode: [0; 16],
            offsets: [0; TEXT_TAB_END],
            digit_group_separator: cstr(b","),
            digit_group_separator_currency: cstr(b","),
            digit_decimal_separator: cstr(b"."),
            missing: 0,
            plural_form: 0,
            text_dir: 0,
            winlangid: 0,
            newgrflangid: 0,
            num_genders: 0,
            num_cases: 0,
            genders: [[0; CASE_GENDER_LEN]; MAX_NUM_GENDERS],
            cases: [[0; CASE_GENDER_LEN]; MAX_NUM_CASES],
        }
    }
}

impl LanguagePackHeader {
    /// "LANG" (`LanguagePackHeader::IDENT`).
    pub const IDENT: u32 = 0x474E_414C;

    /// `GetGenderIndex`: index of a gender, `MAX_NUM_GENDERS` when unknown.
    pub fn gender_index(&self, s: &[u8]) -> usize {
        self.genders.iter().position(|g| until_nul(g) == s).unwrap_or(MAX_NUM_GENDERS)
    }

    /// `GetCaseIndex`: index of a case, `MAX_NUM_CASES` when unknown.
    pub fn case_index(&self, s: &[u8]) -> usize {
        self.cases.iter().position(|g| until_nul(g) == s).unwrap_or(MAX_NUM_CASES)
    }

    /// Raw header as written to the language pack.
    pub fn to_bytes(&self, version: u32) -> Vec<u8> {
        let mut b = Vec::with_capacity(572);
        b.extend_from_slice(&Self::IDENT.to_le_bytes());
        b.extend_from_slice(&version.to_le_bytes());
        b.extend_from_slice(&self.name);
        b.extend_from_slice(&self.own_name);
        b.extend_from_slice(&self.isocode);
        for o in self.offsets {
            b.extend_from_slice(&o.to_le_bytes());
        }
        b.extend_from_slice(&self.digit_group_separator);
        b.extend_from_slice(&self.digit_group_separator_currency);
        b.extend_from_slice(&self.digit_decimal_separator);
        b.extend_from_slice(&self.missing.to_le_bytes());
        b.push(self.plural_form);
        b.push(self.text_dir);
        b.extend_from_slice(&self.winlangid.to_le_bytes());
        b.push(self.newgrflangid);
        b.push(self.num_genders);
        b.push(self.num_cases);
        b.extend_from_slice(&[0; 3]);
        for g in &self.genders {
            b.extend_from_slice(g);
        }
        for c in &self.cases {
            b.extend_from_slice(c);
        }
        debug_assert_eq!(b.len(), 572);
        b
    }
}

/// A single string (`LangString`).
#[derive(Debug, Clone)]
pub struct LangString {
    pub name: Vec<u8>,
    pub english: Vec<u8>,
    pub translated: Vec<u8>,
    pub index: usize,
    pub line: usize,
    /// Translated cases: case index (1 based) and text.
    pub translated_cases: Vec<(u8, Vec<u8>)>,
}

/// All known strings (`StringData`).
pub struct StringData {
    pub strings: Vec<Option<LangString>>,
    name_to_string: HashMap<Vec<u8>, usize>,
    pub tabs: usize,
    pub max_strings: usize,
    pub next_string_id: usize,
}

impl StringData {
    pub fn new(tabs: usize) -> Self {
        Self { strings: vec![None; tabs * TAB_SIZE], name_to_string: HashMap::new(), tabs, max_strings: tabs * TAB_SIZE, next_string_id: 0 }
    }

    /// `FreeTranslation`.
    pub fn free_translation(&mut self) {
        for ls in self.strings.iter_mut().flatten() {
            ls.translated.clear();
            ls.translated_cases.clear();
        }
    }

    fn add(&mut self, ls: LangString) {
        self.name_to_string.insert(ls.name.clone(), ls.index);
        let i = ls.index;
        self.strings[i] = Some(ls);
    }

    fn find(&self, name: &[u8]) -> Option<usize> {
        self.name_to_string.get(name).copied()
    }

    /// `CountInUse`: number of used entries of a tab (up to the last used one).
    pub fn count_in_use(&self, tab: usize) -> usize {
        let mut count = TAB_SIZE;
        while count > 0 && self.strings[tab * TAB_SIZE + count - 1].is_none() {
            count -= 1;
        }
        count
    }
}

/// Byte consumer with the `StringConsumer` operations used by strgen.
struct Consumer<'a> {
    s: &'a [u8],
    pos: usize,
}

impl<'a> Consumer<'a> {
    fn new(s: &'a [u8]) -> Self {
        Self { s, pos: 0 }
    }

    fn any_left(&self) -> bool {
        self.pos < self.s.len()
    }

    fn rest(&mut self) -> &'a [u8] {
        let r = &self.s[self.pos..];
        self.pos = self.s.len();
        r
    }

    fn read_char_if(&mut self, c: u8) -> bool {
        if self.s.get(self.pos) == Some(&c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// `ReadUntilChar(c, KEEP_SEPARATOR)`.
    fn read_until_char(&mut self, c: u8) -> &'a [u8] {
        let start = self.pos;
        while self.pos < self.s.len() && self.s[self.pos] != c {
            self.pos += 1;
        }
        &self.s[start..self.pos]
    }

    /// `ReadUntilCharIn(chars)`.
    fn read_until_char_in(&mut self, chars: &[u8]) -> &'a [u8] {
        let start = self.pos;
        while self.pos < self.s.len() && !chars.contains(&self.s[self.pos]) {
            self.pos += 1;
        }
        &self.s[start..self.pos]
    }

    /// `SkipUntilCharNotIn(chars)`.
    fn skip_chars(&mut self, chars: &[u8]) {
        while self.pos < self.s.len() && chars.contains(&self.s[self.pos]) {
            self.pos += 1;
        }
    }

    /// `ReadUntilChar(' ', SKIP_ALL_SEPARATORS)`.
    fn read_word_skip_spaces(&mut self) -> &'a [u8] {
        let w = self.read_until_char(b' ');
        self.skip_chars(b" ");
        w
    }

    /// Parse an integer (`ParseIntegerBase`) without consuming; returns the length and the value.
    fn peek_integer(&self, base: u32, signed: bool, max: i128, min: i128) -> (usize, Option<i128>) {
        let s = &self.s[self.pos..];
        if base == 0 {
            if s.starts_with(b"0x") || s.starts_with(b"0X") {
                let sub = Consumer { s: &s[2..], pos: 0 };
                let (len, v) = sub.peek_integer(16, false, max, min);
                return if len == 0 { (0, None) } else { (len + 2, v) };
            }
            if signed && (s.starts_with(b"-0x") || s.starts_with(b"-0X")) {
                let sub = Consumer { s: &s[3..], pos: 0 };
                let (len, v) = sub.peek_integer(16, false, i128::MAX, 0);
                return match v {
                    Some(v) if len > 0 && -v >= min => (len + 3, Some(-v)),
                    _ => (0, None),
                };
            }
            return self.peek_integer(10, signed, max, min);
        }
        let neg = signed && s.first() == Some(&b'-');
        let digits_start = neg as usize;
        let mut i = digits_start;
        let mut v: i128 = 0;
        while i < s.len() && (s[i] as char).is_digit(base) {
            v = v * base as i128 + (s[i] as char).to_digit(base).unwrap() as i128;
            if v > max + 1 {
                v = max + 1; // saturate, the range check below rejects it
            }
            i += 1;
        }
        if i == digits_start {
            return (0, None);
        }
        let v = if neg { -v } else { v };
        if v > max || v < min { (0, None) } else { (i, Some(v)) }
    }

    /// Skip what an integer would occupy (`SkipIntegerBase`).
    fn skip_integer(&mut self, base: u32) {
        let s = &self.s[self.pos..];
        let mut i = 0;
        let (base, prefix) = if base == 0 && (s.starts_with(b"0x") || s.starts_with(b"0X")) {
            (16, 2)
        } else if base == 0 && (s.starts_with(b"-0x") || s.starts_with(b"-0X")) {
            (16, 3)
        } else {
            (if base == 0 { 10 } else { base }, 0)
        };
        i += prefix;
        if prefix == 0 && s.first() == Some(&b'-') {
            i += 1;
        }
        while i < s.len() && (s[i] as char).is_digit(base) {
            i += 1;
        }
        self.pos += i;
    }

    /// `TryReadIntegerBase<size_t>(10)` and the like.
    fn try_read_unsigned(&mut self, max: i128) -> Option<usize> {
        let (len, v) = self.peek_integer(10, false, max, 0);
        if len == 0 {
            return None;
        }
        self.pos += len;
        v.map(|v| v as usize)
    }

    /// `ReadIntegerBase`: always advances, 0 on failure.
    fn read_integer(&mut self, base: u32, signed: bool, max: i128, min: i128) -> i128 {
        let (len, v) = self.peek_integer(base, signed, max, min);
        self.skip_integer(base);
        if len > 0 { v.unwrap_or(0) } else { 0 }
    }
}

/// A command parsed from a string (`ParsedCommandString`).
struct ParsedCommandString<'a> {
    cmd: usize,
    param: &'a [u8],
    argno: Option<usize>,
    casei: Option<u8>,
}

/// Commands of a string (`ParsedCommandStruct`).
#[derive(Clone, Default)]
struct ParsedCommandStruct {
    non_consuming_commands: Vec<(Option<usize>, Vec<u8>)>,
    /// Ordered by parameter number.
    consuming_commands: [Option<usize>; MAX_ARGS],
}

/// State of the compiler (`StrgenState` and the file statics of strgen_base.cpp).
pub struct Strgen {
    pub file: String,
    pub cur_line: usize,
    pub errors: usize,
    pub warnings: usize,
    pub show_warnings: bool,
    pub annotate_todos: bool,
    pub translation: bool,
    pub lang: LanguagePackHeader,
    translated: bool,
    cur_ident: Vec<u8>,
    cur_pcs: ParsedCommandStruct,
    cur_argidx: usize,
}

impl Default for Strgen {
    fn default() -> Self {
        Self {
            file: "(unknown file)".into(),
            cur_line: 0,
            errors: 0,
            warnings: 0,
            show_warnings: false,
            annotate_todos: false,
            translation: false,
            lang: LanguagePackHeader::default(),
            translated: false,
            cur_ident: Vec::new(),
            cur_pcs: ParsedCommandStruct::default(),
            cur_argidx: 0,
        }
    }
}

fn s(b: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(b)
}

fn find_cmd(name: &[u8]) -> Option<usize> {
    CMD_STRUCTS.iter().position(|c| c.cmd.as_bytes() == name)
}

/// `TranslateCmdForCompare`: STRINGn and RAW_STRING compare as STRING.
fn translate_cmd_for_compare(a: Option<usize>) -> Option<usize> {
    let a = a?;
    match CMD_STRUCTS[a].cmd {
        "STRING1" | "STRING2" | "STRING3" | "STRING4" | "STRING5" | "STRING6" | "STRING7" | "RAW_STRING" => find_cmd(b"STRING"),
        _ => Some(a),
    }
}

fn cmd_name(c: Option<usize>) -> &'static str {
    c.map_or("<empty>", |c| CMD_STRUCTS[c].cmd)
}

/// `VersionHashStr` (the bytes are sign extended like a C++ `char`).
fn version_hash_str(mut hash: u32, s: &[u8]) -> u32 {
    for &c in s {
        hash = hash.rotate_left(3) ^ (c as i8 as i32 as u32);
        hash = if hash & 1 != 0 { (hash >> 1) ^ 0xDEAD_BEEF } else { hash >> 1 };
    }
    hash
}

impl Strgen {
    fn message(&self, kind: &str, msg: &str) {
        eprintln!("{}:{}: {kind}: {msg}", self.file, self.cur_line);
    }

    /// `StrgenWarning`.
    pub fn warning(&mut self, msg: &str) {
        self.message(if self.translation { "info" } else { "warning" }, msg);
        self.warnings += 1;
    }

    /// `StrgenError`.
    pub fn error(&mut self, msg: &str) {
        self.message("error", msg);
        self.errors += 1;
    }

    /// `StrgenFatal` and `FatalError`.
    pub fn fatal<T>(&self, msg: &str) -> Result<T> {
        self.message("FATAL", msg);
        Err(Fatal { code: 2 })
    }

    fn resolve_case_name(&self, name: &[u8]) -> Result<u8> {
        let idx = self.lang.case_index(name);
        if idx >= MAX_NUM_CASES {
            return self.fatal(&format!("Invalid case-name '{}'", s(name)));
        }
        Ok(idx as u8 + 1)
    }

    /// `ParseCommandString`: the next command, or `None` at the end (or after an error).
    fn parse_command_string<'a>(&mut self, c: &mut Consumer<'a>) -> Result<Option<ParsedCommandString<'a>>> {
        c.read_until_char(b'{');
        if !c.read_char_if(b'{') {
            return Ok(None);
        }
        let mut argno = None;
        if let Some(n) = c.try_read_unsigned(u32::MAX as i128) {
            argno = Some(n);
            if !c.read_char_if(b':') {
                return self.fatal("missing arg #");
            }
        }
        let command = c.read_until_char_in(b"} =.");
        let Some(cmd) = find_cmd(command) else {
            self.error(&format!("Undefined command '{}'", s(command)));
            return Ok(None);
        };
        let mut casei = None;
        if c.read_char_if(b'.') {
            if CMD_STRUCTS[cmd].flags & CASE == 0 {
                return self.fatal(&format!("Command '{}' can't have a case", CMD_STRUCTS[cmd].cmd));
            }
            let casep = c.read_until_char_in(b"} ");
            casei = Some(self.resolve_case_name(casep)?);
        }
        let param = c.read_until_char(b'}');
        if !c.read_char_if(b'}') {
            self.error(&format!("Missing }} from command '{}'", CMD_STRUCTS[cmd].cmd));
            return Ok(None);
        }
        Ok(Some(ParsedCommandString { cmd, param, argno, casei }))
    }

    /// `ExtractCommandString`.
    fn extract_command_string(&mut self, src: &[u8]) -> Result<ParsedCommandStruct> {
        let mut p = ParsedCommandStruct::default();
        let mut c = Consumer::new(src);
        let mut argidx = 0usize;
        while let Some(cs) = self.parse_command_string(&mut c)? {
            let cmd = &CMD_STRUCTS[cs.cmd];
            if cs.argno.is_some() && cmd.consumes == 0 {
                return self.fatal("Non consumer param can't have a paramindex");
            }
            if cmd.consumes > 0 {
                if let Some(a) = cs.argno {
                    argidx = a;
                }
                if argidx >= MAX_ARGS {
                    return self.fatal(&format!("invalid param idx {argidx}"));
                }
                if p.consuming_commands[argidx].is_some_and(|c| c != cs.cmd) {
                    return self.fatal(&format!("duplicate param idx {argidx}"));
                }
                p.consuming_commands[argidx] = Some(cs.cmd);
                argidx += 1;
            } else if cmd.flags & DONT_COUNT == 0 {
                p.non_consuming_commands.push((Some(cs.cmd), cs.param.to_vec()));
            }
        }
        Ok(p)
    }

    /// `CheckCommandsMatch`: a translation must use the same commands as the english string.
    fn check_commands_match(&mut self, a: &[u8], b: &[u8], name: &[u8]) -> Result<bool> {
        if !self.translation {
            return Ok(true);
        }
        let mut result = true;
        let templ = self.extract_command_string(b)?;
        let mut lang = self.extract_command_string(a)?;

        for templ_nc in &templ.non_consuming_commands {
            if let Some(found) = lang.non_consuming_commands.iter_mut().find(|l| **l == *templ_nc) {
                // Found in both: clear it so it is not found again.
                found.0 = None;
            } else {
                self.warning(&format!("{}: command '{}' exists in template file but not in language file", s(name), cmd_name(templ_nc.0)));
                result = false;
            }
        }

        for i in 0..MAX_ARGS {
            if translate_cmd_for_compare(templ.consuming_commands[i]) != lang.consuming_commands[i] {
                let l = lang.consuming_commands[i].map_or("<empty>", |c| cmd_name(translate_cmd_for_compare(Some(c))));
                self.warning(&format!("{}: Param idx #{i} '{l}' doesn't match with template command '{}'", s(name), cmd_name(templ.consuming_commands[i])));
                result = false;
            }
        }
        Ok(result)
    }

    /// `ParseWord`: the next (optionally quoted) word.
    fn parse_word<'a>(&self, c: &mut Consumer<'a>) -> Result<Option<&'a [u8]>> {
        c.skip_chars(WHITESPACE_NO_NEWLINE);
        if !c.any_left() {
            return Ok(None);
        }
        if c.read_char_if(b'"') {
            let w = c.read_until_char(b'"');
            if !c.read_char_if(b'"') {
                return self.fatal("Unterminated quotes");
            }
            Ok(Some(w))
        } else {
            Ok(Some(c.read_until_char_in(WHITESPACE_NO_NEWLINE)))
        }
    }

    /// `ParseRelNum`: optional argument number and substring offset.
    fn parse_rel_num(&self, c: &mut Consumer) -> Result<(Option<usize>, Option<usize>)> {
        c.skip_chars(WHITESPACE_NO_NEWLINE);
        let v = c.try_read_unsigned(i64::MAX as i128);
        let mut offset = None;
        if v.is_some() && c.read_char_if(b':') {
            offset = c.try_read_unsigned(i64::MAX as i128);
            if offset.is_none() {
                return self.fatal("Expected number for substring parameter");
            }
        }
        Ok((v, offset))
    }

    /// `TranslateArgumentIdx`: position of an argument in the parameter list.
    fn translate_argument_idx(&self, argidx: usize, offset: usize) -> Result<usize> {
        if argidx >= MAX_ARGS {
            return self.fatal(&format!("invalid argidx {argidx}"));
        }
        let cs = self.cur_pcs.consuming_commands[argidx];
        if cs.is_some_and(|c| CMD_STRUCTS[c].consumes as usize <= offset) {
            return self.fatal(&format!("invalid argidx offset {argidx}:{offset}"));
        }
        if cs.is_none() {
            return self.fatal(&format!("no command for this argidx {argidx}"));
        }
        let mut sum = 0;
        for (i, &cs) in self.cur_pcs.consuming_commands.iter().enumerate().take(argidx) {
            if cs.is_none() && sum > i {
                continue;
            }
            sum += cs.map_or(1, |c| CMD_STRUCTS[c].consumes as usize);
        }
        Ok(sum + offset)
    }

    /// `EmitWordList`.
    fn emit_word_list(&self, out: &mut Vec<u8>, words: &[Vec<u8>]) -> Result<()> {
        out.push(words.len() as u8);
        for (i, w) in words.iter().enumerate() {
            if w.len() > u8::MAX as usize {
                return self.fatal(&format!("WordList {}/{} string '{}' too long, max bytes {}", i + 1, words.len(), s(w), u8::MAX));
            }
            out.push(w.len() as u8);
        }
        for w in words {
            out.extend_from_slice(w);
        }
        Ok(())
    }

    /// `EmitPlural`.
    fn emit_plural(&mut self, out: &mut Vec<u8>, param: &[u8]) -> Result<()> {
        let mut c = Consumer::new(param);
        let (argidx, offset) = self.parse_rel_num(&mut c)?;
        let argidx = match argidx {
            Some(a) => a,
            None => {
                if self.cur_argidx == 0 {
                    return self.fatal("Plural choice needs positional reference");
                }
                self.cur_argidx - 1
            }
        };
        let cmd = self.cur_pcs.consuming_commands.get(argidx).copied().flatten();
        let offset = match offset {
            Some(o) => o,
            None => match cmd.and_then(|c| CMD_STRUCTS[c].default_plural_offset) {
                Some(o) => o,
                None => return self.fatal(&format!("Command '{}' has no (default) plural position", cmd_name(cmd))),
            },
        };

        let mut words = Vec::new();
        while let Some(w) = self.parse_word(&mut c)? {
            words.push(w.to_vec());
        }
        if words.is_empty() {
            return self.fatal(&format!("{}: No plural words", s(&self.cur_ident)));
        }

        let expected = PLURAL_FORMS[self.lang.plural_form as usize].plural_count;
        if expected != words.len() {
            if self.translated {
                return self.fatal(&format!("{}: Invalid number of plural forms. Expecting {expected}, found {}.", s(&self.cur_ident), words.len()));
            }
            if self.show_warnings {
                let msg = format!("'{}' is untranslated. Tweaking english string to allow compilation for plural forms", s(&self.cur_ident));
                self.warning(&msg);
            }
            if words.len() > expected {
                words.truncate(expected);
            } else {
                while words.len() < expected {
                    words.push(words.last().unwrap().clone());
                }
            }
        }

        encode_utf8(out, SCC_PLURAL_LIST);
        out.push(self.lang.plural_form);
        out.push(self.translate_argument_idx(argidx, offset)? as u8);
        self.emit_word_list(out, &words)
    }

    /// `EmitGender`.
    fn emit_gender(&mut self, out: &mut Vec<u8>, param: &[u8]) -> Result<()> {
        let mut c = Consumer::new(param);
        if c.read_char_if(b'=') {
            // {G=DER}
            let gender = c.rest();
            let nw = self.lang.gender_index(gender);
            if nw >= MAX_NUM_GENDERS {
                return self.fatal(&format!("G argument '{}' invalid", s(gender)));
            }
            encode_utf8(out, SCC_GENDER_INDEX);
            out.push(nw as u8);
            return Ok(());
        }
        // {G 0 foo bar two}; without a relative number +0 is used.
        let (argidx, offset) = self.parse_rel_num(&mut c)?;
        let argidx = argidx.unwrap_or(self.cur_argidx);
        let offset = offset.unwrap_or(0);
        let cmd = self.cur_pcs.consuming_commands.get(argidx).copied().flatten();
        if !cmd.is_some_and(|c| CMD_STRUCTS[c].flags & GENDER != 0) {
            return self.fatal(&format!("Command '{}' can't have a gender", cmd_name(cmd)));
        }
        let mut words = Vec::new();
        while let Some(w) = self.parse_word(&mut c)? {
            words.push(w.to_vec());
        }
        if words.len() != self.lang.num_genders as usize {
            return self.fatal("Bad # of arguments for gender command");
        }
        encode_utf8(out, SCC_GENDER_LIST);
        out.push(self.translate_argument_idx(argidx, offset)? as u8);
        self.emit_word_list(out, &words)
    }

    /// Emit a command with its parameters (`CmdStruct::proc`).
    fn emit(&mut self, out: &mut Vec<u8>, cmd: usize, param: &[u8]) -> Result<()> {
        let c = &CMD_STRUCTS[cmd];
        match c.proc_ {
            Proc::SingleChar => {
                if !param.is_empty() {
                    self.warning("Ignoring trailing letters in command");
                }
                encode_utf8(out, c.value);
                Ok(())
            }
            Proc::Plural => self.emit_plural(out, param),
            Proc::Gender => self.emit_gender(out, param),
        }
    }

    /// `PutCommandString`: compile a string.
    fn put_command_string(&mut self, src: &[u8]) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut c = Consumer::new(src);
        self.cur_argidx = 0;
        loop {
            out.extend_from_slice(c.read_until_char(b'{'));
            if !c.any_left() {
                break;
            }
            let Some(cs) = self.parse_command_string(&mut c)? else {
                break;
            };
            if let Some(casei) = cs.casei {
                encode_utf8(&mut out, SCC_SET_CASE);
                out.push(casei);
            }
            let mut cmd = cs.cmd;
            if CMD_STRUCTS[cmd].consumes > 0 {
                // Output a move-param command when needed.
                if let Some(a) = cs.argno.filter(|&a| a != self.cur_argidx) {
                    self.cur_argidx = a;
                    encode_utf8(&mut out, SCC_ARG_INDEX);
                    out.push(self.translate_argument_idx(self.cur_argidx, 0)? as u8);
                }
                // Use the command of the master string, it is always accurate.
                let master = self.cur_pcs.consuming_commands.get(self.cur_argidx).copied().flatten();
                self.cur_argidx += 1;
                match master {
                    Some(m) => cmd = m,
                    None => return self.fatal(&format!("{}: No argument exists at position {}", s(&self.cur_ident), self.cur_argidx - 1)),
                }
            }
            self.emit(&mut out, cmd, cs.param)?;
        }
        Ok(out)
    }

    /// `StringData::Version`: hash of the string names and commands.
    pub fn version(&mut self, data: &StringData) -> Result<u32> {
        let mut hash: u32 = 0;
        for (i, ls) in data.strings.iter().enumerate() {
            let Some(ls) = ls else { continue };
            hash ^= (i as u32).wrapping_mul(0x717239);
            hash = if hash & 1 != 0 { (hash >> 1) ^ 0xDEAD_BEEF } else { hash >> 1 };
            hash = version_hash_str(hash, &ls.name);

            let mut c = Consumer::new(&ls.english);
            while let Some(cs) = self.parse_command_string(&mut c)? {
                if CMD_STRUCTS[cs.cmd].flags & DONT_COUNT != 0 {
                    continue;
                }
                hash ^= (cs.cmd as u32).wrapping_mul(0x1234567);
                hash = if hash & 1 != 0 { (hash >> 1) ^ 0xF00_BAA4 } else { hash >> 1 };
            }
        }
        Ok(hash)
    }

    /// `strecpy` of the tool: fatal when the text does not fit (with the C++ off-by-one).
    fn strecpy<const N: usize>(&self, src: &[u8]) -> Result<[u8; N]> {
        if src.len() >= N - 1 {
            return self.fatal("String too long for destination buffer");
        }
        Ok(cstr(src))
    }

    /// `FileStringReader::HandlePragma` and `StringReader::HandlePragma`.
    fn handle_pragma(&mut self, data: &mut StringData, src: &[u8], master: bool) -> Result<()> {
        let mut c = Consumer::new(src);
        let name = c.read_word_skip_spaces();
        let nbsp = "\u{a0}".as_bytes();
        match name {
            b"id" => data.next_string_id = c.read_integer(0, false, u32::MAX as i128, 0) as usize,
            b"name" => self.lang.name = self.strecpy(c.rest())?,
            b"ownname" => self.lang.own_name = self.strecpy(c.rest())?,
            b"isocode" => self.lang.isocode = self.strecpy(c.rest())?,
            b"textdir" => {
                let dir = c.rest();
                self.lang.text_dir = match dir {
                    b"ltr" => 0,
                    b"rtl" => 1,
                    _ => return self.fatal(&format!("Invalid textdir {}", s(dir))),
                };
            }
            b"digitsep" | b"digitsepcur" | b"decimalsep" => {
                let sep = c.rest();
                let sep = if sep == b"{NBSP}" { nbsp } else { sep };
                let v = self.strecpy(sep)?;
                match name {
                    b"digitsep" => self.lang.digit_group_separator = v,
                    b"digitsepcur" => self.lang.digit_group_separator_currency = v,
                    _ => self.lang.digit_decimal_separator = v,
                }
            }
            b"winlangid" => {
                let id = c.read_integer(0, true, i32::MAX as i128, i32::MIN as i128);
                if !(0..=u16::MAX as i128).contains(&id) {
                    return self.fatal(&format!("Invalid winlangid {id}"));
                }
                self.lang.winlangid = id as u16;
            }
            b"grflangid" => {
                let id = c.read_integer(0, true, i32::MAX as i128, i32::MIN as i128);
                if !(0..0x7F).contains(&id) {
                    return self.fatal(&format!("Invalid grflangid {id}"));
                }
                self.lang.newgrflangid = id as u8;
            }
            b"gender" | b"case" => {
                let is_gender = name == b"gender";
                if master {
                    return self.fatal(if is_gender {
                        "Genders are not allowed in the base translation."
                    } else {
                        "Cases are not allowed in the base translation."
                    });
                }
                while let Some(w) = self.parse_word(&mut c)? {
                    let w = &w[..w.len().min(CASE_GENDER_LEN - 1)];
                    if is_gender {
                        if self.lang.num_genders as usize >= MAX_NUM_GENDERS {
                            return self.fatal(&format!("Too many genders, max {MAX_NUM_GENDERS}"));
                        }
                        self.lang.genders[self.lang.num_genders as usize] = cstr(w);
                        self.lang.num_genders += 1;
                    } else {
                        if self.lang.num_cases as usize >= MAX_NUM_CASES {
                            return self.fatal(&format!("Too many cases, max {MAX_NUM_CASES}"));
                        }
                        self.lang.cases[self.lang.num_cases as usize] = cstr(w);
                        self.lang.num_cases += 1;
                    }
                }
            }
            b"plural" => {
                let pf = c.read_integer(10, false, u32::MAX as i128, 0);
                if pf as usize >= PLURAL_FORMS.len() {
                    return self.fatal(&format!("Invalid pluralform {pf}"));
                }
                self.lang.plural_form = pf as u8;
            }
            _ => return self.fatal(&format!("unknown pragma '{}'", s(name))),
        }
        Ok(())
    }

    /// `StringReader::HandleString`: one (trimmed) line of a language file.
    fn handle_string(&mut self, data: &mut StringData, src: &[u8], master: bool) -> Result<()> {
        if src.is_empty() {
            return Ok(());
        }
        let mut c = Consumer::new(src);
        if c.read_char_if(b'#') {
            if c.read_char_if(b'#') && !c.read_char_if(b'#') {
                let rest = c.rest();
                self.handle_pragma(data, rest, master)?;
            }
            return Ok(()); // comment
        }

        let mut name = trim(c.read_until_char(b':'), WHITESPACE_NO_NEWLINE);
        if !c.read_char_if(b':') {
            self.error("Line has no ':' delimiter");
            return Ok(());
        }
        let mut casep = None;
        if let Some(i) = name.iter().position(|&ch| ch == b'.') {
            casep = Some(&name[i + 1..]);
            name = &name[..i];
        }
        let value = c.rest();

        // The string must be valid UTF-8 without unwanted characters.
        let mut i = 0;
        while i < value.len() {
            let Some((len, ch)) = decode_utf8(&value[i..]) else {
                return self.fatal(&format!("Invalid UTF-8 sequence in '{}'", s(value)));
            };
            if ch <= 0x1F || ch == 0x200B || (0xE000..=0xF8FF).contains(&ch) || (0xFFF0..=0xFFFF).contains(&ch) {
                return self.fatal(&format!("Unwanted UTF-8 character U+{ch:04X} in sequence '{}'", s(value)));
            }
            i += len;
        }

        let ent = data.find(name);
        if master {
            if casep.is_some() {
                self.error("Cases in the base translation are not supported.");
                return Ok(());
            }
            if ent.is_some() {
                self.error(&format!("String name '{}' is used multiple times", s(name)));
                return Ok(());
            }
            let id = data.next_string_id;
            if let Some(other) = &data.strings[id] {
                let msg = format!("String ID 0x{id:X} for '{}' already in use by '{}'", s(name), s(&other.name));
                self.error(&msg);
                return Ok(());
            }
            data.add(LangString {
                name: name.to_vec(),
                english: value.to_vec(),
                translated: Vec::new(),
                index: id,
                line: self.cur_line,
                translated_cases: Vec::new(),
            });
            data.next_string_id += 1;
        } else {
            let Some(ent) = ent else {
                self.warning(&format!("String name '{}' does not exist in master file", s(name)));
                return Ok(());
            };
            let has_translation = !data.strings[ent].as_ref().unwrap().translated.is_empty();
            if has_translation && casep.is_none() {
                self.error(&format!("String name '{}' is used multiple times", s(name)));
                return Ok(());
            }
            let english = data.strings[ent].as_ref().unwrap().english.clone();
            if !self.check_commands_match(value, &english, name)? {
                return Ok(());
            }
            if let Some(casep) = casep {
                let idx = self.resolve_case_name(casep)?;
                data.strings[ent].as_mut().unwrap().translated_cases.push((idx, value.to_vec()));
            } else {
                let ls = data.strings[ent].as_mut().unwrap();
                ls.translated = value.to_vec();
                // Errors in the translation refer to the translated file.
                ls.line = self.cur_line;
            }
        }
        Ok(())
    }

    /// `FileStringReader::ParseFile`: parse a language file.
    pub fn parse_file(&mut self, data: &mut StringData, file: &str, contents: &[u8], master: bool, translation: bool) -> Result<()> {
        self.warnings = 0;
        self.errors = 0;
        self.translation = translation;
        self.file = file.to_owned();
        // Reset the genders and language codes for every file.
        self.lang = LanguagePackHeader::default();

        // std::getline: lines split on '\n', without an empty last line.
        let mut lines = contents.split(|&c| c == b'\n').peekable();
        self.cur_line = 1;
        let mut ended = false;
        while data.next_string_id < data.max_strings {
            let Some(line) = lines.next() else {
                ended = true;
                break;
            };
            if lines.peek().is_none() && line.is_empty() {
                ended = true;
                break;
            }
            self.handle_string(data, trim(line, WHITESPACE_OR_NEWLINE), master)?;
            self.cur_line += 1;
        }
        if !ended && data.next_string_id == data.max_strings {
            let msg = format!("Too many strings, maximum allowed is {}", data.max_strings);
            self.error(&msg);
        }

        if self.lang.name[0] == 0 || self.lang.own_name[0] == 0 || self.lang.isocode[0] == 0 {
            return self.fatal("Language must include ##name, ##ownname and ##isocode");
        }
        Ok(())
    }

    /// `HeaderWriter::WriteHeader` + `HeaderFileWriter`: the contents of table/strings.h.
    pub fn strings_header(&mut self, data: &StringData) -> Result<Vec<u8>> {
        let mut out = String::new();
        out.push_str("/**\n * @file strings.h This file contains IDs for all registered strings.\n * @attention This file is automatically generated. Do not modify.\n */\n\n");
        out.push_str("#ifndef TABLE_STRINGS_H\n#define TABLE_STRINGS_H\n");
        let mut prev = 0usize;
        let mut total = 0usize;
        let mut write_id = |out: &mut String, name: &str, id: usize| {
            if prev.wrapping_add(1) != id {
                out.push('\n');
            }
            let _ = writeln!(out, "static constexpr StringID {name}{{0x{id:X}}};");
            prev = id;
            total += 1;
        };
        let mut last = 0;
        for (i, ls) in data.strings.iter().enumerate() {
            if let Some(ls) = ls {
                write_id(&mut out, &s(&ls.name), i);
                last = i;
            }
        }
        write_id(&mut out, "STR_LAST_STRINGID", last);

        let max_plural_forms = PLURAL_FORMS.iter().map(|p| p.plural_count).max().unwrap_or(0);
        let _ = write!(
            out,
            "\nstatic const uint LANGUAGE_PACK_VERSION     = 0x{:X};\nstatic const uint LANGUAGE_MAX_PLURAL       = {};\nstatic const uint LANGUAGE_MAX_PLURAL_FORMS = {};\nstatic const uint LANGUAGE_TOTAL_STRINGS    = {};\n\n",
            self.version(data)?,
            PLURAL_FORMS.len(),
            max_plural_forms,
            total
        );
        out.push_str("#endif /* TABLE_STRINGS_H */\n");
        Ok(out.into_bytes())
    }

    /// `WriteLength`: length as a simple gamma.
    fn write_length(&self, out: &mut Vec<u8>, length: usize) -> Result<()> {
        if length >= 0x4000 {
            return self.fatal("string too long");
        }
        if length >= 0xC0 {
            out.push(((length >> 8) | 0xC0) as u8);
        }
        out.push((length & 0xFF) as u8);
        Ok(())
    }

    /// `LanguageWriter::WriteLang` + `LanguageFileWriter::Finalise`: the contents of a language pack.
    pub fn language_pack(&mut self, data: &StringData) -> Result<Vec<u8>> {
        let mut in_use = Vec::new();
        for tab in 0..data.tabs {
            let n = data.count_in_use(tab);
            in_use.push(n);
            self.lang.offsets[tab] = n as u16;
            for j in 0..n {
                if data.strings[tab * TAB_SIZE + j].as_ref().is_some_and(|ls| ls.translated.is_empty()) {
                    self.lang.missing = self.lang.missing.wrapping_add(1);
                }
            }
        }
        let version = self.version(data)?;
        let mut out = self.lang.to_bytes(version);

        for tab in 0..data.tabs {
            for j in 0..in_use[tab] {
                let Some(ls) = &data.strings[tab * TAB_SIZE + j] else {
                    // Undefined strings are empty.
                    self.write_length(&mut out, 0)?;
                    continue;
                };
                let mut output = Vec::new();
                self.cur_ident = ls.name.clone();
                self.cur_line = ls.line;

                if ls.translated.is_empty() {
                    if self.show_warnings {
                        let msg = format!("'{}' is untranslated", s(&ls.name));
                        self.warning(&msg);
                    }
                    if self.annotate_todos {
                        output.extend_from_slice(b"<TODO> ");
                    }
                }

                // The commands of the english string.
                self.cur_pcs = self.extract_command_string(&ls.english)?;
                self.translated = !ls.translated_cases.is_empty() || !ls.translated.is_empty();
                let cmdp = if self.translated { &ls.translated } else { &ls.english };

                if !ls.translated_cases.is_empty() {
                    // Case switch: <SWITCH_CASE> <num cases> { <case> <len LE16> <string> } <len default LE16> <default>
                    encode_utf8(&mut output, SCC_SWITCH_CASE);
                    output.push(ls.translated_cases.len() as u8);
                    for (caseidx, text) in &ls.translated_cases {
                        let case_str = self.put_command_string(text)?;
                        output.push(*caseidx);
                        output.extend_from_slice(&(case_str.len() as u16).to_le_bytes());
                        output.extend_from_slice(&case_str);
                    }
                }

                let def_str = if cmdp.is_empty() { Vec::new() } else { self.put_command_string(cmdp)? };
                if !ls.translated_cases.is_empty() {
                    output.extend_from_slice(&(def_str.len() as u16).to_le_bytes());
                }
                output.extend_from_slice(&def_str);

                self.write_length(&mut out, output.len())?;
                out.extend_from_slice(&output);
            }
        }
        out.push(0);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGLISH: &str = "##name English (UK)\n##ownname English (UK)\n##isocode en_GB\n##plural 0\n\
##id 0x0000\nSTR_A   :Hello {STRING}!\nSTR_B   :{COMMA} train{P \"\" s}\n##id 0x0800\nSTR_C   :{CARGO_LONG} of {G=x}\n";

    #[test]
    fn master_and_header() {
        let mut g = Strgen::default();
        let mut data = StringData::new(TEXT_TAB_END);
        g.parse_file(&mut data, "english.txt", ENGLISH.as_bytes(), true, false).unwrap();
        assert_eq!(g.errors, 0);
        let header = String::from_utf8(g.strings_header(&data).unwrap()).unwrap();
        assert!(header.contains("static constexpr StringID STR_A{0x0};\nstatic constexpr StringID STR_B{0x1};\n\nstatic constexpr StringID STR_C{0x800};"));
        assert!(header.contains("LANGUAGE_TOTAL_STRINGS    = 4;"));
    }

    #[test]
    fn plural_and_errors() {
        let mut g = Strgen::default();
        let mut data = StringData::new(TEXT_TAB_END);
        let english = ENGLISH.replace("STR_C   :{CARGO_LONG} of {G=x}\n", "");
        g.parse_file(&mut data, "english.txt", english.as_bytes(), true, false).unwrap();
        g.parse_file(&mut data, "english.txt", english.as_bytes(), false, false).unwrap();
        let pack = g.language_pack(&data).unwrap();
        assert_eq!(&pack[..4], b"LANG");
        // STR_B: COMMA, " train", then the plural list for the COMMA parameter.
        let mut expected = Vec::new();
        encode_utf8(&mut expected, SCC_COMMA);
        expected.extend_from_slice(b" train");
        encode_utf8(&mut expected, SCC_PLURAL_LIST);
        expected.extend_from_slice(&[0, 0, 2, 0, 1, b's']);
        let a_len = pack[572] as usize;
        let b_off = 572 + 1 + a_len;
        assert_eq!(pack[b_off] as usize, expected.len());
        assert_eq!(&pack[b_off + 1..b_off + 1 + expected.len()], &expected[..]);

        let mut g = Strgen::default();
        let mut data = StringData::new(TEXT_TAB_END);
        assert!(g.parse_file(&mut data, "x.txt", b"STR_X :a\n", true, false).is_err()); // no ##name
    }

    #[test]
    fn integers() {
        let c = Consumer::new(b"0x1A rest");
        assert_eq!(c.peek_integer(0, false, u32::MAX as i128, 0), (4, Some(26)));
        let mut c = Consumer::new(b"-12");
        assert_eq!(c.read_integer(0, true, i32::MAX as i128, i32::MIN as i128), -12);
        let mut c = Consumer::new(b"99999999999:");
        assert_eq!(c.try_read_unsigned(u32::MAX as i128), None);
    }
}
