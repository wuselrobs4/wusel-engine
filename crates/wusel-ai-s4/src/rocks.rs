// SPDX-License-Identifier: GPL-3.0-or-later

//! How stonecutters take a field of rocks, reckoned without a match.
//!
//! One stonecutter: every heap costs him so many ticks a stone, more the farther it is ([`Cutter::cost`], his heat
//! map), and he takes them in the order in which the game searches: the nearest to the middle of his working area first.
//! Several: all heat maps lie over the same field. Whoever is free first takes the next heap of his own order; its
//! stone is gone for all the others, and nobody goes to a heap where somebody is at work. Nothing else joins them.
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

pub type P = (i32, i32);
/// Steps between two fields.
pub fn dist(a: P, b: P) -> i32 { let (x, y) = (b.0 - a.0, b.1 - a.1); if (x >= 0) == (y >= 0) || x == 0 || y == 0 { x.abs().max(y.abs()) } else { x.abs() + y.abs() } }
fn add(a: P, b: P) -> P { (a.0 + b.0, a.1 + b.1) }

/// The Romans' hut, from its place: door, pile. The place of work, from the heap.
pub const DOOR: P = (0, 2);
pub const PILE: P = (4, 3);
pub const WORK: P = (2, 2);
/// Radius of the working area.
pub const REACH: i32 = 20;
pub const MINUTE: f64 = 840.;

/// Ticks: what a round takes besides the ways, a field of way, a look around for nothing.
#[derive(Clone, Copy, Debug)]
pub struct Times { pub fixed: f64, pub step: f64, pub look: f64, /** from the house to its first round */ pub begin: f64 }
impl Default for Times { fn default() -> Self { Times { fixed: 114., step: 9., look: 31., begin: 64. } } }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cutter { pub at: P, /** middle of the working area, from the house */ pub area: P, /** tick in which his house stands */ pub from: u32, /** when nothing is left in his area, it moves to the heap with the shortest way */ pub follow: bool }
impl Cutter {
    /// Fields of way for a stone of this heap: from the door to it, to the pile, and home.
    pub fn way(&self, heap: P) -> i32 { WAYS.get((heap.0 - self.at.0, heap.1 - self.at.1)) }
    /// The heat map: ticks for a stone of this heap.
    pub fn cost(&self, heap: P, t: &Times) -> f64 { t.fixed + t.step * f64::from(self.way(heap)) }
}

/// Fields of way for a stone by where its heap lies from the hut, on free ground: from the door to the heap, to the
/// pile and home. Measured in matches with a single heap at every place, 30 fields around. It is no circle: ways
/// go along the three directions of the grid, round his own house, and past the pile at its right side.
pub struct Ways(Vec<i32>);
const HALF: i32 = 30;
impl Ways {
    pub fn get(&self, heap: P) -> i32 {
        let far = dist((0, 0), heap); let p = if far > HALF { (heap.0 * HALF / far, heap.1 * HALF / far) } else { heap };
        // (0: a heap has no room there)
        (match self.0[((p.1 + HALF) * (2 * HALF + 1) + p.0 + HALF) as usize] { 0 => 14, n => n }) + 2 * dist(p, heap)
    }
}
pub static WAYS: LazyLock<Ways> = LazyLock::new(|| Ways(include_str!("ways.txt").split_whitespace().map(|x| x.parse().unwrap()).collect()));

/// All cells of the working area in the order in which it is searched, from its middle.
pub static SPIRAL: LazyLock<Vec<P>> = LazyLock::new(|| {
    let s = wusel_game::grid::Spiral::get();
    s.entries[..s.last(REACH as usize)].iter().map(|e| (e.dx.into(), e.dy.into())).collect()
});

/// The number of a cell in it, counted from its middle; `None` outside.
pub fn place(d: P) -> Option<u32> {
    // (the rings are round on the screen, so some cells lie a few steps farther than their ring says)
    const R: i32 = 2 * REACH; const W: i32 = 2 * R + 1;
    static AT: LazyLock<Vec<u32>> = LazyLock::new(|| { let mut v = vec![u32::MAX; (W * W) as usize]; for (i, s) in SPIRAL.iter().enumerate() { v[((s.1 + R) * W + s.0 + R) as usize] = i as u32; } v });
    (d.0.abs() <= R && d.1.abs() <= R).then(|| AT[((d.1 + R) * W + d.0 + R) as usize]).filter(|i| *i != u32::MAX)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick { /** as the game searches, with its cursors that run ahead */ Game, /** always the nearest to the middle of the area */ Middle, /** always the shortest way */ Way }

#[derive(Clone, Copy, Debug)]
pub struct Stone { pub who: usize, pub heap: usize, /** he sets out */ pub from: f64, /** it lies on his pile, about */ pub done: f64 }

/// Every stone they take until `until`, in the order in which they set out.
pub fn replay(heaps: &[(P, u8)], cutters: &[Cutter], t: &Times, pick: Pick, until: f64) -> Vec<Stone> {
    let mut left: Vec<u8> = heaps.iter().map(|h| h.1).collect();
    // each one's heaps with their place in his order
    let order_of = |c: &Cutter| {
        let m = add(c.at, c.area);
        let mut v: Vec<(u32, usize)> = heaps.iter().enumerate().filter_map(|(k, h)| {
            let d = (h.0.0 - m.0, h.0.1 - m.1);
            let i = place(d)?;
            Some((if pick == Pick::Way { c.way(h.0) as u32 * 10_000 + i } else { i }, k))
        }).collect();
        v.sort_unstable(); v
    };
    let mut cutters = cutters.to_vec();
    let mut order: Vec<Vec<(u32, usize)>> = cutters.iter().map(&order_of).collect();
    let cells = SPIRAL.len() as u32;
    let mut seen = vec![(0u32, 0u32); cutters.len()];
    let mut free: Vec<f64> = cutters.iter().map(|c| f64::from(c.from) + t.begin).collect();
    let mut busy: Vec<Option<(usize, f64)>> = vec![None; cutters.len()];
    let mut out = Vec::new();
    while let Some(k) = (0..cutters.len()).filter(|&k| free[k] < until).min_by(|a, b| free[*a].total_cmp(&free[*b])) {
        let now = free[k];
        // a heap is taken until its man is back in his house; its stone is off when he leaves it (nearly the same here)
        let open = |h: usize| left[h] > 0 && !busy.iter().enumerate().any(|(o, b)| o != k && b.is_some_and(|b| b.0 == h && b.1 > now))
            && !heaps.iter().enumerate().any(|(o, x)| left[o] > 0 && o != h && dist(x.0, add(heaps[h].0, WORK)) <= 1);
        let find = |a: u32, n: u32| { let s = order[k].partition_point(|x| x.0 < a); order[k][s..].iter().take_while(|x| x.0 < a + n).find(|x| open(x.1)).copied() };
        let found = if pick == Pick::Game {
            let (mut c0, mut c1) = seen[k];
            c1 = c1.max(c0 + 75);
            let mut f = find(c0, 75);
            if f.is_some() { c0 = 0; } else {
                c0 += 75.min(cells.saturating_sub(c0));
                f = find(c1, 50);
                if let Some((i, _)) = f { if i <= 150 || c0 >= 150 { c0 = 0; } c1 = i; } else {
                    c1 += 50.min(cells.saturating_sub(c1));
                    if c0 >= cells { (c0, c1) = (0, 0); } else if c1 >= cells { c1 = 0; }
                }
            }
            seen[k] = (c0, c1);
            f
        } else { find(0, u32::MAX / 2) };
        let Some((_, h)) = found else {
            free[k] += t.look;
            if order[k].iter().all(|x| left[x.1] == 0) { match nearest(&cutters[k], heaps.iter().zip(&left).filter(|x| *x.1 > 0).map(|x| x.0.0)) {
                Some(h) if cutters[k].follow => { cutters[k].area = (h.0 - cutters[k].at.0, h.1 - cutters[k].at.1); order[k] = order_of(&cutters[k]); seen[k] = (0, 0); }
                _ => free[k] = f64::INFINITY,
            } }
            continue;
        };
        let cost = cutters[k].cost(heaps[h].0, t);
        left[h] -= 1;
        // (the rest at home comes last: 58 ticks)
        busy[k] = Some((h, now + cost - 58.));
        free[k] = now + cost;
        out.push(Stone { who: k, heap: h, from: now, done: now + cost - 58. });
    }
    out
}
/// The heap with the shortest way, not farther from his house than a working area may lie.
pub fn nearest(c: &Cutter, heaps: impl Iterator<Item = P>) -> Option<P> { heaps.filter(|h| dist(c.at, *h) < 60).min_by_key(|h| (c.way(*h), *h)) }
/// Stones until each of these minutes.
pub fn sums(s: &[Stone], who: Option<usize>, minutes: &[f64]) -> Vec<usize> { minutes.iter().map(|m| s.iter().filter(|x| x.done <= m * MINUTE && who.is_none_or(|w| w == x.who)).count()).collect() }
/// Stones a minute in each `step` minutes until `until` minutes.
pub fn rates(s: &[Stone], step: u32, until: u32) -> Vec<f64> {
    let marks: Vec<f64> = (0..=until / step).map(|m| f64::from(m * step)).collect();
    sums(s, None, &marks).windows(2).map(|w| (w[1] - w[0]) as f64 / f64::from(step)).collect()
}
/// What one more stonecutter is worth: stones all together bring until `minutes`, less what they bring without him.
pub fn gain(heaps: &[(P, u8)], there: &[Cutter], new: Cutter, minutes: f64) -> i32 {
    let all = |c: &[Cutter]| sums(&replay(heaps, c, &Times::default(), Pick::Game, minutes * MINUTE), None, &[minutes])[0] as i32;
    all(&[there, &[new]].concat()) - all(there)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn at(x: i32, from: u32) -> Cutter { Cutter { at: (x, 0), area: (0, 0), from, follow: true } }
    #[test]
    fn each_stone_once_and_sooner_with_two() {
        let heaps: Vec<(P, u8)> = (-3..=3).map(|k| ((k * 5, 10), 6)).collect();
        let run = |c: &[Cutter]| replay(&heaps, c, &Times::default(), Pick::Game, 400. * MINUTE);
        let (one, two) = (run(&[at(-15, 0)]), run(&[at(-15, 0), at(15, 0)]));
        assert_eq!((one.len(), two.len()), (42, 42));
        assert!(two.last().unwrap().done < one.last().unwrap().done * 0.6);
        // one who comes later brings less, but something
        let (now, later) = (gain(&heaps, &[at(-15, 0)], at(15, 0), 12.), gain(&heaps, &[at(-15, 0)], at(15, 5 * 840), 12.));
        assert!(now >= later && later > 0, "{now} {later}");
    }
}
