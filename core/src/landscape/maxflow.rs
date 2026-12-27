//! Minimum cut on a pixel grid with 8 neighbours: a push-relabel method (Goldberg and Tarjan 1988)
//! with exact distances in every round.
//!
//! An open sky has many cells with a tiny cost and few stars that can pay for them. Methods that
//! search one path after another are slow there. Here, the flow of all cells moves in each round.

/// Neighbour offsets. Direction `d ^ 1` is the opposite of `d`.
pub const STEPS: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)];

const FAR: u32 = u32::MAX;

#[derive(Clone, Default)]
struct Node {
    /// Remaining capacity to each neighbour.
    link: [i32; 8],
    /// Flow that waits here (positive), or remaining capacity to the sink (negative).
    pull: i32,
}

/// The cells have a frame of empty cells around them, so that every cell has 8 neighbours and no
/// step needs a test.
pub struct Grid {
    cols: usize,
    rows: usize,
    node: Vec<Node>,
    /// Distance to each neighbour in `node`.
    offset: [isize; 8],
    /// Steps to the closest cell that can still pay, or [`FAR`].
    away: Vec<u32>,
    /// All cells with a way to the sink, the closest first.
    order: Vec<u32>,
}

impl Grid {
    pub fn new(cols: usize, rows: usize) -> Self {
        let n = (cols + 2) * (rows + 2);
        Grid {
            cols,
            rows,
            node: vec![Node::default(); n],
            offset: STEPS.map(|(x, y)| (y as isize) * (cols as isize + 2) + x as isize),
            away: vec![FAR; n],
            order: Vec::with_capacity(n),
        }
    }

    /// Place of a cell in `node`.
    fn place(&self, i: usize) -> usize {
        (i / self.cols + 1) * (self.cols + 2) + i % self.cols + 1
    }

    #[inline(always)]
    fn beside(&self, i: usize, d: usize) -> usize {
        i.wrapping_add_signed(self.offset[d])
    }

    /// Cost of the two labels of a cell. The cut picks the cheaper sum.
    pub fn set_cost(&mut self, i: usize, source_side: i32, sink_side: i32) {
        let i = self.place(i);
        self.node[i].pull = sink_side - source_side;
    }

    /// Cost when the cell and its neighbour in direction `d` get different labels.
    pub fn set_link(&mut self, i: usize, d: usize, cost: i32) {
        if let Some(j) = self.step(i, d) {
            let (i, j) = (self.place(i), self.place(j));
            self.node[i].link[d] = cost;
            self.node[j].link[d ^ 1] = cost;
        }
    }

    pub fn step(&self, i: usize, d: usize) -> Option<usize> {
        let (x, y) = ((i % self.cols) as i32 + STEPS[d].0, (i / self.cols) as i32 + STEPS[d].1);
        (x >= 0 && y >= 0 && x < self.cols as i32 && y < self.rows as i32).then(|| y as usize * self.cols + x as usize)
    }

    /// True for cells on the side of the sink.
    pub fn solve(mut self) -> Vec<bool> {
        while self.measure() {
            self.push();
        }
        (0..self.cols * self.rows).map(|i| self.away[self.place(i)] != FAR).collect()
    }

    /// Finds the distances. False when no waiting flow can reach the sink any more.
    fn measure(&mut self) -> bool {
        self.away.fill(FAR);
        self.order.clear();
        for (i, n) in self.node.iter().enumerate() {
            if n.pull < 0 {
                self.away[i] = 0;
                self.order.push(i as u32);
            }
        }
        let (mut at, mut waiting) = (0, false);
        while let Some(&i) = self.order.get(at) {
            at += 1;
            for d in 0..8 {
                // The frame has no links, so its cells never enter the list.
                let j = self.beside(i as usize, d);
                if self.away[j] == FAR && self.node[j].link[d ^ 1] > 0 {
                    self.away[j] = self.away[i as usize] + 1;
                    waiting |= self.node[j].pull > 0;
                    self.order.push(j as u32);
                }
            }
        }
        waiting
    }

    /// Moves all waiting flow towards the sink, from far to near. Flow that cannot go on waits where
    /// it is. This does not change the cheapest cut.
    fn push(&mut self) {
        for &i in self.order.iter().rev() {
            let i = i as usize;
            for d in 0..8 {
                if self.node[i].pull <= 0 {
                    break;
                }
                let j = self.beside(i, d);
                let flow = self.node[i].pull.min(self.node[i].link[d]);
                if flow > 0 && self.away[j] < self.away[i] {
                    self.node[i].pull -= flow;
                    self.node[i].link[d] -= flow;
                    self.node[j].pull += flow;
                    self.node[j].link[d ^ 1] += flow;
                }
            }
        }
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
