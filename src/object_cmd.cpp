/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file object_cmd.cpp Handling of object tiles. */

#include "stdafx.h"
#include "rust/rttd_ffi.h"
#include "bridge.h"
#include "landscape.h"
#include "command_func.h"
#include "company_func.h"
#include "tilearea_spiral.h"
#include "tilearea_type.h"
#include "viewport_func.h"
#include "company_base.h"
#include "town.h"
#include "bridge_map.h"
#include "genworld.h"
#include "autoslope.h"
#include "clear_func.h"
#include "water.h"
#include "window_func.h"
#include "company_gui.h"
#include "cheat_type.h"
#include "object.h"
#include "cargopacket.h"
#include "core/random_func.hpp"
#include "core/pool_func.hpp"
#include "object_map.h"
#include "object_base.h"
#include "newgrf_config.h"
#include "newgrf_object.h"
#include "timer/timer_game_calendar.h"
#include "newgrf_debug.h"
#include "vehicle_func.h"
#include "station_func.h"
#include "object_cmd.h"
#include "landscape_cmd.h"
#include "pathfinder/water_regions.h"

#include "table/strings.h"
#include "table/object_land.h"

#include "safeguards.h"

ObjectPool _object_pool("Object");
/* static */ std::array<uint16_t, NUM_OBJECTS> Object::counts;

/**
 * Get the object associated with a tile.
 * @param tile The tile to fetch the object for.
 * @return The object.
 */
/* static */ Object *Object::GetByTile(TileIndex tile)
{
	return Object::Get(GetObjectIndex(tile));
}

/**
 * Gets the ObjectType of the given object tile
 * @param t the tile to get the type from.
 * @pre IsTileType(t, TileType::Object)
 * @return the type.
 */
ObjectType GetObjectType(Tile t)
{
	assert(IsTileType(t, TileType::Object));
	return Object::GetByTile(t)->type;
}

/** Initialize/reset the objects. */
void InitializeObjects()
{
	Object::ResetTypeCounts();
}

/**
 * Actually build the object.
 * @param type  The type of object to build.
 * @param tile  The tile to build the northern tile of the object on.
 * @param owner The owner of the object.
 * @param town  Town the tile is related with.
 * @param view  The view for the object.
 * @pre All preconditions for building the object at that location
 *      are met, e.g. slope and clearness of tiles are checked.
 */
void BuildObject(ObjectType type, TileIndex tile, CompanyID owner, Town *town, uint8_t view)
{
	const ObjectSpec *spec = ObjectSpec::Get(type);

	TileArea ta(tile, GB(spec->size, HasBit(view, 0) ? 4 : 0, 4), GB(spec->size, HasBit(view, 0) ? 0 : 4, 4));
	Object *o = Object::Create(type, town == nullptr ? CalcClosestTownFromTile(tile) : town, ta, TimerGameCalendar::date, view);

	/* If nothing owns the object, the colour will be random. Otherwise
	 * get the colour from the company's livery settings. */
	if (owner == OWNER_NONE) {
		o->recolour_offset = Random();
	} else {
		o->recolour_offset = Company::Get(owner)->GetCompanyRecolourOffset(LiveryScheme::Default);
	}

	/* If the object wants only one colour, then give it that colour. */
	if (!spec->flags.Test(ObjectFlag::Uses2CC)) o->recolour_offset &= 0xF;

	if (spec->callback_mask.Test(ObjectCallbackMask::Colour)) {
		uint16_t res = GetObjectCallback(CBID_OBJECT_COLOUR, o->recolour_offset, 0, spec, o, tile);
		if (res != CALLBACK_FAILED) {
			if (res >= 0x100) ErrorUnknownCallbackResult(spec->grf_prop.grfid, CBID_OBJECT_COLOUR, res);
			o->recolour_offset = GB(res, 0, 8);
		}
	}

	assert(o->town != nullptr);

	for (TileIndex t : ta) {
		if (IsWaterTile(t)) ClearNeighbourNonFloodingStates(t);
		if (HasTileWaterGround(t)) InvalidateWaterRegion(t);
		WaterClass wc = (IsWaterTile(t) ? GetWaterClass(t) : WaterClass::Invalid);
		/* Update company infrastructure counts for objects build on canals owned by nobody. */
		if (wc == WaterClass::Canal && owner != OWNER_NONE && (IsTileOwner(t, OWNER_NONE) || IsTileOwner(t, OWNER_WATER))) {
			Company::Get(owner)->infrastructure.water++;
			DirtyCompanyInfrastructureWindows(owner);
		}
		bool remove = IsDockingTile(t);
		MakeObject(t, owner, o->index, wc, Random());
		if (remove) RemoveDockingTile(t);
		MarkTileDirtyByTile(t);
	}

	Object::IncTypeCount(type);
	if (spec->flags.Test(ObjectFlag::Animation)) TriggerObjectAnimation(o, ObjectAnimationTrigger::Built, spec);
}

/**
 * Increase the HQ size.
 * @param tile The (northern) tile of the company HQ.
 */
static void IncreaseCompanyHQSize(TileIndex tile)
{
	TileArea ta = Object::GetByTile(tile)->location;
	for (TileIndex t : ta) {
		/* We encode the company HQ size in the animation state. */
		SetAnimationFrame(t, GetAnimationFrame(t) + 1);
		MarkTileDirtyByTile(t);
	}
}

/**
 * Get the size of the HQ.
 * @param tile The (northern) tile of the company HQ.
 * @return HQ size.
 */
static uint8_t GetCompanyHQSize(TileIndex tile)
{
	/* We encode the company HQ size in the animation state. */
	return GetAnimationFrame(tile);
}

/**
 * Update the CompanyHQ to the state associated with the given score
 * @param tile  The (northern) tile of the company HQ, or INVALID_TILE.
 * @param score The current (performance) score of the company.
 */
void UpdateCompanyHQ(TileIndex tile, uint score)
{
	if (tile == INVALID_TILE) return;

	uint8_t val = 0;
	if (score >= 170) val++;
	if (score >= 350) val++;
	if (score >= 520) val++;
	if (score >= 720) val++;

	while (GetCompanyHQSize(tile) < val) {
		IncreaseCompanyHQSize(tile);
	}
}

/**
 * Updates the colour of the object whenever a company changes.
 * @param c The company the company colour changed of.
 */
void UpdateObjectColours(const Company *c)
{
	for (Object *obj : Object::Iterate()) {
		Owner owner = GetTileOwner(obj->location.tile);
		/* Not the current owner, so colour doesn't change. */
		if (owner != c->index) continue;

		const ObjectSpec *spec = ObjectSpec::GetByTile(obj->location.tile);
		/* Using the object colour callback, so not using company colour. */
		if (spec->callback_mask.Test(ObjectCallbackMask::Colour)) continue;

		obj->recolour_offset = c->GetCompanyRecolourOffset(LiveryScheme::Default, spec->flags.Test(ObjectFlag::Uses2CC));
	}
}

extern CommandCost CheckBuildableTile(TileIndex tile, DiagDirections invalid_dirs, int &allowed_z, bool allow_steep, bool check_bridge);
static CommandCost ClearTile_Object(TileIndex tile, DoCommandFlags flags);

/** The context of an object command in Rust. */
struct ObjectCommandContext {
	DoCommandFlags flags; ///< The command flags.
	CommandCost error; ///< The first error of the checks.
	bool failed = false; ///< Whether a check failed.
	ObjectType type = 0; ///< The object to build.
	uint8_t view = 0; ///< Its view.
	TileIndex tile{}; ///< Its northern tile.
	const ObjectSpec *spec = nullptr; ///< Its spec.
	int hq_score = 0; ///< The company score for the size of the new headquarters.
};

/** The error messages of command::object. */
static const StringID _object_errors[] = {
	INVALID_STRING_ID, STR_ERROR_CAN_T_BUILD_ON_WATER, STR_ERROR_TOO_CLOSE_TO_EDGE_OF_MAP, STR_ERROR_MUST_BE_BUILT_ON_WATER,
	STR_ERROR_MUST_DEMOLISH_BRIDGE_FIRST, STR_ERROR_FLAT_LAND_REQUIRED, STR_ERROR_YOU_ALREADY_OWN_IT, STR_ERROR_ALREADY_BUILT,
	STR_ERROR_BUILD_OBJECT_LIMIT_REACHED, STR_ERROR_COMPANY_HEADQUARTERS_IN, STR_ERROR_OBJECT_IN_THE_WAY,
};

/**
 * Keep the first error of the checks, as CommandCost::AddCost does.
 * @param ctx The ObjectCommandContext.
 * @param ret The result of the check.
 * @return Whether the check succeeded.
 */
static bool ObjectCheck(void *ctx, CommandCost &&ret)
{
	if (ret.Succeeded()) return true;
	ObjectCommandContext *c = static_cast<ObjectCommandContext *>(ctx);
	if (!c->failed) {
		c->error = std::move(ret);
		c->failed = true;
	}
	return false;
}

/**
 * The CommandCost of an object command in Rust.
 * @param res The result of the command.
 * @param ctx Its context.
 * @return The cost or the error.
 */
static CommandCost ObjectCommandResult(const RttdCmdResult &res, ObjectCommandContext &ctx)
{
	switch (res.status) {
		case 0: return CommandCost(ExpensesType::Construction, res.cost);
		case 1: return std::move(ctx.error);
		case 2: return CommandCost(_object_errors[res.error]);
		default: return CMD_ERROR;
	}
}

/**
 * Build an object object
 * @param flags type of operation
 * @param tile tile where the object will be located
 * @param type the object type to build
 * @param view the view for the object
 * @return the cost of this operation or an error
 */
CommandCost CmdBuildObject(DoCommandFlags flags, TileIndex tile, ObjectType type, uint8_t view)
{
	if (type >= ObjectSpec::Count()) return CMD_ERROR;
	const ObjectSpec *spec = ObjectSpec::Get(type);
	if (_game_mode == GameMode::Normal && !spec->IsAvailable() && !_generating_world) return CMD_ERROR;
	if ((_game_mode == GameMode::Editor || _generating_world) && !spec->WasEverAvailable()) return CMD_ERROR;

	if (spec->flags.Test(ObjectFlag::OnlyInScenedit) && ((!_generating_world && _game_mode != GameMode::Editor) || _current_company != OWNER_NONE)) return CMD_ERROR;
	if (spec->flags.Test(ObjectFlag::OnlyInGame) && (_generating_world || _game_mode != GameMode::Normal || _current_company > MAX_COMPANIES)) return CMD_ERROR;
	if (view >= spec->views) return CMD_ERROR;

	if (!Object::CanAllocateItem()) return CommandCost(STR_ERROR_TOO_MANY_OBJECTS);
	if (Town::GetNumItems() == 0) return CommandCost(STR_ERROR_MUST_FOUND_TOWN_FIRST);

	int size_x = GB(spec->size, HasBit(view, 0) ? 4 : 0, 4);
	int size_y = GB(spec->size, HasBit(view, 0) ? 0 : 4, 4);
	TileArea ta(tile, size_x, size_y);
	std::vector<uint32_t> tiles;
	for (TileIndex t : ta) {
		if (!IsValidTile(t)) return CommandCost(STR_ERROR_TOO_CLOSE_TO_EDGE_OF_MAP); // Might be off the map
		tiles.push_back(t.base());
	}

	/* The land checks are in Rust: rust/openrttd/src/command/object.rs. */
	ObjectCommandContext ctx{flags, CommandCost()};
	ctx.type = type;
	ctx.view = view;
	ctx.tile = tile;
	ctx.spec = spec;
	uint8_t kind;
	switch (type) {
		case OBJECT_TRANSMITTER:
		case OBJECT_LIGHTHOUSE: kind = 0; break;
		case OBJECT_OWNED_LAND: kind = 1; break;
		case OBJECT_HQ: kind = 2; break;
		case OBJECT_STATUE: kind = 3; break;
		default: kind = 4; break;
	}
	const Company *company = Company::GetIfValid(_current_company);
	const Company *hq_company = type == OBJECT_HQ ? Company::Get(_current_company) : nullptr;
	RttdObjectBuild params{tile.base(), tiles.data(), static_cast<uint32_t>(tiles.size()), kind,
			spec->flags.Any({ObjectFlag::BuiltOnWater, ObjectFlag::NotOnLand}), !spec->flags.Test(ObjectFlag::NotOnLand),
			spec->flags.Test(ObjectFlag::AllowUnderBridge), spec->height, _current_company.base(), _settings_game.construction.freeform_edges,
			flags.Test(DoCommandFlag::Execute), hq_company != nullptr && hq_company->location_of_HQ != INVALID_TILE ? hq_company->location_of_HQ.base() : UINT32_MAX,
			company != nullptr, company != nullptr ? GB(company->build_object_limit, 16, 16) : 0, spec->GetBuildCost().base()};
	RttdObjectHost host{
		&ctx,
		[](uint32_t t) { return HasTileWaterGround(TileIndex{t}); },
		[](void *ctx, uint32_t t, uint8_t mode, int64_t *cost) {
			DoCommandFlags flags = static_cast<ObjectCommandContext *>(ctx)->flags;
			switch (mode) {
				case 1: flags.Reset({DoCommandFlag::NoWater, DoCommandFlag::Execute}); break;
				case 2: flags.Reset(DoCommandFlag::Execute); break;
				case 3: flags.Reset(DoCommandFlag::NoWater); break;
				default: break;
			}
			CommandCost ret = Command<Commands::LandscapeClear>::Do(flags, TileIndex{t});
			*cost = ret.GetCost().base();
			return ObjectCheck(ctx, std::move(ret));
		},
		[](void *ctx, uint8_t owner, uint32_t t) { return ObjectCheck(ctx, CheckOwnership(Owner{owner}, TileIndex{t})); },
		[](void *ctx, uint32_t t) { return ObjectCheck(ctx, EnsureNoVehicleOnGround(TileIndex{t})); },
		[](void *ctx, uint32_t t, int32_t *allowed_z, int64_t *cost) -> uint8_t {
			ObjectCommandContext *c = static_cast<ObjectCommandContext *>(ctx);
			const ObjectSpec *spec = c->spec;
			TileIndex tile{t};
			*cost = 0;
			uint16_t callback = CALLBACK_FAILED;
			std::array<int32_t, 16> regs100;
			if (spec->callback_mask.Test(ObjectCallbackMask::SlopeCheck)) {
				TileIndex diff = tile - c->tile;
				callback = GetObjectCallback(CBID_OBJECT_LAND_SLOPE_CHECK, GetTileSlope(tile), TileY(diff) << 4 | TileX(diff), spec, nullptr, tile, regs100, c->view);
			}

			if (callback == CALLBACK_FAILED) {
				int z = *allowed_z;
				CommandCost ret = CheckBuildableTile(tile, {}, z, false, false);
				*allowed_z = z;
				*cost = ret.GetCost().base();
				return ObjectCheck(ctx, std::move(ret)) ? 0 : 1;
			}
			/* The meaning of bit 10 is inverted for a grf version < 8. */
			if (spec->grf_prop.grffile->grf_version < 8) ToggleBit(callback, 10);
			CommandCost ret = GetErrorMessageFromLocationCallbackResult(callback, regs100, spec->grf_prop.grffile, STR_ERROR_LAND_SLOPED_IN_WRONG_DIRECTION);
			if (ret.Succeeded()) return 0;
			c->error = std::move(ret);
			return 2;
		},
		[](uint32_t t, uint8_t kind) {
			TileIndex tile{t};
			return IsTileType(tile, TileType::Object) && IsTileOwner(tile, _current_company) && IsObjectType(tile, kind == 2 ? OBJECT_HQ : OBJECT_OWNED_LAND);
		},
		[](void *ctx, int32_t levels) {
			static_cast<ObjectCommandContext *>(ctx)->error = CommandCostWithParam(STR_ERROR_BRIDGE_TOO_LOW_FOR_OBJECT, levels * TILE_HEIGHT_STEP);
		},
		[](void *ctx, int64_t *cost) {
			ObjectCommandContext *x = static_cast<ObjectCommandContext *>(ctx);
			Company *c = Company::Get(_current_company);
			bool ok = true;
			*cost = 0;
			if (c->location_of_HQ != INVALID_TILE) {
				/* We need to persuade a bit harder to remove the old HQ. */
				_current_company = OWNER_WATER;
				CommandCost ret = ClearTile_Object(c->location_of_HQ, x->flags);
				_current_company = c->index;
				*cost = ret.GetCost().base();
				ok = ObjectCheck(ctx, std::move(ret));
			}

			if (x->flags.Test(DoCommandFlag::Execute)) {
				x->hq_score = UpdateCompanyRatingAndValue(c, false);
				c->location_of_HQ = x->tile;
				SetWindowDirty(WindowClass::Company, c->index);
			}
			return ok;
		},
		[](void *ctx, uint32_t size) {
			ObjectCommandContext *x = static_cast<ObjectCommandContext *>(ctx);
			BuildObject(x->type, x->tile, _current_company == OWNER_DEITY ? OWNER_NONE : _current_company, nullptr, x->view);

			/* Make sure the HQ starts at the right size. */
			if (x->type == OBJECT_HQ) UpdateCompanyHQ(x->tile, x->hq_score);

			/* Subtract the tile from the build limit. */
			Company *c = Company::GetIfValid(_current_company);
			if (c != nullptr) c->build_object_limit -= size << 16;
		},
	};
	return ObjectCommandResult(rttd_cmd_build_object(&params, &host), ctx);
}

/**
 * Construct multiple objects in an area
 * @param flags of operation to conduct
 * @param tile end tile of area dragging
 * @param start_tile start tile of area dragging
 * @param type the object type to build
 * @param view the view for the object
 * @param diagonal Whether to use the Diagonal or Orthogonal tile iterator.
 * @return the cost of this operation or an error
 */
CommandCost CmdBuildObjectArea(DoCommandFlags flags, TileIndex tile, TileIndex start_tile, ObjectType type, uint8_t view, bool diagonal)
{
	if (start_tile >= Map::Size()) return CMD_ERROR;

	if (type >= ObjectSpec::Count()) return CMD_ERROR;
	const ObjectSpec *spec = ObjectSpec::Get(type);
	if (view >= spec->views) return CMD_ERROR;

	if (spec->size != OBJECT_SIZE_1X1) return CMD_ERROR;

	/* In Rust: rust/openrttd/src/command/object.rs. */
	const Company *c = Company::GetIfValid(_current_company);
	std::vector<uint32_t> tiles;
	for (TileIndex t : CreateOrthoDiagonalArea(tile, start_tile, diagonal)) tiles.push_back(t.base());
	ObjectCommandContext ctx{flags, CommandCost()};
	ctx.type = type;
	ctx.view = view;
	RttdObjectArea params{tiles.data(), static_cast<uint32_t>(tiles.size()), flags.Test(DoCommandFlag::Execute), c != nullptr,
			c == nullptr ? INT32_MAX : static_cast<int32_t>(GB(c->build_object_limit, 16, 16)), GetAvailableMoneyForCommand().base()};
	RttdObjectAreaHost host{
		&ctx,
		[](void *ctx, uint32_t t, int64_t *cost) {
			ObjectCommandContext *x = static_cast<ObjectCommandContext *>(ctx);
			CommandCost ret = Command<Commands::BuildObject>::Do(DoCommandFlags{x->flags}.Reset(DoCommandFlag::Execute), TileIndex{t}, x->type, x->view);
			*cost = ret.GetCost().base();
			if (ret.Succeeded()) return true;
			x->error = std::move(ret);
			return false;
		},
		[](void *ctx, uint32_t t) {
			ObjectCommandContext *x = static_cast<ObjectCommandContext *>(ctx);
			Command<Commands::BuildObject>::Do(x->flags, TileIndex{t}, x->type, x->view);
		},
	};
	return ObjectCommandResult(rttd_cmd_build_object_area(&params, &host), ctx);
}

/** @copydoc GetFoundationProc */
static Foundation GetFoundation_Object(TileIndex tile, Slope tileh)
{
	const ObjectSpec *spec = ObjectSpec::Get(GetObjectType(tile));
	return spec->IsEnabled() && spec->flags.Test(ObjectFlag::HasNoFoundation) ? Foundation::None : FlatteningFoundation(tileh);
}

/** @copydoc DrawTileProc */
static void DrawTile_Object(TileInfo *ti)
{
	ObjectType type = GetObjectType(ti->tile);
	const ObjectSpec *spec = ObjectSpec::Get(type);

	/* Fall back for when the object doesn't exist anymore. */
	if (!spec->IsEnabled()) type = OBJECT_TRANSMITTER;

	DrawFoundation(ti, GetFoundation_Object(ti->tile, ti->tileh));

	if (type < NEW_OBJECT_OFFSET) {
		const DrawTileSprites *dts = nullptr;
		Owner to = GetTileOwner(ti->tile);
		PaletteID palette = to == OWNER_NONE ? PAL_NONE : GetCompanyPalette(to);

		if (type == OBJECT_HQ) {
			TileIndex diff = ti->tile - Object::GetByTile(ti->tile)->location.tile;
			dts = &_object_hq[GetCompanyHQSize(ti->tile) << 2 | TileY(diff) << 1 | TileX(diff)];
		} else {
			dts = &_objects[type];
		}

		if (spec->flags.Test(ObjectFlag::HasNoFoundation)) {
			/* If an object has no foundation, but tries to draw a (flat) ground
			 * type... we have to be nice and convert that for them. */
			switch (dts->ground.sprite) {
				case SPR_FLAT_BARE_LAND:          DrawClearLandTile(ti, 0); break;
				case SPR_FLAT_1_THIRD_GRASS_TILE: DrawClearLandTile(ti, 1); break;
				case SPR_FLAT_2_THIRD_GRASS_TILE: DrawClearLandTile(ti, 2); break;
				case SPR_FLAT_GRASS_TILE:         DrawClearLandTile(ti, 3); break;
				default: DrawGroundSprite(dts->ground.sprite, palette);     break;
			}
		} else {
			DrawGroundSprite(dts->ground.sprite, palette);
		}

		if (!IsInvisibilitySet(TransparencyOption::Structures)) {
			for (const DrawTileSeqStruct &dtss : dts->GetSequence()) {
				AddSortableSpriteToDraw(dtss.image.sprite, palette, *ti, dtss, IsTransparencySet(TransparencyOption::Structures));
			}
		}
	} else {
		DrawNewObjectTile(ti, spec);
	}

	DrawBridgeMiddle(ti, {});
}

/** @copydoc GetSlopePixelZProc */
static int GetSlopePixelZ_Object(TileIndex tile, uint x, uint y, [[maybe_unused]] bool ground_vehicle)
{
	if (IsObjectType(tile, OBJECT_OWNED_LAND)) {
		auto [tileh, z] = GetTilePixelSlope(tile);

		return z + GetPartialPixelZ(x & 0xF, y & 0xF, tileh);
	} else {
		return GetTileMaxPixelZ(tile);
	}
}

/**
 * Perform the actual removal of the object from the map.
 * @param o The object to really clear.
 */
static void ReallyClearObjectTile(Object *o)
{
	Object::DecTypeCount(o->type);
	for (TileIndex tile_cur : o->location) {
		DeleteNewGRFInspectWindow(GrfSpecFeature::Objects, tile_cur.base());

		MakeWaterKeepingClass(tile_cur, GetTileOwner(tile_cur));
	}
	delete o;
}

std::vector<ClearedObjectArea> _cleared_object_areas;

/**
 * Find the entry in _cleared_object_areas which occupies a certain tile.
 * @param tile Tile of interest
 * @return Occupying entry, or nullptr if none
 */
ClearedObjectArea *FindClearedObject(TileIndex tile)
{
	TileArea ta = TileArea(tile, 1, 1);

	for (ClearedObjectArea &coa : _cleared_object_areas) {
		if (coa.area.Intersects(ta)) return &coa;
	}

	return nullptr;
}

/** @copydoc ClearTileProc */
static CommandCost ClearTile_Object(TileIndex tile, DoCommandFlags flags)
{
	/* Get to the northern most tile. */
	Object *o = Object::GetByTile(tile);
	TileArea ta = o->location;

	ObjectType type = o->type;
	const ObjectSpec *spec = ObjectSpec::Get(type);

	/* The checks and the costs are in Rust: rust/openrttd/src/command/object.rs. */
	ObjectCommandContext ctx{flags, CommandCost()};
	RttdObjectClear params{tile.base(), static_cast<uint32_t>(ta.w * ta.h),
			static_cast<uint8_t>(type == OBJECT_HQ ? 2 : type == OBJECT_STATUE ? 3 : type == OBJECT_OWNED_LAND ? 1 : 4),
			spec->GetClearCost().base(), spec->flags.Test(ObjectFlag::ClearIncome), spec->flags.Test(ObjectFlag::Autoremove),
			spec->flags.Test(ObjectFlag::CannotRemove), spec->flags.Any({ObjectFlag::BuiltOnWater, ObjectFlag::NotOnLand}),
			_current_company.base(), flags.Test(DoCommandFlag::Execute), flags.Test(DoCommandFlag::Auto), flags.Test(DoCommandFlag::NoWater),
			IsTileOnWater(tile), _game_mode == GameMode::Editor, _cheats.magic_bulldozer.value};
	RttdObjectClearHost host{
		&ctx,
		[](void *ctx, uint32_t t) { return ObjectCheck(ctx, CheckTileOwnership(TileIndex{t})); },
		[](void *ctx, uint32_t t) -> int64_t {
			Company *c = Company::Get(GetTileOwner(TileIndex{t}));
			if (static_cast<ObjectCommandContext *>(ctx)->flags.Test(DoCommandFlag::Execute)) {
				c->location_of_HQ = INVALID_TILE; // reset HQ position
				SetWindowDirty(WindowClass::Company, c->index);
				CargoPacket::InvalidateAllFrom({c->index, SourceType::Headquarters});
			}

			/* cost of relocating company is 1% of company value */
			return (CalculateCompanyValue(c) / 100).base();
		},
		[](void *, uint32_t t) {
			Town *town = Object::GetByTile(TileIndex{t})->town;
			town->statues.Reset(GetTileOwner(TileIndex{t}));
			SetWindowDirty(WindowClass::TownAuthority, town->index);
		},
		[](void *ctx, uint32_t t) {
			Object *o = Object::GetByTile(TileIndex{t});
			_cleared_object_areas.emplace_back(TileIndex{t}, o->location);

			if (static_cast<ObjectCommandContext *>(ctx)->flags.Test(DoCommandFlag::Execute)) ReallyClearObjectTile(o);
		},
	};
	return ObjectCommandResult(rttd_clear_object(&params, &host), ctx);
}

/** @copydoc AddAcceptedCargoProc */
static void AddAcceptedCargo_Object(TileIndex tile, CargoArray &acceptance, CargoTypes &always_accepted)
{
	if (!IsObjectType(tile, OBJECT_HQ)) return;

	/* HQ accepts passenger and mail; but we have to divide the values
	 * between 4 tiles it occupies! */

	/* HQ level (depends on company performance) in the range 1..5. */
	uint level = GetCompanyHQSize(tile) + 1;

	/* Top town building generates 10, so to make HQ interesting, the top
	 * type makes 20. */
	CargoType pass = GetCargoTypeByLabel(CT_PASSENGERS);
	if (IsValidCargoType(pass)) {
		acceptance[pass] += std::max(1U, level);
		always_accepted.Set(pass);
	}

	/* Top town building generates 4, HQ can make up to 8. The
	 * proportion passengers:mail is different because such a huge
	 * commercial building generates unusually high amount of mail
	 * correspondence per physical visitor. */
	CargoType mail = GetCargoTypeByLabel(CT_MAIL);
	if (IsValidCargoType(mail)) {
		acceptance[mail] += std::max(1U, level / 2);
		always_accepted.Set(mail);
	}
}

/** @copydoc AddProducedCargoProc */
static void AddProducedCargo_Object(TileIndex tile, CargoArray &produced)
{
	if (!IsObjectType(tile, OBJECT_HQ)) return;

	CargoType pass = GetCargoTypeByLabel(CT_PASSENGERS);
	if (IsValidCargoType(pass)) produced[pass]++;
	CargoType mail = GetCargoTypeByLabel(CT_MAIL);
	if (IsValidCargoType(mail)) produced[mail]++;
}


/** @copydoc GetTileDescProc */
static void GetTileDesc_Object(TileIndex tile, TileDesc &td)
{
	const ObjectSpec *spec = ObjectSpec::GetByTile(tile);
	td.str = spec->name;
	td.owner[0] = GetTileOwner(tile);
	td.build_date = Object::GetByTile(tile)->build_date;

	if (spec->grf_prop.HasGrfFile()) {
		td.grf = GetGRFConfig(spec->grf_prop.grfid)->GetName();
	}
}

/** @copydoc TileLoopProc */
static void TileLoop_Object(TileIndex tile)
{
	const ObjectSpec *spec = ObjectSpec::GetByTile(tile);
	if (spec->flags.Test(ObjectFlag::Animation)) {
		Object *o = Object::GetByTile(tile);
		TriggerObjectTileAnimation(o, tile, ObjectAnimationTrigger::TileLoop, spec);
		if (o->location.tile == tile) TriggerObjectAnimation(o, ObjectAnimationTrigger::TileLoopNorth, spec);
	}

	if (IsTileOnWater(tile)) TileLoop_Water(tile);

	if (!IsObjectType(tile, OBJECT_HQ)) return;

	/* HQ accepts passenger and mail; but we have to divide the values
	 * between 4 tiles it occupies! */

	/* HQ level (depends on company performance) in the range 1..5. */
	uint level = GetCompanyHQSize(tile) + 1;
	assert(level < 6);

	StationFinder stations(TileArea(tile, 2, 2));

	/* The amounts are computed in Rust: rust/openrttd/src/town/cargo.rs. MoveGoodsToStation is called even
	 * when the amount is scaled down to 0, as before. */
	struct Target {
		StationFinder &stations;
		Owner owner;
	} target{stations, GetTileOwner(tile)};
	RttdTownCargoSink sink{&target, [](void *ctx, uint8_t cargo, uint32_t amount) {
		Target &target = *static_cast<Target *>(ctx);
		MoveGoodsToStation(static_cast<CargoType>(cargo), amount, {target.owner, SourceType::Headquarters}, target.stations.GetStations());
	}, EconomyIsInRecession(), _settings_game.economy.town_cargo_scale, _game_mode == GameMode::Menu};
	rttd_headquarters_cargo(&sink, level, GetCargoTypeByLabel(CT_PASSENGERS), GetCargoTypeByLabel(CT_MAIL), &_random);
}


/** @copydoc ClickTileProc */
static bool ClickTile_Object(TileIndex tile)
{
	if (!IsObjectType(tile, OBJECT_HQ)) return false;

	ShowCompany(GetTileOwner(tile));
	return true;
}

/**
 * Try to build a lighthouse near a coast tile.
 * @param coast_tile The tile to try building near.
 * @return \c true iff a lighthouse was built.
 */
static bool TryBuildLighthouseNearTile(TileIndex coast_tile)
{
	if (!Object::CanAllocateItem()) return false;
	if (!IsValidTile(coast_tile)) return false;

	/* We always start on a coast tile. */
	if (!IsTileType(coast_tile, TileType::Water) || GetWaterTileType(coast_tile) != WaterTileType::Coast) return false;

	/* Don't build near another lighthouse. */
	constexpr uint LIGHTHOUSE_MIN_DISTANCE_DIAMETER = 16 * 2 + 1; // 16 tile radius, plus middle tile.
	for (auto t : SpiralTileSequence(coast_tile, LIGHTHOUSE_MIN_DISTANCE_DIAMETER)) {
		if (IsObjectTypeTile(t, OBJECT_LIGHTHOUSE)) return false;
	}

	/* Find a suitable tile nearby to build. */
	for (TileIndex build_tile : SpiralTileSequence(coast_tile, 3)) {
		if (!IsTileType(build_tile, TileType::Clear) || !IsTileFlat(build_tile) || IsBridgeAbove(build_tile)) continue;
		BuildObject(OBJECT_LIGHTHOUSE, build_tile);

		/* Generate rocks from each coast tile surrounding the chosen coast tile. This is done because we don't have
		 * control of the direction of GenerateRocks, so this gives more chance for rocks to be generated in water. */
		uint32_t r = Random();
		for (TileIndex rock_tile : SpiralTileSequence(coast_tile, 3)) {
			if (!IsCoastTile(rock_tile)) continue;
			GenerateRocks(rock_tile, GB(r, 0, 4) + 5);
			r >>= 4;
		}

		return true;
	}

	return false;
}

/**
 * Try to build a lighthouse near a town.
 * @param town The town to build the lighthouse near.
 */
static void TryBuildTownLighthouse(Town *town)
{
	TileIndex start_tile = town->xy;

	/* As a sanity check to speed up generation, a town in the mountains is unlikely to have a lighthouse. */
	if (GetTileZ(start_tile) > 4) return;

	/* Create a perimeter a random distance around the town to search. */
	int radius = town->cache.squared_town_zone_radius[to_underlying(HouseZone::TownEdge)];
	radius = std::sqrt(radius);
	radius += RandomRange(radius);

	/* Find the northern tile of the perimeter for the SpiralTileSequence. */
	start_tile = TileAddWrap(town->xy, -radius, -radius);
	if (!IsValidTile(start_tile)) return;

	/* Search the perimeter for a suitable tile. */
	for (TileIndex coast_tile : SpiralTileSequence(start_tile, 1, radius * 2, radius * 2)) {
		if (TryBuildLighthouseNearTile(coast_tile)) return;
	}
}

/**
 * Try to build lighthouses near every town.
 */
static void BuildTownLighthouses()
{
	for (Town *town : Town::Iterate()) {
		TryBuildTownLighthouse(town);
	}
}

/**
 * Try to build a lighthouse along the coast.
 * @return \c true iff a lighthouse was built.
 */
static bool TryBuildCoastLighthouse()
{
	uint maxx = Map::MaxX();
	uint maxy = Map::MaxY();
	uint r = Random();

	/* Pick a random perimeter tile to start from. */
	int perimeter = (GB(r, 16, 16) % (2 * (maxx + maxy))) - maxy;
	DiagDirection dir;
	for (dir = DiagDirection::NE; perimeter > 0; dir++) {
		perimeter -= (DiagDirToAxis(dir) == Axis::X) ? maxx : maxy;
	}

	TileIndex tile;
	switch (dir) {
		default:
		case DiagDirection::NE: tile = TileXY(maxx - 1, r % maxy); break;
		case DiagDirection::SE: tile = TileXY(r % maxx, 1); break;
		case DiagDirection::SW: tile = TileXY(1, r % maxy); break;
		case DiagDirection::NW: tile = TileXY(r % maxx, maxy - 1); break;
	}

	/* Now walk inwards until we find a valid tile, or hit the other edge of the map. */
	while (IsValidTile(tile)) {
		if (TryBuildLighthouseNearTile(tile)) return true;
		tile += TileOffsByDiagDir(dir);
	}

	return false;
}

/**
 * Try to build lighthouses along coasts.
 * @param amount The number of lighthouses to try to generate.
 */
static void BuildCoastLighthouses(uint16_t amount)
{
	for (uint j = amount; j != 0; j--) {
		TryBuildCoastLighthouse();
	}
}

/**
 * Try to build a transmitter.
 * @return True iff a transmitter was built.
 */
static bool TryBuildTransmitter()
{
	TileIndex tile = RandomTile();
	int h;
	if (IsTileType(tile, TileType::Clear) && IsTileFlat(tile, &h) && h >= 4 && !IsBridgeAbove(tile)) {
		for (auto t : SpiralTileSequence(tile, 9)) {
			if (IsObjectTypeTile(t, OBJECT_TRANSMITTER)) return false;
		}
		BuildObject(OBJECT_TRANSMITTER, tile);
		return true;
	}
	return false;
}

/**
 * Generate objects, including lighthouses, transmitters, and any NewGRF objects.
 */
void GenerateObjects()
{
	/* Set a guestimate on how much we progress */
	SetGeneratingWorldProgress(GenWorldProgress::Objects, static_cast<uint>(ObjectSpec::Count()));

	/* Determine number of water tiles at map border needed for freeform_edges */
	uint num_water_tiles = 0;
	if (_settings_game.construction.freeform_edges) {
		for (uint x = 0; x < Map::MaxX(); x++) {
			if (IsTileType(TileXY(x, 1), TileType::Water)) num_water_tiles++;
			if (IsTileType(TileXY(x, Map::MaxY() - 1), TileType::Water)) num_water_tiles++;
		}
		for (uint y = 1; y < Map::MaxY() - 1; y++) {
			if (IsTileType(TileXY(1, y), TileType::Water)) num_water_tiles++;
			if (IsTileType(TileXY(Map::MaxX() - 1, y), TileType::Water)) num_water_tiles++;
		}
	}

	/* Iterate over all possible object types */
	for (const auto &spec : ObjectSpec::Specs()) {

		/* Continue, if the object was never available till now or shall not be placed */
		if (!spec.WasEverAvailable() || spec.generate_amount == 0) continue;

		uint16_t amount = spec.generate_amount;

		/* Scale by map size */
		if (spec.flags.Test(ObjectFlag::ScaleByWater) && _settings_game.construction.freeform_edges) {
			/* Maybe scale the object count by the amount of land at the borders.
			 * The -6 is because the top borders are TileType::Void (-2) and all corners
			 * are counted twice (-4). */
			amount = Map::ScaleBySize1D(amount * num_water_tiles) / (2 * Map::MaxY() + 2 * Map::MaxX() - 6);
		} else if (spec.flags.Test(ObjectFlag::ScaleByWater)) {
			amount = Map::ScaleBySize1D(amount);
		} else {
			amount = Map::ScaleBySize(amount);
		}

		/* Ready to place objects. */
		switch (spec.Index()) {
			case OBJECT_TRANSMITTER:
				for (uint j = Map::ScaleBySize(1000); j != 0 && amount != 0 && Object::CanAllocateItem(); j--) {
					if (TryBuildTransmitter()) amount--;
				}
				break;

			case OBJECT_LIGHTHOUSE:
				BuildTownLighthouses();
				BuildCoastLighthouses(amount);
				break;

			default:
				for (uint j = Map::ScaleBySize(1000); j != 0 && amount != 0 && Object::CanAllocateItem(); j--) {
					uint8_t view = RandomRange(spec.views);
					if (CmdBuildObject({ DoCommandFlag::Execute, DoCommandFlag::Auto, DoCommandFlag::NoTestTownRating, DoCommandFlag::NoModifyTownRating }, RandomTile(), spec.Index(), view).Succeeded()) amount--;
				}
				break;
		}
		IncreaseGeneratingWorldProgress(GenWorldProgress::Objects);
	}
}

/** @copydoc ChangeTileOwnerProc */
static void ChangeTileOwner_Object(TileIndex tile, Owner old_owner, Owner new_owner)
{
	if (!IsTileOwner(tile, old_owner)) return;

	bool do_clear = false;

	ObjectType type = GetObjectType(tile);
	if ((type == OBJECT_OWNED_LAND || type >= NEW_OBJECT_OFFSET) && new_owner != INVALID_OWNER) {
		SetTileOwner(tile, new_owner);
		if (GetWaterClass(tile) == WaterClass::Canal) {
			Company::Get(old_owner)->infrastructure.water--;
			Company::Get(new_owner)->infrastructure.water++;
		}
	} else if (type == OBJECT_STATUE) {
		Town *t = Object::GetByTile(tile)->town;
		t->statues.Reset(old_owner);
		if (new_owner != INVALID_OWNER && !t->statues.Test(new_owner)) {
			/* Transfer ownership to the new company */
			t->statues.Set(new_owner);
			SetTileOwner(tile, new_owner);
		} else {
			do_clear = true;
		}

		SetWindowDirty(WindowClass::TownAuthority, t->index);
	} else {
		do_clear = true;
	}

	if (do_clear) {
		ReallyClearObjectTile(Object::GetByTile(tile));
		/* When clearing objects, they may turn into canal, which may require transferring ownership. */
		ChangeTileOwner(tile, old_owner, new_owner);
	}
}

/** @copydoc TerraformTileProc */
static CommandCost TerraformTile_Object(TileIndex tile, DoCommandFlags flags, int z_new, Slope tileh_new)
{
	ObjectType type = GetObjectType(tile);

	if (type == OBJECT_OWNED_LAND) {
		/* Owned land remains unsold */
		CommandCost ret = CheckTileOwnership(tile);
		if (ret.Succeeded()) return CommandCost();
	} else if (AutoslopeEnabled() && type != OBJECT_TRANSMITTER && type != OBJECT_LIGHTHOUSE) {
		/* Behaviour:
		 *  - Both new and old slope must not be steep.
		 *  - TileMaxZ must not be changed.
		 *  - Allow autoslope by default.
		 *  - Disallow autoslope if callback succeeds and returns non-zero.
		 */
		Slope tileh_old = GetTileSlope(tile);
		/* TileMaxZ must not be changed. Slopes must not be steep. */
		if (!IsSteepSlope(tileh_old) && !IsSteepSlope(tileh_new) && (GetTileMaxZ(tile) == z_new + GetSlopeMaxZ(tileh_new))) {
			const ObjectSpec *spec = ObjectSpec::Get(type);

			/* Call callback 'disable autosloping for objects'. */
			if (spec->callback_mask.Test(ObjectCallbackMask::Autoslope)) {
				/* If the callback fails, allow autoslope. */
				uint16_t res = GetObjectCallback(CBID_OBJECT_AUTOSLOPE, 0, 0, spec, Object::GetByTile(tile), tile);
				if (res == CALLBACK_FAILED || !ConvertBooleanCallback(spec->grf_prop.grffile, CBID_OBJECT_AUTOSLOPE, res)) return CommandCost(ExpensesType::Construction, _price[Price::BuildFoundation]);
			} else if (spec->IsEnabled()) {
				/* allow autoslope */
				return CommandCost(ExpensesType::Construction, _price[Price::BuildFoundation]);
			}
		}
	}

	return Command<Commands::LandscapeClear>::Do(flags, tile);
}

/** @copydoc CheckBuildAboveProc */
static CommandCost CheckBuildAbove_Object(TileIndex tile, DoCommandFlags flags, [[maybe_unused]] Axis axis, int height)
{
	const ObjectSpec *spec = ObjectSpec::GetByTile(tile);
	if (!spec->flags.Test(ObjectFlag::AllowUnderBridge)) return Command<Commands::LandscapeClear>::Do(flags, tile);

	int height_diff = GetTileMaxZ(tile) + spec->height - height;
	if (height_diff > 0) return CommandCostWithParam(STR_ERROR_BRIDGE_TOO_LOW_FOR_OBJECT, height_diff * TILE_HEIGHT_STEP);
	return CommandCost();
}

/** TileTypeProcs definitions for TileType::Object tiles. */
extern const TileTypeProcs _tile_type_object_procs = {
	.draw_tile_proc = DrawTile_Object,
	.get_slope_pixel_z_proc = GetSlopePixelZ_Object,
	.clear_tile_proc = ClearTile_Object,
	.add_accepted_cargo_proc = AddAcceptedCargo_Object,
	.get_tile_desc_proc = GetTileDesc_Object,
	.click_tile_proc = ClickTile_Object,
	.animate_tile_proc = [](TileIndex tile) { AnimateNewObjectTile(tile); },
	.tile_loop_proc = TileLoop_Object,
	.change_tile_owner_proc = ChangeTileOwner_Object,
	.add_produced_cargo_proc = AddProducedCargo_Object,
	.get_foundation_proc = GetFoundation_Object,
	.terraform_tile_proc = TerraformTile_Object,
	.check_build_above_proc = CheckBuildAbove_Object,
};
