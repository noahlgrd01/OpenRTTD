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
struct RttdFlowStatMap; ///< The flows of a station (station::flows::FlowStatMap).

struct Dimension;
struct Rect;
struct RttdCodec; ///< Opaque zlib/LZMA codec (saveload::compression::Codec).
struct RttdReadBuffer; ///< Opaque savegame read buffer (saveload::stream::ReadBuffer).
struct RttdMemoryDumper; ///< Opaque savegame memory dumper (saveload::stream::MemoryDumper).
struct RttdFrameState; ///< Chunk framing state, defined in saveload.cpp (saveload::framing::FrameState).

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

/* saveload/stream.rs; status codes: 0 ok, 1 end of stream, 2 callback failure, 3 bad gamma. */
RttdReadBuffer *rttd_read_buffer_new(size_t (*read)(void *ctx, uint8_t *buf, size_t len), void *ctx);
void rttd_read_buffer_free(RttdReadBuffer *rb);
int32_t rttd_read_byte(RttdReadBuffer *rb, uint8_t *out);
int32_t rttd_read_u16(RttdReadBuffer *rb, uint16_t *out);
int32_t rttd_read_u32(RttdReadBuffer *rb, uint32_t *out);
int32_t rttd_read_u64(RttdReadBuffer *rb, uint64_t *out);
int32_t rttd_read_gamma(RttdReadBuffer *rb, uint32_t *out);
int32_t rttd_read_bytes(RttdReadBuffer *rb, uint8_t *out, size_t len);
int32_t rttd_read_skip(RttdReadBuffer *rb, size_t len);
size_t rttd_read_buffer_size(const RttdReadBuffer *rb);
RttdMemoryDumper *rttd_dumper_new();
void rttd_dumper_free(RttdMemoryDumper *d);
void rttd_write_byte(RttdMemoryDumper *d, uint8_t b);
void rttd_write_u16(RttdMemoryDumper *d, uint16_t v);
void rttd_write_u32(RttdMemoryDumper *d, uint32_t v);
void rttd_write_u64(RttdMemoryDumper *d, uint64_t v);
void rttd_write_gamma(RttdMemoryDumper *d, uint32_t v);
void rttd_write_bytes(RttdMemoryDumper *d, const uint8_t *data, size_t len);
size_t rttd_dumper_size(const RttdMemoryDumper *d);
bool rttd_dumper_flush(const RttdMemoryDumper *d, bool (*write)(void *ctx, const uint8_t *buf, size_t len), void *ctx);
uint32_t rttd_gamma_length(size_t i);

/* saveload/framing.rs; status codes 0-3 as stream.rs, 4 bad chunk size, 5 table without header, 6 invalid chunk type, 7 not an array, 8 internal. */
int32_t rttd_frame_iterate_array(RttdFrameState *st, RttdReadBuffer *rb, int32_t *out);
int32_t rttd_frame_skip_array(RttdFrameState *st, RttdReadBuffer *rb);
void rttd_frame_set_array_index(RttdFrameState *st, uint32_t index);
int32_t rttd_frame_set_length(RttdFrameState *st, RttdMemoryDumper *d, size_t length);
int32_t rttd_frame_begin_load_chunk(RttdFrameState *st, RttdReadBuffer *rb);
int32_t rttd_frame_begin_save_chunk(RttdFrameState *st, RttdMemoryDumper *d, const uint8_t *id, uint8_t chunk_type);
int32_t rttd_frame_end_save_chunk(RttdFrameState *st, RttdMemoryDumper *d);

/* saveload/conv.rs; status codes 0-3 as stream.rs, 8 out of range / unsupported type. */
int64_t rttd_read_value(const uint8_t *ptr, uint8_t mem, bool *ok);
bool rttd_write_value(uint8_t *ptr, uint8_t mem, int64_t val);
int32_t rttd_conv_save_array(RttdMemoryDumper *d, const uint8_t *ptr, size_t len, uint8_t file, uint8_t mem);
int32_t rttd_conv_load_array(RttdReadBuffer *rb, uint8_t *ptr, size_t len, uint8_t file, uint8_t mem);
int32_t rttd_conv_read_file(RttdReadBuffer *rb, uint8_t file, int64_t *out);
int32_t rttd_conv_write_file(RttdMemoryDumper *d, uint8_t file, int64_t x);

/* map/tile.rs */
uint8_t rttd_tile_slope_z(uint32_t tile, int32_t *z);
uint8_t rttd_tile_pixel_slope_outside_map(int32_t x, int32_t y, int32_t *z);
int32_t rttd_tile_z(uint32_t tile);
int32_t rttd_tile_max_z(uint32_t tile);
int32_t rttd_tile_flat_height(uint32_t tile);

/* map/trees.rs */
bool rttd_can_plant_trees_on_tile(uint32_t tile, bool allow_desert);

/* landscape/generate.rs */
void rttd_fix_slopes(Randomizer *random, uint8_t max_height, bool freeform_edges);
void rttd_convert_ground_tiles_into_water_tiles();
uint32_t rttd_coverage_line(uint32_t coverage, uint32_t edge_multiplier);
bool rttd_make_tropic_zones(bool rainforest, uint32_t desert_tropic_line, bool (*progress)(void *ctx), void *ctx);

/* economy/income.rs */
int64_t rttd_transported_goods_income(int64_t current_payment, uint32_t dist, uint32_t num_pieces, uint16_t transit_periods, uint8_t periods1, uint8_t periods2);

}

/* rust/openrttd/src/rail */
struct RttdRailHost {
	intptr_t train_motion_offset; ///< Offset of the RttdTrainMotion base in a Train.
	void (*mark_tile_dirty)(uint32_t tile); ///< MarkTileDirtyByTile.
	void (*mark_bridge_dirty)(uint32_t tile); ///< MarkBridgeDirty.
	void (*update_level_crossing)(uint32_t tile, bool sound); ///< UpdateLevelCrossing.
	void (*trigger_station)(uint32_t tile); ///< Path reservation triggers of a station tile.
	const bool *show_track_reservation; ///< _settings_client.gui.show_track_reservation.
};

extern "C" {
	void rttd_rail_init(RttdRailHost h);
	void rttd_rail_set_types(const uint64_t *compatible, const uint8_t *flags_90deg);
	struct RttdPbsTileInfo rttd_pbs_follow_reservation(uint8_t owner, uint64_t railtypes, uint32_t tile, uint8_t trackdir, bool ignore_oneway);
	bool rttd_pbs_is_safe_waiting_position(uint8_t owner, uint64_t railtypes, uint32_t tile, uint8_t trackdir, bool include_line_end, bool forbid_90deg);
	bool rttd_pbs_is_waiting_position_free(uint8_t owner, uint32_t tile, uint8_t trackdir, bool forbid_90deg);
	bool rttd_pbs_try_reserve_rail_track(uint32_t tile, uint8_t track, bool trigger_stations);
	void rttd_pbs_unreserve_rail_track(uint32_t tile, uint8_t track);
	void rttd_pbs_set_platform_reservation(uint32_t start, uint8_t dir, bool b);
	void rttd_signal_update_in_buffer();
	void rttd_signal_add_track(uint32_t tile, uint8_t track, uint8_t owner);
	void rttd_signal_add_side(uint32_t tile, uint8_t side, uint8_t owner);
	uint8_t rttd_signal_update_on_segment(uint32_t tile, uint8_t side, uint8_t owner);
	void rttd_signal_set_on_both_dir(uint32_t tile, uint8_t track, uint8_t owner);
}

/* rust/openrttd/src/order */
struct Order;
/** The order state of a vehicle, pointing into the Vehicle (order::OrderVehicle). */
struct RttdOrderVehicle {
	void *v;
	Order *current_order;
	const uint32_t *dest_tile;
	int32_t *current_order_time;
	uint16_t *last_station_visited;
	uint8_t *cur_real_order_index;
	uint8_t *cur_implicit_order_index;
	int32_t *lateness_counter;
	uint64_t *timetable_start;
	uint16_t *vehicle_flags;
	uint16_t *last_loading_station;
	uint64_t *last_loading_tick;
	uint32_t index;
	uint8_t type;
	const struct RttdOrderSpan *span; ///< The orders, kept up to date by the order list.
};
/** The orders of an order list (order::OrderSpan). */
struct RttdOrderSpan {
	Order *orders;
	uint8_t num_orders;
	uint8_t num_manual_orders;
};
/** ClosestDepot (order::ClosestDepot). */
struct RttdClosestDepot {
	uint32_t location;
	uint16_t destination;
	bool reverse;
	bool found;
};
/** What the order processing needs from C++ (order::OrderHost). */
struct RttdOrderHost {
	RttdOrderSpan (*orders)(void *v);
	void (*set_dest_tile)(void *v, uint32_t tile);
	uint32_t (*station_location)(void *v, uint16_t station);
	bool (*needs_servicing)(void *v);
	void (*change_timetable)(void *v, uint8_t order, uint16_t val, uint8_t mtf, bool timetabled);
	void (*timetable_dirty)(void *v);
	void (*shared_timetable_dirty)(void *v);
	int32_t (*timetable_total_duration)(void *v);
	void (*invalidate_order)(void *v, int32_t data);
	RttdClosestDepot (*find_closest_depot)(void *v);
	void (*reverse_train)(void *v);
	void (*aircraft_nearest_depot)(void *v, uint16_t destination);
	void (*aircraft_depot_order)(void *v);
	uint32_t (*depot_location)(uint16_t depot);
	uint32_t (*waypoint_location)(uint16_t waypoint);
	int32_t (*condition_value)(void *v, uint8_t variable);
	void (*suppress_implicit_orders)(void *v);
	bool (*suppresses_implicit_orders)(void *v);
	void (*clear_suppress_implicit_orders)(void *v);
	void (*delete_order)(void *v, uint8_t index);
	bool (*can_add_order)(void *v);
	void (*insert_implicit_order)(void *v, uint16_t station, uint8_t index);
	void (*delete_cargo_payment)(void *v);
	void (*refresh_links)(void *v);
	void (*left_station)(void *v);
	void (*play_leave_station_sound)(void *v);
	void (*missing_aircraft_orders)(void *v);
	void (*vehicle_lists_dirty)(uint8_t type);
	bool (*ship_station_empty)(uint16_t station);
	uint32_t (*moving_front_tile)(void *v);
	const uint16_t *date_fract;
	const uint64_t *tick_counter;
};

extern "C" {
	void rttd_order_init(RttdOrderHost h);
	bool rttd_order_process(const RttdOrderVehicle *v);
	bool rttd_order_update_dest(const RttdOrderVehicle *v, const Order *order, int32_t conditional_depth, bool pbs_look_ahead);
	uint8_t rttd_order_process_conditional(const RttdOrderVehicle *v, const Order *order);
	void rttd_order_increment_implicit(const RttdOrderVehicle *v);
	void rttd_order_increment_real(const RttdOrderVehicle *v);
	void rttd_order_update_real(const RttdOrderVehicle *v);
	void rttd_order_update_timetable(const RttdOrderVehicle *v, bool travelling);
	void rttd_order_delete_unreached_implicit(const RttdOrderVehicle *v);
	void rttd_order_begin_loading(const RttdOrderVehicle *v);
	void rttd_order_leave_station(const RttdOrderVehicle *v);
	void rttd_order_handle_loading(const RttdOrderVehicle *v, bool mode);
	uint8_t rttd_order_next_decision_node(const Order *orders, uint8_t num_orders, uint8_t next, uint32_t hops);
	bool rttd_order_equals(const Order *a, const Order *b);
	bool rttd_order_should_stop_at_station(const Order *o, uint16_t last_station_visited, uint16_t station);
	bool rttd_order_can_load_or_unload(const Order *o);
	bool rttd_order_can_leave_with_cargo(const Order *o, bool has_cargo);
}

/* rust/openrttd/src/linkgraph */
/** A link graph node (linkgraph::job::LgNode). */
struct RttdLgNode {
	uint32_t supply;
	uint32_t demand;
	uint32_t xy;
	uint32_t first_edge;
	uint32_t num_edges;
	uint16_t station;
};
/** A link graph edge (linkgraph::job::LgEdge). */
struct RttdLgEdge {
	uint64_t travel_time_sum;
	uint32_t capacity;
	uint16_t dest;
};
/** A link graph job to calculate (linkgraph::job::LgJobInput). */
struct RttdLgJobInput {
	const RttdLgNode *nodes;
	const RttdLgEdge *edges;
	uint16_t num_nodes;
	uint8_t accuracy;
	uint8_t demand_size;
	uint8_t demand_distance;
	uint8_t short_path_saturation;
	uint8_t distribution;
	bool express;
	uint32_t scale_runtime;
	const void *aborted; ///< std::atomic<bool> of the job.
};
/** Receives the result of a link graph job (linkgraph::job::LgJobOutput). */
struct RttdLgJobOutput {
	void *ctx;
	void (*edge_flow)(void *ctx, uint16_t node, uint32_t edge, uint32_t flow);
	RttdFlowStatMap *(*node_flows)(void *ctx, uint16_t node);
};

/** A part of a consist whose links are refreshed (linkgraph::refresh::RefreshPart). */
struct RttdRefreshPart {
	void *v;
	uint8_t cargo_type;
	uint16_t cargo_cap;
	uint16_t refit_cap;
};
/** A link refresh of a vehicle (linkgraph::refresh::RefreshHost). */
struct RttdRefreshHost {
	void *v;
	const RttdRefreshPart *parts;
	uint32_t num_parts;
	const Order *orders;
	uint8_t num_orders;
	uint64_t valid_cargoes;
	bool is_aircraft;
	bool allow_merge;
	bool is_full_loading;
	int64_t (*refit_capacity)(void *part, uint8_t cargo, uint16_t *mail_capacity);
	void (*refresh_stats)(void *v, uint8_t cur, uint8_t next, const uint32_t *capacities, bool allow_merge, bool is_full_loading);
};

/** An edge in a Rust link graph (linkgraph::graph::Edge); same layout as LinkGraph::BaseEdge. */
struct RttdLgGraphEdge {
	uint32_t capacity;
	uint32_t usage;
	uint64_t travel_time_sum;
	int32_t last_unrestricted_update;
	int32_t last_restricted_update;
	uint16_t dest_node;
};
struct RttdLinkGraph;
struct RttdLinkGraphNode;

extern "C" {
	RttdLinkGraph *rttd_lg_new();
	RttdLinkGraph *rttd_lg_clone(const RttdLinkGraph *g);
	void rttd_lg_free(RttdLinkGraph *g);
	uint16_t rttd_lg_size(const RttdLinkGraph *g);
	RttdLinkGraphNode *rttd_lg_node(RttdLinkGraph *g, uint16_t id);
	void rttd_lg_init(RttdLinkGraph *g, uint32_t size);
	uint16_t rttd_lg_add_node(RttdLinkGraph *g, uint32_t xy, uint16_t station, uint32_t demand);
	uint16_t rttd_lg_remove_node(RttdLinkGraph *g, uint16_t id);
	void rttd_lg_shift_dates(RttdLinkGraph *g, int32_t interval);
	void rttd_lg_compress(RttdLinkGraph *g);
	void rttd_lg_merge_node(RttdLinkGraph *g, uint16_t new_node, const RttdLinkGraph *other, uint16_t node, uint16_t first, int32_t age, int32_t other_age);
	RttdLgGraphEdge *rttd_lg_node_edges(RttdLinkGraphNode *n, size_t *len);
	RttdLgGraphEdge *rttd_lg_node_edge(RttdLinkGraphNode *n, uint16_t to);
	bool rttd_lg_node_has_edge(const RttdLinkGraphNode *n, uint16_t to);
	void rttd_lg_node_add_edge(RttdLinkGraphNode *n, uint16_t to, uint32_t capacity, uint32_t usage, uint32_t travel_time, uint8_t modes, int32_t date);
	void rttd_lg_node_update_edge(RttdLinkGraphNode *n, uint16_t to, uint32_t capacity, uint32_t usage, uint32_t travel_time, uint8_t modes, int32_t date);
	void rttd_lg_node_remove_edge(RttdLinkGraphNode *n, uint16_t to);
	RttdLgGraphEdge *rttd_lg_node_push_edge(RttdLinkGraphNode *n, RttdLgGraphEdge edge);
	void rttd_lg_node_sort_edges(RttdLinkGraphNode *n);
	void rttd_lg_edge_update(RttdLgGraphEdge *e, uint32_t capacity, uint32_t usage, uint32_t travel_time, uint8_t modes, int32_t date);
	void rttd_linkgraph_refresh(const RttdRefreshHost *host, uint8_t cur_implicit_order_index, bool has_cargo);
	bool rttd_linkgraph_run_job(const RttdLgJobInput *input, const RttdLgJobOutput *output);
}

/* rust/openrttd/src/station/flows.rs */
struct RttdFlowStat;
struct RttdFlowStatMap;
/** A flow share (station::flows::Share). */
struct RttdFlowShare {
	uint32_t key;
	uint16_t via;
};

extern "C" {
	void rttd_flows_init(Randomizer *random);
	RttdFlowStat *rttd_fs_clone(const RttdFlowStat *fs);
	void rttd_fs_free(RttdFlowStat *fs);
	const RttdFlowShare *rttd_fs_shares(const RttdFlowStat *fs, size_t *len);
	uint32_t rttd_fs_unrestricted(const RttdFlowStat *fs);
	uint32_t rttd_fs_get_share(const RttdFlowStat *fs, uint16_t st);
	void rttd_fs_append_share(RttdFlowStat *fs, uint16_t st, uint32_t flow, bool restricted);
	void rttd_fs_change_share(RttdFlowStat *fs, uint16_t st, int32_t flow);
	void rttd_fs_restrict_share(RttdFlowStat *fs, uint16_t st);
	void rttd_fs_release_share(RttdFlowStat *fs, uint16_t st);
	void rttd_fs_scale_to_monthly(RttdFlowStat *fs, uint32_t runtime);
	void rttd_fs_invalidate(RttdFlowStat *fs);
	void rttd_fs_swap_shares(RttdFlowStat *a, RttdFlowStat *b);
	uint16_t rttd_fs_get_via(const RttdFlowStat *fs);
	uint16_t rttd_fs_get_via_with_restricted(const RttdFlowStat *fs, bool *restricted);
	uint16_t rttd_fs_get_via_excluding(const RttdFlowStat *fs, uint16_t excluded, uint16_t excluded2);
	RttdFlowStatMap *rttd_fsm_new();
	RttdFlowStatMap *rttd_fsm_clone(const RttdFlowStatMap *m);
	void rttd_fsm_free(RttdFlowStatMap *m);
	void rttd_fsm_assign(RttdFlowStatMap *m, const RttdFlowStatMap *other);
	size_t rttd_fsm_size(const RttdFlowStatMap *m);
	RttdFlowStat *rttd_fsm_at(RttdFlowStatMap *m, size_t i, uint16_t *origin);
	RttdFlowStat *rttd_fsm_find(RttdFlowStatMap *m, uint16_t origin);
	RttdFlowStat *rttd_fsm_emplace(RttdFlowStatMap *m, uint16_t origin, uint16_t via, uint32_t flow, bool restricted);
	void rttd_fsm_assign_shares(RttdFlowStatMap *m, uint16_t origin, uint32_t unrestricted, const uint32_t *keys, const uint16_t *vias, size_t count);
	void rttd_fsm_erase(RttdFlowStatMap *m, uint16_t origin);
	void rttd_fsm_clear(RttdFlowStatMap *m);
	void rttd_fsm_add_flow(RttdFlowStatMap *m, uint16_t origin, uint16_t via, uint32_t flow);
	void rttd_fsm_pass_on_flow(RttdFlowStatMap *m, uint16_t origin, uint16_t via, uint32_t flow);
	void rttd_fsm_finalize_local_consumption(RttdFlowStatMap *m, uint16_t self_station);
	void rttd_fsm_delete_flows(RttdFlowStatMap *m, uint16_t via, void *ctx, void (*erased)(void *ctx, uint16_t origin));
	void rttd_fsm_restrict_flows(RttdFlowStatMap *m, uint16_t via);
	void rttd_fsm_release_flows(RttdFlowStatMap *m, uint16_t via);
	uint32_t rttd_fsm_get_flow(const RttdFlowStatMap *m);
	uint32_t rttd_fsm_get_flow_via(const RttdFlowStatMap *m, uint16_t via);
	uint32_t rttd_fsm_get_flow_from(const RttdFlowStatMap *m, uint16_t from);
	uint32_t rttd_fsm_get_flow_from_via(const RttdFlowStatMap *m, uint16_t from, uint16_t via);
	void rttd_fsm_insert_missing(RttdFlowStatMap *m, RttdFlowStatMap *other);
}

/* rust/openrttd/src/town/growth.rs */
/** What the town growth needs from C++ (town::growth::GrowthHost). */
struct RttdGrowthHost {
	Randomizer *random;
	bool (*build_road)(uint32_t tile, uint8_t bits, uint16_t town, uint8_t mode);
	bool (*landscape_clear_test)(uint32_t tile);
	bool (*terraform_exec)(uint32_t tile, uint8_t slope);
	bool (*terraform_town_tile)(uint32_t tile, uint8_t edges, bool dir);
	bool (*build_bridge)(uint32_t tile, uint32_t end, uint8_t bridge_type);
	bool (*build_tunnel)(uint32_t tile);
	bool (*try_build_house)(void *town, uint32_t tile, uint8_t modes);
	uint8_t (*foundation_slope)(uint32_t tile);
	bool (*has_tile_water_ground)(uint32_t tile);
	bool (*is_water_tile)(uint32_t tile);
	bool (*is_sea)(uint32_t tile);
	uint8_t (*road_type_flags)(uint8_t rt);
	uint8_t (*town_road_type)();
	uint32_t (*population)(void *town);
	const bool *allow_town_level_crossings;
	const bool *build_on_slopes;
	const bool *generating_world;
	const uint8_t *game_mode;
};
/** The town to grow (town::growth::GrowthTown). */
struct RttdGrowthTown {
	void *town;
	uint32_t xy;
	uint16_t index;
	uint8_t layout;
	uint32_t num_houses;
};

extern "C" {
	void rttd_town_growth_init(RttdGrowthHost h);
	bool rttd_town_grow(const RttdGrowthTown *t, uint8_t modes);
}

/* rust/openrttd/src/town/houses.rs */
/** The properties of a house spec used to choose houses (town::houses::HouseInfo). */
struct RttdHouseInfo {
	int32_t min_year;
	int32_t max_year;
	uint16_t availability;
	uint8_t building_flags;
	uint8_t probability;
	bool enabled;
	bool overridden;
	bool historical;
	bool allow_construction_callback;
};
/** What the house placement needs from C++ (town::houses::HouseHost). */
struct RttdHouseHost {
	uint32_t (*num_houses)();
	RttdHouseInfo (*house_info)(uint16_t house);
	bool (*counter_full)(void *town, uint16_t house);
	bool (*allow_construction)(void *town, uint16_t house, uint32_t tile, uint8_t random_bits);
	void (*build_house)(void *town, uint32_t tile, uint16_t house, uint8_t random_bits);
	bool (*landscape_clear_test)(uint32_t tile);
	uint8_t (*highest_snow_line)();
	const uint8_t *landscape;
	const int32_t *calendar_year;
	const bool *generating_world;
	const uint8_t *game_mode;
};
/** The town a house is built for (town::houses::HouseTown). */
struct RttdHouseTown {
	void *town;
	uint8_t *flags;
	uint32_t squared_town_zone_radius[5];
	uint32_t xy;
	uint8_t layout;
	uint8_t fund_buildings_months;
};

extern "C" {
	void rttd_town_houses_init(RttdHouseHost h);
	bool rttd_town_try_build_house(const RttdHouseTown *t, uint32_t tile, uint8_t modes);
	uint16_t rttd_town_radius_group(const RttdHouseTown *t, uint32_t tile);
}

/* rust/openrttd/src/industry/build.rs */
struct RttdIndustryBuildData; ///< IndustryBuildData (industry::build::IndustryBuildData has the same layout).
/** What the industry generation needs from C++ (industry::build::IndustryBuildHost). */
struct RttdIndustryBuildHost {
	Randomizer *random;
	uint32_t (*generation_probability)(uint8_t it, bool water, bool *force_at_least_one);
	uint32_t (*game_play_probability)(uint8_t it, uint8_t *min_number);
	uint32_t (*number_of_industries)();
	uint32_t (*scale_by_land_proportion)(uint32_t n);
	void (*set_generating_progress)(bool water, uint32_t total);
	void (*increase_generating_progress)(bool water);
	void *(*create_new_industry)(uint32_t tile, uint8_t it, uint8_t creation_type, bool as_owner_none);
	void (*advertise_opening)(void *industry);
	uint16_t (*type_count)(uint8_t it);
	uint32_t (*total_industries)();
	bool (*in_recession)();
	void (*change_random_industry)();
	uint32_t (*scale_by_size)(uint32_t n);
	const uint8_t *industry_density;
	const uint8_t *game_mode;
};

extern "C" {
	void rttd_industry_build_init(RttdIndustryBuildHost h);
	void rttd_industry_generate(RttdIndustryBuildData *builder);
	void rttd_industry_builder_reset(RttdIndustryBuildData *builder);
	void rttd_industry_builder_monthly(RttdIndustryBuildData *builder);
	void rttd_industry_builder_try_build(RttdIndustryBuildData *builder);
	void rttd_industry_builder_daily(RttdIndustryBuildData *builder, uint16_t change_loop);
}

/* rust/openrttd/src/industry/production.rs */
/** The industry spec properties used by the production changes (industry::production::ProductionSpec). */
struct RttdProductionSpec {
	uint32_t production_up_text;
	uint32_t production_down_text;
	uint32_t closure_text;
	uint8_t life_type;
	bool original_economy;
	bool monthly_callback;
	bool random_callback;
	bool dont_increase_production;
	bool no_pax_production_clamp;
};
/** A produced cargo slot (industry::production::ProducedSlot). */
struct RttdProducedSlot {
	uint8_t cargo;
	bool valid;
	bool passengers;
	uint8_t rate;
	uint8_t pct_transported_last_month;
};
/** The industry whose production changes (industry::production::ProductionIndustry). */
struct RttdProductionIndustry {
	void *industry;
	uint8_t *prod_level;
	int32_t last_prod_year;
	uint8_t ctlflags;
	uint8_t num_produced;
	RttdProductionSpec spec;
};
/** What the production changes need from C++ (industry::production::ProductionHost). */
struct RttdProductionHost {
	Randomizer *random;
	uint16_t (*grf_callback)(void *industry, bool monthly, uint32_t *custom_str, uint8_t *level);
	RttdProducedSlot (*produced)(void *industry, uint8_t slot);
	void (*set_rate)(void *industry, uint8_t slot, uint8_t rate);
	void (*report_change)(void *industry, uint8_t cargo, int32_t percent);
	void (*recompute_multipliers)(void *industry);
	bool (*close_down_protected)(void *industry);
	void (*closing)(void *industry);
	void (*news)(void *industry, uint32_t str, bool closeit);
	const uint8_t *economy_type;
	const uint8_t *landscape;
	const int32_t *economy_year;
};

extern "C" {
	void rttd_industry_production_init(RttdProductionHost h);
	void rttd_industry_change_production(const RttdProductionIndustry *i, bool monthly);
}

/* rust/openrttd/src/town/rates.rs */
/** The growth and rating state of a town (town::rates::RateTown). */
struct RttdRateTown {
	void *town;
	uint16_t *growth_rate;
	uint16_t *grow_counter;
	uint8_t *flags;
	int16_t *ratings;
	uint32_t num_houses;
	uint8_t fund_buildings_months;
	bool larger_town;
};
/** A station near a town (town::rates::NearStation). */
struct RttdNearStation {
	bool active;
	bool owner_is_company;
	uint8_t owner;
};
/** What the town rates need from C++ (town::rates::RatesHost). */
struct RttdRatesHost {
	void (*stations_near)(void *town, void *ctx, void (*f)(void *ctx, RttdNearStation st));
	bool (*goals_reached)(void *town);
	uint16_t (*valid_companies)();
	bool (*grow)(void *town, uint8_t modes);
	void (*view_dirty)(void *town);
	void (*authority_dirty)(void *town);
	const uint8_t *town_growth_rate;
	const bool *allow_town_roads;
};

extern "C" {
	void rttd_town_rates_init(RttdRatesHost h);
	void rttd_town_update_growth_rate(const RttdRateTown *t);
	void rttd_town_update_growth(const RttdRateTown *t);
	void rttd_town_update_rating(const RttdRateTown *t);
	void rttd_town_tick(const RttdRateTown *t);
}


/* Periodic station handling (rust/openrttd/src/station/tick.rs). */
struct RttdGoods; ///< A GoodsEntry.
/** The counters after the history of GoodsEntry::CargoHistoryData. */
struct RttdHistoryCounters {
	uint32_t accumulated_waiting;
	uint32_t supply;
	uint32_t lost;
	uint32_t accepted;
};
/** A station for the periodic handling (station::tick::TickStation). */
struct RttdTickStation {
	void *st;
	RttdGoods *goods; ///< NUM_CARGO entries, null for waypoints.
	const uint8_t *facilities;
	uint8_t *delete_ctr;
	uint8_t *time_since_load;
	uint8_t *time_since_unload;
	const uint8_t *last_vehicle_type;
	uint16_t index;
	bool statue;
};
/** What the periodic station handling needs from C++ (station::tick::TickHost). */
struct RttdTickHost {
	uint64_t (*cargo_specs)();
	int32_t (*rating_callback)(void *st, uint8_t cargo);
	RttdHistoryCounters *(*goods_history)(RttdGoods *ge);
	RttdGoods *(*station_goods)(uint16_t station, uint8_t cargo);
	void (*view_dirty)(uint16_t station, bool whole);
	void (*delete_stale_links)(void *st);
	void (*delete_station)(void *st);
	void (*watched_cargo)(void *st, uint64_t cargoes);
	bool (*acceptance_around)(void *st, uint32_t *acceptance);
	uint64_t (*passenger_cargoes)();
	struct RttdLinkGraph *(*lg_graph)(uint16_t lg);
	void (*acceptance_changed)(void *st, bool show_msg, uint64_t accepts, uint64_t rejects);
	void (*animate)(void *st);
	const bool *selectgoods;
	const bool *cheat_rating;
	const uint64_t *tick_counter;
	struct Randomizer *random;
};

extern "C" {
	void rttd_station_tick_init(RttdTickHost h);
	void rttd_station_tick(const RttdTickStation *st);
	void rttd_station_update_acceptance(const RttdTickStation *st, bool show_msg);
}


/* Station cargo and link handling (rust/openrttd/src/station/links.rs). */
struct RttdFlowStatMap;
struct RttdStationCargoList;
struct CargoPacket;
/** What the station cargo and link handling needs from C++ (station::links::LinksHost). */
struct RttdLinksHost {
	RttdGoods *(*station_goods)(uint16_t station, uint8_t cargo);
	uint32_t (*station_xy)(uint16_t station);
	RttdStationCargoList *(*create_data)(RttdGoods *ge);
	RttdFlowStatMap *(*goods_flows)(RttdGoods *ge);
	uint16_t (*lg_create)(uint8_t cargo);
	RttdLinkGraph *(*lg_graph)(uint16_t lg);
	uint16_t (*lg_add_node)(uint16_t lg, uint16_t station);
	void (*lg_merge)(uint16_t lg, uint16_t other);
	int32_t (*lg_last_compression)(uint16_t lg);
	void (*lg_compress)(uint16_t lg);
	bool (*manual_distribution)(uint8_t cargo);
	void (*stale_link_vehicles)(uint16_t from, uint16_t to, void *ctx, void (*push)(void *ctx, void *v));
	void (*refresh_vehicle)(void *v);
	void *(*next_shared)(void *v);
	void (*reroute_loading)(uint16_t station, uint8_t cargo, uint16_t avoid, uint16_t avoid2, const RttdGoods *ge);
	bool (*can_allocate_packet)();
	CargoPacket *(*create_packet)(uint16_t station, uint16_t amount, uint16_t source_id, uint8_t source_type);
	void (*new_cargo)(void *st, uint8_t cargo, bool first_rating);
	RttdGoods *(*station_goods_if_valid)(uint16_t station, uint8_t cargo);
	void (*clear_data)(RttdGoods *ge);
	void (*invalidate_view)(uint16_t station, uint8_t cargo);
	const int32_t *date;
	const bool *selectgoods;
};
/** A station that may receive cargo (station::links::MoveStation). */
struct RttdMoveStation {
	void *st;
	RttdGoods *goods;
	uint16_t index;
	uint8_t owner;
	uint8_t facilities;
	bool exclusive_other;
};

/** A node of a finished link graph job (station::links::JobNode). */
struct RttdJobNode {
	uint16_t station;
	RttdFlowStatMap *flows;
	uint32_t edge_start;
	uint32_t edge_count;
};
/** The planned flow over an edge of a finished link graph job (station::links::JobEdge). */
struct RttdJobEdge {
	uint16_t dest_node;
	uint32_t flow;
};

extern "C" {
	void rttd_station_links_init(RttdLinksHost h);
	void rttd_linkgraph_finalise_job(uint16_t lg, uint8_t cargo, bool manual, const RttdJobNode *nodes, size_t n_nodes, const RttdJobEdge *edges, size_t n_edges);
	void rttd_station_reroute_cargo(uint16_t station, uint8_t cargo, uint16_t avoid, uint16_t avoid2);
	void rttd_station_delete_stale_links(uint16_t station);
	void rttd_station_increase_stats(uint16_t station, uint8_t cargo, uint16_t next, uint32_t capacity, uint32_t usage, uint32_t time, uint8_t modes);
	uint32_t rttd_station_move_goods(uint8_t cargo, uint32_t amount, uint16_t source_id, uint8_t source_type, const RttdMoveStation *stations, size_t n, uint8_t exclusivity, bool passengers);
}


/* Train path reservation (rust/openrttd/src/rail/reserve.rs). */
/** The C++ parts of the train path reservation (rail::reserve::ReserveHost). */
struct RttdReserveHost {
	bool (*tunnel_bridge_is_free)(uint32_t tile, uint32_t end, const void *v);
};
/** The state of a train to free its reservation (rail::reserve::FreeReservationTrain). */
struct RttdFreeReservationTrain {
	const void *v;
	uint8_t owner;
	uint64_t railtypes;
	uint32_t tile;
	uint8_t trackdir;
	bool entering_depot;
};
/** The result of extending a reservation (rail::reserve::ExtendResult). */
struct RttdExtendResult {
	struct {
		uint32_t tile;
		uint8_t trackdir;
		bool okay;
	} info; ///< A PBSTileInfo.
	uint8_t new_tracks;
	uint8_t enterdir;
	bool choice;
};

extern "C" {
	void rttd_train_reserve_init(RttdReserveHost h);
	void rttd_train_clear_path_reservation(const void *v, uint32_t tile, uint8_t trackdir);
	void rttd_train_free_reservation(const RttdFreeReservationTrain *t);
	RttdExtendResult rttd_train_extend_reservation(uint8_t owner, uint64_t railtypes, uint64_t safe_railtypes, uint32_t tile, uint8_t trackdir, bool forbid_90deg);
}


/* General economy (rust/openrttd/src/economy/prices.rs). */
struct RttdEconomy; ///< An Economy.
struct RttdPriceBaseSpec; ///< A PriceBaseSpec.
extern "C" {
	bool rttd_economy_add_inflation(RttdEconomy *e, bool check_year, int32_t year);
	void rttd_economy_recompute_prices(RttdEconomy *e, uint32_t max_loan, uint8_t vehicle_costs, uint8_t construction_cost, const RttdPriceBaseSpec *specs, const int8_t *multipliers, int64_t *prices, size_t n);
	uint8_t rttd_economy_fluctuations(RttdEconomy *e, bool fluctuating, struct Randomizer *random);
	int64_t rttd_economy_interest(int64_t loan, int64_t available_money, uint8_t interest_rate, uint8_t month, int64_t station_value, int64_t *other);
}


/* Performance rating (rust/openrttd/src/economy/score.rs). */
struct RttdCompanyEconomyEntry; ///< A CompanyEconomyEntry.
/** What C++ counts for the score of a company (economy::score::ScoreInput). */
struct RttdScoreInput {
	uint32_t profitable_vehicles;
	int64_t min_profit;
	uint32_t station_facilities;
	uint32_t num_valid_stat_ent;
	int64_t money;
	int64_t current_loan;
};
extern "C" {
	int32_t rttd_company_score(const RttdScoreInput *i, const RttdCompanyEconomyEntry *old_economy, size_t n, int64_t (*parts)[10]);
}


/* Monthly company statistics (rust/openrttd/src/economy/company.rs). */
/** The infrastructure of a company and its maintenance prices (economy::company::MaintenanceInput). */
struct RttdMaintenanceInput {
	const uint32_t *rail;
	const uint32_t *road;
	uint32_t signal;
	uint32_t water;
	uint32_t station;
	const uint16_t *rail_multipliers;
	const uint16_t *road_multipliers;
	uint64_t road_is_road;
	uint32_t rail_types;
	uint32_t road_types;
	int64_t price_rail;
	int64_t price_road;
	int64_t price_water;
	int64_t price_station;
	int64_t airport;
};
/** A month of bankruptcy (economy::company::BankruptStep). */
struct RttdBankruptStep {
	uint8_t action;
	bool admin_update;
};
extern "C" {
	int64_t rttd_company_maintenance(const RttdMaintenanceInput *i);
	RttdBankruptStep rttd_company_bankrupt_step(bool infinite_money, int64_t money, int64_t loan, int64_t max_loan, uint8_t *months);
	void rttd_company_quarter_rollover(RttdCompanyEconomyEntry (*old)[24], RttdCompanyEconomyEntry *cur, uint8_t *num_valid);
}


/* Vehicle breakdowns (rust/openrttd/src/vehicle/breakdown.rs). */
/** A vehicle for the breakdown handling (vehicle::breakdown::BreakdownVehicle). */
struct RttdBreakdownVehicle {
	void *v;
	uint16_t *reliability;
	uint16_t reliability_spd_dec;
	uint8_t *breakdown_ctr;
	uint8_t *breakdown_delay;
	uint8_t *breakdown_chance;
	uint8_t *breakdowns_since_last_service;
	uint16_t *cur_speed;
	uint16_t engine_reliability;
	uint8_t vtype;
	bool loading;
	bool stopped;
	uint8_t tick_counter;
};
/** The settings of the breakdowns (vehicle::breakdown::BreakdownSettings). */
struct RttdBreakdownSettings {
	uint8_t breakdowns;
	bool no_servicing_if_no_breakdowns;
	bool menu;
};
/** The C++ parts of Vehicle::HandleBreakdown (vehicle::breakdown::BreakdownHost). */
struct RttdBreakdownHost {
	void (*started)(void *v);
	void (*ended)(void *v);
};
extern "C" {
	bool rttd_vehicle_check_breakdown(const RttdBreakdownVehicle *b, const RttdBreakdownSettings *s, struct Randomizer *random);
	bool rttd_vehicle_handle_breakdown(const RttdBreakdownVehicle *b, const RttdBreakdownHost *h);
}


/* Town cargo generation (rust/openrttd/src/town/cargo.rs); the cargo scale is in economy_func.h. */
/** A cargo produced by a town production effect (town::cargo::TownCargo). */
struct RttdTownCargo {
	uint8_t cargo;
	uint16_t multiplier;
};
/** Where generated town cargo goes (town::cargo::TownCargoSink). */
struct RttdTownCargoSink {
	void *ctx;
	void (*generate)(void *ctx, uint8_t cargo, uint32_t amount);
	bool recession;
	uint16_t scale_percentage; ///< RttdCargoScale::percentage.
	bool scale_menu; ///< RttdCargoScale::menu.
};
extern "C" {
	void rttd_headquarters_cargo(const RttdTownCargoSink *sink, uint32_t level, uint8_t passengers, uint8_t mail, struct Randomizer *random);
	void rttd_town_generate_cargo(const RttdTownCargoSink *sink, uint8_t cargo, uint32_t amount, bool affected_by_recession, struct Randomizer *random);
	void rttd_town_generate_house_cargo(const RttdTownCargoSink *sink, const RttdTownCargo *cargoes, size_t n, uint8_t rate, bool binomial, struct Randomizer *random);
}


/* Engine reliability (rust/openrttd/src/vehicle/engine.rs). */
/** The reliability state of an engine model (vehicle::engine::EngineReliability). */
struct RttdEngineReliability {
	int32_t age;
	bool available;
	bool never_expire;
	int32_t base_life;
	int8_t retire_early;
	uint16_t duration_phase_1;
	uint16_t duration_phase_2;
	uint16_t duration_phase_3;
	uint16_t reliability_start;
	uint16_t reliability_max;
	uint16_t reliability_final;
	uint16_t *reliability;
};
/** The random parameters of StartupOneEngine (vehicle::engine::EngineStartup). */
struct RttdEngineStartup {
	uint32_t intro_random;
	uint16_t reliability_start;
	uint16_t reliability_max;
	uint16_t reliability_final;
	uint16_t duration_phase_1;
	uint16_t duration_phase_2;
	uint16_t duration_phase_3;
};
extern "C" {
	uint8_t rttd_engine_calc_reliability(const RttdEngineReliability *e);
	RttdEngineStartup rttd_engine_startup_random(uint32_t intro_seed, uint32_t reliability_seed, int32_t base_life);
}


/* Train speed limits (rust/openrttd/src/vehicle/train_speed.rs). */
/** The curve properties of a train (vehicle::train_speed::CurveInput). */
struct RttdCurveInput {
	const uint8_t *directions;
	const uint8_t *lengths;
	size_t count;
	uint8_t curve_speed;
	bool tilt;
	int16_t curve_speed_mod;
};
extern "C" {
	uint16_t rttd_train_curve_speed_limit(const RttdCurveInput *i);
	int32_t rttd_train_stop_location(int32_t station_length, int32_t total_length, uint8_t order_location, uint8_t front_length, bool driving_backwards);
}


/* Terraforming model (rust/openrttd/src/landscape/terraform.rs). */
struct RttdTerraformer; ///< The state of a terraforming in Rust.
/** The outcome of the terraforming model (landscape::terraform::TerraformResult). */
struct RttdTerraformResult {
	uint8_t error; ///< 0: none, 1: sea level, 2: too high, 3: same height, 4: edge of the map.
	uint32_t error_tile;
	int64_t cost;
};
/** A new height (tile, height). */
struct RttdTerraformHeight {
	uint32_t tile;
	int32_t height;
};
extern "C" {
	RttdTerraformer *rttd_terraform_model(uint32_t tile, uint8_t slope, bool dir_up, int32_t height_limit, bool freeform_edges, int64_t price, RttdTerraformResult *result);
	void rttd_terraform_free(RttdTerraformer *ts);
	int32_t rttd_terraform_height(const RttdTerraformer *ts, uint32_t tile);
	const uint32_t *rttd_terraform_dirty(const RttdTerraformer *ts, size_t *len);
	const RttdTerraformHeight *rttd_terraform_heights(const RttdTerraformer *ts, size_t *len);
}


/* Flooding (rust/openrttd/src/map/water.rs). */
/** The C++ parts of the flooding (map::water::FloodHost). */
struct RttdFloodHost {
	uint8_t (*foundation_slope)(uint32_t tile, int32_t *z);
	void (*flood)(uint32_t tile);
	void (*dry_up)(uint32_t tile);
};
extern "C" {
	uint8_t rttd_flooding_behaviour(uint32_t tile);
	void rttd_tile_loop_water(uint32_t tile, const RttdFloodHost *h);
}


/* Industry production (rust/openrttd/src/industry/produce.rs); RttdCargoScale is in economy_func.h. */
struct RttdProducedCargo; ///< An Industry::ProducedCargo.
struct RttdCargoScale;
/** Where the cargo of an industry goes (industry::produce::IndustryCargoSink). */
struct RttdIndustryCargoSink {
	void *ctx;
	uint32_t (*move_goods)(void *ctx, uint8_t cargo, uint32_t amount);
};
extern "C" {
	void rttd_industry_produce(RttdProducedCargo *p, size_t n, bool scale, const RttdCargoScale *cargo_scale, struct Randomizer *random);
	bool rttd_industry_transport(RttdProducedCargo *p, size_t n, uint8_t minimal_cargo, bool recession, const RttdIndustryCargoSink *sink);
}


/* Local authority actions (rust/openrttd/src/town/actions.rs). */
/** What decides which actions a company can perform in a town (town::actions::ActionInput). */
struct RttdTownActionInput {
	bool spectator;
	bool bribe;
	bool exclusive_rights;
	bool fund_buildings;
	bool fund_roads;
	uint8_t unwanted;
	int16_t rating;
	bool has_statue;
	uint8_t exclusivity;
	uint8_t exclusive_counter;
	uint8_t current_company;
	int64_t available_money;
	int64_t price;
};
extern "C" {
	uint8_t rttd_town_action_mask(const RttdTownActionInput *i);
	uint8_t rttd_town_action_cost(uint8_t action);
	uint16_t rttd_town_fund_grow_counter(uint16_t grow_counter, uint16_t growth_rate);
	bool rttd_town_bribe_fails(struct Randomizer *random);
	int32_t rttd_town_change_rating(int32_t rating, int32_t add, int32_t max);
	uint32_t rttd_town_statue_position(const uint32_t *tiles, size_t n, void *ctx, bool (*can_clear)(void *ctx, uint32_t tile));
}


/* Farm fields (rust/openrttd/src/industry/fields.rs). */
/** The environment of the farm fields (industry::fields::FieldEnv). */
struct RttdFieldEnv {
	uint8_t landscape;
	uint8_t snow_line;
	bool freeform_edges;
	void (*mark_dirty)(uint32_t tile);
};
extern "C" {
	void rttd_plant_farm_field(uint32_t tile, uint16_t industry, const RttdFieldEnv *env, struct Randomizer *random);
	void rttd_plant_random_farm_field(uint32_t location, uint16_t w, uint16_t h, uint16_t industry, const RttdFieldEnv *env, struct Randomizer *random);
}


/* Road tile loop (rust/openrttd/src/map/road.rs). */
/** The settings and C++ parts of the road tile loop (map::road::RoadLoopHost). */
struct RttdRoadLoopHost {
	uint8_t landscape;
	uint8_t snow_line;
	bool mod_road_rebuild;
	bool (*foundation_flat)(uint32_t tile);
	bool (*town)(uint32_t tile, uint32_t *xy, uint8_t *road_build_months, uint8_t *zone);
	bool (*no_vehicle)(uint32_t tile);
	void (*road_works_started)(uint32_t tile);
	bool (*clean_up_road)(uint32_t tile);
	void (*update_road_type)(uint32_t tile);
	void (*mark_dirty)(uint32_t tile);
};
extern "C" {
	void rttd_tile_loop_road(uint32_t tile, const RttdRoadLoopHost *h, struct Randomizer *random);
	void rttd_tile_loop_tunnel_bridge(uint32_t tile, uint8_t landscape, uint8_t snow_line, void (*mark_dirty)(uint32_t tile));
}


/* Rail tile loop (rust/openrttd/src/map/rail_ground.rs). */
/** The settings and C++ parts of the rail tile loop (map::rail_ground::RailLoopHost). */
struct RttdRailLoopHost {
	uint8_t landscape;
	uint8_t snow_line;
	void (*tile_loop_water)(uint32_t tile);
	uint8_t (*rail_foundation)(uint8_t slope, uint8_t tracks);
	bool (*is_owned_land)(uint32_t tile);
	void (*mark_dirty)(uint32_t tile);
};
extern "C" {
	void rttd_tile_loop_rail(uint32_t tile, const RttdRailLoopHost *h);
}


/* House tile loop (rust/openrttd/src/town/tileloop.rs). */
/** The properties of the house on a tile (town::tileloop::HouseTileInfo). */
struct RttdHouseTileInfo {
	bool newgrf;
	uint8_t building_flags;
	uint8_t population;
	uint8_t mail_generation;
	uint8_t minimum_life;
	bool produce_callback;
};
/** The town of a house (town::tileloop::HouseTownInfo). */
struct RttdHouseTownInfo {
	void *town;
	uint32_t xy;
	bool growing;
	uint16_t *time_until_rebuild;
};
/** The settings and C++ parts of the house tile loop (town::tileloop::TownTileHost). */
struct RttdTownTileHost {
	uint8_t cargogen_mode;
	bool allow_town_roads;
	uint64_t tick_counter;
	const RttdTownCargo *passengers;
	size_t n_passengers;
	const RttdTownCargo *mail;
	size_t n_mail;
	void (*house_info)(uint32_t tile, RttdHouseTileInfo *info);
	bool (*newgrf_tile_loop)(uint32_t tile);
	void (*construction_stage_changed)(uint32_t tile);
	void (*completed)(uint32_t tile);
	void (*add_animated)(uint32_t tile);
	void (*town)(uint32_t tile, RttdHouseTownInfo *info);
	void (*newgrf_cargo)(uint32_t tile, uint32_t r, const RttdTownCargoSink *sink);
	bool (*can_delete)(uint32_t tile);
	void (*clear_house)(void *town, uint32_t tile);
	void (*try_build_house)(void *town, uint32_t tile, uint8_t modes);
	void (*mark_dirty)(uint32_t tile);
};
extern "C" {
	void rttd_tile_loop_town(uint32_t tile, const RttdTownTileHost *h, const RttdTownCargoSink *sink, struct Randomizer *random);
}


/* Effect vehicles (rust/openrttd/src/vehicle/effect.rs). */
/** An effect vehicle (vehicle::effect::EffectView). */
struct RttdEffectView {
	void *v;
	uint8_t subtype;
	int32_t *x_pos;
	int32_t *y_pos;
	int32_t *z_pos;
	uint8_t *progress;
	uint16_t *animation_state;
	uint8_t *animation_substate;
	uint8_t *spritenum;
	uint32_t *sprite;
};
/** The C++ parts of the effect vehicles (vehicle::effect::EffectHost). */
struct RttdEffectHost {
	void (*del)(void *v);
	void (*update)(void *v);
	void (*bubble_sound)(void *v, bool success);
	bool (*is_bubble_catcher)(uint32_t tile);
	void (*add_animated)(uint32_t tile);
};
extern "C" {
	void rttd_effect_init(const RttdEffectView *v, struct Randomizer *random);
	bool rttd_effect_tick(const RttdEffectView *v, const RttdEffectHost *h, struct Randomizer *random);
}


/* Main loop of trains (rust/openrttd/src/vehicle/train_loco.rs). */
/** The state of the front engine of a train (vehicle::train_loco::LocoView). */
struct RttdLocoView {
	void *v;
	uint8_t *vehstatus;
	uint16_t *flags;
	uint8_t *force_proceed;
	uint16_t *cur_speed;
	uint8_t *subspeed;
	uint16_t *wait_counter;
	uint8_t *progress;
};
/** The settings and the C++ steps of TrainLocoHandler (vehicle::train_loco::LocoHost). */
struct RttdLocoHost {
	uint8_t wait_for_pbs_path;
	bool reverse_at_signals;
	uint8_t path_backoff_interval;
	uint8_t (*order_type)(void *v);
	bool (*handle_crashed)(void *v);
	void (*dirty_button)(void *v);
	bool (*handle_breakdown)(void *v);
	void (*reverse)(void *v);
	bool (*process_orders)(void *v);
	bool (*check_reverse)(void *v);
	void (*leaving_station)(void *v);
	void (*handle_loading)(void *v, bool mode);
	bool (*stay_in_depot)(void *v);
	void (*visual_effect)(void *v);
	void (*check_next_tile)(void *v);
	bool (*try_path_reserve)(void *v);
	void (*stuck_news)(void *v);
	void (*free_order)(void *v);
	int32_t (*update_speed)(void *v);
	void (*invalidate_view)(void *v);
	int32_t (*advance_distance)(void *v);
	void (*set_last_speed)(void *v);
	bool (*check_line_ends)(void *v);
	bool (*controller_step)(void *v);
	void (*via_orders)(void *v);
	void (*update_viewports)(void *v);
};
extern "C" {
	bool rttd_train_loco_handler(const RttdLocoView *t, const RttdLocoHost *h, bool mode);
}


/* Start of disasters (rust/openrttd/src/vehicle/disaster.rs). */
/** An industry that can be targeted by a disaster (vehicle::disaster::DisasterIndustry). */
struct RttdDisasterIndustry {
	void *industry;
	uint32_t tile;
};
/** The C++ parts of starting disasters (vehicle::disaster::DisasterHost). */
struct RttdDisasterHost {
	bool (*can_allocate)(uint32_t n);
	void *(*create)(int32_t x, int32_t y, uint8_t direction, uint8_t subtype);
	void (*set_next)(void *v, void *u);
	void (*set_dest_tile)(void *v, uint32_t tile);
	int32_t (*airport_x)();
	void (*industries)(uint8_t kind, void *ctx, void (*push)(void *ctx, RttdDisasterIndustry i));
	void (*subsidence_news)(void *industry);
	void (*clear_square)(uint32_t tile);
	bool freeform_edges;
};
extern "C" {
	uint16_t rttd_disaster_reset_delay(struct Randomizer *random);
	void rttd_disaster_daily(uint16_t *delay, bool disasters, int32_t year, const RttdDisasterHost *h, struct Randomizer *random);
}


/* Movement of disaster vehicles (rust/openrttd/src/vehicle/disaster.rs). */
/** A disaster vehicle (vehicle::disaster::DisasterView). */
struct RttdDisasterView {
	void *v;
	uint8_t subtype;
	int32_t *x_pos;
	int32_t *y_pos;
	int32_t *z_pos;
	uint8_t *tick_counter;
	uint16_t *state;
	int32_t *age;
	uint32_t *image_override;
	uint8_t *direction;
	uint32_t *tile;
	uint32_t *dest_tile;
	uint32_t big_ufo_destroyer_target;
	uint32_t *sprite;
};
/** A road vehicle targeted by the small UFO (vehicle::disaster::UfoTarget). */
struct RttdUfoTarget {
	int32_t x_pos;
	int32_t y_pos;
	int32_t z_pos;
	bool hidden;
	bool broken_down;
};
/** The C++ parts of the movement of disaster vehicles (vehicle::disaster::DisasterTickHost). */
struct RttdDisasterTickHost {
	void (*new_pos)(void *v, int32_t *x, int32_t *y);
	int32_t (*flight_level)(void *v);
	void (*update_position)(void *v, int32_t x, int32_t y, int32_t z);
	void (*update_viewport)(void *v);
	uint8_t (*direction_towards)(void *v, int32_t x, int32_t y);
	void (*del)(void *v);
	int32_t (*slope_pixel_z)(int32_t x, int32_t y);
	void (*effect_rel)(void *v, int32_t x, int32_t y, int32_t z, uint8_t kind);
	void (*effect_above)(int32_t x, int32_t y, int32_t z, uint8_t kind);
	void (*explosion_sound)(void *v);
	bool (*is_airport_tile)(uint32_t tile);
	void (*zeppelin_news)(uint32_t tile);
	void (*airport_blocks)(uint32_t tile, bool block);
	uint32_t (*road_vehicle_count)();
	bool (*ufo_pick_target)(void *v, uint32_t n);
	void (*ufo_target)(uint32_t id, RttdUfoTarget *t);
	void (*ufo_break_down)(uint32_t id);
	void (*ufo_crash)(uint32_t id);
	uint8_t (*industry_at)(uint32_t tile, uint8_t kind, uint32_t *industry);
	uint32_t (*industry_tile)(uint32_t industry);
	void (*destruct_industry)(uint32_t industry, uint8_t kind);
	bool (*big_ufo_lands)(void *v);
	uint32_t (*train_target_count)();
	uint32_t (*train_target_tile)(uint32_t n);
	int32_t (*destroyer_target_x)(uint32_t id);
	void (*destroy_target)(uint32_t id);
	void (*clear_square)(uint32_t tile);
	bool (*water_all_tracks)(uint32_t tile);
	bool freeform_edges;
};
extern "C" {
	bool rttd_disaster_tick(const RttdDisasterView *v, const RttdDisasterTickHost *h, struct Randomizer *random);
}


/* Track choice of trains (rust/openrttd/src/rail/choose.rs). */
/** The moving front of a train (rail::choose::MovingFront). */
struct RttdMovingFront {
	uint32_t tile;
	uint8_t trackdir;
	bool in_depot;
};
/** The rail properties of a train (rail::choose::ChooseTrain). */
struct RttdChooseTrain {
	void *v;
	uint8_t owner;
	uint64_t compatible_railtypes;
	uint64_t all_compatible_railtypes;
};
/** The settings and C++ parts of the track choice (rail::choose::ChooseHost). */
struct RttdChooseHost {
	bool reserve_paths;
	bool forbid_90deg;
	void (*moving_front)(void *v, RttdMovingFront *mf);
	struct RttdPbsTileInfo (*follow_reservation)(void *v, bool *other_train);
	void (*mark_stuck)(void *v);
	void (*free_reservation)(void *v);
	void (*mark_dirty)(uint32_t tile);
	void (*mark_reservation_dirty)(uint32_t tile);
	void (*service_and_orders)(void *v);
	void *(*orders_save)(void *v);
	bool (*orders_switch)(void *saver, bool skip_first);
	void (*orders_restore)(void *saver);
	void (*orders_free)(void *saver);
	uint8_t (*destination_step)(void *v);
	uint8_t (*pathfind)(void *v, uint32_t tile, uint8_t enterdir, uint8_t tracks, bool *path_found, bool reserve, struct RttdPbsTileInfo *dest, uint32_t *final_dest);
	void (*pathfinding_result)(void *v, bool path_found);
	bool (*reserve_safe_track)(void *v, uint32_t tile, uint8_t trackdir, bool override_railtype);
	uint16_t (*rail_trackdirs)(uint32_t tile);
	void (*nearest_depot)(void *v, uint32_t final_dest);
	void (*clear_stuck)(void *v, bool reset_wait);
};
extern "C" {
	uint8_t rttd_train_choose_track(const RttdChooseTrain *t, const RttdChooseHost *h, uint32_t tile, uint8_t enterdir, uint8_t tracks, bool force_res, bool *got_reservation, bool mark_stuck);
	bool rttd_train_try_path_reserve(const RttdChooseTrain *t, const RttdChooseHost *h, bool mark_as_stuck, bool first_tile_okay);
}


/* Airport state handlers (rust/openrttd/src/vehicle/aircraft_states.rs). */
/** An aircraft (vehicle::aircraft_states::AircraftView). */
struct RttdAircraftView {
	void *v;
	uint8_t subtype;
	uint8_t *state;
	uint8_t *pos;
	uint8_t *previous_pos;
	uint16_t *cur_speed;
	uint8_t *subspeed;
	uint8_t *flags;
	uint16_t *targetairport;
};
/** The C++ parts of the airport state handlers (vehicle::aircraft_states::AircraftStateHost). */
struct RttdAircraftStateHost {
	const struct RttdAirportFta *(*fta)(uint16_t station);
	uint64_t *(*blocks)(uint16_t station);
	bool (*has_hangar)(uint16_t station);
	uint8_t (*order_type)(void *v);
	uint16_t (*order_destination)(void *v);
	void (*free_order)(void *v);
	bool (*stopped)(void *v);
	bool (*crashed)(void *v);
	bool (*waiting_for_unbunching)(void *v);
	void (*enters_terminal)(void *v);
	void (*enter_depot)(void *v);
	void (*helipad_service)(void *v);
	void (*leave_hangar)(void *v);
	void (*play_sound)(void *v);
	void (*update_delta_xy)(void *v);
	void (*next_airport_pos)(void *v);
	void (*automatic_servicing)(void *v);
	bool (*may_land)(void *v);
	void (*land_airplane)(void *v);
	void (*update_cache)(void *v);
	bool (*controller)(void *v);
	bool (*handle_crashed)(void *v);
	void (*handle_breakdown)(void *v);
	void (*smoke)(void *v, bool mode);
	void (*process_orders)(void *v);
	void (*handle_loading)(void *v, bool mode);
	void (*clear_dest_too_far)(void *v);
	void (*check_range)(void *v);
	bool service_at_helipad;
};
extern "C" {
	bool rttd_aircraft_event_handler(const RttdAircraftView *v, const RttdAircraftStateHost *h, bool mode);
}


/* Catchment geometry of stations (rust/openrttd/src/station/catchment.rs). */
/** The parts of a station that decide its catchment (station::catchment::CatchmentStation). */
struct RttdCatchmentStation {
	uint16_t index;
	uint32_t spread_tile;
	uint16_t spread_w;
	uint16_t spread_h;
	bool modified;
	bool has_bus_stops;
	bool has_truck_stops;
	bool has_train_station;
	bool has_ship_station;
	bool has_airport;
	uint8_t airport_catchment;
};
/** A tile area (station::catchment::Area). */
struct RttdArea {
	uint32_t tile;
	uint16_t w;
	uint16_t h;
};
extern "C" {
	uint32_t rttd_station_catchment_radius(const RttdCatchmentStation *s);
	RttdArea rttd_station_catchment(const RttdCatchmentStation *s, void *ctx, void (*add)(void *ctx, uint32_t tile));
}


/* Construction commands (rust/openrttd/src/command). */
/** The outcome of a command (command::CmdResult). */
struct RttdCmdResult {
	uint8_t status; ///< 0 success, 1 error of the context, 2 error message, 3 CMD_ERROR.
	uint8_t error;
	int64_t cost;
};
/** The parameters of building road (command::road::BuildRoad). */
struct RttdBuildRoad {
	uint32_t tile;
	uint8_t pieces;
	uint8_t rt;
	bool tram;
	uint8_t toggle_drd;
	uint16_t town;
	uint8_t company;
	bool execute;
	bool build_on_slopes;
	bool crossing_with_competitor;
	bool town_or_deity;
	int64_t foundation_price;
};
/** The C++ parts of building road (command::road::BuildRoadHost). */
struct RttdBuildRoadHost {
	void *ctx;
	bool (*check_ownership)(void *ctx, uint8_t owner, uint32_t tile);
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*tunnel_bridge_free)(void *ctx, uint32_t tile, uint32_t end);
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t *cost);
	bool (*convert_road)(void *ctx, uint32_t tile, uint8_t rt, int64_t *cost);
	bool (*road_no_level_crossing)(uint8_t rt);
	bool (*rail_no_level_crossings)(uint8_t railtype);
	bool (*has_power_on_road)(uint8_t enginetype, uint8_t tiletype);
	int64_t (*build_cost)(uint8_t rt);
	uint8_t (*any_road_bits)(uint32_t tile, bool tram);
	uint8_t (*drive_through_axis)(uint32_t tile);
	void (*make_crossing)(uint32_t tile, uint8_t company, uint8_t road_axis, uint8_t rt, bool tram, uint16_t town);
	void (*update_infrastructure)(uint8_t rt, uint8_t owner, int32_t count);
	void (*mark_dirty)(uint32_t tile);
	void (*mark_bridge_dirty)(uint32_t tile);
};
extern "C" {
	RttdCmdResult rttd_cmd_build_road(const RttdBuildRoad *p, const RttdBuildRoadHost *h);
}
/** The parameters of removing road (command::road::RemoveRoad). */
struct RttdRemoveRoad {
	uint32_t tile;
	uint8_t pieces;
	bool tram;
	bool execute;
	bool town_check;
	bool water;
	bool build_on_slopes;
	int64_t foundation_price;
};
/** The C++ parts of removing road (command::road::RemoveRoadHost). */
struct RttdRemoveRoadHost {
	void *ctx;
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*tunnel_bridge_free)(void *ctx, uint32_t tile, uint32_t end);
	bool (*check_allow_remove)(void *ctx, uint32_t tile, uint8_t pieces, uint8_t owner, bool tram, bool town_check);
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t *cost);
	uint8_t (*drive_through_axis)(uint32_t tile);
	int64_t (*clear_cost)(uint8_t rt);
	void (*update_infrastructure)(uint8_t rt, uint8_t owner, int32_t count);
	void (*delete_road_works)(uint32_t tile);
	uint16_t (*closest_town)(uint32_t tile);
	void (*clear_square)(uint32_t tile);
	void (*remove_crossing)(uint32_t tile, uint8_t rt, uint8_t owner, bool tram);
	void (*mark_dirty)(uint32_t tile);
	void (*mark_bridge_dirty)(uint32_t tile);
};
/** The parameters of building or removing long roads (command::road::LongRoad). */
struct RttdLongRoad {
	uint32_t start;
	uint32_t end;
	uint8_t rt;
	uint8_t axis;
	uint8_t drd;
	bool start_half;
	bool end_half;
	bool is_ai;
	bool execute;
	uint32_t map_size_x;
	int64_t money_available;
};
/** The C++ parts of long roads (command::road::LongRoadHost). */
struct RttdLongRoadHost {
	void *ctx;
	bool (*can_connect)(uint32_t tile, uint8_t rt, uint8_t dir);
	uint8_t (*build)(void *ctx, uint32_t tile, uint8_t bits, uint8_t drd, int64_t *cost);
	bool (*remove)(void *ctx, uint32_t tile, uint8_t bits, bool execute, bool town_check, int64_t *cost);
};
/** The outcome of removing long roads (command::road::RemoveLongResult). */
struct RttdRemoveLongResult {
	RttdCmdResult result;
	bool out_of_money;
	uint32_t start;
	uint32_t end;
	bool start_half;
	bool end_half;
};
/** The parameters of building road depots (command::road::RoadDepot). */
struct RttdRoadDepot {
	uint32_t tile;
	uint8_t rt;
	uint8_t dir;
	bool execute;
	bool build_on_slopes;
	int64_t foundation_price;
	int64_t depot_price;
};
/** The C++ parts of building road depots (command::road::RoadDepotHost). */
struct RttdRoadDepotHost {
	void *ctx;
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t base, int64_t *cost);
	uint8_t (*check_bridge_and_pool)(void *ctx, uint32_t tile);
	void (*make_depot)(uint32_t tile, uint8_t rt, uint8_t dir);
	void (*mark_dirty)(uint32_t tile);
};
extern "C" {
	RttdCmdResult rttd_cmd_remove_road(const RttdRemoveRoad *p, const RttdRemoveRoadHost *h);
	RttdCmdResult rttd_cmd_build_long_road(const RttdLongRoad *p, const RttdLongRoadHost *h);
	RttdRemoveLongResult rttd_cmd_remove_long_road(const RttdLongRoad *p, const RttdLongRoadHost *h);
	RttdCmdResult rttd_cmd_build_road_depot(const RttdRoadDepot *p, const RttdRoadDepotHost *h);
}

/** The parameters of building track (command::rail::BuildRail). */
struct RttdBuildRail {
	uint32_t tile;
	uint8_t railtype;
	uint8_t track;
	bool auto_remove_signals;
	bool execute;
	bool deity;
	bool build_on_slopes;
	bool crossing_with_competitor;
	int64_t foundation_price;
	int64_t clear_water_price;
	int64_t clear_rough_price;
};
/** The C++ parts of building track (command::rail::BuildRailHost). */
struct RttdBuildRailHost {
	void *ctx;
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	bool (*check_company_ownership)(void *ctx, uint8_t owner);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*no_train_on_track)(void *ctx, uint32_t tile, uint8_t track);
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t *cost);
	bool (*remove_signal)(void *ctx, uint32_t tile, uint8_t track, int64_t *cost);
	bool (*convert_rail)(void *ctx, uint32_t tile, uint8_t railtype, int64_t *cost);
	bool (*is_compatible_rail)(uint8_t tiletype, uint8_t enginetype);
	bool (*has_power_on_rail)(uint8_t enginetype, uint8_t tiletype);
	bool (*rail_no_level_crossings)(uint8_t railtype);
	bool (*road_no_level_crossing)(uint8_t roadtype);
	int64_t (*rail_build_cost)(uint8_t railtype);
	int64_t (*road_build_cost)(uint8_t roadtype);
	void (*add_rail_infrastructure)(uint8_t owner, uint8_t railtype, int32_t delta);
	void (*make_crossing)(uint32_t tile, uint8_t railtype, uint8_t track, uint32_t new_road_pieces, uint32_t new_tram_pieces);
	void (*make_rail)(uint32_t tile, uint8_t track, uint8_t railtype, bool water_ground);
	void (*track_built)(uint32_t tile, uint8_t track);
};
/** The parameters of removing track (command::rail::RemoveRail). */
struct RttdRemoveRail {
	uint32_t tile;
	uint8_t track;
	bool execute;
	bool water;
	bool bankrupt;
};
/** The C++ parts of removing track (command::rail::RemoveRailHost). */
struct RttdRemoveRailHost {
	void *ctx;
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*no_train_on_track)(void *ctx, uint32_t tile, uint8_t track);
	bool (*remove_signal)(void *ctx, uint32_t tile, uint8_t track, int64_t base, int64_t *cost);
	int64_t (*rail_clear_cost)(uint8_t railtype);
	void (*free_reservation)(void *ctx, uint32_t tile, uint8_t track);
	void (*add_rail_infrastructure)(uint8_t owner, uint8_t railtype, int32_t delta);
	void (*remove_crossing)(void *ctx, uint32_t tile, uint8_t track);
	void (*clear_rail_tile)(uint32_t tile);
	void (*track_removed)(void *ctx, uint32_t tile, uint8_t track, uint8_t owner, bool crossing);
};
/** The parameters of a track drag (command::rail::RailTrack). */
struct RttdRailTrack {
	uint32_t start;
	uint32_t end;
	uint8_t track;
	bool remove;
	bool fail_on_obstacle;
};
/** The C++ parts of a track drag (command::rail::RailTrackHost). */
struct RttdRailTrackHost {
	void *ctx;
	uint8_t (*step)(void *ctx, uint32_t tile, uint8_t track, int64_t *cost);
};
/** The parameters of building train depots (command::rail::TrainDepot). */
struct RttdTrainDepot {
	uint32_t tile;
	uint8_t railtype;
	uint8_t dir;
	bool execute;
	bool build_on_slopes;
	int64_t foundation_price;
	int64_t depot_price;
};
/** The C++ parts of building train depots (command::rail::TrainDepotHost). */
struct RttdTrainDepotHost {
	void *ctx;
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	void (*find_reserving_train)(void *ctx, uint32_t tile, uint8_t track);
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t base, int64_t *cost);
	uint8_t (*check_bridge_and_pool)(void *ctx, uint32_t tile);
	void (*free_reservation)(void *ctx);
	void (*make_depot)(uint32_t tile, uint8_t railtype, uint8_t dir);
	void (*depot_built)(void *ctx, uint32_t tile, uint8_t dir);
	int64_t (*rail_build_cost)(uint8_t railtype);
};
extern "C" {
	uint8_t rttd_rail_foundation(uint8_t tileh, uint8_t bits);
	RttdCmdResult rttd_cmd_build_single_rail(const RttdBuildRail *p, const RttdBuildRailHost *h);
	RttdCmdResult rttd_cmd_remove_single_rail(const RttdRemoveRail *p, const RttdRemoveRailHost *h);
	RttdCmdResult rttd_cmd_rail_track(const RttdRailTrack *p, const RttdRailTrackHost *h);
	RttdCmdResult rttd_cmd_build_train_depot(const RttdTrainDepot *p, const RttdTrainDepotHost *h);
}

/** The C++ parts of building and removing signals (command::rail::SignalHost). */
struct RttdSignalHost {
	void *ctx;
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	void (*find_train)(void *ctx, uint32_t tile, uint8_t track);
	void (*add_signal_infrastructure)(uint8_t owner, int32_t delta);
	bool (*no_vehicle)(uint32_t tile);
	void (*signal_changed)(void *ctx, uint32_t tile, uint8_t track);
};
/** The parameters of building signals (command::rail::BuildSignal). */
struct RttdBuildSignal {
	uint32_t tile;
	uint8_t track;
	uint8_t sigtype;
	uint8_t sigvar;
	bool convert_signal;
	bool skip_existing_signals;
	bool ctrl_pressed;
	uint8_t cycle_start;
	uint8_t cycle_stop;
	uint8_t num_dir_cycle;
	uint8_t signals_copy;
	bool execute;
	int64_t build_price;
	int64_t clear_price;
};
/** The parameters of removing signals (command::rail::RemoveSignal). */
struct RttdRemoveSignal {
	uint32_t tile;
	uint8_t track;
	bool execute;
	bool water;
	int64_t clear_price;
};
/** The C++ parts of a signal drag (command::rail::SignalTrackHost). */
struct RttdSignalTrackHost {
	void *ctx;
	bool (*build)(void *ctx, uint32_t tile, uint8_t track, uint8_t signals, bool skip_existing, bool test_only, int64_t *cost);
};
/** The parameters of a signal drag (command::rail::SignalTrack). */
struct RttdSignalTrack {
	uint32_t start;
	uint32_t end;
	uint8_t track;
	uint8_t sigtype;
	uint8_t sigvar;
	bool remove;
	bool autofill;
	bool minimise_gaps;
	uint8_t signal_density;
};
extern "C" {
	RttdCmdResult rttd_cmd_build_signal(const RttdBuildSignal *p, const RttdSignalHost *h);
	RttdCmdResult rttd_cmd_remove_signal(const RttdRemoveSignal *p, const RttdSignalHost *h);
	RttdCmdResult rttd_cmd_signal_track(const RttdSignalTrack *p, const RttdSignalTrackHost *h, void (*set_style)(void *ctx, uint8_t sigtype, uint8_t sigvar));
}

/** The C++ parts of converting rail types (command::rail::ConvertRailHost). */
struct RttdConvertRailHost {
	void *ctx;
	bool (*area_contains)(void *ctx, uint32_t tile);
	void (*crossing_disallowed)(void *ctx);
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	bool (*no_train_on_trackbits)(void *ctx, uint32_t tile, uint8_t tracks);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*tunnel_bridge_free)(void *ctx, uint32_t tile, uint32_t end);
	bool (*rail_no_level_crossings)(uint8_t railtype);
	bool (*is_compatible_rail)(uint8_t tiletype, uint8_t enginetype);
	int64_t (*convert_cost)(uint8_t from, uint8_t to);
	void (*reroute)(void *ctx, uint32_t tile, uint8_t track, uint8_t totype);
	void (*move_infrastructure)(uint8_t owner, uint8_t from, uint8_t to, uint32_t pieces);
	void (*collect_trains)(void *ctx, uint32_t tile);
	void (*notify_track)(uint32_t tile, uint8_t track);
	void (*depot_windows)(uint32_t tile);
	void (*mark_dirty)(uint32_t tile);
	void (*mark_bridge_dirty)(uint32_t tile);
	void (*reserve_rerouted)(void *ctx);
};
/** The parameters of converting rail types (command::rail::ConvertRail). */
struct RttdConvertRail {
	const uint32_t *tiles;
	uint32_t count;
	uint8_t totype;
	bool execute;
	bool disable_elrails;
};
/** The C++ parts of clearing rail tiles (command::rail::ClearRailHost). */
struct RttdClearRailHost {
	void *ctx;
	bool (*remove_rail)(void *ctx, uint32_t tile, uint8_t track, int64_t *cost);
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	void (*clear_square)(uint32_t tile);
	void (*remove_depot)(uint32_t tile);
};
/** The parameters of clearing rail tiles (command::rail::ClearRail). */
struct RttdClearRail {
	uint32_t tile;
	bool execute;
	bool auto_;
	bool bankrupt;
	uint8_t company;
	bool valid_company;
	bool water;
	int64_t clear_water_price;
	int64_t clear_depot_price;
};
extern "C" {
	RttdCmdResult rttd_cmd_convert_rail(const RttdConvertRail *p, const RttdConvertRailHost *h);
	RttdCmdResult rttd_clear_rail(const RttdClearRail *p, const RttdClearRailHost *h);
}

/** The ramps of a new bridge (command::tunnelbridge::BridgeRamps). */
struct RttdBridgeRamps {
	uint32_t start;
	uint32_t end;
	uint8_t owner;
	uint8_t owner_road;
	uint8_t owner_tram;
	uint32_t bridge_type;
	uint8_t dir;
	uint8_t transport;
	uint8_t railtype;
	uint8_t road_rt;
	uint8_t tram_rt;
	bool pbs_reservation;
};
/** The C++ parts of building bridges and tunnels (command::tunnelbridge::BuildTunnelBridgeHost). */
struct RttdBuildTunnelBridgeHost {
	void *ctx;
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t *cost);
	bool (*check_build_above)(void *ctx, uint32_t tile, uint8_t axis, int32_t height, int64_t *cost);
	bool (*terraform)(void *ctx, uint32_t tile, uint8_t slope, int64_t *cost);
	bool (*has_water_ground)(uint32_t tile);
	int64_t (*bridge_clear_cost)(uint32_t tile);
	uint16_t (*bridge_speed)(uint32_t bridge_type);
	bool (*town_replace)(void *ctx, uint32_t tile, bool slower);
	int64_t (*rail_build_cost)(uint8_t railtype);
	int64_t (*road_build_cost)(uint8_t roadtype);
	void (*add_infrastructure)(uint8_t company, uint8_t transport, uint8_t rt, uint32_t pieces);
	void (*make_ramps)(const RttdBridgeRamps *ramps);
	void (*finish_bridge)(uint32_t start, uint32_t end, uint8_t dir, int32_t z, uint8_t company, bool rail);
	void (*make_tunnel)(uint32_t start, uint32_t end, uint8_t company, uint8_t dir, uint8_t transport, uint8_t railtype, uint8_t road_rt, uint8_t tram_rt);
	void (*set_tunnel_endtile)(uint32_t tile);
};
/** The parameters of building a bridge (command::tunnelbridge::BuildBridge). */
struct RttdBuildBridge {
	uint32_t tile_start;
	uint32_t tile_end;
	uint8_t transport;
	uint32_t bridge_type;
	uint8_t railtype;
	uint8_t roadtype;
	bool road_is_tram;
	uint8_t company;
	bool valid_company;
	bool execute;
	bool query_cost;
	bool add_costs;
	bool editor;
	bool spec_available;
	uint16_t spec_min_length;
	uint16_t spec_max_length;
	uint16_t spec_price;
	uint16_t spec_speed;
	uint32_t max_bridge_length;
	int32_t max_bridge_height;
	bool build_on_slopes;
	int64_t foundation_price;
	int64_t bridge_price;
	int64_t aqueduct_price;
};
/** The parameters of building a tunnel (command::tunnelbridge::BuildTunnel). */
struct RttdBuildTunnel {
	uint32_t start_tile;
	uint8_t transport;
	uint8_t railtype;
	uint8_t roadtype;
	bool road_is_tram;
	uint8_t company;
	bool valid_company;
	bool execute;
	bool crossing_tunnels;
	int32_t max_tunnel_length;
	int64_t tunnel_price;
};
/** The C++ parts of removing bridges and tunnels (command::tunnelbridge::ClearTunnelBridgeHost). */
struct RttdClearTunnelBridgeHost {
	void *ctx;
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	bool (*check_ownership)(void *ctx, uint8_t owner, uint32_t tile);
	bool (*tunnel_bridge_free)(void *ctx, uint32_t tile, uint32_t end);
	bool (*town_remove)(void *ctx, uint32_t tile);
	int64_t (*clear_cost)(uint32_t tile, bool tunnel);
	void (*remove_tunnel)(void *ctx, uint32_t tile, uint32_t end, uint32_t len);
	void (*remove_bridge_ramps)(void *ctx, uint32_t tile, uint32_t end, uint32_t len);
	void (*mark_dirty)(uint32_t tile, int32_t offset);
	void (*finish_rail_bridge)(void *ctx, uint32_t tile, uint32_t end, uint8_t dir, uint8_t owner);
	void (*set_tunnel_endtile)(uint32_t tile);
};
/** The parameters of removing a bridge or tunnel (command::tunnelbridge::ClearTunnelBridge). */
struct RttdClearTunnelBridge {
	uint32_t tile;
	bool execute;
	bool auto_;
	uint8_t company;
	bool water;
	bool editor;
	bool dynamite;
};
extern "C" {
	uint8_t rttd_bridge_foundation(uint8_t tileh, uint8_t axis);
	int32_t rttd_bridge_len_cost_factor(int32_t length);
	RttdCmdResult rttd_cmd_build_bridge(const RttdBuildBridge *p, const RttdBuildTunnelBridgeHost *h);
	RttdCmdResult rttd_cmd_build_tunnel(const RttdBuildTunnel *p, const RttdBuildTunnelBridgeHost *h);
	RttdCmdResult rttd_clear_tunnel_bridge(const RttdClearTunnelBridge *p, const RttdClearTunnelBridgeHost *h);
}

/** The C++ parts of checking a tile for stations (command::station::BuildableHost). */
struct RttdBuildableHost {
	void *ctx;
	bool (*no_vehicle)(void *ctx, uint32_t tile);
};
/** The C++ parts of checking and building road stops (command::station::RoadStopHost). */
struct RttdRoadStopHost {
	void *ctx;
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*bridge_above_ok)(void *ctx, uint32_t tile, uint8_t layout);
	void (*station_in_the_way)(void *ctx, uint32_t tile);
	bool (*check_ownership)(void *ctx, uint8_t owner);
	bool (*valid_company)(uint8_t owner);
	bool (*has_power_on_road)(uint8_t enginetype, uint8_t tiletype);
	int64_t (*road_build_cost)(uint8_t roadtype);
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t *cost);
	void (*remove_stop)(void *ctx, uint32_t tile);
	void (*add_stop)(void *ctx, uint32_t tile);
	void (*road_infrastructure)(uint8_t rt, uint8_t owner, int32_t count);
	void (*make_stop)(void *ctx, uint32_t tile, uint8_t road_owner, uint8_t tram_owner, uint8_t road_rt, uint8_t tram_rt);
	void (*finish_stop)(void *ctx, uint32_t tile);
};
/** The parameters of road stops (command::station::RoadStop). */
struct RttdRoadStop {
	const uint32_t *tiles;
	uint32_t count;
	bool drive_through;
	uint8_t station_type;
	uint8_t axis;
	uint8_t ddir;
	bool join_existing;
	uint16_t station;
	uint8_t rt;
	bool rt_is_tram;
	int64_t unit_cost;
	bool build_on_slopes;
	bool road_stop_on_town_road;
	bool road_stop_on_competitor_road;
	int64_t foundation_price;
	uint8_t company;
};
/** The C++ parts of removing road stops (command::station::RemoveRoadStopHost). */
struct RttdRemoveRoadStopHost {
	void *ctx;
	bool (*remove)(void *ctx, uint32_t tile, int64_t *cost);
	uint16_t (*closest_town)(uint32_t tile);
	void (*road_infrastructure)(uint8_t rt, uint8_t owner, int32_t count);
};
/** The parameters of removing road stops (command::station::RemoveRoadStop). */
struct RttdRemoveRoadStop {
	const uint32_t *tiles;
	uint32_t count;
	bool waypoint;
	bool remove_road;
	bool execute;
	uint8_t company;
};
extern "C" {
	RttdCmdResult rttd_check_buildable_tile(uint32_t tile, uint8_t invalid_dirs, int32_t *allowed_z, bool allow_steep, bool check_bridge, bool build_on_slopes, int64_t foundation_price, const RttdBuildableHost *h);
	RttdCmdResult rttd_road_stop_cost(RttdRoadStop *p, const RttdRoadStopHost *h);
	void rttd_build_road_stop_tiles(const RttdRoadStop *p, const RttdRoadStopHost *h);
	RttdCmdResult rttd_remove_road_stops(const RttdRemoveRoadStop *p, const RttdRemoveRoadStopHost *h);
}

/** The C++ parts of checking rail stations (command::station::RailStationHost). */
struct RttdRailStationHost {
	void *ctx;
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*slope_check)(void *ctx, uint32_t north_tile, uint32_t tile);
	void (*station_in_the_way)(void *ctx, uint32_t tile);
	bool (*has_power_on_rail)(uint8_t enginetype, uint8_t tiletype);
	void (*note_reservation)(void *ctx, uint32_t tile, uint8_t track);
	bool (*remove_rail)(void *ctx, uint32_t tile, uint8_t track, int64_t *cost);
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t *cost);
};
/** The parameters of the cost of rail stations (command::station::RailStationCost). */
struct RttdRailStationCost {
	const uint32_t *tiles;
	uint32_t count;
	uint8_t axis;
	uint16_t station;
	uint8_t rt;
	uint8_t numtracks;
	bool slope_check;
	bool build_on_slopes;
	int64_t foundation_price;
	int64_t station_price;
	int64_t length_price;
	int64_t rail_price;
};
/** The C++ parts of removing rail station tiles (command::station::RemoveRailStationHost). */
struct RttdRemoveRailStationHost {
	void *ctx;
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	uint8_t (*station_owner)(void *ctx, uint32_t tile);
	bool (*check_ownership)(void *ctx, uint8_t owner);
	void (*remove_tile)(void *ctx, uint32_t tile, bool build_rail);
	void (*finish)(void *ctx);
};
/** The parameters of removing rail station tiles (command::station::RemoveRailStation). */
struct RttdRemoveRailStation {
	const uint32_t *tiles;
	uint32_t count;
	bool keep_rail;
	bool execute;
	bool water;
	int64_t clear_rail_price;
	int64_t removal_cost;
};
extern "C" {
	RttdCmdResult rttd_rail_station_cost(RttdRailStationCost *p, const RttdRailStationHost *h);
	RttdCmdResult rttd_remove_rail_station_tiles(const RttdRemoveRailStation *p, const RttdRemoveRailStationHost *h);
}

/** The C++ parts of checking airports (command::station::AirportHost). */
struct RttdAirportHost {
	void *ctx;
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t *cost);
};
/** The parameters of checking the land of airports (command::station::AirportLand). */
struct RttdAirportLand {
	const uint32_t *tiles;
	const uint8_t *special; ///< bool values.
	uint32_t count;
	bool build_on_slopes;
	int64_t foundation_price;
};
/** The C++ parts of building docks (command::station::DockHost). */
struct RttdDockHost {
	void *ctx;
	bool (*has_water_ground)(uint32_t tile);
	bool (*authority)(void *ctx, uint32_t tile);
	bool (*bridge_above_ok)(void *ctx, uint32_t tile, uint8_t layout);
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t *cost);
};
/** The parameters of the site checks of docks (command::station::DockSite). */
struct RttdDockSite {
	uint32_t tile;
	int64_t dock_price;
	uint8_t direction;
	uint8_t water_class;
};
/** The C++ parts of removing docks (command::station::RemoveDockHost). */
struct RttdRemoveDockHost {
	void *ctx;
	uint8_t (*station_owner)(uint32_t tile);
	bool (*check_ownership)(void *ctx, uint8_t owner);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	void (*remove)(void *ctx, uint32_t land, uint32_t water);
};
/** The parameters of removing docks (command::station::RemoveDock). */
struct RttdRemoveDock {
	uint32_t tile;
	bool execute;
	int64_t price;
};
extern "C" {
	RttdCmdResult rttd_airport_land_cost(const RttdAirportLand *p, const RttdAirportHost *h);
	RttdCmdResult rttd_dock_site(RttdDockSite *p, const RttdDockHost *h);
	RttdCmdResult rttd_remove_dock(const RttdRemoveDock *p, const RttdRemoveDockHost *h);
}

/** The C++ parts of the water commands (command::water::WaterHost). */
struct RttdWaterHost {
	void *ctx;
	bool (*has_water_ground)(uint32_t tile);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	bool (*landscape_clear)(void *ctx, uint32_t tile, bool auto_, int64_t *cost);
	void (*bridge_too_low)(void *ctx, bool lock, int32_t levels);
	bool (*can_allocate_depot)();
	void (*make_ship_depot)(void *ctx, uint32_t tile, uint32_t tile2, uint8_t axis, uint8_t wc1, uint8_t wc2, uint32_t water);
	void (*make_lock)(void *ctx, uint32_t tile, uint8_t dir, uint8_t wc_lower, uint8_t wc_upper, uint8_t wc_middle, uint32_t water);
	void (*make_water)(void *ctx, uint32_t tile, uint8_t wc);
	void (*remove_lock)(void *ctx, uint32_t tile, uint8_t dir);
	void (*remove_ship_depot)(void *ctx, uint32_t tile, uint32_t tile2);
	void (*remove_water)(void *ctx, uint32_t tile);
	void (*remove_coast)(uint32_t tile);
};
/** The parameters of the water commands (command::water::WaterCmd). */
struct RttdWaterCmd {
	uint32_t tile;
	uint8_t axis;
	uint8_t wc;
	const uint32_t *tiles;
	uint32_t count;
	bool execute;
	bool auto_;
	bool no_water;
	bool bankrupt;
	uint8_t company;
	bool editor;
	bool freeform_edges;
	int64_t depot_price;
	int64_t canal_price;
	int64_t lock_price;
	int64_t clear_canal_price;
	int64_t clear_water_price;
	int64_t clear_rough_price;
	int64_t clear_lock_price;
	int64_t clear_depot_price;
};
extern "C" {
	RttdCmdResult rttd_cmd_build_ship_depot(const RttdWaterCmd *p, const RttdWaterHost *h);
	RttdCmdResult rttd_cmd_build_lock(const RttdWaterCmd *p, const RttdWaterHost *h);
	RttdCmdResult rttd_cmd_build_canal(const RttdWaterCmd *p, const RttdWaterHost *h);
	RttdCmdResult rttd_clear_water(const RttdWaterCmd *p, const RttdWaterHost *h);
}

/** The C++ parts of building objects (command::object::ObjectHost). */
struct RttdObjectHost {
	void *ctx;
	bool (*has_water_ground)(uint32_t tile);
	bool (*landscape_clear)(void *ctx, uint32_t tile, uint8_t mode, int64_t *cost);
	bool (*check_ownership)(void *ctx, uint8_t owner, uint32_t tile);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	uint8_t (*slope_check)(void *ctx, uint32_t tile, int32_t *allowed_z, int64_t *cost);
	bool (*own_object)(uint32_t tile, uint8_t kind);
	void (*bridge_too_low)(void *ctx, int32_t levels);
	bool (*relocate_hq)(void *ctx, int64_t *cost);
	void (*build)(void *ctx, uint32_t size);
};
/** The parameters of building objects (command::object::ObjectBuild). */
struct RttdObjectBuild {
	uint32_t tile;
	const uint32_t *tiles;
	uint32_t count;
	uint8_t kind;
	bool allow_water;
	bool allow_ground;
	bool allow_under_bridge;
	int32_t height;
	uint8_t company;
	bool freeform_edges;
	bool execute;
	uint32_t hq_location;
	bool has_company;
	uint32_t limit;
	int64_t build_cost;
};
/** The C++ parts of building objects in an area (command::object::ObjectAreaHost). */
struct RttdObjectAreaHost {
	void *ctx;
	bool (*test)(void *ctx, uint32_t tile, int64_t *cost);
	void (*build)(void *ctx, uint32_t tile);
};
/** The parameters of building objects in an area (command::object::ObjectArea). */
struct RttdObjectArea {
	const uint32_t *tiles;
	uint32_t count;
	bool execute;
	bool has_company;
	int32_t limit;
	int64_t money;
};
/** The C++ parts of clearing objects (command::object::ObjectClearHost). */
struct RttdObjectClearHost {
	void *ctx;
	bool (*check_tile_ownership)(void *ctx, uint32_t tile);
	int64_t (*clear_hq)(void *ctx, uint32_t tile);
	void (*clear_statue)(void *ctx, uint32_t tile);
	void (*clear)(void *ctx, uint32_t tile);
};
/** The parameters of clearing objects (command::object::ObjectClear). */
struct RttdObjectClear {
	uint32_t tile;
	uint32_t area;
	uint8_t kind;
	int64_t clear_cost;
	bool clear_income;
	bool autoremove;
	bool cannot_remove;
	bool on_water_spec;
	uint8_t company;
	bool execute;
	bool auto_;
	bool no_water;
	bool on_water;
	bool editor;
	bool magic_bulldozer;
};
extern "C" {
	RttdCmdResult rttd_cmd_build_object(const RttdObjectBuild *p, const RttdObjectHost *h);
	RttdCmdResult rttd_cmd_build_object_area(const RttdObjectArea *p, const RttdObjectAreaHost *h);
	RttdCmdResult rttd_clear_object(const RttdObjectClear *p, const RttdObjectClearHost *h);
}

/** The C++ parts of planting trees (command::tree::PlantTreeHost). */
struct RttdPlantTreeHost {
	void *ctx;
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t *cost);
	void (*town_rating)(void *ctx, uint32_t tile);
	void (*plant)(void *ctx, uint32_t tile, uint8_t tree_type);
	void (*add_tree)(void *ctx, uint32_t tile);
};
/** The parameters of planting trees (command::tree::PlantTree). */
struct RttdPlantTree {
	const uint32_t *tiles;
	uint32_t count;
	uint8_t tree_to_plant;
	bool tropic;
	bool editor;
	int32_t limit;
	bool execute;
	bool rate_town;
	int64_t price;
};
/** The C++ parts of removing trees (command::tree::ClearTreesHost). */
struct RttdClearTreesHost {
	void *ctx;
	void (*town_rating)(void *ctx, uint32_t tile);
	void (*clear)(void *ctx, uint32_t tile);
};
extern "C" {
	RttdCmdResult rttd_cmd_plant_tree(const RttdPlantTree *p, const RttdPlantTreeHost *h);
	RttdCmdResult rttd_clear_trees(uint32_t tile, bool rate_town, bool execute, int64_t price, const RttdClearTreesHost *h);
}

/** The C++ parts of converting road types (command::road_convert::ConvertRoadHost). */
struct RttdConvertRoadHost {
	void *ctx;
	bool (*has_power)(uint8_t from, uint8_t to);
	int64_t (*convert_cost)(uint8_t from, uint8_t to);
	void (*crossing_disallowed)(void *ctx);
	bool (*check_ownership)(void *ctx, uint8_t owner, uint32_t tile);
	bool (*town_rating)(void *ctx, uint32_t tile, bool tunnel_bridge);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*tunnel_bridge_free)(void *ctx, uint32_t tile, uint32_t end);
	void (*owned_by_town)(void *ctx, uint32_t tile);
	void (*convert)(void *ctx, uint32_t tile, uint32_t end, uint32_t pieces, uint8_t owner, uint8_t from);
};
/** The parameters of converting road types (command::road_convert::ConvertRoad). */
struct RttdConvertRoad {
	const uint32_t *tiles;
	uint32_t count;
	uint8_t to_type;
	bool tram;
	bool no_level_crossing;
	bool execute;
};
extern "C" {
	RttdCmdResult rttd_cmd_convert_road(const RttdConvertRoad *p, const RttdConvertRoadHost *h);
}

/** The C++ parts of clearing a tile (command::landscape::LandscapeClearHost). */
struct RttdLandscapeClearHost {
	void *ctx;
	bool (*cleared_object)(uint32_t tile);
	bool (*clear_tile_proc)(void *ctx, uint32_t tile, int64_t *cost);
	void (*use_limit)(void *ctx);
	void (*clear_water)(uint32_t tile);
};
/** The parameters of clearing a tile (command::landscape::LandscapeClear). */
struct RttdLandscapeClear {
	uint32_t tile;
	bool force_clear;
	bool auto_;
	bool no_water;
	bool execute;
	uint8_t company;
	bool has_limit;
	uint32_t limit;
	int64_t clear_canal_price;
	int64_t clear_water_price;
};
/** The C++ parts of clearing an area (command::landscape::ClearAreaHost). */
struct RttdClearAreaHost {
	void *ctx;
	bool (*test)(void *ctx, uint32_t tile, int64_t *cost);
	bool (*limit_reached)();
	void (*clear)(void *ctx, uint32_t tile);
};
/** The parameters of clearing an area (command::landscape::ClearArea). */
struct RttdClearArea {
	const uint32_t *tiles;
	uint32_t count;
	bool execute;
	bool has_limit;
	int32_t limit;
	int64_t money;
	int64_t needed;
};
extern "C" {
	RttdCmdResult rttd_cmd_landscape_clear(const RttdLandscapeClear *p, const RttdLandscapeClearHost *h);
	RttdCmdResult rttd_cmd_clear_area(RttdClearArea *p, const RttdClearAreaHost *h);
}

/** The C++ parts of building rail waypoints (command::waypoint::RailWaypointHost). */
struct RttdRailWaypointHost {
	void *ctx;
	void (*station_in_the_way)(void *ctx, uint32_t tile);
	bool (*check_ownership)(void *ctx, uint8_t owner);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	bool (*bridge_above_ok)(void *ctx, uint32_t tile, uint32_t part);
};
/** The parameters of building rail waypoints (command::waypoint::RailWaypoint). */
struct RttdRailWaypoint {
	const uint32_t *area;
	uint32_t area_count;
	const uint32_t *parts;
	uint32_t count;
	uint8_t axis;
	bool build_on_slopes;
	int64_t price;
	uint16_t existing;
};
/** The C++ parts of building and removing buoys (command::waypoint::BuoyHost). */
struct RttdBuoyHost {
	void *ctx;
	bool (*has_water_ground)(uint32_t tile);
	bool (*bridge_above_ok)(void *ctx, uint32_t tile);
	bool (*can_allocate)(void *ctx, uint32_t tile);
	bool (*landscape_clear)(void *ctx, uint32_t tile, int64_t *cost);
	void (*build)(void *ctx, uint32_t tile, uint8_t wc);
	bool (*in_use)(uint32_t tile);
	bool (*no_vehicle)(void *ctx, uint32_t tile);
	void (*remove)(uint32_t tile);
};
/** The parameters of building and removing buoys (command::waypoint::Buoy). */
struct RttdBuoy {
	uint32_t tile;
	bool execute;
	bool bankrupt;
	bool valid_company;
	int64_t price;
};
extern "C" {
	RttdCmdResult rttd_rail_waypoint_checks(RttdRailWaypoint *p, const RttdRailWaypointHost *h);
	uint8_t rttd_axis_for_new_rail_waypoint(uint32_t tile);
	RttdCmdResult rttd_cmd_build_buoy(const RttdBuoy *p, const RttdBuoyHost *h);
	RttdCmdResult rttd_remove_buoy(const RttdBuoy *p, const RttdBuoyHost *h);
}

/** What the vehicle commands need to know of a vehicle (command::vehicle::VehicleView). */
struct RttdVehicleView {
	bool valid;
	bool primary;
	uint8_t owner;
	uint8_t vtype;
	bool crashed;
	bool stopped;
	bool stopped_in_depot;
	bool no_power;
	uint8_t air_state;
	bool direct_descent;
};
/** The C++ checks of the vehicle commands (command::vehicle::VehicleCheckHost). */
struct RttdVehicleCheckHost {
	void *ctx;
	bool (*check_ownership)(void *ctx, uint8_t owner);
	bool (*start_stop_allowed)(void *ctx);
	bool (*unique_name)(const uint8_t *name, size_t len);
};
/** The parameters of the checks of refitting (command::vehicle::RefitChecks). */
struct RttdRefitChecks {
	bool is_front;
	bool free_wagon;
	bool query_cost;
	bool auto_refit;
	bool loading;
	uint8_t new_cargo;
};
/** A vehicle of the chain to refit (command::vehicle::RefitPart). */
struct RttdRefitPart {
	bool skip;
	bool articulated;
	bool can_carry;
	bool refittable_to;
	bool auto_refit;
	uint8_t cargo_type;
	uint32_t cargo_cap;
	uint32_t mail_cap;
};
/** The C++ parts of refitting (command::vehicle::RefitHost). */
struct RttdRefitHost {
	void *ctx;
	uint32_t (*capacity)(void *ctx, uint32_t part, bool refit, uint8_t subtype, uint16_t *mail);
	uint8_t (*best_subtype)(void *ctx, uint32_t part);
	int64_t (*refit_cost)(void *ctx, uint32_t part, uint8_t subtype, bool *allowed);
	void (*store)(void *ctx, uint32_t part, uint32_t capacity, uint32_t mail, uint8_t subtype);
};
/** The parameters and results of refitting (command::vehicle::Refit). */
struct RttdRefit {
	const RttdRefitPart *parts;
	uint32_t count;
	uint8_t new_cargo;
	uint8_t new_subtype;
	bool auto_refit;
	bool query_cost;
	bool execute;
	uint8_t mail_cargo;
	uint32_t capacity;
	uint32_t mail_capacity;
	uint32_t capacities[64];
};
/** The C++ part of the commands on many vehicles (command::vehicle::MassHost). */
struct RttdMassHost {
	void *ctx;
	bool (*act)(void *ctx, uint32_t i, int64_t *cost);
};
extern "C" {
	RttdCmdResult rttd_start_stop_checks(const RttdVehicleView *v, bool evaluate_callback, const RttdVehicleCheckHost *h);
	RttdCmdResult rttd_sell_checks(const RttdVehicleView *front, const RttdVehicleCheckHost *h);
	RttdCmdResult rttd_refit_checks(const RttdVehicleView *front, const RttdRefitChecks *p, const RttdVehicleCheckHost *h);
	int64_t rttd_refit_vehicle(RttdRefit *p, const RttdRefitHost *h);
	uint32_t rttd_new_vehicle_parts(uint8_t vtype, bool multihead, uint32_t articulated, bool ctol);
	size_t rttd_clone_vehicle_name(const uint8_t *src, size_t len, uint8_t *out, size_t cap, const RttdVehicleCheckHost *h);
	RttdCmdResult rttd_rename_checks(const uint8_t *name, size_t len, bool auto_replace, const RttdVehicleCheckHost *h);
	uint16_t rttd_service_interval_clamped(int32_t interval, bool percent, bool minutes);
	RttdCmdResult rttd_mass_command(uint8_t kind, const bool *eligible, uint32_t count, bool execute, const RttdMassHost *h);
}

/** The result of a loan command (command::misc::LoanResult). */
struct RttdLoanResult {
	uint8_t status;
	int64_t amount;
};
extern "C" {
	RttdLoanResult rttd_increase_loan(int64_t current, int64_t max_loan, int64_t money, uint8_t cmd, int64_t amount);
	RttdLoanResult rttd_decrease_loan(int64_t current, int64_t available, uint8_t cmd, int64_t amount);
	RttdLoanResult rttd_company_max_loan(int64_t amount);
	bool rttd_pause_mode_valid(uint8_t mode, bool networking);
	RttdCmdResult rttd_name_checks(const uint8_t *name, size_t len, uint32_t max_chars, uint8_t unique);
	bool rttd_valid_link(uint8_t link_type, uint32_t target, bool exists);
}

/** What the group checks need to know of a group (command::group::GroupView). */
struct RttdGroupView {
	bool valid;
	uint8_t owner;
	uint8_t vtype;
	uint16_t parent;
};
/** The C++ group pool and statistics (command::group::GroupHost). */
struct RttdGroupHost {
	void *ctx;
	RttdGroupView (*group)(uint16_t id);
	uint32_t (*child_count)(uint16_t id);
	uint16_t (*child)(uint16_t id, uint32_t i);
	int64_t (*stat)(void *ctx, uint16_t id);
};
/** The parameters of altering a group (command::group::AlterGroup). */
struct RttdAlterGroup {
	uint8_t mode;
	uint16_t group;
	uint16_t parent;
	uint8_t company;
	uint32_t name_chars;
	bool unchanged;
};
/** A vehicle to add to a group (command::group::GroupVehicle). */
struct RttdGroupVehicle {
	uint8_t owner;
	bool primary;
};
extern "C" {
	bool rttd_group_is_in_group(uint16_t search, uint16_t group, const RttdGroupHost *h);
	int64_t rttd_group_sum(uint16_t id, const RttdGroupHost *h);
	RttdCmdResult rttd_create_group_checks(bool vtype_ok, bool can_allocate, const RttdGroupView *parent, uint8_t vtype, uint8_t company);
	RttdCmdResult rttd_alter_group_checks(RttdAlterGroup *p, const RttdGroupHost *h);
	RttdCmdResult rttd_add_vehicle_group_checks(uint16_t group, const RttdGroupVehicle *vehicles, uint32_t count, uint8_t vtype, uint8_t company, const RttdGroupHost *h);
	bool rttd_group_id_valid(uint16_t group, bool exists);
	bool rttd_group_livery_valid(uint8_t colour);
	bool rttd_group_flag_valid(uint8_t flag);
}

/** What autoreplace needs to know of an engine (command::autoreplace::ReplaceEngine). */
struct RttdReplaceEngine {
	uint8_t vtype;
	uint64_t compatible_railtypes;
	bool wagon;
	uint64_t powered_roadtypes;
	bool tram;
	bool ctol;
};
/** An order of a replaced vehicle (command::autoreplace::RefitOrder). */
struct RttdRefitOrder {
	bool is_refit;
	bool is_auto;
	uint8_t cargo;
};
/** A vehicle of the train of a replaced vehicle (command::autoreplace::ChainPart). */
struct RttdChainPart {
	bool can_carry;
	uint8_t cargo_type;
};
/** The parameters of the cargo of a replacement (command::autoreplace::NewCargo). */
struct RttdNewCargo {
	uint64_t union_mask;
	uint64_t available;
	uint64_t cargo_mask;
	uint8_t cargo_type;
	uint64_t default_cargoes;
	bool is_train;
	bool part_of_chain;
	const RttdChainPart *chain;
	uint32_t chain_count;
};
/** The C++ part of the cargo of a replacement (command::autoreplace::NewCargoHost). */
struct RttdNewCargoHost {
	void *ctx;
	bool (*verify_orders)(void *ctx);
};
/** The parameters of the engine of a replacement (command::autoreplace::NewEngine). */
struct RttdNewEngine {
	bool rear_dualheaded;
	uint16_t renew_to;
	bool replace_when_old;
	bool always_replace;
	uint16_t engine;
};
/** The C++ parts of the engine of a replacement (command::autoreplace::NewEngineHost). */
struct RttdNewEngineHost {
	void *ctx;
	bool (*needs_autorenewing)(void *ctx, bool use_renew_setting);
	bool (*buildable)(void *ctx, uint16_t e);
};
/** The vehicle of CmdAutoreplaceVehicle (command::autoreplace::AutoreplaceVehicle). */
struct RttdAutoreplaceVehicle {
	bool crashed;
	bool is_train;
	bool articulated;
	bool rear_dualheaded;
	bool front_engine;
	bool first_front_engine;
	bool primary;
	bool chain_in_depot;
	bool free_wagon;
};
/** The parameters of the checks of CmdSetAutoReplace (command::autoreplace::SetAutoReplace). */
struct RttdSetAutoReplace {
	uint16_t group;
	bool group_valid;
	uint8_t group_owner;
	uint8_t group_vtype;
	uint8_t company;
	bool old_valid;
	uint8_t old_vtype;
	uint16_t new_engine;
	bool new_valid;
};
extern "C" {
	bool rttd_engines_have_cargo_in_common(uint64_t a, uint64_t b);
	bool rttd_autoreplace_valid(const RttdReplaceEngine *from, const RttdReplaceEngine *to, bool buildable);
	bool rttd_verify_refit_orders(const RttdRefitOrder *orders, uint32_t count, uint64_t old_mask, uint64_t new_mask);
	int32_t rttd_incompatible_refit_order(const RttdRefitOrder *orders, uint32_t count, uint64_t new_mask);
	uint8_t rttd_new_cargo_type_for_replace(const RttdNewCargo *p, const RttdNewCargoHost *h);
	bool rttd_new_engine_type(const RttdNewEngine *p, const RttdNewEngineHost *h, uint16_t *out);
	RttdCmdResult rttd_autoreplace_checks(RttdAutoreplaceVehicle *v);
	RttdCmdResult rttd_set_autoreplace_checks(const RttdSetAutoReplace *p, void *ctx, bool (*valid_replacement)(void *ctx));
}

/** The vehicles of a company by type (command::company::VehicleCounts). */
struct RttdVehicleCounts {
	uint32_t counts[4];
};
/** The state of a bankrupt company (command::company::Bankruptcy). */
struct RttdBankruptcy {
	int16_t timeout;
	uint16_t asked;
	uint16_t all;
};
/** A company which may buy a bankrupt one (command::company::TakeoverCandidate). */
struct RttdTakeoverCandidate {
	uint8_t index;
	bool bankrupt;
	int32_t performance;
	bool within_limit;
};
/** The result of the checks of giving money (command::company::GiveMoney). */
struct RttdGiveMoney {
	uint8_t status;
	int64_t amount;
};
extern "C" {
	bool rttd_company_has_money(int64_t cost, bool infinite_money, bool valid, int64_t money);
	uint8_t rttd_expense_class(uint8_t expense);
	int64_t rttd_money_fraction(uint8_t *fraction, int64_t cost);
	uint32_t rttd_landscaping_limit(uint32_t limit, uint64_t per_64k_frames, uint64_t burst);
	uint8_t rttd_generate_company_colour(Randomizer *random, const uint8_t *companies, uint32_t count);
	bool rttd_takeover_vehicle_limit(const RttdVehicleCounts *big, const RttdVehicleCounts *small, const RttdVehicleCounts *max);
	uint8_t rttd_bankruptcy_takeover(RttdBankruptcy *b, const RttdTakeoverCandidate *candidates, uint32_t count);
	bool rttd_company_colour_checks(uint8_t scheme, uint8_t scheme_end, bool primary, uint8_t colour, const uint8_t *others, uint32_t count);
	RttdGiveMoney rttd_give_money_checks(bool enabled, int64_t money, int64_t company_money, int64_t loan, bool dest_valid);
}

/** The C++ parts of building the tiles of a rail station (command::station_build::RailStationBuildHost). */
struct RttdRailStationBuildHost {
	void *ctx;
	void (*free_reservation)(void *ctx, uint32_t tile, uint8_t track);
	void (*rail_infrastructure)(void *ctx, uint8_t rail_type, int32_t delta);
	void (*station_infrastructure)(void *ctx, int32_t delta);
	void (*delete_animated_tile)(uint32_t tile);
	void (*replaced_spec)(void *ctx, uint32_t tile, uint8_t old_spec_index);
	uint8_t (*random_bits)();
	int32_t (*tile_layout)(void *ctx, uint32_t tile, uint8_t gfx, uint32_t track, uint32_t pos);
	uint8_t (*tile_flags)(void *ctx, uint8_t gfx);
	void (*track_done)(uint32_t tile, uint8_t track);
};
/** The parameters of building the tiles of a rail station (command::station_build::RailStationBuild). */
struct RttdRailStationBuild {
	uint32_t tile;
	uint8_t axis;
	uint8_t numtracks;
	uint8_t plat_len;
	const uint8_t *layout;
	uint8_t owner;
	uint16_t station;
	uint8_t rail_type;
	uint8_t spec_index;
	bool has_spec;
};
extern "C" {
	void rttd_build_rail_station_tiles(const RttdRailStationBuild *p, const RttdRailStationBuildHost *h);
	void rttd_extend_platform_reservations(uint32_t tile, uint8_t axis, uint8_t numtracks);
}

/** The C++ part of finding the town nearest to an airport (command::station_build::NearestTownHost). */
struct RttdNearestTownHost {
	void *ctx;
	bool (*closest_town)(void *ctx, uint32_t tile, uint32_t threshold, uint16_t *town, uint32_t *dist);
};
/** The C++ parts of building the tiles of an airport (command::station_build::AirportBuildHost). */
struct RttdAirportBuildHost {
	void *ctx;
	uint8_t (*random_bits)();
	void (*add_tile)(void *ctx, uint32_t tile, uint8_t gfx);
	void (*trigger)(void *ctx, uint32_t tile);
};
extern "C" {
	uint8_t rttd_airport_noise_for_distance(uint8_t noise_level, uint32_t distance, uint8_t town_council_tolerance);
	uint16_t rttd_airport_nearest_town(const uint32_t *tiles, uint32_t count, uint32_t tile, uint32_t width, uint32_t height, uint32_t *mindist, const RttdNearestTownHost *h);
	uint8_t rttd_airport_authority(bool noise_setting, uint32_t noise_reached, uint32_t new_noise, uint32_t max_noise, bool permissive, void *ctx, uint32_t (*count_airports)(void *ctx));
	void rttd_build_airport_tiles(const uint32_t *tiles, const uint8_t *gfx, uint32_t count, uint8_t owner, uint16_t station, const RttdAirportBuildHost *h);
}

/** The C++ parts of building the tiles of a road waypoint (command::station_build::RoadWaypointBuildHost). */
struct RttdRoadWaypointBuildHost {
	void *ctx;
	void (*remove_stop)(void *ctx, uint32_t tile);
	void (*add_tile)(void *ctx, uint32_t tile);
	void (*road_infrastructure)(uint8_t rt, uint8_t owner, int32_t count);
	void (*make_stop)(void *ctx, uint32_t tile, uint8_t road_owner, uint8_t tram_owner, uint8_t road_rt, uint8_t tram_rt);
};
extern "C" {
	void rttd_build_road_waypoint_tiles(const uint32_t *tiles, uint32_t count, uint8_t company, const RttdRoadWaypointBuildHost *h);
}

#endif /* RTTD_FFI_H */
