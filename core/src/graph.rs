//! A small force simulation: every node repels every other, links are springs,
//! and a weak pull keeps the whole thing in view. `heat` fades so that the graph
//! comes to rest, and rises again whenever something disturbs it.

use std::collections::{HashMap, HashSet, VecDeque};

const REPULSION: f64 = 500.0;
const LINK_LENGTH: f64 = 92.0;
const GRAVITY: f64 = 0.045;
const FRICTION: f64 = 0.62;
const COOLING: f64 = 0.011;
const AT_REST: f64 = 0.004;

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub radius: f64,
    pub degree: usize,
    pub held: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    /// Indexes into `nodes`, from parent to child or from source to target.
    pub links: Vec<(usize, usize)>,
    heat: f64,
}

impl Graph {
    /// Swaps in new pages and links. Nodes that stay keep their place, so going
    /// from one set of links to another plays out as movement.
    pub fn set(&mut self, ids: &[String], edges: &[(String, String)]) {
        let old: HashMap<String, Node> =
            std::mem::take(&mut self.nodes).into_iter().map(|n| (n.id.clone(), n)).collect();
        let index: HashMap<&str, usize> = ids.iter().enumerate().map(|(i, s)| (s.as_str(), i)).collect();
        let mut seen = HashSet::new();
        let links: Vec<(usize, usize)> = edges
            .iter()
            .filter_map(|(a, b)| Some((*index.get(a.as_str())?, *index.get(b.as_str())?)))
            .filter(|&(a, b)| a != b && seen.insert((a, b)))
            .collect();
        let mut degree = vec![0; ids.len()];
        for &(a, b) in &links {
            degree[a] += 1;
            degree[b] += 1;
        }
        let same_ids = old.len() == ids.len() && ids.iter().all(|i| old.contains_key(i));
        let changed = !same_ids || links != self.links;

        // New pages start next to one they are linked to, going outward from
        // pages that already have a place. That avoids most tangles.
        let mut around: Vec<Vec<usize>> = vec![vec![]; ids.len()];
        for &(a, b) in &links {
            around[a].push(b);
            around[b].push(a);
        }
        let mut placed: Vec<Option<(f64, f64)>> = ids.iter().map(|i| old.get(i).map(|n| (n.x, n.y))).collect();
        let mut queue: VecDeque<usize> = (0..ids.len()).filter(|&i| placed[i].is_some()).collect();
        let mut roots = 0;
        let mut next = 0;
        loop {
            while let Some(i) = queue.pop_front() {
                let (x, y) = placed[i].expect("queued once placed");
                let out = if x == 0.0 && y == 0.0 { 0.0 } else { y.atan2(x) };
                let new: Vec<usize> = around[i].iter().copied().filter(|&j| placed[j].is_none()).collect();
                for (k, &j) in new.iter().enumerate() {
                    let angle = out + (k as f64 - (new.len() - 1) as f64 / 2.0) * 0.7;
                    placed[j].get_or_insert((x + 45.0 * angle.cos(), y + 45.0 * angle.sin()));
                    queue.push_back(j);
                }
            }
            while next < ids.len() && placed[next].is_some() {
                next += 1;
            }
            if next == ids.len() {
                break;
            }
            // A sunflower spiral: even spacing without random numbers.
            let (angle, r) = (roots as f64 * 2.399963, 70.0 * (roots as f64 + 0.3).sqrt());
            placed[next] = Some((r * angle.cos(), r * angle.sin()));
            roots += 1;
            queue.push_back(next);
        }
        self.nodes = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let mut n = old.get(id).cloned().unwrap_or_else(|| {
                    let (x, y) = placed[i].expect("every node was placed");
                    Node {
                        id: id.clone(),
                        x,
                        y,
                        vx: 0.0,
                        vy: 0.0,
                        radius: 0.0,
                        degree: 0,
                        held: false,
                    }
                });
                n.degree = degree[i];
                n.radius = 6.0 + 2.2 * (degree[i] as f64).sqrt();
                n
            })
            .collect();
        self.links = links;
        if changed {
            self.warm(1.0);
        }
    }

    pub fn warm(&mut self, heat: f64) {
        self.heat = self.heat.max(heat);
    }

    pub fn is_moving(&self) -> bool {
        self.heat > AT_REST || self.nodes.iter().any(|n| n.held)
    }

    pub fn hold(&mut self, i: usize, x: f64, y: f64) {
        if let Some(n) = self.nodes.get_mut(i) {
            (n.x, n.y, n.vx, n.vy, n.held) = (x, y, 0.0, 0.0, true);
            self.warm(0.35);
        }
    }

    /// Lets go of a node with the speed it was dragged at.
    pub fn release(&mut self, i: usize, vx: f64, vy: f64) {
        if let Some(n) = self.nodes.get_mut(i) {
            let cap = 40.0 / vx.hypot(vy).max(40.0);
            (n.vx, n.vy, n.held) = (vx * cap, vy * cap, false);
            self.warm(0.35);
        }
    }

    /// Runs until it has settled, for a first picture that is already in shape.
    pub fn settle(&mut self, max_steps: usize) {
        for _ in 0..max_steps {
            if !self.is_moving() {
                break;
            }
            self.step();
        }
    }

    /// One tick, meant for 60 a second.
    pub fn step(&mut self) {
        let heat = self.heat;
        let n = self.nodes.len();
        let mut force = vec![(0.0, 0.0); n];

        for i in 0..n {
            for j in i + 1..n {
                let (a, b) = (&self.nodes[i], &self.nodes[j]);
                let (mut dx, mut dy) = (b.x - a.x, b.y - a.y);
                if dx.abs() + dy.abs() < 1e-6 {
                    // Exactly on top of each other: pick a side.
                    let angle = (i * 31 + j) as f64;
                    (dx, dy) = (angle.cos() * 0.1, angle.sin() * 0.1);
                }
                let d2 = (dx * dx + dy * dy).max(1e-4);
                let d = d2.sqrt();
                let mut push = REPULSION / d.max(8.0);
                let room = a.radius + b.radius + 10.0;
                if d < room {
                    // Soft while hot, so that nodes can slip past each other
                    // and untangle, and firm by the time they come to rest.
                    push += (room - d) * 0.9 * (1.0 - 0.9 * heat);
                }
                let (fx, fy) = (dx / d * push, dy / d * push);
                force[i].0 -= fx;
                force[i].1 -= fy;
                force[j].0 += fx;
                force[j].1 += fy;
            }
        }
        for &(a, b) in &self.links {
            let (na, nb) = (&self.nodes[a], &self.nodes[b]);
            let (dx, dy) = (nb.x - na.x, nb.y - na.y);
            let d = dx.hypot(dy).max(1e-3);
            // The spring of a hub is softer, or its many links would shake it.
            let k = 0.9 / na.degree.min(nb.degree).max(1) as f64;
            let pull = (d - LINK_LENGTH) * k;
            let (fx, fy) = (dx / d * pull, dy / d * pull);
            let share = nb.degree as f64 / (na.degree + nb.degree).max(1) as f64;
            force[a].0 += fx * share;
            force[a].1 += fy * share;
            force[b].0 -= fx * (1.0 - share);
            force[b].1 -= fy * (1.0 - share);
        }
        for (node, f) in self.nodes.iter_mut().zip(force) {
            if node.held {
                continue;
            }
            node.vx = (node.vx + (f.0 - node.x * GRAVITY) * heat) * FRICTION;
            node.vy = (node.vy + (f.1 - node.y * GRAVITY) * heat) * FRICTION;
            let speed = node.vx.hypot(node.vy);
            let cap = if speed > 60.0 { 60.0 / speed } else { 1.0 };
            node.x += node.vx * cap;
            node.y += node.vy * cap;
        }
        self.heat -= self.heat * COOLING;
    }

    pub fn at(&self, x: f64, y: f64, slack: f64) -> Option<usize> {
        let dist = |n: &Node| (n.x - x).hypot(n.y - y) - n.radius;
        (0..self.nodes.len())
            .filter(|&i| dist(&self.nodes[i]) <= slack)
            .min_by(|&a, &b| dist(&self.nodes[a]).total_cmp(&dist(&self.nodes[b])))
    }

    /// Left, top, right, bottom.
    pub fn bounds(&self) -> Option<(f64, f64, f64, f64)> {
        self.nodes.iter().fold(None, |b, n| {
            let (l, t, r, d) = b.unwrap_or((n.x, n.y, n.x, n.y));
            Some((l.min(n.x), t.min(n.y), r.max(n.x), d.max(n.y)))
        })
    }

    pub fn neighbours(&self, i: usize) -> HashSet<usize> {
        self.links
            .iter()
            .filter_map(|&(a, b)| if a == i { Some(b) } else if b == i { Some(a) } else { None })
            .collect()
    }
}
