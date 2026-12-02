/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file refresh.cpp Definition of link refreshing utility. */

#include "../stdafx.h"
#include "../core/bitmath_func.hpp"
#include "../station_func.h"
#include "../engine_base.h"
#include "../vehicle_func.h"
#include "refresh.h"
#include "linkgraph.h"
#include "../rust/rttd_ffi.h"

#include "../safeguards.h"

/* Link refreshing is in Rust (rust/openrttd/src/linkgraph/refresh.rs); these are its callbacks. */

/**
 * The capacity of a vehicle part refit to a cargo, as `LinkRefresher::HandleRefit` determined it.
 * @param v The vehicle part.
 * @param cargo The cargo to refit to.
 * @param[out] mail_capacity The mail capacity of an aircraft.
 * @return The capacity, or -1 if the engine cannot be refit to the cargo.
 */
static int64_t RefitCapacity(void *v_ptr, uint8_t cargo, uint16_t *mail_capacity)
{
	Vehicle *v = static_cast<Vehicle *>(v_ptr);
	const Engine *e = Engine::Get(v->engine_type);
	if (!e->info.refit_mask.Test(CargoType{cargo})) return -1;

	/* Back up the vehicle's cargo type */
	CargoType temp_cargo_type = v->cargo_type;
	uint8_t temp_subtype = v->cargo_subtype;
	v->cargo_type = CargoType{cargo};
	v->cargo_subtype = GetBestFittingSubType(v, v, CargoType{cargo});

	uint amount = e->DetermineCapacity(v, mail_capacity);

	/* Restore the original cargo type */
	v->cargo_type = temp_cargo_type;
	v->cargo_subtype = temp_subtype;
	return amount;
}

/**
 * Refresh the link from the station of order \a cur to the one of order \a next.
 * @param v The vehicle.
 * @param cur Last stop where the consist could interact with cargo.
 * @param next Next order to be processed.
 * @param capacities Capacities of the consist per cargo type.
 * @param allow_merge If the refresher is allowed to merge or extend link graphs.
 * @param is_full_loading If the vehicle is full loading.
 */
static void RefreshStats(void *v, uint8_t cur, uint8_t next, const uint32_t *capacities, bool allow_merge, bool is_full_loading)
{
	Vehicle *vehicle = static_cast<Vehicle *>(v);
	assert(vehicle->orders != nullptr);
	const OrderList &orderlist = *vehicle->orders;
	auto orders = orderlist.GetOrders();

	StationID next_station = orders[next].GetDestination().ToStationID();
	Station *st = Station::GetIfValid(orders[cur].GetDestination().ToStationID());
	if (st != nullptr && next_station != StationID::Invalid() && next_station != st->index) {
		Station *st_to = Station::Get(next_station);
		for (CargoType cargo : EnumRange(NUM_CARGO)) {
			/* Refresh the link and give it a minimum capacity. */

			uint cargo_quantity = capacities[cargo];
			if (cargo_quantity == 0) continue;

			if (vehicle->GetDisplayMaxSpeed() == 0) continue;

			/* If not allowed to merge link graphs, make sure the stations are
			 * already in the same link graph. */
			if (!allow_merge && st->goods[cargo].link_graph != st_to->goods[cargo].link_graph) {
				continue;
			}

			/* A link is at least partly restricted if a vehicle can't load at its source. */
			EdgeUpdateMode restricted_mode = orders[cur].GetLoadType() != OrderLoadType::NoLoad ?
						EdgeUpdateMode::Unrestricted : EdgeUpdateMode::Restricted;
			/* This estimates the travel time of the link as the time needed
			 * to travel between the stations at half the max speed of the consist.
			 * The result is in tiles/tick (= 2048 km-ish/h). */
			uint32_t time_estimate = DistanceManhattan(st->xy, st_to->xy) * 4096U / vehicle->GetDisplayMaxSpeed();

			/* If the vehicle is currently full loading, increase the capacities at the station
			 * where it is loading by an estimate of what it would have transported if it wasn't
			 * loading. Don't do that if the vehicle has been waiting for longer than the entire
			 * order list is supposed to take, though. If that is the case the total duration is
			 * probably far off and we'd greatly overestimate the capacity by increasing.*/
			if (is_full_loading && vehicle->orders != nullptr &&
					st->index == vehicle->last_station_visited &&
					vehicle->orders->GetTotalDuration() > vehicle->current_order_time) {
				uint effective_capacity = cargo_quantity * vehicle->load_unload_ticks;
				if (effective_capacity > (uint)vehicle->orders->GetTotalDuration()) {
					IncreaseStats(st, cargo, next_station, effective_capacity /
							vehicle->orders->GetTotalDuration(), 0, 0,
							{EdgeUpdateMode::Increase, restricted_mode});
				} else if (RandomRange(vehicle->orders->GetTotalDuration()) < effective_capacity) {
					IncreaseStats(st, cargo, next_station, 1, 0, 0, {EdgeUpdateMode::Increase, restricted_mode});
				} else {
					IncreaseStats(st, cargo, next_station, cargo_quantity, 0, time_estimate, {EdgeUpdateMode::Refresh, restricted_mode});
				}
			} else {
				IncreaseStats(st, cargo, next_station, cargo_quantity, 0, time_estimate, {EdgeUpdateMode::Refresh, restricted_mode});
			}
		}
	}
}

/**
 * Refresh all links the given vehicle will visit.
 * @param v Vehicle to refresh links for.
 * @param allow_merge If the refresher is allowed to merge or extend link graphs.
 * @param is_full_loading If the vehicle is full loading.
 */
/* static */ void LinkRefresher::Run(Vehicle *v, bool allow_merge, bool is_full_loading)
{
	/* If there are no orders we can't predict anything.*/
	if (v->orders == nullptr) return;

	std::vector<RttdRefreshPart> parts;
	for (Vehicle *u = v; u != nullptr; u = u->Next()) parts.push_back({u, u->cargo_type, u->cargo_cap, u->refit_cap});

	uint64_t valid = 0;
	for (CargoType cargo : EnumRange(NUM_CARGO)) if (CargoSpec::Get(cargo)->IsValid()) valid |= 1ULL << cargo;

	std::span<const Order> orders = v->orders->GetOrders();
	RttdRefreshHost host{v, parts.data(), static_cast<uint32_t>(parts.size()), orders.data(), static_cast<uint8_t>(orders.size()), valid,
			v->type == VehicleType::Aircraft, allow_merge, is_full_loading, RefitCapacity, RefreshStats};
	rttd_linkgraph_refresh(&host, v->cur_implicit_order_index, v->last_loading_station != StationID::Invalid());
}
