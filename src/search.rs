//! The backtracking search behind `verify`: is there a way to complete a
//! grid, and if so, what layout?
//!
//! It searches layouts, not orders. At each node it fills one cell on the
//! frontier (an empty cell some entry-connected cell points at), choosing the
//! cell with the fewest viable candidates. When the grid is full, it checks a
//! legal placement order exists, which a greedy pass decides completely.
//!
//! Only pieces with a hard rule of their own keep their identity (see
//! [`rules::HARD_RULE_PIECES`]); the rest are placeholders by type, and the
//! planner assigns identities afterwards.
//!
//! Pruning, roughly in order of importance:
//!
//! - The connection budget: stubs + 2 * loops only ever grows as cells are
//!   added, and must end at exactly 2k - 1 for k graphs (see
//!   [`rules::connection_cap`]).
//! - A lower bound on what the empty cells next to filled ones must still add
//!   to it; candidates costing more than their cell's minimum plus the slack
//!   left are dropped before choosing which cell to branch on.
//! - Order rules already hopeless, such as rm8 with no side left that it
//!   could be placed from; once the entries are joined (so the grid will be a
//!   tree), rm8 and boi must suit the side they join through.
//! - The balance of connections between the colors of a chessboard (see
//!   `Search::colors_balance`).
//! - Dead regions (no entry and nothing left open) and type counts.
//!
//! Unless the entries are already joined, layouts in which they join and
//! those in which they never do are searched separately, the first first.
//! Once joined, the cap is 1 and nearly every move is forced; while they
//! must stay apart, no cell may connect to both graphs. Searching both at
//! once wastes a lot of time among hopeless layouts which keep the entries
//! apart.
//!
//! The search starts with a series of short runs which break ties at
//! random, each giving up after a number of nodes; these find most
//! solutions far sooner than one long run, which can get lost in a hopeless
//! corner. Then, with the rest of the time, comes one complete run.
//!
//! mir is searched as a plain D: activating it as an X never makes the
//! puzzle easier, since it costs connections and makes loops. The exception
//! is a grid where it's already activated, which is searched with it as an X.

use crate::geom::{ALL, CellType, Dir, Dirs, NCELLS, Pos, iter_bits, neighbors, shift};
use crate::grid::{Cell, ENT_POS, ENTRIES, FOU_POS, Grid, Occupant};
use crate::pieces::{self, GAL, LOK, MIR, PMP, POL, PieceId, RM8, SAU};
use crate::plan::{self, Plan};
use crate::rules::{self, HARD_RULE_PIECES, Links, Player, pointed_at};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
	pub nodes: u64,
	pub time: Duration,
	/// Threads; the root's candidates are shared out between them.
	pub workers: usize,
}

impl Default for Limits {
	fn default() -> Limits {
		Limits {
			nodes: 2_000_000,
			time: Duration::from_secs(60),
			workers: default_workers(),
		}
	}
}

pub fn default_workers() -> usize {
	std::thread::available_parallelism().map_or(1, |n| n.get())
}

#[derive(Clone, Debug)]
pub enum Outcome {
	/// A complete layout, possibly with placeholders.
	Sat(Box<Grid>),
	/// Provably no completion.
	Unsat,
	/// The budget ran out first.
	Unknown,
}

#[derive(Clone, Debug)]
pub struct SearchResult {
	pub outcome: Outcome,
	pub nodes: u64,
	pub elapsed: Duration,
	pub note: String,
}

// ---- static tables -------------------------------------------------------------

#[derive(Clone, Copy)]
struct Cand {
	dirs: Dirs,
	occ: Occupant,
}

const MAX_DOM: usize = 48;

#[derive(Clone, Copy)]
struct Dom {
	items: [Cand; MAX_DOM],
	len: usize,
}

impl Dom {
	fn new() -> Dom {
		Dom {
			items: [Cand {
				dirs: Dirs::NONE,
				occ: Occupant::Any(CellType::X),
			}; MAX_DOM],
			len: 0,
		}
	}

	fn push(&mut self, c: Cand) {
		self.items[self.len] = c;
		self.len += 1;
	}

	fn as_slice(&self) -> &[Cand] {
		&self.items[..self.len]
	}
}

struct Tables {
	/// Orientations of each type at each position.
	oris: Vec<[Vec<Dirs>; 5]>,
	/// Hard-rule pieces (other than mir) whose position and orientation
	/// rules allow them at each position, by type, sorted by name.
	named: Vec<[Vec<(PieceId, Dirs)>; 5]>,
	mir: Vec<Vec<Dirs>>,
	legal_types: [u8; NCELLS],
	/// Least candidate cost, by whether the entries are to stay apart,
	/// allowed directions, types available, and profile code; see
	/// [`Profile`].
	min_cost: Vec<u8>,
}

const PROFILE_CODES: usize = 625; // five states for each of four sides
const NO_FIT: u8 = 99;

fn min_cost_index(apart: bool, allowed: Dirs, types: u8, code: u16) -> usize {
	((apart as usize * 16 + allowed.bits() as usize) * 32 + types as usize) * PROFILE_CODES
		+ code as usize
}

fn tables() -> &'static Tables {
	static T: OnceLock<Tables> = OnceLock::new();
	T.get_or_init(|| {
		let mut hard: Vec<PieceId> = HARD_RULE_PIECES
			.iter()
			.copied()
			.filter(|&p| p != MIR)
			.collect();
		hard.sort_by_key(|p| p.short());
		let mut oris = Vec::new();
		let mut named = Vec::new();
		let mut mir = Vec::new();
		let mut legal_types = [0; NCELLS];
		for pos in Pos::all() {
			let allowed = pos.allowed_dirs();
			oris.push(CellType::ALL.map(|t| t.orientations(allowed).collect::<Vec<_>>()));
			named.push(CellType::ALL.map(|t| {
				hard.iter()
					.filter(|p| p.ctype() == t && pieces::position_ok(**p, pos))
					.flat_map(|&p| {
						t.orientations(allowed)
							.filter(move |&o| rules::orientation_ok(p, pos, o))
							.map(move |o| (p, o))
					})
					.collect()
			}));
			mir.push(if pieces::position_ok(MIR, pos) {
				CellType::D.orientations(allowed).collect()
			} else {
				Vec::new()
			});
			legal_types[pos.index()] = rules::legal_types_at(pos);
		}
		let mut min_cost = vec![NO_FIT; 2 * 16 * 32 * PROFILE_CODES];
		for apart in [false, true] {
			for allowed in 0..16u8 {
				let allowed = Dirs::from_bits(allowed);
				for types in 0..32u8 {
					for code in 0..PROFILE_CODES as u16 {
						let prof = Profile::decode(code);
						let best = CellType::ALL
							.into_iter()
							.filter(|t| types & t.bit() != 0)
							.flat_map(|t| t.orientations(allowed))
							.map(|o| prof.cost(o, apart))
							.min()
							.unwrap_or(NO_FIT as u32);
						min_cost[min_cost_index(apart, allowed, types, code)] = best as u8;
					}
				}
			}
		}
		Tables {
			oris,
			named,
			mir,
			legal_types,
			min_cost,
		}
	})
}

/// How the filled neighbors of an empty cell constrain it: the sides whose
/// neighbor points at it from ent's graph, from fou's graph, or from
/// elsewhere, and the sides whose neighbor doesn't point at it. Once the
/// entries are joined, every entry-graph neighbor counts as from ent's.
#[derive(Clone, Copy, Default)]
struct Profile {
	ent: Dirs,
	fou: Dirs,
	other: Dirs,
	refuse: Dirs,
}

impl Profile {
	fn code(&self) -> u16 {
		Dir::ALL.into_iter().rev().fold(0, |acc, d| {
			let state = if self.ent.contains(d) {
				1
			} else if self.fou.contains(d) {
				2
			} else if self.other.contains(d) {
				3
			} else if self.refuse.contains(d) {
				4
			} else {
				0
			};
			acc * 5 + state
		})
	}

	fn decode(mut code: u16) -> Profile {
		let mut p = Profile::default();
		for d in Dir::ALL {
			match code % 5 {
				1 => p.ent = p.ent.with(d),
				2 => p.fou = p.fou.with(d),
				3 => p.other = p.other.with(d),
				4 => p.refuse = p.refuse.with(d),
				_ => {}
			}
			code /= 5;
		}
		p
	}

	/// A lower bound on what giving the cell connections `o` adds to
	/// stubs + 2 * loops: a stub per mismatch with a filled neighbor, and a
	/// loop per extra connection accepted from the same entry's graph. If
	/// the entries are to stay `apart`, connecting to both is ruled out.
	fn cost(&self, o: Dirs, apart: bool) -> u32 {
		if apart && !o.and(self.ent).is_empty() && !o.and(self.fou).is_empty() {
			return NO_FIT as u32;
		}
		let loops = |s: Dirs| s.and(o).len().saturating_sub(1);
		self.ent.minus(o).len()
			+ self.fou.minus(o).len()
			+ self.other.minus(o).len()
			+ o.and(self.refuse).len()
			+ 2 * (loops(self.ent) + loops(self.fou))
	}
}

// ---- the search ------------------------------------------------------------------

/// Shared between the threads of one search.
struct Control {
	start: Instant,
	deadline: Instant,
	node_budget: u64,
	nodes: AtomicU64,
	stop: AtomicBool,
}

impl Control {
	fn hit(&self) -> bool {
		self.stop.load(Ordering::Relaxed)
			|| self.nodes.load(Ordering::Relaxed) >= self.node_budget
			|| Instant::now() > self.deadline
	}
}

/// The entry graphs as they stand.
#[derive(Clone, Copy)]
struct Graphs {
	/// Cells walkable from either entry.
	entry: u64,
	/// ent's graph, and fou's; the same once joined.
	ent: u64,
	fou: u64,
	joined: bool,
}

impl Graphs {
	fn of(links: Links, filled: u64) -> Graphs {
		let ent = links.flood(ENT_POS.bit(), filled);
		let joined = ent & FOU_POS.bit() != 0;
		let fou = if joined {
			ent
		} else {
			links.flood(FOU_POS.bit(), filled)
		};
		Graphs {
			entry: ent | fou,
			ent,
			fou,
			joined,
		}
	}
}

#[derive(Clone)]
struct Search<'a> {
	grid: Grid,
	/// Placeholders still available, by type.
	free_left: [u8; 5],
	/// Pool pieces not yet placed, by type.
	unplaced: [u8; 5],
	/// Empty cells where each type is geometrically legal.
	legal_cells: [u8; 5],
	stubs: u32,
	loops: u32,
	/// mir is already activated, and searched as an X; its own connection.
	mir_x: Option<(Pos, Dirs)>,
	/// Which future is being searched: layouts in which the entries stay
	/// apart, or those in which they join.
	apart: bool,
	ctl: &'a Control,
	/// Whether the search so far has covered everything it set out to.
	exhausted: bool,
	/// For restarts: breaks ties at random, and gives up after a number of
	/// nodes.
	rng: Option<fastrand::Rng>,
	run_nodes: u64,
	run_limit: u64,
}

impl Search<'_> {
	fn deadline_hit(&mut self) -> bool {
		if self.run_nodes >= self.run_limit || self.ctl.hit() {
			self.exhausted = false;
			true
		} else {
			false
		}
	}

	fn types_left(&self) -> u8 {
		CellType::ALL
			.into_iter()
			.filter(|t| self.unplaced[t.index()] > 0)
			.fold(0, |acc, t| acc | t.bit())
	}

	fn cap(&self, joined: bool) -> u32 {
		rules::connection_cap(joined, self.mir_x.is_some())
	}

	/// The slack left: the cap, less what's used, less the least the cells
	/// bordering the filled ones must add. `None` if that's negative, or the
	/// entries have joined while searching for layouts where they don't.
	fn slack(&self, remaining: u64, g: &Graphs, types: u8) -> Option<u32> {
		if self.apart && g.joined {
			return None;
		}
		let used = self.stubs + 2 * self.loops;
		let bound = self.future_cost_bound(remaining, g, types, self.apart);
		self.cap(!self.apart).checked_sub(used + bound)
	}

	fn profile(&self, c: Pos, g: &Graphs) -> Profile {
		let mut p = Profile::default();
		for d in Dir::ALL {
			let Some(nb) = c.neighbor(d) else { continue };
			if !self.grid.is_filled(nb) {
				continue;
			}
			if self.grid.dirs(nb).contains(d.opposite()) {
				if g.ent & nb.bit() != 0 {
					p.ent = p.ent.with(d);
				} else if g.fou & nb.bit() != 0 {
					p.fou = p.fou.with(d);
				} else {
					p.other = p.other.with(d);
				}
			} else {
				p.refuse = p.refuse.with(d);
			}
		}
		p
	}

	fn min_cost(&self, c: Pos, prof: &Profile, types: u8, apart: bool) -> u32 {
		tables().min_cost[min_cost_index(apart, c.allowed_dirs(), types, prof.code())] as u32
	}

	/// A lower bound on how much filling `remaining` must add to
	/// stubs + 2 * loops. Each empty cell's cost is counted against its filled
	/// neighbors only, so no pair counts twice and the costs add up.
	fn future_cost_bound(&self, remaining: u64, g: &Graphs, types: u8, apart: bool) -> u32 {
		iter_bits(remaining & neighbors(self.grid.filled()))
			.map(|c| self.min_cost(c, &self.profile(c, g), types, apart))
			.sum()
	}

	fn domain(&self, pos: Pos) -> Dom {
		let t = tables();
		let mut dom = Dom::new();
		for ct in CellType::ALL {
			if self.free_left[ct.index()] > 0 {
				for &o in &t.oris[pos.index()][ct.index()] {
					dom.push(Cand {
						dirs: o,
						occ: Occupant::Any(ct),
					});
				}
			}
			for &(p, o) in &t.named[pos.index()][ct.index()] {
				if !self.grid.has(p) {
					dom.push(Cand {
						dirs: o,
						occ: Occupant::Piece(p),
					});
				}
			}
		}
		if !self.grid.has(MIR) {
			for &o in &t.mir[pos.index()] {
				dom.push(Cand {
					dirs: o,
					occ: Occupant::Piece(MIR),
				});
			}
		}
		dom
	}

	fn domain_nonempty(&self, pos: Pos) -> bool {
		let t = tables();
		let i = pos.index();
		CellType::ALL.into_iter().any(|ct| {
			(self.free_left[ct.index()] > 0 && !t.oris[i][ct.index()].is_empty())
				|| t.named[i][ct.index()]
					.iter()
					.any(|(p, _)| !self.grid.has(*p))
		}) || (!self.grid.has(MIR) && !t.mir[i].is_empty())
	}

	/// The frontier cell with the fewest candidates fitting the budget, and
	/// those candidates; `None` if the budget is already blown.
	fn pick(&mut self, frontier: u64, remaining: u64, g: &Graphs) -> Option<(Pos, Dom)> {
		let types = self.types_left();
		let slack = self.slack(remaining, g, types)?;
		let mut best: Option<((usize, i32, u32), Pos, Dom)> = None;
		for pos in iter_bits(frontier) {
			let prof = self.profile(pos, g);
			let limit = self.min_cost(pos, &prof, types, self.apart) + slack;
			let mut dom = Dom::new();
			for &c in self.domain(pos).as_slice() {
				if prof.cost(c.dirs, self.apart) <= limit {
					dom.push(c);
				}
			}
			if dom.len == 0 {
				return Some((pos, dom));
			}
			let filled_nbs = (neighbors(pos.bit()) & self.grid.filled()).count_ones() as i32;
			let tie = self.rng.as_mut().map_or(0, |r| r.u32(..));
			let key = (dom.len, -filled_nbs, tie);
			if best.as_ref().is_none_or(|b| key < b.0) {
				best = Some((key, pos, dom));
			}
		}
		best.map(|(_, p, d)| (p, d))
	}

	/// Whether the connections can still balance between the colors of a
	/// chessboard. Every complete connection joins a black cell to a white
	/// one, so the connection ends on black cells, less those on white ones,
	/// equals the stubs on black cells less those on white ones. The stubs
	/// are limited by the budget, so the pieces still to place have to be
	/// shared out between the colors to fit.
	fn colors_balance(&self) -> bool {
		let grid = &self.grid;
		let conn = grid.conns();
		let filled = grid.filled();
		let ends_by_color = |set: u64| {
			conn.iter()
				.map(|c| (c & set).count_ones() as i32)
				.sum::<i32>()
		};
		let balance = ends_by_color(BLACK) - ends_by_color(ALL & !BLACK);

		// Dangling ends between filled cells, by the color of their cell.
		let (n, s, e, w) = (
			Dir::N.index(),
			Dir::S.index(),
			Dir::E.index(),
			Dir::W.index(),
		);
		let n_pairs = filled & shift(filled, Dir::S);
		let e_pairs = filled & shift(filled, Dir::W);
		let stub_ends = (n_pairs & conn[n] & !shift(conn[s], Dir::S))
			| shift(n_pairs & !conn[n] & shift(conn[s], Dir::S), Dir::N);
		let stub_ends_e = (e_pairs & conn[e] & !shift(conn[w], Dir::W))
			| shift(e_pairs & !conn[e] & shift(conn[w], Dir::W), Dir::E);
		let black_stubs =
			((stub_ends & BLACK).count_ones() + (stub_ends_e & BLACK).count_ones()) as i32;
		let white_stubs =
			((stub_ends & !BLACK).count_ones() + (stub_ends_e & !BLACK).count_ones()) as i32;

		// Final stubs + 2 * loops is exactly the cap, and loops never go away.
		let most_stubs = self.cap(!self.apart) as i32 - 2 * self.loops as i32;
		let lowest = 2 * black_stubs - most_stubs;
		let highest = most_stubs - 2 * white_stubs;

		// The connections the black cells still to fill could take between
		// them, at least and at most, and the total still to place.
		let mut by_degree = [0u32; 5];
		for t in CellType::ALL {
			by_degree[degree(t) as usize] += self.unplaced[t.index()] as u32;
		}
		let total: u32 = (1..5).map(|d| d as u32 * by_degree[d]).sum();
		let empty_black = BLACK & ALL & !filled;
		let n_black = empty_black.count_ones();
		let (least, most) = black_degree_range(empty_black, n_black, by_degree);
		let lo = balance - total as i32 + 2 * least as i32;
		let hi = balance - total as i32 + 2 * most as i32;
		// The balance moves in steps of two as pieces swap colors.
		let mut start = lo.max(lowest);
		if (start - lo) % 2 != 0 {
			start += 1;
		}
		start <= hi.min(highest)
	}

	fn is_dead(&self, comp: u64) -> bool {
		comp & ENTRIES == 0 && pointed_at(self.grid.conns(), comp, ALL & !self.grid.filled()) == 0
	}

	/// Could the filled cell `start` still end up reachable from an entry
	/// without entering `avoid`? True if its region (not entering `avoid`)
	/// already holds an entry or still points at an empty cell.
	fn live_avoiding(&self, links: Links, start: Pos, avoid: Pos) -> bool {
		let region = links.flood(start.bit(), self.grid.filled() & !avoid.bit());
		region & ENTRIES != 0
			|| pointed_at(self.grid.conns(), region, ALL & !self.grid.filled()) != 0
	}

	fn reachable_avoiding(&self, links: Links, target: Pos, avoid: Pos) -> bool {
		let within = self.grid.filled() & !avoid.bit();
		links.flood(ENTRIES, within) & target.bit() != 0
	}

	/// Could the neighbor of `pos` on `side` still be the cell `pos` is
	/// placed from?
	fn side_can_be_source(&self, links: Links, pos: Pos, side: Dir) -> bool {
		let Some(nb) = pos.neighbor(side) else {
			return false;
		};
		if !self.grid.is_filled(nb) {
			return true;
		}
		self.grid.dirs(nb).contains(side.opposite()) && self.live_avoiding(links, nb, pos)
	}

	/// Order rules already certain to fail, whatever is placed later: a
	/// piece with a source-side rule (rm8, boi, pmp, sau, uti) with no side
	/// left it could be placed from, or gal (pol) with no
	/// way left to be reached except through rm8 (lok, pmp, sau). For gal,
	/// that follows from rm8 needing key 8, from walking into gal: paths
	/// once walked stay open, so the way in can't have been through rm8.
	fn order_hopeless(&self, links: Links) -> bool {
		for p in rules::SOURCE_SIDE_PIECES {
			if let Some(pos) = self.grid.find(p) {
				let dirs = self.grid.dirs(pos);
				let any = dirs
					.iter()
					.filter(|&d| rules::source_side_ok(p, pos, dirs, d))
					.any(|d| self.side_can_be_source(links, pos, d));
				if !any {
					return true;
				}
			}
		}
		if let (Some(rm8), Some(gal)) = (self.grid.find(RM8), self.grid.find(GAL))
			&& !self.live_avoiding(links, gal, rm8)
		{
			return true;
		}
		if let Some(pol) = self.grid.find(POL) {
			for other in [LOK, PMP, SAU] {
				if let Some(o) = self.grid.find(other)
					&& !self.live_avoiding(links, pol, o)
				{
					return true;
				}
			}
		}
		false
	}

	/// Order rules judged as soon as `p` is placed at `pos`, when the entries
	/// were already joined into the graph `tree` and no loop can ever form.
	/// Then the finished grid is a tree and paths never change, so pieces
	/// with a source-side rule must suit the one side they join through, gal must not be
	/// reachable only through rm8, nor pol only through lok, pmp, or sau.
	fn tree_order_ok(&self, links: Links, pos: Pos, dirs: Dirs, p: PieceId, tree: u64) -> bool {
		if rules::SOURCE_SIDE_PIECES.contains(&p) {
			let mut sides = dirs.iter().filter(|&d| {
				pos.neighbor(d).is_some_and(|nb| {
					tree & nb.bit() != 0 && self.grid.dirs(nb).contains(d.opposite())
				})
			});
			if let (Some(side), None) = (sides.next(), sides.next())
				&& !rules::source_side_ok(p, pos, dirs, side)
			{
				return false;
			}
		}
		if p == GAL
			&& let Some(rm8) = self.grid.find(RM8)
			&& !self.reachable_avoiding(links, pos, rm8)
		{
			return false;
		}
		if p == POL {
			for other in [LOK, PMP, SAU] {
				if let Some(o) = self.grid.find(other)
					&& !self.reachable_avoiding(links, pos, o)
				{
					return false;
				}
			}
		}
		true
	}

	fn recurse(&mut self, remaining: u64, g: Graphs) -> Option<Grid> {
		if self.deadline_hit() {
			return None;
		}
		if remaining == 0 {
			return self.leaf();
		}
		let frontier = pointed_at(self.grid.conns(), g.entry, remaining);
		if frontier == 0 {
			// Nothing entry-connected points at an empty cell, and placed
			// connections never change, so the rest can never be reached.
			return None;
		}
		let picked = self.pick(frontier, remaining, &g);
		self.ctl.nodes.fetch_add(1, Ordering::Relaxed);
		self.run_nodes += 1;
		let (pos, mut dom) = picked?;
		self.order_values(pos, &mut dom, g.entry);
		let rest = remaining & !pos.bit();
		for &cand in dom.as_slice() {
			if let Some(found) = self.expand(pos, cand, rest, &g) {
				return Some(found);
			}
			if self.deadline_hit() {
				return None;
			}
		}
		None
	}

	/// Prefer candidates completing connections, especially to
	/// entry-connected cells. A heuristic only.
	fn order_values(&mut self, pos: Pos, dom: &mut Dom, entry: u64) {
		if let Some(rng) = self.rng.as_mut() {
			rng.shuffle(&mut dom.items[..dom.len]);
		}
		let score = |c: &Cand| -> i32 {
			c.dirs
				.iter()
				.filter_map(|d| pos.neighbor(d).map(|nb| (d, nb)))
				.filter(|&(d, nb)| self.grid.dirs(nb).contains(d.opposite()))
				.map(|(_, nb)| if entry & nb.bit() != 0 { 3 } else { 1 })
				.sum()
		};
		dom.items[..dom.len].sort_by_key(|c| -score(c));
	}

	/// Place `cand` at `pos`, check it, search on, and undo.
	fn expand(&mut self, pos: Pos, cand: Cand, rest: u64, before: &Graphs) -> Option<Grid> {
		let ct = cand.dirs.cell_type().unwrap();
		let links_before = Links::from_conns(self.grid.conns());

		// Deltas, judged against the grid before placing.
		let mut stub_delta = 0;
		let mut matched = 0;
		let mut comps_touched = 0u32;
		let mut seen = 0u64;
		for d in Dir::ALL {
			let Some(nb) = pos.neighbor(d) else { continue };
			if !self.grid.is_filled(nb) {
				continue;
			}
			let mine = cand.dirs.contains(d);
			let theirs = self.grid.dirs(nb).contains(d.opposite());
			if mine && theirs {
				matched += 1;
				if seen & nb.bit() == 0 {
					seen |= links_before.flood(nb.bit(), self.grid.filled());
					comps_touched += 1;
				}
			} else if mine != theirs {
				stub_delta += 1;
			}
		}
		let loop_delta = matched - comps_touched;

		let legal_here = tables().legal_types[pos.index()];
		self.grid.set(pos, Cell::new(cand.dirs, cand.occ));
		if let Occupant::Any(_) = cand.occ {
			self.free_left[ct.index()] -= 1;
		}
		self.stubs += stub_delta;
		self.loops += loop_delta;
		for t in CellType::ALL {
			if legal_here & t.bit() != 0 {
				self.legal_cells[t.index()] -= 1;
			}
		}
		self.unplaced[ct.index()] -= 1;

		let result = if self.check(pos, cand, rest, before) {
			let links = Links::from_conns(self.grid.conns());
			let g = Graphs::of(links, self.grid.filled());
			self.recurse(rest, g)
		} else {
			None
		};

		self.unplaced[ct.index()] += 1;
		for t in CellType::ALL {
			if legal_here & t.bit() != 0 {
				self.legal_cells[t.index()] += 1;
			}
		}
		self.loops -= loop_delta;
		self.stubs -= stub_delta;
		if let Occupant::Any(_) = cand.occ {
			self.free_left[ct.index()] += 1;
		}
		self.grid.remove(pos);
		result
	}

	/// Whether the grid, with `cand` just placed at `pos`, could still lead
	/// to a solution, as far as the cheap checks can tell.
	fn check(&self, pos: Pos, cand: Cand, rest: u64, before: &Graphs) -> bool {
		if (0..5).any(|t| self.legal_cells[t] < self.unplaced[t]) {
			return false;
		}
		let filled = self.grid.filled();
		let links = Links::from_conns(self.grid.conns());
		let comp = links.flood(pos.bit(), filled);
		if self.is_dead(comp) {
			return false;
		}
		if before.joined
			&& self.mir_x.is_none()
			&& let Occupant::Piece(p) = cand.occ
			&& !self.tree_order_ok(links, pos, cand.dirs, p, before.ent)
		{
			return false;
		}
		if self.order_hopeless(links) {
			return false;
		}
		let g = Graphs::of(links, filled);
		if self.slack(rest, &g, self.types_left()).is_none() || !self.colors_balance() {
			return false;
		}
		let mut others = neighbors(pos.bit()) & filled & !comp;
		while others != 0 {
			let nb = others & others.wrapping_neg();
			let c = links.flood(nb, filled);
			if self.is_dead(c) {
				return false;
			}
			others &= !c;
		}
		// A cell off the frontier can only newly have no candidates when the
		// last placeholder of a type has just gone, so only look then.
		let ct = cand.dirs.cell_type().unwrap();
		if self.free_left[ct.index()] == 0 && iter_bits(rest).any(|p| !self.domain_nonempty(p)) {
			return false;
		}
		true
	}

	fn leaf(&self) -> Option<Grid> {
		let mut layout = self.grid.clone();
		if let Some((pos, base)) = self.mir_x {
			let cell = layout.remove(pos).unwrap();
			layout.set(pos, Cell { dirs: base, ..cell });
		}
		rules::find_order(&layout, 0).ok().then_some(layout)
	}
}

/// The share of the time which restarts may take.
const RESTART_SHARE: f64 = 0.5;

/// Nodes in the shortest restart.
const RESTART_BASE: u64 = 2000;

/// The Luby sequence (1, 1, 2, 1, 1, 2, 4, 1, …), a good schedule of run
/// lengths when nothing is known about how long runs need.
#[derive(Default)]
struct Luby {
	i: u64,
}

impl Luby {
	fn next(&mut self) -> u64 {
		self.i += 1;
		let mut i = self.i;
		loop {
			// Find k with 2^k - 1 >= i.
			let k = 64 - i.leading_zeros() as u64;
			if i == (1 << k) - 1 {
				return 1 << (k - 1);
			}
			i -= (1 << (k - 1)) - 1;
		}
	}
}

/// The black squares of a chessboard coloring, A1 included.
const BLACK: u64 = {
	let mut set = 0;
	let mut i = 0;
	while i < NCELLS {
		let p = Pos::from_index(i);
		if (p.col() + p.row()) % 2 == 1 {
			set |= p.bit();
		}
		i += 1;
	}
	set
};

fn degree(t: CellType) -> u8 {
	match t {
		CellType::X => 4,
		CellType::T => 3,
		CellType::I | CellType::L => 2,
		CellType::D => 1,
	}
}

/// The fewest and most connections `n` of the pieces, counted by degree,
/// could bring to the empty cells `cells`, where corners take at most two
/// and other edge cells at most three. The most is found greedily, the
/// tightest cells first, each taking the largest piece that fits; swapping
/// pieces shows that's optimal.
fn black_degree_range(cells: u64, n: u32, by_degree: [u32; 5]) -> (u32, u32) {
	let take =
		|mut left: [u32; 5], order: &mut dyn Iterator<Item = usize>, n: u32| -> Option<u32> {
			let mut sum = 0;
			let mut need = n;
			for d in order {
				let k = left[d].min(need);
				sum += k * d as u32;
				left[d] -= k;
				need -= k;
			}
			(need == 0).then_some(sum)
		};
	let least = take(by_degree, &mut (1..5), n).unwrap_or(0);
	let unconstrained = take(by_degree, &mut (1..5).rev(), n).unwrap_or(4 * n);
	let mut caps = [0u32; 5];
	for p in iter_bits(cells) {
		caps[p.allowed_dirs().len() as usize] += 1;
	}
	let mut left = by_degree;
	let mut most = 0;
	for (cap, &count) in caps.iter().enumerate().skip(2) {
		for _ in 0..count {
			match (1..=cap).rev().find(|&d| left[d] > 0) {
				Some(d) => {
					left[d] -= 1;
					most += d as u32;
				}
				None => return (least, unconstrained),
			}
		}
	}
	(least, most)
}

fn unsat(note: &str) -> SearchResult {
	SearchResult {
		outcome: Outcome::Unsat,
		nodes: 0,
		elapsed: Duration::ZERO,
		note: note.into(),
	}
}

/// Search for a completion of `grid`.
pub fn search(grid: &Grid, limits: Limits) -> SearchResult {
	let start = Instant::now();
	let ctl = Control {
		start,
		deadline: start + limits.time,
		node_budget: limits.nodes,
		nodes: AtomicU64::new(0),
		stop: AtomicBool::new(false),
	};

	let reach = rules::reach(grid);
	let mut sgrid = grid.clone();
	let mut mir_x = None;
	if reach.active != 0 {
		let pos = grid.find(MIR).unwrap();
		let cell = sgrid.remove(pos).unwrap();
		sgrid.set(
			pos,
			Cell {
				dirs: Dirs::ALL,
				..cell
			},
		);
		mir_x = Some((pos, cell.dirs));
	}

	let slack = rules::type_slack(grid);
	let mut free_left = [0u8; 5];
	for p in PieceId::pool() {
		if !grid.has(p) && !HARD_RULE_PIECES.contains(&p) {
			free_left[p.ctype().index()] += 1;
		}
	}
	// Placeholders already in the grid use up free pieces too.
	for (_, c) in grid.iter() {
		if let Occupant::Any(t) = c.occ {
			free_left[t.index()] = free_left[t.index()].saturating_sub(1);
		}
	}
	let (_, stubs, loops) = rules::count_stubs_and_loops(&sgrid, 0);
	let links = Links::from_conns(sgrid.conns());
	let g = Graphs::of(links, sgrid.filled());
	let mut s = Search {
		grid: sgrid,
		free_left,
		unplaced: slack.map(|t| t.unplaced as u8),
		legal_cells: slack.map(|t| t.legal_cells as u8),
		stubs,
		loops,
		mir_x,
		apart: false,
		ctl: &ctl,
		exhausted: true,
		rng: None,
		run_nodes: 0,
		run_limit: u64::MAX,
	};

	if stubs + 2 * loops > s.cap(g.joined) {
		return unsat(&format!(
			"The grid already has {stubs} stub(s) and {loops} loop(s), more than the connection \
			 budget allows."
		));
	}
	let bad: Vec<_> = CellType::ALL
		.into_iter()
		.filter(|t| slack[t.index()].slack() < 0)
		.map(|t| t.to_string())
		.collect();
	if !bad.is_empty() {
		return unsat(&format!(
			"More {} pieces are left than there are empty cells which could hold them.",
			bad.join(", ")
		));
	}

	let remaining = ALL & !s.grid.filled();
	let mut found = None;
	let mut exhausted = true;
	// Layouts where the entries join, then (unless they already have) those
	// where they don't.
	let mut futures: Vec<bool> = if g.joined {
		vec![false]
	} else {
		vec![false, true]
	};

	// Short runs breaking ties at random find most solutions far sooner
	// than one long run, which can get lost in a hopeless corner. A run
	// which finishes inside its limit has covered everything, so proves
	// there's nothing there.
	let restarts_until = start + limits.time.mul_f64(RESTART_SHARE);
	let mut rng = fastrand::Rng::with_seed(0x5eed);
	let mut luby = Luby::default();
	while found.is_none()
		&& !futures.is_empty()
		&& remaining != 0
		&& Instant::now() < restarts_until
	{
		let limit = RESTART_BASE * luby.next();
		let mut proven = Vec::new();
		for &apart in &futures {
			s.apart = apart;
			s.rng = Some(rng.fork());
			s.run_nodes = 0;
			s.run_limit = limit;
			s.exhausted = true;
			found = s.recurse(remaining, g);
			if found.is_some() {
				break;
			}
			if s.exhausted {
				proven.push(apart);
			}
		}
		futures.retain(|f| !proven.contains(f));
	}
	s.rng = None;
	s.run_limit = u64::MAX;
	s.exhausted = true;

	for &apart in &futures {
		if found.is_some() {
			break;
		}
		s.apart = apart;
		(found, exhausted) = if limits.workers <= 1 || remaining == 0 {
			let found = s.recurse(remaining, g);
			(found, s.exhausted)
		} else {
			run_parallel(&mut s, remaining, g, limits.workers)
		};
		if found.is_some() || !exhausted {
			break;
		}
	}
	let nodes = ctl.nodes.load(Ordering::Relaxed);
	let elapsed = ctl.start.elapsed();
	let (outcome, note) = match found {
		Some(layout) => (Outcome::Sat(Box::new(layout)), String::new()),
		None if exhausted => (
			Outcome::Unsat,
			"Search space fully explored: no completion exists.".into(),
		),
		None => (
			Outcome::Unknown,
			"The node or time budget ran out before the search space was fully explored.".into(),
		),
	};
	SearchResult {
		outcome,
		nodes,
		elapsed,
		note,
	}
}

/// Split the search at the root, sharing the root's candidates between
/// threads. Returns (layout found, whether every branch was exhausted).
fn run_parallel(s: &mut Search, remaining: u64, g: Graphs, workers: usize) -> (Option<Grid>, bool) {
	let frontier = pointed_at(s.grid.conns(), g.entry, remaining);
	if frontier == 0 {
		return (None, true);
	}
	let picked = s.pick(frontier, remaining, &g);
	s.ctl.nodes.fetch_add(1, Ordering::Relaxed);
	let Some((pos, mut dom)) = picked else {
		return (None, true);
	};
	s.order_values(pos, &mut dom, g.entry);
	let rest = remaining & !pos.bit();
	let next = AtomicUsize::new(0);
	let found = Mutex::new(None);
	let exhausted = AtomicBool::new(true);
	std::thread::scope(|scope| {
		for _ in 0..workers.min(dom.len) {
			let mut w = s.clone();
			let (next, found, exhausted, dom) = (&next, &found, &exhausted, &dom);
			scope.spawn(move || {
				loop {
					let i = next.fetch_add(1, Ordering::Relaxed);
					if i >= dom.len || w.deadline_hit() {
						break;
					}
					if let Some(layout) = w.expand(pos, dom.items[i], rest, &g) {
						w.ctl.stop.store(true, Ordering::Relaxed);
						found.lock().unwrap().get_or_insert(layout);
						break;
					}
				}
				if !w.exhausted {
					exhausted.store(false, Ordering::Relaxed);
				}
			});
		}
	});
	let found = found.into_inner().unwrap();
	let exhausted = found.is_none() && exhausted.load(Ordering::Relaxed);
	(found, exhausted)
}

/// What `verify` found: the search result, and for a solution, a plan with
/// real piece identities.
pub struct Verification {
	pub result: SearchResult,
	pub plan: Option<Plan>,
}

/// Search for a completion of `grid` and, if there is one, plan it from
/// `player`.
pub fn verify(grid: &Grid, player: Player, limits: Limits) -> Verification {
	let mut result = search(grid, limits);
	let plan = match &result.outcome {
		Outcome::Sat(layout) => plan::make_plan(grid, player, layout, plan::DEFAULT_TRIES, 0),
		_ => None,
	};
	if plan.is_none() && matches!(result.outcome, Outcome::Sat(_)) {
		result.note = "There's a way to fill the grid, but no plan found could walk to every \
			placement: rot's open sides get in the way. Check them with 'rot'."
			.into();
	}
	Verification { result, plan }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn luby() {
		let mut l = Luby::default();
		let got: Vec<u64> = (0..15).map(|_| l.next()).collect();
		assert_eq!(got, [1, 1, 2, 1, 1, 2, 4, 1, 1, 2, 1, 1, 2, 4, 8]);
	}

	#[test]
	fn black_squares() {
		assert_eq!(BLACK.count_ones(), 23);
		assert!(BLACK & Pos::new(0, 1).bit() != 0);
	}

	#[test]
	fn degree_range() {
		// Two corners and an interior cell, with one of each degree left.
		let cells = Pos::new(0, 1).bit() | Pos::new(4, 1).bit() | Pos::new(2, 5).bit();
		assert_eq!(black_degree_range(cells, 3, [0, 1, 1, 1, 1]), (6, 7));
	}

	#[test]
	fn profile_codes_round_trip() {
		for code in 0..PROFILE_CODES as u16 {
			let p = Profile::decode(code);
			assert_eq!(p.code(), code);
		}
	}

	#[test]
	fn min_cost_example() {
		// An interior cell with one entry-graph neighbor pointing at it from
		// the south: a D pointing south costs nothing.
		let p = Profile {
			ent: Dirs::of(&[Dir::S]),
			..Profile::default()
		};
		let pos = Pos::new(2, 5);
		let all = 0b11111;
		assert_eq!(
			tables().min_cost[min_cost_index(false, pos.allowed_dirs(), all, p.code())],
			0
		);
		// Only X left: three new stubs pointing at empty cells don't count,
		// so still nothing.
		assert_eq!(
			tables().min_cost
				[min_cost_index(false, pos.allowed_dirs(), CellType::X.bit(), p.code())],
			0
		);
	}
}
