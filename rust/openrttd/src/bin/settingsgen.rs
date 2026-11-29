/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/settingsgen/settingsgen.cpp`: tool generating the settings tables from the INI files in
//! `src/table/settings`.
//!
//! For every group of an INI file whose name is a template name, the template is written with its
//! variables (`$name`) replaced by the values of the group (or of the [defaults] group), surrounded by
//! the #if/#ifdef/#ifndef conditions of the group. The [pre-amble] and [post-amble] groups are copied
//! verbatim, and the [validation] templates are written after all the settings.

use openrttd::ini::{Group, GroupType, IniFile, Item};
use std::path::Path;
use std::process::ExitCode;

const PREAMBLE_GROUP_NAME: &str = "pre-amble";
const POSTAMBLE_GROUP_NAME: &str = "post-amble";
const TEMPLATES_GROUP_NAME: &str = "templates";
const VALIDATION_GROUP_NAME: &str = "validation";
const DEFAULTS_GROUP_NAME: &str = "defaults";

fn fatal(msg: impl std::fmt::Display) -> ! {
    eprintln!("settingsgen: FATAL: {msg}");
    std::process::exit(1);
}

/// Output of the settings and of the validation templates.
#[derive(Default)]
struct Output {
    stored: Vec<u8>,
    post_amble: Vec<u8>,
}

/// `DumpGroup`: copy a sequence group.
fn dump_group(ini: &IniFile, name: &str, out: &mut Vec<u8>) {
    if let Some(g) = ini.group(name.as_bytes()).filter(|g| g.kind == GroupType::Sequence) {
        for item in g.items.iter().filter(|i| !i.name.is_empty()) {
            out.extend_from_slice(&item.name);
            out.push(b'\n');
        }
    }
}

/// `FindItemValue`: value of a template variable, from the group or else the defaults.
fn find_item_value<'a>(name: &[u8], grp: &'a Group, defaults: Option<&'a Group>) -> Option<&'a [u8]> {
    grp.item(name).or_else(|| defaults.and_then(|d| d.item(name))).and_then(|i| i.value.as_deref())
}

/// `DumpLine`: write a template for a group.
fn dump_line(item: &Item, grp: &Group, defaults: Option<&Group>, out: &mut Vec<u8>) {
    let mut count = 0;
    for pp in ["if", "ifdef", "ifndef"] {
        if let Some(condition) = find_item_value(pp.as_bytes(), grp, defaults) {
            out.push(b'#');
            out.extend_from_slice(pp.as_bytes());
            out.push(b' ');
            out.extend_from_slice(condition);
            out.push(b'\n');
            count += 1;
        }
    }

    // Variables of the form '$[_a-z0-9]+' are replaced by their value; '$$' is a literal '$'.
    let text = item.value.as_deref().unwrap_or_default();
    let is_var_char = |c: u8| c == b'_' || c.is_ascii_lowercase() || c.is_ascii_digit();
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        i += 1;
        if c != b'$' {
            out.push(c);
            continue;
        }
        if text.get(i) == Some(&b'$') {
            i += 1;
            out.push(b'$');
            continue;
        }
        let start = i;
        while i < text.len() && is_var_char(text[i]) {
            i += 1;
        }
        if i > start {
            if let Some(v) = find_item_value(&text[start..i], grp, defaults) {
                out.extend_from_slice(v);
            }
        } else {
            out.push(b'$');
        }
    }
    out.push(b'\n');
    for _ in 0..count {
        out.extend_from_slice(b"#endif\n");
    }
}

/// `DumpSections`: write every non-special group through its template.
fn dump_sections(ini: &IniFile, out: &mut Output) {
    let special = [PREAMBLE_GROUP_NAME, POSTAMBLE_GROUP_NAME, DEFAULTS_GROUP_NAME, TEMPLATES_GROUP_NAME, VALIDATION_GROUP_NAME];
    let defaults = ini.group(DEFAULTS_GROUP_NAME.as_bytes());
    let validation = ini.group(VALIDATION_GROUP_NAME.as_bytes());
    let Some(templates) = ini.group(TEMPLATES_GROUP_NAME.as_bytes()) else {
        return;
    };

    for grp in &ini.groups {
        if special.iter().any(|s| s.as_bytes() == grp.name) {
            continue;
        }
        let template = templates.item(&grp.name).filter(|i| i.value.is_some());
        let Some(template) = template else {
            fatal(format!("Cannot find template {}", String::from_utf8_lossy(&grp.name)));
        };
        dump_line(template, grp, defaults, &mut out.stored);

        if let Some(v) = validation.and_then(|v| v.item(&grp.name)).filter(|i| i.value.is_some()) {
            dump_line(v, grp, defaults, &mut out.post_amble);
        }
    }
}

/// `ProcessIniFile`.
fn process_ini_file(path: &str, out: &mut Output) {
    let mut ini = IniFile::new(&[], &[PREAMBLE_GROUP_NAME, POSTAMBLE_GROUP_NAME]);
    // A file that cannot be opened is silently skipped, like the C++ loader does.
    let Ok(data) = std::fs::read(path) else {
        return;
    };
    if let Err(e) = ini.load(&data) {
        fatal(e);
    }
    dump_group(&ini, PREAMBLE_GROUP_NAME, &mut out.stored);
    dump_sections(&ini, out);
    dump_group(&ini, POSTAMBLE_GROUP_NAME, &mut out.stored);
}

fn read_append(path: Option<&str>) -> Vec<u8> {
    match path {
        None => Vec::new(),
        Some(p) => std::fs::read(p).unwrap_or_else(|_| fatal(format!("Cannot open file {p} for copying"))),
    }
}

const HELP: &str = "settingsgen\n\
Usage: settingsgen [options] ini-file...\n\
with options:\n\
   -h, -?, --help          Print this help message and exit\n\
   -b FILE, --before FILE  Copy FILE before all settings\n\
   -a FILE, --after FILE   Copy FILE after all settings\n\
   -o FILE, --output FILE  Write output to FILE\n";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut output, mut before, mut after) = (None, None, None);
    let mut files = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut value = |short: &str, long: &str| -> Option<String> {
            if a == short || a == long {
                i += 1;
                return args.get(i).cloned().or_else(|| Some(String::new())).filter(|_| i < args.len());
            }
            if let Some(v) = a.strip_prefix(short).filter(|v| !v.is_empty() && !a.starts_with("--")) {
                return Some(v.to_owned());
            }
            None
        };
        if a == "-h" || a == "-?" || a == "--help" {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        } else if let Some(v) = value("-o", "--output") {
            output = Some(v);
        } else if let Some(v) = value("-b", "--before") {
            before = Some(v);
        } else if let Some(v) = value("-a", "--after") {
            after = Some(v);
        } else if a.starts_with('-') {
            eprintln!("Invalid arguments");
            return ExitCode::from(1);
        } else {
            files.push(a.to_owned());
        }
        i += 1;
    }

    let mut out = Output::default();
    for f in &files {
        process_ini_file(f, &mut out);
    }

    let mut result = read_append(before.as_deref());
    result.extend_from_slice(&out.stored);
    result.extend_from_slice(&out.post_amble);
    result.extend_from_slice(&read_append(after.as_deref()));

    match output {
        None => {
            use std::io::Write;
            if std::io::stdout().write_all(&result).is_err() {
                fatal("Cannot write output");
            }
        }
        Some(path) => {
            // Only replace the output when it changed, so its timestamp stays for unchanged settings.
            if std::fs::read(&path).ok().as_deref() != Some(result.as_slice()) {
                let tmp = Path::new(&path).with_extension("tmp-settingsgen");
                if std::fs::write(&tmp, &result).is_err() {
                    fatal(format!("Cannot open file {}", tmp.display()));
                }
                if let Err(e) = std::fs::rename(&tmp, &path) {
                    fatal(format!("rename({}, {path}) failed: {e}", tmp.display()));
                }
            }
        }
    }
    ExitCode::SUCCESS
}
