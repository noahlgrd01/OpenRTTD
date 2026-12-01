/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file rttd_pathfinder.h C ABI of the pathfinders ported to Rust (rust/openrttd/src/pathfinder). */

#ifndef RTTD_PATHFINDER_H
#define RTTD_PATHFINDER_H

/** A patch of water in a water region (water_regions::PatchDesc). */
struct RttdWaterRegionPatch {
	int32_t x; ///< X coordinate of the region.
	int32_t y; ///< Y coordinate of the region.
	uint8_t label; ///< Label of the patch in the region.
};

/** C++ side of the ship pathfinder (yapf_ship::ShipPfHost). */
struct RttdShipPfHost {
	bool (*is_ship_destination)(uint32_t tile, uint16_t station); ///< IsShipDestinationTile of a docking tile.
	uint32_t (*docking_ships)(uint32_t tile); ///< Number of visible ships on a docking tile.
	uint32_t (*random_range)(uint32_t limit); ///< RandomRange.
};

/** A ship, its destination and the settings (yapf_ship::ShipPfQuery). */
struct RttdShipPfQuery {
	uint32_t tile; ///< Tile of the ship.
	uint8_t vehicle_trackdir; ///< Ship::GetVehicleTrackdir().
	bool to_station; ///< Going to a station.
	uint16_t dest_station; ///< The station.
	uint32_t dest_tile; ///< Closest dock tile of the station, or the destination tile.
	const uint32_t *region_origins; ///< Tiles whose water patches start the high level search.
	uint32_t region_origins_count; ///< Number of region_origins.
	uint8_t ocean_speed_frac; ///< ShipVehicleInfo::ocean_speed_frac.
	uint8_t canal_speed_frac; ///< ShipVehicleInfo::canal_speed_frac.
	uint32_t canal_speed; ///< Speed on canals.
	uint32_t curve45_penalty; ///< Penalty of 45 degree curves.
	uint32_t curve90_penalty; ///< Penalty of 90 degree curves.
};

/** Result of the ship pathfinder (yapf_ship::ShipPfResult). */
struct RttdShipPfResult {
	uint8_t trackdir; ///< Trackdir to take, or invalid to reverse.
	bool path_found; ///< A path to the destination was found.
	uint8_t best_origin_dir; ///< Origin trackdir of the best path.
};

/** C++ side of the road vehicle pathfinder (yapf_road::RoadPfHost). */
struct RttdRoadPfHost {
	int32_t (*road_stop_cost)(uint32_t tile, uint8_t td); ///< Extra cost of a road stop tile.
	int32_t (*center_z)(uint32_t tile); ///< GetSlopePixelZ at the centre of a tile.
};

/** A road vehicle, its destination and the settings (yapf_road::RoadPfQuery). */
struct RttdRoadPfQuery {
	uint8_t rtt; ///< RoadTramType of the vehicle.
	uint8_t owner; ///< Owner of the vehicle.
	bool to_station; ///< Going to a road stop or waypoint.
	uint8_t station_type; ///< StationType of the destination stops.
	bool non_artic; ///< Not articulated.
	uint16_t dest_station; ///< The station.
	uint32_t dest_tile; ///< Closest stop tile, or destination tile.
	uint64_t compatible_roadtypes; ///< RoadVehicle::compatible_roadtypes.
	int32_t max_veh_speed; ///< Maximum speed of the vehicle with its order.
	uint32_t max_search_nodes; ///< YAPFSettings::max_search_nodes.
	uint32_t road_slope_penalty; ///< YAPFSettings::road_slope_penalty.
	uint32_t road_curve_penalty; ///< YAPFSettings::road_curve_penalty.
	uint32_t road_crossing_penalty; ///< YAPFSettings::road_crossing_penalty.
	const uint16_t *bridge_speeds; ///< Speed of each bridge type.
	uint32_t bridge_speeds_count; ///< Number of bridge types.
	const uint16_t *roadtype_speeds; ///< Speed of each of the 64 road types.
};

/** Element of a road vehicle path cache (yapf_road::PathElement). */
struct RttdRoadPathElement {
	uint8_t trackdir; ///< Trackdir.
	uint32_t tile; ///< Tile.
};

/** C++ side of the train pathfinder (yapf_rail::RailPfHost); ctx is the Train. */
struct RttdRailPfHost {
	void *ctx; ///< The train.
	bool (*is_safe_waiting_position)(void *ctx, uint32_t tile, uint8_t td, bool include_line_end, bool forbid_90deg); ///< IsSafeWaitingPosition.
	bool (*is_waiting_position_free)(void *ctx, uint32_t tile, uint8_t td, bool forbid_90deg); ///< IsWaitingPositionFree.
	bool (*bridge_flat_ramp)(uint32_t tile); ///< HasBridgeFlatRamp of a bridge head.
	bool (*reserve_station_platform)(uint32_t *tile, uint8_t dir, uint32_t origin); ///< Reserve a platform.
	bool (*try_reserve_rail_track)(uint32_t tile, uint8_t track); ///< TryReserveRailTrack.
	void (*turn_signal_red)(uint32_t tile, uint8_t td); ///< Turn a path signal red.
	void (*set_signal_green)(uint32_t tile, uint8_t td); ///< Turn a signal green again.
	void (*trigger_waypoint)(uint32_t tile); ///< Path reservation triggers of a waypoint.
	void (*unreserve_station_tile)(uint32_t tile); ///< SetRailStationReservation(tile, false).
	void (*unreserve_rail_track)(uint32_t tile, uint8_t track); ///< UnreserveRailTrack.
};

/** A train, its destination, the settings and the tables (yapf_rail::RailPfQuery). */
struct RttdRailPfQuery {
	uint8_t owner; ///< Owner of the train.
	bool allow_90deg; ///< !forbid_90_deg.
	uint64_t veh_railtypes; ///< Train::compatible_railtypes.
	uint64_t pf_railtypes; ///< Rail types of the search.
	uint8_t dest_kind; ///< 0 tile, 1 rail station or waypoint, 2 any depot.
	uint16_t dest_station; ///< Destination station.
	uint32_t dest_tile; ///< Destination tile.
	bool complex_waypoint; ///< Going to a waypoint of more than one tile.
	int32_t max_veh_speed; ///< Maximum speed with the order.
	int32_t length_tiles; ///< Length of the train in tiles.
	uint32_t max_search_nodes; ///< YAPF settings.
	bool firstred_twoway_eol;
	uint32_t firstred_penalty, firstred_exit_penalty, lastred_penalty, lastred_exit_penalty, station_penalty, slope_penalty, curve45_penalty, curve90_penalty,
		depot_reverse_penalty, crossing_penalty, look_ahead_max_signals;
	int32_t look_ahead_signal_p0, look_ahead_signal_p1, look_ahead_signal_p2;
	uint32_t pbs_cross_penalty, pbs_station_penalty, pbs_signal_back_penalty, doubleslip_penalty, longer_platform_penalty, longer_platform_per_tile_penalty,
		shorter_platform_penalty, shorter_platform_per_tile_penalty;
	bool forbid_90_deg; ///< _settings_game.pf.forbid_90_deg.
	const std::array<uint64_t, 64> *rail_compatible; ///< Compatible rail types by rail type.
	const std::array<uint8_t, 64> *rail_flags_90deg; ///< 90 degree flags by rail type.
	const std::array<uint16_t, 64> *rail_speeds; ///< Speed by rail type.
	const uint16_t *bridge_speeds; ///< Speed by bridge type.
	uint32_t bridge_speeds_count; ///< Number of bridge types.
};

/** PBSTileInfo (yapf_rail::PbsTileInfo). */
struct RttdPbsTileInfo {
	uint32_t tile; ///< Tile.
	uint8_t trackdir; ///< Trackdir.
	bool okay; ///< Safe waiting position.
};

/** C++ side of the river builder (yapf_river::RiverHost). */
struct RttdRiverHost {
	bool (*flows_down)(uint32_t begin, uint32_t end); ///< RiverFlowsDown.
	uint32_t (*random_cost)(); ///< Random part of the cost of a tile.
};

extern "C" {
	bool rttd_river_find_path(const RttdRiverHost *h, uint32_t start_tile, uint32_t end_tile, int32_t max_search_nodes, void (*visit)(void *ctx, uint32_t tile), void *ctx);
	uint8_t rttd_rail_choose_track(const RttdRailPfHost *h, const RttdRailPfQuery *q, uint32_t origin_tile, uint8_t origin_td, bool reserve_track, bool *path_found, RttdPbsTileInfo *target, uint32_t *dest);
	bool rttd_rail_check_reverse(const RttdRailPfHost *h, const RttdRailPfQuery *q, uint32_t t1, uint8_t td1, uint32_t t2, uint8_t td2, int32_t reverse_penalty);
	bool rttd_rail_find_nearest_depot(const RttdRailPfHost *h, const RttdRailPfQuery *q, uint32_t t1, uint8_t td1, uint32_t t2, uint8_t td2, int32_t max_penalty, int32_t reverse_penalty, uint32_t *depot, int32_t *cost, bool *reverse);
	bool rttd_rail_find_nearest_safe_tile(const RttdRailPfHost *h, const RttdRailPfQuery *q, uint32_t tile, uint8_t td);
	void rttd_yapf_notify_track_layout_change();
	uint8_t rttd_road_choose_track(const RttdRoadPfHost *h, const RttdRoadPfQuery *q, uint32_t tile, uint8_t enterdir, bool *path_found, void (*set_path)(void *ctx, const RttdRoadPathElement *elements, size_t len), void *ctx);
	bool rttd_road_find_nearest_depot(const RttdRoadPfHost *h, const RttdRoadPfQuery *q, uint32_t tile, uint8_t td, int32_t max_distance, uint32_t *depot, int32_t *cost);
	RttdShipPfResult rttd_ship_choose_track(const RttdShipPfHost *h, const RttdShipPfQuery *q, uint32_t tile, uint16_t forward_dirs, uint16_t reverse_dirs, void (*set_path)(void *ctx, const uint8_t *trackdirs, size_t len), void *ctx);
	void rttd_water_regions_allocate();
	void rttd_water_region_invalidate(uint32_t tile);
	RttdWaterRegionPatch rttd_water_region_patch_info(uint32_t tile);
	void rttd_water_region_visit_neighbours(RttdWaterRegionPatch patch, void (*visit)(void *ctx, RttdWaterRegionPatch patch), void *ctx);
	uint8_t rttd_water_region_debug_info(uint32_t tile, uint8_t *labels, uint16_t *edges);
}

#endif /* RTTD_PATHFINDER_H */
