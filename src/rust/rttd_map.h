/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file rttd_map.h C ABI of the map storage owned by Rust (rust/openrttd/src/map.rs). Included by map_func.h, so kept separate from rttd_ffi.h to limit rebuilds. */

#ifndef RTTD_MAP_H
#define RTTD_MAP_H

/* rust/openrttd/src/map.rs; layouts are checked in map.cpp. */

/** Base data of a tile (C++ name: Tile::TileBase). */
struct RttdTileBase {
	uint8_t type = 0; ///< The type (bits 4..7), bridges (2..3), rainforest/desert (0..1)
	uint8_t height = 0; ///< The height of the northern corner.
	uint16_t m2 = 0; ///< Primarily used for indices to towns, industries and stations
	uint8_t m1 = 0; ///< Primarily used for ownership information
	uint8_t m3 = 0; ///< General purpose
	uint8_t m4 = 0; ///< General purpose
	uint8_t m5 = 0; ///< General purpose
};

/** Extended data of a tile (C++ name: Tile::TileExtended). */
struct RttdTileExtended {
	uint8_t m6 = 0; ///< General purpose
	uint8_t m7 = 0; ///< Primarily used for newgrf support
	uint16_t m8 = 0; ///< General purpose
};

/** The map, owned by Rust (map::MapState). */
struct RttdMapState {
	uint32_t log_x; ///< 2^log_x == size_x
	uint32_t log_y; ///< 2^log_y == size_y
	uint32_t size_x; ///< Size of the map along the X
	uint32_t size_y; ///< Size of the map along the Y
	uint32_t size; ///< The number of tiles on the map
	uint32_t tile_mask; ///< size - 1 (to mask the mapsize)
	uint32_t initial_land_count; ///< Initial number of land tiles on the map.
	RttdTileBase *base_tiles; ///< Pointer to the tile-array.
	RttdTileExtended *extended_tiles; ///< Pointer to the extended tile-array.
};
extern "C" {

/* map.rs */
extern RttdMapState rttd_map;
bool rttd_map_allocate(uint32_t size_x, uint32_t size_y);
void rttd_map_free();
uint32_t rttd_tile_virt_xy_clamped(int32_t x, int32_t y);
uint32_t rttd_tile_add_wrap(uint32_t tile, int32_t addx, int32_t addy, bool freeform_edges);
uint32_t rttd_distance_manhattan(uint32_t t0, uint32_t t1);
uint32_t rttd_distance_square(uint32_t t0, uint32_t t1);
uint32_t rttd_distance_max(uint32_t t0, uint32_t t1);
uint32_t rttd_distance_max_plus_manhattan(uint32_t t0, uint32_t t1);
uint32_t rttd_distance_from_edge(uint32_t tile);
uint32_t rttd_distance_from_edge_dir(uint32_t tile, uint8_t dir, bool freeform_edges);

}

#endif /* RTTD_MAP_H */
