/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file linkgraphjob.cpp Definition of link graph job classes used for cargo distribution. */

#include "../stdafx.h"
#include "../core/pool_func.hpp"
#include "../station_func.h"
#include "../thread.h"
#include "../window_func.h"
#include "linkgraphjob.h"
#include "linkgraphschedule.h"
#include "../rust/rttd_ffi.h"

#include "../safeguards.h"

/* Initialize the link-graph-job-pool */
LinkGraphJobPool _link_graph_job_pool("LinkGraphJob");

/**
 * Static instance of an invalid path.
 * Note: This instance is created on task start.
 *       Lazy creation on first usage results in a data race between the CDist threads.
 */
/**
 * Create a link graph job from a link graph. The link graph will be copied so
 * that the calculations don't interfere with the normal operations on the
 * original. The job is immediately started.
 * @param index Index into the LinkGraphJob pool.
 * @param orig Original LinkGraph to be copied.
 */
LinkGraphJob::LinkGraphJob(LinkGraphJobID index, const LinkGraph &orig) :
		RustOpaquePoolItem<LinkGraphJob, LinkGraphJobID, &_link_graph_job_pool>(index),
		/* Copying the link graph here also copies its index member.
		 * This is on purpose. */
		link_graph(orig),
		settings(_settings_game.linkgraph),
		join_date(TimerGameEconomy::date + (_settings_game.linkgraph.recalc_time / EconomyTime::SECONDS_PER_DAY))
{
}

/**
 * Erase all flows originating at a specific station.
 * @param from StationID to erase flows for.
 */
void LinkGraphJob::EraseFlows(StationID from)
{
	for (NodeID node_id = 0; node_id < this->Size(); ++node_id) {
		(*this)[node_id].flows.erase(from);
	}
}

/**
 * Spawn a thread if possible and run the link graph job in the thread. If
 * that's not possible run the job right now in the current thread.
 */
void LinkGraphJob::SpawnThread()
{
	if (!StartNewThread(&this->thread, "ottd:linkgraph", &(LinkGraphSchedule::Run), this)) {
		/* Of course this will hang a bit.
		 * On the other hand, if you want to play games which make this hang noticeably
		 * on a platform without threads then you'll probably get other problems first.
		 * OK:
		 * If someone comes and tells me that this hangs for them, I'll implement a
		 * smaller grained "Step" method for all handlers and add some more ticks where
		 * "Step" is called. No problem in principle. */
		LinkGraphSchedule::Run(this);
	}
}

/**
 * Join the calling thread with this job's thread if threading is enabled.
 */
void LinkGraphJob::JoinThread()
{
	if (this->thread.joinable()) {
		this->thread.join();
	}
}

/**
 * Join the link graph job and destroy it.
 */
LinkGraphJob::~LinkGraphJob()
{
	this->JoinThread();

	/* Don't update stuff from other pools, when everything is being removed.
	 * Accessing other pools may be invalid. */
	if (CleaningPool()) return;

	/* If the job has been aborted, the job state is invalid.
	 * This should never be reached, as once the job has been marked as aborted
	 * the only valid job operation is to clear the LinkGraphJob pool. */
	assert(!this->IsJobAborted());

	/* Link graph has been merged into another one. */
	if (!LinkGraph::IsValidID(this->link_graph.index)) return;

	uint16_t size = this->Size();
	for (NodeID node_id = 0; node_id < size; ++node_id) {
		NodeAnnotation &from = this->nodes[node_id];

		/* The station can have been deleted. Remove all flows originating from it then. */
		Station *st = Station::GetIfValid(from.base.station);
		if (st == nullptr) {
			this->EraseFlows(from.base.station);
			continue;
		}

		/* Link graph merging and station deletion may change around IDs. Make
		 * sure that everything is still consistent or ignore it otherwise. */
		GoodsEntry &ge = st->goods[this->Cargo()];
		if (ge.link_graph != this->link_graph.index || ge.node != node_id) {
			this->EraseFlows(from.base.station);
			continue;
		}

		LinkGraph *lg = LinkGraph::Get(ge.link_graph);
		FlowStatMap &flows = from.flows;
		FlowStatMap &geflows = ge.GetOrCreateData().flows;

		for (const auto &edge : from.edges) {
			if (edge.Flow() == 0) continue;
			NodeID dest_id = edge.base.dest_node;
			StationID to = this->nodes[dest_id].base.station;
			Station *st2 = Station::GetIfValid(to);
			if (st2 == nullptr || st2->goods[this->Cargo()].link_graph != this->link_graph.index ||
					st2->goods[this->Cargo()].node != dest_id ||
					!(*lg)[node_id].HasEdgeTo(dest_id) ||
					(*lg)[node_id][dest_id].LastUpdate() == EconomyTime::INVALID_DATE) {
				/* Edge has been removed. Delete flows. */
				std::vector<StationID> erased = flows.DeleteFlows(to);
				/* Delete old flows for source stations which have been deleted
				 * from the new flows. This avoids flow cycles between old and
				 * new flows. */
				for (const StationID &station : erased) geflows.erase(station);
			} else if ((*lg)[node_id][dest_id].last_unrestricted_update == EconomyTime::INVALID_DATE) {
				/* Edge is fully restricted. */
				flows.RestrictFlows(to);
			}
		}

		/* Swap shares and invalidate ones that are completely deleted. Don't
		 * really delete them as we could then end up with unroutable cargo
		 * somewhere. Do delete them and also reroute relevant cargo if
		 * automatic distribution has been turned off for that cargo. */
		for (FlowStatMap::iterator it(geflows.begin()); it != geflows.end();) {
			FlowStatMap::iterator new_it = flows.find(it->first);
			if (new_it == flows.end()) {
				if (_settings_game.linkgraph.GetDistributionType(this->Cargo()) != DistributionType::Manual) {
					it->second.Invalidate();
					++it;
				} else {
					FlowStat shares(StationID::Invalid(), 1);
					it->second.SwapShares(shares);
					geflows.erase(it++);
					for (FlowStat::SharesMap::const_iterator shares_it(shares.GetShares()->begin());
							shares_it != shares.GetShares()->end(); ++shares_it) {
						RerouteCargo(st, this->Cargo(), shares_it->second, st->index);
					}
				}
			} else {
				it->second.SwapShares(new_it->second);
				flows.erase(new_it);
				++it;
			}
		}
		geflows.insert(flows.begin(), flows.end());
		if (ge.GetData().IsEmpty()) ge.ClearData();
		InvalidateWindowData(WindowClass::StationView, st->index, this->Cargo());
	}
}

/**
 * Initialize the link graph job: Resize nodes and edges and populate them.
 * This is done after the constructor so that we can do it in the calculation
 * thread without delaying the main game.
 */
void LinkGraphJob::Init()
{
	uint size = this->Size();
	this->nodes.reserve(size);
	for (uint i = 0; i < size; ++i) {
		this->nodes.emplace_back(this->link_graph.nodes[i]);
	}
}

/** Write the planned flow of an edge from the Rust calculation. */
static void JobEdgeFlow(void *ctx, uint16_t node, uint32_t edge, uint32_t flow)
{
	LinkGraphJob &job = *static_cast<LinkGraphJob *>(ctx);
	job[node].edges[edge].flow = flow;
}

/** Write a planned flow statistic from the Rust calculation. */
static void JobFlowStat(void *ctx, uint16_t node, uint16_t origin, uint32_t unrestricted, const uint32_t *keys, const uint16_t *vias, uint32_t count)
{
	LinkGraphJob &job = *static_cast<LinkGraphJob *>(ctx);
	FlowStat::SharesMap shares;
	for (uint32_t i = 0; i < count; ++i) shares.emplace_hint(shares.end(), keys[i], StationID{vias[i]});
	job[node].flows.insert_or_assign(StationID{origin}, FlowStat(std::move(shares), unrestricted));
}

/**
 * Calculate the demands and plan the flows of this job (in Rust: rust/openrttd/src/linkgraph), after #Init.
 * Nothing is written when the job is aborted meanwhile.
 */
void LinkGraphJob::RunCalculation()
{
	static_assert(sizeof(std::atomic<bool>) == sizeof(bool));
	std::vector<RttdLgNode> nodes;
	std::vector<RttdLgEdge> edges;
	nodes.reserve(this->Size());
	for (NodeID i = 0; i < this->Size(); ++i) {
		const LinkGraph::BaseNode &n = this->link_graph[i];
		nodes.push_back({n.supply, n.demand, n.xy.base(), static_cast<uint32_t>(edges.size()), static_cast<uint32_t>(n.edges.size()), n.station.base()});
		for (const LinkGraph::BaseEdge &e : n.edges) edges.push_back({e.travel_time_sum, e.capacity, e.dest_node});
	}

	CargoType cargo = this->Cargo();
	bool express = IsCargoInClass(cargo, CargoClass::Passengers) || IsCargoInClass(cargo, CargoClass::Mail) || IsCargoInClass(cargo, CargoClass::Express);
	/* Scale by time the graph has been running without being compressed. Add 1 to avoid division by 0. */
	auto runtime = this->JoinDate() - this->settings.recalc_time / CalendarTime::SECONDS_PER_DAY - this->LastCompression() + 1;

	RttdLgJobInput input{nodes.data(), edges.data(), this->Size(), this->settings.accuracy, this->settings.demand_size,
			this->settings.demand_distance, this->settings.short_path_saturation, to_underlying(this->settings.GetDistributionType(cargo)),
			express, static_cast<uint32_t>(runtime.base()), &this->job_aborted};
	RttdLgJobOutput output{this, JobEdgeFlow, JobFlowStat};
	rttd_linkgraph_run_job(&input, &output);
}
