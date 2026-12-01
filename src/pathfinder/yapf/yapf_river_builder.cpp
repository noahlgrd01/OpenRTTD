/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file yapf_river_builder.cpp Pathfinder for river building. */

#include "../../stdafx.h"

#include "../../water.h"
#include "../../genworld.h"
#include "../../tilearea_spiral.h"
#include "../../map_func.h"
#include "../../water_map.h"
#include "../../core/random_func.hpp"
#include "../../settings_type.h"
#include "../../rust/rttd_pathfinder.h"

#include "../../safeguards.h"

/* The search of the course is in Rust (rust/openrttd/src/pathfinder/yapf_river.rs). */

static bool RiverPfFlowsDown(uint32_t begin, uint32_t end)
{
	return RiverFlowsDown(TileIndex{begin}, TileIndex{end});
}

static uint32_t RiverPfRandomCost()
{
	return RandomRange(_settings_game.game_creation.river_route_random);
}

static const RttdRiverHost _river_host = {RiverPfFlowsDown, RiverPfRandomCost};

static void RiverPfVisit(void *ctx, uint32_t tile)
{
	static_cast<std::vector<TileIndex> *>(ctx)->push_back(TileIndex{tile});
}

/**
 * Build a river along the course found from the start to the end.
 * @param start_tile Start tile of the river.
 * @param end_tile End tile of the river.
 * @param spring_tile Tile in which the spring of the river is located.
 * @param main_river Whether it is a main river: main rivers get wider.
 */
static void BuildRiver(TileIndex start_tile, TileIndex end_tile, TileIndex spring_tile, bool main_river)
{
	std::vector<TileIndex> course;
	if (!rttd_river_find_path(&_river_host, start_tile.base(), end_tile.base(), _settings_game.pf.yapf.max_search_nodes, RiverPfVisit, &course)) return; // No path found

	/* First, build the river without worrying about its width. */
	for (TileIndex tile : course) {
		if (!IsWaterTile(tile)) {
			MakeRiverAndModifyDesertZoneAround(tile);
		}
	}

	/* If the river is a main river, go back along the path to widen it.
	 * Don't make wide rivers if we're using the original landscape generator.
	 */
	if (_settings_game.game_creation.land_generator != LG_ORIGINAL && main_river) {
		const uint long_river_length = _settings_game.game_creation.min_river_length * 4;

		for (TileIndex center_tile : course) {
			/* Check if we should widen river depending on how far we are away from the source. */
			uint current_river_length = DistanceManhattan(spring_tile, center_tile);
			uint diameter = std::min(3u, (current_river_length / (long_river_length / 3u)) + 1u);
			if (diameter <= 1) continue;

			for (auto tile : SpiralTileSequence(center_tile, diameter)) {
				RiverMakeWider(tile, center_tile);
			}
		}
	}
}

/**
 * Builds a river from the start tile to the end tile.
 * @param start_tile Start tile of the river.
 * @param end_tile End tile of the river.
 * @param spring_tile spring_tile Tile in which the spring of the river is located.
 * @param main_river Whether it is a main river. Main rivers can get wider than one tile.
 */
void YapfBuildRiver(TileIndex start_tile, TileIndex end_tile, TileIndex spring_tile, bool main_river)
{
	BuildRiver(start_tile, end_tile, spring_tile, main_river);
}
