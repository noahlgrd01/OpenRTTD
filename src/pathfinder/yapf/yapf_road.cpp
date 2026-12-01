/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file yapf_road.cpp The road pathfinding. */

#include "../../stdafx.h"
#include "../../landscape.h"
#include "../pathfinder_func.h"
#include "../follow_track.hpp"
#include "yapf.h"
#include "../../roadstop_base.h"
#include "../../bridge.h"
#include "../../road.h"
#include "../../landscape.h"
#include "../../rust/rttd_pathfinder.h"

#include "../../safeguards.h"

/* The road vehicle pathfinder is in Rust (rust/openrttd/src/pathfinder/yapf_road.rs). */

static int32_t PfRoadStopCost(uint32_t t, uint8_t td)
{
	const TileIndex tile{t};
	const Trackdir trackdir = static_cast<Trackdir>(td);
	int cost = 0;
	if (IsRoadWaypoint(tile)) return cost;

	const YAPFSettings &settings = _settings_game.pf.yapf;
	const RoadStop *rs = RoadStop::GetByTile(tile, GetRoadStopType(tile));
	if (IsDriveThroughStopTile(tile)) {
		/* Increase the cost for drive-through road stops */
		cost += settings.road_stop_penalty;
		DiagDirection dir = TrackdirToExitdir(trackdir);
		if (!RoadStop::IsDriveThroughRoadStopContinuation(tile, tile - TileOffsByDiagDir(dir))) {
			/* When we're the first road stop in a 'queue' of them we increase
			 * cost based on the fill percentage of the whole queue. */
			const RoadStop::Entry &entry = rs->GetEntry(dir);
			cost += entry.GetOccupied() * settings.road_stop_occupied_penalty / entry.GetLength();
		}
	} else {
		/* Increase cost for filled road stops */
		cost += settings.road_stop_bay_occupied_penalty * (!rs->IsFreeBay(0) + !rs->IsFreeBay(1)) / 2;
	}
	return cost;
}

static int32_t PfCenterZ(uint32_t t)
{
	/* height of the center of the tile */
	const TileIndex tile{t};
	return GetSlopePixelZ(TileX(tile) * TILE_SIZE + TILE_SIZE / 2, TileY(tile) * TILE_SIZE + TILE_SIZE / 2, true);
}

static const RttdRoadPfHost _road_pf_host = {PfRoadStopCost, PfCenterZ};

/** The speed tables and the query of a road vehicle. */
struct RoadPfQuery {
	std::array<uint16_t, MAX_BRIDGES> bridge_speeds;
	std::array<uint16_t, ROADTYPE_END> roadtype_speeds;
	RttdRoadPfQuery q{};

	explicit RoadPfQuery(const RoadVehicle *v)
	{
		for (uint i = 0; i < MAX_BRIDGES; i++) this->bridge_speeds[i] = GetBridgeSpec(i)->speed;
		for (uint rt = 0; rt < ROADTYPE_END; rt++) this->roadtype_speeds[rt] = GetRoadTypeInfo(static_cast<RoadType>(rt))->max_speed;

		const YAPFSettings &settings = _settings_game.pf.yapf;
		this->q.rtt = to_underlying(GetRoadTramType(v->roadtype));
		this->q.owner = v->owner.base();
		this->q.compatible_roadtypes = v->compatible_roadtypes.base();
		this->q.max_veh_speed = std::min<int>(v->GetDisplayMaxSpeed(), v->current_order.GetMaxSpeed() * 2);
		this->q.max_search_nodes = settings.max_search_nodes;
		this->q.road_slope_penalty = settings.road_slope_penalty;
		this->q.road_curve_penalty = settings.road_curve_penalty;
		this->q.road_crossing_penalty = settings.road_crossing_penalty;
		this->q.bridge_speeds = this->bridge_speeds.data();
		this->q.bridge_speeds_count = MAX_BRIDGES;
		this->q.roadtype_speeds = this->roadtype_speeds.data();
	}

	/** Set the destination of the vehicle (CYapfDestinationTileRoadT::SetDestination). */
	void SetDestination(const RoadVehicle *v)
	{
		if (v->current_order.IsType(OT_GOTO_STATION) || v->current_order.IsType(OT_GOTO_WAYPOINT)) {
			const StationID dest_station = v->current_order.GetDestination().ToStationID();
			const StationType station_type = v->current_order.IsType(OT_GOTO_WAYPOINT) ? StationType::RoadWaypoint : (v->IsBus() ? StationType::Bus : StationType::Truck);
			this->q.to_station = true;
			this->q.dest_station = dest_station.base();
			this->q.station_type = to_underlying(station_type);
			this->q.dest_tile = CalcClosestStationTile(dest_station, v->tile, station_type).base();
			this->q.non_artic = !v->HasArticulatedPart();
		} else {
			this->q.to_station = false;
			this->q.dest_tile = (v->dest_tile == INVALID_TILE ? TileIndex{} : v->dest_tile).base();
		}
	}
};

static void AppendRoadPath(void *ctx, const RttdRoadPathElement *elements, size_t len)
{
	RoadVehPathCache &path_cache = *static_cast<RoadVehPathCache *>(ctx);
	for (size_t i = 0; i < len; i++) path_cache.emplace_back(static_cast<Trackdir>(elements[i].trackdir), TileIndex{elements[i].tile});
}

/**
 * Choose the trackdir of a road vehicle at a junction (CYapfFollowRoadT::ChooseRoadTrack).
 * @param v The vehicle.
 * @param tile The tile the vehicle is about to enter.
 * @param enterdir The direction it enters the tile in.
 * @param[out] path_found Whether a path to the destination was found.
 * @param[out] path_cache The choices to cache.
 * @return The trackdir to take, or Trackdir::Invalid without any suggestion.
 */
static Trackdir ChooseRoadTrack(const RoadVehicle *v, TileIndex tile, DiagDirection enterdir, bool &path_found, RoadVehPathCache &path_cache)
{
	/* Handle special case - when next tile is destination tile.
	 * However, when going to a station the (initial) destination
	 * tile might not be a station, but a junction, in which case
	 * this method forces the vehicle to jump in circles. */
	if (tile == v->dest_tile && !v->current_order.IsType(OT_GOTO_STATION)) {
		/* choose diagonal trackdir reachable from enterdir */
		return DiagDirToDiagTrackdir(enterdir);
	}

	RoadPfQuery pq(v);
	pq.SetDestination(v);
	const Trackdir next_trackdir = static_cast<Trackdir>(rttd_road_choose_track(&_road_pf_host, &pq.q, tile.base(), to_underlying(enterdir), &path_found, AppendRoadPath, &path_cache));
	if (next_trackdir == Trackdir::Invalid) return next_trackdir;

	/* Check if target is a station, and cached path leads to within YAPF_ROADVEH_PATH_CACHE_DESTINATION_LIMIT
	 * tiles of the dest tile */
	const Station *st = pq.q.to_station ? Station::GetIfValid(StationID{pq.q.dest_station}) : nullptr;
	if (st != nullptr) {
		const RoadStop *stop = st->GetPrimaryRoadStop(v);
		if (stop != nullptr && (IsDriveThroughStopTile(stop->xy) || stop->GetNextRoadStop(v) != nullptr)) {
			/* Destination station has at least 2 usable road stops, or first is a drive-through stop,
			 * trim end of path cache within a number of tiles of road stop tile area */
			TileArea non_cached_area = v->IsBus() ? st->bus_station : st->truck_station;
			non_cached_area.Expand(YAPF_ROADVEH_PATH_CACHE_DESTINATION_LIMIT);

			/* Find the first tile not contained by the non-cacheable area, and remove from the cache. */
			auto it = std::find_if(std::begin(path_cache), std::end(path_cache), [&non_cached_area](const auto &pc) { return !non_cached_area.Contains(pc.tile); });
			path_cache.erase(std::begin(path_cache), it);
		}
	}
	return next_trackdir;
}

Trackdir YapfRoadVehicleChooseTrack(const RoadVehicle *v, TileIndex tile, DiagDirection enterdir, TrackdirBits trackdirs, bool &path_found, RoadVehPathCache &path_cache)
{
	Trackdir td_ret = ChooseRoadTrack(v, tile, enterdir, path_found, path_cache);

	return (td_ret != Trackdir::Invalid) ? td_ret : trackdirs.GetNthSetBit(0).value();
}

FindDepotData YapfRoadVehicleFindNearestDepot(const RoadVehicle *v, int max_distance)
{
	TileIndex tile = v->tile;
	Trackdir trackdir = v->GetVehicleTrackdir();

	if (!GetTrackdirBitsForRoad(tile, GetRoadTramType(v->roadtype)).Test(trackdir)) {
		return FindDepotData();
	}

	RoadPfQuery pq(v);
	uint32_t depot;
	int32_t cost;
	if (!rttd_road_find_nearest_depot(&_road_pf_host, &pq.q, tile.base(), to_underlying(trackdir), max_distance, &depot, &cost)) return FindDepotData();
	return FindDepotData(TileIndex{depot}, cost);
}
