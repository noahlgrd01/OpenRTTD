/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! The calculation of a link graph job: demands, the two passes of the multi-commodity flow solver and the flow
//! mapper, in the order of `LinkGraphSchedule`'s handlers.

use super::flowstat::{FlowStatMap, add_flow, finalize_local_consumption, pass_on_flow};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};

fn map_ref() -> &'static crate::map::MapState {
    // SAFETY: the map is not resized while a link graph job runs (jobs are aborted first).
    unsafe { crate::map::map() }
}

/// `INVALID_NODE`.
const INVALID_NODE: u16 = u16::MAX;
/// `Ticks::DAY_TICKS`.
const DAY_TICKS: u32 = 74;
/// `Path::PATH_CAP_MULTIPLIER` and the clamp limits of free capacities.
const PATH_CAP_MULTIPLIER: i32 = 16;
const PATH_CAP_MIN_FREE: i32 = (i32::MIN + 1) / PATH_CAP_MULTIPLIER;
const PATH_CAP_MAX_FREE: i32 = (i32::MAX - 1) / PATH_CAP_MULTIPLIER;

/// A node of the link graph (`LinkGraph::BaseNode`); its edges are `num_edges` edges from `first_edge` on.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LgNode {
    pub supply: u32,
    pub demand: u32,
    pub xy: u32,
    pub first_edge: u32,
    pub num_edges: u32,
    pub station: u16,
}

/// An edge of the link graph (`LinkGraph::BaseEdge`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LgEdge {
    pub travel_time_sum: u64,
    pub capacity: u32,
    pub dest: u16,
}

/// The job to calculate, with the settings copied when it was spawned.
#[repr(C)]
pub struct LgJobInput {
    pub nodes: *const LgNode,
    pub edges: *const LgEdge,
    pub num_nodes: u16,
    pub accuracy: u8,
    pub demand_size: u8,
    pub demand_distance: u8,
    pub short_path_saturation: u8,
    /// `DistributionType` of the cargo.
    pub distribution: u8,
    /// Whether the cargo is passengers, mail or express cargo.
    pub express: bool,
    /// The run time in days the flows are scaled by.
    pub scale_runtime: u32,
    /// `LinkGraphJob::job_aborted`.
    pub aborted: *const AtomicBool,
}

/// Receives the result of a job.
#[repr(C)]
pub struct LgJobOutput {
    pub ctx: *mut std::ffi::c_void,
    /// The planned flow over edge `edge` (index among the node's edges) of `node`.
    pub edge_flow: unsafe extern "C" fn(ctx: *mut std::ffi::c_void, node: u16, edge: u32, flow: u32),
    /// A flow statistic of `node`: cargo from `origin`, shares with cumulative keys.
    pub flow_stat: unsafe extern "C" fn(ctx: *mut std::ffi::c_void, node: u16, origin: u16, unrestricted: u32, keys: *const u32, vias: *const u16, count: u32),
}

/// `Path`: a leg of a path, in an arena; parents are arena indices.
#[derive(Clone, Copy)]
struct Path {
    distance: u32,
    capacity: u32,
    free_capacity: i32,
    flow: u32,
    node: u16,
    origin: u16,
    num_children: u32,
    parent: u32,
    /// `CapacityAnnotation::cached_annotation`.
    cached: i32,
}

/// No path (`nullptr`) and `Path::invalid_path` in path vectors and parents.
const NO_PATH: u32 = u32::MAX;
const INVALID_PATH: u32 = u32::MAX - 1;

impl Path {
    /// `Path(n, source)`.
    fn new(node: u16, source: bool) -> Path {
        Path {
            distance: if source { 0 } else { u32::MAX },
            capacity: if source { u32::MAX } else { 0 },
            free_capacity: if source { i32::MAX } else { i32::MIN },
            flow: 0,
            node,
            origin: if source { node } else { INVALID_NODE },
            num_children: 0,
            parent: NO_PATH,
            cached: 0,
        }
    }
}

/// `Path::GetCapacityRatio`: the int product is divided as an unsigned value, as in C++.
fn capacity_ratio(free: i32, total: u32) -> i32 {
    let clamped = free.clamp(PATH_CAP_MIN_FREE, PATH_CAP_MAX_FREE);
    ((clamped * PATH_CAP_MULTIPLIER) as u32 / total.max(1)) as i32
}

/// `Clamp` of OpenTTD.
fn clamp_u32(a: u32, min: u32, max: u32) -> u32 {
    debug_assert!(min <= max);
    if a <= min {
        min
    } else if a >= max {
        max
    } else {
        a
    }
}

/// `LinkGraphJob::NodeAnnotation`.
struct Node {
    supply: u32,
    demand: u32,
    xy: u32,
    station: u16,
    undelivered_supply: u32,
    /// Paths through this node, those with flow 0 in the back.
    paths: VecDeque<u32>,
    flows: FlowStatMap,
    /// Destinations and planned flows of the edges.
    edge_dest: Vec<u16>,
    edge_capacity: Vec<u32>,
    edge_travel_time_sum: Vec<u64>,
    edge_flow: Vec<u32>,
    /// `demand` and `unsatisfied_demand` to each node.
    demands: Vec<(u32, u32)>,
}

impl Node {
    fn edge(&self, to: u16) -> usize {
        self.edge_dest.iter().position(|&d| d == to).expect("edge to node")
    }
    fn deliver_supply(&mut self, to: u16, amount: u32) {
        self.undelivered_supply = self.undelivered_supply.wrapping_sub(amount);
        let d = &mut self.demands[to as usize];
        d.0 = d.0.wrapping_add(amount);
        d.1 = d.1.wrapping_add(amount);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Annotation {
    Distance,
    Capacity,
}

struct Job {
    nodes: Vec<Node>,
    paths: Vec<Path>,
    free_paths: Vec<u32>,
    accuracy: u32,
    demand_size: u32,
    demand_distance: u32,
    short_path_saturation: u32,
    distribution: u8,
    express: bool,
    aborted: *const AtomicBool,
    max_saturation: u32,
}

impl Job {
    fn size(&self) -> u16 {
        self.nodes.len() as u16
    }

    fn is_aborted(&self) -> bool {
        // SAFETY: the C++ job outlives its calculation.
        !self.aborted.is_null() && unsafe { (*self.aborted).load(Ordering::Acquire) }
    }

    fn alloc_path(&mut self, p: Path) -> u32 {
        if let Some(i) = self.free_paths.pop() {
            self.paths[i as usize] = p;
            i
        } else {
            self.paths.push(p);
            (self.paths.len() - 1) as u32
        }
    }

    fn free_path(&mut self, i: u32) {
        self.free_paths.push(i);
    }

    fn p(&self, i: u32) -> &Path {
        &self.paths[i as usize]
    }

    fn pm(&mut self, i: u32) -> &mut Path {
        &mut self.paths[i as usize]
    }

    /// `Path::Detach`.
    fn detach(&mut self, i: u32) {
        let parent = self.p(i).parent;
        if parent != NO_PATH {
            self.pm(parent).num_children -= 1;
            self.pm(i).parent = NO_PATH;
        }
    }

    /// `Path::Fork`.
    fn fork(&mut self, i: u32, base: u32, cap: u32, free_cap: i32, dist: u32) {
        let b = *self.p(base);
        {
            let p = self.pm(i);
            p.capacity = b.capacity.min(cap);
            p.free_capacity = b.free_capacity.min(free_cap);
            p.distance = b.distance.wrapping_add(dist);
            debug_assert!(p.distance > 0);
        }
        if self.p(i).parent != base {
            self.detach(i);
            self.pm(i).parent = base;
            self.pm(base).num_children += 1;
        }
        self.pm(i).origin = b.origin;
    }

    /// `Path::AddFlow`: push flow along the path from the source; the flow actually pushed.
    fn path_add_flow(&mut self, i: u32, mut new_flow: u32, max_saturation: u32) -> u32 {
        let parent = self.p(i).parent;
        if parent != NO_PATH {
            let from = self.p(parent).node as usize;
            let to = self.p(i).node;
            let e = self.nodes[from].edge(to);
            if max_saturation != u32::MAX {
                let usable_cap = self.nodes[from].edge_capacity[e].wrapping_mul(max_saturation) / 100;
                let flow = self.nodes[from].edge_flow[e];
                if usable_cap > flow {
                    new_flow = new_flow.min(usable_cap - flow);
                } else {
                    return 0;
                }
            }
            new_flow = self.path_add_flow(parent, new_flow, max_saturation);
            if self.p(i).flow == 0 && new_flow > 0 {
                self.nodes[from].paths.push_front(i);
            }
            let f = &mut self.nodes[from].edge_flow[e];
            *f = f.wrapping_add(new_flow);
        }
        let p = self.pm(i);
        p.flow = p.flow.wrapping_add(new_flow);
        new_flow
    }

    /// `IsBetter` of the annotations: whether `base` plus the edge is a better path to `dest` than its current one.
    fn is_better(&self, kind: Annotation, dest: u32, base: u32, cap: u32, free_cap: i32, dist: u32) -> bool {
        let d = self.p(dest);
        let b = self.p(base);
        match kind {
            Annotation::Distance => {
                // A disconnected path is worse than any other.
                if b.distance == u32::MAX {
                    return false;
                } else if d.distance == u32::MAX {
                    return true;
                }
                if free_cap > 0 && b.free_capacity > 0 {
                    // Both have capacity left: compare the distances; a path with capacity left beats one without.
                    if d.free_capacity > 0 { b.distance.wrapping_add(dist) < d.distance } else { true }
                } else if d.free_capacity > 0 {
                    false
                } else {
                    b.distance.wrapping_add(dist) < d.distance
                }
            }
            Annotation::Capacity => {
                let min_cap = capacity_ratio(b.free_capacity.min(free_cap), b.capacity.min(cap));
                let this_cap = capacity_ratio(d.free_capacity, d.capacity);
                if min_cap == this_cap {
                    // Same capacities: the shorter connected path is better.
                    if b.distance == u32::MAX { false } else { b.distance.wrapping_add(dist) < d.distance }
                } else {
                    min_cap > this_cap
                }
            }
        }
    }

    /// The position of a path in the ordered set of `Dijkstra`: ascending (distance, node) for distances,
    /// descending (capacity ratio, node) for capacities.
    fn key(&self, kind: Annotation, i: u32) -> (i64, i32) {
        let p = self.p(i);
        match kind {
            Annotation::Distance => (p.distance as i64, p.node as i32),
            Annotation::Capacity => (-(p.cached as i64), -(p.node as i32)),
        }
    }

    fn update_annotation(&mut self, kind: Annotation, i: u32) {
        if kind == Annotation::Capacity {
            let p = self.pm(i);
            p.cached = capacity_ratio(p.free_capacity, p.capacity);
        }
    }

    /// The neighbours visited from `node` in a search from `source`: the edges in the first pass, the planned flows
    /// from the source in the second one (`GraphEdgeIterator` and `FlowEdgeIterator`).
    fn neighbours(&self, kind: Annotation, source: u16, node: u16, station_to_node: &[u16]) -> Vec<u16> {
        let n = &self.nodes[node as usize];
        match kind {
            Annotation::Distance => n.edge_dest.clone(),
            Annotation::Capacity => match n.flows.get(&self.nodes[source as usize].station) {
                Some(fs) => fs.shares.values().map(|&st| station_to_node[st as usize]).collect(),
                None => Vec::new(),
            },
        }
    }

    /// `MultiCommodityFlow::Dijkstra`.
    fn dijkstra(&mut self, kind: Annotation, source_node: u16, paths: &mut Vec<u32>, station_to_node: &[u16]) {
        let size = self.size();
        let mut annos: BTreeSet<((i64, i32), u32)> = BTreeSet::new();
        paths.clear();
        paths.resize(size as usize, NO_PATH);
        for node in 0..size {
            let anno = self.alloc_path(Path::new(node, node == source_node));
            self.update_annotation(kind, anno);
            annos.insert((self.key(kind, anno), anno));
            paths[node as usize] = anno;
        }
        while let Some((_, source)) = annos.pop_first() {
            let from = self.p(source).node;
            for to in self.neighbours(kind, source_node, from, station_to_node) {
                // Not a real edge but a consumption sign.
                if to == from {
                    continue;
                }
                let n = &self.nodes[from as usize];
                let e = n.edge(to);
                let mut capacity = n.edge_capacity[e];
                if self.max_saturation != u32::MAX {
                    capacity = capacity.wrapping_mul(self.max_saturation) / 100;
                    if capacity == 0 {
                        capacity = 1;
                    }
                }
                let distance = map_ref().distance_max_plus_manhattan(n.xy, self.nodes[to as usize].xy).wrapping_add(1);
                // Prioritise the fastest route for passengers, mail and express cargo; a default travel time from
                // the distance at an average speed of 1 tile/day.
                let travel_time = (n.edge_travel_time_sum[e] / n.edge_capacity[e] as u64) as u32;
                let time = if travel_time != 0 { travel_time.wrapping_add(DAY_TICKS) } else { distance.wrapping_mul(DAY_TICKS) };
                let distance_anno = if self.express { time } else { distance };
                let free = capacity.wrapping_sub(n.edge_flow[e]) as i32;

                let dest = paths[to as usize];
                if self.is_better(kind, dest, source, capacity, free, distance_anno) {
                    annos.remove(&(self.key(kind, dest), dest));
                    self.fork(dest, source, capacity, free, distance_anno);
                    self.update_annotation(kind, dest);
                    annos.insert((self.key(kind, dest), dest));
                }
            }
        }
    }

    /// `MultiCommodityFlow::CleanupPaths`: delete the paths without flow.
    fn cleanup_paths(&mut self, source_id: u16, paths: &mut Vec<u32>) {
        let source = paths[source_id as usize];
        paths[source_id as usize] = NO_PATH;
        for i in 0..paths.len() {
            let mut path = paths[i];
            if path == NO_PATH {
                continue;
            }
            if self.p(path).parent == source {
                self.detach(path);
            }
            while path != source && path != NO_PATH && self.p(path).flow == 0 {
                let parent = self.p(path).parent;
                self.detach(path);
                if self.p(path).num_children == 0 {
                    paths[self.p(path).node as usize] = NO_PATH;
                    self.free_path(path);
                }
                path = parent;
            }
        }
        self.free_path(source);
        paths.clear();
    }

    /// `MultiCommodityFlow::PushFlow`.
    fn push_flow(&mut self, node: u16, to: u16, path: u32, accuracy: u32, max_saturation: u32) -> u32 {
        let (demand, unsatisfied) = self.nodes[node as usize].demands[to as usize];
        debug_assert!(unsatisfied > 0);
        let mut flow = clamp_u32(demand / accuracy, 1, unsatisfied);
        flow = self.path_add_flow(path, flow, max_saturation);
        let d = &mut self.nodes[node as usize].demands[to as usize];
        debug_assert!(flow <= d.1);
        d.1 -= flow;
        flow
    }

    fn unsatisfied(&self, from: u16, to: u16) -> u32 {
        self.nodes[from as usize].demands[to as usize].1
    }

    /// `MCF1stPass::FindCycleFlow`.
    fn find_cycle_flow(&self, path: &[u32], cycle_begin: u32) -> u32 {
        let mut flow = u32::MAX;
        let mut c = cycle_begin;
        loop {
            flow = flow.min(self.p(c).flow);
            c = path[self.p(c).node as usize];
            if c == cycle_begin {
                return flow;
            }
        }
    }

    /// `MCF1stPass::EliminateCycle`.
    fn eliminate_cycle(&mut self, path: &[u32], cycle_begin: u32, flow: u32) {
        let cycle_end = cycle_begin;
        let mut c = cycle_begin;
        loop {
            let prev = self.p(c).node;
            self.pm(c).flow -= flow;
            if self.p(c).flow == 0 {
                let parent_node = self.p(self.p(c).parent).node as usize;
                let list = &mut self.nodes[parent_node].paths;
                if let Some(pos) = list.iter().position(|&x| x == c) {
                    list.remove(pos);
                    list.push_back(c);
                }
            }
            c = path[prev as usize];
            let to = self.p(c).node;
            let n = &mut self.nodes[prev as usize];
            let e = n.edge(to);
            debug_assert!(flow <= n.edge_flow[e]);
            n.edge_flow[e] -= flow;
            if c == cycle_end {
                break;
            }
        }
    }

    /// `MCF1stPass::EliminateCycles(path, origin, next)`: eliminate the cycles of flow from `origin` through `next`.
    fn eliminate_cycles_from(&mut self, path: &mut Vec<u32>, origin_id: u16, next_id: u16) -> bool {
        let at_next_pos = path[next_id as usize];

        // This node has already been searched.
        if at_next_pos == INVALID_PATH {
            return false;
        }

        if at_next_pos == NO_PATH {
            // Summarise the paths with the same origin and next hop, keeping one path per next hop.
            let mut next_hops: BTreeMap<u16, u32> = BTreeMap::new();
            let mut i = 0;
            while i < self.nodes[next_id as usize].paths.len() {
                let new_child = self.nodes[next_id as usize].paths[i];
                let new_flow = self.p(new_child).flow;
                if new_flow == 0 {
                    break;
                }
                if self.p(new_child).origin == origin_id {
                    let node = self.p(new_child).node;
                    match next_hops.get(&node) {
                        None => {
                            next_hops.insert(node, new_child);
                            i += 1;
                        }
                        Some(&child) => {
                            self.pm(child).flow += new_flow;
                            self.pm(new_child).flow -= new_flow;
                            let list = &mut self.nodes[next_id as usize].paths;
                            list.remove(i);
                            list.push_back(new_child);
                        }
                    }
                } else {
                    i += 1;
                }
            }
            let mut found = false;
            // Search the next hops for nodes already visited.
            for &child in next_hops.values() {
                if self.p(child).flow > 0 {
                    // Push the child into the path vector and search its hops.
                    path[next_id as usize] = child;
                    let node = self.p(child).node;
                    found = self.eliminate_cycles_from(path, origin_id, node) || found;
                }
            }
            // All paths departing from this node have been searched.
            path[next_id as usize] = if found { NO_PATH } else { INVALID_PATH };
            return found;
        }

        // The node has already been visited: a cycle.
        let flow = self.find_cycle_flow(path, at_next_pos);
        if flow > 0 {
            self.eliminate_cycle(path, at_next_pos, flow);
            return true;
        }
        false
    }

    /// `MCF1stPass::EliminateCycles`.
    fn eliminate_cycles(&mut self) -> bool {
        let mut cycles_found = false;
        let size = self.size();
        let mut path = vec![NO_PATH; size as usize];
        for node in 0..size {
            path.fill(NO_PATH);
            cycles_found |= self.eliminate_cycles_from(&mut path, node, node);
        }
        cycles_found
    }

    /// `MCF1stPass`: saturate the shortest paths first, then eliminate cycles.
    fn mcf_first_pass(&mut self) {
        self.max_saturation = self.short_path_saturation;
        let size = self.size();
        let accuracy = self.accuracy;
        let mut paths = Vec::new();
        let mut finished_sources = vec![false; size as usize];
        loop {
            let mut more_loops = false;
            for source in 0..size {
                if finished_sources[source as usize] {
                    continue;
                }
                self.dijkstra(Annotation::Distance, source, &mut paths, &[]);

                let mut source_demand_left = false;
                for dest in 0..size {
                    if self.unsatisfied(source, dest) > 0 {
                        let path = paths[dest as usize];
                        assert!(path != NO_PATH);
                        // Only paths not exceeding the maximum saturation; when the demand cannot be satisfied at
                        // all, overload the path.
                        if self.p(path).free_capacity > 0 && self.push_flow(source, dest, path, accuracy, self.max_saturation) > 0 {
                            // More flow might fit on the next run.
                            more_loops = more_loops || self.unsatisfied(source, dest) > 0;
                        } else if self.unsatisfied(source, dest) == self.nodes[source as usize].demands[dest as usize].0
                            && self.p(path).free_capacity > i32::MIN
                        {
                            self.push_flow(source, dest, path, accuracy, u32::MAX);
                        }
                        if self.unsatisfied(source, dest) > 0 {
                            source_demand_left = true;
                        }
                    }
                }
                finished_sources[source as usize] = !source_demand_left;
                self.cleanup_paths(source, &mut paths);
            }
            if !((more_loops || self.eliminate_cycles()) && !self.is_aborted()) {
                break;
            }
        }
    }

    /// `MCF2ndPass`: assign the remaining demand to the most capacious paths of the planned flows.
    fn mcf_second_pass(&mut self) {
        self.max_saturation = u32::MAX;
        let size = self.size();
        let accuracy = self.accuracy;
        let mut station_to_node: Vec<u16> = Vec::new();
        for (i, n) in self.nodes.iter().enumerate() {
            let st = n.station as usize;
            if st >= station_to_node.len() {
                station_to_node.resize(st + 1, 0);
            }
            station_to_node[st] = i as u16;
        }
        let mut paths = Vec::new();
        let mut finished_sources = vec![false; size as usize];
        let mut demand_left = true;
        while demand_left && !self.is_aborted() {
            demand_left = false;
            for source in 0..size {
                if finished_sources[source as usize] {
                    continue;
                }
                self.dijkstra(Annotation::Capacity, source, &mut paths, &station_to_node);

                let mut source_demand_left = false;
                for dest in 0..size {
                    let path = paths[dest as usize];
                    if self.unsatisfied(source, dest) > 0 && self.p(path).free_capacity > i32::MIN {
                        self.push_flow(source, dest, path, accuracy, u32::MAX);
                        if self.unsatisfied(source, dest) > 0 {
                            demand_left = true;
                            source_demand_left = true;
                        }
                    }
                }
                finished_sources[source as usize] = !source_demand_left;
                self.cleanup_paths(source, &mut paths);
            }
        }
    }

    /// `FlowMapper::Run`: turn the paths into flow statistics, then drop the paths.
    fn map_flows(&mut self, scale_runtime: Option<u32>) {
        for node_id in 0..self.nodes.len() {
            let prev = self.nodes[node_id].station;
            let list: Vec<u32> = self.nodes[node_id].paths.iter().copied().collect();
            for path in list {
                let p = *self.p(path);
                if p.flow == 0 {
                    break;
                }
                let via = self.nodes[p.node as usize].station;
                let origin = self.nodes[p.origin as usize].station;
                debug_assert!(prev != via && via != origin);
                // All of the flow is marked for local consumption at the node.
                add_flow(&mut self.nodes[p.node as usize].flows, origin, via, p.flow);
                if prev != origin {
                    // Pass some of the flow marked for local consumption at prev on.
                    pass_on_flow(&mut self.nodes[node_id].flows, origin, via, p.flow);
                } else {
                    // Prev is the origin: simply add the flow.
                    add_flow(&mut self.nodes[node_id].flows, origin, via, p.flow);
                }
            }
        }
        for node in &mut self.nodes {
            // Remove the local consumption shares marked as invalid.
            finalize_local_consumption(&mut node.flows, node.station);
            if let Some(runtime) = scale_runtime {
                // Scale by the time the graph has been running without being compressed.
                for fs in node.flows.values_mut() {
                    fs.scale_to_monthly(runtime);
                }
            }
            node.paths.clear();
        }
        self.paths.clear();
        self.free_paths.clear();
    }

    /// `DemandCalculator`.
    fn calc_demands(&mut self) {
        let map = map_ref();
        let base_distance = crate::core::math::int_sqrt(map.distance_max_plus_manhattan(0, map.tile_xy(map.max_x(), map.max_y()))) as i32;
        let accuracy = self.accuracy as i32;
        let mut mod_dist = self.demand_distance as i32;
        if mod_dist > 100 {
            // Increase the effect of values over 100 quadratically.
            let over100 = mod_dist - 100;
            mod_dist = 100 + (over100 * over100) / 12;
        }
        let symmetric = match self.distribution {
            1 => false,
            2 => true,
            // Manual distribution: nothing to do.
            _ => return,
        };
        let mod_size = self.demand_size;

        let mut supplies: VecDeque<u16> = VecDeque::new();
        let mut demands: VecDeque<u16> = VecDeque::new();
        let mut num_supplies: u32 = 0;
        let mut num_demands: u32 = 0;
        let mut supply_sum: u32 = 0;

        for (i, node) in self.nodes.iter().enumerate() {
            supply_sum = supply_sum.wrapping_add(node.supply);
            if node.supply > 0 {
                supplies.push_back(i as u16);
                num_supplies += 1;
            }
            if node.demand > 0 {
                demands.push_back(i as u16);
                num_demands += 1;
            }
        }

        if num_supplies == 0 || num_demands == 0 {
            return;
        }

        // Mean acceptance attributed to each node.
        let demand_per_node = if symmetric { (supply_sum / num_demands).max(1) } else { 0 };
        let mut chance: u32 = 0;

        while let Some(from_id) = (!demands.is_empty()).then(|| supplies.pop_front()).flatten() {
            let mut i = 0;
            while i < num_demands {
                i += 1;
                let to_id = demands.pop_front().expect("demand node");
                if from_id == to_id {
                    // Only one node with supply and demand left.
                    if demands.is_empty() && supplies.is_empty() {
                        return;
                    }
                    demands.push_back(to_id);
                    continue;
                }

                let (from, to) = (&self.nodes[from_id as usize], &self.nodes[to_id as usize]);
                let supply =
                    if symmetric { (from.supply.wrapping_mul(to.supply.max(1)).wrapping_mul(mod_size) / 100 / demand_per_node).max(1) } else { from.supply }
                        as i32;
                debug_assert!(supply > 0);

                const DIVISOR_SCALE: i32 = 16;
                let mut scaled_distance = base_distance;
                if mod_dist > 0 {
                    let distance = map.distance_max_plus_manhattan(from.xy, to.xy) as i32;
                    // Scale the distance around base_distance by mod_dist * (100 / 1024), not negative.
                    scaled_distance = 0.max(base_distance + ((distance - base_distance) * mod_dist) / 1024);
                }
                // Scale the accuracy by the distance around accuracy / 2.
                let divisor = DIVISOR_SCALE + (accuracy * scaled_distance * DIVISOR_SCALE) / (base_distance * 2);
                debug_assert!(divisor >= DIVISOR_SCALE);

                let mut demand_forw: u32 = 0;
                if divisor <= supply.wrapping_mul(DIVISOR_SCALE) {
                    // At first only demand with effective supply / accuracy divisor >= 1.
                    demand_forw = (supply.wrapping_mul(DIVISOR_SCALE) / divisor) as u32;
                } else {
                    chance += 1;
                    if chance > (accuracy as u32).wrapping_mul(num_demands).wrapping_mul(num_supplies) {
                        // After some trying, distribute the remaining supply to other nodes too.
                        demand_forw = 1;
                    }
                }

                demand_forw = demand_forw.min(self.nodes[from_id as usize].undelivered_supply);

                // `SetDemands`.
                if symmetric && self.nodes[from_id as usize].demand > 0 {
                    let mut demand_back = demand_forw.wrapping_mul(mod_size) / 100;
                    let undelivered = self.nodes[to_id as usize].undelivered_supply;
                    if demand_back > undelivered {
                        demand_back = undelivered;
                        demand_forw = (demand_back.wrapping_mul(100) / mod_size).max(1);
                    }
                    self.nodes[to_id as usize].deliver_supply(from_id, demand_back);
                }
                self.nodes[from_id as usize].deliver_supply(to_id, demand_forw);

                let to = &self.nodes[to_id as usize];
                let demand_left = if symmetric { (to.supply == 0 || to.undelivered_supply > 0) && to.demand > 0 } else { to.demand > 0 };
                if demand_left {
                    demands.push_back(to_id);
                } else {
                    num_demands -= 1;
                }

                if self.nodes[from_id as usize].undelivered_supply == 0 {
                    break;
                }
            }

            if self.nodes[from_id as usize].undelivered_supply != 0 {
                supplies.push_back(from_id);
            } else {
                num_supplies -= 1;
            }
        }
    }
}

/// Run the calculation of a link graph job; false when it was aborted (nothing is written then).
pub fn run_job(input: &LgJobInput, output: &LgJobOutput) -> bool {
    let n = input.num_nodes as usize;
    // SAFETY: C++ passes arrays of the given sizes, alive during the call.
    let in_nodes = unsafe { std::slice::from_raw_parts(input.nodes, n) };
    let num_edges = in_nodes.iter().map(|x| (x.first_edge + x.num_edges) as usize).max().unwrap_or(0);
    let in_edges = unsafe { std::slice::from_raw_parts(input.edges, num_edges) };

    let nodes = in_nodes
        .iter()
        .map(|x| {
            let edges = &in_edges[x.first_edge as usize..(x.first_edge + x.num_edges) as usize];
            Node {
                supply: x.supply,
                demand: x.demand,
                xy: x.xy,
                station: x.station,
                undelivered_supply: x.supply,
                paths: VecDeque::new(),
                flows: FlowStatMap::new(),
                edge_dest: edges.iter().map(|e| e.dest).collect(),
                edge_capacity: edges.iter().map(|e| e.capacity).collect(),
                edge_travel_time_sum: edges.iter().map(|e| e.travel_time_sum).collect(),
                edge_flow: vec![0; edges.len()],
                demands: vec![(0, 0); n],
            }
        })
        .collect();

    let mut job = Job {
        nodes,
        paths: Vec::new(),
        free_paths: Vec::new(),
        accuracy: input.accuracy as u32,
        demand_size: input.demand_size as u32,
        demand_distance: input.demand_distance as u32,
        short_path_saturation: input.short_path_saturation as u32,
        distribution: input.distribution,
        express: input.express,
        aborted: input.aborted,
        max_saturation: input.short_path_saturation as u32,
    };

    if job.is_aborted() {
        return false;
    }
    job.calc_demands();
    if job.is_aborted() {
        return false;
    }
    job.mcf_first_pass();
    if job.is_aborted() {
        return false;
    }
    job.map_flows(None);
    if job.is_aborted() {
        return false;
    }
    job.mcf_second_pass();
    if job.is_aborted() {
        return false;
    }
    job.map_flows(Some(input.scale_runtime));

    let mut keys = Vec::new();
    let mut vias = Vec::new();
    for (i, node) in job.nodes.iter().enumerate() {
        for (e, &flow) in node.edge_flow.iter().enumerate() {
            // SAFETY: the callback and its context are given by C++ for this call.
            unsafe { (output.edge_flow)(output.ctx, i as u16, e as u32, flow) };
        }
        for (&origin, fs) in &node.flows {
            keys.clear();
            vias.clear();
            keys.extend(fs.shares.keys().copied());
            vias.extend(fs.shares.values().copied());
            unsafe { (output.flow_stat)(output.ctx, i as u16, origin, fs.unrestricted, keys.as_ptr(), vias.as_ptr(), keys.len() as u32) };
        }
    }
    true
}

pub mod ffi {
    use super::*;

    /// Calculate a link graph job; false when it was aborted.
    ///
    /// # Safety
    /// `input` and `output` describe valid arrays and callbacks for the duration of the call.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_linkgraph_run_job(input: *const LgJobInput, output: *const LgJobOutput) -> bool {
        run_job(unsafe { &*input }, unsafe { &*output })
    }
}
