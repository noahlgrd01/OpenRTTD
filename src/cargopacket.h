/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file cargopacket.h Base class for cargo packets. */

#ifndef CARGOPACKET_H
#define CARGOPACKET_H

#include "core/pool_type.hpp"
#include "rust/rust_pool.h"
#include "economy_type.h"
#include "station_type.h"
#include "order_type.h"
#include "cargo_type.h"
#include "source_type.h"
#include "saveload/saveload_type.h"

/** Unique identifier for a single cargo packet. */
using CargoPacketID = PoolID<uint32_t, struct CargoPacketIDTag, 0xFFF000, 0xFFFFFF>;
struct CargoPacket;

extern "C" {
	uint32_t rttd_cargopacket_distance(const struct CargoPacket *cp, uint32_t current_tile);
	bool rttd_cargopacket_mergeable(const struct CargoPacket *cp1, const struct CargoPacket *cp2);
}

/** The pool of cargo packets for a little over 16 million packets; its storage is owned by Rust (rust/openrttd/src/objects/cargopacket.rs). */
extern const RttdPoolOps _cargopacket_pool;

struct GoodsEntry; // forward-declare for Stage() and RerouteStalePackets()

class StationCargoList; // forward-declare, so we can use it in VehicleCargoList.
extern SaveLoadTable GetCargoPacketDesc();

/**
 * Container for cargo from the same location and time.
 */
/** A packet of cargo. The layout must match objects::cargopacket::CargoPacket in Rust. */
struct CargoPacket : RustPoolItem<CargoPacket, CargoPacketID, _cargopacket_pool> {
private:
	uint16_t count = 0; ///< The amount of cargo in this packet.
	uint16_t periods_in_transit = 0; ///< Amount of cargo aging periods this packet has been in transit.

	Money feeder_share = 0; ///< Value of feeder pickup to be paid for on delivery of cargo.

	TileIndex source_xy = INVALID_TILE; ///< The origin of the cargo.
	Coord2D<int16_t> travelled{0, 0}; ///< If cargo is in station: the vector from the unload tile to the source tile. If in vehicle: an intermediate value.

	Source source{Source::Invalid, SourceType::Industry}; ///< Source of the cargo

	bool in_vehicle = false; ///< NOSAVE: Whether this cargo is in a vehicle or not; always present to match the Rust layout.

	StationID first_station = StationID::Invalid(); ///< The station where the cargo came from first.
	StationID next_hop = StationID::Invalid(); ///< Station where the cargo wants to go next.

	/** The CargoList caches, thus needs to know about it. */
	friend class VehicleCargoList;
	friend class StationCargoList;
	/** We want this to be saved, right? */
	friend SaveLoadTable GetCargoPacketDesc();
	/** Checks the layout against the Rust definition. */
	friend struct CargoPacketLayout;
public:
	/** Maximum number of items in a single cargo packet. */
	static const uint16_t MAX_COUNT = UINT16_MAX;

	CargoPacket(CargoPacketID index);
	CargoPacket(CargoPacketID index, StationID first_station, uint16_t count, Source source);
	CargoPacket(CargoPacketID index, uint16_t count, uint16_t periods_in_transit, StationID first_station, TileIndex source_xy, Money feeder_share);
	CargoPacket(CargoPacketID index, uint16_t count, Money feeder_share, CargoPacket &original);

	CargoPacket *Split(uint new_size);
	void Merge(CargoPacket *cp);
	void Reduce(uint count);

	/**
	 * Sets the station where the packet is supposed to go next.
	 * @param next_hop Next station the packet should go to.
	 */
	void SetNextHop(StationID next_hop)
	{
		this->next_hop = next_hop;
	}

	/**
	 * Update for the cargo being loaded on this tile.
	 *
	 * When a CargoPacket is created, it is moved to a station. But at that
	 * moment in time it is not known yet at which tile the cargo will be
	 * picked up. As this tile is used for payment information, we delay
	 * setting the source_xy till first pickup, getting a better idea where
	 * a cargo started from.
	 *
	 * Further more, we keep track of the amount of tiles the cargo moved
	 * inside a vehicle. This is used in GetDistance() below.
	 *
	 * @param tile Tile the cargo is being picked up from.
	 */
	void UpdateLoadingTile(TileIndex tile)
	{
		if (this->source_xy == INVALID_TILE) {
			this->source_xy = tile;
		}

#ifdef WITH_ASSERT
		assert(!this->in_vehicle);
		this->in_vehicle = true;
#endif /* WITH_ASSERT */

		/* We want to calculate the vector from tile-unload to tile-load. As
		 * we currently only know the latter, add it. When we know where we unload,
		 * we subtract is, giving us our vector (unload - load). */
		this->travelled.x += TileX(tile);
		this->travelled.y += TileY(tile);
	}

	/**
	 * Update for the cargo being unloaded on this tile.
	 *
	 * @param tile Tile the cargo is being dropped off at.
	 */
	void UpdateUnloadingTile(TileIndex tile)
	{
#ifdef WITH_ASSERT
		assert(this->in_vehicle);
		this->in_vehicle = false;
#endif /* WITH_ASSERT */

		this->travelled.x -= TileX(tile);
		this->travelled.y -= TileY(tile);
	}

	/**
	 * Adds some feeder share to the packet.
	 * @param new_share Feeder share to be added.
	 */
	void AddFeederShare(Money new_share)
	{
		this->feeder_share += new_share;
	}

	/**
	 * Gets the number of 'items' in this packet.
	 * @return Item count.
	 */
	inline uint16_t Count() const
	{
		return this->count;
	}

	/**
	 * Gets the amount of money already paid to earlier vehicles in
	 * the feeder chain.
	 * @return Feeder share.
	 */
	inline Money GetFeederShare() const
	{
		return this->feeder_share;
	}

	/**
	 * Gets part of the amount of money already paid to earlier vehicles in
	 * the feeder chain.
	 * @param part Amount of cargo to get the share for.
	 * @return Feeder share for the given amount of cargo.
	 */
	inline Money GetFeederShare(uint part) const
	{
		return this->feeder_share * part / static_cast<uint>(this->count);
	}

	/**
	 * Gets the number of cargo aging periods this cargo has been in transit.
	 * By default a period is 2.5 days (CARGO_AGING_TICKS = 185 ticks), however
	 * vehicle NewGRFs can override the length of the cargo aging period. The
	 * value is capped at UINT16_MAX.
	 * @return Length this cargo has been in transit.
	 */
	inline uint16_t GetPeriodsInTransit() const
	{
		return this->periods_in_transit;
	}

	/**
	 * Gets the source of the packet for subsidy purposes.
	 * @return The source.
	 */
	inline Source GetSource() const
	{
		return this->source;
	}

	/**
	 * Gets the ID of the station where the cargo was loaded for the first time.
	 * @return StationID.
	 */
	inline StationID GetFirstStation() const
	{
		return this->first_station;
	}

	/**
	 * Get the current distance the cargo has traveled.
	 *
	 * @param current_tile Current tile of the cargo.
	 * @return uint The distance (in tiles) traveled.
	 */
	inline uint GetDistance(TileIndex current_tile) const
	{
		assert(this->source_xy != INVALID_TILE);
#ifdef WITH_ASSERT
		assert(this->in_vehicle);
#endif /* WITH_ASSERT */

		/* The travelled vector, capped by the distance between source and destination, is computed by
		 * Rust: rust/openrttd/src/objects/cargopacket.rs. */
		return rttd_cargopacket_distance(this, current_tile.base());
	}

	/**
	 * Gets the ID of station the cargo wants to go next.
	 * @return Next station for this packets.
	 */
	inline StationID GetNextHop() const
	{
		return this->next_hop;
	}

	/**
	 * Are the two CargoPackets mergeable.
	 * @param cp1 First cargo packet to check.
	 * @param cp2 Second cargo packet to check.
	 * @return \c true iff they are mergeable.
	 */
	static bool AreMergable(const CargoPacket *cp1, const CargoPacket *cp2)
	{
		return rttd_cargopacket_mergeable(cp1, cp2);
	}

	static void InvalidateAllFrom(Source src);
	static void InvalidateAllFrom(StationID sid);
	static void AfterLoad();
};

/** Cached values at the start of the Rust vehicle cargo list (objects::cargolist::VehicleCargoList). */
struct RttdVehicleCargoHeader {
	uint32_t count; ///< Number of cargo entities.
	uint32_t action_counts[4]; ///< Counts of cargo to be transferred, delivered, kept and loaded.
	uint64_t cargo_periods_in_transit; ///< Sum of the cargo aging periods in transit of each entity.
	int64_t feeder_share; ///< Feeder share of all packets.
};

/** Cached values at the start of the Rust station cargo list (objects::cargolist::StationCargoList). */
struct RttdStationCargoHeader {
	uint32_t count; ///< Number of cargo entities available for loading.
	uint32_t reserved_count; ///< Amount of cargo being reserved for loading.
	uint64_t cargo_periods_in_transit; ///< Sum of the cargo aging periods in transit of each entity.
};

class StationCargoList;
struct CargoPayment;

/**
 * CargoList that is used for vehicles. The packets and the logic are owned by Rust
 * (rust/openrttd/src/objects/cargolist.rs); this class is its C++ interface.
 */
class VehicleCargoList {
public:
	/** Kind of actions that could be done with packets on move. */
	enum class MoveToAction : uint8_t {
		Transfer, ///< Transfer the cargo to the station.
		Deliver, ///< Deliver the cargo to some town or industry.
		Keep, ///< Keep the cargo in the vehicle.
		Load, ///< Load the cargo from the station.
		End, ///< End marker.
	};

private:
	struct RttdVehicleCargoList *list; ///< The Rust list.

	inline const RttdVehicleCargoHeader &Header() const { return *reinterpret_cast<const RttdVehicleCargoHeader *>(this->list); }

	/* Temporary storage while saving and loading; the packets are references (indices) until the pointers are fixed. */
	std::list<CargoPacket *> sl_packets{}; ///< NOSAVE: packets being saved or loaded.
	std::array<uint, to_underlying(MoveToAction::End)> sl_action_counts{}; ///< NOSAVE: designation counts being saved or loaded.

	friend class StationCargoList;
	friend class SlVehicleCommon;

public:
	static uint16_t StageFlow(void *ctx, CargoPacket *cp, uint8_t mode, bool *restricted);

	/** @return The Rust list, for the Rust code moving cargo (station loading). */
	inline struct RttdVehicleCargoList *Raw() { return this->list; }

	VehicleCargoList();
	~VehicleCargoList();
	VehicleCargoList(const VehicleCargoList &) = delete;
	VehicleCargoList &operator=(const VehicleCargoList &) = delete;

	void OnCleanPool();

	/**
	 * Call a function for each packet, in order.
	 * @param f Function taking a CargoPacket *; it must not change the list.
	 */
	template <typename F>
	void ForEachPacket(F f) const
	{
		for (size_t i = 0, n = this->Length(); i < n; i++) f(this->PacketAt(i));
	}

	size_t Length() const;
	CargoPacket *PacketAt(size_t i) const;

	/**
	 * Returns average number of cargo aging periods in transit for a cargo entity.
	 * @return The before mentioned number.
	 */
	inline uint PeriodsInTransit() const
	{
		return this->Header().count == 0 ? 0 : static_cast<uint>(this->Header().cargo_periods_in_transit / this->Header().count);
	}

	/**
	 * Returns the first station of the first cargo packet in this list.
	 * @return The before mentioned station.
	 */
	inline StationID GetFirstStation() const
	{
		return this->Header().count == 0 ? StationID::Invalid() : this->PacketAt(0)->GetFirstStation();
	}

	/**
	 * Returns total sum of the feeder share for all packets.
	 * @return The before mentioned number.
	 */
	inline Money GetFeederShare() const
	{
		return this->Header().feeder_share;
	}

	/**
	 * Returns the amount of cargo designated for a given purpose.
	 * @param action Action the cargo is designated for.
	 * @return Amount of cargo designated for the given action.
	 */
	inline uint ActionCount(MoveToAction action) const
	{
		return this->Header().action_counts[to_underlying(action)];
	}

	/**
	 * Returns sum of cargo on board the vehicle (ie not only reserved).
	 * @return Cargo on board the vehicle.
	 */
	inline uint StoredCount() const
	{
		return this->Header().count - this->ActionCount(MoveToAction::Load);
	}

	/**
	 * Returns sum of cargo, including reserved cargo.
	 * @return Sum of cargo.
	 */
	inline uint TotalCount() const
	{
		return this->Header().count;
	}

	/**
	 * Returns sum of reserved cargo.
	 * @return Sum of reserved cargo.
	 */
	inline uint ReservedCount() const
	{
		return this->ActionCount(MoveToAction::Load);
	}

	/**
	 * Returns sum of cargo to be moved out of the vehicle at the current station.
	 * @return Cargo to be moved.
	 */
	inline uint UnloadCount() const
	{
		return this->ActionCount(MoveToAction::Transfer) + this->ActionCount(MoveToAction::Deliver);
	}

	/**
	 * Returns the sum of cargo to be kept in the vehicle at the current station.
	 * @return Cargo to be kept or loaded.
	 */
	inline uint RemainingCount() const
	{
		return this->ActionCount(MoveToAction::Keep) + this->ActionCount(MoveToAction::Load);
	}

	void Append(CargoPacket *cp, MoveToAction action = MoveToAction::Keep);
	void AgeCargo();
	void InvalidateCache();
	bool Stage(bool accepted, StationID current_station, std::span<const StationID> next_station, OrderUnloadType unload_type, const GoodsEntry *ge, CargoType cargo, CargoPayment *payment, TileIndex current_tile);
	void KeepAll();

	/* Methods for moving cargo around. First parameter is always maximum
	 * amount of cargo to be moved. Second parameter is destination (if
	 * applicable), return value is amount of cargo actually moved. */

	template <MoveToAction Tfrom, MoveToAction Tto>
	uint Reassign(uint max_move)
	{
		static_assert((Tfrom != MoveToAction::Transfer && Tto != MoveToAction::Transfer) || (Tfrom == MoveToAction::Deliver && Tto == MoveToAction::Transfer));
		static_assert(to_underlying(Tfrom) - to_underlying(Tto) == 1 || to_underlying(Tto) - to_underlying(Tfrom) == 1);
		return this->Reassign(Tfrom, Tto, max_move);
	}
	uint Reassign(MoveToAction from, MoveToAction to, uint max_move);
	uint Return(uint max_move, StationCargoList *dest, StationID next_station, TileIndex current_tile);
	uint Unload(uint max_move, StationCargoList *dest, CargoType cargo, CargoPayment *payment, TileIndex current_tile);
	uint Shift(uint max_move, VehicleCargoList *dest);
	uint Truncate(uint max_move = UINT_MAX);
	uint Reroute(uint max_move, VehicleCargoList *dest, StationID avoid, StationID avoid2, const GoodsEntry *ge);

	void PrepareSave();
	void FinishSaveLoad();
	void FinishLoad(bool set_action_counts);
};

typedef std::map<StationID, uint> StationCargoAmountMap;
/** The lists of packets of a station by next hop, as saved in savegames. */
typedef std::map<StationID, std::list<CargoPacket *>> StationCargoSaveMap;

/**
 * CargoList that is used for stations. The packets and the logic are owned by Rust
 * (rust/openrttd/src/objects/cargolist.rs); this class is its C++ interface.
 */
class StationCargoList {
private:
	struct RttdStationCargoList *list; ///< The Rust list.

	inline const RttdStationCargoHeader &Header() const { return *reinterpret_cast<const RttdStationCargoHeader *>(this->list); }
	inline RttdStationCargoHeader &Header() { return *reinterpret_cast<RttdStationCargoHeader *>(this->list); }

	friend class VehicleCargoList;
	friend class SlStationGoods;
	friend class SlStationCargo;

public:
	StationCargoSaveMap sl_packets{}; ///< NOSAVE: packets being loaded, as references (indices) until the pointers are fixed.

	/** @return The Rust list, for the Rust code moving cargo (station loading). */
	inline struct RttdStationCargoList *Raw() { return this->list; }

	StationCargoList();
	~StationCargoList();
	StationCargoList(const StationCargoList &) = delete;
	StationCargoList &operator=(const StationCargoList &) = delete;

	void OnCleanPool();

	void ForEachList(int only, void (*f)(void *, StationID, CargoPacket *const *, size_t), void *ctx) const;

	/**
	 * Call a function for each packet, in next hop order.
	 * @param f Function taking the next hop and a CargoPacket *; it must not change the list.
	 */
	template <typename F>
	void ForEachPacket(F f) const
	{
		this->ForEachList(-1, [](void *ctx, StationID next, CargoPacket *const *packets, size_t n) {
			for (size_t i = 0; i < n; i++) (*static_cast<F *>(ctx))(next, packets[i]);
		}, &f);
	}

	/**
	 * Call a function for each packet headed for a given next hop.
	 * @param next The next hop.
	 * @param f Function taking the next hop and a CargoPacket *; it must not change the list.
	 */
	template <typename F>
	void ForEachPacketFor(StationID next, F f) const
	{
		this->ForEachList(next.base(), [](void *ctx, StationID next, CargoPacket *const *packets, size_t n) {
			for (size_t i = 0; i < n; i++) (*static_cast<F *>(ctx))(next, packets[i]);
		}, &f);
	}

	size_t MapSize() const;

	/**
	 * Returns average number of cargo aging periods in transit for a cargo entity.
	 * @return The before mentioned number.
	 */
	inline uint PeriodsInTransit() const
	{
		return this->Header().count == 0 ? 0 : static_cast<uint>(this->Header().cargo_periods_in_transit / this->Header().count);
	}

	void Append(CargoPacket *cp, StationID next);
	void InvalidateCache();
	bool HasCargoFor(std::span<const StationID> next) const;
	StationID GetFirstStation() const;

	/**
	 * Returns sum of cargo still available for loading at the station.
	 * (i.e. not counting cargo which is already reserved for loading)
	 * @return Cargo on board the vehicle.
	 */
	inline uint AvailableCount() const
	{
		return this->Header().count;
	}

	/**
	 * Returns sum of cargo reserved for loading onto vehicles.
	 * @return Cargo reserved for loading.
	 */
	inline uint ReservedCount() const
	{
		return this->Header().reserved_count;
	}

	/**
	 * Returns total count of cargo at the station, including
	 * cargo which is already reserved for loading.
	 * @return Total cargo count.
	 */
	inline uint TotalCount() const
	{
		return this->Header().count + this->Header().reserved_count;
	}

	/* Methods for moving cargo around. First parameter is always maximum
	 * amount of cargo to be moved. Second parameter is destination (if
	 * applicable), return value is amount of cargo actually moved. */

	uint Reserve(uint max_move, VehicleCargoList *dest, std::span<const StationID> next, TileIndex current_tile);
	uint Load(uint max_move, VehicleCargoList *dest, std::span<const StationID> next, TileIndex current_tile);
	uint Truncate(uint max_move = UINT_MAX, StationCargoAmountMap *cargo_per_source = nullptr);
	uint Reroute(uint max_move, StationCargoList *dest, StationID avoid, StationID avoid2, const GoodsEntry *ge);

	void FinishLoad();
};

#endif /* CARGOPACKET_H */
