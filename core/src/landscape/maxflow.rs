//! Minimum cut on a pixel grid with 8 neighbours (Boykov and Kolmogorov 2004). Written new from
//! the paper. Two search trees grow from both terminals and are repaired after each path.

use std::collections::VecDeque;

/// Neighbour offsets. Direction `d ^ 1` is the opposite of `d`.
pub const STEPS: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)];

const TERMINAL: u8 = 8;
const ORPHAN: u8 = 9;
const NONE: u8 = 10;

pub struct Grid {
    cols: usize,
    rows: usize,
    /// Remaining capacity to each neighbour.
    link: Vec<[i32; 8]>,
    /// Remaining capacity from the source (positive) or to the sink (negative).
    pull: Vec<i32>,
    parent: Vec<u8>,
    sink: Vec<bool>,
    stamp: Vec<u32>,
    depth: Vec<u32>,
    active: VecDeque<u32>,
    queued: Vec<bool>,
    orphans: VecDeque<u32>,
    now: u32,
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Self {
        let n = cols * rows;
        Grid {
            cols,
            rows,
            link: vec![[0; 8]; n],
            pull: vec![0; n],
            parent: vec![NONE; n],
            sink: vec![false; n],
            stamp: vec![0; n],
            depth: vec![0; n],
            active: VecDeque::new(),
            queued: vec![false; n],
            orphans: VecDeque::new(),
            now: 0,
        }
    }

    /// Cost of the two labels of a cell. The cut picks the cheaper sum.
    pub fn set_cost(&mut self, i: usize, source_side: i32, sink_side: i32) {
        self.pull[i] = sink_side - source_side;
    }

    /// Cost when the cell and its neighbour in direction `d` get different labels.
    pub fn set_link(&mut self, i: usize, d: usize, cost: i32) {
        if let Some(j) = self.step(i, d) {
            self.link[i][d] = cost;
            self.link[j][d ^ 1] = cost;
        }
    }

    #[inline]
    pub fn step(&self, i: usize, d: usize) -> Option<usize> {
        let (x, y) = ((i % self.cols) as i32 + STEPS[d].0, (i / self.cols) as i32 + STEPS[d].1);
        (x >= 0 && y >= 0 && x < self.cols as i32 && y < self.rows as i32).then(|| y as usize * self.cols + x as usize)
    }

    /// True for cells on the side of the sink.
    pub fn solve(mut self) -> Vec<bool> {
        for i in 0..self.pull.len() {
            if self.pull[i] != 0 {
                self.sink[i] = self.pull[i] < 0;
                self.parent[i] = TERMINAL;
                self.depth[i] = 1;
                self.activate(i);
            }
        }
        while let Some(i) = self.active.front().map(|i| *i as usize) {
            let found = if self.parent[i] == NONE { None } else { self.grow(i) };
            self.now += 1;
            match found {
                Some((from, d)) => {
                    self.augment(from, d);
                    while let Some(o) = self.orphans.pop_front() {
                        self.adopt(o as usize);
                    }
                }
                None => {
                    self.active.pop_front();
                    self.queued[i] = false;
                }
            }
        }
        (0..self.pull.len()).map(|i| self.parent[i] != NONE && self.sink[i]).collect()
    }

    fn activate(&mut self, i: usize) {
        if !self.queued[i] {
            self.queued[i] = true;
            self.active.push_back(i as u32);
        }
    }

    /// Extends the tree of `i`. Returns the link that joins both trees, from the source side.
    fn grow(&mut self, i: usize) -> Option<(usize, usize)> {
        for d in 0..8 {
            let Some(j) = self.step(i, d) else { continue };
            let open = if self.sink[i] { self.link[j][d ^ 1] } else { self.link[i][d] };
            if open <= 0 {
                continue;
            }
            if self.parent[j] == NONE {
                self.sink[j] = self.sink[i];
                self.parent[j] = (d ^ 1) as u8;
                self.stamp[j] = self.stamp[i];
                self.depth[j] = self.depth[i] + 1;
                self.activate(j);
            } else if self.sink[j] != self.sink[i] {
                return Some(if self.sink[i] { (j, d ^ 1) } else { (i, d) });
            } else if self.stamp[j] <= self.stamp[i] && self.depth[j] > self.depth[i] {
                // A shorter way to the terminal.
                self.parent[j] = (d ^ 1) as u8;
                self.stamp[j] = self.stamp[i];
                self.depth[j] = self.depth[i] + 1;
            }
        }
        None
    }

    /// Pushes as much as possible through one path.
    fn augment(&mut self, from: usize, d: usize) {
        let Some(to) = self.step(from, d) else { return };
        let mut most = self.link[from][d];
        for (start, sink) in [(from, false), (to, true)] {
            let mut i = start;
            while self.parent[i] != TERMINAL {
                let p = self.parent[i] as usize;
                let Some(up) = self.step(i, p) else { return };
                most = most.min(if sink { self.link[i][p] } else { self.link[up][p ^ 1] });
                i = up;
            }
            most = most.min(self.pull[i].abs());
        }
        self.link[from][d] -= most;
        self.link[to][d ^ 1] += most;
        for (start, sink) in [(from, false), (to, true)] {
            let mut i = start;
            while self.parent[i] != TERMINAL {
                let p = self.parent[i] as usize;
                let Some(up) = self.step(i, p) else { return };
                let (a, b, k) = if sink { (i, up, p) } else { (up, i, p ^ 1) };
                self.link[a][k] -= most;
                self.link[b][k ^ 1] += most;
                if self.link[a][k] == 0 {
                    self.parent[i] = ORPHAN;
                    self.orphans.push_front(i as u32);
                }
                i = up;
            }
            self.pull[i] += if sink { most } else { -most };
            if self.pull[i] == 0 {
                self.parent[i] = ORPHAN;
                self.orphans.push_front(i as u32);
            }
        }
    }

    /// Finds a new parent for a cell that lost its way to the terminal.
    fn adopt(&mut self, i: usize) {
        let mut best = (u32::MAX, NONE);
        for d in 0..8 {
            let Some(j) = self.step(i, d) else { continue };
            let open = if self.sink[i] { self.link[i][d] } else { self.link[j][d ^ 1] };
            if open <= 0 || self.sink[j] != self.sink[i] || self.parent[j] == NONE {
                continue;
            }
            // Follow the tree to its root.
            let (mut k, mut length) = (j, 0u32);
            let rooted = loop {
                if self.stamp[k] == self.now {
                    length += self.depth[k];
                    break true;
                }
                length += 1;
                match self.parent[k] {
                    TERMINAL => {
                        self.stamp[k] = self.now;
                        self.depth[k] = 1;
                        break true;
                    }
                    ORPHAN | NONE => break false,
                    p => match self.step(k, p as usize) {
                        Some(up) => k = up,
                        None => break false,
                    },
                }
            };
            if !rooted {
                continue;
            }
            if length < best.0 {
                best = (length, d as u8);
            }
            let mut k = j;
            while self.stamp[k] != self.now {
                self.stamp[k] = self.now;
                self.depth[k] = length;
                length -= 1;
                match self.step(k, self.parent[k] as usize) {
                    Some(up) => k = up,
                    None => break,
                }
            }
        }
        if best.1 != NONE {
            self.parent[i] = best.1;
            self.stamp[i] = self.now;
            self.depth[i] = best.0 + 1;
            return;
        }
        for d in 0..8 {
            let Some(j) = self.step(i, d) else { continue };
            if self.sink[j] != self.sink[i] || self.parent[j] == NONE {
                continue;
            }
            let open = if self.sink[i] { self.link[i][d] } else { self.link[j][d ^ 1] };
            if open > 0 {
                self.activate(j);
            }
            if self.parent[j] == (d ^ 1) as u8 {
                self.parent[j] = ORPHAN;
                self.orphans.push_back(j as u32);
            }
        }
        self.parent[i] = NONE;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All labellings of a small grid against the cut.
    #[test]
    fn finds_the_cheapest_labelling() {
        let mut rng = astro_synth::rng::Rng::new(5);
        for _ in 0..200 {
            let (w, h) = (4usize, 3usize);
            let mut g = Grid::new(w, h);
            let cost: Vec<(i32, i32)> = (0..12).map(|_| (rng.below(40) as i32, rng.below(40) as i32)).collect();
            (0..12).for_each(|i| g.set_cost(i, cost[i].0, cost[i].1));
            let mut links = Vec::new();
            for i in 0..12 {
                for d in [0, 2, 4, 6] {
                    if let Some(j) = g.step(i, d) {
                        let c = rng.below(25) as i32;
                        g.set_link(i, d, c);
                        links.push((i, j, c));
                    }
                }
            }
            let energy = |sink: &dyn Fn(usize) -> bool| {
                (0..12).map(|i| if sink(i) { cost[i].1 } else { cost[i].0 }).sum::<i32>()
                    + links.iter().filter(|l| sink(l.0) != sink(l.1)).map(|l| l.2).sum::<i32>()
            };
            let best = (0..4096usize).map(|m| energy(&|i| m >> i & 1 == 1)).min().unwrap();
            let cut = g.solve();
            assert_eq!(energy(&|i| cut[i]), best);
        }
    }
}
