/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file rttd_ffi.h C ABI of the OpenRTTD Rust crate (rust/openrttd). Keep in sync with the `ffi` modules there. */

#ifndef RTTD_FFI_H
#define RTTD_FFI_H

#include "rttd_map.h"

struct Randomizer;

struct Dimension;
struct Rect;
struct RttdCodec; ///< Opaque zlib/LZMA codec (saveload::compression::Codec).

extern "C" {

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
