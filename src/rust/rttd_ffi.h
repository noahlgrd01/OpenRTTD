/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file rttd_ffi.h C ABI of the OpenRTTD Rust crate (rust/openrttd). Keep in sync with the `ffi` modules there. */

#ifndef RTTD_FFI_H
#define RTTD_FFI_H

struct Randomizer;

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
struct Dimension;
struct Rect;
struct RttdCodec; ///< Opaque zlib/LZMA codec (saveload::compression::Codec).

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

/* core/random.rs */
uint32_t rttd_randomizer_next(Randomizer *r);
void rttd_randomizer_set_seed(Randomizer *r, uint32_t seed);
void rttd_set_random_seed(Randomizer *game, Randomizer *interactive, uint32_t seed);

/* core/math.rs */
int32_t rttd_divide_approx(int32_t a, int32_t b);
uint32_t rttd_int_sqrt(uint32_t num);

/* core/geometry.rs */
Dimension rttd_maxdim(Dimension d1, Dimension d2);
Rect rttd_bounding_rect(Rect r1, Rect r2);

/* saveload/lzo.rs */
uint32_t rttd_lzo_adler32(uint32_t adler, const uint8_t *buf, size_t len);
bool rttd_lzo_decompress(const uint8_t *src, size_t src_len, uint8_t *out, size_t out_cap, size_t *out_len);
size_t rttd_lzo_compress(const uint8_t *src, size_t src_len, uint8_t *out, size_t out_cap);

/* saveload/compression.rs */
RttdCodec *rttd_codec_new(uint8_t method, bool encode, uint8_t level);
int32_t rttd_codec_step(RttdCodec *codec, const uint8_t *input, size_t in_len, size_t *consumed, uint8_t *output, size_t out_len, size_t *produced, bool finish);
void rttd_codec_free(RttdCodec *codec);

/* saveload/map_chunks.rs */
size_t rttd_map_layer_file_size(uint8_t layer, uint16_t sl_version);
size_t rttd_map_encode_layer(uint8_t layer, uint32_t first_tile, uint8_t *out, size_t out_len);
uint32_t rttd_map_decode_layer(uint8_t layer, uint32_t first_tile, const uint8_t *data, size_t len, uint16_t sl_version);

}

#endif /* RTTD_FFI_H */
