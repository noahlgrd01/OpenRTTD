/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! The core of YAPF (`src/pathfinder/yapf/yapf_base.hpp`, `nodelist.hpp`, `src/misc/binaryheap.hpp`): an A*
//! search over nodes with a cost and an estimate. The order in which nodes of equal estimate are expanded depends
//! on the binary heap, which is reproduced exactly; the hash tables of open and closed nodes are only looked up,
//! so any map gives the same results.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// A node of the search. Nodes are referred to by their index in [`NodeList::items`].
#[derive(Debug, Clone, Copy)]
pub struct Node<D> {
    /// The identity of the node: nodes with the same key are the same node (`Key::operator==`).
    pub key: u64,
    pub parent: Option<u32>,
    pub cost: i32,
    pub estimate: i32,
    pub is_choice: bool,
    /// The data of the specific pathfinder (tile, trackdir, ...).
    pub data: D,
}

impl<D> Node<D> {
    pub fn new(key: u64, parent: Option<u32>, is_choice: bool, data: D) -> Self {
        Node { key, parent, cost: 0, estimate: 0, is_choice, data }
    }
}

/// A fast hasher for the node keys. The keys vary mostly in their high bits (tiles) while the hash tables index
/// with the low bits, so the key is mixed with a folded multiplication.
#[derive(Default)]
pub struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ *b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }

    fn write_u64(&mut self, v: u64) {
        let m = (v as u128).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = (m as u64) ^ ((m >> 64) as u64);
    }
}

type KeyMap = HashMap<u64, u32, BuildHasherDefault<KeyHasher>>;

/// `CBinaryHeapT` over node indices, ordered by estimate. Slot 0 is unused like in C++.
#[derive(Debug)]
pub struct BinaryHeap {
    data: Vec<u32>,
}

impl BinaryHeap {
    fn new() -> Self {
        let mut data = Vec::with_capacity(2048);
        data.push(u32::MAX);
        BinaryHeap { data }
    }

    fn len(&self) -> usize {
        self.data.len() - 1
    }

    fn heapify_up<D>(&mut self, items: &[Node<D>], mut gap: usize, item: u32) -> usize {
        debug_assert!(gap != 0);
        let est = |i: u32| items[i as usize].estimate;
        while gap > 1 {
            let parent = gap / 2;
            if est(item) >= est(self.data[parent]) {
                break;
            }
            self.data[gap] = self.data[parent];
            gap = parent;
        }
        gap
    }

    fn begin(&self) -> Option<u32> {
        self.data.get(1).copied()
    }

    /// `Include`.
    fn include<D>(&mut self, items: &[Node<D>], item: u32) {
        self.data.push(u32::MAX);
        let gap = self.heapify_up(items, self.len(), item);
        self.data[gap] = item;
    }

    /// `FindIndex`: 0 when not found.
    fn find_index(&self, item: u32) -> usize {
        self.data.iter().position(|&i| i == item).unwrap_or(0)
    }

    /// `Remove`.
    fn remove<D>(&mut self, items: &[Node<D>], index: usize) {
        let n = self.len();
        if index < n {
            assert!(index != 0);
            /* At position index we have a gap now. */
            let last = self.data[n];
            let remaining = n - 1;
            /* Fix the tree up and downwards, with the last item out of the heap. */
            self.data.truncate(n);
            let gap = self.heapify_up(items, index, last);
            let gap = self.heapify_down(items, gap, last, remaining);
            if remaining != 0 {
                self.data[gap] = last;
            }
        } else {
            assert_eq!(index, n);
            self.data.pop();
        }
    }

    /// `HeapifyDown` over the first `n` items.
    fn heapify_down<D>(&mut self, items: &[Node<D>], mut gap: usize, item: u32, n: usize) -> usize {
        debug_assert!(gap != 0);
        let est = |i: u32| items[i as usize].estimate;
        let mut child = gap * 2;
        while child <= n {
            if child < n && est(self.data[child + 1]) < est(self.data[child]) {
                child += 1;
            }
            if est(self.data[child]) >= est(item) {
                break;
            }
            self.data[gap] = self.data[child];
            gap = child;
            child = gap * 2;
        }
        gap
    }
}

/// `NodeList`: storage of the nodes with the open and closed sets.
#[derive(Debug)]
pub struct NodeList<D> {
    pub items: Vec<Node<D>>,
    open: KeyMap,
    closed: KeyMap,
    queue: BinaryHeap,
}

impl<D: Copy> NodeList<D> {
    fn new() -> Self {
        NodeList { items: Vec::new(), open: KeyMap::default(), closed: KeyMap::default(), queue: BinaryHeap::new() }
    }

    pub fn open_count(&self) -> usize {
        self.open.len()
    }

    pub fn closed_count(&self) -> usize {
        self.closed.len()
    }

    /// Store a new node and make it open.
    fn insert_new_open(&mut self, n: Node<D>) -> u32 {
        let idx = self.items.len() as u32;
        self.items.push(n);
        self.insert_open(idx);
        idx
    }

    /// `InsertOpenNode`.
    fn insert_open(&mut self, idx: u32) {
        let key = self.items[idx as usize].key;
        debug_assert!(!self.closed.contains_key(&key));
        self.open.insert(key, idx);
        self.queue.include(&self.items, idx);
    }

    fn find_open(&self, key: u64) -> Option<u32> {
        self.open.get(&key).copied()
    }

    fn find_closed(&self, key: u64) -> Option<u32> {
        self.closed.get(&key).copied()
    }

    /// `PopOpenNode`.
    fn pop_open(&mut self, key: u64) -> u32 {
        let idx = self.open.remove(&key).expect("open node");
        let index = self.queue.find_index(idx);
        self.queue.remove(&self.items, index);
        idx
    }

    /// `InsertClosedNode`.
    fn insert_closed(&mut self, idx: u32) {
        let key = self.items[idx as usize].key;
        debug_assert!(!self.open.contains_key(&key));
        self.closed.insert(key, idx);
    }
}

/// The pathfinder specific parts of a search.
pub trait Search<D: Copy> {
    /// `PfDetectDestination`.
    fn detect_destination(&mut self, y: &Yapf<D>, n: u32) -> bool;
    /// `PfFollowNode`: add the successors of node `n` with [`Yapf::add_new_node`].
    fn follow_node(&mut self, y: &mut Yapf<D>, n: u32);
}

/// `CYapfBaseT`.
#[derive(Debug)]
pub struct Yapf<D> {
    pub nodes: NodeList<D>,
    best_dest_node: Option<u32>,
    best_intermediate_node: Option<u32>,
    max_search_nodes: i32,
    pub num_steps: i32,
}

impl<D: Copy> Yapf<D> {
    pub fn new(max_search_nodes: i32) -> Self {
        Yapf { nodes: NodeList::new(), best_dest_node: None, best_intermediate_node: None, max_search_nodes, num_steps: 0 }
    }

    pub fn node(&self, idx: u32) -> &Node<D> {
        &self.nodes.items[idx as usize]
    }

    /// `FindPath`: true when a destination was found.
    pub fn find_path(&mut self, s: &mut impl Search<D>) -> bool {
        loop {
            self.num_steps += 1;
            let Some(best) = self.nodes.queue.begin() else { break };
            if s.detect_destination(self, best) {
                self.best_dest_node = Some(best);
                break;
            }
            s.follow_node(self, best);
            if self.max_search_nodes != 0 && self.nodes.closed_count() >= self.max_search_nodes as usize {
                break;
            }
            let key = self.nodes.items[best as usize].key;
            self.nodes.pop_open(key);
            self.nodes.insert_closed(best);
        }
        self.best_dest_node.is_some()
    }

    /// The node closest to the destination when none was reached.
    pub fn best_intermediate_node(&self) -> Option<u32> {
        self.best_intermediate_node
    }

    pub fn set_best_intermediate_node(&mut self, n: Option<u32>) {
        self.best_intermediate_node = n;
    }

    /// `GetBestNode`.
    pub fn best_node(&self) -> Option<u32> {
        self.best_dest_node.or(self.best_intermediate_node)
    }

    /// `AddStartupNode`: an origin, unless one with the same key exists.
    pub fn add_startup_node(&mut self, n: Node<D>) {
        debug_assert!(n.parent.is_none());
        if self.nodes.find_open(n.key).is_none() {
            self.nodes.insert_new_open(n);
        }
    }

    /// `AddNewNode`, for a node whose cost and estimate were computed and found valid.
    pub fn add_new_node(&mut self, n: Node<D>) {
        debug_assert!(n.parent.is_some());
        let set_intermediate = self.max_search_nodes > 0
            && self.best_intermediate_node.is_none_or(|b| {
                let b = &self.nodes.items[b as usize];
                b.estimate - b.cost > n.estimate - n.cost
            });

        /* Check the new node against the open list. */
        if let Some(open) = self.nodes.find_open(n.key) {
            /* Another node with the same key is open: replace it when the new one is better. */
            if n.estimate < self.nodes.items[open as usize].estimate {
                self.nodes.pop_open(n.key);
                self.nodes.items[open as usize] = n;
                self.nodes.insert_open(open);
                if set_intermediate {
                    self.best_intermediate_node = Some(open);
                }
            }
            return;
        }

        /* Check the new node against the closed list. */
        if let Some(closed) = self.nodes.find_closed(n.key) {
            /* A closed node is never worse than a new one with the same key (the estimate is consistent). */
            assert!(n.estimate >= self.nodes.items[closed as usize].estimate, "YAPF found a better path to a closed node");
            return;
        }

        /* The new node is really new. */
        let idx = self.nodes.insert_new_open(n);
        if set_intermediate {
            self.best_intermediate_node = Some(idx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid with walls; nodes are cells, the destination is a cell.
    struct Grid {
        w: i32,
        h: i32,
        walls: Vec<bool>,
        dest: (i32, i32),
    }

    impl Search<(i32, i32)> for Grid {
        fn detect_destination(&mut self, y: &Yapf<(i32, i32)>, n: u32) -> bool {
            y.node(n).data == self.dest
        }

        fn follow_node(&mut self, y: &mut Yapf<(i32, i32)>, n: u32) {
            let (x, yy) = y.node(n).data;
            let cost = y.node(n).cost;
            for (dx, dy) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
                let (nx, ny) = (x + dx, yy + dy);
                if nx < 0 || ny < 0 || nx >= self.w || ny >= self.h || self.walls[(ny * self.w + nx) as usize] {
                    continue;
                }
                let mut node = Node::new((ny * self.w + nx) as u64, Some(n), false, (nx, ny));
                node.cost = cost + 10;
                node.estimate = node.cost + 10 * ((self.dest.0 - nx).abs() + (self.dest.1 - ny).abs());
                y.add_new_node(node);
            }
        }
    }

    #[test]
    fn heap_orders_by_estimate() {
        let items: Vec<Node<()>> =
            [5, 3, 8, 3, 1, 9, 2].iter().enumerate().map(|(i, e)| Node { estimate: *e, ..Node::new(i as u64, None, false, ()) }).collect();
        let mut h = BinaryHeap::new();
        for i in 0..items.len() as u32 {
            h.include(&items, i);
        }
        let mut out = vec![];
        while let Some(b) = h.begin() {
            out.push(items[b as usize].estimate);
            let idx = h.find_index(b);
            h.remove(&items, idx);
        }
        assert_eq!(out, [1, 2, 3, 3, 5, 8, 9]);
    }

    #[test]
    fn finds_shortest_path_around_a_wall() {
        let (w, h) = (6, 5);
        let mut walls = vec![false; (w * h) as usize];
        for y in 0..4 {
            walls[(y * w + 3) as usize] = true;
        }
        let mut g = Grid { w, h, walls, dest: (5, 0) };
        let mut y = Yapf::new(10000);
        let mut start = Node::new(0, None, false, (0, 0));
        start.estimate = 50;
        y.add_startup_node(start);
        assert!(y.find_path(&mut g));
        let best = y.best_node().unwrap();
        assert_eq!(y.node(best).cost, 130);
        let mut len = 0;
        let mut n = Some(best);
        while let Some(i) = n {
            len += 1;
            n = y.node(i).parent;
        }
        assert_eq!(len, 14);
    }
}
