/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/**
 * @file rust_equivalence.cpp Check that functions ported to Rust behave exactly like the original C++ code.
 * The reference implementations below are verbatim copies of the C++ code that was replaced.
 */

#include "../stdafx.h"

#include "../3rdparty/catch2/catch.hpp"

#include "../core/random_func.hpp"
#include "../core/math_func.hpp"
#include "../core/geometry_func.hpp"
#include "../map_func.h"
#include "../rust/rttd_ffi.h"
#include "../economy_type.h"
#include "../rust/rttd_vehicle.h"
#include "../core/math_func.hpp"
#include "../core/pool_type.hpp"
#include "../core/pool_func.hpp"
#include "../sprite.h"
#include "../direction_func.h"
#include "../vehicle_type.h"
#include "../airport.h"

#include "../safeguards.h"

namespace reference {

static uint32_t RandomizerNext(uint32_t state[2])
{
	const uint32_t s = state[0];
	const uint32_t t = state[1];

	state[0] = s + std::rotr(t ^ 0x1234567F, 7) + 1;
	return state[1] = std::rotr(s, 3) - 1;
}

static int DivideApprox(int a, int b)
{
	int random_like = ((a + b) * (a - b)) % b;
	int remainder = a % b;
	int ret = a / b;
	if (abs(random_like) < abs(remainder)) {
		ret += ((a < 0) ^ (b < 0)) ? -1 : 1;
	}
	return ret;
}

static uint32_t IntSqrt(uint32_t num)
{
	uint32_t res = 0;
	uint32_t bit = 1UL << 30;
	while (bit > num) bit >>= 2;
	while (bit != 0) {
		if (num >= res + bit) {
			num -= res + bit;
			res = (res >> 1) + bit;
		} else {
			res >>= 1;
		}
		bit >>= 2;
	}
	if (num > res) res++;
	return res;
}

} // namespace reference

TEST_CASE("Rust Randomizer matches C++")
{
	for (uint32_t seed : {0U, 1U, 42U, 0xDEADBEEFU, 0xFFFFFFFFU}) {
		Randomizer r;
		r.SetSeed(seed);
		uint32_t state[2] = {seed, seed};
		for (int i = 0; i < 100000; i++) {
			REQUIRE(r.Next() == reference::RandomizerNext(state));
		}
		CHECK(r.state[0] == state[0]);
		CHECK(r.state[1] == state[1]);
	}

	SavedRandomSeeds saved;
	SaveRandomSeeds(&saved);
	SetRandomSeed(1234);
	CHECK(_random.state[0] == 1234);
	CHECK(_interactive_random.state[1] == 1234U * 0x1234567U);
	RestoreRandomSeeds(saved);
}

TEST_CASE("Rust math functions match C++")
{
	for (int a = -1000; a <= 1000; a += 7) {
		for (int b = -97; b <= 97; b += 3) {
			if (b == 0) continue;
			REQUIRE(DivideApprox(a, b) == reference::DivideApprox(a, b));
		}
	}
	for (uint32_t n = 0; n < 5000000; n += 13) REQUIRE(IntSqrt(n) == reference::IntSqrt(n));
	CHECK(IntSqrt(UINT32_MAX) == reference::IntSqrt(UINT32_MAX));
}

TEST_CASE("Rust geometry functions match C++")
{
	CHECK(maxdim({3, 10}, {5, 2}) == Dimension(5, 10));
	Rect a{1, 2, 3, 4};
	Rect b{-1, 5, 2, 9};
	Rect r = BoundingRect(a, b);
	CHECK((r.left == -1 && r.top == 2 && r.right == 3 && r.bottom == 9));
	r = BoundingRect({}, b);
	CHECK((r.left == b.left && r.top == b.top && r.right == b.right && r.bottom == b.bottom));
}

TEST_CASE("Rust map storage and distances")
{
	REQUIRE_FALSE(rttd_map_allocate(100, 64));
	REQUIRE(rttd_map_allocate(256, 128));
	CHECK(Map::SizeX() == 256);
	CHECK(Map::SizeY() == 128);
	CHECK(Map::LogX() == 8);
	CHECK(Map::Size() == 256 * 128);
	CHECK(Map::IsInitialized());

	/* Tiles are zeroed and writable through the C++ accessors. */
	Tile t(TileXY(10, 20));
	CHECK(t.type() == 0);
	t.m2() = 0xBEEF;
	t.m8() = 0x1234;
	CHECK(Tile(TileXY(10, 20)).m2() == 0xBEEF);
	CHECK(rttd_map.extended_tiles[TileXY(10, 20).base()].m8 == 0x1234);

	TileIndex t0 = TileXY(10, 20);
	TileIndex t1 = TileXY(13, 16);
	CHECK(DistanceManhattan(t0, t1) == 7);
	CHECK(DistanceSquare(t0, t1) == 25);
	CHECK(DistanceMax(t0, t1) == 4);
	CHECK(DistanceMaxPlusManhattan(t0, t1) == 11);
	CHECK(DistanceFromEdge(t0) == 10);
	CHECK(TileVirtXYClampedToMap(-50, 1 << 20) == TileXY(0, 127));

	rttd_map_free();
	CHECK_FALSE(Map::IsInitialized());
}


struct TestPoolItem;
using TestPoolItemID = PoolID<uint16_t, struct TestPoolItemIDTag, 1000, 0xFFFF>;
using TestItemPool = Pool<TestPoolItem, TestPoolItemID, 16>;
static TestItemPool _test_item_pool("TestItem");
/** Item of the pool used to compare the C++ and Rust pools. */
struct TestPoolItem : TestItemPool::PoolItem<&_test_item_pool> {
	TestPoolItem(TestPoolItemID index) : TestItemPool::PoolItem<&_test_item_pool>(index) {}
};
INSTANTIATE_POOL_METHODS(TestItem)

struct RttdTestPool;
extern "C" {
	RttdTestPool *rttd_test_pool_new(size_t max_size, size_t growth_step);
	void rttd_test_pool_free(RttdTestPool *p);
	size_t rttd_test_pool_insert(RttdTestPool *p);
	bool rttd_test_pool_insert_at(RttdTestPool *p, size_t index);
	bool rttd_test_pool_remove(RttdTestPool *p, size_t index);
	void rttd_test_pool_clean(RttdTestPool *p);
}

TEST_CASE("Rust pool allocates the same indices as the C++ pool")
{
	RttdTestPool *rust = rttd_test_pool_new(TestItemPool::MAX_SIZE, 16);
	Randomizer r;
	r.SetSeed(4242);
	std::vector<size_t> live;

	for (int round = 0; round < 3; round++) {
		/* Savegame-like explicit placements, then random allocations and removals. */
		for (size_t index : {3U, 40U, 41U, 200U}) {
			TestPoolItem::CreateAtIndex(TestPoolItemID(static_cast<uint16_t>(index)));
			REQUIRE(rttd_test_pool_insert_at(rust, index));
			live.push_back(index);
		}
		for (int i = 0; i < 20000; i++) {
			if (live.empty() || (r.Next(100) < 60 && TestPoolItem::CanAllocateItem())) {
				if (!TestPoolItem::CanAllocateItem()) continue;
				size_t cpp = TestPoolItem::Create()->index.base();
				size_t rs = rttd_test_pool_insert(rust);
				REQUIRE(cpp == rs);
				live.push_back(cpp);
			} else {
				size_t pos = r.Next(static_cast<uint32_t>(live.size()));
				size_t index = live[pos];
				live.erase(live.begin() + pos);
				delete TestPoolItem::Get(index);
				REQUIRE(rttd_test_pool_remove(rust, index));
			}
		}
		_test_item_pool.CleanPool();
		rttd_test_pool_clean(rust);
		live.clear();
	}
	rttd_test_pool_free(rust);
}

namespace reference {

/** The income formula of GetTransportedGoodsIncome before it moved to Rust. */
static Money TransportedGoodsIncome(Money current_payment, uint num_pieces, uint dist, uint16_t transit_periods, int periods1, int periods2)
{
	static const int MIN_TIME_FACTOR = 31;
	static const int MAX_TIME_FACTOR = 255;
	static const int TIME_FACTOR_FRAC_BITS = 4;
	static const int TIME_FACTOR_FRAC = 1 << TIME_FACTOR_FRAC_BITS;

	const int periods_over_periods1 = std::max(transit_periods - periods1, 0);
	const int periods_over_periods2 = std::max(periods_over_periods1 - periods2, 0);
	int periods_over_max = MIN_TIME_FACTOR - MAX_TIME_FACTOR;
	if (periods2 > -periods_over_max) {
		periods_over_max += transit_periods - periods1;
	} else {
		periods_over_max += 2 * (transit_periods - periods1) - periods2;
	}

	if (periods_over_max > 0) {
		const int time_factor = std::max(2 * MIN_TIME_FACTOR * TIME_FACTOR_FRAC * TIME_FACTOR_FRAC / (periods_over_max + 2 * TIME_FACTOR_FRAC), 1);
		return (current_payment * dist * time_factor * num_pieces) >> (21 + TIME_FACTOR_FRAC_BITS);
	} else {
		const int time_factor = std::max(MAX_TIME_FACTOR - periods_over_periods1 - periods_over_periods2, MIN_TIME_FACTOR);
		return (current_payment * dist * time_factor * num_pieces) >> 21;
	}
}

} // namespace reference

TEST_CASE("Rust delivery income matches C++")
{
	for (int64_t payment : std::initializer_list<int64_t>{0, 1, 3185 << 8, 5916 << 8, int64_t{1} << 40, -12345, INT64_MAX / 3}) {
		for (uint dist : {0U, 1U, 20U, 300U, 5000U, UINT32_MAX}) {
			for (uint pieces : {1U, 30U, 1000U, 65535U}) {
				for (int p1 = 0; p1 <= 255; p1 += 51) {
					for (int p2 = 0; p2 <= 255; p2 += 17) {
						for (uint t = 0; t <= 65535; t = t * 2 + 3) {
							Money expected = reference::TransportedGoodsIncome(Money(payment), pieces, dist, static_cast<uint16_t>(t), p1, p2);
							REQUIRE(rttd_transported_goods_income(payment, dist, pieces, static_cast<uint16_t>(t), static_cast<uint8_t>(p1), static_cast<uint8_t>(p2)) == expected.base());
						}
					}
				}
			}
		}
	}
}

namespace reference {

/** GroundVehicle::GetAcceleration before it moved to Rust, on explicit inputs. */
static int GroundAcceleration(const RttdAccelerationInput &in)
{
	int64_t speed = in.speed;
	int64_t mass = in.mass;
	int64_t power = in.power * 746ll;
	int64_t resistance = 0;
	bool maglev = in.maglev;
	const int area = static_cast<int>(in.air_drag_area);
	if (!maglev) {
		resistance = in.axle_resistance;
		resistance += mass * in.rolling_friction;
	}
	resistance += static_cast<int64_t>(area) * in.air_drag * speed * speed / 1000;
	resistance += in.slope_resistance;
	bool accel_mode = in.accelerating;
	const int max_te = in.max_te;
	int64_t force;
	if (speed > 0) {
		if (!maglev) {
			force = power * 18 / (speed * 5);
			if (accel_mode && force > max_te) force = max_te;
		} else {
			force = power / 25;
		}
	} else {
		force = (accel_mode && !maglev) ? std::min<int>(max_te, power) : power;
		force = std::max(force, (mass * 8) + resistance);
	}
	if (accel_mode) {
		if (force == resistance) return 0;
		int accel = ClampTo<int32_t>((force - resistance) / (mass * 4));
		return force < resistance ? std::min(-1, accel) : std::max(1, accel);
	} else {
		return ClampTo<int32_t>(std::min<int64_t>(-force - resistance, -10000) / mass);
	}
}

} // namespace reference

TEST_CASE("Rust ground vehicle acceleration matches C++")
{
	Randomizer r;
	r.SetSeed(777);
	for (int i = 0; i < 200000; i++) {
		RttdAccelerationInput in{};
		in.speed = r.Next(4) == 0 ? 0 : r.Next(700);
		in.mass = 1 + r.Next(5000);
		in.power = r.Next(20000);
		in.axle_resistance = r.Next(100000);
		in.rolling_friction = r.Next(200);
		in.air_drag_area = r.Next(200);
		in.air_drag = r.Next(256);
		in.slope_resistance = static_cast<int64_t>(r.Next(400000)) - 200000;
		in.max_te = static_cast<int32_t>(r.Next(800000));
		in.maglev = r.Next(5) == 0;
		in.accelerating = r.Next(3) != 0;
		REQUIRE(rttd_ground_acceleration(&in) == reference::GroundAcceleration(in));
	}
}

namespace reference {

/** Copy of the original RoadVehicle::UpdateDeltaXY. */
static SpriteBounds RoadVehDeltaXY(Direction direction, uint8_t cached_veh_length)
{
	SpriteBounds bounds = {{-1, -1, 0}, {3, 3, 6}, {}};
	if (!IsDiagonalDirection(direction)) {
		static const Point sign_table[] = {{-1, -1}, {-1, 1}, {1, 1}, {1, -1}};
		int half_shorten = (VEHICLE_LENGTH - cached_veh_length) / 2;
		bounds.offset.x -= half_shorten * sign_table[to_underlying(DirToDiagDir(direction))].x;
		bounds.offset.y -= half_shorten * sign_table[to_underlying(DirToDiagDir(direction))].y;
	} else {
		switch (direction) {
			case Direction::NE: bounds.origin.x = -3; bounds.extent.x = cached_veh_length; bounds.offset.x = 1; break;
			case Direction::NW: bounds.origin.y = -3; bounds.extent.y = cached_veh_length; bounds.offset.y = 1; break;
			case Direction::SW:
				bounds.origin.x = -3 + (VEHICLE_LENGTH - cached_veh_length);
				bounds.extent.x = cached_veh_length;
				bounds.offset.x = 1 - (VEHICLE_LENGTH - cached_veh_length);
				break;
			case Direction::SE:
				bounds.origin.y = -3 + (VEHICLE_LENGTH - cached_veh_length);
				bounds.extent.y = cached_veh_length;
				bounds.offset.y = 1 - (VEHICLE_LENGTH - cached_veh_length);
				break;
			default: NOT_REACHED();
		}
	}
	return bounds;
}

/** Copy of the original RoadVehGetNewDirection. */
static Direction RoadVehGetNewDirection(int x_pos, int y_pos, Direction direction, int x, int y)
{
	static const Direction roadveh_new_dir[] = {
		Direction::N, Direction::NW, Direction::W, Direction::Invalid,
		Direction::NE, Direction::N, Direction::SW, Direction::Invalid,
		Direction::E, Direction::SE, Direction::S
	};
	x = x - x_pos + 1;
	y = y - y_pos + 1;
	if ((uint)x > 2 || (uint)y > 2) return direction;
	return roadveh_new_dir[y * 4 + x];
}

/** Copy of the original RoadVehGetSlidingDirection. */
static Direction RoadVehGetSlidingDirection(int x_pos, int y_pos, Direction old_dir, int x, int y)
{
	Direction new_dir = RoadVehGetNewDirection(x_pos, y_pos, old_dir, x, y);
	if (new_dir == old_dir) return old_dir;
	DirDiff dirdiff = DirDifference(new_dir, old_dir);
	return ChangeDir(old_dir, LimitDirDiff(dirdiff));
}

} // namespace reference

TEST_CASE("Rust road vehicle geometry matches C++")
{
	for (uint8_t dir = 0; dir < 8; dir++) {
		for (uint8_t len = 1; len <= VEHICLE_LENGTH; len++) {
			SpriteBounds expected = reference::RoadVehDeltaXY(static_cast<Direction>(dir), len);
			SpriteBounds actual;
			rttd_roadveh_delta_xy(dir, len, &actual);
			REQUIRE(expected.origin.x == actual.origin.x);
			REQUIRE(expected.origin.y == actual.origin.y);
			REQUIRE(expected.origin.z == actual.origin.z);
			REQUIRE(expected.extent.x == actual.extent.x);
			REQUIRE(expected.extent.y == actual.extent.y);
			REQUIRE(expected.extent.z == actual.extent.z);
			REQUIRE(expected.offset.x == actual.offset.x);
			REQUIRE(expected.offset.y == actual.offset.y);
			REQUIRE(expected.offset.z == actual.offset.z);
		}
		for (int dx = -3; dx <= 3; dx++) {
			for (int dy = -3; dy <= 3; dy++) {
				Direction d = static_cast<Direction>(dir);
				REQUIRE(rttd_roadveh_new_direction(100, 200, dir, 100 + dx, 200 + dy) == to_underlying(reference::RoadVehGetNewDirection(100, 200, d, 100 + dx, 200 + dy)));
				if (reference::RoadVehGetNewDirection(100, 200, d, 100 + dx, 200 + dy) == Direction::Invalid) continue;
				REQUIRE(rttd_roadveh_sliding_direction(100, 200, dir, 100 + dx, 200 + dy) == to_underlying(reference::RoadVehGetSlidingDirection(100, 200, d, 100 + dx, 200 + dy)));
			}
		}
	}
}

namespace reference {

/** Copy of the original RotateAirportMovingData. */
static AirportMovingData RotateAirportMovingData(const AirportMovingData *orig, Direction rotation, uint num_tiles_x, uint num_tiles_y)
{
	AirportMovingData amd;
	amd.flags = orig->flags;
	amd.direction = ChangeDir(orig->direction, static_cast<DirDiff>(rotation));
	switch (rotation) {
		case Direction::N: amd.x = orig->x; amd.y = orig->y; break;
		case Direction::E: amd.x = orig->y; amd.y = num_tiles_y * TILE_SIZE - orig->x - 1; break;
		case Direction::S: amd.x = num_tiles_x * TILE_SIZE - orig->x - 1; amd.y = num_tiles_y * TILE_SIZE - orig->y - 1; break;
		case Direction::W: amd.x = num_tiles_x * TILE_SIZE - orig->y - 1; amd.y = orig->x; break;
		default: NOT_REACHED();
	}
	return amd;
}

/** Copy of the original GetDirectionTowards. */
static Direction GetDirectionTowards(int x_pos, int y_pos, Direction dir, int x, int y)
{
	static const Direction new_direction_table[] = {
		Direction::N,  Direction::NW, Direction::W,
		Direction::NE, Direction::SE, Direction::SW,
		Direction::E,  Direction::SE, Direction::S
	};
	int i = 0;
	if (y >= y_pos) {
		if (y != y_pos) i += 3;
		i += 3;
	}
	if (x >= x_pos) {
		if (x != x_pos) i++;
		i++;
	}
	DirDiff dirdiff = DirDifference(new_direction_table[i], dir);
	if (dirdiff == DirDiff::Same) return dir;
	return ChangeDir(dir, LimitDirDiff(dirdiff));
}

/** Copy of the original landing glide of AircraftController. */
static int LandingZ(int z, int airport_z, uint dist)
{
	int t = std::max(1U, dist - 4);
	int delta = z - airport_z;
	if (delta >= t) z -= CeilDiv(z - airport_z, t);
	if (z < airport_z) z = airport_z;
	return z;
}

} // namespace reference

TEST_CASE("Rust airport movement matches C++")
{
	Randomizer r;
	r.SetSeed(4242);
	for (int i = 0; i < 100000; i++) {
		AirportMovingData orig{static_cast<int16_t>(r.Next(200) - 50), static_cast<int16_t>(r.Next(200) - 50), AirportMovingDataFlags{static_cast<uint16_t>(r.Next(512))}, static_cast<Direction>(r.Next(8))};
		Direction rotation = static_cast<Direction>(r.Next(4) * 2);
		uint w = 1 + r.Next(10), h = 1 + r.Next(10);
		AirportMovingData expected = reference::RotateAirportMovingData(&orig, rotation, w, h);
		AirportMovingData actual = RotateAirportMovingData(&orig, rotation, w, h);
		REQUIRE(expected.x == actual.x);
		REQUIRE(expected.y == actual.y);
		REQUIRE(expected.flags == actual.flags);
		REQUIRE(expected.direction == actual.direction);

		int x_pos = r.Next(64), y_pos = r.Next(64), x = r.Next(64), y = r.Next(64);
		uint8_t dir = r.Next(8);
		REQUIRE(rttd_vehicle_direction_towards(x_pos, y_pos, dir, x, y) == to_underlying(reference::GetDirectionTowards(x_pos, y_pos, static_cast<Direction>(dir), x, y)));

		int airport_z = r.Next(200);
		int z = airport_z + r.Next(400);
		uint dist = r.Next(600);
		REQUIRE(rttd_aircraft_landing_z(z, airport_z, dist) == reference::LandingZ(z, airport_z, dist));
	}
}

namespace reference {

/** Original UpdateLoadUnloadTicks arithmetic. */
static int LoadUnloadTicks(bool train_penalty, uint16_t cached_total_length, uint platform_length, int ticks)
{
	if (train_penalty) {
		int overhang = cached_total_length - platform_length * TILE_SIZE;
		if (overhang > 0) {
			ticks <<= 1;
			ticks += (overhang * ticks) / 8;
		}
	}
	return std::max(1, ticks);
}

/** Original GetLoadAmount arithmetic, without the NewGRF callback lookup. */
static uint LoadAmount(uint load_amount, bool air_mail, uint callback, bool no_default_multiplier, uint multiplier)
{
	if (air_mail) load_amount = CeilDiv(load_amount, 4);
	if (callback != 0) load_amount = callback;
	if (no_default_multiplier && !air_mail) load_amount = CeilDiv(load_amount * multiplier, 0x100);
	return std::max(1u, load_amount);
}

} // namespace reference

TEST_CASE("Rust station loading arithmetic matches C++")
{
	Randomizer r;
	r.SetSeed(777);
	for (int i = 0; i < 100000; i++) {
		RttdLoadUnloadFinishInput in{};
		in.vehicle_type = r.Next(2) == 0 ? 0 : 1 + r.Next(3);
		in.length_penalty = r.Next(2) == 0;
		in.cached_total_length = r.Next(400);
		in.platform_length = r.Next(16);
		/* Only gradual loading off reaches UpdateLoadUnloadTicks with new_load_unload_ticks; use a round with nothing loaded. */
		RttdLoadUnloadState state{};
		state.anything_loaded = true;
		state.new_load_unload_ticks = r.Next(1000);
		RttdLoadUnloadFinishOutput out;
		rttd_loading_finish(&state, &in, &out);
		REQUIRE(out.load_unload_ticks == reference::LoadUnloadTicks(in.vehicle_type == 0 && in.length_penalty, in.cached_total_length, in.platform_length, state.new_load_unload_ticks));

		uint base = r.Next(256), callback = r.Next(3) == 0 ? r.Next(256) : 0, multiplier = r.Next(0x400);
		bool air_mail = r.Next(2) == 0, ndm = r.Next(2) == 0;
		REQUIRE(rttd_loading_load_amount(base, air_mail, callback, ndm, multiplier) == reference::LoadAmount(base, air_mail, callback, ndm, multiplier));
	}
}
