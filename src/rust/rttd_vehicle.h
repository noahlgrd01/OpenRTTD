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

/** State of one loading round of a consist; layout identical to `LoadUnloadState` in station/loading.rs. */
struct RttdLoadUnloadState {
	int32_t new_load_unload_ticks = 0;
	bool dirty_vehicle = false;
	bool dirty_station = false;
	bool completely_emptied = true;
	bool anything_unloaded = false;
	bool anything_loaded = false;
	uint64_t full_load_amount = 0; ///< Cargo types of which the maximum possible amount was loaded.
	uint64_t cargo_not_full = 0;
	uint64_t cargo_full = 0;
	uint64_t reservation_left = 0; ///< Cargo types with reservations left to load.
};

/** Result of unloading one part; layout identical to `UnloadResult`. */
struct RttdUnloadResult {
	uint32_t unloaded;
	bool transferring; ///< Cargo is transferred: the goods entry needs a rating.
	bool still_unloading; ///< Keep VehicleFlag::CargoUnloading.
};

/** Result of loading one part; layout identical to `LoadResult`. */
struct RttdLoadResult {
	uint32_t loaded;
	bool station_emptied; ///< No cargo of this type left at the station.
};

/** Inputs of the end of a loading round; layout identical to `FinishInput`. */
struct RttdLoadUnloadFinishInput {
	int32_t current_order_time;
	int32_t lateness_counter;
	uint16_t timetabled_wait;
	uint8_t vehicle_type;
	bool gradual;
	bool full_load;
	bool full_load_any;
	bool aircraft_passengers_not_full;
	bool length_penalty;
	uint16_t cached_total_length;
	uint32_t platform_length;
};

/** Decisions at the end of a loading round; layout identical to `FinishOutput`. */
struct RttdLoadUnloadFinishOutput {
	int32_t load_unload_ticks;
	bool delete_payment;
	bool stop_loading;
	bool set_finished; ///< Set VehicleFlag::LoadingFinished to finished_loading.
	bool finished_loading;
	bool link_refresh;
	bool completely_emptied;
};

/** One vehicle of a consist as seen by the loading code; layout identical to `ConsistPart` in station/loading.rs. */
struct RttdConsistPart {
	struct RttdVehicleCargoList *cargo;
	uint32_t tile; ///< GetCargoTile().
	int32_t other_multihead; ///< Index of the other head of a multiheaded engine, or -1.
	uint64_t refit_mask;
	uint16_t cargo_cap;
	uint8_t cargo_type;
	uint8_t flags; ///< RTTD_PART_* flags.
};
static constexpr uint8_t RTTD_PART_ARTICULATED = 1 << 0;
static constexpr uint8_t RTTD_PART_HAS_ARTICULATED = 1 << 1;
static constexpr uint8_t RTTD_PART_REAR_DUALHEADED = 1 << 2;
static constexpr uint8_t RTTD_PART_NORMAL_AIRCRAFT = 1 << 3;
static constexpr uint8_t RTTD_PART_AIRCRAFT = 1 << 4;
static constexpr uint8_t RTTD_PART_TRAIN = 1 << 5;
static_assert(sizeof(RttdConsistPart) == 32);

/** Steps of HandleStationRefit done by rttd_loading_refit_step. */
enum class RttdRefitStep : uint8_t { IsEmpty, Prepare, Return, Finalize, FinalizeReserve };

typedef struct RttdStationCargoList *(*RttdStationListFn)(void *ctx, uint8_t cargo);

static_assert(sizeof(RttdLoadUnloadState) == 48);
static_assert(sizeof(RttdUnloadResult) == 8);
static_assert(sizeof(RttdLoadResult) == 8);
static_assert(sizeof(RttdLoadUnloadFinishInput) == 24);
static_assert(sizeof(RttdLoadUnloadFinishOutput) == 12);

/** Per call settings of the road vehicle controller; layout identical to `RoadParams`. */
struct RttdRoadParams {
	bool front;
	bool tram;
	uint8_t road_side;
	bool original_acceleration;
};

/** The C++ side of the Rust road vehicle controller; layout identical to `RoadHost` in vehicle/road_controller.rs. */
struct RttdRoadHost {
	const void * const *drive_data[2];
	void *(*find_close_to)(void *v, int32_t x, int32_t y, uint8_t dir);
	uint16_t (*first_cur_speed)(void *u);
	void (*blocked_in_front)(void *v, void *u);
	uint8_t (*enter_tile)(void *v, uint32_t tile, int32_t x, int32_t y);
	void (*update_position)(void *v);
	int32_t (*update_inclination)(void *v, bool new_tile, bool update_delta);
	void (*update_viewport)(void *v, bool full);
	bool (*is_hidden)(void *v);
	void (*z_pos_affect_speed)(void *v, int32_t old_z);
	uint8_t (*find_path)(void *v, uint32_t tile, uint8_t enterdir);
	uint8_t (*follow_previous)(void *v, void *prev, uint32_t tile, uint8_t enterdir, bool already_reversed);
	bool (*has_compatible_road)(void *v, uint32_t tile);
	uint8_t (*tram_reverse)(void *v, uint32_t tile, uint8_t dir);
	bool (*one_way_road)(uint32_t tile);
	void (*push_path)(void *v, uint8_t dir, uint32_t tile);
	int32_t (*road_stop_transition)(void *v, uint32_t tile, uint8_t dir);
	void (*changed_tile)(void *v, uint32_t old_tile);
	bool (*tram_single_bit)(void *v);
	void (*depot_release_next)(void *v);
	int32_t (*at_stop)(void *v, int32_t x, int32_t y);
	void (*leave_station_dt)(void *v);
	void (*disconnected)(void *v);
	int32_t (*update_speed)(void *v);
	void *(*next)(void *v);
	struct RttdVehicleMotion *(*motion)(void *v);
	struct RttdRoadVehicleMotion *(*road_motion)(void *v);
	RttdRoadParams (*params)(void *v);
	bool (*check_train_crash)(void *v);
	void (*finish_move)(void *v);
	void (*step_to)(void *v, bool new_tile);
	intptr_t motion_offset; ///< Offset of the RttdVehicleMotion base in a RoadVehicle.
	intptr_t road_motion_offset; ///< Offset of the RttdRoadVehicleMotion base in a RoadVehicle.
};

static constexpr uint8_t RTTD_TRAM_REVERSE_BIG = 0;
static constexpr uint8_t RTTD_TRAM_REVERSE_SMALL = 1;
static constexpr uint8_t RTTD_TRAM_REVERSE_WAIT = 2;
static constexpr int32_t RTTD_AT_STOP_CONTINUE = 0;
static constexpr int32_t RTTD_AT_STOP_MOVED = 1;
static constexpr int32_t RTTD_AT_STOP_STOP = 2;

/** The C++ side of the Rust train controller; layout identical to `TrainHost` in vehicle/train_controller.rs. */
struct RttdTrainHost {
	void *(*first)(void *v);
	void *(*moving_prev)(void *v);
	void *(*moving_next)(void *v);
	bool (*is_moving_front)(void *v);
	uint8_t (*moving_direction)(void *v);
	void (*set_moving_direction)(void *v, uint8_t dir);
	struct RttdVehicleMotion *(*motion)(void *v);
	struct RttdTrainMotion *(*train_motion)(void *v);
	bool (*line_ends)(void *v, bool reverse);
	uint8_t (*enter_tile)(void *v, uint32_t tile, int32_t x, int32_t y);
	void (*enter_station)(void *first, uint32_t tile);
	uint8_t (*new_tile_tracks)(void *v, void *first, bool is_first, uint32_t old_tile, uint32_t new_tile, uint8_t enterdir, uint16_t *trackdirs, uint8_t *red);
	int32_t (*front_choose_track)(void *v, void *first, uint32_t new_tile, uint8_t enterdir, uint8_t bits, uint16_t trackdirs, uint8_t red);
	uint8_t (*enter_coordinates)(uint8_t enterdir, uint8_t track, int32_t *x, int32_t *y);
	void (*entered_new_tile)(void *v, void *first, uint32_t new_tile, uint32_t old_tile, uint8_t track, uint8_t dir);
	void (*turn_slowdown)(void *v, uint8_t dir);
	void (*front_entered)(void *v, void *first);
	void (*tunnel_exit)(void *first, uint32_t tile);
	uint32_t (*other_end)(uint32_t tile);
	void (*update_position)(void *v);
	void (*update_delta_xy)(void *v);
	int32_t (*update_inclination)(void *v, bool new_tile);
	void (*update_viewport)(void *v);
	void (*affect_speed_by_z)(void *first, int32_t dz);
	void (*signals_after_move)(void *v, void *first, uint32_t new_tile, uint32_t old_tile, uint8_t enterdir);
	void (*periodic_lookahead)(void *v, void *first);
	void (*curve_speed)(void *first);
	void (*reverse)(void *first);
	void (*disconnected)();
	void (*step_to)(void *v, void *first, int32_t x, int32_t y, bool new_tile, bool is_first);
	intptr_t motion_offset; ///< Offset of the RttdVehicleMotion base in a Train.
	intptr_t train_motion_offset; ///< Offset of the RttdTrainMotion base in a Train.
};

static constexpr int32_t RTTD_TRAIN_FRONT_STOP = -1;
static constexpr int32_t RTTD_TRAIN_FRONT_REVERSE = -2;

/** The C++ side of the Rust ship movement; layout identical to `ShipHost` in vehicle/ship_controller.rs. */
struct RttdShipHost {
	struct RttdVehicleMotion *(*motion)(void *v);
	struct RttdShipMotion *(*ship_motion)(void *v);
	uint8_t (*tick_counter)(void *v);
	void (*rotated)(void *v);
	bool (*lock_move)(void *v);
	uint32_t (*accelerate)(void *v);
	uint8_t (*enter_tile)(void *v, uint32_t tile, int32_t x, int32_t y);
	int32_t (*same_tile)(void *v, uint32_t tile, int32_t x, int32_t y);
	void (*reverse)(void *v);
	void (*dead_end)(void *v);
	uint8_t (*avail_tracks)(uint32_t tile, uint8_t diagdir);
	uint8_t (*choose_track)(void *v, uint32_t tile, uint8_t tracks);
	uint8_t (*enter_coordinates)(uint8_t enterdir, uint8_t track, int32_t *x, int32_t *y);
	void (*changed_tile)(void *v, uint32_t old_tile);
	void (*pop_path)(void *v);
	void (*update_position)(void *v);
	void (*update_viewport)(void *v, bool full);
};

static constexpr int32_t RTTD_SHIP_SAME_TILE_CONTINUE = 0;
static constexpr int32_t RTTD_SHIP_SAME_TILE_STOP = 1;
static constexpr int32_t RTTD_SHIP_SAME_TILE_REVERSE = 2;

/** One movement choice of an airport position; layout identical to `FtaEntry` in vehicle/fta.rs. */
struct RttdAirportFtaEntry {
	uint64_t blocks;
	uint8_t position;
	uint8_t next_position;
	uint8_t heading;
};
static_assert(sizeof(RttdAirportFtaEntry) == 16);

/** Results of rttd_airport_move. */
enum class RttdAirportMoveResult : uint8_t { AtHeading, Moved, Blocked, Stuck };

extern "C" {
	void rttd_ship_move(const RttdShipHost *h, void *v);
	bool rttd_train_controller(const RttdTrainHost *h, void *v, void *nomove, bool reverse);
	void rttd_roadveh_advance(const RttdRoadHost *h, void *v);
	bool rttd_roadveh_individual_controller(const RttdRoadHost *h, void *v, void *prev, struct RttdVehicleMotion *m, struct RttdRoadVehicleMotion *r, RttdRoadParams p);

	struct RttdAirportFta *rttd_airport_fta_new(const RttdAirportFtaEntry *entries, const uint8_t *counts, size_t n, const uint8_t *terminals, uint8_t num_helipads);
	void rttd_airport_fta_delete(struct RttdAirportFta *f);
	RttdAirportMoveResult rttd_airport_move(const struct RttdAirportFta *f, uint8_t *pos, uint8_t *previous_pos, uint8_t state, uint64_t *blocks);
	void rttd_airport_clear_block(const struct RttdAirportFta *f, uint8_t previous_pos, uint8_t pos, uint64_t *blocks);
	bool rttd_airport_has_block(const struct RttdAirportFta *f, uint8_t pos, uint64_t blocks);
	bool rttd_airport_find_free_terminal(const struct RttdAirportFta *f, uint8_t pos, bool helipad, uint8_t *state, uint64_t *blocks);
	bool rttd_airport_choose_landing(const struct RttdAirportFta *f, uint8_t *pos, uint8_t landing, uint64_t *blocks);

	void rttd_loading_unload_part(RttdLoadUnloadState *state, struct RttdVehicleCargoList *v, struct RttdStationCargoList *st, uint32_t cargo_cap, uint8_t cargo, bool accepts, uint8_t unload_type, bool gradual, uint32_t limit, void *payment, uint32_t tile, RttdUnloadResult *out);
	void rttd_loading_load_part(RttdLoadUnloadState *state, struct RttdVehicleCargoList *v, struct RttdStationCargoList *st, uint32_t cap_left, uint8_t cargo, const uint16_t *next, size_t n, uint32_t tile, RttdLoadResult *out);
	void rttd_loading_part_fill(RttdLoadUnloadState *state, uint32_t stored, uint32_t cargo_cap, uint8_t cargo);
	void rttd_loading_finish(RttdLoadUnloadState *state, const RttdLoadUnloadFinishInput *i, RttdLoadUnloadFinishOutput *out);
	void rttd_loading_reserve_consist(const RttdConsistPart *parts, size_t n, void *ctx, RttdStationListFn list, const uint16_t *next, size_t n_next, bool must_reserve, uint8_t refit_cargo, bool may_load, uint32_t *capleft);
	bool rttd_loading_refit_step(RttdRefitStep step, const RttdConsistPart *parts, size_t n, size_t start, void *ctx, RttdStationListFn list, const uint16_t *next, size_t n_next, uint16_t next_hop, uint32_t *capleft, uint64_t *refit_mask);
	uint32_t rttd_loading_load_amount(uint32_t base, bool air_mail, uint32_t callback, bool no_default_multiplier, uint32_t multiplier);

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
	uint32_t rttd_roadveh_update_speed(struct RttdVehicleMotion *m, const RttdAccelerationInput *accel, bool overtaking, bool brake, uint16_t cached_max_track_speed, uint8_t front_state, const RttdRoadVehSpeedPart *parts, size_t count, uint16_t order_max_speed);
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
