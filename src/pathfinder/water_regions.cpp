/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file water_regions.cpp Handles dividing the water in the map into square regions to assist pathfinding. */

#include "../stdafx.h"
#include "../map_func.h"
#include "water_regions.h"
#include "../debug.h"
#include "../3rdparty/fmt/ranges.h"
#include "../rust/rttd_pathfinder.h"
#include "../safeguards.h"

/* The water regions are computed by Rust (rust/openrttd/src/pathfinder/water_regions.rs). */

static_assert(sizeof(WaterRegionPatchLabel) == sizeof(uint8_t)); // Important for the hash calculation.

static inline int GetWaterRegionX(TileIndex tile) { return TileX(tile) / WATER_REGION_EDGE_LENGTH; }
static inline int GetWaterRegionY(TileIndex tile) { return TileY(tile) / WATER_REGION_EDGE_LENGTH; }

static inline int GetWaterRegionMapSizeX() { return Map::SizeX() / WATER_REGION_EDGE_LENGTH; }

static inline WaterRegionIndex GetWaterRegionIndex(int region_x, int region_y) { return WaterRegionIndex(GetWaterRegionMapSizeX() * region_y + region_x); }

/**
 * Returns the index of the water region.
 * @param water_region The water region to return the index for.
 * @return The index of the region.
 */
static WaterRegionIndex GetWaterRegionIndex(const WaterRegionDesc &water_region)
{
	return GetWaterRegionIndex(water_region.x, water_region.y);
}

/**
 * Calculates a number that uniquely identifies the provided water region patch.
 * @param water_region_patch The Water region to calculate the hash for.
 * @return The calculated hash.
 */
int CalculateWaterRegionPatchHash(const WaterRegionPatchDesc &water_region_patch)
{
	return water_region_patch.label.base() | GetWaterRegionIndex(water_region_patch).base() << 8;
}

/**
 * Returns the center tile of a particular water region.
 * @param water_region The water region to find the center tile for.
 * @returns The center tile of the water region.
 */
TileIndex GetWaterRegionCenterTile(const WaterRegionDesc &water_region)
{
	return TileXY(water_region.x * WATER_REGION_EDGE_LENGTH + (WATER_REGION_EDGE_LENGTH / 2), water_region.y * WATER_REGION_EDGE_LENGTH + (WATER_REGION_EDGE_LENGTH / 2));
}

/**
 * Returns basic water region information for the provided tile.
 * @param tile The tile for which the information will be calculated.
 * @return The region information.
 */
WaterRegionDesc GetWaterRegionInfo(TileIndex tile)
{
	return WaterRegionDesc{ GetWaterRegionX(tile), GetWaterRegionY(tile) };
}

static WaterRegionPatchDesc FromRust(const RttdWaterRegionPatch &p)
{
	return WaterRegionPatchDesc{ p.x, p.y, WaterRegionPatchLabel{p.label} };
}

/**
 * Returns basic water region patch information for the provided tile.
 * @param tile The tile for which the information will be calculated.
 * @return Information about the patches of a region.
 */
WaterRegionPatchDesc GetWaterRegionPatchInfo(TileIndex tile)
{
	return FromRust(rttd_water_region_patch_info(tile.base()));
}

/**
 * Marks the water region that tile is part of as invalid.
 * @param tile Tile within the water region that we wish to invalidate.
 */
void InvalidateWaterRegion(TileIndex tile)
{
	rttd_water_region_invalidate(tile.base());
}

static void VisitPatch(void *ctx, RttdWaterRegionPatch patch)
{
	(*static_cast<VisitWaterRegionPatchCallback *>(ctx))(FromRust(patch));
}

/**
 * Calls the provided callback function on all accessible water region patches in
 * each cardinal direction, plus any others that are reachable via aqueducts.
 * @param water_region_patch Water patch within the water region to start searching from
 * @param callback The function that will be called for each accessible water patch that is found
 */
void VisitWaterRegionPatchNeighbours(const WaterRegionPatchDesc &water_region_patch, VisitWaterRegionPatchCallback &callback)
{
	RttdWaterRegionPatch p{water_region_patch.x, water_region_patch.y, water_region_patch.label.base()};
	rttd_water_region_visit_neighbours(p, VisitPatch, &callback);
}

/**
 * Allocates the appropriate amount of water regions for the current map size
 */
void AllocateWaterRegions()
{
	rttd_water_regions_allocate();
	Debug(Facility::Map, Severity::Warning, "Allocating {} x {} water regions", GetWaterRegionMapSizeX(), Map::SizeY() / WATER_REGION_EDGE_LENGTH);
}

void PrintWaterRegionDebugInfo(TileIndex tile)
{
	std::array<uint8_t, WATER_REGION_NUMBER_OF_TILES> labels;
	std::array<uint16_t, 4> edges;
	const int patches = rttd_water_region_debug_info(tile.base(), labels.data(), edges.data());

	Debug(Facility::Map, Severity::Trace3, "Water region {},{} labels and edge traversability = ...", GetWaterRegionX(tile), GetWaterRegionY(tile));

	const size_t max_element_width = fmt::format("{}", patches).size();

	std::string traversability = fmt::format("{:0{}b}", edges[to_underlying(DiagDirection::NW)], WATER_REGION_EDGE_LENGTH);
	Debug(Facility::Map, Severity::Trace3, "    {:{}}", fmt::join(traversability, " "), max_element_width);
	Debug(Facility::Map, Severity::Trace3, "  +{:->{}}+", "", WATER_REGION_EDGE_LENGTH * (max_element_width + 1) + 1);

	for (int y = 0; y < WATER_REGION_EDGE_LENGTH; ++y) {
		std::string line{};
		for (int x = 0; x < WATER_REGION_EDGE_LENGTH; ++x) {
			const auto label = labels[x + WATER_REGION_EDGE_LENGTH * y];
			if (label == INVALID_WATER_REGION_PATCH.base()) {
				line = fmt::format("{:{}} {}", ".", max_element_width, line);
			} else {
				line = fmt::format("{:{}} {}", label, max_element_width, line);
			}
		}
		Debug(Facility::Map, Severity::Trace3, "{} | {}| {}", GB(edges[to_underlying(DiagDirection::SW)], y, 1), line, GB(edges[to_underlying(DiagDirection::NE)], y, 1));
	}

	Debug(Facility::Map, Severity::Trace3, "  +{:->{}}+", "", WATER_REGION_EDGE_LENGTH * (max_element_width + 1) + 1);
	traversability = fmt::format("{:0{}b}", edges[to_underlying(DiagDirection::SE)], WATER_REGION_EDGE_LENGTH);
	Debug(Facility::Map, Severity::Trace3, "    {:{}}", fmt::join(traversability, " "), max_element_width);
}
