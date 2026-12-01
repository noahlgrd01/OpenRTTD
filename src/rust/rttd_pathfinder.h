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

extern "C" {
	RttdShipPfResult rttd_ship_choose_track(const RttdShipPfHost *h, const RttdShipPfQuery *q, uint32_t tile, uint16_t forward_dirs, uint16_t reverse_dirs, void (*set_path)(void *ctx, const uint8_t *trackdirs, size_t len), void *ctx);
	void rttd_water_regions_allocate();
	void rttd_water_region_invalidate(uint32_t tile);
	RttdWaterRegionPatch rttd_water_region_patch_info(uint32_t tile);
	void rttd_water_region_visit_neighbours(RttdWaterRegionPatch patch, void (*visit)(void *ctx, RttdWaterRegionPatch patch), void *ctx);
	uint8_t rttd_water_region_debug_info(uint32_t tile, uint8_t *labels, uint16_t *edges);
}

#endif /* RTTD_PATHFINDER_H */
