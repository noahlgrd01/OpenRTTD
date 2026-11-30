/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file cargopacket.cpp Implementation of the cargo packets. */

#include "stdafx.h"
#include "station_base.h"
#include "core/pool_func.hpp"
#include "core/random_func.hpp"
#include "economy_base.h"
#include "order_type.h"

#include "safeguards.h"

extern "C" {
	void *rttd_cargopacket_get(size_t index);
	size_t rttd_cargopacket_pool_size();
	size_t rttd_cargopacket_num_items();
	bool rttd_cargopacket_can_allocate(size_t n);
	void *rttd_cargopacket_insert(size_t *index);
	void *rttd_cargopacket_insert_at(size_t index);
	void rttd_cargopacket_remove(size_t index);
	void rttd_cargopacket_clean();
	void rttd_cargopacket_reduce(CargoPacket *cp, uint32_t count);
	CargoPacket *rttd_cargopacket_split(CargoPacket *cp, uint32_t new_size);
	void rttd_cargopacket_merge(CargoPacket *cp, CargoPacket *other);
	void rttd_cargopacket_invalidate_source(Source src);
	void rttd_cargopacket_invalidate_station(uint16_t sid);
}

/** Pool for the cargo packets, owned by Rust. */
extern const RttdPoolOps _cargopacket_pool{"CargoPacket", CargoPacketID::End().base(), rttd_cargopacket_get, rttd_cargopacket_pool_size, rttd_cargopacket_num_items,
		rttd_cargopacket_can_allocate, rttd_cargopacket_insert, rttd_cargopacket_insert_at, rttd_cargopacket_remove, rttd_cargopacket_clean};
static RustPoolCleaner _cargopacket_pool_cleaner(_cargopacket_pool); ///< Cleans the cargo packets with the other pools.

static_assert(std::is_trivially_destructible_v<CargoPacket> && sizeof(CargoPacket) == 40);
#if defined(__GNUC__) || defined(__clang__)
#	pragma GCC diagnostic push
#	pragma GCC diagnostic ignored "-Winvalid-offsetof"
#endif
/** Checks the layout of CargoPacket against objects::cargopacket::CargoPacket in Rust. */
struct CargoPacketLayout {
	static_assert(offsetof(CargoPacket, index) == 0 && offsetof(CargoPacket, count) == 4 && offsetof(CargoPacket, periods_in_transit) == 6);
	static_assert(offsetof(CargoPacket, feeder_share) == 8 && offsetof(CargoPacket, source_xy) == 16 && offsetof(CargoPacket, travelled) == 20);
	static_assert(offsetof(CargoPacket, source) == 24 && offsetof(CargoPacket, in_vehicle) == 28 && offsetof(CargoPacket, first_station) == 30);
	static_assert(offsetof(CargoPacket, next_hop) == 32, "Layout must match objects::cargopacket::CargoPacket in Rust");
};
#if defined(__GNUC__) || defined(__clang__)
#	pragma GCC diagnostic pop
#endif

/**
 * Create a new packet for savegame loading.
 * @param index Index into the cargo packet pool.
 */
CargoPacket::CargoPacket(CargoPacketID index) : RustPoolItem<CargoPacket, CargoPacketID, _cargopacket_pool>(index)
{
}

/**
 * Creates a new cargo packet.
 *
 * @param index Index into the cargo packet pool.
 * @param first_station Source station of the packet.
 * @param count         Number of cargo entities to put in this packet.
 * @param source        Source of the packet (for subsidies).
 * @pre count != 0
 */
CargoPacket::CargoPacket(CargoPacketID index, StationID first_station,uint16_t count, Source source) :
		RustPoolItem<CargoPacket, CargoPacketID, _cargopacket_pool>(index),
		count(count),
		source(source),
		first_station(first_station)
{
	assert(count != 0);
}

/**
 * Create a new cargo packet. Used for older savegames to load in their partial data.
 *
 * @param index Index into the cargo packet pool.
 * @param count              Number of cargo entities to put in this packet.
 * @param periods_in_transit Number of cargo aging periods the cargo has been in transit.
 * @param first_station      Station the cargo was initially loaded.
 * @param source_xy          Station location the cargo was initially loaded.
 * @param feeder_share       Feeder share the packet has already accumulated.
 */
CargoPacket::CargoPacket(CargoPacketID index, uint16_t count, uint16_t periods_in_transit, StationID first_station, TileIndex source_xy, Money feeder_share) :
		RustPoolItem<CargoPacket, CargoPacketID, _cargopacket_pool>(index),
		count(count),
		periods_in_transit(periods_in_transit),
		feeder_share(feeder_share),
		source_xy(source_xy),
		first_station(first_station)
{
	assert(count != 0);
}

/**
 * Creates a new cargo packet. Used when loading or splitting packets.
 *
 * @param index Index into the cargo packet pool.
 * @param count         Number of cargo entities to put in this packet.
 * @param feeder_share  Feeder share the packet has already accumulated.
 * @param original      The original packet we are splitting.
 */
CargoPacket::CargoPacket(CargoPacketID index, uint16_t count, Money feeder_share, CargoPacket &original) :
		RustPoolItem<CargoPacket, CargoPacketID, _cargopacket_pool>(index),
		count(count),
		periods_in_transit(original.periods_in_transit),
		feeder_share(feeder_share),
		source_xy(original.source_xy),
		travelled(original.travelled),
		source(original.source),
		in_vehicle(original.in_vehicle),
		first_station(original.first_station),
		next_hop(original.next_hop)
{
	assert(count != 0);
}

/**
 * Split this packet in two and return the split off part.
 * @param new_size Size of the split part.
 * @return Split off part, or nullptr if no packet could be allocated!
 */
CargoPacket *CargoPacket::Split(uint new_size)
{
	return rttd_cargopacket_split(this, new_size);
}

/**
 * Merge another packet into this one.
 * @param cp Packet to be merged in.
 */
void CargoPacket::Merge(CargoPacket *cp)
{
	rttd_cargopacket_merge(this, cp);
}

/**
 * Reduce the packet by the given amount and remove the feeder share.
 * @param count Amount to be removed.
 */
void CargoPacket::Reduce(uint count)
{
	assert(count < this->count);
	rttd_cargopacket_reduce(this, count);
}

/**
 * Invalidates (sets source_id to INVALID_SOURCE) all cargo packets from given source.
 * @param src Index of source.
 */
/* static */ void CargoPacket::InvalidateAllFrom(Source src)
{
	rttd_cargopacket_invalidate_source(src);
}

/**
 * Invalidates (sets source to StationID::Invalid()) all cargo packets from given station.
 * @param sid Station that gets removed.
 */
/* static */ void CargoPacket::InvalidateAllFrom(StationID sid)
{
	rttd_cargopacket_invalidate_station(sid.base());
}

/*
 *
 * Cargo lists: owned by Rust (rust/openrttd/src/objects/cargolist.rs).
 *
 */

extern "C" {
	/** C++ parts used by the Rust cargo lists (objects::cargolist::Callbacks). */
	struct RttdCargoCallbacks {
		int64_t (*pay_transfer)(void *payment, uint8_t cargo, CargoPacket *cp, uint32_t count, uint32_t tile);
		void (*pay_final_delivery)(void *payment, uint8_t cargo, CargoPacket *cp, uint32_t count, uint32_t tile);
		uint16_t (*stage_flow)(void *ctx, CargoPacket *cp, uint8_t mode, bool *restricted);
		uint16_t (*reroute_via)(const void *ge, uint16_t source, uint16_t avoid, uint16_t avoid2);
		uint32_t (*random_range)(uint32_t limit);
	};

	void rttd_cargo_set_callbacks(const RttdCargoCallbacks *cb);

	RttdVehicleCargoList *rttd_vcl_new();
	void rttd_vcl_delete(RttdVehicleCargoList *l);
	void rttd_vcl_clear(RttdVehicleCargoList *l);
	void rttd_vcl_append(RttdVehicleCargoList *l, CargoPacket *cp, uint8_t action);
	void rttd_vcl_age_cargo(RttdVehicleCargoList *l);
	void rttd_vcl_invalidate_cache(RttdVehicleCargoList *l);
	void rttd_vcl_keep_all(RttdVehicleCargoList *l);
	bool rttd_vcl_stage(RttdVehicleCargoList *l, bool accepted, uint16_t current_station, const uint16_t *next, size_t n, uint8_t unload_type, void *flow_ctx, uint8_t cargo, void *payment, uint32_t current_tile);
	uint32_t rttd_vcl_reassign(RttdVehicleCargoList *l, uint8_t from, uint8_t to, uint32_t max_move);
	uint32_t rttd_vcl_return(RttdVehicleCargoList *l, uint32_t max_move, RttdStationCargoList *dest, uint16_t next, uint32_t tile);
	uint32_t rttd_vcl_shift(RttdVehicleCargoList *l, uint32_t max_move, RttdVehicleCargoList *dest);
	uint32_t rttd_vcl_unload(RttdVehicleCargoList *l, uint32_t max_move, RttdStationCargoList *dest, uint8_t cargo, void *payment, uint32_t tile);
	uint32_t rttd_vcl_truncate(RttdVehicleCargoList *l, uint32_t max_move);
	uint32_t rttd_vcl_reroute(RttdVehicleCargoList *l, uint32_t max_move, RttdVehicleCargoList *dest, uint16_t avoid, uint16_t avoid2, const void *ge);
	size_t rttd_vcl_len(const RttdVehicleCargoList *l);
	CargoPacket *rttd_vcl_at(const RttdVehicleCargoList *l, size_t i);
	void rttd_vcl_push_loaded(RttdVehicleCargoList *l, CargoPacket *cp);

	RttdStationCargoList *rttd_scl_new();
	void rttd_scl_delete(RttdStationCargoList *l);
	void rttd_scl_clear(RttdStationCargoList *l);
	void rttd_scl_append(RttdStationCargoList *l, CargoPacket *cp, uint16_t next);
	void rttd_scl_invalidate_cache(RttdStationCargoList *l);
	uint32_t rttd_scl_truncate(RttdStationCargoList *l, uint32_t max_move, void (*per_source)(void *ctx, uint16_t station, uint32_t amount), void *ctx);
	uint32_t rttd_scl_reserve(RttdStationCargoList *l, uint32_t max_move, RttdVehicleCargoList *dest, const uint16_t *next, size_t n, uint32_t tile);
	uint32_t rttd_scl_load(RttdStationCargoList *l, uint32_t max_move, RttdVehicleCargoList *dest, const uint16_t *next, size_t n, uint32_t tile);
	uint32_t rttd_scl_reroute(RttdStationCargoList *l, uint32_t max_move, RttdStationCargoList *dest, uint16_t avoid, uint16_t avoid2, const void *ge);
	bool rttd_scl_has_cargo_for(const RttdStationCargoList *l, const uint16_t *next, size_t n);
	uint16_t rttd_scl_first_station(const RttdStationCargoList *l);
	size_t rttd_scl_map_size(const RttdStationCargoList *l);
	void rttd_scl_for_each_list(const RttdStationCargoList *l, int32_t only, void (*f)(void *ctx, uint16_t next, CargoPacket *const *packets, size_t n), void *ctx);
	void rttd_scl_push_loaded(RttdStationCargoList *l, uint16_t next, CargoPacket *const *packets, size_t n);
}

static_assert(sizeof(StationID) == sizeof(uint16_t) && alignof(StationID) == alignof(uint16_t));
static_assert(sizeof(RttdVehicleCargoHeader) == 40 && offsetof(RttdVehicleCargoHeader, cargo_periods_in_transit) == 24 && offsetof(RttdVehicleCargoHeader, feeder_share) == 32);
static_assert(sizeof(RttdStationCargoHeader) == 16 && offsetof(RttdStationCargoHeader, cargo_periods_in_transit) == 8);

/** The stations of a span as the uint16_t array the Rust code expects. */
static const uint16_t *StationSpan(std::span<const StationID> next)
{
	return reinterpret_cast<const uint16_t *>(next.data());
}

/** Context of the flow lookups of VehicleCargoList::Stage. */
struct StageFlowContext {
	const FlowStatMap *flows; ///< Flows of the goods entry.
	StationID current_station; ///< Station the vehicle is at.
	std::span<const StationID> next_station; ///< Next stations of the vehicle.
};

/**
 * Flow lookup of VehicleCargoList::Stage (objects::cargolist::stage_flow).
 * @param ctx The StageFlowContext.
 * @param cp The packet.
 * @param mode 0: forced transfer, 1: normal, 2: unrestricted.
 * @param[out] restricted Whether the flow is restricted (mode 1).
 * @return The next hop of the packet.
 */
/* static */ uint16_t VehicleCargoList::StageFlow(void *ctx, CargoPacket *cp, uint8_t mode, bool *restricted)
{
	const StageFlowContext &c = *static_cast<const StageFlowContext *>(ctx);
	const FlowStatMap &flows = *c.flows;
	switch (mode) {
		case 0: {
			/* We cannot send the cargo to any of the possible next hops and
			 * also not to the current station. */
			FlowStatMap::const_iterator flow_it(flows.find(cp->GetFirstStation()));
			if (flow_it == flows.end()) return StationID::Invalid().base();
			FlowStat new_shares = flow_it->second;
			new_shares.ChangeShare(c.current_station, INT_MIN);
			for (auto station_it = c.next_station.rbegin(); station_it != c.next_station.rend(); ++station_it) {
				if (new_shares.GetShares()->empty()) break;
				new_shares.ChangeShare(*station_it, INT_MIN);
			}
			if (new_shares.GetShares()->empty()) return StationID::Invalid().base();
			return new_shares.GetVia().base();
		}

		case 1: {
			/* Rewrite an invalid source station to some random other one to
			 * avoid keeping the cargo in the vehicle forever. */
			if (cp->GetFirstStation() == StationID::Invalid() && !flows.empty()) {
				cp->first_station = flows.begin()->first;
			}
			*restricted = false;
			FlowStatMap::const_iterator flow_it(flows.find(cp->GetFirstStation()));
			if (flow_it == flows.end()) return StationID::Invalid().base();
			return flow_it->second.GetViaWithRestricted(*restricted).base();
		}

		default: {
			/* If the flow is restricted we can't transfer to it. Choose an unrestricted one instead. */
			FlowStatMap::const_iterator flow_it(flows.find(cp->GetFirstStation()));
			assert(flow_it != flows.end());
			return flow_it->second.GetVia().base();
		}
	}
}

/** Registers the C++ callbacks of the Rust cargo lists at start-up. */
static const struct CargoCallbacksRegistration {
	CargoCallbacksRegistration()
	{
		static const RttdCargoCallbacks cb{
			[](void *payment, uint8_t cargo, CargoPacket *cp, uint32_t count, uint32_t tile) -> int64_t {
				return static_cast<CargoPayment *>(payment)->PayTransfer(static_cast<CargoType>(cargo), cp, count, TileIndex{tile}).base();
			},
			[](void *payment, uint8_t cargo, CargoPacket *cp, uint32_t count, uint32_t tile) {
				static_cast<CargoPayment *>(payment)->PayFinalDelivery(static_cast<CargoType>(cargo), cp, count, TileIndex{tile});
			},
			VehicleCargoList::StageFlow,
			[](const void *ge, uint16_t source, uint16_t avoid, uint16_t avoid2) -> uint16_t {
				return static_cast<const GoodsEntry *>(ge)->GetVia(StationID{source}, StationID{avoid}, StationID{avoid2}).base();
			},
			[](uint32_t limit) -> uint32_t { return RandomRange(limit); },
		};
		rttd_cargo_set_callbacks(&cb);
	}
} _cargo_callbacks_registration;

VehicleCargoList::VehicleCargoList() : list(rttd_vcl_new()) {}

/** Destroy the list and the packets in it. */
VehicleCargoList::~VehicleCargoList()
{
	rttd_vcl_delete(this->list);
}

/** Empty the list without deleting the packets: the pools are being cleaned. */
void VehicleCargoList::OnCleanPool()
{
	rttd_vcl_clear(this->list);
}

/** @return The number of packets in the list. */
size_t VehicleCargoList::Length() const
{
	return rttd_vcl_len(this->list);
}

/**
 * Get a packet.
 * @param i Position of the packet, below Length().
 * @return The packet.
 */
CargoPacket *VehicleCargoList::PacketAt(size_t i) const
{
	return rttd_vcl_at(this->list, i);
}

/**
 * Appends the given cargo packet. Tries to merge it with another one in the
 * packets list. If no fitting packet is found, appends it. You can only append
 * packets to the ranges of packets designated for keeping or loading.
 * Furthermore if there are already packets reserved for loading you cannot
 * directly add packets to the "keep" list. You first have to load the reserved
 * ones.
 * @warning After appending this packet may not exist anymore!
 * @note Do not use the cargo packet anymore after it has been appended to this CargoList!
 * @param cp Cargo packet to add.
 * @param action Either MoveToAction::Keep if you want to add the packet directly or MoveToAction::Load
 * if you want to reserve it first.
 * @pre cp != nullptr
 * @pre action == MoveToAction::Load ||
 *      (action == MoveToAction::Keep && this->designation_counts[MoveToAction::Load] == 0)
 */
void VehicleCargoList::Append(CargoPacket *cp, MoveToAction action)
{
	assert(cp != nullptr);
	assert(action == MoveToAction::Load ||
			(action == MoveToAction::Keep && this->ActionCount(MoveToAction::Load) == 0));
	rttd_vcl_append(this->list, cp, to_underlying(action));
}

/** Ages the all cargo in this list. */
void VehicleCargoList::AgeCargo()
{
	rttd_vcl_age_cargo(this->list);
}

/** Invalidates the cached data and rebuild it. */
void VehicleCargoList::InvalidateCache()
{
	rttd_vcl_invalidate_cache(this->list);
}

/**
 * Marks all cargo in the vehicle as to be kept. This is mostly useful for
 * loading old savegames. When loading is aborted the reserved cargo has
 * to be returned first.
 */
void VehicleCargoList::KeepAll()
{
	rttd_vcl_keep_all(this->list);
}

/**
 * Stages cargo for unloading. The cargo is sorted so that packets to be
 * transferred, delivered or kept are in consecutive chunks in the list. At the
 * same time the designation_counts are updated to reflect the size of those
 * chunks.
 * @param accepted If the cargo will be accepted at the station.
 * @param current_station ID of the station.
 * @param next_station ID of the station the vehicle will go to next.
 * @param unload_type Unload type for this order.
 * @param ge GoodsEntry for getting the flows.
 * @param cargo The cargo type of the cargo.
 * @param payment Payment object for registering transfers.
 * @param current_tile Current tile the cargo handling is happening on.
 * @return If any cargo will be unloaded.
 */
bool VehicleCargoList::Stage(bool accepted, StationID current_station, std::span<const StationID> next_station, OrderUnloadType unload_type, const GoodsEntry *ge, CargoType cargo, CargoPayment *payment, TileIndex current_tile)
{
	assert(this->ActionCount(MoveToAction::Load) == 0);
	static const FlowStatMap EMPTY_FLOW_STAT_MAP = {};
	StageFlowContext ctx{ge->HasData() ? &ge->GetData().flows : &EMPTY_FLOW_STAT_MAP, current_station, next_station};
	return rttd_vcl_stage(this->list, accepted, current_station.base(), StationSpan(next_station), next_station.size(), to_underlying(unload_type), &ctx, cargo, payment, current_tile.base());
}

/**
 * Moves some cargo from one designation to another. You can only move
 * between adjacent designations. E.g. you can keep cargo that was previously
 * reserved (MoveToAction::Load), but you can't reserve cargo that's marked as to be
 * delivered. Furthermore, moving from Deliver to Transfer clears the next hops.
 * @param from Previous designation of cargo.
 * @param to New designation of cargo.
 * @param max_move Maximum amount of cargo to reassign.
 * @return Amount of cargo actually reassigned.
 */
uint VehicleCargoList::Reassign(MoveToAction from, MoveToAction to, uint max_move)
{
	return rttd_vcl_reassign(this->list, to_underlying(from), to_underlying(to), max_move);
}

/**
 * Returns reserved cargo to the station and removes it from the cache.
 * @param max_move Maximum amount of cargo to move.
 * @param dest Station the cargo is returned to.
 * @param next ID of the next station the cargo wants to go to.
 * @param current_tile Current tile the cargo handling is happening on.
 * @return Amount of cargo actually returned.
 */
uint VehicleCargoList::Return(uint max_move, StationCargoList *dest, StationID next, TileIndex current_tile)
{
	return rttd_vcl_return(this->list, max_move, dest->list, next.base(), current_tile.base());
}

/**
 * Shifts cargo between two vehicles.
 * @param dest Other vehicle's cargo list.
 * @param max_move Maximum amount of cargo to be moved.
 * @return Amount of cargo actually moved.
 */
uint VehicleCargoList::Shift(uint max_move, VehicleCargoList *dest)
{
	return rttd_vcl_shift(this->list, max_move, dest->list);
}

/**
 * Unloads cargo at the given station. Deliver or transfer, depending on the
 * ranges defined by designation_counts.
 * @param dest StationCargoList to add transferred cargo to.
 * @param max_move Maximum amount of cargo to move.
 * @param cargo The cargo type of the cargo.
 * @param payment Payment object to register payments in.
 * @param current_tile Current tile the cargo handling is happening on.
 * @return Amount of cargo actually unloaded.
 */
uint VehicleCargoList::Unload(uint max_move, StationCargoList *dest, CargoType cargo, CargoPayment *payment, TileIndex current_tile)
{
	return rttd_vcl_unload(this->list, max_move, dest->list, cargo, payment, current_tile.base());
}

/**
 * Truncates the cargo in this list to the given amount. It leaves the
 * first cargo entities and removes max_move from the back of the list.
 * @param max_move Maximum amount of entities to be removed from the list.
 * @return Amount of entities actually moved.
 */
uint VehicleCargoList::Truncate(uint max_move)
{
	return rttd_vcl_truncate(this->list, max_move);
}

/**
 * Routes packets with station "avoid" as next hop to a different place.
 * @param max_move Maximum amount of cargo to move.
 * @param dest List to prepend the cargo to.
 * @param avoid Station to exclude from routing and current next hop of packets to reroute.
 * @param avoid2 Additional station to exclude from routing.
 * @param ge GoodsEntry to get the routing info from.
 * @return Amount of cargo actually rerouted.
 */
uint VehicleCargoList::Reroute(uint max_move, VehicleCargoList *dest, StationID avoid, StationID avoid2, const GoodsEntry *ge)
{
	return rttd_vcl_reroute(this->list, max_move, dest->list, avoid.base(), avoid2.base(), ge);
}

/** Copy the packets and designation counts to the temporary storage for saving. */
void VehicleCargoList::PrepareSave()
{
	this->sl_packets.clear();
	this->ForEachPacket([this](CargoPacket *cp) { this->sl_packets.push_back(cp); });
	for (uint i = 0; i < to_underlying(MoveToAction::End); i++) this->sl_action_counts[i] = this->Header().action_counts[i];
}

/** Clear the temporary storage for saving and loading. */
void VehicleCargoList::FinishSaveLoad()
{
	this->sl_packets.clear();
	this->sl_action_counts = {};
}

/**
 * Move the loaded packets, whose pointers have been fixed, to the list; the caches are rebuilt later by CargoPacket::AfterLoad.
 * @param set_action_counts Whether the designation counts were loaded.
 */
void VehicleCargoList::FinishLoad(bool set_action_counts)
{
	for (CargoPacket *cp : this->sl_packets) rttd_vcl_push_loaded(this->list, cp);
	if (set_action_counts) {
		RttdVehicleCargoHeader &h = *reinterpret_cast<RttdVehicleCargoHeader *>(this->list);
		for (uint i = 0; i < to_underlying(MoveToAction::End); i++) h.action_counts[i] = this->sl_action_counts[i];
	}
	this->FinishSaveLoad();
}

StationCargoList::StationCargoList() : list(rttd_scl_new()) {}

/** Destroy the list and the packets in it. */
StationCargoList::~StationCargoList()
{
	rttd_scl_delete(this->list);
}

/** Empty the list without deleting the packets: the pools are being cleaned. */
void StationCargoList::OnCleanPool()
{
	rttd_scl_clear(this->list);
}

/**
 * Call a function for the lists of packets, in next hop order.
 * @param only Only the list of this next hop, or all lists when negative.
 * @param f Function called with ctx, the next hop and the packets of its list.
 * @param ctx Context for f.
 */
void StationCargoList::ForEachList(int only, void (*f)(void *, StationID, CargoPacket *const *, size_t), void *ctx) const
{
	struct Forward {
		void (*f)(void *, StationID, CargoPacket *const *, size_t);
		void *ctx;
	} fwd{f, ctx};
	rttd_scl_for_each_list(this->list, only, [](void *c, uint16_t next, CargoPacket *const *packets, size_t n) {
		Forward &fwd = *static_cast<Forward *>(c);
		fwd.f(fwd.ctx, StationID{next}, packets, n);
	}, &fwd);
}

/** @return The number of next hops with packets (MultiMap::MapSize in OpenTTD). */
size_t StationCargoList::MapSize() const
{
	return rttd_scl_map_size(this->list);
}

/**
 * Appends the given cargo packet to the range of packets with the same next station
 * @warning After appending this packet may not exist anymore!
 * @note Do not use the cargo packet anymore after it has been appended to this CargoList!
 * @param next the next hop
 * @param cp the cargo packet to add
 * @pre cp != nullptr
 */
void StationCargoList::Append(CargoPacket *cp, StationID next)
{
	assert(cp != nullptr);
	rttd_scl_append(this->list, cp, next.base());
}

/** Invalidates the cached data and rebuild it. */
void StationCargoList::InvalidateCache()
{
	rttd_scl_invalidate_cache(this->list);
}

/**
 * Check for cargo headed for a specific station.
 * @param next Station the cargo is headed for.
 * @return If there is any cargo for that station.
 */
bool StationCargoList::HasCargoFor(std::span<const StationID> next) const
{
	return rttd_scl_has_cargo_for(this->list, StationSpan(next), next.size());
}

/**
 * Returns first station of the first cargo packet in this list.
 * @return The before mentioned station.
 */
StationID StationCargoList::GetFirstStation() const
{
	return StationID{rttd_scl_first_station(this->list)};
}

/**
 * Truncates where each destination loses roughly the same percentage of its
 * cargo. This is done by randomizing the selection of packets to be removed.
 * Optionally count the cargo by origin station.
 * @param max_move Maximum amount of cargo to remove.
 * @param cargo_per_source Container for counting the cargo by origin.
 * @return Amount of cargo actually moved.
 */
uint StationCargoList::Truncate(uint max_move, StationCargoAmountMap *cargo_per_source)
{
	if (cargo_per_source == nullptr) return rttd_scl_truncate(this->list, max_move, nullptr, nullptr);
	return rttd_scl_truncate(this->list, max_move, [](void *ctx, uint16_t station, uint32_t amount) {
		(*static_cast<StationCargoAmountMap *>(ctx))[StationID{station}] += amount;
	}, cargo_per_source);
}

/**
 * Reserves cargo for loading onto the vehicle.
 * @param max_move Maximum amount of cargo to reserve.
 * @param dest VehicleCargoList to reserve for.
 * @param next_station Next station(s) the loading vehicle will visit.
 * @param current_tile Current tile the cargo handling is happening on.
 * @return Amount of cargo actually reserved.
 */
uint StationCargoList::Reserve(uint max_move, VehicleCargoList *dest, std::span<const StationID> next_station, TileIndex current_tile)
{
	return rttd_scl_reserve(this->list, max_move, dest->list, StationSpan(next_station), next_station.size(), current_tile.base());
}

/**
 * Loads cargo onto a vehicle. If the vehicle has reserved cargo load that.
 * Otherwise load cargo from the station.
 * @param max_move Amount of cargo to load.
 * @param dest Vehicle cargo list where the cargo resides.
 * @param next_station Next station(s) the loading vehicle will visit.
 * @param current_tile Current tile the cargo handling is happening on.
 * @return Amount of cargo actually loaded.
 * @note Vehicles may or may not reserve, depending on their orders. The two
 *       modes of loading are exclusive, though. If cargo is reserved we don't
 *       need to load unreserved cargo.
 */
uint StationCargoList::Load(uint max_move, VehicleCargoList *dest, std::span<const StationID> next_station, TileIndex current_tile)
{
	return rttd_scl_load(this->list, max_move, dest->list, StationSpan(next_station), next_station.size(), current_tile.base());
}

/**
 * Routes packets with station "avoid" as next hop to a different place.
 * @param max_move Maximum amount of cargo to move.
 * @param dest List to append the cargo to.
 * @param avoid Station to exclude from routing and current next hop of packets to reroute.
 * @param avoid2 Additional station to exclude from routing.
 * @param ge GoodsEntry to get the routing info from.
 * @return Amount of cargo actually rerouted.
 */
uint StationCargoList::Reroute(uint max_move, StationCargoList *dest, StationID avoid, StationID avoid2, const GoodsEntry *ge)
{
	return rttd_scl_reroute(this->list, max_move, dest->list, avoid.base(), avoid2.base(), ge);
}

/** Move the loaded packets, whose pointers have been fixed, to the list; the caches are rebuilt later by CargoPacket::AfterLoad. */
void StationCargoList::FinishLoad()
{
	for (auto &[next, packets] : this->sl_packets) {
		std::vector<CargoPacket *> v(packets.begin(), packets.end());
		rttd_scl_push_loaded(this->list, next.base(), v.data(), v.size());
	}
	this->sl_packets.clear();
}
