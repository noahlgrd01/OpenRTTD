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

/** Vehicle seen by the road vehicle blocking search (vehicle::road::Candidate). */
struct RttdRoadVehCandidate {
	int32_t x_pos; ///< X position.
	int32_t y_pos; ///< Y position.
	int32_t z_pos; ///< Z position.
	uint32_t index; ///< VehicleID.
	uint32_t first; ///< VehicleID of the first vehicle of the chain.
	uint8_t direction; ///< Direction.
	bool is_road; ///< A road vehicle.
	bool in_depot; ///< Vehicle::IsInDepot().
};

/** Searching vehicle of the road vehicle blocking search (vehicle::road::Query). */
struct RttdRoadVehQuery {
	int32_t x; ///< X position to move to.
	int32_t y; ///< Y position to move to.
	int32_t z_pos; ///< Z position of the searching vehicle.
	uint32_t first; ///< VehicleID of the first vehicle of the searching chain.
	uint8_t direction; ///< Direction to move in.
};

/** One part of a road vehicle for its current maximum speed (vehicle::road::SpeedPart). */
struct RttdRoadVehSpeedPart {
	uint8_t direction; ///< Direction.
	bool on_bridge; ///< Visible on the middle part of a bridge.
	int32_t bridge_speed; ///< Twice the bridge speed when on_bridge.
};

extern "C" {
	void rttd_airport_rotate_moving_data(const struct AirportMovingData *orig, uint8_t rotation, uint32_t num_tiles_x, uint32_t num_tiles_y, struct AirportMovingData *out);
	uint8_t rttd_vehicle_direction_towards(int32_t x_pos, int32_t y_pos, uint8_t moving_dir, int32_t x, int32_t y);
	uint32_t rttd_aircraft_speed_limit(uint16_t flags, bool *hard_limit);
	int32_t rttd_aircraft_landing_z(int32_t z, int32_t airport_z, uint32_t dist);
	int32_t rttd_aircraft_brake_z(int32_t z, int32_t airport_z);
	int32_t rttd_aircraft_step_towards(int32_t pos, int32_t target);
	intptr_t rttd_roadveh_find_blocking(const RttdRoadVehQuery *q, const RttdRoadVehCandidate *candidates, size_t count);
	uint8_t rttd_roadveh_new_direction(int32_t x_pos, int32_t y_pos, uint8_t direction, int32_t x, int32_t y);
	uint8_t rttd_roadveh_sliding_direction(int32_t x_pos, int32_t y_pos, uint8_t direction, int32_t x, int32_t y);
	void rttd_roadveh_delta_xy(uint8_t direction, uint8_t cached_veh_length, struct SpriteBounds *out);
	int32_t rttd_roadveh_current_max_speed(uint16_t cached_max_track_speed, bool realistic, uint8_t front_state, const RttdRoadVehSpeedPart *parts, size_t count, uint16_t order_max_speed);
	uint16_t rttd_roadveh_z_pos_affect_speed(uint16_t cur_speed, uint16_t cached_max_track_speed, int32_t old_z, int32_t z_pos, bool original);

	int32_t rttd_aircraft_tile_height_below(const RttdFlyingVehicle *v);
	void rttd_aircraft_flight_level_bounds(const RttdFlyingVehicle *v, int32_t *min_level, int32_t *max_level);
	int32_t rttd_aircraft_hold_max_altitude(const RttdFlyingVehicle *v);
	int32_t rttd_aircraft_flight_level(RttdFlyingVehicle *v, bool takeoff);
	int32_t rttd_ground_acceleration(const RttdAccelerationInput *input);
	uint32_t rttd_ground_update_speed(RttdSpeedState *state, uint32_t accel, int32_t min_speed, int32_t max_speed);
	int32_t rttd_aircraft_update_speed(RttdSpeedState *state, const RttdAircraftSpeedInput *input);
}

#endif /* RTTD_VEHICLE_H */
