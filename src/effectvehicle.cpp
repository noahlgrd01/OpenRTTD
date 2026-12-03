/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file effectvehicle.cpp Implementation of everything generic to vehicles. */

#include "stdafx.h"
#include "rust/rttd_ffi.h"
#include "landscape.h"
#include "core/random_func.hpp"
#include "industry_map.h"
#include "sound_func.h"
#include "animated_tile_func.h"
#include "effectvehicle_func.h"
#include "effectvehicle_base.h"

#include "safeguards.h"


/* The initialisation and the ticks of the effect vehicles are in Rust: rust/openrttd/src/vehicle/effect.rs. */
static_assert(SPR_BULLDOZER_NE == 1416 && SPR_SMOKE_0 == 2040 && SPR_SMOKE_4 == 2044);
static_assert(SPR_DIESEL_SMOKE_0 == 3073 && SPR_DIESEL_SMOKE_5 == 3078 && SPR_STEAM_SMOKE_0 == 3079 && SPR_STEAM_SMOKE_4 == 3083);
static_assert(SPR_ELECTRIC_SPARK_0 == 3084 && SPR_ELECTRIC_SPARK_5 == 3089 && SPR_CHIMNEY_SMOKE_0 == 3701 && SPR_CHIMNEY_SMOKE_7 == 3708);
static_assert(SPR_EXPLOSION_LARGE_0 == 3709 && SPR_EXPLOSION_LARGE_F == 3724 && SPR_EXPLOSION_SMALL_0 == 3725 && SPR_EXPLOSION_SMALL_B == 3736);
static_assert(SPR_BREAKDOWN_SMOKE_0 == 3737 && SPR_BREAKDOWN_SMOKE_3 == 3740);
static_assert(SPR_BUBBLE_0 == 4748 && SPR_BUBBLE_GENERATE_0 == 4751 && SPR_BUBBLE_GENERATE_3 == 4754);
static_assert(EV_COPPER_MINE_SMOKE == 11 && EV_BUBBLE == 9);

/**
 * The view of an effect vehicle for Rust.
 * @param v The effect vehicle.
 * @return The view.
 */
static RttdEffectView EffectView(EffectVehicle *v)
{
	return {v, v->subtype, &v->x_pos, &v->y_pos, &v->z_pos, &v->progress, &v->animation_state, &v->animation_substate, &v->spritenum,
			&v->sprite_cache.sprite_seq.seq[0].sprite};
}

static const RttdEffectHost _effect_host{
	[](void *v) { delete static_cast<EffectVehicle *>(v); },
	[](void *v) { static_cast<EffectVehicle *>(v)->UpdatePositionAndViewport(); },
	[](void *v, bool success) {
		if (_settings_client.sound.ambient) SndPlayVehicleFx(success ? SND_31_BUBBLE_GENERATOR_SUCCESS : SND_2F_BUBBLE_GENERATOR_FAIL, static_cast<EffectVehicle *>(v));
	},
	[](uint32_t t) { TileIndex tile{t}; return IsTileType(tile, TileType::Industry) && GetIndustryGfx(tile) == GFX_BUBBLE_CATCHER; },
	[](uint32_t t) { AddAnimatedTile(TileIndex{t}); },
};

/** The transparency options of the effect vehicles. */
static const std::array<TransparencyOption, EV_END> _effect_transparency = {{
	TransparencyOption::Industries, // EV_CHIMNEY_SMOKE
	TransparencyOption::Invalid,    // EV_STEAM_SMOKE
	TransparencyOption::Invalid,    // EV_DIESEL_SMOKE
	TransparencyOption::Invalid,    // EV_ELECTRIC_SPARK
	TransparencyOption::Invalid,    // EV_CRASH_SMOKE
	TransparencyOption::Invalid,    // EV_EXPLOSION_LARGE
	TransparencyOption::Invalid,    // EV_BREAKDOWN_SMOKE
	TransparencyOption::Invalid,    // EV_EXPLOSION_SMALL
	TransparencyOption::Invalid,    // EV_BULLDOZER
	TransparencyOption::Industries, // EV_BUBBLE
	TransparencyOption::Invalid,    // EV_BREAKDOWN_SMOKE_AIRCRAFT
	TransparencyOption::Industries, // EV_COPPER_MINE_SMOKE
}};

/**
 * Create an effect vehicle at a particular location.
 * @param x The x location on the map.
 * @param y The y location on the map.
 * @param z The z location on the map.
 * @param type The type of effect vehicle.
 * @return The effect vehicle.
 */
EffectVehicle *CreateEffectVehicle(int x, int y, int z, EffectVehicleType type)
{
	if (!Vehicle::CanAllocateItem()) return nullptr;

	EffectVehicle *v = EffectVehicle::Create();
	v->subtype = type;
	v->x_pos = x;
	v->y_pos = y;
	v->z_pos = z;
	v->tile = TileIndex{};
	v->UpdateDeltaXY();
	v->vehstatus = VehState::Unclickable;

	/* SpriteSequence::Set, then the sprite of the type. */
	v->sprite_cache.sprite_seq.Set(SPR_SMOKE_0);
	RttdEffectView view = EffectView(v);
	rttd_effect_init(&view, &_random);

	v->UpdatePositionAndViewport();

	return v;
}

/**
 * Create an effect vehicle above a particular location.
 * @param x The x location on the map.
 * @param y The y location on the map.
 * @param z The offset from the ground.
 * @param type The type of effect vehicle.
 * @return The effect vehicle.
 */
EffectVehicle *CreateEffectVehicleAbove(int x, int y, int z, EffectVehicleType type)
{
	int safe_x = Clamp(x, 0, Map::MaxX() * TILE_SIZE);
	int safe_y = Clamp(y, 0, Map::MaxY() * TILE_SIZE);
	return CreateEffectVehicle(x, y, GetSlopePixelZ(safe_x, safe_y) + z, type);
}

/**
 * Create an effect vehicle above a particular vehicle.
 * @param v The vehicle to base the position on.
 * @param x The x offset to the vehicle.
 * @param y The y offset to the vehicle.
 * @param z The z offset to the vehicle.
 * @param type The type of effect vehicle.
 * @return The effect vehicle.
 */
EffectVehicle *CreateEffectVehicleRel(const Vehicle *v, int x, int y, int z, EffectVehicleType type)
{
	return CreateEffectVehicle(v->x_pos + x, v->y_pos + y, v->z_pos + z, type);
}

bool EffectVehicle::Tick()
{
	RttdEffectView view = EffectView(this);
	return rttd_effect_tick(&view, &_effect_host, &_random);
}

void EffectVehicle::UpdateDeltaXY()
{
	this->bounds = {{}, {1, 1, 1}, {}};
}

/**
 * Determines the transparency option affecting the effect.
 * @return Transparency option, or TransparencyOption::Invalid if none.
 */
TransparencyOption EffectVehicle::GetTransparencyOption() const
{
	return _effect_transparency[this->subtype];
}
