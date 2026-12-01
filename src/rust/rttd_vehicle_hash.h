/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file rttd_vehicle_hash.h The tile location hash of vehicles, owned by Rust (rust/openrttd/src/vehicle/tile_hash.rs). */

#ifndef RTTD_VEHICLE_HASH_H
#define RTTD_VEHICLE_HASH_H

struct RttdVehicleMotion;

static constexpr uint RTTD_TILE_HASH_BITS = 7; ///< Size of the hash: 128 x 128 buckets.
static constexpr uint RTTD_TILE_HASH_MASK = (1U << RTTD_TILE_HASH_BITS) - 1;
static constexpr uint32_t RTTD_HASH_NONE = UINT32_MAX; ///< No vehicle.

/** The links of one vehicle in the hash; layout identical to `tile_hash::Node`. */
struct RttdVehicleHashNode {
	uint32_t next; ///< Next vehicle in the bucket, or #RTTD_HASH_NONE.
	uint32_t prev; ///< Previous vehicle, or (1 << 31) | bucket for the first one.
	uint32_t bucket; ///< The bucket holding the vehicle, or #RTTD_HASH_NONE.
	uint8_t vtype; ///< The VehicleType.
	uint8_t pad[3];
	void *veh; ///< The Vehicle.
	RttdVehicleMotion *motion; ///< Its motion fields.
};

/** The hash; layout identical to `tile_hash::TileHash`. */
struct RttdVehicleTileHash {
	uint32_t heads[1U << (RTTD_TILE_HASH_BITS * 2)]; ///< First vehicle of each bucket, or #RTTD_HASH_NONE.
	RttdVehicleHashNode *nodes; ///< Links by vehicle index.
	uint32_t nodes_len;
	uint32_t nodes_cap;
};

extern "C" {
	extern RttdVehicleTileHash rttd_vehicle_tile_hash;
	void rttd_vehicle_tile_hash_update(uint32_t index, void *veh, RttdVehicleMotion *motion, uint8_t vtype, uint32_t x, uint32_t y, bool remove);
	void rttd_vehicle_tile_hash_reset();
}

#endif /* RTTD_VEHICLE_HASH_H */
