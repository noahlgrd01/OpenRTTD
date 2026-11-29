/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Savegame inspection tool.
//!
//! `savtool info <file>`: list the chunks of a savegame.
//! `savtool diff <a> <b> [--ignore ID,ID,...]`: compare two savegames chunk by chunk and element by
//! element. Exit status 0 when identical (ignoring the given chunks), 1 otherwise.

use openrttd::map::MapState;
use openrttd::saveload::container::{Chunk, Savegame, read_savegame};
use openrttd::saveload::map_chunks::{Layer, encode_layer, load_map};
use openrttd::saveload::table::{decode_element, diff_values, parse_header};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::process::ExitCode;

fn load(path: &str) -> Result<Savegame, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    read_savegame(&bytes).map_err(|e| format!("{path}: {e}"))
}

fn digest(c: &Chunk) -> u64 {
    let mut h = DefaultHasher::new();
    c.header.hash(&mut h);
    c.elements.hash(&mut h);
    c.riff.hash(&mut h);
    h.finish()
}

fn info(path: &str) -> Result<(), String> {
    let s = load(path)?;
    println!("{path}: format {:?}, version {}.{}, {} chunks", s.format, s.version, s.minor_version, s.chunks.len());
    for c in &s.chunks {
        let bytes: usize = c.riff.len() + c.elements.iter().map(|e| e.data.len()).sum::<usize>();
        println!("  {} {:<12} {:>6} elements {:>9} bytes  {:016x}", c.name(), format!("{:?}", c.kind), c.elements.len(), bytes, digest(c));
    }
    Ok(())
}

fn map(path: &str) -> Result<bool, String> {
    let s = load(path)?;
    let mut m = MapState::empty();
    load_map(&s, &mut m).map_err(|e| format!("{path}: {e}"))?;
    println!("{path}: map {}x{} ({} tiles)", m.size_x, m.size_y, m.size);
    let mut ok = true;
    for layer in Layer::ALL {
        let same = s.chunk(layer.chunk_id()).is_some_and(|c| c.riff == encode_layer(&m, layer));
        ok &= same;
        println!("  {} re-encoded: {}", String::from_utf8_lossy(layer.chunk_id()), if same { "identical" } else { "DIFFERENT" });
    }
    let mut types = [0usize; 16];
    for t in m.base_tiles() {
        types[(t.type_ >> 4) as usize] += 1;
    }
    let max_height = m.base_tiles().iter().map(|t| t.height).max().unwrap_or(0);
    println!("  tiles per type: {:?}", &types[..12]);
    println!("  highest tile: {max_height}");
    Ok(ok)
}

/// A field path such as \`GLOG[0].action[0].revision[0].revision.text\` is ignored when, without its
/// indices (\`GLOG.action.revision.revision.text\`), it equals or starts with an ignored entry.
fn is_ignored(path: &str, ignore: &[String]) -> bool {
    let mut normalized = String::with_capacity(path.len());
    let mut in_index = false;
    for c in path.chars() {
        match c {
            '[' => in_index = true,
            ']' => in_index = false,
            _ if !in_index => normalized.push(c),
            _ => {}
        }
    }
    ignore.iter().any(|i| normalized == *i || normalized.starts_with(&format!("{i}.")))
}

fn dump(path: &str, id: &str, index: Option<u32>) -> Result<bool, String> {
    let s = load(path)?;
    let id: [u8; 4] = id.as_bytes().try_into().map_err(|_| "chunk ids have 4 letters".to_string())?;
    let c = s.chunk(&id).ok_or_else(|| format!("no chunk {}", String::from_utf8_lossy(&id)))?;
    let fields = parse_header(c.header.as_deref().ok_or("not a table chunk")?).map_err(|e| e.to_string())?;
    let e = match index {
        Some(i) => c.elements.iter().find(|e| e.index == i),
        None => c.elements.first(),
    }
    .ok_or("no such element")?;
    let (values, rest) = decode_element(&fields, &e.data).map_err(|e| e.to_string())?;
    println!("{}[{}]:", c.name(), e.index);
    for (f, v) in fields.iter().zip(&values) {
        println!("  {} = {v}", f.name);
    }
    if rest > 0 {
        println!("  ({rest} bytes of extra data)");
    }
    Ok(true)
}

fn first_diff(a: &[u8], b: &[u8]) -> Option<usize> {
    a.iter().zip(b).position(|(x, y)| x != y).or((a.len() != b.len()).then(|| a.len().min(b.len())))
}

fn diff(pa: &str, pb: &str, ignore: &[String]) -> Result<bool, String> {
    let a = load(pa)?;
    let b = load(pb)?;
    let mut same = true;
    if a.version != b.version {
        println!("version differs: {} vs {}", a.version, b.version);
        same = false;
    }
    let ids: Vec<[u8; 4]> = a.chunks.iter().chain(&b.chunks).map(|c| c.id).fold(Vec::new(), |mut v, id| {
        if !v.contains(&id) {
            v.push(id);
        }
        v
    });
    for id in ids {
        let name = String::from_utf8_lossy(&id).into_owned();
        if ignore.contains(&name) {
            continue;
        }
        let (ca, cb) = match (a.chunk(&id), b.chunk(&id)) {
            (Some(x), Some(y)) => (x, y),
            (x, _) => {
                println!("{name}: only in {}", if x.is_some() { pa } else { pb });
                same = false;
                continue;
            }
        };
        if ca == cb {
            continue;
        }
        if ca.header != cb.header {
            println!("{name}: table header differs");
            same = false;
        }
        if let Some(off) = first_diff(&ca.riff, &cb.riff) {
            println!("{name}: RIFF payload differs at offset {off} ({} vs {} bytes)", ca.riff.len(), cb.riff.len());
        }
        if ca.elements.len() != cb.elements.len() {
            println!("{name}: {} vs {} elements", ca.elements.len(), cb.elements.len());
        }
        let mut shown = 0;
        let fields = ca.header.as_deref().filter(|_| ca.header == cb.header).and_then(|h| parse_header(h).ok());
        for (ea, eb) in ca.elements.iter().zip(&cb.elements) {
            if ea == eb {
                continue;
            }
            // Table chunks: report the differing fields by name.
            let decoded = fields.as_ref().and_then(|f| Some((f, decode_element(f, &ea.data).ok()?, decode_element(f, &eb.data).ok()?)));
            if let Some((f, (va, ra), (vb, rb))) = decoded {
                let mut msgs = Vec::new();
                diff_values(&format!("{name}[{}]", ea.index), f, &va, &vb, &mut |path, a, b| {
                    if !is_ignored(path, ignore) {
                        msgs.push(format!("{path}: {a} vs {b}"));
                    }
                });
                if ra != rb || ea.data[ea.data.len() - ra..] != eb.data[eb.data.len() - rb..] {
                    msgs.push(format!("{name}[{}]: extra data differs", ea.index));
                }
                if msgs.is_empty() {
                    continue;
                }
                for m in msgs {
                    if shown < 20 {
                        println!("{m}");
                    }
                    shown += 1;
                }
                continue;
            }
            if shown < 20 {
                let off = first_diff(&ea.data, &eb.data).unwrap_or(0);
                println!("{name}: element {} differs at byte {off} ({} vs {} bytes)", ea.index, ea.data.len(), eb.data.len());
            }
            shown += 1;
        }
        if shown == 0 && ca.header == cb.header && ca.riff == cb.riff && ca.elements.len() == cb.elements.len() {
            // Only ignored fields differ.
            continue;
        }
        same = false;
        if shown > 20 {
            println!("{name}: ... {} differences in total", shown);
        }
    }
    Ok(same)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("info") if args.len() == 2 => info(&args[1]).map(|_| true),
        Some("map") if args.len() == 2 => map(&args[1]),
        Some("dump") if args.len() == 3 || args.len() == 4 => dump(&args[1], &args[2], args.get(3).and_then(|i| i.parse().ok())),
        Some("diff") if args.len() == 3 || (args.len() == 5 && args[3] == "--ignore") => {
            let ignore: Vec<String> = args.get(4).map(|s| s.split(',').map(str::to_owned).collect()).unwrap_or_default();
            diff(&args[1], &args[2], &ignore)
        }
        _ => Err("usage: savtool info <file> | savtool map <file> | savtool dump <file> <CHUNK> [index] | savtool diff <a> <b> [--ignore ID,ID,...]".into()),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
