/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the INI file loader (`src/ini_load.cpp`, `IniLoadFile::LoadFromDisk`).

use crate::string::{WHITESPACE_OR_NEWLINE, str_make_valid, trim};

/// Kind of a group (`IniGroupType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupType {
    /// Values of the form "name=value".
    Variables,
    /// A list of values, separated by \n and terminated by the next group block.
    List,
    /// A list of uninterpreted lines, terminated by the next group block.
    Sequence,
}

/// An item of a group (`IniItem`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: Vec<u8>,
    pub value: Option<Vec<u8>>,
    pub comment: Vec<u8>,
}

/// A group of an INI file (`IniGroup`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub name: Vec<u8>,
    pub kind: GroupType,
    pub items: Vec<Item>,
    pub comment: Vec<u8>,
}

impl Group {
    /// `IniGroup::GetItem`: the first item with the given name.
    pub fn item(&self, name: &[u8]) -> Option<&Item> {
        self.items.iter().find(|i| i.name == name)
    }
}

/// A loaded INI file (`IniLoadFile`).
#[derive(Debug, Default)]
pub struct IniFile {
    pub groups: Vec<Group>,
    /// Comment at the end of the file.
    pub comment: Vec<u8>,
    list_group_names: Vec<Vec<u8>>,
    seq_group_names: Vec<Vec<u8>>,
}

/// Size of the line buffer of the C++ loader: longer lines are read in several parts.
const LINE_BUFFER: usize = 1024;

impl IniFile {
    pub fn new(list_group_names: &[&str], seq_group_names: &[&str]) -> Self {
        Self {
            list_group_names: list_group_names.iter().map(|s| s.as_bytes().to_vec()).collect(),
            seq_group_names: seq_group_names.iter().map(|s| s.as_bytes().to_vec()).collect(),
            ..Default::default()
        }
    }

    /// `IniLoadFile::GetGroup`.
    pub fn group(&self, name: &[u8]) -> Option<&Group> {
        self.groups.iter().find(|g| g.name == name)
    }

    fn create_group(&mut self, name: &[u8]) -> &mut Group {
        let mut kind = GroupType::Variables;
        if self.list_group_names.iter().any(|n| n == name) {
            kind = GroupType::List;
        }
        if self.seq_group_names.iter().any(|n| n == name) {
            kind = GroupType::Sequence;
        }
        self.groups.push(Group { name: str_make_valid(name), kind, items: Vec::new(), comment: b"\n".to_vec() });
        self.groups.last_mut().unwrap()
    }

    /// Parse the contents of an INI file (`IniLoadFile::LoadFromDisk`). Errors are reported as messages,
    /// like `ReportFileError`.
    pub fn load(&mut self, data: &[u8]) -> Result<(), String> {
        let mut comment: Vec<u8> = Vec::new();
        let mut group: Option<usize> = None;
        let mut line_no = 0usize;
        let mut pos = 0;

        while pos < data.len() {
            // fgets: up to LINE_BUFFER - 1 bytes, or through the newline.
            let max = (data.len() - pos).min(LINE_BUFFER - 1);
            let len = data[pos..pos + max].iter().position(|&c| c == b'\n').map_or(max, |p| p + 1);
            let raw = &data[pos..pos + len];
            pos += len;
            line_no += 1;
            // The C string ends at the first NUL byte.
            let raw = &raw[..raw.iter().position(|&c| c == 0).unwrap_or(raw.len())];
            let line = trim(raw, WHITESPACE_OR_NEWLINE);

            let in_sequence = group.is_some_and(|g| self.groups[g].kind == GroupType::Sequence);
            // Skip comments and empty lines outside sequence groups.
            if !in_sequence && (line.is_empty() || line[0] == b'#' || line[0] == b';') {
                comment.extend_from_slice(line);
                comment.push(b'\n');
                continue;
            }

            if line.first() == Some(&b'[') {
                let rest = &line[1..];
                let close = rest.iter().position(|&c| c == b']');
                match close {
                    Some(p) if p + 1 == rest.len() => {
                        let g = self.create_group(&rest[..p]);
                        g.comment = std::mem::take(&mut comment);
                        group = Some(self.groups.len() - 1);
                    }
                    _ => return Err(format!("ini [{line_no}]: invalid group name '{}'", String::from_utf8_lossy(line))),
                }
            } else if let Some(g) = group {
                if in_sequence {
                    // A sequence group: the line is the item name, without further interpretation.
                    let item = Item { name: str_make_valid(line), value: None, comment: std::mem::take(&mut comment) };
                    self.groups[g].items.push(item);
                    continue;
                }

                const SEPARATORS: &[u8] = b"=\t ";
                let mut rest = line;
                let key: &[u8];
                if rest[0] == b'"' {
                    rest = &rest[1..];
                    match rest.iter().position(|&c| c == b'"') {
                        Some(p) => {
                            key = &rest[..p];
                            rest = &rest[p + 1..];
                        }
                        None => {
                            key = rest;
                            rest = &[];
                        }
                    }
                } else {
                    let p = rest.iter().position(|c| SEPARATORS.contains(c)).unwrap_or(rest.len());
                    key = &rest[..p];
                    rest = &rest[p..];
                }

                // Find the start of the value.
                let start = rest.iter().position(|c| !SEPARATORS.contains(c)).unwrap_or(rest.len());
                rest = &rest[start..];
                let value = if rest.first() == Some(&b'"') {
                    // No escaping: just remove the first and last quote.
                    let mut v = &rest[1..];
                    if v.last() == Some(&b'"') {
                        v = &v[..v.len() - 1];
                    }
                    Some(str_make_valid(v))
                } else if rest.is_empty() {
                    // Not quoted and empty: no value.
                    None
                } else {
                    Some(str_make_valid(rest))
                };
                let item = Item { name: str_make_valid(key), value, comment: std::mem::take(&mut comment) };
                self.groups[g].items.push(item);
            } else {
                return Err(format!("ini [{line_no}]: '{}' is outside of group", String::from_utf8_lossy(line)));
            }
        }
        self.comment = comment;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse() {
        let mut ini = IniFile::new(&[], &["pre-amble"]);
        let data =
            b"; comment\n[pre-amble]\n  keep me  \n\n# also kept\n[group]\nkey = value\n\"quoted key\" = \"quoted \\\" value\"\nempty =\nx\ty\n[other]\n";
        ini.load(data).unwrap();
        let pre = ini.group(b"pre-amble").unwrap();
        assert_eq!(pre.kind, GroupType::Sequence);
        assert_eq!(pre.items.iter().map(|i| i.name.as_slice()).collect::<Vec<_>>(), vec![&b"keep me"[..], b"", b"# also kept"]);
        let g = ini.group(b"group").unwrap();
        assert_eq!(g.item(b"key").unwrap().value.as_deref(), Some(&b"value"[..]));
        assert_eq!(g.item(b"quoted key").unwrap().value.as_deref(), Some(&b"quoted \\\" value"[..]));
        assert_eq!(g.item(b"empty").unwrap().value, None);
        assert_eq!(g.item(b"x").unwrap().value.as_deref(), Some(&b"y"[..]));
        assert!(ini.group(b"other").unwrap().items.is_empty());

        assert!(IniFile::new(&[], &[]).load(b"orphan = 1\n").is_err());
        assert!(IniFile::new(&[], &[]).load(b"[bad] x\n").is_err());
    }
}
