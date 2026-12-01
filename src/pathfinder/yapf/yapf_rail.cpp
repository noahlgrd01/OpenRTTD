/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file yapf_rail.cpp The rail pathfinding. */

#include "../../stdafx.h"
#include "../../landscape.h"
#include "../pathfinder_func.h"
#include "../follow_track.hpp"
#include "yapf.h"
#include "yapf_cache.h"
#include "../../bridge.h"
#include "../../pbs.h"
#include "../../waypoint_base.h"
#include "../../viewport_func.h"
#include "../../newgrf_station.h"
#include "../../rust/rttd_pathfinder.h"

#include "../../safeguards.h"

/* The train pathfinder is in Rust (rust/openrttd/src/pathfinder/yapf_rail.rs). */

static bool PfIsSafeWaitingPosition(void *ctx, uint32_t tile, uint8_t td, bool include_line_end, bool forbid_90deg)
{
	return IsSafeWaitingPosition(static_cast<const Train *>(ctx), TileIndex{tile}, static_cast<Trackdir>(td), include_line_end, forbid_90deg);
}

static bool PfIsWaitingPositionFree(void *ctx, uint32_t tile, uint8_t td, bool forbid_90deg)
{
	return IsWaitingPositionFree(static_cast<const Train *>(ctx), TileIndex{tile}, static_cast<Trackdir>(td), forbid_90deg);
}

static bool PfBridgeFlatRamp(uint32_t t)
{
	const TileIndex tile{t};
	return HasBridgeFlatRamp(GetTileSlope(tile), DiagDirToAxis(GetTunnelBridgeDirection(tile)));
}

/**
 * Try to reserve a whole platform (CYapfReserveTrack::ReserveRailStationPlatform).
 * @param[in,out] t The first tile; the tile past the platform, or the reserved tile when failing.
 * @param d The direction to reserve in.
 * @param origin The tile the reservation originates from.
 * @return Whether the platform was reserved.
 */
static bool PfReserveStationPlatform(uint32_t *t, uint8_t d, uint32_t origin)
{
	TileIndex tile{*t};
	const TileIndex start = tile;
	const TileIndexDiff diff = TileOffsByDiagDir(static_cast<DiagDirection>(d));

	do {
		if (HasStationReservation(tile)) {
			*t = tile.base();
			return false;
		}
		SetRailStationReservation(tile, true);
		MarkTileDirtyByTile(tile);
		tile = TileAdd(tile, diff);
	} while (IsCompatibleTrainStationTile(tile, start) && tile != TileIndex{origin});

	auto *st = Station::GetByTile(start);
	TriggerStationRandomisation(st, start, StationRandomTrigger::PathReservation);
	TriggerStationAnimation(st, start, StationAnimationTrigger::PathReservation);

	*t = tile.base();
	return true;
}

static bool PfTryReserveRailTrack(uint32_t tile, uint8_t track)
{
	return TryReserveRailTrack(TileIndex{tile}, static_cast<Track>(track));
}

static void PfTurnSignalRed(uint32_t t, uint8_t td)
{
	const TileIndex tile{t};
	SetSignalStateByTrackdir(tile, static_cast<Trackdir>(td), SignalState::Red);
	MarkTileDirtyByTile(tile);
}

static void PfSetSignalGreen(uint32_t tile, uint8_t td)
{
	SetSignalStateByTrackdir(TileIndex{tile}, static_cast<Trackdir>(td), SignalState::Green);
}

static void PfTriggerWaypoint(uint32_t t)
{
	const TileIndex tile{t};
	auto *st = BaseStation::GetByTile(tile);
	TriggerStationRandomisation(st, tile, StationRandomTrigger::PathReservation);
	TriggerStationAnimation(st, tile, StationAnimationTrigger::PathReservation);
}

static void PfUnreserveStationTile(uint32_t tile)
{
	SetRailStationReservation(TileIndex{tile}, false);
}

static void PfUnreserveRailTrack(uint32_t tile, uint8_t track)
{
	UnreserveRailTrack(TileIndex{tile}, static_cast<Track>(track));
}

/** The query, tables and callbacks of a train pathfinder run. */
struct RailPf {
	std::array<uint64_t, RAILTYPE_END> compatible;
	std::array<uint8_t, RAILTYPE_END> flags_90deg;
	std::array<uint16_t, RAILTYPE_END> speeds;
	std::array<uint16_t, MAX_BRIDGES> bridge_speeds;
	RttdRailPfHost h;
	RttdRailPfQuery q{};

	/**
	 * Prepare a run for a train.
	 * @param v The train.
	 * @param override_railtype Search over all rail types compatible with the train's (safe tile search).
	 */
	explicit RailPf(const Train *v, bool override_railtype = false)
	{
		for (uint i = 0; i < RAILTYPE_END; i++) {
			const RailTypeInfo *rti = GetRailTypeInfo(static_cast<RailType>(i));
			this->compatible[i] = rti->compatible_railtypes.base();
			this->flags_90deg[i] = (rti->flags.Test(RailTypeFlag::Allow90Deg) ? 1 : 0) | (rti->flags.Test(RailTypeFlag::Disallow90Deg) ? 2 : 0);
			this->speeds[i] = rti->max_speed;
		}
		for (uint i = 0; i < MAX_BRIDGES; i++) this->bridge_speeds[i] = GetBridgeSpec(i)->speed;

		this->h = {const_cast<Train *>(v), PfIsSafeWaitingPosition, PfIsWaitingPositionFree, PfBridgeFlatRamp, PfReserveStationPlatform,
			PfTryReserveRailTrack, PfTurnSignalRed, PfSetSignalGreen, PfTriggerWaypoint, PfUnreserveStationTile, PfUnreserveRailTrack};

		const YAPFSettings &s = _settings_game.pf.yapf;
		RttdRailPfQuery &q = this->q;
		q.owner = v->owner.base();
		q.allow_90deg = !_settings_game.pf.forbid_90_deg;
		q.veh_railtypes = v->compatible_railtypes.base();
		RailTypes pf_railtypes = v->compatible_railtypes;
		if (override_railtype) pf_railtypes.Set(GetAllCompatibleRailTypes(v->railtypes));
		q.pf_railtypes = pf_railtypes.base();

		/* CYapfDestinationTileOrStationRailT::SetDestination */
		q.dest_kind = 0;
		switch (v->current_order.GetType()) {
			case OT_GOTO_WAYPOINT:
				q.complex_waypoint = !Waypoint::Get(v->current_order.GetDestination().ToStationID())->IsSingleTile();
				[[fallthrough]];
			case OT_GOTO_STATION:
				q.dest_kind = 1;
				q.dest_tile = CalcClosestStationTile(v->current_order.GetDestination().ToStationID(), v->GetMovingFront()->tile, v->current_order.IsType(OT_GOTO_STATION) ? StationType::Rail : StationType::RailWaypoint).base();
				q.dest_station = v->current_order.GetDestination().ToStationID().base();
				break;

			case OT_GOTO_DEPOT:
				if (v->current_order.GetDepotActionType().Test(OrderDepotActionFlag::NearestDepot)) q.dest_kind = 2;
				[[fallthrough]];
			default:
				q.dest_tile = (v->dest_tile == INVALID_TILE ? TileIndex{} : v->dest_tile).base();
				break;
		}

		q.max_veh_speed = std::min<int>(v->GetDisplayMaxSpeed(), v->current_order.GetMaxSpeed());
		q.length_tiles = CeilDiv(v->gcache.cached_total_length, TILE_SIZE);
		q.max_search_nodes = s.max_search_nodes;
		q.firstred_twoway_eol = s.rail_firstred_twoway_eol;
		q.firstred_penalty = s.rail_firstred_penalty;
		q.firstred_exit_penalty = s.rail_firstred_exit_penalty;
		q.lastred_penalty = s.rail_lastred_penalty;
		q.lastred_exit_penalty = s.rail_lastred_exit_penalty;
		q.station_penalty = s.rail_station_penalty;
		q.slope_penalty = s.rail_slope_penalty;
		q.curve45_penalty = s.rail_curve45_penalty;
		q.curve90_penalty = s.rail_curve90_penalty;
		q.depot_reverse_penalty = s.rail_depot_reverse_penalty;
		q.crossing_penalty = s.rail_crossing_penalty;
		q.look_ahead_max_signals = s.rail_look_ahead_max_signals;
		q.look_ahead_signal_p0 = s.rail_look_ahead_signal_p0;
		q.look_ahead_signal_p1 = s.rail_look_ahead_signal_p1;
		q.look_ahead_signal_p2 = s.rail_look_ahead_signal_p2;
		q.pbs_cross_penalty = s.rail_pbs_cross_penalty;
		q.pbs_station_penalty = s.rail_pbs_station_penalty;
		q.pbs_signal_back_penalty = s.rail_pbs_signal_back_penalty;
		q.doubleslip_penalty = s.rail_doubleslip_penalty;
		q.longer_platform_penalty = s.rail_longer_platform_penalty;
		q.longer_platform_per_tile_penalty = s.rail_longer_platform_per_tile_penalty;
		q.shorter_platform_penalty = s.rail_shorter_platform_penalty;
		q.shorter_platform_per_tile_penalty = s.rail_shorter_platform_per_tile_penalty;
		q.forbid_90_deg = _settings_game.pf.forbid_90_deg;
		q.rail_compatible = &this->compatible;
		q.rail_flags_90deg = &this->flags_90deg;
		q.rail_speeds = &this->speeds;
		q.bridge_speeds = this->bridge_speeds.data();
		q.bridge_speeds_count = MAX_BRIDGES;
	}
};

Track YapfTrainChooseTrack(const Train *v, TileIndex, DiagDirection, TrackBits tracks, bool &path_found, bool reserve_track, PBSTileInfo *target, TileIndex *dest)
{
	RailPf pf(v);
	PBSTileInfo origin = FollowTrainReservation(v);
	RttdPbsTileInfo res_target{};
	uint32_t res_dest = INVALID_TILE.base();
	Trackdir td_ret = static_cast<Trackdir>(rttd_rail_choose_track(&pf.h, &pf.q, origin.tile.base(), to_underlying(origin.trackdir), reserve_track, &path_found,
			target != nullptr ? &res_target : nullptr, dest != nullptr ? &res_dest : nullptr));
	if (target != nullptr) {
		target->tile = TileIndex{res_target.tile};
		target->trackdir = static_cast<Trackdir>(res_target.trackdir);
		target->okay = res_target.okay;
	}
	if (dest != nullptr) *dest = TileIndex{res_dest};
	return (td_ret != Trackdir::Invalid) ? TrackdirToTrack(td_ret) : FindFirstTrack(tracks);
}

bool YapfTrainCheckReverse(const Train *v)
{
	const Train *moving_front = v->GetMovingFront();
	const Train *moving_back = v->GetMovingBack();
	/* get trackdirs of both ends */
	Trackdir td = moving_front->GetVehicleTrackdir();
	Trackdir td_rev = ReverseTrackdir(moving_back->GetVehicleTrackdir());
	/* tiles where front and back are */
	TileIndex tile = moving_front->tile;
	TileIndex tile_rev = moving_back->tile;

	int reverse_penalty = 0;

	/* Consider whether the train might back up at reduced speed. */
	if (_settings_game.difficulty.train_flip_reverse_allowed == TrainFlipReversingAllowed::None && !v->Last()->CanLeadTrain()) {
		constexpr int DRIVING_BACKWARDS_PENALTY = 100 * YAPF_TILE_LENGTH;
		if (!v->vehicle_flags.Test(VehicleFlag::DrivingBackwards)) {
			/* We're currently driving forwards at full speed, and would rather not reverse if possible. */
			reverse_penalty += DRIVING_BACKWARDS_PENALTY;
		}
	}

	if (moving_front->track == Track::Wormhole) {
		/* front in tunnel / on bridge */
		DiagDirection dir_into_wormhole = GetTunnelBridgeDirection(tile);

		if (TrackdirToExitdir(td) == dir_into_wormhole) tile = GetOtherTunnelBridgeEnd(tile);
		/* Now 'tile' is the tunnel entry/bridge ramp the train will reach when driving forward */

		/* Current position of the train in the wormhole */
		TileIndex cur_tile = TileVirtXY(moving_front->x_pos, moving_front->y_pos);

		/* Add distance to drive in the wormhole as penalty for the forward path, i.e. bonus for the reverse path
		 * Note: Negative penalties are ok for the start tile. */
		reverse_penalty -= DistanceManhattan(cur_tile, tile) * YAPF_TILE_LENGTH;
	}

	if (moving_back->track == Track::Wormhole) {
		/* back in tunnel / on bridge */
		DiagDirection dir_into_wormhole = GetTunnelBridgeDirection(tile_rev);

		if (TrackdirToExitdir(td_rev) == dir_into_wormhole) tile_rev = GetOtherTunnelBridgeEnd(tile_rev);
		/* Now 'tile_rev' is the tunnel entry/bridge ramp the train will reach when reversing */

		/* Current position of the last wagon in the wormhole */
		TileIndex cur_tile = TileVirtXY(moving_back->x_pos, moving_back->y_pos);

		/* Add distance to drive in the wormhole as penalty for the revere path. */
		reverse_penalty += DistanceManhattan(cur_tile, tile_rev) * YAPF_TILE_LENGTH;
	}

	/* slightly hackish: If the pathfinders finds a path, the cost of the first node is tested to distinguish between forward- and reverse-path. */
	if (reverse_penalty == 0) reverse_penalty = 1;

	RailPf pf(v);
	return rttd_rail_check_reverse(&pf.h, &pf.q, tile.base(), to_underlying(td), tile_rev.base(), to_underlying(td_rev), reverse_penalty);
}

FindDepotData YapfTrainFindNearestDepot(const Train *v, int max_penalty)
{
	const Train *moving_back = v->GetMovingBack();

	PBSTileInfo origin = FollowTrainReservation(v);
	TileIndex last_tile = moving_back->tile;
	Trackdir td_rev = ReverseTrackdir(moving_back->GetVehicleTrackdir());

	RailPf pf(v);
	uint32_t depot;
	int32_t cost;
	bool reverse;
	if (!rttd_rail_find_nearest_depot(&pf.h, &pf.q, origin.tile.base(), to_underlying(origin.trackdir), last_tile.base(), to_underlying(td_rev), max_penalty, YAPF_INFINITE_PENALTY, &depot, &cost, &reverse)) return FindDepotData();
	return FindDepotData(TileIndex{depot}, cost, reverse);
}

bool YapfTrainFindNearestSafeTile(const Train *v, TileIndex tile, Trackdir td, bool override_railtype)
{
	RailPf pf(v, override_railtype);
	return rttd_rail_find_nearest_safe_tile(&pf.h, &pf.q, tile.base(), to_underlying(td));
}

void YapfNotifyTrackLayoutChange(TileIndex, Track)
{
	rttd_yapf_notify_track_layout_change();
}
