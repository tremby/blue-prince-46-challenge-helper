//! Placement-order rules, shared by the live state, the checks, the search,
//! and the planner.
//!
//! The grid grows outwards from the entries. A piece is placed from a
//! reachable cell with a dangling connection pointing at the empty cell, and
//! must connect back to it. Some pieces have extra rules judged at placement
//! time (relative to the cell placed from), or need other pieces placed
//! first.
//!
//! Everything works on a [`Grid`], so it applies equally to the live state,
//! hypothetical grids, and the search. Placeholder occupants have no rules
//! of their own.

use crate::geom::{ALL, CellType, Dir, Dirs, NCELLS, Pos, iter_bits, shift};
use crate::grid::{Cell, ENT_POS, ENTRIES, FOU_POS, Grid, Occupant};
use crate::pieces::{
	self, BAL, BOI, FOU, GAL, GAR, LOK, MIR, PMP, POL, PieceId, RM8, SAU, SPR, UTI,
};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt;
use std::ops::ControlFlow;

/// Pieces which must already be in the grid before the given piece is placed.
pub fn prerequisites(p: PieceId) -> &'static [PieceId] {
	match p {
		RM8 => &[GAL],
		LOK | PMP | SAU => &[POL],
		_ => &[],
	}
}

/// Pieces whose identity matters to a hard rule. The search keeps track of
/// exactly where these are; every other pool piece is interchangeable with
/// the others of its type as far as hard rules go, and is assigned
/// afterwards to suit the soft preferences.
pub const HARD_RULE_PIECES: [PieceId; 10] = [BOI, GAL, GAR, LOK, MIR, PMP, POL, RM8, SAU, UTI];

/// Pieces with a rule on the side they're placed from (see
/// [`source_side_ok`]).
pub const SOURCE_SIDE_PIECES: [PieceId; 5] = [BOI, PMP, RM8, SAU, UTI];

/// Orientation rules which don't depend on placement order: the piece's own
/// rule, and at least one side it could be placed from.
pub fn orientation_ok(p: PieceId, pos: Pos, dirs: Dirs) -> bool {
	let own = match p {
		GAR => dirs == Dirs::of(&[Dir::E]) || dirs == Dirs::of(&[Dir::S]),
		_ => true,
	};
	own && dirs.iter().any(|back| source_side_ok(p, pos, dirs, back))
}

/// Is `pos` one of the cells beside `ent` or `ant` (B1, D1, B9, D9)?
fn beside_end(pos: Pos) -> bool {
	matches!(pos.col(), 1 | 3) && matches!(pos.row(), 1 | 9)
}

/// Placement-time orientation rules, judged relative to the side `back` of
/// the new piece at `pos` which connects back to the cell it's placed from.
pub fn source_side_ok(p: PieceId, pos: Pos, dirs: Dirs, back: Dir) -> bool {
	match p {
		// Walking in from the source and turning right, the other connection
		// is ahead.
		RM8 => dirs == Dirs::of(&[back, back.opposite().cw()]),
		// The connection immediately counter-clockwise of the gap may not be
		// the one connecting back. In columns A and E, it also can't be
		// placed from the column inside.
		BOI => match Dirs::ALL.minus(dirs).single() {
			Some(gap) => {
				back != gap.ccw()
					&& !(pos.col() == 0 && back == Dir::E)
					&& !(pos.col() == 4 && back == Dir::W)
			}
			None => false,
		},
		// Beside ent or ant, uti is only placed from the side, pmp in row 1
		// only from above, and sau in row 9 only from below.
		UTI => !beside_end(pos) || matches!(back, Dir::E | Dir::W),
		PMP => !(beside_end(pos) && pos.row() == 1) || back == Dir::N,
		SAU => !(beside_end(pos) && pos.row() == 9) || back == Dir::S,
		_ => true,
	}
}

/// Rules on a piece at a position and orientation, ignoring order.
pub fn static_ok(occ: Occupant, pos: Pos, dirs: Dirs) -> bool {
	match occ {
		Occupant::Any(_) => true,
		Occupant::Piece(p) => pieces::position_ok(p, pos) && orientation_ok(p, pos, dirs),
	}
}

/// Structural types with at least one orientation at `pos`, as a bitmask
/// by [`CellType::bit`].
pub fn legal_types_at(pos: Pos) -> u8 {
	CellType::ALL
		.into_iter()
		.filter(|t| t.orientations(pos.allowed_dirs()).next().is_some())
		.fold(0, |acc, t| acc | t.bit())
}

// ---- walking over complete connections ---------------------------------------

/// Complete connections, as bitboards: `n` holds the cells whose north
/// connection is complete, `e` those whose east one is.
#[derive(Clone, Copy, Debug)]
pub struct Links {
	pub n: u64,
	pub e: u64,
}

impl Links {
	pub fn from_conns(conn: [u64; 4]) -> Links {
		Links {
			n: conn[Dir::N.index()] & shift(conn[Dir::S.index()], Dir::S),
			e: conn[Dir::E.index()] & shift(conn[Dir::W.index()], Dir::W),
		}
	}

	pub fn of(grid: &Grid, active: u64) -> Links {
		Links::from_conns(effective_conns(grid, active))
	}

	/// Cells one complete connection away from some cell in `set`.
	#[inline]
	pub fn step(self, set: u64) -> u64 {
		shift(set & self.n, Dir::N)
			| (shift(set, Dir::S) & self.n)
			| shift(set & self.e, Dir::E)
			| (shift(set, Dir::W) & self.e)
	}

	/// Everything walkable from `seed` without leaving `within`.
	#[inline]
	pub fn flood(self, seed: u64, within: u64) -> u64 {
		let mut set = seed & within;
		loop {
			let next = (set | self.step(set)) & within;
			if next == set {
				return set;
			}
			set = next;
		}
	}

	pub fn edge_count(self) -> u32 {
		self.n.count_ones() + self.e.count_ones()
	}
}

/// Connection bitboards counting an activated mir as having all four.
pub fn effective_conns(grid: &Grid, active: u64) -> [u64; 4] {
	let mut conn = grid.conns();
	for c in &mut conn {
		*c |= active;
	}
	conn
}

pub fn effective_dirs(grid: &Grid, pos: Pos, active: u64) -> Dirs {
	if active & pos.bit() != 0 {
		Dirs::ALL
	} else {
		grid.dirs(pos)
	}
}

/// Cells with a complete connection to `pos`.
pub fn walk_neighbors(grid: &Grid, pos: Pos, active: u64) -> impl Iterator<Item = Pos> + '_ {
	effective_dirs(grid, pos, active)
		.iter()
		.filter_map(move |d| {
			let nb = pos.neighbor(d)?;
			(grid.is_filled(nb) && effective_dirs(grid, nb, active).contains(d.opposite()))
				.then_some(nb)
		})
}

/// Empty cells which some cell in `set` has a connection pointing at.
pub fn pointed_at(conn: [u64; 4], set: u64, empty: u64) -> u64 {
	Dir::ALL
		.into_iter()
		.fold(0, |acc, d| acc | shift(set & conn[d.index()], d))
		& empty
}

// ---- mir ---------------------------------------------------------------------

/// For mir with its one connection on side `base`: the opposite side, and
/// the two other sides.
pub fn mir_sides(base: Dir) -> (Dir, [Dir; 2]) {
	(base.opposite(), [base.cw(), base.ccw()])
}

/// If mir at `pos` is activated given the reachable cells, the sides it
/// was accessed through (opposite, other side). Activation needs reachable
/// cells with dangling connections pointing at its opposite side and at one
/// of its two other sides.
pub fn mir_activation_sides(grid: &Grid, pos: Pos, reachable: u64) -> Option<(Dir, Dir)> {
	let base = grid.dirs(pos).single()?;
	let (opp, others) = mir_sides(base);
	let accessed = |side: Dir| {
		pos.neighbor(side)
			.is_some_and(|nb| reachable & nb.bit() != 0 && grid.points_at(nb, pos))
	};
	if !accessed(opp) {
		return None;
	}
	others.into_iter().find(|&s| accessed(s)).map(|s| (opp, s))
}

/// Reachable cells, and activated mirs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Reach {
	pub reachable: u64,
	pub active: u64,
}

impl Reach {
	pub fn contains(&self, pos: Pos) -> bool {
		self.reachable & pos.bit() != 0
	}
}

/// What's reachable from the entries. mir activation only ever adds
/// connections, so this iterates to a fixed point.
pub fn reach(grid: &Grid) -> Reach {
	let mir = grid.find(MIR);
	let mut active = 0;
	loop {
		let reachable = Links::of(grid, active).flood(ENTRIES & grid.filled(), ALL);
		let now = match mir {
			Some(p)
				if reachable & p.bit() != 0
					&& mir_activation_sides(grid, p, reachable).is_some() =>
			{
				p.bit()
			}
			_ => 0,
		};
		if now == active {
			return Reach { reachable, active };
		}
		active = now;
	}
}

// ---- single placements -------------------------------------------------------

/// A reason a placement is illegal.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Problem {
	Filled(Pos),
	OffGrid(Dirs),
	WrongType(PieceId, Dirs),
	Position(PieceId, Pos),
	Orientation(PieceId, Pos, Dirs),
	Prerequisites(PieceId, Vec<PieceId>),
	NoSource,
	NotAdjacent {
		source: Pos,
		pos: Pos,
	},
	SourceUnreachable(Pos),
	MirInactive(Pos),
	NoConnection {
		source: Pos,
		pos: Pos,
	},
	MustConnectBack {
		source: Pos,
		back: Dir,
	},
	Rm8Turn {
		source: Pos,
		right: Dir,
	},
	SourceSide {
		piece: PieceId,
		source: Pos,
		back: Dir,
	},
}

impl fmt::Display for Problem {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		match self {
			Problem::Filled(p) => write!(f, "{p} is already filled"),
			Problem::OffGrid(d) => write!(f, "{d} would point off the grid"),
			Problem::WrongType(p, d) => {
				let t = d.cell_type().map_or("?".into(), |t| t.to_string());
				write!(f, "{p} is a {} cell, not {t}", p.ctype())
			}
			Problem::Position(p, pos) => write!(f, "{p} is not allowed at {pos}"),
			Problem::Orientation(p, pos, d) => write!(f, "{p} may not be oriented {d} at {pos}"),
			Problem::Prerequisites(p, missing) => {
				let names: Vec<_> = missing.iter().map(|m| m.short()).collect();
				write!(
					f,
					"{p} can only be placed once {} is in the grid",
					names.join(", ")
				)
			}
			Problem::NoSource => write!(f, "no source cell to place from"),
			Problem::NotAdjacent { source, pos } => write!(f, "{source} is not adjacent to {pos}"),
			Problem::SourceUnreachable(s) => {
				write!(f, "{s} is not reachable yet, so it can't be placed from")
			}
			Problem::MirInactive(s) => write!(
				f,
				"mir at {s} isn't activated, so it can't be placed from (except through its own connection)"
			),
			Problem::NoConnection { source, pos } => {
				write!(f, "{source} has no connection pointing at {pos}")
			}
			Problem::MustConnectBack { source, back } => {
				write!(
					f,
					"the piece must connect back to {source} (needs {})",
					back.letter()
				)
			}
			Problem::Rm8Turn { source, right } => write!(
				f,
				"rm8 placed from {source} must have its other connection to the right ({})",
				right.letter()
			),
			Problem::SourceSide {
				piece,
				source,
				back,
			} => write!(
				f,
				"{piece} may not be placed from {source} in this orientation (its {} connection can't be the one used)",
				back.letter()
			),
		}
	}
}

/// Run the placement checks, feeding each problem to `sink`, which can stop
/// early.
fn check_placement(
	grid: &Grid,
	reach: &Reach,
	pos: Pos,
	dirs: Dirs,
	occ: Occupant,
	source: Option<Pos>,
	sink: &mut impl FnMut(Problem) -> ControlFlow<()>,
) -> ControlFlow<()> {
	if grid.is_filled(pos) {
		sink(Problem::Filled(pos))?;
	}
	let off = dirs.minus(pos.allowed_dirs());
	if !off.is_empty() {
		return sink(Problem::OffGrid(off));
	}
	if let Occupant::Piece(p) = occ {
		if dirs.cell_type() != Some(p.ctype()) {
			return sink(Problem::WrongType(p, dirs));
		}
		if !pieces::position_ok(p, pos) {
			sink(Problem::Position(p, pos))?;
		}
		if !orientation_ok(p, pos, dirs) {
			sink(Problem::Orientation(p, pos, dirs))?;
		}
		let missing: Vec<_> = prerequisites(p)
			.iter()
			.copied()
			.filter(|&q| !grid.has(q))
			.collect();
		if !missing.is_empty() {
			sink(Problem::Prerequisites(p, missing))?;
		}
	}
	let Some(source) = source else {
		return sink(Problem::NoSource);
	};
	let Some(back) = pos.direction_to(source) else {
		return sink(Problem::NotAdjacent { source, pos });
	};
	if !reach.contains(source) {
		return sink(Problem::SourceUnreachable(source));
	}
	if !effective_dirs(grid, source, reach.active).contains(back.opposite()) {
		if grid.get(source).is_some_and(|c| c.occ.is(MIR)) {
			sink(Problem::MirInactive(source))?;
		} else {
			sink(Problem::NoConnection { source, pos })?;
		}
	}
	if !dirs.contains(back) {
		sink(Problem::MustConnectBack { source, back })?;
	} else if let Occupant::Piece(p) = occ
		&& !source_side_ok(p, pos, dirs, back)
	{
		if p == RM8 {
			sink(Problem::Rm8Turn {
				source,
				right: back.opposite().cw(),
			})?;
		} else {
			sink(Problem::SourceSide {
				piece: p,
				source,
				back,
			})?;
		}
	}
	ControlFlow::Continue(())
}

/// Why placing `occ` at `pos` with `dirs`, from `source`, would be illegal
/// right now. Empty if it's legal.
pub fn placement_problems(
	grid: &Grid,
	reach: &Reach,
	pos: Pos,
	dirs: Dirs,
	occ: Occupant,
	source: Option<Pos>,
) -> Vec<Problem> {
	let mut out = Vec::new();
	let _ = check_placement(grid, reach, pos, dirs, occ, source, &mut |p| {
		out.push(p);
		ControlFlow::Continue(())
	});
	out
}

pub fn placement_ok(
	grid: &Grid,
	reach: &Reach,
	pos: Pos,
	dirs: Dirs,
	occ: Occupant,
	source: Pos,
) -> bool {
	check_placement(grid, reach, pos, dirs, occ, Some(source), &mut |_| {
		ControlFlow::Break(())
	})
	.is_continue()
}

/// Every cell `occ` could legally be placed from at `pos` with `dirs`.
pub fn legal_sources(grid: &Grid, reach: &Reach, pos: Pos, dirs: Dirs, occ: Occupant) -> Vec<Pos> {
	Dir::ALL
		.into_iter()
		.filter_map(|d| pos.neighbor(d))
		.filter(|&src| placement_ok(grid, reach, pos, dirs, occ, src))
		.collect()
}

// ---- whole-layout ordering ---------------------------------------------------

#[derive(Clone, Debug)]
pub struct OrderResult {
	/// (position, source) in a legal placement order.
	pub order: Vec<(Pos, Pos)>,
	/// Cells which could never be placed; empty if fully ordered.
	pub stuck: u64,
}

impl OrderResult {
	pub fn ok(&self) -> bool {
		self.stuck == 0
	}
}

/// Find a legal placement order for the non-fixed cells of a layout.
///
/// `layout` holds every cell to place, plus the fixed ones; `already` is the
/// set of cells already placed (their sources aren't re-checked). Pieces are
/// placed greedily, which is complete: placing a cell never makes another
/// unplaceable, since every rule only gets easier to satisfy as the grid
/// fills up.
pub fn find_order(layout: &Grid, already: u64) -> OrderResult {
	let mut grid = layout.subset(already);
	let mut todo = layout.filled() & !grid.filled();
	let mut order = Vec::with_capacity(todo.count_ones() as usize);
	loop {
		let mut progress = false;
		let mut r = reach(&grid);
		for pos in iter_bits(todo) {
			let cell = *layout.get(pos).unwrap();
			let src = Dir::ALL
				.into_iter()
				.filter_map(|d| pos.neighbor(d))
				.find(|&s| placement_ok(&grid, &r, pos, cell.dirs, cell.occ, s));
			if let Some(src) = src {
				grid.set(
					pos,
					Cell {
						from: Some(src),
						..cell
					},
				);
				todo &= !pos.bit();
				order.push((pos, src));
				r = reach(&grid);
				progress = true;
			}
		}
		if todo == 0 || !progress {
			return OrderResult { order, stuck: todo };
		}
	}
}

/// Hard-rule problems with a complete layout: static rules, and whether a
/// legal placement order exists at all.
pub fn layout_problems(layout: &Grid) -> Vec<String> {
	let mut out: Vec<String> = layout
		.iter()
		.filter(|(pos, c)| !c.is_fixed() && !static_ok(c.occ, *pos, c.dirs))
		.map(|(pos, c)| format!("{} at {pos} breaks its position/orientation rule", c.occ))
		.collect();
	if !out.is_empty() {
		return out;
	}
	let res = find_order(layout, 0);
	if !res.ok() {
		let cells: Vec<_> = iter_bits(res.stuck).map(|p| p.to_string()).collect();
		out.push(format!(
			"no legal placement order reaches {}",
			cells.join(", ")
		));
	}
	out
}

// ---- walking and steps -------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Elevator {
	Up,
	Down,
}

impl fmt::Display for Elevator {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		f.write_str(match self {
			Elevator::Up => "up",
			Elevator::Down => "down",
		})
	}
}

pub const STARTING_STEPS: i32 = 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Player {
	pub pos: Pos,
	pub steps: i32,
	pub elevator: Elevator,
	pub bal_entries: u32,
	/// The sides rot can be walked into through, as far as known: its L, or
	/// just the side it was placed from if the other is unknown. Empty if
	/// rot isn't placed. Changed by walking out of rot (see [`Routes`]).
	pub rot: Dirs,
	/// Whether spr has been walked into, and so its bonus taken.
	pub spr_entered: bool,
	/// Whether gal has been walked into, and so key 8 (needed to place rm8,
	/// and nothing else) taken.
	pub key8: bool,
}

impl Player {
	/// Walk `route` on `grid`: spend the steps, and pick up spr's bonus on
	/// first walking into it, as many steps as there are filled cells
	/// (fixed ones and spr itself included). Returns the bonus. Walking into
	/// gal takes key 8.
	///
	/// Running out of steps ends the game, except on the step into spr,
	/// which may take them to 0. So there's no bonus if the walk runs out
	/// on the way to spr, nor key 8 if it runs out by gal: the player never
	/// gets there.
	pub fn walk(&mut self, grid: &Grid, route: &Route) -> u32 {
		let start = self.steps;
		let reaches_gal = grid
			.find(GAL)
			.and_then(|gal| (1..route.path.len()).find(|&i| route.path[i].0 == gal));
		if reaches_gal.is_some_and(|i| start - route.steps_at[i] as i32 >= 1) {
			self.key8 = true;
		}
		self.pos = route.path.last().map_or(self.pos, |&(p, _)| p);
		self.steps -= route.steps as i32;
		self.bal_entries += route.bal_entries;
		self.elevator = route.elevator;
		self.rot = route.rot;
		let reaches_spr = grid
			.find(SPR)
			.and_then(|spr| (1..route.path.len()).find(|&i| route.path[i].0 == spr));
		let survives = |i: usize| {
			start - route.steps_at[i] as i32 >= 0 && start - route.steps_at[i - 1] as i32 >= 1
		};
		if !self.spr_entered && reaches_spr.is_some_and(survives) {
			self.spr_entered = true;
			let bonus = grid.len() as u32;
			self.steps += bonus as i32;
			bonus
		} else {
			0
		}
	}
}

impl Default for Player {
	fn default() -> Player {
		Player {
			pos: ENT_POS,
			steps: STARTING_STEPS,
			elevator: Elevator::Up,
			bal_entries: 0,
			rot: Dirs::NONE,
			spr_entered: false,
			key8: false,
		}
	}
}

/// The Ls rot can be left in after walking out through `exit`, the
/// preferred one first: also open towards `entered`, the side the walk came
/// in through, if that's next to `exit`, so the way back stays open.
pub fn rot_exits(exit: Dir, entered: Option<Dir>) -> [Dirs; 2] {
	let a = Dirs::of(&[exit, exit.cw()]);
	let b = Dirs::of(&[exit, exit.ccw()]);
	if entered == Some(exit.ccw()) {
		[b, a]
	} else {
		[a, b]
	}
}

/// A fast-travel link between the pieces' positions. Links involving gar
/// only exist once both gar and uti are placed.
struct FastLink {
	from: PieceId,
	to: PieceId,
	cost: u32,
	needs_up: bool,
	after: Option<Elevator>,
}

const FAST_TRAVEL: [FastLink; 6] = {
	use pieces::ENT;
	[
		FastLink {
			from: FOU,
			to: ENT,
			cost: 4,
			needs_up: true,
			after: Some(Elevator::Down),
		},
		FastLink {
			from: ENT,
			to: FOU,
			cost: 3,
			needs_up: false,
			after: Some(Elevator::Up),
		},
		FastLink {
			from: GAR,
			to: ENT,
			cost: 3,
			needs_up: false,
			after: None,
		},
		FastLink {
			from: ENT,
			to: GAR,
			cost: 3,
			needs_up: false,
			after: None,
		},
		FastLink {
			from: GAR,
			to: FOU,
			cost: 4,
			needs_up: false,
			after: Some(Elevator::Up),
		},
		FastLink {
			from: FOU,
			to: GAR,
			cost: 5,
			needs_up: true,
			after: Some(Elevator::Down),
		},
	]
};

/// Entering bal has a large cost which isn't measured in steps. Routes
/// count it as this many steps when choosing a path, so they avoid it unless
/// a detour would be very long; real entries are counted separately.
pub const BAL_ENTRY_WEIGHT: u32 = 30;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hop {
	Start,
	Walk,
	Fast,
}

#[derive(Clone, Debug)]
pub struct Route {
	/// Steps plus [`BAL_ENTRY_WEIGHT`] per entry into bal.
	pub weight: u32,
	pub steps: u32,
	pub bal_entries: u32,
	pub path: Vec<(Pos, Hop)>,
	/// Steps spent on reaching each position in `path`.
	pub steps_at: Vec<u32>,
	pub elevator: Elevator,
	/// rot's open sides afterwards.
	pub rot: Dirs,
}

#[derive(Clone, Copy)]
struct RouteNode {
	weight: u32,
	steps: u32,
	bals: u32,
	/// 1 if the walk left rot in its less preferred L; for breaking ties.
	worse_rot: u8,
	prev: Option<(usize, Hop)>,
}

/// Cheapest walks from one place to everywhere reachable, by (position,
/// elevator, rot's open sides) state.
///
/// rot can only be walked into through an open side. Inside, the player
/// can turn it freely, so they can leave (or place from) any side, leaving
/// it open towards that side and one next to it.
pub struct Routes {
	nodes: Vec<Option<RouteNode>>,
	start: usize,
}

fn state_index(pos: Pos, elev: Elevator, rot: Dirs) -> usize {
	(pos.index() * 2 + elev as usize) * 16 + rot.bits() as usize
}

fn state_of(i: usize) -> (Pos, Elevator, Dirs) {
	let elev = if (i / 16).is_multiple_of(2) {
		Elevator::Up
	} else {
		Elevator::Down
	};
	(
		Pos::from_index(i / 32),
		elev,
		Dirs::from_bits((i % 16) as u8),
	)
}

impl Routes {
	/// Cheapest walks from `start` with the elevator `elevator` and rot open
	/// on the sides `rot`.
	pub fn new(grid: &Grid, reach: &Reach, start: Pos, elevator: Elevator, rot: Dirs) -> Routes {
		let place = |p: PieceId| grid.find(p).filter(|&q| reach.contains(q));
		let gar_links = grid.has(GAR) && grid.has(UTI);
		let links: Vec<_> = FAST_TRAVEL
			.iter()
			.filter(|l| gar_links || (l.from != GAR && l.to != GAR))
			.filter_map(|l| Some((place(l.from)?, place(l.to)?, l)))
			.collect();
		let bal = grid.find(BAL);
		// rot is the only X, and may be a placeholder in a plan.
		let rot_pos = grid
			.iter()
			.find(|(_, c)| c.dirs == Dirs::ALL)
			.map(|(p, _)| p);
		let mut nodes = vec![None; NCELLS * 2 * 16];
		let s = state_index(start, elevator, rot);
		nodes[s] = Some(RouteNode {
			weight: 0,
			steps: 0,
			bals: 0,
			worse_rot: 0,
			prev: None,
		});
		let mut heap = BinaryHeap::new();
		heap.push(Reverse((0u32, 0u32, 0u32, s)));
		while let Some(Reverse((w, steps, bals, cur))) = heap.pop() {
			let here = nodes[cur].unwrap();
			if here.weight < w {
				continue;
			}
			let (pos, elev, open) = state_of(cur);
			let mut relax =
				|nb: Pos, cost: u32, elev2: Elevator, open2: Dirs, worse: bool, how: Hop| {
					let entering = bal == Some(nb);
					let w2 = w + cost + if entering { BAL_ENTRY_WEIGHT } else { 0 };
					let key = state_index(nb, elev2, open2);
					if nodes[key].is_none_or(|n: RouteNode| w2 < n.weight) {
						let node = RouteNode {
							weight: w2,
							steps: steps + cost,
							bals: bals + entering as u32,
							worse_rot: here.worse_rot | worse as u8,
							prev: Some((cur, how)),
						};
						nodes[key] = Some(node);
						heap.push(Reverse((w2, node.steps, node.bals, key)));
					}
				};
			for nb in walk_neighbors(grid, pos, reach.active) {
				if !reach.contains(nb) {
					continue;
				}
				if Some(nb) == rot_pos {
					// Walking in: only through an open side.
					if open.contains(nb.direction_to(pos).unwrap()) {
						relax(nb, 1, elev, open, false, Hop::Walk);
					}
				} else if Some(pos) == rot_pos {
					// Walking out: turn it to face the way out first.
					let exit = pos.direction_to(nb).unwrap();
					let entered = here.prev.and_then(|(p, _)| pos.direction_to(state_of(p).0));
					let [best, other] = rot_exits(exit, entered);
					relax(nb, 1, elev, best, false, Hop::Walk);
					relax(nb, 1, elev, other, true, Hop::Walk);
				} else {
					relax(nb, 1, elev, open, false, Hop::Walk);
				}
			}
			for &(a, b, l) in &links {
				if a == pos && (!l.needs_up || elev == Elevator::Up) {
					relax(b, l.cost, l.after.unwrap_or(elev), open, false, Hop::Fast);
				}
			}
		}
		Routes { nodes, start: s }
	}

	/// The best end state at `dest`: cheapest, then leaving the elevator up
	/// (never worse), then leaving rot in its preferred L.
	fn best_state(&self, dest: Pos) -> Option<(usize, RouteNode)> {
		let first = state_index(dest, Elevator::Up, Dirs::NONE);
		(first..first + 32)
			.filter_map(|i| self.nodes[i].map(|n| (i, n)))
			.min_by_key(|&(i, n)| (n.weight, state_of(i).1 == Elevator::Down, n.worse_rot))
	}

	/// The cheapest route to `dest`; on a tie, the one leaving the elevator
	/// up, then the one leaving rot open the way the walk came.
	pub fn to(&self, dest: Pos) -> Option<Route> {
		let (end, node) = self.best_state(dest)?;
		let (_, elevator, rot) = state_of(end);
		let mut path = Vec::new();
		let mut steps_at = Vec::new();
		let mut cur = end;
		loop {
			let n = self.nodes[cur].unwrap();
			steps_at.push(n.steps);
			match n.prev {
				Some((prev, how)) => {
					path.push((state_of(cur).0, how));
					cur = prev;
				}
				None => {
					debug_assert_eq!(cur, self.start);
					path.push((state_of(cur).0, Hop::Start));
					break;
				}
			}
		}
		path.reverse();
		steps_at.reverse();
		Some(Route {
			weight: node.weight,
			steps: node.steps,
			bal_entries: node.bals,
			path,
			steps_at,
			elevator,
			rot,
		})
	}

	/// The weight of the cheapest route to `dest`, without building it.
	pub fn weight_to(&self, dest: Pos) -> Option<u32> {
		self.best_state(dest).map(|(_, n)| n.weight)
	}

	/// Every position some route reaches.
	pub fn reachable(&self) -> u64 {
		Pos::all()
			.filter(|&p| self.best_state(p).is_some())
			.fold(0, |acc, p| acc | p.bit())
	}
}

// ---- global connection budget --------------------------------------------------
//
// Counting connection ends: the 45 cells have 89 in total (1 X, 11 T with
// the fixed ones, 7 I, 12 L, 14 D). An activated mir acts as an X, adding 3.
// With E complete connections, S dangling ends (stubs), N = 45 cells, and k
// graphs (1 or 2, one per entry at most): S = ends - 2E, and loops
// L = E - N + k. So S + 2L = ends - 2N + 2k, which is 2k - 1 without mir
// activated, or 2k + 2 with it. On a partial grid, stubs and loops already
// confirmed can't go away again, except when mir activates (turning stubs
// pointing into it into complete connections).

pub const TOTAL_ENDS: u32 = 89;

/// The final value of stubs + 2 * loops: `joined` if the entries end up in
/// one graph, `mir_x` if mir ends up activated.
pub fn connection_cap(joined: bool, mir_x: bool) -> u32 {
	let k = if joined { 1 } else { 2 };
	2 * k - 1 + if mir_x { 3 } else { 0 }
}

/// Dangling ends between filled cells, given connection bitboards.
pub fn stub_count(filled: u64, conn: [u64; 4]) -> u32 {
	let n_pairs = filled & shift(filled, Dir::S);
	let e_pairs = filled & shift(filled, Dir::W);
	let n = n_pairs & (conn[Dir::N.index()] ^ shift(conn[Dir::S.index()], Dir::S));
	let e = e_pairs & (conn[Dir::E.index()] ^ shift(conn[Dir::W.index()], Dir::W));
	n.count_ones() + e.count_ones()
}

/// How many connected components `cells` falls into under `links`.
pub fn component_count(links: Links, cells: u64) -> u32 {
	let mut left = cells;
	let mut n = 0;
	while left != 0 {
		let comp = links.flood(left & left.wrapping_neg(), cells);
		left &= !comp;
		n += 1;
	}
	n
}

/// (complete connections, stubs, loops) among the filled cells.
pub fn count_stubs_and_loops(grid: &Grid, active: u64) -> (u32, u32, u32) {
	let conn = effective_conns(grid, active);
	let links = Links::from_conns(conn);
	let edges = links.edge_count();
	let stubs = stub_count(grid.filled(), conn);
	let loops = edges + component_count(links, grid.filled()) - grid.len() as u32;
	(edges, stubs, loops)
}

/// Could mir still end up activated? (True if it isn't placed yet.)
pub fn mir_activation_possible(grid: &Grid) -> bool {
	let Some(pos) = grid.find(MIR) else {
		return true;
	};
	let Some(base) = grid.dirs(pos).single() else {
		return false;
	};
	let (opp, others) = mir_sides(base);
	let could_point = |side: Dir| {
		pos.neighbor(side)
			.is_some_and(|nb| !grid.is_filled(nb) || grid.points_at(nb, pos))
	};
	could_point(opp) && others.into_iter().any(could_point)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Budget {
	pub stubs: u32,
	pub loops: u32,
	pub used: u32,
	pub cap: u32,
	pub joined: bool,
	pub mir_active: bool,
}

/// The connection budget for a (possibly partial) grid.
pub fn budget(grid: &Grid) -> Budget {
	let r = reach(grid);
	let (_, stubs, loops) = count_stubs_and_loops(grid, r.active);
	let joined = r.contains(ENT_POS) && r.contains(FOU_POS) && same_graph(grid, r.active);
	let mir_x = r.active != 0 || mir_activation_possible(grid);
	Budget {
		stubs,
		loops,
		used: stubs + 2 * loops,
		cap: connection_cap(joined, mir_x),
		joined,
		mir_active: r.active != 0,
	}
}

fn same_graph(grid: &Grid, active: u64) -> bool {
	Links::of(grid, active).flood(ENT_POS.bit(), grid.filled()) & FOU_POS.bit() != 0
}

// ---- counting room -------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TypeSlack {
	/// Empty cells where the type is geometrically legal.
	pub legal_cells: u32,
	/// Pool pieces of the type not yet placed.
	pub unplaced: u32,
}

impl TypeSlack {
	pub fn slack(&self) -> i32 {
		self.legal_cells as i32 - self.unplaced as i32
	}
}

/// For each type (by [`CellType::index`]), how much room is left. Every
/// remaining pool piece must go somewhere its type is legal, so negative
/// slack means it's already impossible.
pub fn type_slack(grid: &Grid) -> [TypeSlack; 5] {
	let mut out = [TypeSlack {
		legal_cells: 0,
		unplaced: 0,
	}; 5];
	for (t, s) in CellType::ALL.into_iter().zip(&mut out) {
		s.unplaced = pieces::POOL_TOTALS[t.index()] as u32;
	}
	for pos in Pos::all() {
		match grid.get(pos) {
			None => {
				let legal = legal_types_at(pos);
				for t in CellType::ALL {
					if legal & t.bit() != 0 {
						out[t.index()].legal_cells += 1;
					}
				}
			}
			Some(c) if !c.is_fixed() => {
				if let Some(t) = c.dirs.cell_type() {
					out[t.index()].unplaced -= 1;
				}
			}
			Some(_) => {}
		}
	}
	out
}

/// Empty cells where `p` could still go, by its type, position, and
/// orientation rules alone.
pub fn room_for(grid: &Grid, p: PieceId) -> Vec<Pos> {
	Pos::all()
		.filter(|&pos| {
			!grid.is_filled(pos)
				&& pieces::position_ok(p, pos)
				&& p.ctype()
					.orientations(pos.allowed_dirs())
					.any(|o| orientation_ok(p, pos, o))
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::pieces::*;

	fn d(s: &str) -> Dirs {
		Dirs::parse(s).unwrap()
	}

	fn c(s: &str) -> Pos {
		Pos::parse(s).unwrap()
	}

	#[test]
	fn rm8_turns_right() {
		// Entering from the east (heading west), right is north.
		assert!(source_side_ok(RM8, c("C8"), d("NE"), Dir::E));
		// Entering from the north (heading south), right is west, not east.
		assert!(!source_side_ok(RM8, c("C8"), d("NE"), Dir::N));
	}

	#[test]
	fn boi_forbidden_side() {
		assert!(source_side_ok(BOI, c("C5"), d("WSE"), Dir::S));
		assert!(source_side_ok(BOI, c("C5"), d("WSE"), Dir::E));
		assert!(!source_side_ok(BOI, c("C5"), d("WSE"), Dir::W));
		assert!(!source_side_ok(BOI, c("C5"), d("SEN"), Dir::S));
		assert!(!source_side_ok(BOI, c("C5"), d("ENW"), Dir::E));
		assert!(!source_side_ok(BOI, c("C5"), d("NWS"), Dir::N));
	}

	#[test]
	fn boi_not_from_inside_column() {
		// In column A the gap faces west, so the sealed side is south.
		assert!(source_side_ok(BOI, c("A5"), d("NES"), Dir::N));
		assert!(!source_side_ok(BOI, c("A5"), d("NES"), Dir::S));
		assert!(!source_side_ok(BOI, c("A5"), d("NES"), Dir::E));
		// In column E the gap faces east, so the sealed side is north.
		assert!(source_side_ok(BOI, c("E5"), d("NSW"), Dir::S));
		assert!(!source_side_ok(BOI, c("E5"), d("NSW"), Dir::N));
		assert!(!source_side_ok(BOI, c("E5"), d("NSW"), Dir::W));
		// Elsewhere, placing from the side opposite the gap is fine.
		assert!(source_side_ok(BOI, c("B5"), d("NES"), Dir::E));
	}

	#[test]
	fn beside_ent_and_ant() {
		for cell in ["B1", "D1", "B9", "D9"] {
			assert!(source_side_ok(UTI, c(cell), d("E"), Dir::E));
			assert!(source_side_ok(UTI, c(cell), d("W"), Dir::W));
		}
		assert!(!orientation_ok(UTI, c("B1"), d("N")));
		assert!(!orientation_ok(UTI, c("D9"), d("S")));
		assert!(orientation_ok(UTI, c("A1"), d("N")));
		assert!(orientation_ok(UTI, c("C5"), d("S")));

		assert!(source_side_ok(PMP, c("B1"), d("NE"), Dir::N));
		assert!(!source_side_ok(PMP, c("B1"), d("NE"), Dir::E));
		assert!(!source_side_ok(PMP, c("D1"), d("NW"), Dir::W));
		assert!(source_side_ok(PMP, c("B9"), d("SE"), Dir::E));

		assert!(orientation_ok(SAU, c("B9"), d("S")));
		assert!(!orientation_ok(SAU, c("D9"), d("E")));
		assert!(orientation_ok(SAU, c("B1"), d("E")));
		assert!(orientation_ok(SAU, c("B1"), d("N")));
	}

	#[test]
	fn caps() {
		assert_eq!(connection_cap(true, false), 1);
		assert_eq!(connection_cap(false, false), 3);
		assert_eq!(connection_cap(true, true), 4);
		assert_eq!(connection_cap(false, true), 6);
	}

	#[test]
	fn initial_budget() {
		let g = Grid::new();
		let b = budget(&g);
		assert_eq!((b.stubs, b.loops, b.joined), (0, 0, false));
		let r = reach(&g);
		assert_eq!(r.reachable, ENTRIES);
	}

	#[test]
	fn routes_fast_travel() {
		let mut g = Grid::new();
		g.set(c("C2"), Cell::new(d("NS"), Occupant::Piece(GAL)));
		let r = reach(&g);
		let routes = Routes::new(&g, &r, c("C2"), Elevator::Up, Dirs::NONE);
		let route = routes.to(c("B8")).unwrap();
		assert_eq!(route.steps, 4);
		assert_eq!(route.elevator, Elevator::Up);
		let from_fou = Routes::new(&g, &r, c("B8"), Elevator::Down, Dirs::NONE);
		assert!(from_fou.to(c("C1")).is_none());
	}
}
