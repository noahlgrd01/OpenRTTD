/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file rttd_motion.h Vehicle data shared with the Rust vehicle controllers (rust/openrttd/src/vehicle/motion.rs). */

#ifndef RTTD_MOTION_H
#define RTTD_MOTION_H

#include "../tile_type.h"
#include "../direction_type.h"
#include "../track_type.h"

/**
 * Where a vehicle is and how fast it moves. Vehicle inherits from it, so C++ uses the fields by their usual
 * names while the Rust controllers read and write them in place; layout identical to `VehicleMotion`.
 */
struct RttdVehicleMotion {
	TileIndex tile = INVALID_TILE; ///< Current tile index
	int32_t x_pos = 0; ///< x coordinate.
	int32_t y_pos = 0; ///< y coordinate.
	int32_t z_pos = 0; ///< z coordinate.
	uint16_t cur_speed = 0; ///< current speed
	Direction direction = Direction::Invalid; ///< facing
	uint8_t subspeed = 0; ///< fractional speed
	uint8_t progress = 0; ///< The percentage (if divided by 256) this vehicle already crossed the tile unit.
};

/** The movement state of a road vehicle; RoadVehicle inherits from it. Layout identical to `RoadVehicleMotion`. */
struct RttdRoadVehicleMotion {
	uint16_t blocked_ctr = 0;
	uint16_t crashed_ctr = 0; ///< Animation counter when the vehicle has crashed. @see RoadVehIsCrashed
	uint8_t state = 0; ///< @see RoadVehicleStates
	uint8_t frame = 0;
	uint8_t overtaking = 0; ///< Set to #RVSB_DRIVE_SIDE when overtaking, otherwise 0.
	uint8_t overtaking_ctr = 0; ///< The length of the current overtake attempt.
	uint8_t reverse_ctr = 0;
};

/** The movement state of a train; Train inherits from it. Layout identical to `TrainMotion`. */
struct RttdTrainMotion {
	uint16_t wait_counter = 0; ///< Ticks waiting in front of a signal, ticks being stuck or a counter for forced proceeding through signals.
	TrackBits track{}; ///< On which track the train currently is.
};

/** The movement state of a ship; Ship inherits from it. Layout identical to `ShipMotion`. */
struct RttdShipMotion {
	int16_t rotation_x_pos = 0; ///< NOSAVE: X Position before rotation.
	int16_t rotation_y_pos = 0; ///< NOSAVE: Y Position before rotation.
	TrackBits state{}; ///< The "track" the ship is following.
	Direction rotation = Direction::Invalid; ///< Visible direction.
};

static_assert(sizeof(RttdShipMotion) == 6);

/**
 * Offset of a base class subobject in a derived class, so the Rust controllers reach the shared fields of a
 * vehicle without a call. The pointer is only converted, never dereferenced.
 */
template <class Derived, class Base>
intptr_t BaseOffset()
{
	alignas(Derived) static char probe[sizeof(Derived)];
	Derived *d = reinterpret_cast<Derived *>(probe);
	return reinterpret_cast<char *>(static_cast<Base *>(d)) - probe;
}
static_assert(sizeof(RttdTrainMotion) == 4);
static_assert(sizeof(RttdVehicleMotion) == 24);
static_assert(offsetof(RttdVehicleMotion, tile) == 0 && offsetof(RttdVehicleMotion, x_pos) == 4 && offsetof(RttdVehicleMotion, cur_speed) == 16 && offsetof(RttdVehicleMotion, progress) == 20);
static_assert(offsetof(RttdRoadVehicleMotion, state) == 4 && offsetof(RttdRoadVehicleMotion, reverse_ctr) == 8);
static_assert(sizeof(RttdRoadVehicleMotion) == 10);

#endif /* RTTD_MOTION_H */
