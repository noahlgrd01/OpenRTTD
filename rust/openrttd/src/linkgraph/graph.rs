/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the link graph structure (`src/linkgraph/linkgraph.cpp`): the nodes and their sorted edges are stored
//! here; the C++ `LinkGraph` owns a graph and reaches its nodes (`BaseNode`, laid out like [`NodeHeader`]) and
//! edges (`BaseEdge`, laid out like [`Edge`]) through pointers into it.

/// `EconomyTime::INVALID_DATE`.
pub const INVALID_DATE: i32 = -1;
/// `StationID::Invalid()`.
const INVALID_STATION: u16 = u16::MAX;
/// `INVALID_TILE`.
const INVALID_TILE: u32 = u32::MAX;

/// `EdgeUpdateMode` bits.
const EUM_INCREASE: u8 = 1 << 0;
const EUM_REFRESH: u8 = 1 << 1;
const EUM_RESTRICTED: u8 = 1 << 2;
const EUM_UNRESTRICTED: u8 = 1 << 3;

/// `LinkGraph::BaseEdge`, same layout as the C++ struct.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub capacity: u32,
    pub usage: u32,
    pub travel_time_sum: u64,
    pub last_unrestricted_update: i32,
    pub last_restricted_update: i32,
    pub dest_node: u16,
}

const _: () = assert!(std::mem::size_of::<Edge>() == 32);

impl Edge {
    /// `BaseEdge(dest_node)`.
    pub fn new(dest_node: u16) -> Edge {
        Edge { capacity: 0, usage: 0, travel_time_sum: 0, last_unrestricted_update: INVALID_DATE, last_restricted_update: INVALID_DATE, dest_node }
    }

    /// `BaseEdge::Update`: add to the capacity, usage and travel time (`Increase`) or make sure they are at least the
    /// given ones (`Refresh`), and set the update dates of the modes.
    pub fn update(&mut self, capacity: u32, usage: u32, travel_time: u32, modes: u8, date: i32) {
        assert!(self.capacity > 0);
        assert!(capacity >= usage);
        if modes & EUM_INCREASE != 0 {
            if self.travel_time_sum == 0 {
                self.travel_time_sum = self.capacity.wrapping_add(capacity) as u64 * travel_time as u64;
            } else if travel_time == 0 {
                self.travel_time_sum = self.travel_time_sum.wrapping_add(self.travel_time_sum / self.capacity as u64 * capacity as u64);
            } else {
                self.travel_time_sum = self.travel_time_sum.wrapping_add(travel_time as u64 * capacity as u64);
            }
            self.capacity = self.capacity.wrapping_add(capacity);
            self.usage = self.usage.wrapping_add(usage);
        } else if modes & EUM_REFRESH != 0 {
            if self.travel_time_sum == 0 {
                self.capacity = self.capacity.max(capacity);
                self.travel_time_sum = travel_time as u64 * self.capacity as u64;
            } else if capacity > self.capacity {
                self.travel_time_sum = self.travel_time_sum / self.capacity as u64 * capacity as u64;
                self.capacity = capacity;
            }
            self.usage = self.usage.max(usage);
        }
        if modes & EUM_UNRESTRICTED != 0 {
            self.last_unrestricted_update = date;
        }
        if modes & EUM_RESTRICTED != 0 {
            self.last_restricted_update = date;
        }
    }
}

/// The fields of `LinkGraph::BaseNode` seen by C++, same layout.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeHeader {
    pub supply: u32,
    pub demand: u32,
    pub station: u16,
    pub xy: u32,
    pub last_update: i32,
}

/// A node: the header C++ sees, then the edges sorted by destination.
#[repr(C)]
#[derive(Clone, Debug)]
pub struct Node {
    pub hdr: NodeHeader,
    pub edges: Vec<Edge>,
}

impl Node {
    /// `BaseNode(xy, st, demand)`.
    pub fn new(xy: u32, station: u16, demand: u32) -> Node {
        Node { hdr: NodeHeader { supply: 0, demand, station, xy, last_update: INVALID_DATE }, edges: Vec::new() }
    }

    /// `lower_bound` of a destination in the sorted edges.
    fn lower_bound(&self, to: u16) -> usize {
        self.edges.partition_point(|e| e.dest_node < to)
    }

    /// `BaseNode::HasEdgeTo`.
    pub fn has_edge_to(&self, to: u16) -> bool {
        self.edges.binary_search_by(|e| e.dest_node.cmp(&to)).is_ok()
    }

    /// The edge to a destination (`BaseNode::operator[]`).
    pub fn edge_mut(&mut self, to: u16) -> Option<&mut Edge> {
        let i = self.lower_bound(to);
        self.edges.get_mut(i).filter(|e| e.dest_node == to)
    }

    /// `BaseNode::AddEdge`.
    pub fn add_edge(&mut self, to: u16, capacity: u32, usage: u32, travel_time: u32, modes: u8, date: i32) {
        assert!(!self.has_edge_to(to));
        let pos = self.edges.partition_point(|e| e.dest_node <= to);
        let mut edge = Edge::new(to);
        edge.capacity = capacity;
        edge.usage = usage;
        edge.travel_time_sum = travel_time as u64 * capacity as u64;
        if modes & EUM_UNRESTRICTED != 0 {
            edge.last_unrestricted_update = date;
        }
        if modes & EUM_RESTRICTED != 0 {
            edge.last_restricted_update = date;
        }
        self.edges.insert(pos, edge);
    }

    /// `BaseNode::UpdateEdge`: create the edge or update the existing one.
    pub fn update_edge(&mut self, to: u16, capacity: u32, usage: u32, travel_time: u32, modes: u8, date: i32) {
        assert!(capacity > 0);
        assert!(usage <= capacity);
        match self.edge_mut(to) {
            None => self.add_edge(to, capacity, usage, travel_time, modes, date),
            Some(e) => e.update(capacity, usage, travel_time, modes, date),
        }
    }

    /// `BaseNode::RemoveEdge`.
    pub fn remove_edge(&mut self, to: u16) {
        let first = self.lower_bound(to);
        let last = self.edges.partition_point(|e| e.dest_node <= to);
        self.edges.drain(first..last);
    }
}

/// `LinkGraph::Scale`: scale a value from a graph of one age to another, staying > 0 if it was. The products are
/// unsigned, as in C++.
pub fn scale(val: u32, target_age: i32, orig_age: i32) -> u32 {
    if val > 0 { 1u32.max(val.wrapping_mul(target_age as u32) / orig_age as u32) } else { 0 }
}

/// The nodes of a link graph.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
}

impl Graph {
    /// `LinkGraph::ShiftDates`: shift all valid dates by an interval.
    pub fn shift_dates(&mut self, interval: i32) {
        for node in &mut self.nodes {
            if node.hdr.last_update != INVALID_DATE {
                node.hdr.last_update += interval;
            }
            for edge in &mut node.edges {
                if edge.last_unrestricted_update != INVALID_DATE {
                    edge.last_unrestricted_update += interval;
                }
                if edge.last_restricted_update != INVALID_DATE {
                    edge.last_restricted_update += interval;
                }
            }
        }
    }

    /// `LinkGraph::Compress`, without the date of the last compression: halve supplies, capacities and usages.
    pub fn compress(&mut self) {
        for node in &mut self.nodes {
            node.hdr.supply /= 2;
            for edge in &mut node.edges {
                if edge.capacity > 0 {
                    let new_capacity = 1u32.max(edge.capacity / 2);
                    if edge.capacity < (1 << 16) {
                        edge.travel_time_sum = edge.travel_time_sum.wrapping_mul(new_capacity as u64) / edge.capacity as u64;
                    } else if edge.travel_time_sum != 0 {
                        edge.travel_time_sum = 1u64.max(edge.travel_time_sum / 2);
                    }
                    edge.capacity = new_capacity;
                    edge.usage /= 2;
                }
            }
        }
    }

    /// The part of `LinkGraph::Merge` for one node of the other graph, after C++ added it as `new_node`: scaled
    /// supply and edges, with the destinations moved by `first`.
    pub fn merge_node(&mut self, new_node: u16, other: &Graph, node: u16, first: u16, age: i32, other_age: i32) {
        let src = &other.nodes[node as usize];
        let dst = &mut self.nodes[new_node as usize];
        dst.hdr.supply = scale(src.hdr.supply, age, other_age);
        for e in &src.edges {
            let mut new_edge = Edge::new(first.wrapping_add(e.dest_node));
            new_edge.capacity = scale(e.capacity, age, other_age);
            new_edge.usage = scale(e.usage, age, other_age);
            // Scaled as uint, as in C++.
            new_edge.travel_time_sum = scale(e.travel_time_sum as u32, age, other_age) as u64;
            dst.edges.push(new_edge);
        }
    }

    /// `LinkGraph::RemoveNode`: overwrite the node with the last one; the station of the moved node, whose goods
    /// entry C++ has to update.
    pub fn remove_node(&mut self, id: u16) -> u16 {
        assert!((id as usize) < self.nodes.len());
        let last_node = (self.nodes.len() - 1) as u16;
        let moved_station = self.nodes[last_node as usize].hdr.station;
        // The node index is referenced from the goods entries, so the other positions must remain.
        self.nodes.swap_remove(id as usize);
        for n in &mut self.nodes {
            let first = n.lower_bound(id);
            let last = n.edges.partition_point(|e| e.dest_node <= id);
            n.edges.drain(first..last);
            // The edges are sorted: an edge to the last node is the last one; it moves to the removed one's place.
            if n.edges.last().is_some_and(|e| e.dest_node == last_node) {
                let mut e = n.edges.pop().expect("last edge");
                e.dest_node = id;
                n.edges.insert(first, e);
            }
        }
        moved_station
    }

    /// `LinkGraph::AddNode`.
    pub fn add_node(&mut self, xy: u32, station: u16, demand: u32) -> u16 {
        self.nodes.push(Node::new(xy, station, demand));
        (self.nodes.len() - 1) as u16
    }

    /// `LinkGraph::Init`: empty nodes for loading.
    pub fn init(&mut self, size: usize) {
        assert!(self.nodes.is_empty());
        self.nodes.resize_with(size, || Node::new(INVALID_TILE, INVALID_STATION, 0));
    }
}

/// The C ABI of the graph. Pointers to graphs come from `rttd_lg_new`/`rttd_lg_clone`, pointers to nodes from
/// `rttd_lg_node`; both stay valid until the graph is freed or (for nodes) a node is added or removed.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_lg_new() -> *mut Graph {
        Box::into_raw(Box::default())
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_clone(g: *const Graph) -> *mut Graph {
        Box::into_raw(Box::new(unsafe { (*g).clone() }))
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_free(g: *mut Graph) {
        if !g.is_null() {
            drop(unsafe { Box::from_raw(g) });
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_size(g: *const Graph) -> u16 {
        unsafe { (*g).nodes.len() as u16 }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_node(g: *mut Graph, id: u16) -> *mut Node {
        unsafe { &mut (&mut (*g).nodes)[id as usize] }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_init(g: *mut Graph, size: u32) {
        unsafe { (*g).init(size as usize) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_add_node(g: *mut Graph, xy: u32, station: u16, demand: u32) -> u16 {
        unsafe { (*g).add_node(xy, station, demand) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_remove_node(g: *mut Graph, id: u16) -> u16 {
        unsafe { (*g).remove_node(id) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_shift_dates(g: *mut Graph, interval: i32) {
        unsafe { (*g).shift_dates(interval) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_compress(g: *mut Graph) {
        unsafe { (*g).compress() }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_merge_node(g: *mut Graph, new_node: u16, other: *const Graph, node: u16, first: u16, age: i32, other_age: i32) {
        unsafe { (*g).merge_node(new_node, &*other, node, first, age, other_age) }
    }

    /// The edges of a node, sorted by destination.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_node_edges(n: *mut Node, len: *mut usize) -> *mut Edge {
        let n = unsafe { &mut *n };
        unsafe { *len = n.edges.len() };
        n.edges.as_mut_ptr()
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_node_edge(n: *mut Node, to: u16) -> *mut Edge {
        match unsafe { (*n).edge_mut(to) } {
            Some(e) => e,
            None => std::ptr::null_mut(),
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_node_has_edge(n: *const Node, to: u16) -> bool {
        unsafe { (*n).has_edge_to(to) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_node_add_edge(n: *mut Node, to: u16, capacity: u32, usage: u32, travel_time: u32, modes: u8, date: i32) {
        unsafe { (*n).add_edge(to, capacity, usage, travel_time, modes, date) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_node_update_edge(n: *mut Node, to: u16, capacity: u32, usage: u32, travel_time: u32, modes: u8, date: i32) {
        unsafe { (*n).update_edge(to, capacity, usage, travel_time, modes, date) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_node_remove_edge(n: *mut Node, to: u16) {
        unsafe { (*n).remove_edge(to) }
    }

    /// Append an edge (loading); the pointer is valid until the next change of the node's edges.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_node_push_edge(n: *mut Node, edge: Edge) -> *mut Edge {
        let edges = unsafe { &mut (*n).edges };
        edges.push(edge);
        edges.last_mut().expect("pushed edge")
    }

    /// Sort the edges of a node by destination (loading old savegames).
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_node_sort_edges(n: *mut Node) {
        unsafe { (*n).edges.sort_by_key(|e| e.dest_node) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_lg_edge_update(e: *mut Edge, capacity: u32, usage: u32, travel_time: u32, modes: u8, date: i32) {
        unsafe { (*e).update(capacity, usage, travel_time, modes, date) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_node_moves_last() {
        let mut g = Graph::default();
        for i in 0..4 {
            g.add_node(i, i as u16 + 10, 1);
        }
        for i in 0..4u16 {
            for j in 0..4u16 {
                if i != j {
                    g.nodes[i as usize].add_edge(j, 5, 1, 3, EUM_UNRESTRICTED, 7);
                }
            }
        }
        assert_eq!(g.remove_node(1), 13);
        assert_eq!(g.nodes.len(), 3);
        assert_eq!(g.nodes[1].hdr.station, 13);
        for n in &g.nodes {
            let dests: Vec<u16> = n.edges.iter().map(|e| e.dest_node).collect();
            assert!(dests.windows(2).all(|w| w[0] < w[1]));
            assert!(dests.iter().all(|&d| d < 3));
        }
        assert_eq!(g.nodes[0].edges.iter().map(|e| e.dest_node).collect::<Vec<_>>(), vec![1, 2]);
    }
}
