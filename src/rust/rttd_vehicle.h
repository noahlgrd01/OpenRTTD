/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file rttd_vehicle.h C ABI of the vehicle code of the Rust crate (rust/openrttd/src/vehicle). */

#ifndef RTTD_VEHICLE_H
#define RTTD_VEHICLE_H

/** Inputs of GroundVehicle::GetAcceleration (vehicle::physics::AccelerationInput). */
struct RttdAccelerationInput {
	int64_t speed; ///< Current speed [km/h-ish].
	int64_t mass; ///< Weight of the consist [t].
	int64_t power; ///< Power of the consist [hp].
	int64_t axle_resistance; ///< Static resistance of the axles.
	int64_t rolling_friction; ///< Rolling friction coefficient.
	int64_t air_drag_area; ///< Air drag area.
	int64_t air_drag; ///< Air drag coefficient.
	int64_t slope_resistance; ///< Slope resistance of the parts going up minus those going down.
	int32_t max_te; ///< Maximum tractive effort [N].
	bool maglev; ///< Maglev acceleration model.
	bool accelerating; ///< Accelerating rather than braking.
};

/** Speed state of a vehicle (vehicle::physics::SpeedState). */
struct RttdSpeedState {
	uint16_t cur_speed; ///< Current speed.
	uint8_t subspeed; ///< Fractional speed.
	uint8_t progress; ///< Progress towards the next movement step.
};

/** Inputs of UpdateAircraftSpeed (vehicle::physics::AircraftSpeedInput). */
struct RttdAircraftSpeedInput {
	uint32_t acceleration; ///< Acceleration of the aircraft.
	uint32_t speed_limit; ///< Speed limit before the plane speed factor.
	bool hard_limit; ///< Enforce the limit directly.
	bool broken; ///< The aircraft is broken down.
	bool diagonal; ///< The moving direction is diagonal.
	uint32_t plane_speed; ///< Plane speed factor setting.
	uint32_t cached_max_speed; ///< Maximum speed of the aircraft.
};

/** Position and type data of a flying vehicle (vehicle::aircraft::FlyingVehicle). */
struct RttdFlyingVehicle {
	int32_t x_pos; ///< X position.
	int32_t y_pos; ///< Y position.
	int32_t z_pos; ///< Z position.
	uint8_t direction; ///< Direction.
	bool helicopter; ///< An aircraft of subtype helicopter.
	uint8_t flags; ///< VehicleAirFlags storage.
	uint16_t cached_max_speed; ///< Maximum speed.
};

extern "C" {
	int32_t rttd_aircraft_tile_height_below(const RttdFlyingVehicle *v);
	void rttd_aircraft_flight_level_bounds(const RttdFlyingVehicle *v, int32_t *min_level, int32_t *max_level);
	int32_t rttd_aircraft_hold_max_altitude(const RttdFlyingVehicle *v);
	int32_t rttd_aircraft_flight_level(RttdFlyingVehicle *v, bool takeoff);
	int32_t rttd_ground_acceleration(const RttdAccelerationInput *input);
	uint32_t rttd_ground_update_speed(RttdSpeedState *state, uint32_t accel, int32_t min_speed, int32_t max_speed);
	int32_t rttd_aircraft_update_speed(RttdSpeedState *state, const RttdAircraftSpeedInput *input);
}

#endif /* RTTD_VEHICLE_H */
