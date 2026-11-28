/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Savegame versions (`SaveLoadVersion`), generated from `src/saveload/saveload.h` by `build.rs`.

#![allow(non_upper_case_globals)]

include!(concat!(env!("OUT_DIR"), "/sl_version.rs"));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_versions() {
        // Values documented in saveload.h.
        assert_eq!(BigMap, 5);
        assert_eq!(MultipleRoadStops, 6);
        assert_eq!(BridgeWormhole, 42);
        assert_eq!(EndPatchpacks, 286);
        assert_eq!(RiffToArray, 294);
        assert_eq!(EngineRenewsOwnership, 369);
        assert_eq!(CURRENT, MaxVersion - 1);
    }
}
