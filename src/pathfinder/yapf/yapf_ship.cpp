/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file yapf_ship.cpp Implementation of YAPF for ships. */

#include "../../stdafx.h"
#include "../../ship.h"
#include "../../vehicle_func.h"
#include "../../station_base.h"
#include "../../core/random_func.hpp"

#include "../../landscape.h"
#include "../pathfinder_func.h"
#include "../follow_track.hpp"
#include "yapf.h"
#include "../water_regions.h"
#include "../../rust/rttd_pathfinder.h"

#include "../../safeguards.h"

/* The ship pathfinder is in Rust (rust/openrttd/src/pathfinder/yapf_ship.rs). */

static bool PfIsShipDestination(uint32_t tile, uint16_t station)
{
	return IsShipDestinationTile(TileIndex{tile}, StationID{station});
}

static uint32_t PfDockingShips(uint32_t tile)
{
	/* Ignore other vehicles (aircraft) and ships inside depot. */
	return static_cast<uint32_t>(std::ranges::count_if(VehiclesOnTile(TileIndex{tile}), [](const Vehicle *v) {
		return v->type == VehicleType::Ship && !v->vehstatus.Test(VehState::Hidden);
	}));
}

static uint32_t PfRandomRange(uint32_t limit)
{
	return RandomRange(limit);
}

static const RttdShipPfHost _ship_pf_host = {PfIsShipDestination, PfDockingShips, PfRandomRange};

static void SetShipPath(void *ctx, const uint8_t *trackdirs, size_t len)
{
	ShipPathCache &path_cache = *static_cast<ShipPathCache *>(ctx);
	path_cache.clear();
	for (size_t i = 0; i < len; i++) path_cache.emplace_back(static_cast<Trackdir>(trackdirs[i]));
}

/**
 * Run the ship pathfinder.
 * @param v The ship.
 * @param tile The tile the ship is about to enter.
 * @param forward_dirs The trackdirs to go forward.
 * @param reverse_dirs The trackdirs to reverse.
 * @param[out] path_found Whether a path to the destination was found.
 * @param[out] path_cache The path to cache.
 * @param[out] best_origin_dir The trackdir of the origin of the best path.
 * @return The trackdir to take, or Trackdir::Invalid to reverse.
 */
static Trackdir ChooseShipTrack(const Ship *v, TileIndex tile, TrackdirBits forward_dirs, TrackdirBits reverse_dirs, bool &path_found, ShipPathCache &path_cache, Trackdir &best_origin_dir)
{
	RttdShipPfQuery q{};
	q.tile = v->tile.base();
	q.vehicle_trackdir = to_underlying(v->GetVehicleTrackdir());

	std::vector<uint32_t> origins;
	if (v->current_order.IsType(OT_GOTO_STATION)) {
		const StationID station_id = v->current_order.GetDestination().ToStationID();
		q.to_station = true;
		q.dest_station = station_id.base();
		q.dest_tile = CalcClosestStationTile(station_id, v->tile, StationType::Dock).base();
		const BaseStation *station = BaseStation::Get(station_id);
		for (const auto &t : station->GetTileArea(StationType::Dock)) {
			if (IsDockingTile(t) && IsShipDestinationTile(t, station_id)) origins.push_back(t.base());
		}
	} else {
		q.to_station = false;
		q.dest_tile = (v->dest_tile == INVALID_TILE ? TileIndex{} : v->dest_tile).base();
		origins.push_back(q.dest_tile);
	}
	q.region_origins = origins.data();
	q.region_origins_count = static_cast<uint32_t>(origins.size());

	const ShipVehicleInfo *svi = ShipVehInfo(v->engine_type);
	q.ocean_speed_frac = svi->ocean_speed_frac;
	q.canal_speed_frac = svi->canal_speed_frac;
	q.canal_speed = svi->ApplyWaterClassSpeedFrac(svi->max_speed, false);
	q.curve45_penalty = _settings_game.pf.yapf.ship_curve45_penalty;
	q.curve90_penalty = _settings_game.pf.yapf.ship_curve90_penalty;

	RttdShipPfResult res = rttd_ship_choose_track(&_ship_pf_host, &q, tile.base(), forward_dirs.base(), reverse_dirs.base(), SetShipPath, &path_cache);
	path_found = res.path_found;
	best_origin_dir = static_cast<Trackdir>(res.best_origin_dir);
	return static_cast<Trackdir>(res.trackdir);
}

static Trackdir GetRandomTrackdir(TrackdirBits trackdirs)
{
	return trackdirs.GetNthSetBit(RandomRange(trackdirs.Count())).value_or(Trackdir::Invalid);
}

Track YapfShipChooseTrack(const Ship *v, TileIndex tile, bool &path_found, ShipPathCache &path_cache)
{
	Trackdir best_origin_dir = Trackdir::Invalid;
	const TrackdirBits origin_dirs = TrackdirToTrackdirBits(v->GetVehicleTrackdir());
	const Trackdir td_ret = ChooseShipTrack(v, tile, origin_dirs, {}, path_found, path_cache, best_origin_dir);
	return (td_ret != Trackdir::Invalid) ? TrackdirToTrack(td_ret) : Track::Invalid;
}

bool YapfShipCheckReverse(const Ship *v, Trackdir *trackdir)
{
	bool path_found = false;
	ShipPathCache dummy_cache;
	Trackdir best_origin_dir = Trackdir::Invalid;

	if (trackdir == nullptr) {
		/* The normal case, typically called when ships leave a dock. */
		const Trackdir reverse_dir = ReverseTrackdir(v->GetVehicleTrackdir());
		const TrackdirBits forward_dirs = TrackdirToTrackdirBits(v->GetVehicleTrackdir());
		const TrackdirBits reverse_dirs = TrackdirToTrackdirBits(reverse_dir);
		(void)ChooseShipTrack(v, v->tile, forward_dirs, reverse_dirs, path_found, dummy_cache, best_origin_dir);
		return path_found && best_origin_dir == reverse_dir;
	} else {
		/* This gets called when a ship suddenly can't move forward, e.g. due to terraforming. */
		const DiagDirection entry = ReverseDiagDir(VehicleExitDir(v->direction, v->state));
		const TrackdirBits reverse_dirs = DiagdirReachesTrackdirs(entry) & GetTileTrackStatus(v->tile, TransportType::Water, RoadTramType::Invalid, entry).trackdirs;
		(void)ChooseShipTrack(v, v->tile, {}, reverse_dirs, path_found, dummy_cache, best_origin_dir);
		*trackdir = path_found && best_origin_dir != Trackdir::Invalid ? best_origin_dir : GetRandomTrackdir(reverse_dirs);
		return true;
	}
}
