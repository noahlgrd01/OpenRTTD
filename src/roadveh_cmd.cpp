/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file roadveh_cmd.cpp Handling of road vehicles. */

#include "stdafx.h"
#include "bridge.h"
#include "roadveh.h"
#include "command_func.h"
#include "error_func.h"
#include "news_func.h"
#include "station_base.h"
#include "station_func.h"
#include "company_func.h"
#include "articulated_vehicles.h"
#include "newgrf_sound.h"
#include "pathfinder/yapf/yapf.h"
#include "strings_func.h"
#include "tunnelbridge_map.h"
#include "script/api/script_event_types.hpp"
#include "timer/timer_game_calendar.h"
#include "timer/timer_game_economy.h"
#include "vehicle_func.h"
#include "sound_func.h"
#include "ai/ai.hpp"
#include "game/game.hpp"
#include "depot_map.h"
#include "effectvehicle_func.h"
#include "roadstop_base.h"
#include "core/random_func.hpp"
#include "company_base.h"
#include "core/backup_type.hpp"
#include "newgrf.h"
#include "zoom_func.h"
#include "framerate_type.h"
#include "roadveh_cmd.h"
#include "road_cmd.h"
#include "newgrf_roadstop.h"
#include "rust/rttd_vehicle.h"

#include "table/strings.h"

#include "safeguards.h"

static const uint16_t _roadveh_images[] = {
	0xCD4, 0xCDC, 0xCE4, 0xCEC, 0xCF4, 0xCFC, 0xD0C, 0xD14,
	0xD24, 0xD1C, 0xD2C, 0xD04, 0xD1C, 0xD24, 0xD6C, 0xD74,
	0xD7C, 0xC14, 0xC1C, 0xC24, 0xC2C, 0xC34, 0xC3C, 0xC4C,
	0xC54, 0xC64, 0xC5C, 0xC6C, 0xC44, 0xC5C, 0xC64, 0xCAC,
	0xCB4, 0xCBC, 0xD94, 0xD9C, 0xDA4, 0xDAC, 0xDB4, 0xDBC,
	0xDCC, 0xDD4, 0xDE4, 0xDDC, 0xDEC, 0xDC4, 0xDDC, 0xDE4,
	0xE2C, 0xE34, 0xE3C, 0xC14, 0xC1C, 0xC2C, 0xC3C, 0xC4C,
	0xC5C, 0xC64, 0xC6C, 0xC74, 0xC84, 0xC94, 0xCA4
};

static const uint16_t _roadveh_full_adder[] = {
	 0,  88,   0,   0,   0,   0,  48,  48,
	48,  48,   0,   0,  64,  64,   0,  16,
	16,   0,  88,   0,   0,   0,   0,  48,
	48,  48,  48,   0,   0,  64,  64,   0,
	16,  16,   0,  88,   0,   0,   0,   0,
	48,  48,  48,  48,   0,   0,  64,  64,
	 0,  16,  16,   0,   8,   8,   8,   8,
	 0,   0,   0,   8,   8,   8,   8
};
static_assert(lengthof(_roadveh_images) == lengthof(_roadveh_full_adder));

/** @copydoc IsValidImageIndex */
template <>
bool IsValidImageIndex<VehicleType::Road>(uint8_t image_index)
{
	return image_index < lengthof(_roadveh_images);
}

/** Track direction to use when reversing for each diagonal direction. */
static constexpr DiagDirectionIndexArray<Trackdir> _road_reverse_table{
	Trackdir::RvRev_NE, Trackdir::RvRev_SE, Trackdir::RvRev_SW, Trackdir::RvRev_NW
};

/**
 * Check whether a roadvehicle is a bus
 * @return true if bus
 */
bool RoadVehicle::IsBus() const
{
	assert(this->IsFrontEngine());
	return IsCargoInClass(this->cargo_type, CargoClass::Passengers);
}

/**
 * Get the width of a road vehicle image in the GUI.
 * @param offset Additional offset for positioning the sprite; set to nullptr if not needed
 * @return Width in pixels
 */
int RoadVehicle::GetDisplayImageWidth(Point *offset) const
{
	int reference_width = ROADVEHINFO_DEFAULT_VEHICLE_WIDTH;

	if (offset != nullptr) {
		offset->x = ScaleSpriteTrad(reference_width) / 2;
		offset->y = 0;
	}
	return ScaleSpriteTrad(this->gcache.cached_veh_length * reference_width / VEHICLE_LENGTH);
}

static void GetRoadVehIcon(EngineID engine, EngineImageType image_type, VehicleSpriteSeq *result)
{
	const Engine *e = Engine::Get(engine);
	uint8_t spritenum = e->VehInfo<RoadVehicleInfo>().image_index;

	if (IsCustomVehicleSpriteNum(spritenum)) {
		GetCustomVehicleIcon(engine, Direction::W, image_type, result);
		if (result->IsValid()) return;

		spritenum = e->original_image_index;
	}

	assert(IsValidImageIndex<VehicleType::Road>(spritenum));
	result->Set(to_underlying(Direction::W) + _roadveh_images[spritenum]);
}

void RoadVehicle::GetImage(Direction direction, EngineImageType image_type, VehicleSpriteSeq *result) const
{
	uint8_t spritenum = this->spritenum;

	if (IsCustomVehicleSpriteNum(spritenum)) {
		if (spritenum == CUSTOM_VEHICLE_SPRITENUM_REVERSED) direction = ReverseDir(direction);
		GetCustomVehicleSprite(this, direction, image_type, result);
		if (result->IsValid()) return;

		spritenum = this->GetEngine()->original_image_index;
	}

	assert(IsValidImageIndex<VehicleType::Road>(spritenum));
	SpriteID sprite = to_underlying(direction) + _roadveh_images[spritenum];

	if (this->cargo.StoredCount() >= this->cargo_cap / 2U) sprite += _roadveh_full_adder[spritenum];

	result->Set(sprite);
}

/**
 * Draw a road vehicle engine.
 * @param left Left edge to draw within.
 * @param right Right edge to draw within.
 * @param preferred_x Preferred position of the engine.
 * @param y Vertical position of the engine.
 * @param engine Engine to draw
 * @param pal Palette to use.
 * @param image_type Context where the image is being drawn.
 */
void DrawRoadVehEngine(int left, int right, int preferred_x, int y, EngineID engine, PaletteID pal, EngineImageType image_type)
{
	VehicleSpriteSeq seq;
	GetRoadVehIcon(engine, image_type, &seq);

	Rect rect;
	seq.GetBounds(&rect);
	preferred_x = Clamp(preferred_x,
			left - UnScaleGUI(rect.left),
			right - UnScaleGUI(rect.right));

	seq.Draw(preferred_x, y, pal, pal == PALETTE_CRASH);
}

/**
 * Get the size of the sprite of a road vehicle sprite heading west (used for lists).
 * @param engine The engine to get the sprite from.
 * @param[out] width The width of the sprite.
 * @param[out] height The height of the sprite.
 * @param[out] xoffs Number of pixels to shift the sprite to the right.
 * @param[out] yoffs Number of pixels to shift the sprite downwards.
 * @param image_type Context the sprite is used in.
 */
void GetRoadVehSpriteSize(EngineID engine, uint &width, uint &height, int &xoffs, int &yoffs, EngineImageType image_type)
{
	VehicleSpriteSeq seq;
	GetRoadVehIcon(engine, image_type, &seq);

	Rect rect;
	seq.GetBounds(&rect);

	width  = UnScaleGUI(rect.Width());
	height = UnScaleGUI(rect.Height());
	xoffs  = UnScaleGUI(rect.left);
	yoffs  = UnScaleGUI(rect.top);
}

/**
 * Get length of a road vehicle.
 * @param v Road vehicle to query length.
 * @return Length of the given road vehicle.
 */
static uint GetRoadVehLength(const RoadVehicle *v)
{
	const Engine *e = v->GetEngine();
	uint length = VEHICLE_LENGTH;

	uint16_t veh_len = CALLBACK_FAILED;
	if (e->GetGRF() != nullptr && e->GetGRF()->grf_version >= 8) {
		/* Use callback 36 */
		veh_len = GetVehicleProperty(v, PROP_ROADVEH_SHORTEN_FACTOR, CALLBACK_FAILED);
		if (veh_len != CALLBACK_FAILED && veh_len >= VEHICLE_LENGTH) ErrorUnknownCallbackResult(e->GetGRFID(), CBID_VEHICLE_LENGTH, veh_len);
	} else {
		/* Use callback 11 */
		veh_len = GetVehicleCallback(CBID_VEHICLE_LENGTH, 0, 0, v->engine_type, v);
	}
	if (veh_len == CALLBACK_FAILED) veh_len = e->VehInfo<RoadVehicleInfo>().shorten_factor;
	if (veh_len != 0) {
		length -= Clamp(veh_len, 0, VEHICLE_LENGTH - 1);
	}

	return length;
}

/**
 * Update the cache of a road vehicle.
 * @param v Road vehicle needing an update of its cache.
 * @param same_length should length of vehicles stay the same?
 * @pre \a v must be first road vehicle.
 */
void RoadVehUpdateCache(RoadVehicle *v, bool same_length)
{
	assert(v->type == VehicleType::Road);
	assert(v->IsFrontEngine());

	v->InvalidateNewGRFCacheOfChain();

	v->gcache.cached_total_length = 0;

	for (RoadVehicle *u = v; u != nullptr; u = u->Next()) {
		/* Check the v->first cache. */
		assert(u->First() == v);

		/* Update the 'first engine' */
		u->gcache.first_engine = (v == u) ? EngineID::Invalid() : v->engine_type;

		/* Update the length of the vehicle. */
		uint veh_len = GetRoadVehLength(u);
		/* Verify length hasn't changed. */
		if (same_length && veh_len != u->gcache.cached_veh_length) VehicleLengthChanged(u);

		u->gcache.cached_veh_length = veh_len;
		v->gcache.cached_total_length += u->gcache.cached_veh_length;

		/* Update visual effect */
		u->UpdateVisualEffect();

		/* Update cargo aging period. */
		u->vcache.cached_cargo_age_period = GetVehicleProperty(u, PROP_ROADVEH_CARGO_AGE_PERIOD, EngInfo(u->engine_type)->cargo_age_period);
	}

	uint max_speed = GetVehicleProperty(v, PROP_ROADVEH_SPEED, 0);
	v->vcache.cached_max_speed = (max_speed != 0) ? max_speed * 4 : RoadVehInfo(v->engine_type)->max_speed;
}

/**
 * Build a road vehicle.
 * @param flags    type of operation.
 * @param tile     tile of the depot where road vehicle is built.
 * @param e        the engine to build.
 * @param[out] ret the vehicle that has been built.
 * @return the cost of this operation or an error.
 */
CommandCost CmdBuildRoadVehicle(DoCommandFlags flags, TileIndex tile, const Engine *e, Vehicle **ret)
{
	/* Check that the vehicle can drive on the road in question */
	RoadType rt = e->VehInfo<RoadVehicleInfo>().roadtype;
	const RoadTypeInfo *rti = GetRoadTypeInfo(rt);
	if (!HasTileAnyRoadType(tile, rti->powered_roadtypes)) return CommandCost(STR_ERROR_DEPOT_WRONG_DEPOT_TYPE);

	if (flags.Test(DoCommandFlag::Execute)) {
		const RoadVehicleInfo *rvi = &e->VehInfo<RoadVehicleInfo>();

		RoadVehicle *v = RoadVehicle::Create();
		*ret = v;
		v->direction = DiagDirToDir(GetRoadDepotDirection(tile));
		v->owner = _current_company;

		v->tile = tile;
		int x = TileX(tile) * TILE_SIZE + TILE_SIZE / 2;
		int y = TileY(tile) * TILE_SIZE + TILE_SIZE / 2;
		v->x_pos = x;
		v->y_pos = y;
		v->z_pos = GetSlopePixelZ(x, y, true);

		v->state = RVSB_IN_DEPOT;
		v->vehstatus = {VehState::Hidden, VehState::Stopped, VehState::DefaultPalette};

		v->spritenum = rvi->image_index;
		v->cargo_type = e->GetDefaultCargoType();
		assert(IsValidCargoType(v->cargo_type));
		v->cargo_cap = rvi->capacity;
		v->refit_cap = 0;

		v->last_station_visited = StationID::Invalid();
		v->last_loading_station = StationID::Invalid();
		v->engine_type = e->index;
		v->gcache.first_engine = EngineID::Invalid(); // needs to be set before first callback

		v->reliability = e->reliability;
		v->reliability_spd_dec = e->reliability_spd_dec;
		v->max_age = e->GetLifeLengthInDays();

		v->SetServiceInterval(Company::Get(v->owner)->settings.vehicle.servint_roadveh);

		v->date_of_last_service = TimerGameEconomy::date;
		v->date_of_last_service_newgrf = TimerGameCalendar::date;
		v->build_year = TimerGameCalendar::year;

		v->sprite_cache.sprite_seq.Set(SPR_IMG_QUERY);
		v->random_bits = Random();
		v->SetFrontEngine();

		v->roadtype = rt;
		v->compatible_roadtypes = rti->powered_roadtypes;
		v->gcache.cached_veh_length = VEHICLE_LENGTH;

		if (e->flags.Test(EngineFlag::ExclusivePreview)) v->vehicle_flags.Set(VehicleFlag::BuiltAsPrototype);
		v->SetServiceIntervalIsPercent(Company::Get(_current_company)->settings.vehicle.servint_ispercent);

		AddArticulatedParts(v);
		v->InvalidateNewGRFCacheOfChain();

		/* Call various callbacks after the whole consist has been constructed */
		for (RoadVehicle *u = v; u != nullptr; u = u->Next()) {
			u->cargo_cap = u->GetEngine()->DetermineCapacity(u);
			u->refit_cap = 0;
			v->InvalidateNewGRFCache();
			u->InvalidateNewGRFCache();
		}
		RoadVehUpdateCache(v);
		/* Initialize cached values for realistic acceleration. */
		if (_settings_game.vehicle.roadveh_acceleration_model != AccelerationModel::Original) v->CargoChanged();

		v->UpdatePosition();

		CheckConsistencyOfArticulatedVehicle(v);
	}

	return CommandCost();
}

static FindDepotData FindClosestRoadDepot(const RoadVehicle *v, int max_distance)
{
	if (IsRoadDepotTile(v->tile)) return FindDepotData(v->tile, 0);

	return YapfRoadVehicleFindNearestDepot(v, max_distance);
}

ClosestDepot RoadVehicle::FindClosestDepot()
{
	FindDepotData rfdd = FindClosestRoadDepot(this, 0);
	if (rfdd.best_length == UINT_MAX) return ClosestDepot();

	return ClosestDepot(rfdd.tile, GetDepotIndex(rfdd.tile));
}

/**
 * Turn a roadvehicle around.
 * @param flags operation to perform
 * @param veh_id vehicle ID to turn
 * @return the cost of this operation or an error
 */
CommandCost CmdTurnRoadVeh(DoCommandFlags flags, VehicleID veh_id)
{
	RoadVehicle *v = RoadVehicle::GetIfValid(veh_id);
	if (v == nullptr) return CMD_ERROR;

	if (!v->IsPrimaryVehicle()) return CMD_ERROR;

	CommandCost ret = CheckOwnership(v->owner);
	if (ret.Failed()) return ret;

	if (v->vehstatus.Any({VehState::Stopped, VehState::Crashed}) ||
			v->breakdown_ctr != 0 ||
			v->overtaking != 0 ||
			v->state == RVSB_WORMHOLE ||
			v->IsInDepot() ||
			v->current_order.IsType(OT_LOADING)) {
		return CMD_ERROR;
	}

	if (IsNormalRoadTile(v->tile) && GetDisallowedRoadDirections(v->tile).Any()) return CMD_ERROR;

	if (IsTileType(v->tile, TileType::TunnelBridge) && DirToDiagDir(v->direction) == GetTunnelBridgeDirection(v->tile)) return CMD_ERROR;

	if (flags.Test(DoCommandFlag::Execute)) {
		v->reverse_ctr = 180;

		/* Unbunching data is no longer valid. */
		v->ResetDepotUnbunching();
	}

	return CommandCost();
}


void RoadVehicle::MarkDirty()
{
	for (RoadVehicle *v = this; v != nullptr; v = v->Next()) {
		v->colourmap = PAL_NONE;
		v->UpdateViewport(true, false);
	}
	RoadVehUpdateCache(this, true);
	this->CargoChanged();
}

void RoadVehicle::UpdateDeltaXY()
{
	static_assert(sizeof(SpriteBounds) == 9);
	rttd_roadveh_delta_xy(to_underlying(this->direction), this->gcache.cached_veh_length, &this->bounds);
}

/**
 * Calculates the maximum speed of the vehicle under its current conditions.
 * @return Maximum speed of the vehicle.
 */
inline int RoadVehicle::GetCurrentMaxSpeed() const
{
	static std::vector<RttdRoadVehSpeedPart> parts;
	parts.clear();
	for (const RoadVehicle *u = this; u != nullptr; u = u->Next()) {
		/* Vehicle is on the middle part of a bridge. */
		bool on_bridge = u->state == RVSB_WORMHOLE && !u->vehstatus.Test(VehState::Hidden);
		parts.push_back({to_underlying(u->direction), on_bridge, on_bridge ? GetBridgeSpec(GetBridgeType(u->tile))->speed * 2 : 0});
	}
	return rttd_roadveh_current_max_speed(this->gcache.cached_max_track_speed, _settings_game.vehicle.roadveh_acceleration_model == AccelerationModel::Realistic,
			this->state, parts.data(), parts.size(), this->current_order.GetMaxSpeed());
}

/**
 * Delete last vehicle of a chain road vehicles.
 * @param v First roadvehicle.
 */
static void DeleteLastRoadVeh(RoadVehicle *v)
{
	RoadVehicle *first = v->First();
	Vehicle *u = v;
	for (; v->Next() != nullptr; v = v->Next()) u = v;
	u->SetNext(nullptr);
	v->last_station_visited = first->last_station_visited; // for PreDestructor

	/* Only leave the road stop when we're really gone. */
	if (IsInsideMM(v->state, RVSB_IN_ROAD_STOP, RVSB_IN_ROAD_STOP_END)) RoadStop::GetByTile(v->tile, GetRoadStopType(v->tile))->Leave(v);

	delete v;
}

static void RoadVehSetRandomDirection(RoadVehicle *v)
{
	static const DirDiff delta[] = {
		DirDiff::Left45, DirDiff::Same, DirDiff::Same, DirDiff::Right45
	};

	do {
		uint32_t r = Random();

		v->direction = ChangeDir(v->direction, delta[r & 3]);
		v->UpdateViewport(true, true);
	} while ((v = v->Next()) != nullptr);
}

/**
 * Road vehicle chain has crashed.
 * @param v First roadvehicle.
 * @return whether the chain still exists.
 */
static bool RoadVehIsCrashed(RoadVehicle *v)
{
	v->crashed_ctr++;
	if (v->crashed_ctr == 2) {
		CreateEffectVehicleRel(v, 4, 4, 8, EV_EXPLOSION_LARGE);
	} else if (v->crashed_ctr <= 45) {
		if ((v->tick_counter & 7) == 0) RoadVehSetRandomDirection(v);
	} else if (v->crashed_ctr >= 2220 && !(v->tick_counter & 0x1F)) {
		bool ret = v->Next() != nullptr;
		DeleteLastRoadVeh(v);
		return ret;
	}

	return true;
}

uint RoadVehicle::Crash(bool flooded)
{
	uint victims = this->GroundVehicleBase::Crash(flooded);
	if (this->IsFrontEngine()) {
		victims += 1; // driver

		/* If we're in a drive through road stop we ought to leave it */
		if (IsInsideMM(this->state, RVSB_IN_DT_ROAD_STOP, RVSB_IN_DT_ROAD_STOP_END)) {
			RoadStop::GetByTile(this->tile, GetRoadStopType(this->tile))->Leave(this);
		}
	}
	this->crashed_ctr = flooded ? 2000 : 1; // max 2220, disappear pretty fast when flooded
	return victims;
}

static void RoadVehCrash(RoadVehicle *v)
{
	uint victims = v->Crash();

	AI::NewEvent(v->owner, new ScriptEventVehicleCrashed(v->index, v->tile, ScriptEventVehicleCrashed::CRASH_RV_LEVEL_CROSSING, victims, v->owner));
	Game::NewEvent(new ScriptEventVehicleCrashed(v->index, v->tile, ScriptEventVehicleCrashed::CRASH_RV_LEVEL_CROSSING, victims, v->owner));

	EncodedString headline = (victims == 1)
		? GetEncodedString(STR_NEWS_ROAD_VEHICLE_CRASH_DRIVER)
		: GetEncodedString(STR_NEWS_ROAD_VEHICLE_CRASH, victims);
	NewsType newstype = v->owner == _local_company ? NewsType::Accident : NewsType::AccidentOther;

	AddTileNewsItem(std::move(headline), newstype, v->tile);

	ModifyStationRatingAround(v->tile, v->owner, -160, 22);
	if (_settings_client.sound.disaster) SndPlayVehicleFx(SND_12_EXPLOSION, v);
}

static bool RoadVehCheckTrainCrash(RoadVehicle *v)
{
	for (RoadVehicle *u = v; u != nullptr; u = u->Next()) {
		if (u->state == RVSB_WORMHOLE) continue;

		TileIndex tile = u->tile;

		if (!IsLevelCrossingTile(tile)) continue;

		if (HasVehicleNearTileXY(v->x_pos, v->y_pos, 4, [&u](const Vehicle *t) {
				return t->type == VehicleType::Train && abs(t->z_pos - u->z_pos) <= 6;
			})) {
			RoadVehCrash(v);
			return true;
		}
	}

	return false;
}

TileIndex RoadVehicle::GetOrderStationLocation(StationID station)
{
	if (station == this->last_station_visited) this->last_station_visited = StationID::Invalid();

	const Station *st = Station::Get(station);
	if (!CanVehicleUseStation(this, st)) {
		/* There is no stop left at the station, so don't even TRY to go there */
		this->IncrementRealOrderIndex();
		return TileIndex{};
	}

	return st->xy;
}

static void StartRoadVehSound(const RoadVehicle *v)
{
	if (!PlayVehicleSound(v, VehicleSoundEvent::Start)) {
		SoundID s = RoadVehInfo(v->engine_type)->sfx;
		if (s == SND_19_DEPARTURE_OLD_RV_1 && (v->tick_counter & 3) == 0) {
			s = SND_1A_DEPARTURE_OLD_RV_2;
		}
		SndPlayVehicleFx(s, v);
	}
}

/** Add a vehicle to the candidates of the blocking search. */
static void AddRoadVehCandidate(std::vector<RttdRoadVehCandidate> &candidates, std::vector<Vehicle *> &vehicles, Vehicle *v)
{
	candidates.push_back({v->x_pos, v->y_pos, v->z_pos, v->index.base(), v->First()->index.base(), to_underlying(v->direction), v->type == VehicleType::Road, v->IsInDepot()});
	vehicles.push_back(v);
}

static RoadVehicle *RoadVehFindCloseTo(RoadVehicle *v, int x, int y, Direction dir, bool update_blocked_ctr = true)
{
	static std::vector<RttdRoadVehCandidate> candidates;
	static std::vector<Vehicle *> vehicles;
	RoadVehicle *front = v->First();

	if (front->reverse_ctr != 0) return nullptr;

	candidates.clear();
	vehicles.clear();
	if (front->state == RVSB_WORMHOLE) {
		for (Vehicle *u : VehiclesOnTile(v->tile)) AddRoadVehCandidate(candidates, vehicles, u);
		for (Vehicle *u : VehiclesOnTile(GetOtherTunnelBridgeEnd(v->tile))) AddRoadVehCandidate(candidates, vehicles, u);
	} else {
		for (Vehicle *u : VehiclesNearTileXY(x, y, 8)) AddRoadVehCandidate(candidates, vehicles, u);
	}

	RttdRoadVehQuery query{x, y, v->z_pos, front->index.base(), to_underlying(dir)};
	intptr_t best = rttd_roadveh_find_blocking(&query, candidates.data(), candidates.size());

	/* This code protects a roadvehicle from being blocked for ever
	 * If more than 1480 / 74 days a road vehicle is blocked, it will
	 * drive just through it. The ultimate backup-code of TTD.
	 * It can be disabled. */
	if (best < 0) {
		front->blocked_ctr = 0;
		return nullptr;
	}

	if (update_blocked_ctr && ++front->blocked_ctr > 1480) return nullptr;

	return RoadVehicle::From(vehicles[best]);
}

/**
 * A road vehicle arrives at a station. If it is the first time, create a news item.
 * @param v  Road vehicle that arrived.
 * @param st Station where the road vehicle arrived.
 */
static void RoadVehArrivesAt(const RoadVehicle *v, Station *st)
{
	if (v->IsBus()) {
		/* Check if station was ever visited before */
		if (!st->had_vehicle_of_type.Test(StationVehicleType::Bus)) {
			st->had_vehicle_of_type.Set(StationVehicleType::Bus);
			AddVehicleNewsItem(
				GetEncodedString(RoadTypeIsRoad(v->roadtype) ? STR_NEWS_FIRST_BUS_ARRIVAL : STR_NEWS_FIRST_PASSENGER_TRAM_ARRIVAL, st->index),
				(v->owner == _local_company) ? NewsType::ArrivalCompany : NewsType::ArrivalOther,
				v->index,
				st->index
			);
			AI::NewEvent(v->owner, new ScriptEventStationFirstVehicle(st->index, v->index));
			Game::NewEvent(new ScriptEventStationFirstVehicle(st->index, v->index));
		}
	} else {
		/* Check if station was ever visited before */
		if (!st->had_vehicle_of_type.Test(StationVehicleType::Truck)) {
			st->had_vehicle_of_type.Set(StationVehicleType::Truck);
			AddVehicleNewsItem(
				GetEncodedString(RoadTypeIsRoad(v->roadtype) ? STR_NEWS_FIRST_TRUCK_ARRIVAL : STR_NEWS_FIRST_CARGO_TRAM_ARRIVAL, st->index),
				(v->owner == _local_company) ? NewsType::ArrivalCompany : NewsType::ArrivalOther,
				v->index,
				st->index
			);
			AI::NewEvent(v->owner, new ScriptEventStationFirstVehicle(st->index, v->index));
			Game::NewEvent(new ScriptEventStationFirstVehicle(st->index, v->index));
		}
	}
}

/**
 * This function looks at the vehicle and updates its speed (cur_speed
 * and subspeed) variables. Furthermore, it returns the distance that
 * the vehicle can drive this tick. #Vehicle::GetAdvanceDistance() determines
 * the distance to drive before moving a step on the map.
 * @return distance to drive.
 */
int RoadVehicle::UpdateSpeed()
{
	/* Speed limit, acceleration and speed update in one Rust call (vehicle/road.rs). */
	static std::vector<RttdRoadVehSpeedPart> parts;
	parts.clear();
	for (const RoadVehicle *u = this; u != nullptr; u = u->Next()) {
		/* Vehicle is on the middle part of a bridge. */
		bool on_bridge = u->state == RVSB_WORMHOLE && !u->vehstatus.Test(VehState::Hidden);
		parts.push_back({to_underlying(u->direction), on_bridge, on_bridge ? GetBridgeSpec(GetBridgeType(u->tile))->speed * 2 : 0});
	}
	bool realistic = _settings_game.vehicle.roadveh_acceleration_model == AccelerationModel::Realistic;
	RttdAccelerationInput input{};
	if (realistic) input = this->GetAccelerationInput();
	return rttd_roadveh_update_speed(this, realistic ? &input : nullptr, this->overtaking != 0, realistic && this->GetAccelerationStatus() == AS_BRAKE,
			this->gcache.cached_max_track_speed, this->state, parts.data(), parts.size(), this->current_order.GetMaxSpeed());
}

static Direction RoadVehGetNewDirection(const RoadVehicle *v, int x, int y)
{
	return static_cast<Direction>(rttd_roadveh_new_direction(v->x_pos, v->y_pos, to_underlying(v->direction), x, y));
}

static Direction RoadVehGetSlidingDirection(const RoadVehicle *v, int x, int y)
{
	return static_cast<Direction>(rttd_roadveh_sliding_direction(v->x_pos, v->y_pos, to_underlying(v->direction), x, y));
}

struct OvertakeData {
	const RoadVehicle *u;
	const RoadVehicle *v;
	TileIndex tile;
	Trackdir trackdir;
};

/**
 * Check if overtaking is possible on a piece of track
 *
 * @param od Information about the tile and the involved vehicles
 * @return true if we have to abort overtaking
 */
static bool CheckRoadBlockedForOvertaking(OvertakeData *od)
{
	if (!HasTileAnyRoadType(od->tile, od->v->compatible_roadtypes)) return true;
	TrackStatus ts = GetTileTrackStatus(od->tile, TransportType::Road, GetRoadTramType(od->v->roadtype));
	TrackBits trackbits = TrackdirBitsToTrackBits(ts.trackdirs);
	Tile next_tile = od->tile + TileOffsByDiagDir(DirToDiagDir(od->v->direction));

	/* Track does not continue along overtaking direction. */
	if (!ts.trackdirs.Test(od->trackdir)) return true;

	/* Don't overtake across junction or barred level crossing, unless next tile is one-way. */
	if ((trackbits.Any({Track::Upper, Track::Lower, Track::Left, Track::Right}) || ts.signals.Any()) && !IsOneWayRoadTile(next_tile)) return true;

	/* Are there more vehicles on the tile except the two vehicles involved in overtaking */
	return HasVehicleOnTile(od->tile, [&](const Vehicle *v) {
		return v->type == VehicleType::Road && v->First() == v && v != od->u && v != od->v;
	});
}

static void RoadVehCheckOvertake(RoadVehicle *v, RoadVehicle *u)
{
	OvertakeData od;

	od.v = v;
	od.u = u;

	/* Trams can't overtake other trams */
	if (RoadTypeIsTram(v->roadtype)) return;

	/* Don't overtake in stations */
	if (IsTileType(v->tile, TileType::Station) || IsTileType(u->tile, TileType::Station)) return;

	/* For now, articulated road vehicles can't overtake anything. */
	if (v->HasArticulatedPart()) return;

	/* Vehicles are not driving in same direction || direction is not a diagonal direction */
	if (v->direction != u->direction || !IsDiagonalDirection(v->direction)) return;

	/* Check if vehicle is in a road stop, depot, tunnel or bridge or not on a straight road */
	if (v->state >= RVSB_IN_ROAD_STOP || !IsStraightRoadTrackdir(static_cast<Trackdir>(v->state & RVSB_TRACKDIR_MASK))) return;

	/* Can't overtake a vehicle that is moving faster than us. If the vehicle in front is
	 * accelerating, take the maximum speed for the comparison, else the current speed.
	 * Original acceleration always accelerates, so always use the maximum speed. */
	int u_speed = (_settings_game.vehicle.roadveh_acceleration_model == AccelerationModel::Original || u->GetAcceleration() > 0) ? u->GetCurrentMaxSpeed() : u->cur_speed;
	if (u_speed >= v->GetCurrentMaxSpeed() &&
			!u->vehstatus.Test(VehState::Stopped) &&
			u->cur_speed != 0) {
		return;
	}

	od.trackdir = DiagDirToDiagTrackdir(DirToDiagDir(v->direction));

	/* Are the current and the next tile suitable for overtaking?
	 *  - Does the track continue along od.trackdir
	 *  - No junctions
	 *  - No barred levelcrossing
	 *  - No other vehicles in the way
	 */
	od.tile = v->tile;
	if (CheckRoadBlockedForOvertaking(&od)) return;

	od.tile = v->tile + TileOffsByDiagDir(DirToDiagDir(v->direction));
	if (CheckRoadBlockedForOvertaking(&od)) return;

	/* When the vehicle in front of us is stopped we may only take
	 * half the time to pass it than when the vehicle is moving. */
	v->overtaking_ctr = (od.u->cur_speed == 0 || od.u->vehstatus.Test(VehState::Stopped)) ? RV_OVERTAKE_TIMEOUT / 2 : 0;
	v->overtaking = RVSB_DRIVE_SIDE;
}

static void RoadZPosAffectSpeed(RoadVehicle *v, int old_z)
{
	v->cur_speed = rttd_roadveh_z_pos_affect_speed(v->cur_speed, v->gcache.cached_max_track_speed, old_z, v->z_pos,
			_settings_game.vehicle.roadveh_acceleration_model == AccelerationModel::Original);
}

/**
 * Returns direction to for a road vehicle to take or
 * Trackdir::Invalid if the direction is currently blocked
 * @param v        the Vehicle to do the pathfinding for
 * @param tile     the where to start the pathfinding
 * @param enterdir the direction the vehicle enters the tile from
 * @return the Trackdir to take
 */
static Trackdir RoadFindPathToDest(RoadVehicle *v, TileIndex tile, DiagDirection enterdir)
{
	bool path_found = true;

	TrackStatus ts = GetTileTrackStatus(tile, TransportType::Road, GetRoadTramType(v->roadtype));

	/* Replaces the given trackdir with Trackdir::Invalid when there is red signal for that trackdir. */
	auto FilterRedSignal = [&ts](Trackdir trackdir) {
		if (ts.signals.Test(trackdir)) return Trackdir::Invalid;
		return trackdir;
	};

	if (IsTileType(tile, TileType::Road)) {
		if (IsRoadDepot(tile) && (!IsTileOwner(tile, v->owner) || GetRoadDepotDirection(tile) == enterdir)) {
			/* Road depot owned by another company or with the wrong orientation */
			ts.trackdirs.Reset();
		}
	} else if (IsTileType(tile, TileType::Station) && IsBayRoadStopTile(tile)) {
		/* Standard road stop (drive-through stops are treated as normal road) */

		if (!IsTileOwner(tile, v->owner) || GetBayRoadStopDir(tile) == enterdir || v->HasArticulatedPart()) {
			/* different station owner or wrong orientation or the vehicle has articulated parts */
			ts.trackdirs.Reset();
		} else {
			/* Our station */
			RoadStopType rstype = v->IsBus() ? RoadStopType::Bus : RoadStopType::Truck;

			if (GetRoadStopType(tile) != rstype) {
				/* Wrong station type */
				ts.trackdirs.Reset();
			} else {
				/* Proper station type, check if there is free loading bay */
				if (!_settings_game.pf.roadveh_queue && IsBayRoadStopTile(tile) &&
						!RoadStop::GetByTile(tile, rstype)->HasFreeBay()) {
					/* Station is full and RV queuing is off */
					ts.trackdirs.Reset();
				}
			}
		}
	}
	/* The above lookups should be moved to GetTileTrackStatus in the
	 * future, but that requires more changes to the pathfinder and other
	 * stuff, probably even more arguments to GTTS.
	 */

	/* Remove tracks unreachable from the enter dir */
	ts.trackdirs &= DiagdirReachesTrackdirs(enterdir);
	if (ts.trackdirs.None()) {
		/* If vehicle expected a path, it no longer exists, so invalidate it. */
		if (!v->path.empty()) v->path.clear();
		/* No reachable tracks, so we'll reverse */
		return FilterRedSignal(_road_reverse_table[enterdir]);
	}

	if (v->reverse_ctr != 0) {
		bool reverse = true;
		if (RoadTypeIsTram(v->roadtype)) {
			/* Trams may only reverse on a tile if it contains at least the straight
			 * trackbits or when it is a valid turning tile (i.e. one roadbit) */
			RoadBits rb = GetAnyRoadBits(tile, RoadTramType::Tram);
			RoadBits straight = AxisToRoadBits(DiagDirToAxis(enterdir));
			reverse = rb.All(straight) ||
			          rb == DiagDirToRoadBits(enterdir);
		}
		if (reverse) {
			v->reverse_ctr = 0;
			if (v->tile != tile) {
				return FilterRedSignal(_road_reverse_table[enterdir]);
			}
		}
	}

	if (v->dest_tile == INVALID_TILE) {
		/* We've got no destination, pick a random track */
		return FilterRedSignal(ts.trackdirs.GetNthSetBit(RandomRange(ts.trackdirs.Count())).value());
	}

	/* Only one track to choose between? */
	if (ts.trackdirs.Count() == 1) {
		if (!v->path.empty() && v->path.back().tile == tile) {
			/* Vehicle expected a choice here, invalidate its path. */
			v->path.clear();
		}
		return FilterRedSignal(ts.trackdirs.GetNthSetBit(0).value());
	}

	/* Attempt to follow cached path. */
	if (!v->path.empty()) {
		if (v->path.back().tile != tile) {
			/* Vehicle didn't expect a choice here, invalidate its path. */
			v->path.clear();
		} else {
			Trackdir trackdir = v->path.back().trackdir;

			if (ts.trackdirs.Test(trackdir)) {
				v->path.pop_back();
				return FilterRedSignal(trackdir);
			}

			/* Vehicle expected a choice which is no longer available. */
			v->path.clear();
		}
	}

	Trackdir best_track = YapfRoadVehicleChooseTrack(v, tile, enterdir, ts.trackdirs, path_found, v->path);

	v->HandlePathfindingResult(path_found);

	return FilterRedSignal(best_track);
}

struct RoadDriveEntry {
	uint8_t x, y;
};

#include "table/roadveh_movement.h"

bool RoadVehLeaveDepot(RoadVehicle *v, bool first)
{
	/* Don't leave unless v and following wagons are in the depot. */
	for (const RoadVehicle *u = v; u != nullptr; u = u->Next()) {
		if (u->state != RVSB_IN_DEPOT || u->tile != v->tile) return false;
	}

	DiagDirection dir = GetRoadDepotDirection(v->tile);
	v->direction = DiagDirToDir(dir);

	Trackdir tdir = DiagDirToDiagTrackdir(dir);
	const RoadDriveEntry *rdp = _road_drive_data[GetRoadTramType(v->roadtype)][(to_underlying(_settings_game.vehicle.road_side) << RVS_DRIVE_SIDE) + to_underlying(tdir)];

	int x = TileX(v->tile) * TILE_SIZE + (rdp[RVC_DEPOT_START_FRAME].x & 0xF);
	int y = TileY(v->tile) * TILE_SIZE + (rdp[RVC_DEPOT_START_FRAME].y & 0xF);

	if (first) {
		/* We are leaving a depot, but have to go to the exact same one; re-enter */
		if (v->current_order.IsType(OT_GOTO_DEPOT) && v->tile == v->dest_tile) {
			VehicleEnterDepot(v);
			return true;
		}

		if (RoadVehFindCloseTo(v, x, y, v->direction, false) != nullptr) return true;

		VehicleServiceInDepot(v);
		v->LeaveUnbunchingDepot();

		StartRoadVehSound(v);

		/* Vehicle is about to leave a depot */
		v->cur_speed = 0;
	}

	v->vehstatus.Reset(VehState::Hidden);
	v->state = to_underlying(tdir);
	v->frame = RVC_DEPOT_START_FRAME;

	v->x_pos = x;
	v->y_pos = y;
	v->UpdatePosition();
	v->UpdateInclination(true, true);

	InvalidateWindowData(WindowClass::VehicleDepot, v->tile);

	return true;
}

static Trackdir FollowPreviousRoadVehicle(const RoadVehicle *v, const RoadVehicle *prev, TileIndex tile, DiagDirection entry_dir, bool already_reversed)
{
	if (prev->tile == v->tile && !already_reversed) {
		/* If the previous vehicle is on the same tile as this vehicle is
		 * then it must have reversed. */
		return _road_reverse_table[entry_dir];
	}

	uint8_t prev_state = prev->state;
	Trackdir dir;

	if (prev_state == RVSB_WORMHOLE || prev_state == RVSB_IN_DEPOT) {
		DiagDirection diag_dir = DiagDirection::Invalid;

		if (IsTileType(tile, TileType::TunnelBridge)) {
			diag_dir = GetTunnelBridgeDirection(tile);
		} else if (IsRoadDepotTile(tile)) {
			diag_dir = ReverseDiagDir(GetRoadDepotDirection(tile));
		}

		if (diag_dir == DiagDirection::Invalid) return Trackdir::Invalid;
		dir = DiagDirToDiagTrackdir(diag_dir);
	} else {
		if (already_reversed && (prev->tile != tile || (static_cast<Trackdir>(prev_state) < Trackdir::End && IsReversingRoadTrackdir(static_cast<Trackdir>(prev_state))))) {
			/*
			 * The vehicle has reversed, but did not go straight back.
			 * It immediately turn onto another tile. This means that
			 * the roadstate of the previous vehicle cannot be used
			 * as the direction we have to go with this vehicle.
			 *
			 * Next table is build in the following way:
			 *  - first row for when the vehicle in front went to the northern or
			 *    western tile, second for southern and eastern.
			 *  - columns represent the entry direction.
			 *  - cell values are determined by the Trackdir one has to take from
			 *    the entry dir (column) to the tile in north or south by only
			 *    going over the trackdirs used for turning 90 degrees, i.e.
			 *    TRACKDIR_{UPPER,RIGHT,LOWER,LEFT}_{N,E,S,W}.
			 */
			bool north;
			if (prev->tile != tile) {
				north = prev->tile < tile;
			} else {
				north = static_cast<Trackdir>(prev_state) == Trackdir::RvRev_NW || static_cast<Trackdir>(prev_state) == Trackdir::RvRev_NE;
			}
			static const DiagDirectionIndexArray<Trackdir> reversed_turn_lookup[2] = {
				{ Trackdir::Upper_W, Trackdir::Right_N, Trackdir::Left_N,  Trackdir::Upper_E },
				{ Trackdir::Right_S, Trackdir::Lower_W, Trackdir::Lower_E, Trackdir::Left_S  }};
			dir = reversed_turn_lookup[north ? 0 : 1][ReverseDiagDir(entry_dir)];
		} else if (HasBit(prev_state, RVS_IN_DT_ROAD_STOP)) {
			dir = static_cast<Trackdir>(prev_state & RVSB_ROAD_STOP_TRACKDIR_MASK);
		} else if (static_cast<Trackdir>(prev_state) < Trackdir::End) {
			dir = static_cast<Trackdir>(prev_state);
		} else {
			return Trackdir::Invalid;
		}
	}

	/* Do some sanity checking. */
	static const RoadBits required_roadbits[] = {
		ROAD_X,
		ROAD_Y,
		{RoadBit::NW, RoadBit::NE},
		{RoadBit::SW, RoadBit::SE},
		{RoadBit::NW, RoadBit::SW},
		{RoadBit::NE, RoadBit::SE},
		ROAD_X,
		ROAD_Y,
	};
	RoadBits required = required_roadbits[to_underlying(dir) & 0x07];

	if (!required.Any(GetAnyRoadBits(tile, GetRoadTramType(v->roadtype), true))) {
		dir = Trackdir::Invalid;
	}

	return dir;
}

/**
 * Can a tram track build without destruction on the given tile?
 * @param c the company that would be building the tram tracks
 * @param t the tile to build on.
 * @param rt the tram type to build.
 * @param r the road bits needed.
 * @return true when a track track can be build on 't'
 */
static bool CanBuildTramTrackOnTile(CompanyID c, TileIndex t, RoadType rt, RoadBits r)
{
	/* The 'current' company is not necessarily the owner of the vehicle. */
	AutoRestoreBackup cur_company(_current_company, c);
	return Command<Commands::BuildRoad>::Do(DoCommandFlag::NoWater, t, r, rt, {}, TownID::Invalid()).Succeeded();
}

/* Callbacks of the Rust controller (vehicle/road_controller.rs). */

static RoadVehicle *RV(void *v) { return static_cast<RoadVehicle *>(v); }

static void *RvFindCloseTo(void *v, int32_t x, int32_t y, uint8_t dir)
{
	return RoadVehFindCloseTo(RV(v), x, y, static_cast<Direction>(dir));
}

static uint16_t RvFirstCurSpeed(void *u) { return RV(u)->First()->cur_speed; }

static void RvBlockedInFront(void *vp, void *up)
{
	RoadVehicle *v = RV(vp);
	RoadVehicle *u = RV(up)->First();
	/* There is a vehicle in front overtake it if possible */
	if (v->overtaking == 0) RoadVehCheckOvertake(v, u);
	if (v->overtaking == 0) v->cur_speed = u->cur_speed;

	/* In case an RV is stopped in a road stop, why not try to load? */
	if (v->cur_speed == 0 && IsInsideMM(v->state, RVSB_IN_DT_ROAD_STOP, RVSB_IN_DT_ROAD_STOP_END) &&
			v->current_order.ShouldStopAtStation(v, GetStationIndex(v->tile)) &&
			v->owner == GetTileOwner(v->tile) && !v->current_order.IsType(OT_LEAVESTATION) &&
			GetRoadStopType(v->tile) == (v->IsBus() ? RoadStopType::Bus : RoadStopType::Truck)) {
		Station *st = Station::GetByTile(v->tile);
		v->last_station_visited = st->index;
		RoadVehArrivesAt(v, st);
		v->BeginLoading();
		TriggerRoadStopRandomisation(st, v->tile, StationRandomTrigger::VehicleArrives);
		TriggerRoadStopAnimation(st, v->tile, StationAnimationTrigger::VehicleArrives);
	}
}

static uint8_t RvEnterTile(void *v, uint32_t tile, int32_t x, int32_t y) { return VehicleEnterTile(RV(v), TileIndex{tile}, x, y).base(); }
static void RvUpdatePosition(void *v) { RV(v)->UpdatePosition(); }
static int32_t RvUpdateInclination(void *v, bool new_tile, bool update_delta) { return RV(v)->UpdateInclination(new_tile, update_delta); }

static void RvUpdateViewport(void *v, bool full)
{
	if (full) {
		RV(v)->UpdateViewport(true, true);
	} else {
		RV(v)->Vehicle::UpdateViewport(true);
	}
}

static bool RvIsHidden(void *v) { return RV(v)->vehstatus.Test(VehState::Hidden); }
static void RvZPosAffectSpeed(void *v, int32_t old_z) { RoadZPosAffectSpeed(RV(v), old_z); }
static uint8_t RvFindPath(void *v, uint32_t tile, uint8_t enterdir) { return to_underlying(RoadFindPathToDest(RV(v), TileIndex{tile}, static_cast<DiagDirection>(enterdir))); }

static uint8_t RvFollowPrevious(void *v, void *prev, uint32_t tile, uint8_t enterdir, bool already_reversed)
{
	return to_underlying(FollowPreviousRoadVehicle(RV(v), RV(prev), TileIndex{tile}, static_cast<DiagDirection>(enterdir), already_reversed));
}

static bool RvHasCompatibleRoad(void *v, uint32_t tile) { return HasTileAnyRoadType(TileIndex{tile}, RV(v)->compatible_roadtypes); }

static uint8_t RvTramReverse(void *vp, uint32_t t, uint8_t d)
{
	RoadVehicle *v = RV(vp);
	TileIndex tile{t};
	/* Determine the road bits the tram needs to be able to turn around using the 'big' corner loop. */
	RoadBit needed;
	switch (static_cast<Trackdir>(d)) {
		default: NOT_REACHED();
		case Trackdir::RvRev_NE: needed = RoadBit::SW; break;
		case Trackdir::RvRev_SE: needed = RoadBit::NW; break;
		case Trackdir::RvRev_SW: needed = RoadBit::NE; break;
		case Trackdir::RvRev_NW: needed = RoadBit::SE; break;
	}
	if ((v->Previous() != nullptr && v->Previous()->tile == tile) ||
			(v->IsFrontEngine() && IsNormalRoadTile(tile) && !HasRoadWorks(tile) &&
				HasTileAnyRoadType(tile, v->compatible_roadtypes) &&
				GetRoadBits(tile, RoadTramType::Tram).Test(needed))) {
		/* Take the 'big' corner: the previous part is already on the next tile, or the front can drive over it. */
		return RTTD_TRAM_REVERSE_BIG;
	}
	if (!v->IsFrontEngine() || !CanBuildTramTrackOnTile(v->owner, tile, v->roadtype, needed) || GetAnyRoadBits(v->tile, RoadTramType::Tram, false).Reset(needed).Any()) {
		/* Take the 'small' corner at the end of the tram track. */
		return RTTD_TRAM_REVERSE_SMALL;
	}
	/* The company can build on the next tile, so wait till they do. */
	return RTTD_TRAM_REVERSE_WAIT;
}

static bool RvOneWayRoad(uint32_t t) { TileIndex tile{t}; return IsNormalRoadTile(tile) && GetDisallowedRoadDirections(tile).Any(); }
static void RvPushPath(void *v, uint8_t dir, uint32_t tile) { RV(v)->path.emplace_back(static_cast<Trackdir>(dir), TileIndex{tile}); }

static int32_t RvRoadStopTransition(void *vp, uint32_t t, uint8_t d)
{
	RoadVehicle *v = RV(vp);
	TileIndex tile{t};
	Trackdir dir = static_cast<Trackdir>(d);
	if (IsReversingRoadTrackdir(dir) && IsInsideMM(v->state, RVSB_IN_ROAD_STOP, RVSB_IN_ROAD_STOP_END)) {
		/* New direction is trying to turn vehicle around. We can't turn at the exit of a road stop so wait. */
		return -1;
	}
	/* Continuing a drive-through stop on its next tile keeps the reservation and state, so vehicles on the edge
	 * of two road stops can load; otherwise leave the stop. */
	if (IsDriveThroughStopTile(v->tile) && RoadStop::IsDriveThroughRoadStopContinuation(v->tile, tile) && v->tile != tile) {
		return v->state;
	}
	if (IsStationRoadStop(v->tile)) RoadStop::GetByTile(v->tile, GetRoadStopType(v->tile))->Leave(v);
	return d;
}

static void RvChangedTile(void *vp, uint32_t old)
{
	RoadVehicle *v = RV(vp);
	RoadTramType rtt = GetRoadTramType(v->roadtype);
	if (GetRoadType(TileIndex{old}, rtt) != GetRoadType(v->tile, rtt)) {
		if (v->IsFrontEngine()) RoadVehUpdateCache(v);
		v->First()->CargoChanged();
	}
}

static bool RvTramSingleBit(void *vp)
{
	RoadVehicle *v = RV(vp);
	return !IsRoadDepotTile(v->tile) && GetAnyRoadBits(v->tile, RoadTramType::Tram, true).Count() == 1;
}

static void RvDepotReleaseNext(void *vp)
{
	RoadVehicle *v = RV(vp);
	if (v->Next() != nullptr && IsRoadDepotTile(v->tile)) {
		if (v->frame == v->gcache.cached_veh_length + RVC_DEPOT_START_FRAME) RoadVehLeaveDepot(v->Next(), false);
	}
}

static int32_t RvAtStop(void *vp, int32_t x, int32_t y)
{
	RoadVehicle *v = RV(vp);
	/* At the stop position of a bay, or of a drive-through stop of the destination with the right stop type. */
	if (!v->IsFrontEngine() || !((IsInsideMM(v->state, RVSB_IN_ROAD_STOP, RVSB_IN_ROAD_STOP_END) &&
			_road_stop_stop_frame[v->state - RVSB_IN_ROAD_STOP + (to_underlying(_settings_game.vehicle.road_side) << RVS_DRIVE_SIDE)] == v->frame) ||
			(IsInsideMM(v->state, RVSB_IN_DT_ROAD_STOP, RVSB_IN_DT_ROAD_STOP_END) &&
			v->current_order.ShouldStopAtStation(v, GetStationIndex(v->tile)) &&
			v->owner == GetTileOwner(v->tile) &&
			GetRoadStopType(v->tile) == (v->IsBus() ? RoadStopType::Bus : RoadStopType::Truck) &&
			v->frame == RVC_DRIVE_THROUGH_STOP_FRAME))) {
		return RTTD_AT_STOP_CONTINUE;
	}

	RoadStop *rs = RoadStop::GetByTile(v->tile, GetRoadStopType(v->tile));
	Station *st = Station::GetByTile(v->tile);

	/* If loading/unloading it has already been handled, so the vehicle has just arrived or is ready to leave. */
	if (!HasBit(v->state, RVS_ENTERED_STOP)) {
		/* Vehicle has arrived at a bay in a road stop */
		if (IsDriveThroughStopTile(v->tile)) {
			TileIndex next_tile = TileAddByDir(v->tile, v->direction);

			/* Check if next inline bay is free and has compatible road. */
			if (RoadStop::IsDriveThroughRoadStopContinuation(v->tile, next_tile) && HasTileAnyRoadType(next_tile, v->compatible_roadtypes)) {
				v->frame++;
				v->x_pos = x;
				v->y_pos = y;
				v->UpdatePosition();
				RoadZPosAffectSpeed(v, v->UpdateInclination(true, false));
				return RTTD_AT_STOP_MOVED;
			}
		}

		rs->SetEntranceBusy(false);
		SetBit(v->state, RVS_ENTERED_STOP);

		v->last_station_visited = st->index;

		if (IsDriveThroughStopTile(v->tile) || (v->current_order.IsType(OT_GOTO_STATION) && v->current_order.GetDestination() == st->index)) {
			RoadVehArrivesAt(v, st);
			v->BeginLoading();
			TriggerRoadStopRandomisation(st, v->tile, StationRandomTrigger::VehicleArrives);
			TriggerRoadStopAnimation(st, v->tile, StationAnimationTrigger::VehicleArrives);
			return RTTD_AT_STOP_STOP;
		}
	} else {
		/* Vehicle is ready to leave a bay in a road stop */
		if (rs->IsEntranceBusy()) {
			/* Road stop entrance is busy, so wait as there is nowhere else to go */
			v->cur_speed = 0;
			return RTTD_AT_STOP_STOP;
		}
		if (v->current_order.IsType(OT_LEAVESTATION)) v->current_order.Free();
	}

	if (IsBayRoadStopTile(v->tile)) rs->SetEntranceBusy(true);

	StartRoadVehSound(v);
	SetWindowWidgetDirty(WindowClass::VehicleView, v->index, WID_VV_START_STOP);
	return RTTD_AT_STOP_CONTINUE;
}

static void RvLeaveStationDriveThrough(void *vp)
{
	RoadVehicle *v = RV(vp);
	if (v->current_order.IsType(OT_LEAVESTATION) && IsDriveThroughStopTile(v->tile)) v->current_order.Free();
}

[[noreturn]] static void RvDisconnected(void *) { FatalError("Disconnecting road vehicle."); }

static int32_t RvUpdateSpeed(void *v) { return RV(v)->UpdateSpeed(); }
static void *RvNext(void *v) { return RV(v)->Next(); }
static RttdVehicleMotion *RvMotion(void *v) { return RV(v); }
static RttdRoadVehicleMotion *RvRoadMotion(void *v) { return RV(v); }

static RttdRoadParams RvParams(void *vp)
{
	const RoadVehicle *v = RV(vp);
	RttdRoadParams p;
	p.front = v->IsFrontEngine();
	p.tram = RoadTypeIsTram(v->roadtype);
	p.road_side = to_underlying(_settings_game.vehicle.road_side);
	p.original_acceleration = _settings_game.vehicle.roadveh_acceleration_model == AccelerationModel::Original;
	return p;
}

static bool RvCheckTrainCrash(void *v) { return RoadVehCheckTrainCrash(RV(v)); }

static void RvFinishMove(void *vp)
{
	RoadVehicle *v = RV(vp);
	v->SetLastSpeed();
	for (RoadVehicle *u = v; u != nullptr; u = u->Next()) {
		if (u->vehstatus.Test(VehState::Hidden)) continue;
		u->UpdateViewport(false, false);
	}
}

static void RvStepTo(void *vp, bool new_tile)
{
	RoadVehicle *v = RV(vp);
	v->UpdatePosition();
	RoadZPosAffectSpeed(v, v->UpdateInclination(new_tile, true));
}

static const RttdRoadHost _road_host = {
	{reinterpret_cast<const void * const *>(_road_drive_data[RoadTramType::Road]), reinterpret_cast<const void * const *>(_road_drive_data[RoadTramType::Tram])},
	RvFindCloseTo, RvFirstCurSpeed, RvBlockedInFront, RvEnterTile, RvUpdatePosition, RvUpdateInclination, RvUpdateViewport,
	RvIsHidden, RvZPosAffectSpeed, RvFindPath, RvFollowPrevious, RvHasCompatibleRoad, RvTramReverse, RvOneWayRoad, RvPushPath,
	RvRoadStopTransition, RvChangedTile, RvTramSingleBit, RvDepotReleaseNext, RvAtStop, RvLeaveStationDriveThrough, RvDisconnected,
	RvUpdateSpeed, RvNext, RvMotion, RvRoadMotion, RvParams, RvCheckTrainCrash, RvFinishMove, RvStepTo,
	BaseOffset<RoadVehicle, RttdVehicleMotion>(), BaseOffset<RoadVehicle, RttdRoadVehicleMotion>(),
};

bool IndividualRoadVehicleController(RoadVehicle *v, const RoadVehicle *prev)
{
	return rttd_roadveh_individual_controller(&_road_host, v, const_cast<RoadVehicle *>(prev),
			static_cast<RttdVehicleMotion *>(v), static_cast<RttdRoadVehicleMotion *>(v), RvParams(v));
}

static bool RoadVehController(RoadVehicle *v)
{
	/* decrease counters */
	v->current_order_time++;
	if (v->reverse_ctr != 0) v->reverse_ctr--;

	/* handle crashed */
	if (v->vehstatus.Test(VehState::Crashed) || RoadVehCheckTrainCrash(v)) {
		return RoadVehIsCrashed(v);
	}

	/* road vehicle has broken down? */
	if (v->HandleBreakdown()) return true;
	if (v->vehstatus.Test(VehState::Stopped)) {
		v->SetLastSpeed();
		return true;
	}

	ProcessOrders(v);
	v->HandleLoading();

	if (v->current_order.IsType(OT_LOADING)) return true;

	if (v->IsInDepot()) {
		/* Check if we should wait here for unbunching. */
		if (v->IsWaitingForUnbunching()) return true;
		if (RoadVehLeaveDepot(v, true)) return true;
	}

	v->ShowVisualEffect();

	/* Advance all parts as far as the speed allows (vehicle/road_controller.rs). */
	rttd_roadveh_advance(&_road_host, v);

	return true;
}

Money RoadVehicle::GetRunningCost() const
{
	const Engine *e = this->GetEngine();
	if (e->VehInfo<RoadVehicleInfo>().running_cost_class == Price::Invalid) return 0;

	uint cost_factor = GetVehicleProperty(this, PROP_ROADVEH_RUNNING_COST_FACTOR, e->VehInfo<RoadVehicleInfo>().running_cost);
	if (cost_factor == 0) return 0;

	return GetPrice(e->VehInfo<RoadVehicleInfo>().running_cost_class, cost_factor, e->GetGRF());
}

bool RoadVehicle::Tick()
{
	PerformanceAccumulator framerate(PerformanceElement::GameLoopRoadVehicles);

	this->tick_counter++;

	if (this->IsFrontEngine()) {
		if (!this->vehstatus.Test(VehState::Stopped)) this->running_ticks++;
		return RoadVehController(this);
	}

	return true;
}

void RoadVehicle::SetDestTile(TileIndex tile)
{
	if (tile == this->dest_tile) return;
	this->path.clear();
	this->dest_tile = tile;
}

static void CheckIfRoadVehNeedsService(RoadVehicle *v)
{
	/* If we already got a slot at a stop, use that FIRST, and go to a depot later */
	if (Company::Get(v->owner)->settings.vehicle.servint_roadveh == 0 || !v->NeedsAutomaticServicing()) return;
	if (v->IsChainInDepot()) {
		VehicleServiceInDepot(v);
		return;
	}

	uint max_penalty = _settings_game.pf.yapf.maximum_go_to_depot_penalty;

	FindDepotData rfdd = FindClosestRoadDepot(v, max_penalty);
	/* Only go to the depot if it is not too far out of our way. */
	if (rfdd.best_length == UINT_MAX || rfdd.best_length > max_penalty) {
		if (v->current_order.IsType(OT_GOTO_DEPOT)) {
			/* If we were already heading for a depot but it has
			 * suddenly moved farther away, we continue our normal
			 * schedule? */
			v->current_order.MakeDummy();
			SetWindowWidgetDirty(WindowClass::VehicleView, v->index, WID_VV_START_STOP);
		}
		return;
	}

	DepotID depot = GetDepotIndex(rfdd.tile);

	if (v->current_order.IsType(OT_GOTO_DEPOT) &&
			v->current_order.GetNonStopType().Test(OrderNonStopFlag::NonStop) &&
			!Chance16(1, 20)) {
		return;
	}

	v->gv_flags.Set(GroundVehicleFlag::SuppressImplicitOrders);
	v->current_order.MakeGoToDepot(depot, OrderDepotTypeFlag::Service);
	v->SetDestTile(rfdd.tile);
	SetWindowWidgetDirty(WindowClass::VehicleView, v->index, WID_VV_START_STOP);
}

/** Calender day handler */
void RoadVehicle::OnNewCalendarDay()
{
	if (!this->IsFrontEngine()) return;
	AgeVehicle(this);
}

/** Economy day handler. */
void RoadVehicle::OnNewEconomyDay()
{
	if (!this->IsFrontEngine()) return;
	EconomyAgeVehicle(this);

	if ((++this->day_counter & 7) == 0) DecreaseVehicleValue(this);
	if (this->blocked_ctr == 0) CheckVehicleBreakdown(this);

	CheckIfRoadVehNeedsService(this);

	CheckOrders(this);

	if (this->running_ticks == 0) return;

	CommandCost cost(ExpensesType::RoadVehRun, this->GetRunningCost() * this->running_ticks / (CalendarTime::DAYS_IN_YEAR * Ticks::DAY_TICKS));

	this->profit_this_year -= cost.GetCost();
	this->running_ticks = 0;

	SubtractMoneyFromCompanyFract(this->owner, cost);

	SetWindowDirty(WindowClass::VehicleDetails, this->index);
	SetWindowClassesDirty(WindowClass::RoadVehicleList);
}

Trackdir RoadVehicle::GetVehicleTrackdir() const
{
	if (this->vehstatus.Test(VehState::Crashed)) return Trackdir::Invalid;

	if (this->IsInDepot()) {
		/* We'll assume the road vehicle is facing outwards */
		return DiagDirToDiagTrackdir(GetRoadDepotDirection(this->tile));
	}

	if (IsBayRoadStopTile(this->tile)) {
		/* We'll assume the road vehicle is facing outwards */
		return DiagDirToDiagTrackdir(GetBayRoadStopDir(this->tile)); // Road vehicle in a station
	}

	/* Drive through road stops / wormholes (tunnels) */
	if (this->state > RVSB_TRACKDIR_MASK) return DiagDirToDiagTrackdir(DirToDiagDir(this->direction));

	/* If vehicle's state is a valid track direction (vehicle is not turning around) return it,
	 * otherwise transform it into a valid track direction */
	return static_cast<Trackdir>(IsReversingRoadTrackdir(static_cast<Trackdir>(this->state)) ? (this->state - 6) : this->state);
}

uint16_t RoadVehicle::GetMaxWeight() const
{
	uint16_t weight = CargoSpec::Get(this->cargo_type)->WeightOfNUnits(this->GetEngine()->DetermineCapacity(this));

	/* Vehicle weight is not added for articulated parts. */
	if (!this->IsArticulatedPart()) {
		/* Road vehicle weight is in units of 1/4 t. */
		weight += GetVehicleProperty(this, PROP_ROADVEH_WEIGHT, RoadVehInfo(this->engine_type)->weight) / 4;
	}

	return weight;
}
