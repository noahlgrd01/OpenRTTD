/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/**
 * @file disaster_vehicle.cpp All disaster/easter egg vehicles are handled here.
 *
 * The general flow of control for the disaster vehicles is as follows:
 * <ol>
 * <li>Initialize the disaster in a disaster specific way (eg start position,
 *     possible target, etc.) Disaster_XXX_Init() function
 * <li>Add a subtype to a disaster, which is an index into the function array
 *     that handles the vehicle's ticks.
 * <li>Run the disaster vehicles each tick until their target has been reached,
 *     this happens in the DisasterTick_XXX() functions.
 *     In here, a vehicle's state is kept by v->state variable.
 *     Each achieved sub-target will increase this value,
 *     and the last one will remove the disaster itself.
 * </ol>
 */


#include "stdafx.h"
#include "rust/rttd_ffi.h"

#include "aircraft.h"
#include "disaster_vehicle.h"
#include "industry.h"
#include "station_base.h"
#include "command_func.h"
#include "news_func.h"
#include "town.h"
#include "company_func.h"
#include "strings_func.h"
#include "viewport_func.h"
#include "vehicle_func.h"
#include "sound_func.h"
#include "effectvehicle_func.h"
#include "roadveh.h"
#include "train.h"
#include "ai/ai.hpp"
#include "game/game.hpp"
#include "company_base.h"
#include "core/random_func.hpp"
#include "core/backup_type.hpp"
#include "landscape_cmd.h"
#include "script/api/script_event_types.hpp"
#include "timer/timer.h"
#include "timer/timer_game_economy.h"

#include "table/strings.h"

#include "safeguards.h"

/** Delay counter for considering the next disaster. */
uint16_t _disaster_delay;

static void DisasterClearSquare(TileIndex tile)
{
	if (EnsureNoVehicleOnGround(tile).Failed()) return;

	switch (GetTileType(tile)) {
		case TileType::Railway:
			if (Company::IsHumanID(GetTileOwner(tile)) && !IsRailDepot(tile)) {
				AutoRestoreBackup cur_company(_current_company, OWNER_WATER);
				Command<Commands::LandscapeClear>::Do(DoCommandFlag::Execute, tile);

				/* update signals in buffer */
				UpdateSignalsInBuffer();
			}
			break;

		case TileType::House: {
			AutoRestoreBackup cur_company(_current_company, OWNER_NONE);
			Command<Commands::LandscapeClear>::Do(DoCommandFlag::Execute, tile);
			break;
		}

		case TileType::Trees:
		case TileType::Clear:
			DoClearSquare(tile);
			break;

		default:
			break;
	}
}

/** Sprites for blimp */
static constexpr DirectionIndexArray<SpriteID> _disaster_images_1{SPR_BLIMP, SPR_BLIMP, SPR_BLIMP, SPR_BLIMP, SPR_BLIMP, SPR_BLIMP, SPR_BLIMP, SPR_BLIMP};
/** Sprites for small UFO */
static constexpr DirectionIndexArray<SpriteID> _disaster_images_2{SPR_UFO_SMALL_SCOUT, SPR_UFO_SMALL_SCOUT, SPR_UFO_SMALL_SCOUT, SPR_UFO_SMALL_SCOUT, SPR_UFO_SMALL_SCOUT, SPR_UFO_SMALL_SCOUT, SPR_UFO_SMALL_SCOUT, SPR_UFO_SMALL_SCOUT};
/** Sprites for combat aircraft */
static constexpr DirectionIndexArray<SpriteID> _disaster_images_3{SPR_F_15, SPR_F_15, SPR_F_15, SPR_F_15, SPR_F_15, SPR_F_15, SPR_F_15, SPR_F_15};
/** Sprites for small submarine */
static constexpr DirectionIndexArray<SpriteID> _disaster_images_4{SPR_SUB_SMALL_NE, SPR_SUB_SMALL_NE, SPR_SUB_SMALL_SE, SPR_SUB_SMALL_SE, SPR_SUB_SMALL_SW, SPR_SUB_SMALL_SW, SPR_SUB_SMALL_NW, SPR_SUB_SMALL_NW};
/** Sprites for large submarine */
static constexpr DirectionIndexArray<SpriteID> _disaster_images_5{SPR_SUB_LARGE_NE, SPR_SUB_LARGE_NE, SPR_SUB_LARGE_SE, SPR_SUB_LARGE_SE, SPR_SUB_LARGE_SW, SPR_SUB_LARGE_SW, SPR_SUB_LARGE_NW, SPR_SUB_LARGE_NW};
/** Sprites for large UFO */
static constexpr DirectionIndexArray<SpriteID> _disaster_images_6{SPR_UFO_HARVESTER, SPR_UFO_HARVESTER, SPR_UFO_HARVESTER, SPR_UFO_HARVESTER, SPR_UFO_HARVESTER, SPR_UFO_HARVESTER, SPR_UFO_HARVESTER, SPR_UFO_HARVESTER};
/** Sprites for large UFO destroyer */
static constexpr DirectionIndexArray<SpriteID> _disaster_images_7{SPR_XCOM_SKYRANGER, SPR_XCOM_SKYRANGER, SPR_XCOM_SKYRANGER, SPR_XCOM_SKYRANGER, SPR_XCOM_SKYRANGER, SPR_XCOM_SKYRANGER, SPR_XCOM_SKYRANGER, SPR_XCOM_SKYRANGER};
/** Sprites for combat helicopter */
static constexpr DirectionIndexArray<SpriteID> _disaster_images_8{SPR_AH_64A, SPR_AH_64A, SPR_AH_64A, SPR_AH_64A, SPR_AH_64A, SPR_AH_64A, SPR_AH_64A, SPR_AH_64A};
/** Sprites for combat helicopter rotor */
static constexpr DirectionIndexArray<SpriteID> _disaster_images_9{SPR_ROTOR_MOVING_1, SPR_ROTOR_MOVING_1, SPR_ROTOR_MOVING_1, SPR_ROTOR_MOVING_1, SPR_ROTOR_MOVING_1, SPR_ROTOR_MOVING_1, SPR_ROTOR_MOVING_1, SPR_ROTOR_MOVING_1};

/** Sprites for each disaster vehicle. */
static constexpr DirectionIndexArray<SpriteID> _disaster_images[] = {
	_disaster_images_1, _disaster_images_1,                     ///< zeppeliner and zeppeliner shadow
	_disaster_images_2, _disaster_images_2,                     ///< small ufo and small ufo shadow
	_disaster_images_3, _disaster_images_3,                     ///< combat aircraft and shadow
	_disaster_images_8, _disaster_images_8, _disaster_images_9, ///< combat helicopter, shadow and rotor
	_disaster_images_6, _disaster_images_6,                     ///< big ufo and shadow
	_disaster_images_7, _disaster_images_7,                     ///< skyranger and shadow
	_disaster_images_4, _disaster_images_5,                     ///< small and big submarine sprites
};

void DisasterVehicle::UpdateImage()
{
	SpriteID img = this->image_override;
	if (img == 0) img = _disaster_images[this->subtype][this->direction];
	this->sprite_cache.sprite_seq.Set(img);
}

/**
 * Construct the disaster vehicle.
 * @param index The index within the vehicle pool.
 * @param x         The X coordinate.
 * @param y         The Y coordinate.
 * @param direction The direction the vehicle is facing.
 * @param subtype   The sub type of vehicle.
 * @param big_ufo_destroyer_target The target for the UFO destroyer.
 */
DisasterVehicle::DisasterVehicle(VehicleID index, int x, int y, Direction direction, DisasterSubType subtype, VehicleID big_ufo_destroyer_target) :
		SpecializedVehicleBase(index), big_ufo_destroyer_target(big_ufo_destroyer_target)
{
	this->vehstatus = VehState::Unclickable;

	this->x_pos = x;
	this->y_pos = y;
	switch (subtype) {
		case ST_ZEPPELINER:
		case ST_SMALL_UFO:
		case ST_AIRPLANE:
		case ST_HELICOPTER:
		case ST_BIG_UFO:
		case ST_BIG_UFO_DESTROYER:
			GetAircraftFlightLevelBounds(this, &this->z_pos, nullptr);
			break;

		case ST_HELICOPTER_ROTORS:
			GetAircraftFlightLevelBounds(this, &this->z_pos, nullptr);
			this->z_pos += ROTOR_Z_OFFSET;
			break;

		case ST_SMALL_SUBMARINE:
		case ST_BIG_SUBMARINE:
			this->z_pos = 0;
			break;

		case ST_ZEPPELINER_SHADOW:
		case ST_SMALL_UFO_SHADOW:
		case ST_AIRPLANE_SHADOW:
		case ST_HELICOPTER_SHADOW:
		case ST_BIG_UFO_SHADOW:
		case ST_BIG_UFO_DESTROYER_SHADOW:
			this->z_pos = 0;
			this->vehstatus.Set(VehState::Shadow);
			break;
	}

	this->direction = direction;
	this->tile = TileVirtXY(x, y);
	this->subtype = subtype;
	this->UpdateDeltaXY();
	this->owner = OWNER_NONE;
	this->image_override = 0;
	this->state = 0;

	this->UpdateImage();
	this->UpdatePositionAndViewport();
}

/**
 * Update the position of the vehicle.
 * @param x The new X-coordinate.
 * @param y The new Y-coordinate.
 * @param z The new Z-coordinate.
 */
void DisasterVehicle::UpdatePosition(int x, int y, int z)
{
	this->x_pos = x;
	this->y_pos = y;
	this->z_pos = z;
	this->tile = TileVirtXY(x, y);

	this->UpdateImage();
	this->UpdatePositionAndViewport();

	DisasterVehicle *u = this->Next();
	if (u != nullptr) {
		int safe_x = Clamp(x, 0, Map::MaxX() * TILE_SIZE);
		int safe_y = Clamp(y - 1, 0, Map::MaxY() * TILE_SIZE);

		u->x_pos = x;
		u->y_pos = y - 1 - (std::max(z - GetSlopePixelZ(safe_x, safe_y), 0) >> 3);
		safe_y = Clamp(u->y_pos, 0, Map::MaxY() * TILE_SIZE);
		u->z_pos = GetSlopePixelZ(safe_x, safe_y);
		u->direction = this->direction;

		u->UpdateImage();
		u->UpdatePositionAndViewport();

		if ((u = u->Next()) != nullptr) {
			u->x_pos = x;
			u->y_pos = y;
			u->z_pos = z + ROTOR_Z_OFFSET;
			u->UpdatePositionAndViewport();
		}
	}
}

/* The movement of the disaster vehicles is in Rust: rust/openrttd/src/vehicle/disaster.rs. */
static_assert(SPR_ROTOR_MOVING_1 == 3902 && SPR_ROTOR_MOVING_3 == 3904 && SPR_BLIMP_CRASHING == 3906 && SPR_BLIMP_CRASHED == 3907);
static_assert(SPR_UFO_SMALL_SCOUT == 3908 && SPR_UFO_SMALL_SCOUT_DARKER == 3909 && SPR_F_15_FIRING == 3919 && SPR_AH_64A_FIRING == 3923);
static_assert(ST_BIG_UFO_DESTROYER == 11 && EV_CRASH_SMOKE == 4 && EV_EXPLOSION_LARGE == 5 && EV_EXPLOSION_SMALL == 7);

static DisasterVehicle *DV(void *v) { return static_cast<DisasterVehicle *>(v); }

static void DestructIndustry(Industry *i)
{
	for (const auto tile : Map::Iterate()) {
		if (i->TileBelongsToIndustry(tile)) {
			ResetIndustryConstructionStage(tile);
			MarkTileDirtyByTile(tile);
		}
	}
}

/** The valid targets of the big UFO. */
static bool IsBigUfoTarget(const Train *t)
{
	return t->IsFrontEngine() // Only the engines
		&& Company::IsHumanID(t->owner) // Don't break AIs
		&& IsPlainRailTile(t->tile) // No tunnels
		&& !t->vehstatus.Test(VehState::Crashed); // Not crashed
}

static const RttdDisasterTickHost _disaster_tick_host{
	[](void *v, int32_t *x, int32_t *y) {
		GetNewVehiclePosResult gp = GetNewVehiclePos(DV(v));
		*x = gp.x;
		*y = gp.y;
	},
	[](void *v) { return GetAircraftFlightLevel(DV(v)); },
	[](void *v, int32_t x, int32_t y, int32_t z) { DV(v)->UpdatePosition(x, y, z); },
	[](void *v) { DV(v)->UpdatePositionAndViewport(); },
	[](void *v, int32_t x, int32_t y) -> uint8_t { return to_underlying(GetDirectionTowards(DV(v), x, y)); },
	[](void *v) { delete DV(v); },
	[](int32_t x, int32_t y) { return GetSlopePixelZ(x, y); },
	[](void *v, int32_t x, int32_t y, int32_t z, uint8_t kind) { CreateEffectVehicleRel(static_cast<Vehicle *>(v), x, y, z, static_cast<EffectVehicleType>(kind)); },
	[](int32_t x, int32_t y, int32_t z, uint8_t kind) { CreateEffectVehicleAbove(x, y, z, static_cast<EffectVehicleType>(kind)); },
	[](void *v) { if (_settings_client.sound.disaster) SndPlayVehicleFx(SND_12_EXPLOSION, static_cast<Vehicle *>(v)); },
	[](uint32_t t) { return IsAirportTile(TileIndex{t}); },
	[](uint32_t t) {
		TileIndex tile{t};
		AddTileNewsItem(GetEncodedString(STR_NEWS_DISASTER_ZEPPELIN, GetStationIndex(tile)), NewsType::Accident, tile);
		AI::NewEvent(GetTileOwner(tile), new ScriptEventDisasterZeppelinerCrashed(GetStationIndex(tile)));
	},
	[](uint32_t t, bool block) {
		TileIndex tile{t};
		Station *st = Station::GetByTile(tile);
		if (block) {
			st->airport.blocks.Set({AirportBlock::Zeppeliner, AirportBlock::RunwayIn});
		} else {
			st->airport.blocks.Reset({AirportBlock::Zeppeliner, AirportBlock::RunwayIn});
			AI::NewEvent(GetTileOwner(tile), new ScriptEventDisasterZeppelinerCleared(st->index));
		}
	},
	[]() {
		uint n = 0;
		for (const Company *c : Company::Iterate()) n += c->group_all[VehicleType::Road].num_vehicle;
		return static_cast<uint32_t>(n);
	},
	[](void *v, uint32_t n) {
		DisasterVehicle *ufo = DV(v);
		for (RoadVehicle *u : RoadVehicle::Iterate()) {
			/* Find (n+1)-th road vehicle. */
			if (u->IsFrontEngine() && (n-- == 0)) {
				/* Targetted vehicle is crashed or already a target: the UFO is destroyed. */
				if (u->crashed_ctr != 0 || u->disaster_vehicle != VehicleID::Invalid()) return false;
				/* Target it. */
				ufo->dest_tile = TileIndex{u->index.base()};
				ufo->age = CalendarTime::MIN_DATE;
				u->disaster_vehicle = ufo->index;
				break;
			}
		}
		return true;
	},
	[](uint32_t id, RttdUfoTarget *t) {
		const RoadVehicle *target = RoadVehicle::Get(id);
		assert(target != nullptr && target->type == VehicleType::Road && target->IsFrontEngine());
		*t = {target->x_pos, target->y_pos, target->z_pos, target->vehstatus.Test(VehState::Hidden), target->breakdown_ctr != 0};
	},
	[](uint32_t id) {
		RoadVehicle *target = RoadVehicle::Get(id);
		target->breakdown_ctr = 3;
		target->breakdown_delay = 140;
	},
	[](uint32_t id) {
		RoadVehicle *target = RoadVehicle::Get(id);
		if (target->vehstatus.Test(VehState::Hidden) || target->crashed_ctr != 0) return;
		uint victims = target->Crash();
		target->disaster_vehicle = VehicleID::Invalid();

		AddTileNewsItem(GetEncodedString(STR_NEWS_DISASTER_SMALL_UFO), NewsType::Accident, target->tile);

		AI::NewEvent(target->owner, new ScriptEventVehicleCrashed(target->index, target->tile, ScriptEventVehicleCrashed::CRASH_RV_UFO, victims, target->owner));
		Game::NewEvent(new ScriptEventVehicleCrashed(target->index, target->tile, ScriptEventVehicleCrashed::CRASH_RV_UFO, victims, target->owner));
	},
	[](uint32_t t, uint8_t kind, uint32_t *industry) -> uint8_t {
		TileIndex tile{t};
		if (!IsTileType(tile, TileType::Industry)) return 0;
		IndustryID ind = GetIndustryIndex(tile);
		*industry = ind.base();
		IndustryBehaviour behaviour = kind == 0 ? IndustryBehaviour::AirplaneAttacks : IndustryBehaviour::ChopperAttacks;
		return GetIndustrySpec(Industry::Get(ind)->type)->behaviour.Test(behaviour) ? 2 : 1;
	},
	[](uint32_t ind) { return Industry::Get(ind)->location.tile.base(); }, // Industry destructor calls ReleaseDisastersTargetingIndustry, so this is valid
	[](uint32_t ind, uint8_t kind) {
		Industry *i = Industry::Get(ind);
		DestructIndustry(i);
		AddIndustryNewsItem(GetEncodedString(kind == 0 ? STR_NEWS_DISASTER_AIRPLANE_OIL_REFINERY : STR_NEWS_DISASTER_HELICOPTER_FACTORY, i->town->index), NewsType::Accident, i->index);
		if (_settings_client.sound.disaster) SndPlayTileFx(SND_12_EXPLOSION, i->location.tile);
	},
	[](void *vp) {
		DisasterVehicle *v = DV(vp);
		for (Vehicle *target : Vehicle::Iterate()) {
			if (target->IsGroundVehicle()) {
				if (Delta(target->x_pos, v->x_pos) + Delta(target->y_pos, v->y_pos) <= 12 * (int)TILE_SIZE) {
					target->breakdown_ctr = 5;
					target->breakdown_delay = 0xF0;
				}
			}
		}

		Town *t = ClosestTownFromTile(v->dest_tile, UINT_MAX);
		AddTileNewsItem(GetEncodedString(STR_NEWS_DISASTER_BIG_UFO, t->index), NewsType::Accident, v->tile);

		if (!Vehicle::CanAllocateItem(2)) return false;
		DisasterVehicle *u = DisasterVehicle::Create(-6 * (int)TILE_SIZE, v->y_pos, Direction::SW, ST_BIG_UFO_DESTROYER, v->index);
		DisasterVehicle *w = DisasterVehicle::Create(-6 * (int)TILE_SIZE, v->y_pos, Direction::SW, ST_BIG_UFO_DESTROYER_SHADOW);
		u->SetNext(w);
		return true;
	},
	[]() {
		uint32_t n = 0;
		for (const Train *t : Train::Iterate()) {
			if (IsBigUfoTarget(t)) n++;
		}
		return n;
	},
	[](uint32_t n) -> uint32_t {
		for (const Train *t : Train::Iterate()) {
			/* Find (n+1)-th train. */
			if (IsBigUfoTarget(t) && (n-- == 0)) return t->tile.base();
		}
		NOT_REACHED();
	},
	[](uint32_t id) { return Vehicle::Get(id)->x_pos; },
	[](uint32_t id) {
		Vehicle *u = Vehicle::Get(id);
		CreateEffectVehicleRel(u, 0, 7, 8, EV_EXPLOSION_LARGE);
		if (_settings_client.sound.disaster) SndPlayVehicleFx(SND_12_EXPLOSION, u);
		delete u;
	},
	[](uint32_t tile) { DisasterClearSquare(TileIndex{tile}); },
	[](uint32_t t) { return TrackdirBitsToTrackBits(GetTileTrackStatus(TileIndex{t}, TransportType::Water, RoadTramType::Invalid).trackdirs) == TRACK_BIT_ALL; },
	false,
};

bool DisasterVehicle::Tick()
{
	RttdDisasterTickHost host = _disaster_tick_host;
	host.freeform_edges = _settings_game.construction.freeform_edges;
	static_assert(sizeof(this->state) == 2 && sizeof(this->age) == 4 && sizeof(this->image_override) == 4 && sizeof(this->direction) == 1);
	RttdDisasterView view{this, this->subtype, &this->x_pos, &this->y_pos, &this->z_pos, &this->tick_counter, &this->state,
			reinterpret_cast<int32_t *>(&this->age), &this->image_override, reinterpret_cast<uint8_t *>(&this->direction),
			reinterpret_cast<uint32_t *>(&this->tile), reinterpret_cast<uint32_t *>(&this->dest_tile), this->big_ufo_destroyer_target.base(),
			&this->sprite_cache.sprite_seq.seq[0].sprite};
	return rttd_disaster_tick(&view, &host, &_random);
}

typedef void DisasterInitProc();


/* The start of disasters (delay, choice by year, initialisation) is in Rust: rust/openrttd/src/vehicle/disaster.rs. */
static_assert(ST_BIG_SUBMARINE == 14 && ST_HELICOPTER_ROTORS == 8);

static const RttdDisasterHost _disaster_host{
	[](uint32_t n) { return Vehicle::CanAllocateItem(n); },
	[](int32_t x, int32_t y, uint8_t direction, uint8_t subtype) -> void * {
		return DisasterVehicle::Create(x, y, static_cast<Direction>(direction), static_cast<DisasterSubType>(subtype));
	},
	[](void *v, void *u) { static_cast<DisasterVehicle *>(v)->SetNext(static_cast<DisasterVehicle *>(u)); },
	[](void *v, uint32_t tile) { static_cast<DisasterVehicle *>(v)->dest_tile = TileIndex{tile}; },
	[]() -> int32_t {
		for (const Station *st : Station::Iterate()) {
			if (!st->airport.IsEmpty() && (st->airport.type == AT_SMALL || st->airport.type == AT_LARGE)) return TileX(st->airport.tile);
		}
		return -1;
	},
	[](uint8_t kind, void *ctx, void (*push)(void *ctx, RttdDisasterIndustry i)) {
		IndustryBehaviour behaviour = kind == 0 ? IndustryBehaviour::AirplaneAttacks : kind == 1 ? IndustryBehaviour::ChopperAttacks : IndustryBehaviour::CanSubsidence;
		for (Industry *i : Industry::Iterate()) {
			if (GetIndustrySpec(i->type)->behaviour.Test(behaviour)) push(ctx, {i, i->location.tile.base()});
		}
	},
	[](void *ind) {
		const Industry *i = static_cast<const Industry *>(ind);
		AddTileNewsItem(GetEncodedString(STR_NEWS_DISASTER_COAL_MINE_SUBSIDENCE, i->town->index), NewsType::Accident, i->location.tile + TileDiffXY(1, 1)); // keep the news, even when the mine closes
	},
	[](uint32_t tile) { DisasterClearSquare(TileIndex{tile}); },
	false,
};

static const IntervalTimer<TimerGameEconomy> _economy_disaster_daily({TimerGameEconomy::Trigger::Day, TimerGameEconomy::Priority::Disaster}, [](auto)
{
	RttdDisasterHost host = _disaster_host;
	host.freeform_edges = _settings_game.construction.freeform_edges;
	rttd_disaster_daily(&_disaster_delay, _settings_game.difficulty.disasters != 0, TimerGameCalendar::year.base(), &host, &_random);
});

/** Starts up disasters. */
void StartupDisasters()
{
	_disaster_delay = rttd_disaster_reset_delay(&_random);
}

/**
 * Marks all disasters targeting this industry in such a way
 * they won't call Industry::Get(v->dest_tile) on invalid industry anymore.
 * @param i deleted industry
 */
void ReleaseDisastersTargetingIndustry(IndustryID i)
{
	for (DisasterVehicle *v : DisasterVehicle::Iterate()) {
		/* primary disaster vehicles that have chosen target */
		if (v->subtype == ST_AIRPLANE || v->subtype == ST_HELICOPTER) {
			/* if it has chosen target, and it is this industry (yes, dest_tile is IndustryID here), set order to "leaving map peacefully" */
			if (v->state > 0 && v->dest_tile == i.base()) v->state = 3;
		}
	}
}

/**
 * Notify disasters that we are about to delete a vehicle. So make them head elsewhere.
 * @param vehicle deleted vehicle
 */
void ReleaseDisasterVehicle(VehicleID vehicle)
{
	DisasterVehicle *v = DisasterVehicle::GetIfValid(vehicle);
	if (v == nullptr) return;

	/* primary disaster vehicles that have chosen target */
	assert(v->type == VehicleType::Disaster);
	assert(v->subtype == ST_SMALL_UFO);
	assert(v->state != 0);

	/* Revert to target-searching */
	v->state = 0;
	v->dest_tile = RandomTile();
	GetAircraftFlightLevelBounds(v, &v->z_pos, nullptr);
	v->age = CalendarTime::MIN_DATE;
}

void DisasterVehicle::UpdateDeltaXY()
{
	this->bounds = {{-1, -1, 0}, {2, 2, 5}, {}};
}
