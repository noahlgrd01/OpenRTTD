/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file signal.cpp Functions related to rail signals updating. */

#include "stdafx.h"
#include "signal_func.h"
#include "viewport_func.h"
#include "train.h"
#include "tunnelbridge.h"
#include "road_func.h"
#include "newgrf_station.h"
#include "base_station_base.h"
#include "settings_type.h"
#include "rust/rttd_ffi.h"

#include "table/signal_data.h"

#include "safeguards.h"

/* The signal blocks are updated by Rust (rust/openrttd/src/rail/signal.rs). */

static void RailMarkTileDirty(uint32_t tile)
{
	MarkTileDirtyByTile(TileIndex{tile});
}

static void RailMarkBridgeDirty(uint32_t tile)
{
	MarkBridgeDirty(TileIndex{tile});
}

static void RailUpdateLevelCrossing(uint32_t tile, bool sound)
{
	UpdateLevelCrossing(TileIndex{tile}, sound);
}

static void RailTriggerStation(uint32_t t)
{
	const TileIndex tile{t};
	auto *st = BaseStation::GetByTile(tile);
	TriggerStationRandomisation(st, tile, StationRandomTrigger::PathReservation);
	TriggerStationAnimation(st, tile, StationAnimationTrigger::PathReservation);
}

/** Give the Rust railway code what it needs from C++, before the game runs. */
static const struct RailInit {
	RailInit()
	{
		rttd_rail_init({BaseOffset<Train, RttdTrainMotion>(), RailMarkTileDirty, RailMarkBridgeDirty, RailUpdateLevelCrossing, RailTriggerStation, &_settings_client.gui.show_track_reservation});
	}
} _rail_init;

/** Update signals in buffer. Called from 'outside'. */
void UpdateSignalsInBuffer()
{
	rttd_signal_update_in_buffer();
}

/**
 * Add track to signal update buffer
 *
 * @param tile tile where we start
 * @param track track at which ends we will update signals
 * @param owner owner whose signals we will update
 */
void AddTrackToSignalBuffer(TileIndex tile, Track track, Owner owner)
{
	rttd_signal_add_track(tile.base(), to_underlying(track), owner.base());
}

/**
 * Add side of tile to signal update buffer
 *
 * @param tile tile where we start
 * @param side side of tile
 * @param owner owner whose signals we will update
 */
void AddSideToSignalBuffer(TileIndex tile, DiagDirection side, Owner owner)
{
	rttd_signal_add_side(tile.base(), to_underlying(side), owner.base());
}

/**
 * Update signals, starting at one side of a tile
 * Will check tile next to this at opposite side too
 *
 * @see UpdateSignalsInBuffer()
 * @param tile tile where we start
 * @param side side of tile
 * @param owner owner whose signals we will update
 * @return the state of the first segment
 */
SigSegState UpdateSignalsOnSegment(TileIndex tile, DiagDirection side, Owner owner)
{
	return static_cast<SigSegState>(rttd_signal_update_on_segment(tile.base(), to_underlying(side), owner.base()));
}

/**
 * Update signals at segments that are at both ends of
 * given (existent or non-existent) track
 *
 * @see UpdateSignalsInBuffer()
 * @param tile tile where we start
 * @param track track at which ends we will update signals
 * @param owner owner whose signals we will update
 */
void SetSignalsOnBothDir(TileIndex tile, Track track, Owner owner)
{
	rttd_signal_set_on_both_dir(tile.base(), to_underlying(track), owner.base());
}
