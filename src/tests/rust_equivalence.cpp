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
#include "../core/pool_type.hpp"
#include "../core/pool_func.hpp"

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
