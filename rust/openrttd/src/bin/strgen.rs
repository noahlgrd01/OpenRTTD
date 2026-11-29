/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/strgen/strgen.cpp`: the string compiler.
//!
//! Without arguments, english.txt from the source directory is parsed and table/strings.h is written to the
//! destination directory. With language files as arguments, each is compiled to a .lng language pack, using
//! english.txt as reference.

use openrttd::strgen::tables::{CMD_STRUCTS, DONT_COUNT, PLURAL_FORMS, PRAGMAS, Proc};
use openrttd::strgen::{Strgen, StringData, TEXT_TAB_END};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "strgen\n -t | --todo       replace any untranslated strings with '<TODO>'\n -w | --warning    print a warning for any untranslated strings\n -h | -? | --help  print this help message and exit\n -s | --source_dir search for english.txt in the specified directory\n -d | --dest_dir   put output file in the specified directory, create if needed\n -export-commands  export all commands and exit\n -export-plurals   export all plural forms and exit\n -export-pragmas   export all pragmas and exit\n Run without parameters and strgen will search for english.txt and parse it,\n creating strings.h. Passing an argument, strgen will translate that language\n file using english.txt as a reference and output <language>.lng.\n";

/// Path as printed in messages (`std::filesystem::path::generic_string`).
fn display(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn read(g: &Strgen, path: &Path) -> Result<Vec<u8>, ExitCode> {
    // A missing file reads as empty, like an std::ifstream that failed to open; the missing ##name is fatal.
    let _ = g;
    Ok(std::fs::read(path).unwrap_or_default())
}

fn run(g: &mut Strgen, src_dir: PathBuf, dest_dir: PathBuf, files: &[String]) -> Result<ExitCode, u8> {
    let input_path = src_dir.join("english.txt");
    let english = read(g, &input_path).unwrap_or_default();
    let mut data = StringData::new(TEXT_TAB_END);

    if files.is_empty() {
        g.parse_file(&mut data, &display(&input_path), &english, true, false).map_err(|f| f.code)?;
        if g.errors != 0 {
            return Ok(ExitCode::from(1));
        }
        let _ = std::fs::create_dir_all(&dest_dir);
        let output_path = dest_dir.join("strings.h");
        let header = g.strings_header(&data).map_err(|f| f.code)?;
        if std::fs::read(&output_path).ok().as_deref() != Some(header.as_slice()) {
            if let Err(e) = std::fs::write(&output_path, &header) {
                g.fatal::<()>(&format!("rename(tmp.xxx, {}) failed: {e}", display(&output_path))).map_err(|f| f.code)?;
            }
        }
        if g.errors != 0 {
            return Ok(ExitCode::from(1));
        }
        return Ok(ExitCode::SUCCESS);
    }

    // Parse the master file; the translations are checked against it.
    g.parse_file(&mut data, &display(&input_path), &english, true, false).map_err(|f| f.code)?;

    for file in files {
        data.free_translation();
        let lang_file = PathBuf::from(file);
        let contents = read(g, &lang_file).unwrap_or_default();
        let is_translation = lang_file.file_name().is_none_or(|n| n != "english.txt");
        g.parse_file(&mut data, &display(&lang_file), &contents, false, is_translation).map_err(|f| f.code)?;
        if g.errors != 0 {
            return Ok(ExitCode::from(1));
        }

        let mut output_file = dest_dir.join(lang_file.file_name().unwrap_or_default());
        output_file.set_extension("lng");
        match g.language_pack(&data) {
            Ok(pack) => {
                if std::fs::write(&output_file, pack).is_err() {
                    return Err(2);
                }
            }
            Err(f) => {
                // The C++ writer removes the incomplete file.
                let _ = std::fs::remove_file(&output_file);
                return Err(f.code);
            }
        }
        if g.show_warnings {
            println!("{} warnings and {} errors for {}", g.warnings, g.errors, display(&output_file));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut g = Strgen::default();
    let mut src_dir = PathBuf::from(".");
    let mut dest_dir: Option<PathBuf> = None;
    let mut files = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut value = |short: &str, long: &str| -> Option<Option<String>> {
            if a == short || a == long {
                i += 1;
                return Some(args.get(i).cloned());
            }
            a.strip_prefix(short).filter(|v| !v.is_empty() && !a.starts_with("--")).map(|v| Some(v.to_owned()))
        };
        match a {
            "-export-commands" => {
                println!("args\tflags\tcommand\treplacement");
                for cs in CMD_STRUCTS {
                    let flags = match cs.proc_ {
                        Proc::Gender => 'g',
                        Proc::Plural => 'p',
                        _ if cs.flags & DONT_COUNT != 0 => 'i',
                        _ => '0',
                    };
                    let replacement = if cs.cmd.contains("STRING") { "STRING" } else { cs.cmd };
                    println!("{}\t{flags}\t\"{}\"\t\"{replacement}\"", cs.consumes, cs.cmd);
                }
                return ExitCode::SUCCESS;
            }
            "-export-plurals" => {
                println!("count\tdescription\tnames");
                for pf in PLURAL_FORMS {
                    println!("{}\t\"{}\"\t{}", pf.plural_count, pf.description, pf.names);
                }
                return ExitCode::SUCCESS;
            }
            "-export-pragmas" => {
                println!("name\tflags\tdefault\tdescription");
                for p in PRAGMAS {
                    println!("\"{}\"\t{}\t\"{}\"\t\"{}\"", p[0], p[1], p[2], p[3]);
                }
                return ExitCode::SUCCESS;
            }
            "-t" | "--todo" => g.annotate_todos = true,
            "-w" | "--warning" => g.show_warnings = true,
            "-h" | "-?" | "--help" => {
                print!("{HELP}");
                return ExitCode::SUCCESS;
            }
            _ => {
                if let Some(v) = value("-s", "--source_dir") {
                    match v {
                        Some(v) => src_dir = PathBuf::from(v),
                        None => {
                            eprintln!("Invalid arguments");
                            return ExitCode::SUCCESS;
                        }
                    }
                } else if let Some(v) = value("-d", "--dest_dir") {
                    match v {
                        Some(v) => dest_dir = Some(PathBuf::from(v)),
                        None => {
                            eprintln!("Invalid arguments");
                            return ExitCode::SUCCESS;
                        }
                    }
                } else if a.starts_with('-') {
                    eprintln!("Invalid arguments");
                    return ExitCode::SUCCESS;
                } else {
                    files.push(a.to_owned());
                }
            }
        }
        i += 1;
    }

    // Without a destination directory, the output goes to the source directory.
    let dest_dir = dest_dir.unwrap_or_else(|| src_dir.clone());
    match run(&mut g, src_dir, dest_dir, &files) {
        Ok(code) => code,
        Err(code) => ExitCode::from(code),
    }
}
