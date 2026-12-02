/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file linkgraph.h Declaration of link graph classes used for cargo distribution. */

#ifndef LINKGRAPH_H
#define LINKGRAPH_H

#include "../rust/rust_pool.h"
#include "../core/pool_type.hpp"
#include "../station_base.h"
#include "../timer/timer_game_economy.h"
#include "../saveload/saveload_type.h"
#include "linkgraph_type.h"
#include <span>

class LinkGraph;
struct RttdLinkGraph; ///< The nodes and edges of a link graph, stored in Rust (linkgraph::graph::Graph).
struct RttdLinkGraphNode; ///< A node in Rust (linkgraph::graph::Node), whose first fields are a BaseNode.

/**
 * Type of the pool for link graph components. Each station can be in at up to
 * 32 link graphs. So we allow for plenty of them to be created.
 */
/* Indices and memory of the pool are managed by Rust (rust/openrttd/src/objects/opaque.rs). */
using LinkGraphPool = RustOpaquePool<LinkGraph, LinkGraphID, 32>;
/** The actual pool with link graphs. */
extern LinkGraphPool _link_graph_pool;

/**
 * A connected component of a link graph. Contains a complete set of stations
 * connected by links as nodes and edges. Each component also holds a copy of
 * the link graph settings at the time of its creation. The global settings
 * might change between the creation and join time so we can't rely on them.
 */
class LinkGraph : public RustOpaquePoolItem<LinkGraph, LinkGraphID, &_link_graph_pool> {
public:
	/**
	 * An edge in the link graph. Corresponds to a link between two stations.
	 */
	struct BaseEdge {
		uint capacity = 0; ///< Capacity of the link.
		uint usage = 0; ///< Usage of the link.
		uint64_t travel_time_sum = 0; ///< Sum of the travel times of the link, in ticks.
		TimerGameEconomy::Date last_unrestricted_update{}; ///< When the unrestricted part of the link was last updated.
		TimerGameEconomy::Date last_restricted_update{}; ///< When the restricted part of the link was last updated.
		NodeID dest_node = INVALID_NODE; ///< Destination of the edge.

		BaseEdge(NodeID dest_node = INVALID_NODE);

		/**
		 * Get edge's average travel time.
		 * @return Travel time, in ticks.
		 */
		uint32_t TravelTime() const { return this->travel_time_sum / this->capacity; }

		/**
		 * Get the date of the last update to any part of the edge's capacity.
		 * @return Last update.
		 */
		TimerGameEconomy::Date LastUpdate() const { return std::max(this->last_unrestricted_update, this->last_restricted_update); }

		void Update(uint capacity, uint usage, uint32_t time, EdgeUpdateModes modes);
		void Restrict() { this->last_unrestricted_update = EconomyTime::INVALID_DATE; }
		void Release() { this->last_restricted_update = EconomyTime::INVALID_DATE; }

		/**
		 * Comparison operator based on \c dest_node.
		 * @param rhs The right hand side of the comparison.
		 * @return \c true iff our \c dest_node is smaller than the other's.
		 */
		auto operator<=>(const BaseEdge &rhs) const noexcept
		{
			return this->dest_node <=> rhs.dest_node;
		}

		/**
		 * Compare with a NodeID.
		 * @param rhs The right hand side of the comparison.
		 * @return The std::strong_ordering of the comparison.
		 */
		auto operator<=>(NodeID rhs) const noexcept
		{
			return this->dest_node <=> rhs;
		}

		/**
		 * Compare a NodeID with a BaseEdge
		 * @param lhs The left hand side of the comparison.
		 * @param rhs The right hand side of the comparison.
		 * @return The std::strong_ordering of the comparison.
		 */
		friend inline auto operator<=>(NodeID lhs, const LinkGraph::BaseEdge &rhs) noexcept
		{
			return lhs <=> rhs.dest_node;
		}
	};

	/**
	 * Node of the link graph. contains all relevant information from the associated
	 * station. It's copied so that the link graph job can work on its own data set
	 * in a separate thread.
	 * Nodes are stored in Rust (rust/openrttd/src/linkgraph/graph.rs) and only seen through references; the
	 * outgoing edges, sorted by destination, are reached by #Edges.
	 */
	struct BaseNode {
		uint supply; ///< Supply at the station.
		uint demand; ///< Acceptance at the station.
		StationID station; ///< Station ID.
		TileIndex xy; ///< Location of the station referred to by the node.
		TimerGameEconomy::Date last_update; ///< When the supply was last updated.

		BaseNode() = delete;
		BaseNode(const BaseNode &) = delete;
		BaseNode &operator=(const BaseNode &) = delete;

		std::span<BaseEdge> Edges();
		std::span<const BaseEdge> Edges() const;

		/**
		 * Append an edge while loading; the edges have to be sorted afterwards if not appended in order.
		 * @param edge The edge to append.
		 * @return The appended edge, valid until the edges of the node change.
		 */
		BaseEdge &PushEdge(const BaseEdge &edge);
		void SortEdges();

		/**
		 * Update the node's supply and set last_update to the current date.
		 * @param supply Supply to be added.
		 */
		void UpdateSupply(uint supply)
		{
			this->supply += supply;
			this->last_update = TimerGameEconomy::date;
		}

		/**
		 * Update the node's location on the map.
		 * @param xy New location.
		 */
		void UpdateLocation(TileIndex xy)
		{
			this->xy = xy;
		}

		/**
		 * Set the node's demand.
		 * @param demand New demand for the node.
		 */
		void SetDemand(uint demand)
		{
			this->demand = demand;
		}

		void AddEdge(NodeID to, uint capacity, uint usage, uint32_t time, EdgeUpdateModes modes);
		void UpdateEdge(NodeID to, uint capacity, uint usage, uint32_t time, EdgeUpdateModes modes);
		void RemoveEdge(NodeID to);

		bool HasEdgeTo(NodeID dest) const;

		BaseEdge &operator[](NodeID to);
		const BaseEdge &operator[](NodeID to) const;
	};

	/** Minimum effective distance for timeout calculation. */
	static const uint MIN_TIMEOUT_DISTANCE = 32;

	/** Number of days before deleting links served only by vehicles stopped in depot. */
	static constexpr TimerGameEconomy::Date STALE_LINK_DEPOT_TIMEOUT{1024};

	/** Minimum number of days between subsequent compressions of a LG. */
	static constexpr TimerGameEconomy::Date COMPRESSION_INTERVAL{256};

	/**
	 * Scale a value from a link graph of age orig_age for usage in one of age
	 * target_age. Make sure that the value stays > 0 if it was > 0 before.
	 * @param val Value to be scaled.
	 * @param target_age Age of the target link graph.
	 * @param orig_age Age of the original link graph.
	 * @return scaled value.
	 */
	static inline uint Scale(uint val, TimerGameEconomy::Date target_age, TimerGameEconomy::Date orig_age)
	{
		return val > 0 ? std::max(1U, val * target_age.base() / orig_age.base()) : 0;
	}

	/**
	 * Real constructor.
	 * @param index Unique identifier of this graph.
	 * @param cargo Cargo the link graph is about.
	 */
	LinkGraph(LinkGraphID index, CargoType cargo = INVALID_CARGO);
	LinkGraph(const LinkGraph &other);
	LinkGraph &operator=(const LinkGraph &) = delete;
	~LinkGraph();

	void Init(uint size);
	void ShiftDates(TimerGameEconomy::Date interval);
	void Compress();
	void Merge(LinkGraph *other);

	/* Splitting link graphs is intentionally not implemented.
	 * The overhead in determining connectedness would probably outweigh the
	 * benefit of having to deal with smaller graphs. In real world examples
	 * networks generally grow. Only rarely a network is permanently split.
	 * Reacting to temporary splits here would obviously create performance
	 * problems and detecting the temporary or permanent nature of splits isn't
	 * trivial. */

	/**
	 * Get a node with the specified id.
	 * @param num ID of the node.
	 * @return the Requested node.
	 */
	BaseNode &operator[](NodeID num);

	/**
	 * Get a const reference to a node with the specified id.
	 * @param num ID of the node.
	 * @return the Requested node.
	 */
	const BaseNode &operator[](NodeID num) const;

	/**
	 * Get the current size of the component.
	 * @return Size.
	 */
	NodeID Size() const;

	/**
	 * Get date of last compression.
	 * @return Date of last compression.
	 */
	inline TimerGameEconomy::Date LastCompression() const { return this->last_compression; }

	/**
	 * Get the Rust storage of the nodes and edges.
	 * @return The graph.
	 */
	inline RttdLinkGraph *Rust() { return this->nodes; }

	/**
	 * Get the cargo type this component's link graph refers to.
	 * @return Cargo type.
	 */
	inline CargoType Cargo() const { return this->cargo; }

	/**
	 * Scale a value to its monthly equivalent, based on last compression.
	 * @param base Value to be scaled.
	 * @return Scaled value.
	 */
	inline uint Monthly(uint base) const
	{
		return base * 30 / (TimerGameEconomy::date - this->last_compression + 1).base();
	}

	NodeID AddNode(const Station *st);
	void RemoveNode(NodeID id);

protected:
	friend SaveLoadTable GetLinkGraphDesc();
	friend SaveLoadTable GetLinkGraphJobDesc();
	friend class SlLinkgraphNode;
	friend class SlLinkgraphEdge;
	friend class LinkGraphJob;

	CargoType cargo = INVALID_CARGO; ///< Cargo of this component's link graph.
	TimerGameEconomy::Date last_compression{}; ///< Last time the capacities and supplies were compressed.
	RttdLinkGraph *nodes = nullptr; ///< Nodes in the component, stored in Rust.
};

#endif /* LINKGRAPH_H */
