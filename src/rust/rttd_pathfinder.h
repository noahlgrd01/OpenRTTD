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

extern "C" {
	void rttd_water_regions_allocate();
	void rttd_water_region_invalidate(uint32_t tile);
	RttdWaterRegionPatch rttd_water_region_patch_info(uint32_t tile);
	void rttd_water_region_visit_neighbours(RttdWaterRegionPatch patch, void (*visit)(void *ctx, RttdWaterRegionPatch patch), void *ctx);
	uint8_t rttd_water_region_debug_info(uint32_t tile, uint8_t *labels, uint16_t *edges);
}

#endif /* RTTD_PATHFINDER_H */
