/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the link graph job calculation (cargodist): the demands (`src/linkgraph/demands.cpp`), the
//! multi-commodity flow solver (`src/linkgraph/mcf.cpp`, `Path` of `linkgraphjob.cpp`) and the flow mapper
//! (`src/linkgraph/flowmapper.cpp`), and the link refresher (`src/linkgraph/refresh.cpp`). C++ copies the link graph
//! into a job, runs it in a thread and merges the planned flows into the stations when the job is joined; the
//! calculation in between is done here on a flat copy.

pub mod flowstat;
pub mod graph;
pub mod job;
pub mod refresh;
