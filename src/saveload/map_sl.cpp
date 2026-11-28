/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file map_sl.cpp Code handling saving and loading of map. */

#include "../stdafx.h"

#include "saveload.h"
#include "saveload_error.hpp"
#include "compat/map_sl_compat.h"

#include "../map_func.h"
#include "../core/bitmath_func.hpp"
#include "../fios.h"
#include "../rust/rttd_ffi.h"

#include "../safeguards.h"

extern SaveLoadVersion _sl_version; ///< The version of the savegame being loaded.
extern const SaveLoadVersion SAVEGAME_VERSION; ///< The version of savegames written by this build.

static uint32_t _map_dim_x;
static uint32_t _map_dim_y;

static const SaveLoad _map_desc[] = {
	SaveLoad::Variable<VarFileType::U32>("dim_x", SLE_GLOBAL_ADDRESS(_map_dim_x), SaveLoadVersion::MultipleRoadStops),
	SaveLoad::Variable<VarFileType::U32>("dim_y", SLE_GLOBAL_ADDRESS(_map_dim_y), SaveLoadVersion::MultipleRoadStops),
};

struct MAPSChunkHandler : ChunkHandler {
	MAPSChunkHandler() : ChunkHandler("MAPS", ChunkType::Table) {}

	void Save() const override
	{
		SlTableHeader(_map_desc);

		_map_dim_x = Map::SizeX();
		_map_dim_y = Map::SizeY();

		SlSetArrayIndex(0);
		SlGlobList(_map_desc);
	}

	void Load() const override
	{
		const std::vector<SaveLoad> slt = SlCompatTableHeader(_map_desc, _map_sl_compat);

		if (!IsSavegameVersionBefore(SaveLoadVersion::RiffToArray) && SlIterateArray() == -1) return;
		SlGlobList(slt);
		if (!IsSavegameVersionBefore(SaveLoadVersion::RiffToArray) && SlIterateArray() != -1) SlErrorCorrupt("Too many MAPS entries");

		Map::Allocate(_map_dim_x, _map_dim_y);
	}

	void LoadCheck(size_t) const override
	{
		const std::vector<SaveLoad> slt = SlCompatTableHeader(_map_desc, _map_sl_compat);

		if (!IsSavegameVersionBefore(SaveLoadVersion::RiffToArray) && SlIterateArray() == -1) return;
		SlGlobList(slt);
		if (!IsSavegameVersionBefore(SaveLoadVersion::RiffToArray) && SlIterateArray() != -1) SlErrorCorrupt("Too many MAPS entries");

		_load_check_data.map_size_x = _map_dim_x;
		_load_check_data.map_size_y = _map_dim_y;
	}
};

static constexpr uint MAP_SL_BUF_SIZE = MIN_MAP_SIZE * MIN_MAP_SIZE; ///< Buffer size for saving/loading the map array. Sized to the smallest map.

/** Map layers, in the order of Layer::ALL in rust/openrttd/src/saveload/map_chunks.rs. */
enum class RttdMapLayer : uint8_t {
	Type, ///< Tile::type(), chunk MAPT.
	Height, ///< Tile::height(), chunk MAPH.
	M1, ///< Tile::m1(), chunk MAPO.
	M2, ///< Tile::m2(), chunk MAP2.
	M3, ///< Tile::m3(), chunk M3LO.
	M4, ///< Tile::m4(), chunk M3HI.
	M5, ///< Tile::m5(), chunk MAP5.
	M6, ///< Tile::m6(), chunk MAPE.
	M7, ///< Tile::m7(), chunk MAP7.
	M8, ///< Tile::m8(), chunk MAP8.
};

/**
 * Chunk holding one layer of the map. The encoding, including the formats of older savegames,
 * is implemented in Rust (rust/openrttd/src/saveload/map_chunks.rs); this handler only moves the bytes.
 * @tparam Tlayer The map layer stored in this chunk.
 */
template <RttdMapLayer Tlayer>
struct MapLayerChunkHandler : ChunkHandler {
	/**
	 * Create the handler.
	 * @param id The chunk id.
	 */
	MapLayerChunkHandler(ChunkId id) : ChunkHandler(id, ChunkType::Riff) {}

	void Load() const override
	{
		std::array<uint8_t, MAP_SL_BUF_SIZE> buf;
		size_t remaining = rttd_map_layer_file_size(to_underlying(Tlayer), to_underlying(_sl_version));
		if (remaining != SlGetFieldLength()) SlErrorCorrupt("Map layer size does not match the map size");

		uint32_t tile = 0;
		while (remaining != 0) {
			size_t n = std::min<size_t>(remaining, buf.size());
			SlCopy(buf.data(), n, VarTypes::U8);
			uint32_t decoded = rttd_map_decode_layer(to_underlying(Tlayer), tile, buf.data(), n, to_underlying(_sl_version));
			if (decoded == UINT32_MAX) SlErrorCorrupt("Map layer larger than the map");
			tile += decoded;
			remaining -= n;
		}
	}

	void Save() const override
	{
		std::array<uint8_t, MAP_SL_BUF_SIZE> buf;
		size_t total = rttd_map_layer_file_size(to_underlying(Tlayer), to_underlying(SAVEGAME_VERSION));
		size_t bytes_per_tile = total / Map::Size();

		SlSetLength(total);
		uint32_t tile = 0;
		for (size_t written = 0; written != total;) {
			size_t n = rttd_map_encode_layer(to_underlying(Tlayer), tile, buf.data(), buf.size());
			SlCopy(buf.data(), n, VarTypes::U8);
			tile += static_cast<uint32_t>(n / bytes_per_tile);
			written += n;
		}
	}
};

static const MAPSChunkHandler MAPS;
static const MapLayerChunkHandler<RttdMapLayer::Type> MAPT{ChunkId{"MAPT"}};
static const MapLayerChunkHandler<RttdMapLayer::Height> MAPH{ChunkId{"MAPH"}};
static const MapLayerChunkHandler<RttdMapLayer::M1> MAPO{ChunkId{"MAPO"}};
static const MapLayerChunkHandler<RttdMapLayer::M2> MAP2{ChunkId{"MAP2"}};
static const MapLayerChunkHandler<RttdMapLayer::M3> M3LO{ChunkId{"M3LO"}};
static const MapLayerChunkHandler<RttdMapLayer::M4> M3HI{ChunkId{"M3HI"}};
static const MapLayerChunkHandler<RttdMapLayer::M5> MAP5{ChunkId{"MAP5"}};
static const MapLayerChunkHandler<RttdMapLayer::M6> MAPE{ChunkId{"MAPE"}};
static const MapLayerChunkHandler<RttdMapLayer::M7> MAP7{ChunkId{"MAP7"}};
static const MapLayerChunkHandler<RttdMapLayer::M8> MAP8{ChunkId{"MAP8"}};
static const ChunkHandlerRef map_chunk_handlers[] = {
	MAPS,
	MAPT,
	MAPH,
	MAPO,
	MAP2,
	M3LO,
	M3HI,
	MAP5,
	MAPE,
	MAP7,
	MAP8,
};

extern const ChunkHandlerTable _map_chunk_handlers(map_chunk_handlers);
