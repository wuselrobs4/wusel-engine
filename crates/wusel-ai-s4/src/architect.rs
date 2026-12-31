// SPDX-License-Identifier: GPL-3.0-or-later

//! Which building comes next, when and where. It begins only what there is material for, and
//! sees to land and beds in time.

use serde::{Deserialize, Serialize};
use crate::groups::Groups;
use crate::grove;
use crate::SECOND;
use crate::board::{Board, News};
use crate::order::{self, Aim, OPENING, b};
use crate::place::{Gather, self, Land, Shore, Wish, is_tower};
use crate::quarry::Quarry;
use crate::view::View;
use crate::watch::Plenty;
use std::collections::BTreeMap;
use wusel_game::entity::Id;
use wusel_game::game::{Command, Game};
use wusel_game::grid::{Pos, Spiral};
use wusel_game::ids::good;

/// Until it looks again for a place that there was none for.
const AGAIN: u32 = 60 * SECOND;

/// How long the opening insists on all houses that use up the tools of the start.
const PATIENCE: u32 = 10 * 60 * SECOND;
/// The squares of the land are counted again after this time.
const COUNTED: u32 = 20 * SECOND;

/// Why a woodcutter without a forester comes.
const CLEARING: &str = "clearing";

#[derive(Default, Serialize, Deserialize)]
pub struct Architect {
    land: Option<Land>,
    /// As it was at the start: the wood does not stay.
    shore: Option<Shore>,
    /// No place for these until this tick.
    no_place: BTreeMap<u16, u32>,
    stage: usize,
    #[serde(skip)]
    last: Option<(u16, &'static str)>,
    #[serde(skip)]
    waits: &'static str,
    /// The aim of the tower that comes next.
    aim: Option<Aim>,
    /// The opening is through.
    opened: bool,
    /// Homes that are gone again.
    torn: usize,
    /// Where they stood: the ground is level there already, just right for the next one (RobS4, 31 December).
    torn_at: Vec<Pos>,
    /// The towers of the start, which stay, and how many others have been torn down.
    kept: Option<Vec<u32>>,
    towers_torn: usize,
    /// Towers without a soldier: each has one of the free ones.
    empty: usize,
    /// Towers begun for the sake of wood, and the best wood in reach at the start.
    wood_towers: usize,
    best_wood: Option<i32>,
    /// What each field is kept for.
    pub plan: crate::plan::Plan,
    /// The tower that goes to the gold.
    gold_tower: Option<Pos>,
    /// The stonecutter who goes to better rocks, and when the last one went.
    goes: Option<Id>,
    moved: u32,
    /// Nothing is in the way of houses until then.
    cleared: u32,
    /// How many more woodcutters find a place, and when that was counted.
    room: (usize, u32),
    /// What the stonecutters are going to bring.
    quarry: Quarry,
    /// Who shares which piece of the wood.
    pub groups: Groups,
    /// Where pioneers are to take land, for no tower gets there.
    pub dig: Option<Pos>,
    /// Ore that no tower at the border gets nearer to, and until when that is believed.
    walled: BTreeMap<usize, u32>,
    /// When a place for the barracks was looked for last.
    yard_seen: u32,
    /// No stones at all, and nobody who brings them.
    dry: bool,
    now: u32,
    /// The ore the towers go for: how near its own land is, and since when.
    way: Option<(usize, i32, u32)>,
    /// The same for each kind of its own: how far away it was, and since when it has come no nearer.
    ways: std::collections::BTreeMap<usize, (i32, u32)>,
}

impl Architect {
    pub fn says(&self) -> String {
        let name = order::ROMANS.get(self.stage).map_or("done", |s| s.name);
        format!("stage {} ({name}), last {:?}, waits for {}", self.stage + 1, self.last, if self.waits.is_empty() { "nothing" } else { self.waits })
    }

    pub fn waiting_for(&self) -> &'static str {
        self.waits
    }

    pub fn next(&mut self, g: &Game, v: &View, board: &mut Board, orders: &mut Vec<Command>) {
        self.waits = "";
        self.now = g.tick;
        self.no_place.retain(|_, until| *until > g.tick);
        self.walled.retain(|_, until| *until > g.tick);
        // (what is ordered now is not to be seen before the next look, and may be in the way)
        if v.houses.is_empty() {
            return;
        }
        self.empty = v.houses.iter().filter(|h| is_tower(h.btype) && !g.mil.towers.get(&h.id).is_some_and(|t| t.occupied)).count();
        self.leave_towers(g, v, orders);
        if self.land.as_ref().is_none_or(|l| l.made + COUNTED < g.tick) {
            let mut land = Land::of(g, v.player);
            land.claim(g, v);
            self.land = Some(land);
        }
        if self.quarry.made + 5 * SECOND < g.tick || g.tick < 5 * SECOND {
            self.quarry = Quarry::of(g, v);
        }
        // (RobS4 plays for gold: without any of it the whole town is worth nothing)
        let poor = self.land.as_ref().is_some_and(|l| l.own_ore[2] < 600);
        if poor && let Some(p) = self.gold_tower && v.sites().any(|h| h.pos == p) {
            board.say(News::Hurry(p), g.tick + 5 * SECOND);
        }
        self.tear_down(g, v, orders);
        self.groups.fields = crate::ground::fields(g, v);
        self.groups.look(v);
        self.keep_yard(g, v);
        if let Some(land) = &self.land {
            self.groups.felled(g, land);
        }
        if let Some(shore) = &self.shore {
            self.groups.settle(g, v, self.land.as_ref().expect("counted above"), shore);
        }
        if self.rescue(v, orders) {
            return;
        }
        // One that finds no place says so, and the next one has its turn.
        for _ in 0..4 {
            let next = self.choose(g, v, board);
            if let Some(id) = self.goes.take() {
                orders.push(Command::Demolish { id });
                return;
            }
            let Some((mut btype, mut why)) = next else { return };
            if !self.affordable(g, v, btype) {
                // (nobody is left to carry or to work there: more beds, or it would wait for ever)
                if self.waits != "carriers" || v.sites().count() > 1 || self.no_place.contains_key(&b::HOME) || !self.affordable(g, v, b::HOME) {
                    return;
                }
                (btype, why) = (b::HOME, "carriers");
            }
            let mut wish = self.wish(v);
            wish.good_wood = self.good_wood(v);
            let land = self.land.as_ref().expect("counted above");
            let again = self.level_again(g, v, btype);
            let shore = self.shore.get_or_insert_with(|| Shore::of(g, v.base));
            self.groups.main = shore.main;
            // (the wood is divided among groups, unless there is none anywhere)
            let grouped = matches!(btype, b::WOODCUTTER | b::FORESTER) && !grove::bare(g, v);
            let below = if btype == b::STORE { crate::ground::without_store(v) } else { None };
            let found = if why == CLEARING {
                self.groups.to_clear(g, v, land, shore, None).and_then(|p| self.groups.wander(g, v, p))
            } else if let Some(p) = below {
                crate::ground::below(g, v, &self.groups, p)
            } else if again.is_some() {
                again
            } else if let Some(p) = self.groups.yard_spots.iter().copied().find(|p| btype == b::BARRACKS && g.check_build(v.player, btype, *p).is_some()) {
                Some(p)
            } else if grouped { self.groups.place(g, v, land, shore, btype) } else {
                self.plan.draw(g, shore, &self.groups);
                place::find(g, v, land, shore, &self.groups, &self.plan, btype, &wish, &self.quarry)
            };
            if let Some(at) = found {
                if is_tower(btype) && self.aim == Some(Aim::Ore(2)) {
                    self.gold_tower = Some(at);
                }
                if is_tower(btype) {
                    self.land = None;
                }

                self.last = Some((btype, why));
                self.wood_towers += usize::from(is_tower(btype) && wish.gather == Some(Gather::Trees));
                orders.push(Command::Build { player: v.player, btype, at });
                return;
            }
            if why == CLEARING {
                self.cleared = g.tick + 2 * AGAIN;
                continue;
            }
            // (no tower there wins anything: that is for the pioneers, and the other towers go on)
            if let (true, Some(Aim::Ore(kind))) = (why == "ore", self.aim) {
                self.walled.insert(kind, g.tick + 60 * SECOND);
                continue;
            }
            let again = g.tick + if self.opened { AGAIN } else { AGAIN / 4 };
            self.no_place.insert(btype, again);
            board.say(News::NoPlace(btype), again);
        }
    }

    /// When the barracks are due, houses stand all over the ground at the smelters (and they need a lot of it, with
    /// their store). So the best place for both is kept free as soon as the mines show where the industry will be.
    fn keep_yard(&mut self, g: &Game, v: &View) {
        if v.count(b::BARRACKS) >= self.groups.yard_spots.len().max(1) && without_yard(v) {
            (self.groups.yard, self.groups.yard_at, self.groups.yard_spots) = (Vec::new(), None, Vec::new());
            return;
        }
        if self.groups.yard_at.is_some() || v.count(b::BARRACKS) > 0 || self.yard_seen + 20 * SECOND > g.tick || v.built(b::TOOLSMITH) == 0 || v.count(b::COALMINE) < 2 {
            return;
        }
        self.yard_seen = g.tick;
        let (Some(land), Some(shore)) = (&self.land, &self.shore) else { return };
        self.plan.draw(g, shore, &self.groups);
        let Some(at) = place::find(g, v, land, shore, &self.groups, &self.plan, b::BARRACKS, &Wish::default(), &self.quarry) else { return };
        let Some(store) = crate::ground::below(g, v, &self.groups, at) else { return };
        let cells = |t: u16, p: Pos| g.building_info(v.tribe, t).map(|i| i.footprint.cells(i.hotspot).map(|c| p.offset(c.0, c.1)).collect::<Vec<_>>()).unwrap_or_default();
        self.groups.yard = [cells(b::BARRACKS, at), cells(b::STORE, store)].concat();
        self.groups.yard_at = Some(at);
        self.groups.yard_spots = vec![at];
        // (RobS4, 31 December: the barracks stand together, each with its store below it, for the ways between them)
        for _ in 1..3 {
            let taken = self.groups.yard.clone();
            let clear = |of: &[Pos]| of.iter().all(|c| !taken.contains(c));
            let second = Spiral::get().up_to(34).iter().map(|e| at.offset(e.dx.into(), e.dy.into())).filter(|p| g.world.inside(*p) && g.world.owner_at(*p) == v.player).find_map(|p| {
                let house = cells(b::BARRACKS, p);
                if !clear(&house) || house.iter().any(|c| self.plan.is(*c, crate::plan::GRAIN | crate::plan::TREES)) || g.check_build(v.player, b::BARRACKS, p).is_none() {
                    return None;
                }
                let store = cells(b::STORE, crate::ground::below(g, v, &self.groups, p)?);
                clear(&store).then(|| (p, [house, store].concat()))
            });
            if let Some((p, more)) = second {
                self.groups.yard_spots.push(p);
                self.groups.yard.extend(more);
            }
        }
    }

    /// What new land should have.
    fn wish(&self, v: &View) -> Wish {
        let all = Wish { ore: [true, true, true, false, false], ..Wish::default() };
        match self.aim {
            Some(Aim::Wood) => return Wish { gather: Some(Gather::Trees), ..Wish::default() },
            Some(Aim::Rocks) if !self.opened => return Wish { gather: Some(Gather::Rocks), ..Wish::default() },
            // (stones are short and its own rocks have no good place left: straight to the next ones)
            Some(Aim::Rocks) => {
                let goal = self.land.as_ref().and_then(|l| l.goal(5, v.base).or_else(|| l.goal(4, v.base)));
                return if goal.is_some() { Wish { goal, ..Wish::default() } } else { all };
            }
            Some(Aim::Mountain) => return all,
            Some(Aim::Ore(kind)) => return Wish { goal: self.land.as_ref().and_then(|l| l.goal(kind, v.base)), ..Wish::default() },
            _ => {}
        }
        let none = |t: u16| self.no_place.contains_key(&t);
        // (the first mines need mountains before anybody asks for a place for them)
        let want = |t: u16| none(t) || v.count(t) == 0;
        Wish {
            ore: [want(b::COALMINE), want(b::IRONMINE), want(b::GOLDMINE), false, want(b::STONEMINE)],
            rocks: none(b::STONECUTTER) || v.has(good::STONE) < 30,
            no_rocks: v.count(b::STONECUTTER) + v.count(b::STONEMINE) == 0,
            trees: none(b::WOODCUTTER),
            gather: None,
            good_wood: 0,
            in_wood: 40,
            river: none(b::WATERWORKS),
            goal: None,
        }
    }

    pub fn land(&self) -> Option<&Land> {
        self.land.as_ref()
    }

    pub fn shore(&self) -> Option<&Shore> {
        self.shore.as_ref()
    }

    /// Whether the opening is done.
    pub fn opened(&self) -> bool {
        self.opened
    }

    fn choose(&mut self, g: &Game, v: &View, board: &mut Board) -> Option<(u16, &'static str)> {
        self.aim = None;
        // (barracks are nothing without the gold and the weapons at their door)
        if crate::ground::without_store(v).is_some() && !self.no_place.contains_key(&b::STORE) {
            return Some((b::STORE, "below the barracks"));
        }
        if v.built(b::GOLDMINE) > 0 && crate::ground::gold_stores(v) == 0 && !self.no_place.contains_key(&b::STORE) {
            return Some((b::STORE, "gold ore"));
        }
        // (weapons and gold lie about together: only the barracks are too slow)
        let both = 4;
        let armed = v.has(good::BOW) + v.has(good::SWORD);
        if both > 0 && armed >= both && v.has(good::GOLDBAR) >= 2 * both && v.count(b::BARRACKS) < 4 && v.built(b::BARRACKS) == v.count(b::BARRACKS) && !self.no_place.contains_key(&b::BARRACKS) {
            return Some((b::BARRACKS, "weapons and gold"));
        }
        // (the next stonecutter before the stones run short: everything else hangs on them)
        let most = 14;
        let begun = v.sites().filter(|h| h.btype == b::STONECUTTER).count();
        let ready = v.count(b::WOODCUTTER) >= 11 && v.count(b::SAWMILL) >= 2;
        // (whoever has only long ways left does not count, and gives his pickaxe to a new hut at better rocks)
        let weak = |h: &&crate::view::House| {
            h.btype == b::STONECUTTER && h.built && h.manned && g.expected_of(h.id).is_some_and(|e| (e.percent() as i32) < 0)
        };
        let weak: Vec<Id> = v.houses.iter().filter(weak).map(|h| h.id).collect();
        let short = ready && begun < 2 && v.count(b::STONECUTTER) < most + weak.len() && self.quarry.short(v);
        if short && begun == 0 && !weak.is_empty() && !self.no_place.contains_key(&b::STONECUTTER) && lacking(g, v, b::STONECUTTER, 0).is_some() && self.moved + 30 * SECOND < g.tick {
            self.moved = g.tick;
            self.goes = weak.into_iter().min_by_key(|id| (g.expected_of(*id).map_or(0, |e| e.percent()), *id));
        }
        if short && lacking(g, v, b::STONECUTTER, 0).is_none() {
            if !self.no_place.contains_key(&b::STONECUTTER) {
                return Some((b::STONECUTTER, "stones"));
            }
            // (at the rocks of its own land there is no good place left: new ones)
            if let Some(tower) = self.more_land(v, 2) {
                self.aim = Some(Aim::Rocks);
                return Some(tower);
            }
        }
        // (the wood grows while the mines are built: land for the next woodcutters before their axes are ready)
        let cutters = v.count(b::WOODCUTTER) - self.groups.wanderers.len();
        if (8..16 as usize).contains(&cutters) && self.stands_first(v) {
            let ahead = 3.min(16 - cutters);
            if self.room.1 + 5 * SECOND < g.tick && let (Some(land), Some(shore)) = (&self.land, &self.shore) {
                self.room = (self.groups.room(g, v, land, shore, ahead), g.tick);
            }
            if self.room.0 < ahead && self.wood_towers < 12 && let Some(tower) = self.more_land(v, 2) {
                self.aim = Some(Aim::Wood);
                return Some(tower);
            }
        }
        if !self.opened {
            return self.open(g, v, board);
        }
        // (without any stones nothing else is begun)
        if self.dry {

            for btype in [b::STONECUTTER, b::STONEMINE] {
                let begun = v.sites().any(|h| h.btype == btype);
                if !begun && !self.no_place.contains_key(&btype) && lacking(g, v, btype, 0).is_none() && (btype == b::STONEMINE || self.quarry.rate(3, 7) < 4.) {
                    return Some((btype, "no stones"));
                }
            }
            if v.sites().any(|h| matches!(h.btype, b::STONECUTTER | b::STONEMINE)) {
                return None;
            }
            let goal = self.land.as_ref().and_then(|l| [5, 4].into_iter().filter_map(|k| l.goal(k, v.base).map(|p| (l.near_goal(p), k, p))).min_by_key(|x| (x.0, x.1)));
            self.aim = goal.map(|x| Aim::Ore(x.1));
            // (pioneers need no stones at all)
            self.dig = goal.map(|x| x.2);
            return self.more_land(v, 1).filter(|_| self.aim.is_some());
        }

        let open = |t: &dyn Fn(u16) -> bool| v.sites().filter(|h| t(h.btype)).count();
        let minute = g.tick / (60 * SECOND);
        let can = |t: u16| !self.no_place.contains_key(&t);

        // beds: carriers come out of a new home
        let homes = open(&|t| b::HOMES.contains(&t));
        let inside: u32 = v.homes().map(|h| h.inside).sum();
        if v.count(b::WOODCUTTER) > 1 && v.count(b::SAWMILL) > 0 && can(b::HOME) && self.more_people(v, homes, inside) {
            return Some((b::HOME, "carriers"));
        }

        // land: when something has no place, and else now and then
        let towers = self.towers(v);
        let begun = open(&is_tower);
        let cramped = self.no_place.keys().filter(|t| !is_tower(**t)).count();
        let usual = 4 + minute as usize / 2;
        let most = usual + 4;
        let at_once = if cramped > 0 { 2 } else { 1 };
        // (a tower takes the stones of two huts: with few of them only if it brings some)
        let digs = v.houses.iter().any(|h| h.built && h.manned && matches!(h.btype, b::STONECUTTER | b::STONEMINE));
        let cramped = if digs && v.has(good::STONE) < 20 && !self.far_from_ore() { 0 } else { cramped };
        // (no stones and nobody who brings any: the last ones are for a tower at some rocks)
        let dry = !digs && v.has(good::STONE) < 25 && can(b::SMALL_TOWER);
        if dry && begun == 0 && v.count(b::STONECUTTER) == 0 && v.free_soldiers > 0 && !can(b::STONECUTTER) {
            return Some((b::SMALL_TOWER, "rocks"));
        }
        // (RobS4, 31 December: towers come out of the plan. Soon there have to be mines, so they go straight to the ore.)

        // (the pioneers do not wait for the towers: gold eight fields behind the border lay there for twenty minutes)
        // (only where gold is what is missing: elsewhere they took people and boards from the weapons)
        let low = 800;
        let gold_short = Plenty::of(v) != Plenty::Gold && (!can(b::GOLDMINE) || self.land.as_ref().is_some_and(|l| l.own_ore[2] < low));
        if let Some(land) = &self.land {
            let least = [800, 400, 2000];
            let mines = [b::COALMINE, b::IRONMINE, b::GOLDMINE];
            for kind in 0..3 {
                let goal = land.goal(kind, v.base).filter(|_| if kind == 2 { gold_short } else { land.own_ore[kind] < least[kind] || !can(mines[kind]) });
                match (goal.map(|p| land.near_goal(p)), self.ways.get(&kind)) {
                    (Some(d), Some((had, _))) if d >= had - 2 && d <= had + 2 => {}
                    (Some(d), _) => _ = self.ways.insert(kind, (d, g.tick)),
                    (None, _) => _ = self.ways.remove(&kind),
                }
            }
            let stuck = |kind: usize| self.ways.get(&kind).is_some_and(|w| w.0 <= 24 && w.1 + 180 * SECOND < g.tick || w.0 <= 45 && self.walled.contains_key(&kind));
            let first = if v.count(b::IRONMINE) == 0 { [1, 0, 2] } else { [2, 1, 0] };
            self.dig = first.into_iter().find(|k| stuck(*k)).and_then(|k| land.goal(k, v.base));
        }
        let mut goes = false;
        // (gold has a place of its own, or two other towers are always under way)
        let slots = 2 + usize::from(gold_short && v.built(b::TOOLSMITH) > 0);
        if begun < slots && can(b::SMALL_TOWER) && v.free_soldiers as usize > self.empty && let Some(land) = &self.land {
            let wants = [(1, b::IRONMINE, 400), (0, b::COALMINE, 800), (2, b::GOLDMINE, 2000)];
            let few = 100 > land.own_rocks && v.built(b::STONEMINE) < 2;
            let rocks = [(5usize, b::STONECUTTER, 0), (4, b::STONEMINE, 0)].into_iter().filter(|x| few && (x.0 == 5 || !can(b::STONEMINE)));
            let wants = wants.into_iter().filter(|x| !self.walled.contains_key(&x.0));
            let wants = rocks.filter(|_| begun < 2).chain(wants.filter(|x| begun < 2 || x.0 == 2).filter(|(kind, mine, least)| land.own_ore[*kind] < *least || !can(*mine)));
            let goal = wants.filter_map(|(kind, ..)| land.goal(kind, v.base).map(|p| (kind, p))).next();
            // (one after the other: the next one stands on the land of the last)
            let near = goal.map(|(kind, p)| (kind, land.near_goal(p)));
            // (a tower that brings it no nearer is none; and for a few fields at the foot of the mountain it is not worth it)
            match (near, self.way) {
                (Some((kind, d)), Some((k, had, _))) if k == kind && d >= had - 2 => {}
                (Some((kind, d)), _) => self.way = Some((kind, d, g.tick)),
                (None, _) => self.way = None,
            }
            let goal = goal.filter(|_| self.dig.is_none());
            // (then the others wait: all of them together kept this one from ever being begun)
            goes = false;
            if let Some((kind, p)) = goal && !v.sites().any(|h| is_tower(h.btype) && h.pos.dist(p) < land.near_goal(p) + 24) {
                self.aim = Some(Aim::Ore(kind));
                return Some((b::SMALL_TOWER, "ore"));
            }
        }

        if v.free_soldiers as usize > self.empty && begun < at_once && (!goes || begun == 0) && (towers < usual || cramped > 0 && towers < most) && can(b::SMALL_TOWER) {
            return Some((b::SMALL_TOWER, "land"));
        }

        let smith = v.built(b::TOOLSMITH) > 0;
        // where few rocks lie about, stones come out of the mountain
        let rocks = self.land.as_ref().map_or(0, |l| l.own_rocks) as usize;
        let cutters = 1 + rocks / 35;
        let mines = if self.dry { 1 + v.built(b::STONEMINE) } else if cutters < 6 { 1 + usize::from(minute > 15 && v.has(good::STONE) < 15) + usize::from(minute > 35 && v.has(good::STONE) < 15) } else { 0 };
        // (a stone mine brings as much as two or three stonecutters, and its stones do not run out)
        let mines = if minute as i32 >= 22 { mines.max(0) } else { mines };
        if v.count(b::STONECUTTER) > 0 && v.count(b::WOODCUTTER) >= 4 && v.count(b::STONEMINE) < mines.min(9) && can(b::STONEMINE) {
            if lacking(g, v, b::STONEMINE, 0).is_none() {
                return Some((b::STONEMINE, "stones"));
            }
        }
        // (a planted tree takes four and a half minutes: the new wood has to be there when the old one is gone)
        let early = 8;
        if v.count(b::FORESTER) < early.min(self.foresters(v)) && !self.no_place.contains_key(&b::FORESTER) {
            return Some((b::FORESTER, "young wood"));
        }
        // (wood first: it carries all the rest)
        let least = 1;
        let mines = v.count(b::COALMINE) >= least.min(1) && v.count(b::IRONMINE) >= least.min(1);
        if mines && let Some(next) = self.only_wood(g, v, board) {
            return Some(next);
        }
        // (land for houses where a few trees stand)
        let wanderers = self.groups.wanderers.len() + usize::from(self.groups.wanderer_at.is_some());
        if v.count(b::WOODCUTTER) - self.groups.wanderers.len() >= 15 && wanderers < 2 && self.cleared <= g.tick && lacking(g, v, b::WOODCUTTER, 0).is_none() {
            return Some((b::WOODCUTTER, CLEARING));
        }
        let plenty = Plenty::of(v);
        // (RobS4, 31 December: whoever has two stone mines builds two farms, a mill and two bakeries for them)
        let fed = v.count(b::STONEMINE) >= 2 && v.count(b::BAKERY) >= 2;
        // (two iron smelters to three weaponsmiths, one more smelter for the tools)
        let smiths = (v.count(b::SMELTIRON).max(1) - 1) * 3 / 2 + 1;
        if let Some(btype) = self.food(v, fed) {
            match lacking(g, v, btype, if smith { 2 } else { 0 }) {
                None => return Some((btype, "food for the mines")),
                Some(tool) => board.say(News::NoTool(btype, tool), g.tick + 10 * SECOND),
            }
        }
        for (i, stage) in order::ROMANS.iter().enumerate() {
            for &(btype, n) in stage.wants {
                let n = match btype {
                    b::STONECUTTER => 1,
                    b::FORESTER => self.foresters(v),
                    // (a sawmill takes in three logs before it gives the first board: not before its woodcutters are there)
                    b::SAWMILL if v.count(b::WOODCUTTER) < 14 => n.min((v.count(b::WOODCUTTER) + 1) / 3),
                    _ => n,
                };
                let has = if b::HOMES.contains(&btype) { v.homes().count() } else if btype == b::WOODCUTTER { v.count(btype) - self.groups.wanderers.len() } else { v.count(btype) };
                // (nothing else before the first boards are sure to come)
                let first = [b::WOODCUTTER, b::STONECUTTER, b::FORESTER].contains(&btype) || btype == b::SAWMILL && v.count(b::SAWMILL) == 0 || btype == b::HOME;
                if v.count(b::WOODCUTTER) < 3 && !first {
                    continue;
                }
                // (nor more than the least as long as nobody brings stones)
                if v.count(b::STONECUTTER) + v.count(b::STONEMINE) == 0 {
                    continue;
                }
                // (who works up what a mine brings waits for the mine)
                let n = match btype {
                    b::SMELTGOLD => n.min(v.count(b::GOLDMINE)),
                    b::SMELTIRON => n.min(v.count(b::IRONMINE) + 1),
                    b::WEAPONSMITH => n.min(smiths),
                    b::BARRACKS => n.min(1 + v.built(b::WEAPONSMITH) / 2),
                    _ => n,
                };
                if has >= n || self.no_place.contains_key(&btype) {
                    continue;
                }
                // (more gold is no use without weapons, nor more weapons without gold)
                let spare = match btype {
                    b::SMELTGOLD | b::GOLDMINE => plenty == Plenty::Gold,
                    b::WEAPONSMITH | b::SMELTIRON | b::IRONMINE => plenty == Plenty::Weapons,
                    _ => false,
                };
                if spare {
                    continue;
                }
                if let Some(tool) = lacking(g, v, btype, if smith { 2 } else { 0 }) {
                    board.say(News::NoTool(btype, tool), g.tick + 10 * SECOND);
                    continue;
                }
                self.stage = i;
                return Some((btype, stage.name));
            }
        }

        self.stage = order::ROMANS.len();
        self.grow(g, v)
    }

    /// Whatever is held up, there is always something to build: the house whose work limits the number of the best
    /// soldiers. A weaponsmith needs 390 ticks, an iron smelter 283, a gold smelter 301 (and there are two bars
    /// to a weapon), a mine 123 for each attempt. That makes 8 iron smelters to 11 weaponsmiths and 17 gold
    /// smelters, just as RobS4 plays it, and one iron smelter more for the tools.
    fn grow(&mut self, g: &Game, v: &View) -> Option<(u16, &'static str)> {
        if v.count(b::BARRACKS) == 0 {
            return None;
        }
        // (only with what the plan leaves over, or it is late for everything)
        let over = 35;
        if v.has(good::BOARD) < over || v.has(good::STONE) < over || v.idle_diggers < 6 {
            return None;
        }
        self.after_gold(g, v)
    }

    /// The plan is done: from now on everything follows the gold. New gold mines wherever there is a place (the towers
    /// go on looking for one), and of all the rest one house at a time, where something is short.
    fn after_gold(&self, g: &Game, v: &View) -> Option<(u16, &'static str)> {
        let has = |t: u8| v.has(t) as i32;
        let n = |t: u16| v.count(t) as i32;
        let plenty = Plenty::of(v);
        let mut all: Vec<u16> = vec![b::GOLDMINE];
        if has(good::GOLDORE) > 10 && plenty != Plenty::Gold {
            all.push(b::SMELTGOLD);
        }
        if plenty == Plenty::Gold {
            all.push(if has(good::IRONBAR) > 6 { b::WEAPONSMITH } else if has(good::IRONORE) > 8 { b::SMELTIRON } else { b::IRONMINE });
        }
        if has(good::COAL) < 6 {
            // (hungry miners bring nothing: one bakery feeds two and a half mines, one mill six, one farm two and a half)
            let eat = n(b::COALMINE) + n(b::STONEMINE);
            if has(good::BREAD) < 3 && n(b::BAKERY) * 5 < eat * 2 {
                all.push(if n(b::FARM) < n(b::BAKERY) + 2 { b::FARM } else if n(b::MILL) * 5 < n(b::BAKERY) * 2 { b::MILL } else { b::BAKERY });
            }
            all.push(b::COALMINE);
        }
        if has(good::FISH) < 3 && n(b::FISHER) < n(b::GOLDMINE) {
            all.push(b::FISHER);
        }
        let at_once = |t: u16| if t == b::GOLDMINE { 1 } else { 1 } as usize;
        let free = |t: &u16| !self.no_place.contains_key(t) && v.sites().filter(|h| h.btype == *t).count() < at_once(*t) && lacking(g, v, *t, 0).is_none();
        all.into_iter().find(free).map(|t| (t, "after the gold"))
    }

    /// RobS4, 31 December: after the first block of heavy industry the food grows beside it, step by step: always a farm
    /// with a bakery and the mills and waterworks that belong to them, up to eight bakeries, and a few fishers.
    fn food(&self, v: &View, fed: bool) -> Option<u16> {
        let step = 2;
        let n = |t: u16| v.count(t);
        if step == 0 || n(b::BAKERY) < 3 || n(b::FARM) < 5 {
            return None;
        }
        let heavy = n(b::SMELTIRON) + n(b::SMELTGOLD) + n(b::WEAPONSMITH);
        let more = heavy.saturating_sub(10) / step + if fed { 2 } else { 0 };
        let more = more.min(5);
        // (when all bakeries stand, a third ranch, which the one slaughterhouse still manages, and a farm for it)
        let sheep = usize::from(v.built(b::BAKERY) >= 8);
        let wants = [(b::WATERWORKS, waterworks_for(n(b::BAKERY) + n(b::RANCH))), (b::MILL, mills_for(n(b::BAKERY))), (b::FARM, 5 + more + sheep), (b::BAKERY, 3 + more), (b::RANCH, 2 + sheep), (b::FISHER, 4 + more / 2)];
        let begun = |t: u16| v.sites().any(|h| h.btype == t);
        // (one farm with one bakery, and then the next)
        wants.into_iter().find(|(t, most)| n(*t) < *most && !begun(*t) && !self.no_place.contains_key(t) && (*t != b::FARM || n(b::FARM) < n(b::BAKERY) + 3 + sheep)).map(|x| x.0)
    }

    /// No stones are left and hardly any come: then those that lie at other sites are for whoever brings new ones.
    fn rescue(&mut self, v: &View, orders: &mut Vec<Command>) -> bool {
        let brings = |t: u16| matches!(t, b::STONECUTTER | b::STONEMINE);
        self.dry = v.has(good::STONE) == 0 && self.opened && self.quarry.rate(0, 5) + 2. * v.houses.iter().filter(|h| h.btype == b::STONEMINE && h.manned).count() as f64 <= 2.;
        if !self.dry {
            return false;
        }
        // (one site after the other gives back what it has, the one with the most stones first; the towers bring new land)
        let waits = v.sites().any(|h| brings(h.btype) && h.lacks[1] > 0) || !v.sites().any(|h| brings(h.btype));
        if !waits || self.moved + 20 * SECOND >= self.now {
            return false;
        }
        let tower = v.sites().filter(|h| is_tower(h.btype)).min_by_key(|h| (h.lacks[1], h.uid)).map(|h| h.uid);
        let others = v.sites().filter(|h| !brings(h.btype) && Some(h.uid) != tower && h.lacks[1] > 0);
        // (then a house nobody misses: a sawmill while the boards lie about, or an empty home)
        let spare = || v.houses.iter().filter(|h| h.built && self.moved + 90 * SECOND < self.now && (h.btype == b::SAWMILL && v.has(good::BOARD) > 25 && v.built(b::SAWMILL) > 2 || b::HOMES.contains(&h.btype) && h.inside == 0 && v.spare() > 20)).max_by_key(|h| h.uid);
        if let Some(h) = others.min_by_key(|h| (h.lacks[1], h.uid)).or_else(spare) {
            self.moved = self.now;
            orders.push(Command::Demolish { id: h.id });
            return true;
        }
        false
    }

    /// The first 8 woodcutters and 3 sawmills are there, and the smelter and the toolsmith have begun.
    fn stands_first(&self, v: &View) -> bool {
        v.count(b::TOOLSMITH) > 0 && v.count(b::SMELTIRON) > 0
    }

    /// The place of a home that is gone, for the next one.
    fn level_again(&self, g: &Game, v: &View, btype: u16) -> Option<Pos> {
        if btype != b::HOME {
            return None;
        }
        self.torn_at.iter().copied().find(|p| g.check_build(v.player, btype, *p).is_some())
    }

    /// Whether the next home is due. RobS4, 31 December: the third comes while the wood is being built up and the
    /// fourth right after it, those that are gone again included. The farms begin with about 90 carriers, with the
    /// other houses for the food there are 120, and just before the heavy industry more than 200. Later on there
    /// is always somebody free, and the more the farther all the ways become.
    fn more_people(&self, v: &View, begun: usize, inside: u32) -> bool {

        // (so many come out of a medium home)
        let coming = inside as i32 + begun as i32 * 20;
        let (all, spare) = (v.carriers as i32 + coming, v.spare() + coming);
        let (goal, least, most) = if v.count(b::FARM) == 0 {
            let homes = 3 + usize::from(v.count(b::WOODCUTTER) >= 14);
            if self.homes(v) >= homes && v.spare() + coming > 0 {
                return false;
            }
            (0, 10, 1)
        } else if v.count(b::BAKERY) == 0 {
            (90, 15, 2)
        } else if v.count(b::GOLDMINE) < 4 {
            (130, 35, 2)
        } else if v.count(b::SMELTGOLD) < 5 {
            (200, 60, 3)
        } else {
            (200, 80, 3)
        };
        (all < goal || spare < least) && begun < most
    }

    fn homes(&self, v: &View) -> usize {
        v.homes().count() + self.torn
    }

    /// All towers it has built, also those that are gone again.
    fn towers(&self, v: &View) -> usize {
        v.houses.iter().filter(|h| is_tower(h.btype)).count() + self.towers_torn
    }

    /// A tower has done its work once a soldier was in it: the land stays, and half of its material and
    /// the soldier come back. Only the tower of the start stays, and those with enemies near by.
    fn leave_towers(&mut self, g: &Game, v: &View, orders: &mut Vec<Command>) {
        let towers = || v.houses.iter().filter(|h| h.built && is_tower(h.btype));
        let kept = self.kept.get_or_insert_with(|| towers().map(|h| h.uid).collect());
        let done = |h: &&crate::view::House| !kept.contains(&h.uid) && g.mil.towers.get(&h.id).is_some_and(|t| t.occupied);
        for h in towers().filter(done).filter(|h| crate::watch::far_from_enemies(g, v.player, h.pos)) {
            self.towers_torn += 1;
            // (new land: whatever had no good place is looked for again at once)
            self.no_place.clear();
            self.land = None;
            orders.push(Command::Demolish { id: h.id });
        }
    }

    /// The opening: strictly one after the other. Only what has no place is left out for a while.
    fn open(&mut self, g: &Game, v: &View, board: &mut Board) -> Option<(u16, &'static str)> {
        let mut left_out = false;
        let smith_begun = v.count(b::TOOLSMITH) > 0 && v.count(b::SMELTIRON) > 0;
        // (on to the mountain early, or the toolsmith stands still once the ore of the start is gone)
        if self.towers(v) >= 3 && self.far_from_ore() && g.tick > 420 * SECOND && v.count(b::WOODCUTTER) >= 8 && v.count(b::SAWMILL) >= 3 && let Some(tower) = self.more_land(v, 2) {
            self.aim = Some(Aim::Mountain);
            return Some(tower);
        }
        // (from then on the stones are for the cheap huts of the woodcutters, before homes and more towers)
        let toolsmith_done = smith_begun && !v.sites().any(|h| h.btype == b::TOOLSMITH && (h.to_level > 0 || h.lacks != [0, 0]));
        if toolsmith_done && v.count(b::STONECUTTER) >= 2 && let Some(next) = self.only_wood(g, v, board) {
            return Some(next);
        }
        for &(btype, n, aim) in OPENING {
            let n = match btype {
                // (the first boards are for the sawmills and woodcutters; most of the foresters come right after them)
                b::FORESTER if v.count(b::SAWMILL) < 3 || v.count(b::WOODCUTTER) < 8 => self.foresters(v).min(2),
                b::FORESTER => self.foresters(v),
                b::SAWMILL => n.min(sawmills(v)),
                _ => n,
            };
            let has = match btype {
                b::HOME => self.homes(v),
                t if is_tower(t) => self.towers(v),
                t => v.count(t),
            };
            if has >= n {
                continue;
            }
            // (a home costs as many stones as three woodcutters: what waits for land keeps them)
            let hut = (v.count(b::WOODCUTTER) as i32) < 8;
            if btype == b::HOME && hut && has >= 1 {
                continue;
            }
            // (beds for people nobody needs yet would take the stones of three huts)
            let coming = |h: &crate::view::House| if h.built { h.inside as i32 } else { 20 };
            if btype == b::HOME && has > 0 && v.count(b::WOODCUTTER) < 14 && v.spare() + v.homes().map(coming).sum::<i32>() >= 12 {
                continue;
            }
            if self.no_place.contains_key(&btype) {
                // (the row of woodcutters has come to the border: a tower takes in more of the wood)
                if btype == b::WOODCUTTER && self.wood_towers < if v.count(btype) < 3 { 2 } else { 9 } {
                    if let Some(tower) = self.more_land(v, 3) {
                        self.aim = Some(Aim::Wood);
                        return Some(tower);
                    }
                }
                // (stonecutters stand right at the rocks: a tower takes them in)
                if btype == b::STONECUTTER {
                    if let Some(tower) = self.more_land(v, 2) {
                        self.aim = Some(Aim::Rocks);
                        return Some(tower);
                    }
                }
                // (a tower that is being built brings the wood or the rocks for it: meanwhile the next ones)
                // (and without any place at all it goes on after a while)
                let hope = v.sites().any(|h| is_tower(h.btype)) || g.tick < PATIENCE;
                left_out |= !is_tower(btype) && !matches!(btype, b::SMELTIRON | b::TOOLSMITH | b::STONECUTTER) && hope;
                continue;
            }
            // (RobS4, 30 December: first the 8 woodcutters and 3 sawmills stand, and only then come the smelter and
            // the toolsmith. Where the land has no room for so many it goes on after a while all the same.)
            if matches!(btype, b::SMELTIRON | b::TOOLSMITH) && g.tick < 16 * 60 * SECOND {
                if v.built(b::WOODCUTTER) < 8 || v.built(b::SAWMILL) < 3 {
                    self.waits = "wood first";
                    return if v.count(b::WOODCUTTER) < 8 { self.more_land(v, 1) } else { None };
                }
            }
            // (the tools of the start are used up before anybody makes new ones)
            // (one or two woodcutters without a good place are made up for later)
            let enough = v.count(b::WOODCUTTER) >= 6;
            if left_out && !enough && matches!(btype, b::SMELTIRON | b::TOOLSMITH) {
                self.waits = "land";
                return self.more_land(v, 1);
            }
            if let Some(tool) = lacking(g, v, btype, 0) {
                board.say(News::NoTool(btype, tool), g.tick + 10 * SECOND);
                continue;
            }
            // (what comes after the toolsmith does not take its diggers and boards away)
            if smith_begun && v.sites().any(|h| h.btype == b::TOOLSMITH && (h.to_level > 0 || h.lacks != [0, 0])) {
                self.waits = "toolsmith";
                return None;
            }
            self.aim = Some(aim);
            return Some((btype, "opening"));
        }
        // (without a toolsmith there is no going on)
        self.opened = v.count(b::TOOLSMITH) > 0;
        // (something had no place: new land)
        if self.opened { None } else { self.more_land(v, 1) }
    }

    /// A test of the forestry: up to 15 woodcutters and 6 sawmills, and then nothing more.
    fn only_wood(&mut self, g: &Game, v: &View, board: &mut Board) -> Option<(u16, &'static str)> {
        let wants = [(b::FORESTER, self.foresters(v)), (b::WOODCUTTER, 11), (b::SAWMILL, 4), (b::WOODCUTTER, 14), (b::SAWMILL, 5), (b::WOODCUTTER, 15), (b::SAWMILL, 6)];
        let wants = &wants[..5];
        for &(btype, n) in wants {
            if v.count(btype) >= n {
                continue;
            }
            if self.no_place.contains_key(&btype) {
                if btype == b::WOODCUTTER && self.wood_towers < 9 && let Some(tower) = self.more_land(v, 4) {
                    self.aim = Some(Aim::Wood);
                    return Some(tower);
                }
                continue;
            }
            if let Some(tool) = lacking(g, v, btype, 0) {
                board.say(News::NoTool(btype, tool), g.tick + 10 * SECOND);
                continue;
            }
            return Some((btype, "wood"));
        }
        None
    }

    /// Foresters come together with the woodcutters: one for each group that has begun.
    fn foresters(&self, v: &View) -> usize {
        self.groups.all.iter().filter(|x| !x.wild && x.cutters.len() >= crate::groups::before_forester(v)).count()
    }

    /// What a good place for a woodcutter is depends on the map: a part of the best there is in reach.
    /// Two towers may be built to get there; after that he takes what there is.
    fn good_wood(&mut self, v: &View) -> i32 {
        let Some(land) = &self.land else { return 0 };
        let best = *self.best_wood.get_or_insert_with(|| land.best_wood(v.base));
        let good = (best * 60 / 100).clamp(6, 25);
        let tried = self.wood_towers >= 2 && !v.sites().any(|h| is_tower(h.btype));
        if tried { good / 2 } else { good }
    }

    /// No place for a coal mine and an iron mine on its land yet.
    fn far_from_ore(&self) -> bool {
        self.land.as_ref().is_some_and(|l| l.own_ore.iter().any(|n| *n < 400))
    }

    /// One more tower, if fewer than so many are being built.
    fn more_land(&self, v: &View, most: usize) -> Option<(u16, &'static str)> {
        let begun = v.sites().filter(|h| is_tower(h.btype)).count();
        (begun < most && v.free_soldiers as usize > self.empty && !self.no_place.contains_key(&b::SMALL_TOWER)).then_some((b::SMALL_TOWER, "land"))
    }

    /// An empty home gives half of its material back, and nobody misses it as long as there are beds.
    fn tear_down(&mut self, g: &Game, v: &View, orders: &mut Vec<Command>) {
        if g.tick > 90 * 60 * SECOND {
            return;
        }
        let beds = g.players[usize::from(v.player) - 1].beds;
        let coming: u32 = v.homes().filter(|h| h.built).map(|h| h.inside).sum();
        let empty = v.homes().filter(|h| h.built && h.inside == 0);
        let spare = |h: &&crate::view::House| {
            let gone = g.building_info(v.tribe, h.btype).map_or(0, |i| u32::from(g.residents(v.player, &i)));
            // (whoever is still to come out of the others needs a bed, too, and so does somebody whose house goes)
            beds >= v.carriers + gone + coming + 3
        };
        if let Some(h) = empty.into_iter().find(spare) {
            self.torn += 1;
            self.torn_at.push(h.pos);
            orders.push(Command::Demolish { id: h.id });
        }
    }

    /// Whether there is material for it beside all that is begun already, and somebody to build it.
    fn affordable(&mut self, g: &Game, v: &View, btype: u16) -> bool {
        let Some(info) = g.building_info(v.tribe, btype) else { return false };
        let sites = v.sites().count();
        let most = if self.opened { (5 + v.houses.len() / 6).min(16) } else if v.idle_diggers > 0 { 99 } else { 13 + v.houses.len() / 6 };
        if sites >= most {
            self.waits = "builders";
            return false;
        }
        // (whoever works there is one carrier less, and somebody has to bring the material)
        if !is_tower(btype) && !b::HOMES.contains(&btype) && v.spare() < if self.opened { 12 } else { -20 } && !v.homes().any(|h| !h.built || h.inside > 0) {
            self.waits = "carriers";
            return false;
        }
        // (what brings wood and stone may wait for them itself)
        let ahead = if matches!(btype, b::WOODCUTTER | b::SAWMILL | b::STONECUTTER | b::FORESTER) { 10 } else { 2 };
        for (k, (good, cost)) in [(good::BOARD, info.boards), (good::STONE, info.stone)].into_iter().enumerate() {
            let saves = |t: u16| self.dry && matches!(t, b::STONECUTTER | b::STONEMINE);
            let promised: u32 = if saves(btype) { v.sites().filter(|h| saves(h.btype)).map(|h| h.lacks[k]).sum() } else { v.sites().map(|h| h.lacks[k]).sum() };
            let goal = !self.opened && matches!(btype, b::SMELTIRON | b::TOOLSMITH) || matches!(btype, b::COALMINE | b::IRONMINE) && v.count(btype) == 0;
            let ahead = if goal { ahead.max(6) } else if self.opened { ahead.max(10) } else { ahead };
            if promised + cost.max(0) as u32 > v.has(good) + ahead {
                self.waits = if k == 0 { "boards" } else { "stones" };
                return false;
            }
        }
        true
    }
}

/// The barracks have their store.
fn without_yard(v: &View) -> bool {
    crate::ground::without_store(v).is_none()
}

/// RobS4: one mill for up to three bakeries, two for five, three for eight, four for ten.
fn mills_for(bakeries: usize) -> usize {
    match bakeries {
        0..=3 => 1,
        4..=5 => 2,
        6..=8 => 3,
        n => n.div_ceil(3).max(4),
    }
}

/// RobS4: one waterworks for three that use water, bakeries and ranches.
fn waterworks_for(users: usize) -> usize {
    users.div_ceil(3)
}

/// One sawmill comes with the first woodcutter, and the next ones for three more each.
fn sawmills(v: &View) -> usize {
    let cutters = v.count(b::WOODCUTTER);
    if cutters == 0 { 0 } else { ((cutters + 1) / 3).max(1) }
}

fn lacking(g: &Game, v: &View, btype: u16, may_wait: i32) -> Option<u8> {
    let tool = tool_of(g, v, btype)?;
    let learned = g.building_info(v.tribe, btype)?.inhabitant as usize;
    let same = v.houses.iter().filter(|h| !h.manned && inhabitant(g, v, h.btype) == learned).count();
    let jobless = v.jobless.get(learned).is_some_and(|n| *n as usize > same);
    (!jobless && v.has(tool) as i32 - waiting(g, v, tool) + may_wait <= 0).then_some(tool)
}

pub fn tool_of(g: &Game, v: &View, btype: u16) -> Option<u8> {
    let tool = g.building_info(v.tribe, btype)?.tool;
    // (soldiers bring their own)
    (tool > 0 && !is_tower(btype)).then_some(tool as u8)
}

fn inhabitant(g: &Game, v: &View, btype: u16) -> usize {
    g.building_info(v.tribe, btype).map_or(0, |i| i.inhabitant.max(0) as usize)
}

/// Houses and sites whose worker still has to take one of these tools: those for whom nobody is
/// there who has learned it already.
pub fn waiting(g: &Game, v: &View, tool: u8) -> i32 {
    let mut by = BTreeMap::<usize, i32>::new();
    for h in v.houses.iter().filter(|h| !h.manned && tool_of(g, v, h.btype) == Some(tool)) {
        *by.entry(inhabitant(g, v, h.btype)).or_default() += 1;
    }
    by.into_iter().map(|(who, n)| (n - v.jobless.get(who).map_or(0, |j| *j as i32)).max(0)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mills_and_water_as_rob_wants_them() {
        assert_eq!([1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map(mills_for), [1, 1, 1, 2, 2, 3, 3, 3, 4, 4]);
        assert_eq!([3, 5, 6, 10].map(waterworks_for), [1, 2, 2, 4]);
    }
}
