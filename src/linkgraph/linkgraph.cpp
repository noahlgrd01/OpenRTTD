/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file linkgraph.cpp Definition of link graph classes used for cargo distribution. */

#include "../stdafx.h"
#include "../core/pool_func.hpp"
#include "linkgraph.h"
#include "../rust/rttd_ffi.h"

#include "../safeguards.h"

/* Initialize the link-graph-pool */
LinkGraphPool _link_graph_pool("LinkGraph");

/* The nodes and edges are stored in Rust (rust/openrttd/src/linkgraph/graph.rs); a BaseNode is the start of a node there. */
static_assert(sizeof(LinkGraph::BaseEdge) == 32 && offsetof(LinkGraph::BaseEdge, travel_time_sum) == 8 && offsetof(LinkGraph::BaseEdge, dest_node) == 24);
static_assert(offsetof(LinkGraph::BaseNode, station) == 8 && offsetof(LinkGraph::BaseNode, xy) == 12 && offsetof(LinkGraph::BaseNode, last_update) == 16);

static RttdLinkGraphNode *RN(const LinkGraph::BaseNode *n) { return reinterpret_cast<RttdLinkGraphNode *>(const_cast<LinkGraph::BaseNode *>(n)); }
static LinkGraph::BaseNode &BN(RttdLinkGraphNode *n) { return *reinterpret_cast<LinkGraph::BaseNode *>(n); }

/**
 * Real constructor.
 * @param index Unique identifier of this graph.
 * @param cargo Cargo the link graph is about.
 */
LinkGraph::LinkGraph(LinkGraphID index, CargoType cargo) :
	RustOpaquePoolItem<LinkGraph, LinkGraphID, &_link_graph_pool>(index), cargo(cargo), last_compression(TimerGameEconomy::date), nodes(rttd_lg_new())
{
}

/**
 * Copy a link graph, including its index; used by link graph jobs.
 * @param other The link graph to copy.
 */
LinkGraph::LinkGraph(const LinkGraph &other) :
	RustOpaquePoolItem<LinkGraph, LinkGraphID, &_link_graph_pool>(other), cargo(other.cargo), last_compression(other.last_compression), nodes(rttd_lg_clone(other.nodes))
{
}

LinkGraph::~LinkGraph()
{
	rttd_lg_free(this->nodes);
}

/**
 * Get a node with the specified id.
 * @param num ID of the node.
 * @return the Requested node.
 */
LinkGraph::BaseNode &LinkGraph::operator[](NodeID num)
{
	assert(num < this->Size());
	return BN(rttd_lg_node(this->nodes, num));
}

/**
 * Get a const reference to a node with the specified id.
 * @param num ID of the node.
 * @return the Requested node.
 */
const LinkGraph::BaseNode &LinkGraph::operator[](NodeID num) const
{
	assert(num < this->Size());
	return BN(rttd_lg_node(this->nodes, num));
}

/**
 * Get the current size of the component.
 * @return Size.
 */
NodeID LinkGraph::Size() const
{
	return rttd_lg_size(this->nodes);
}

/**
 * Get the outgoing edges of this node, sorted by destination.
 * @return The edges, valid until the edges of the node change.
 */
std::span<LinkGraph::BaseEdge> LinkGraph::BaseNode::Edges()
{
	size_t len;
	BaseEdge *edges = reinterpret_cast<BaseEdge *>(rttd_lg_node_edges(RN(this), &len));
	return {edges, len};
}

/**
 * Get the outgoing edges of this node, sorted by destination.
 * @return The edges, valid until the edges of the node change.
 */
std::span<const LinkGraph::BaseEdge> LinkGraph::BaseNode::Edges() const
{
	size_t len;
	const BaseEdge *edges = reinterpret_cast<const BaseEdge *>(rttd_lg_node_edges(RN(this), &len));
	return {edges, len};
}

LinkGraph::BaseEdge &LinkGraph::BaseNode::PushEdge(const BaseEdge &edge)
{
	return *reinterpret_cast<BaseEdge *>(rttd_lg_node_push_edge(RN(this), reinterpret_cast<const RttdLgGraphEdge &>(edge)));
}

/** Sort the edges by destination, after loading them unsorted. */
void LinkGraph::BaseNode::SortEdges()
{
	rttd_lg_node_sort_edges(RN(this));
}

/**
 * Check if an edge to a destination is present.
 * @param dest Wanted edge destination.
 * @return True if an edge is present.
 */
bool LinkGraph::BaseNode::HasEdgeTo(NodeID dest) const
{
	return rttd_lg_node_has_edge(RN(this), dest);
}

LinkGraph::BaseEdge &LinkGraph::BaseNode::operator[](NodeID to)
{
	BaseEdge *edge = reinterpret_cast<BaseEdge *>(rttd_lg_node_edge(RN(this), to));
	assert(edge != nullptr);
	return *edge;
}

const LinkGraph::BaseEdge &LinkGraph::BaseNode::operator[](NodeID to) const
{
	const BaseEdge *edge = reinterpret_cast<const BaseEdge *>(rttd_lg_node_edge(RN(this), to));
	assert(edge != nullptr);
	return *edge;
}

/**
 * Create an edge.
 * @param dest_node The destination of this edge.
 */
LinkGraph::BaseEdge::BaseEdge(NodeID dest_node)
{
	this->capacity = 0;
	this->usage = 0;
	this->travel_time_sum = 0;
	this->last_unrestricted_update = EconomyTime::INVALID_DATE;
	this->last_restricted_update = EconomyTime::INVALID_DATE;
	this->dest_node = dest_node;
}

/**
 * Shift all dates by given interval.
 * This is useful if the date has been modified with the cheat menu.
 * @param interval Number of days to be added or subtracted.
 */
void LinkGraph::ShiftDates(TimerGameEconomy::Date interval)
{
	this->last_compression += interval;
	rttd_lg_shift_dates(this->nodes, interval.base());
}

/** Halve the supplies, capacities and usages, so that the statistics follow recent changes. */
void LinkGraph::Compress()
{
	this->last_compression = TimerGameEconomy::Date{(TimerGameEconomy::date + this->last_compression).base() / 2};
	rttd_lg_compress(this->nodes);
}

/**
 * Merge a link graph with another one.
 * @param other LinkGraph to be merged into this one.
 */
void LinkGraph::Merge(LinkGraph *other)
{
	TimerGameEconomy::Date age = TimerGameEconomy::date - this->last_compression + 1;
	TimerGameEconomy::Date other_age = TimerGameEconomy::date - other->last_compression + 1;
	NodeID first = this->Size();
	for (NodeID node1 = 0; node1 < other->Size(); ++node1) {
		Station *st = Station::Get((*other)[node1].station);
		NodeID new_node = this->AddNode(st);
		rttd_lg_merge_node(this->nodes, new_node, other->nodes, node1, first, age.base(), other_age.base());
		st->goods[this->cargo].link_graph = this->index;
		st->goods[this->cargo].node = new_node;
	}
	delete other;
}

/**
 * Remove a node from the link graph by overwriting it with the last node.
 * @param id ID of the node to be removed.
 */
void LinkGraph::RemoveNode(NodeID id)
{
	assert(id < this->Size());
	/* The node index is referenced directly from station goods entries, so the moved last node's entry is updated. */
	StationID moved{rttd_lg_remove_node(this->nodes, id)};
	Station::Get(moved)->goods[this->cargo].node = id;
}

/**
 * Add a node to the component and create empty edges associated with it. Set
 * the station's last_component to this component. Calculate the distances to all
 * other nodes. The distances to _all_ nodes are important as the demand
 * calculator relies on their availability.
 * @param st New node's station.
 * @return New node's ID.
 */
NodeID LinkGraph::AddNode(const Station *st)
{
	const GoodsEntry &good = st->goods[this->cargo];
	return rttd_lg_add_node(this->nodes, st->xy.base(), st->index.base(), good.status.Test(GoodsEntry::State::Acceptance));
}

/**
 * Fill an edge with values from a link. Set the restricted or unrestricted
 * update timestamp according to the given update mode.
 * @param to Destination node of the link.
 * @param capacity Capacity of the link.
 * @param usage Usage to be added.
 * @param travel_time Travel time to be added, in ticks.
 * @param modes Update modes to be used.
 */
void LinkGraph::BaseNode::AddEdge(NodeID to, uint capacity, uint usage, uint32_t travel_time, EdgeUpdateModes modes)
{
	rttd_lg_node_add_edge(RN(this), to, capacity, usage, travel_time, modes.base(), TimerGameEconomy::date.base());
}

/**
 * Creates an edge if none exists yet or updates an existing edge.
 * @param to Target node.
 * @param capacity Capacity of the link.
 * @param usage Usage to be added.
 * @param travel_time Travel time to be added, in ticks.
 * @param modes Update modes to be used.
 */
void LinkGraph::BaseNode::UpdateEdge(NodeID to, uint capacity, uint usage, uint32_t travel_time, EdgeUpdateModes modes)
{
	rttd_lg_node_update_edge(RN(this), to, capacity, usage, travel_time, modes.base(), TimerGameEconomy::date.base());
}

/**
 * Remove an outgoing edge from this node.
 * @param to ID of destination node.
 */
void LinkGraph::BaseNode::RemoveEdge(NodeID to)
{
	rttd_lg_node_remove_edge(RN(this), to);
}

/**
 * Update an edge. If mode contains UM_REFRESH refresh the edge to have at
 * least the given capacity and usage, otherwise add the capacity, usage and travel time.
 * In any case set the respective update timestamp(s), according to the given
 * mode.
 * @param capacity Capacity to be added/updated.
 * @param usage Usage to be added.
 * @param travel_time Travel time to be added, in ticks.
 * @param modes Update modes to be applied.
 */
void LinkGraph::BaseEdge::Update(uint capacity, uint usage, uint32_t travel_time, EdgeUpdateModes modes)
{
	rttd_lg_edge_update(reinterpret_cast<RttdLgGraphEdge *>(this), capacity, usage, travel_time, modes.base(), TimerGameEconomy::date.base());
}

/**
 * Resize the component and fill it with empty nodes and edges. Used when
 * loading from save games. The component is expected to be empty before.
 * @param size New size of the component.
 */
void LinkGraph::Init(uint size)
{
	assert(this->Size() == 0);
	rttd_lg_init(this->nodes, size);
}
