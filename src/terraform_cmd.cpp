/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file terraform_cmd.cpp Commands related to terraforming. */

#include "stdafx.h"
#include "rust/rttd_ffi.h"
#include "command_func.h"
#include "tilearea_type.h"
#include "tunnel_map.h"
#include "bridge_map.h"
#include "viewport_func.h"
#include "genworld.h"
#include "object_base.h"
#include "company_base.h"
#include "company_func.h"
#include "core/backup_type.hpp"
#include "core/random_func.hpp"
#include "terraform_cmd.h"
#include "tile_cmd.h"
#include "landscape_cmd.h"

#include "table/strings.h"

#include "safeguards.h"

/** Set of tiles. */
/* The landscape model of the terraforming is in Rust: rust/openrttd/src/landscape/terraform.rs. */

/** The model of a terraforming, owned by Rust. */
struct TerraformerState {
	RttdTerraformer *model; ///< The Rust model.

	~TerraformerState() { rttd_terraform_free(this->model); }

	/** The tiles to check and redraw. */
	std::span<const TileIndex> DirtyTiles() const
	{
		size_t len;
		const uint32_t *tiles = rttd_terraform_dirty(this->model, &len);
		return {reinterpret_cast<const TileIndex *>(tiles), len};
	}

	/** The new heights, as (tile, height) pairs. */
	std::span<const RttdTerraformHeight> NewHeights() const
	{
		size_t len;
		const RttdTerraformHeight *heights = rttd_terraform_heights(this->model, &len);
		return {heights, len};
	}
};

static int TerraformGetHeightOfTile(const TerraformerState *ts, TileIndex tile)
{
	return rttd_terraform_height(ts->model, tile.base());
}

/**
 * Terraform land
 * @param flags for this command type
 * @param tile tile to terraform
 * @param slope corners to terraform (SLOPE_xxx)
 * @param dir_up direction; eg up (true) or down (false)
 * @return the cost of this operation or an error
 */
std::tuple<CommandCost, Money, TileIndex> CmdTerraformLand(DoCommandFlags flags, TileIndex tile, Slope slope, bool dir_up)
{
	CommandCost total_cost(ExpensesType::Construction);
	int direction = (dir_up ? 1 : -1);

	/* Compute the costs and the terraforming result in a model of the landscape */
	RttdTerraformResult res;
	TerraformerState ts{rttd_terraform_model(tile.base(), to_underlying(slope), dir_up, _settings_game.construction.map_height_limit,
			_settings_game.construction.freeform_edges, _price[Price::Terraform].base(), &res)};
	switch (res.error) {
		case 0: break;
		case 1: return { CommandCost(STR_ERROR_ALREADY_AT_SEA_LEVEL), 0, TileIndex{res.error_tile} };
		case 2: return { CommandCost(STR_ERROR_TOO_HIGH), 0, TileIndex{res.error_tile} };
		case 3: return { CMD_ERROR, 0, TileIndex{res.error_tile} };
		default: return { CommandCost(STR_ERROR_TOO_CLOSE_TO_EDGE_OF_MAP), 0, TileIndex{res.error_tile} };
	}
	total_cost.AddCost(res.cost);

	/* Check if the terraforming is valid wrt. tunnels, bridges and objects on the surface
	 * Pass == 0: Collect tileareas which are caused to be auto-cleared.
	 * Pass == 1: Collect the actual cost. */
	for (int pass = 0; pass < 2; pass++) {
		for (const TileIndex &t : ts.DirtyTiles()) {
			assert(t < Map::Size());
			/* TileType::Void tiles can be terraformed but as tunnels and bridges
			 * cannot go under / over these tiles they don't need checking. */
			if (IsTileType(t, TileType::Void)) continue;

			/* Find new heights of tile corners */
			int z_N = TerraformGetHeightOfTile(&ts, t + TileDiffXY(0, 0));
			int z_W = TerraformGetHeightOfTile(&ts, t + TileDiffXY(1, 0));
			int z_S = TerraformGetHeightOfTile(&ts, t + TileDiffXY(1, 1));
			int z_E = TerraformGetHeightOfTile(&ts, t + TileDiffXY(0, 1));

			/* Find min and max height of tile */
			int z_min = std::min({z_N, z_W, z_S, z_E});
			int z_max = std::max({z_N, z_W, z_S, z_E});

			/* Compute tile slope */
			Slope tileh = (z_max > z_min + 1 ? SLOPE_STEEP : SLOPE_FLAT);
			if (z_W > z_min) tileh |= SLOPE_W;
			if (z_S > z_min) tileh |= SLOPE_S;
			if (z_E > z_min) tileh |= SLOPE_E;
			if (z_N > z_min) tileh |= SLOPE_N;

			if (pass == 0) {
				/* Check if bridge would take damage */
				if (IsBridgeAbove(t)) {
					int bridge_height = GetBridgeHeight(GetSouthernBridgeEnd(t));

					/* Check if bridge would take damage. */
					if (direction == 1 && bridge_height <= z_max) {
						return { CommandCost(STR_ERROR_MUST_DEMOLISH_BRIDGE_FIRST), 0, t }; // highlight the tile under the bridge
					}

					/* Is the bridge above not too high afterwards? */
					if (direction == -1 && bridge_height > (z_min + _settings_game.construction.max_bridge_height)) {
						return { CommandCost(STR_ERROR_BRIDGE_TOO_HIGH_AFTER_LOWER_LAND), 0, t };
					}
				}
				/* Check if tunnel would take damage */
				if (direction == -1 && IsTunnelInWay(t, z_min)) {
					return { CommandCost(STR_ERROR_EXCAVATION_WOULD_DAMAGE), 0, t }; // highlight the tile above the tunnel
				}
			}

			/* Is the tile already cleared? */
			const ClearedObjectArea *coa = FindClearedObject(t);
			bool indirectly_cleared = coa != nullptr && coa->first_tile != t;

			/* Check tiletype-specific things, and add extra-cost */
			Backup<bool> old_generating_world(_generating_world);
			if (_game_mode == GameMode::Editor) old_generating_world.Change(true); // used to create green terraformed land
			DoCommandFlags tile_flags = flags | DoCommandFlag::Auto | DoCommandFlag::ForceClearTile;

			/* If the tile is being lowered, maybe make rocks to simulate excavation/blasting. Higher elevations are more likely to get rocks.
			 * Only do this if executing the command, as a test run of RandomRange will cause a desync. */
			if (flags.Test(DoCommandFlag::Execute)) {
				bool make_rocks = RandomRange(_settings_game.construction.map_height_limit) <= static_cast<uint32_t>(z_max);
				if (!dir_up && make_rocks) tile_flags = tile_flags | DoCommandFlag::ClearToRocks;
			}

			if (pass == 0) {
				tile_flags.Reset(DoCommandFlag::Execute);
				tile_flags.Set(DoCommandFlag::NoModifyTownRating);
			}
			CommandCost cost;
			if (indirectly_cleared) {
				cost = Command<Commands::LandscapeClear>::Do(tile_flags, t);
			} else {
				cost = _tile_type_procs[GetTileType(t)]->terraform_tile_proc(t, tile_flags, z_min, tileh);
			}
			old_generating_world.Restore();
			if (cost.Failed()) {
				return { cost, 0, t };
			}
			if (pass == 1) total_cost.AddCost(cost.GetCost());
		}
	}

	Company *c = Company::GetIfValid(_current_company);
	if (c != nullptr && GB(c->terraform_limit, 16, 16) < ts.NewHeights().size()) {
		return { CommandCost(STR_ERROR_TERRAFORM_LIMIT_REACHED), 0, INVALID_TILE };
	}

	if (flags.Test(DoCommandFlag::Execute)) {
		/* Mark affected areas dirty. */
		for (const TileIndex &t : ts.DirtyTiles()) {
			MarkTileDirtyByTile(t);
			auto heights = ts.NewHeights();
			auto new_height = std::ranges::lower_bound(heights, t.base(), {}, &RttdTerraformHeight::tile);
			if (new_height == heights.end() || new_height->tile != t.base()) continue;
			MarkTileDirtyByTile(t, 0, new_height->height);
		}

		/* change the height */
		for (const auto &it : ts.NewHeights()) {
			TileIndex t{it.tile};
			int height = it.height;

			SetTileHeight(t, (uint)height);
		}

		if (c != nullptr) c->terraform_limit -= (uint32_t)ts.NewHeights().size() << 16;
	}
	return { total_cost, 0, total_cost.Succeeded() ? tile : INVALID_TILE };
}


/**
 * Levels a selected (rectangle) area of land
 * @param flags for this command type
 * @param tile end tile of area-drag
 * @param start_tile start tile of area drag
 * @param diagonal Whether to use the Diagonal or Orthogonal tile iterator.
 * @param lm Mode of leveling \c LevelMode.
 * @return the cost of this operation or an error
 */
std::tuple<CommandCost, Money, TileIndex> CmdLevelLand(DoCommandFlags flags, TileIndex tile, TileIndex start_tile, bool diagonal, LevelMode lm)
{
	if (start_tile >= Map::Size()) return { CMD_ERROR, 0, INVALID_TILE };

	/* remember level height */
	uint oldh = TileHeight(start_tile);

	/* compute new height */
	uint h = oldh;
	switch (lm) {
		case LevelMode::Level: break;
		case LevelMode::Raise: h++; break;
		case LevelMode::Lower: h--; break;
		default: return { CMD_ERROR, 0, INVALID_TILE };
	}

	/* Check range of destination height */
	if (h > _settings_game.construction.map_height_limit) return { CommandCost(oldh == 0 ? STR_ERROR_ALREADY_AT_SEA_LEVEL : STR_ERROR_TOO_HIGH), 0, INVALID_TILE };

	Money money = GetAvailableMoneyForCommand();
	CommandCost cost(ExpensesType::Construction);
	CommandCost last_error(lm == LevelMode::Level ? STR_ERROR_ALREADY_LEVELLED : INVALID_STRING_ID);
	bool had_success = false;

	const Company *c = Company::GetIfValid(_current_company);
	int limit = (c == nullptr ? INT32_MAX : GB(c->terraform_limit, 16, 16));
	if (limit == 0) return { CommandCost(STR_ERROR_TERRAFORM_LIMIT_REACHED), 0, INVALID_TILE };

	TileIndex error_tile = INVALID_TILE;
	for (TileIndex t : CreateOrthoDiagonalArea(tile, start_tile, diagonal)) {
		uint curh = TileHeight(t);
		while (curh != h) {
			CommandCost ret;
			std::tie(ret, std::ignore, error_tile) = Command<Commands::TerraformLand>::Do(DoCommandFlags{flags}.Reset(DoCommandFlag::Execute), t, SLOPE_N, curh <= h);
			if (ret.Failed()) {
				last_error = std::move(ret);

				/* Did we reach the limit? */
				if (last_error.GetErrorMessage() == STR_ERROR_TERRAFORM_LIMIT_REACHED) limit = 0;
				break;
			}

			if (flags.Test(DoCommandFlag::Execute)) {
				money -= ret.GetCost();
				if (money < 0) {
					return { cost, ret.GetCost(), error_tile };
				}
				Command<Commands::TerraformLand>::Do(flags, t, SLOPE_N, curh <= h);
			} else {
				/* When we're at the terraform limit we better bail (unneeded) testing as well.
				 * This will probably cause the terraforming cost to be underestimated, but only
				 * when it's near the terraforming limit. Even then, the estimation is
				 * completely off due to it basically counting terraforming double, so it being
				 * cut off earlier might even give a better estimate in some cases. */
				if (--limit <= 0) {
					had_success = true;
					break;
				}
			}

			cost.AddCost(ret.GetCost());
			curh += (curh > h) ? -1 : 1;
			had_success = true;
		}

		if (limit <= 0) break;
	}

	CommandCost cc_ret = had_success ? cost : last_error;
	return { cc_ret, 0, cc_ret.Succeeded() ? tile : error_tile };
}
