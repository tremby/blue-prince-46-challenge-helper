//! Turn a solved layout into a concrete plan: the order to place the
//! remaining cells in, the cell to place each from, how the player walks
//! between them, and what that costs in steps.
//!
//! Pieces have priorities (see [`priority`]): how many extra steps a plan
//! will walk to place one sooner, or (if negative) later.
//!
//! The layout may hold placeholders for pieces which are interchangeable as
//! far as hard rules go. Their identities are chosen here, from the plan, to
//! suit the soft preferences:
//!
//! - bal goes to an I cell the plan never walks into, if there is one (or
//!   else the one entered least, and latest);
//! - frz goes to the D cell with the shortest walk from sau, ties going to
//!   the later-placed one;
//! - the rest go by priority, the earliest-placed cells of each type to the
//!   highest-priority pieces (so obs, then lab, to the earliest L cells).
//!
//! Planning is greedy: at each point, among all placements currently legal,
//! walk to the cheapest one (bal entries counted as
//! [`rules::BAL_ENTRY_WEIGHT`] steps), less the priority of the piece (for a
//! placeholder, the highest of the pieces it could still become; scaled
//! down when steps are short, see [`PRIORITY_FULL_STEPS`]), and
//! holding mir back until nothing else can be placed. Several plans are
//! made this way, the later ones with random noise added to walking costs,
//! and the best kept (see [`plan_score`]). The result is sensible, not
//! necessarily step-optimal.

use crate::geom::{CellType, Dirs, Pos, iter_bits};
use crate::grid::{Cell, Grid, Occupant};
use crate::pieces::{
	BAL, BOI, CCK, CLO, FRZ, GAL, GAR, LAB, LOK, MIR, OBS, PAR, PMP, POL, PieceId, RM8, SAU, SPR,
	UTI,
};
use crate::rules::{self, Hop, Player, Routes};

/// How many extra steps a plan will walk to place a piece sooner, or (if
/// negative) later:
///
/// - obs, top, since it allows redraws;
/// - cck, for what it holds, and gar and rm8, for their tight rules;
/// - lab, early but less so than obs;
/// - uti (which makes gar more useful), spr, par, and clo (not blue), and
///   boi, pmp, and sau, which have constrained positions;
/// - pol and gal, a little, as prerequisites;
/// - frz late (it also goes near sau), and lok later (better once cnf
///   exists).
///
/// mir is held back until nothing else can be placed.
pub fn priority(p: PieceId) -> f64 {
	match p {
		OBS => 3.0,
		CCK | GAR | RM8 => 2.0,
		LAB => 1.5,
		UTI | SPR | PAR | CLO | BOI | PMP | SAU => 1.0,
		POL | GAL => 0.5,
		FRZ => -1.0,
		LOK => -2.0,
		_ => 0.0,
	}
}

/// Priorities count in full with at least this many steps left, and less
/// in proportion with fewer.
pub const PRIORITY_FULL_STEPS: f64 = 30.0;

/// For each type, the priorities of the pieces a placeholder of that type
/// could still become, highest first.
fn claims(grid: &Grid, layout: &Grid) -> [Vec<f64>; 5] {
	let mut out: [Vec<f64>; 5] = Default::default();
	for p in PieceId::pool().filter(|&p| !grid.has(p) && !layout.has(p)) {
		out[p.ctype().index()].push(priority(p));
	}
	for v in &mut out {
		v.sort_by(|a, b| b.total_cmp(a));
	}
	out
}

pub const DEFAULT_TRIES: usize = 200;

#[derive(Clone, Debug)]
pub struct PlanStep {
	pub pos: Pos,
	pub dirs: Dirs,
	pub occ: Occupant,
	pub source: Pos,
	/// Steps walked to reach the source.
	pub walk: u32,
	/// Entries into bal on that walk.
	pub bal_entries: u32,
	/// A cell to walk to first: spr, for its bonus.
	pub via: Option<Pos>,
	/// spr's bonus, if the walk picks it up.
	pub spr_bonus: u32,
	pub path: Vec<(Pos, Hop)>,
	/// Steps left after the walk.
	pub steps_left: i32,
	/// The priority the planner gave the placement (see [`priority`]).
	pub priority: f64,
}

#[derive(Clone, Debug)]
pub struct Plan {
	pub steps: Vec<PlanStep>,
	pub layout: Grid,
	pub final_player: Player,
	pub mir_note: Option<String>,
}

impl Plan {
	pub fn lowest_steps(&self) -> i32 {
		self.steps
			.iter()
			.map(|s| s.steps_left)
			.min()
			.unwrap_or(self.final_player.steps)
	}

	pub fn bal_entries(&self) -> u32 {
		self.steps.iter().map(|s| s.bal_entries).sum()
	}
}

type Sim = (Vec<PlanStep>, Player);

/// A walk to a source, perhaps by way of spr.
struct Walk {
	player: Player,
	steps: u32,
	bal_entries: u32,
	via: Option<Pos>,
	spr_bonus: u32,
	path: Vec<(Pos, Hop)>,
}

/// The walk to `src` by way of `via`, if there is one.
fn walk_via(
	grid: &Grid,
	reach: &rules::Reach,
	routes: &Routes,
	player: Player,
	via: Pos,
	src: Pos,
) -> Option<Walk> {
	let first = routes.to(via)?;
	let mut p = player;
	let bonus = p.walk(grid, &first);
	let second = Routes::new(grid, reach, via, p.elevator, p.rot).to(src)?;
	let bonus = bonus + p.walk(grid, &second);
	let mut path = first.path;
	path.extend_from_slice(&second.path[1..]);
	Some(Walk {
		player: p,
		steps: first.steps + second.steps,
		bal_entries: first.bal_entries + second.bal_entries,
		via: Some(via),
		spr_bonus: bonus,
		path,
	})
}

/// The walk to `src`, to place rm8 if `rm8`. spr's bonus grows as the grid
/// fills, so it's kept in reserve: if the walk would take steps below 1,
/// and spr is placed but its bonus not yet taken, the walk goes by way of
/// spr if that leaves more steps. Placing rm8 needs gal's key, so without
/// it, the walk goes by way of gal (if it doesn't pass through anyway).
fn walk_to(
	grid: &Grid,
	reach: &rules::Reach,
	routes: &Routes,
	player: Player,
	src: Pos,
	rm8: bool,
) -> Option<Walk> {
	let route = routes.to(src)?;
	let mut direct = player;
	let bonus = direct.walk(grid, &route);
	let plain = Walk {
		player: direct,
		steps: route.steps,
		bal_entries: route.bal_entries,
		via: None,
		spr_bonus: bonus,
		path: route.path,
	};
	if rm8 && !direct.gal_key {
		return walk_via(grid, reach, routes, player, grid.find(GAL)?, src)
			.filter(|w| w.player.gal_key);
	}
	let Some(spr) = grid.find(SPR) else {
		return Some(plain);
	};
	if direct.steps >= 1 || player.spr_entered || spr == src {
		return Some(plain);
	}
	match walk_via(grid, reach, routes, player, spr, src) {
		Some(detour) if detour.player.steps > direct.steps => Some(detour),
		_ => Some(plain),
	}
}

/// Greedy walk-and-place simulation, or `None` if it gets stuck (meaning
/// the layout has no legal order). With `noise`, up to that many random
/// extra steps are added to each option's cost, to explore other plans.
fn simulate(
	grid: &Grid,
	player: Player,
	layout: &Grid,
	todo: u64,
	weighting: f64,
	mut noise: Option<(&mut fastrand::Rng, f64)>,
) -> Option<Sim> {
	let mut grid = grid.clone();
	let mut player = player;
	let mut todo = todo;
	let mut claims = claims(&grid, layout);
	let mut steps = Vec::with_capacity(todo.count_ones() as usize);
	while todo != 0 {
		let reach = rules::reach(&grid);
		let routes = Routes::new(&grid, &reach, player.pos, player.elevator, player.rot);
		// Priorities buy less walking as steps run short.
		let scarcity = weighting * (player.steps.max(0) as f64 / PRIORITY_FULL_STEPS).min(1.0);
		// Without gal's key, rm8 is placed after a walk by way of gal.
		let gal_routes = if player.gal_key {
			None
		} else {
			grid.find(GAL).and_then(|gal| {
				let to_gal = routes.to(gal)?;
				let mut p = player;
				p.walk(&grid, &to_gal);
				let from_gal = Routes::new(&grid, &reach, gal, p.elevator, p.rot);
				Some((to_gal.weight, from_gal))
			})
		};
		let mut best: Option<((bool, f64, usize), Pos, Pos)> = None;
		for pos in iter_bits(todo) {
			let cell = layout.get(pos).unwrap();
			for src in rules::legal_sources(&grid, &reach, pos, cell.dirs, cell.occ) {
				let w = if cell.occ.is(RM8) && !player.gal_key {
					gal_routes
						.as_ref()
						.and_then(|(to_gal, from_gal)| Some(to_gal + from_gal.weight_to(src)?))
				} else {
					routes.weight_to(src)
				};
				let Some(w) = w else {
					continue;
				};
				let mut weight = w as f64;
				if let Some((rng, amount)) = noise.as_mut() {
					weight += rng.f64() * *amount;
				}
				weight -= scarcity
					* match cell.occ {
						Occupant::Piece(p) => priority(p),
						Occupant::Any(t) => claims[t.index()].first().copied().unwrap_or(0.0),
					};
				let key = (cell.occ.is(MIR), weight, pos.index());
				if best
					.as_ref()
					.is_none_or(|b| key.partial_cmp(&b.0) == Some(std::cmp::Ordering::Less))
				{
					best = Some((key, pos, src));
				}
			}
		}
		let (_, pos, src) = best?;
		let cell = *layout.get(pos).unwrap();
		steps.push(take_step(
			&mut grid,
			&mut player,
			&reach,
			&routes,
			pos,
			cell,
			src,
		)?);
		todo &= !pos.bit();
		steps.last_mut().unwrap().priority = match cell.occ {
			Occupant::Piece(p) => priority(p),
			Occupant::Any(t) if !claims[t.index()].is_empty() => claims[t.index()].remove(0),
			Occupant::Any(_) => 0.0,
		};
	}
	Some((steps, player))
}

/// Walk to `src` and place `cell` at `pos` from it.
fn take_step(
	grid: &mut Grid,
	player: &mut Player,
	reach: &rules::Reach,
	routes: &Routes,
	pos: Pos,
	cell: Cell,
	src: Pos,
) -> Option<PlanStep> {
	let walk = walk_to(grid, reach, routes, *player, src, cell.occ.is(RM8))?;
	*player = walk.player;
	grid.set(
		pos,
		Cell {
			from: Some(src),
			..cell
		},
	);
	if cell.dirs.cell_type() == Some(CellType::X) {
		// rot, the only X: its L faces the source, and the other side isn't
		// known until it's offered.
		player.rot = Dirs::of(&[pos.direction_to(src).unwrap()]);
	}
	Some(PlanStep {
		pos,
		dirs: cell.dirs,
		occ: cell.occ,
		source: src,
		walk: walk.steps,
		bal_entries: walk.bal_entries,
		via: walk.via,
		spr_bonus: walk.spr_bonus,
		path: walk.path,
		steps_left: player.steps,
		priority: match cell.occ {
			Occupant::Piece(p) => priority(p),
			Occupant::Any(_) => 0.0,
		},
	})
}

/// Make the same placements again, from the same sources, with `layout`'s
/// identities; so spr's bonus is counted where it's picked up, now that
/// it's known where spr is.
fn recost(grid: &Grid, player: Player, layout: &Grid, steps: &[PlanStep]) -> Option<Sim> {
	let mut grid = grid.clone();
	let mut player = player;
	let mut out = Vec::with_capacity(steps.len());
	for st in steps {
		let reach = rules::reach(&grid);
		let routes = Routes::new(&grid, &reach, player.pos, player.elevator, player.rot);
		let cell = *layout.get(st.pos).unwrap();
		out.push(take_step(
			&mut grid,
			&mut player,
			&reach,
			&routes,
			st.pos,
			cell,
			st.source,
		)?);
	}
	Some((out, player))
}

/// Up to `count` plans: the first two without noise, with priorities in
/// full and ignored; the rest with noise, and priorities counted in part,
/// in full, or not at all, so the best by [`plan_score`] doesn't pay for
/// priorities with steps it can't afford. Some may get stuck (if rot ends
/// up closed towards where it's needed), and are left out.
fn plans<'a>(
	grid: &'a Grid,
	player: Player,
	layout: &'a Grid,
	todo: u64,
	rng: &'a mut fastrand::Rng,
	count: usize,
) -> impl Iterator<Item = Sim> + 'a {
	(0..count).filter_map(move |i| {
		let amount = [1.0, 2.0, 4.0, 8.0][rng.usize(..4)];
		let weighting = match i {
			0 => 1.0,
			1 => 0.0,
			_ => [0.0, 0.25, 0.5, 1.0][rng.usize(..4)],
		};
		let noise = if i < 2 {
			None
		} else {
			Some((&mut *rng, amount))
		};
		simulate(grid, player, layout, todo, weighting, noise)
	})
}

/// How many times the plan's walks enter `pos`, and the first step at which
/// that happens.
fn walk_entries(steps: &[PlanStep], pos: Pos) -> (usize, Option<usize>) {
	let mut count = 0;
	let mut first = None;
	for (i, st) in steps.iter().enumerate() {
		for &(p, _) in &st.path[1..] {
			if p == pos {
				count += 1;
				first.get_or_insert(i);
			}
		}
	}
	(count, first)
}

/// Lower is better: first how far steps fall below 1 at the lowest, then
/// entries into bal, then how late high-priority pieces are placed (the sum
/// of each placement's priority times its position in the plan), then (more
/// being better) the steps left at the end.
pub fn plan_score(sim: &Sim) -> (i32, u32, i64, i32) {
	let (steps, final_player) = sim;
	let lowest = steps
		.iter()
		.map(|s| s.steps_left)
		.min()
		.unwrap_or(final_player.steps);
	let lateness: f64 = steps
		.iter()
		.enumerate()
		.map(|(i, s)| s.priority * i as f64)
		.sum();
	let bals = steps.iter().map(|s| s.bal_entries).sum();
	(
		(1 - lowest).max(0),
		bals,
		(lateness * 10.0).round() as i64,
		-final_player.steps,
	)
}

/// Walking distances from `start` over complete connections.
pub fn walk_distances(grid: &Grid, start: Pos) -> [Option<u32>; 45] {
	let active = rules::reach(grid).active;
	let mut dist = [None; 45];
	dist[start.index()] = Some(0);
	let mut frontier = vec![start];
	while !frontier.is_empty() {
		let mut next = Vec::new();
		for cur in frontier {
			let d = dist[cur.index()].unwrap();
			for nb in rules::walk_neighbors(grid, cur, active) {
				if dist[nb.index()].is_none() {
					dist[nb.index()] = Some(d + 1);
					next.push(nb);
				}
			}
		}
		frontier = next;
	}
	dist
}

/// Plan the placement of every cell in `layout` not yet in `grid`, starting
/// from `player`. Returns a plan with real piece identities, or `None` if no
/// legal order exists.
pub fn make_plan(
	grid: &Grid,
	player: Player,
	layout: &Grid,
	tries: usize,
	seed: u64,
) -> Option<Plan> {
	let mut layout = layout.clone();
	let todo = layout.filled() & !grid.filled();
	let placeholders_of = |layout: &Grid, t: CellType| -> Vec<Pos> {
		iter_bits(todo)
			.filter(|&p| layout.get(p).unwrap().occ == Occupant::Any(t))
			.collect()
	};
	let order_index = |steps: &[PlanStep]| {
		let mut idx = [usize::MAX; 45];
		for (i, s) in steps.iter().enumerate() {
			idx[s.pos.index()] = i;
		}
		idx
	};
	let unused = |layout: &Grid, p: PieceId| !grid.has(p) && !layout.has(p);

	let mut rng = fastrand::Rng::with_seed(seed);

	// Everything not yet given an identity, by priority: the earliest cells
	// of each type to the highest-priority pieces.
	let by_priority = |layout: &mut Grid, idx: &[usize; 45]| {
		let mut available: Vec<PieceId> = PieceId::pool()
			.filter(|&p| !grid.has(p) && !layout.has(p))
			.collect();
		available.sort_by(|a, b| {
			priority(*b)
				.total_cmp(&priority(*a))
				.then(a.short().cmp(b.short()))
		});
		let mut by_order: Vec<Pos> = iter_bits(todo).collect();
		by_order.sort_by_key(|p| idx[p.index()]);
		for pos in by_order {
			if let Occupant::Any(t) = layout.get(pos).unwrap().occ {
				let i = available
					.iter()
					.position(|p| p.ctype() == t)
					.expect("pool ran out of a type");
				layout.set_occupant(pos, Occupant::Piece(available.remove(i)));
			}
		}
	};

	// First pass: plan with placeholders, to decide where uti (by priority)
	// and bal go.
	let (steps, _) = plans(grid, player, &layout, todo, &mut rng, tries).next()?;
	let idx = order_index(&steps);
	if unused(&layout, UTI) {
		let mut trial = layout.clone();
		by_priority(&mut trial, &idx);
		if let Some(pos) = trial.find(UTI) {
			layout.set_occupant(pos, Occupant::Piece(UTI));
		}
	}
	if unused(&layout, BAL) {
		let key = |p: &Pos| {
			let (count, first) = walk_entries(&steps, *p);
			(
				count,
				-(first.unwrap_or(steps.len()) as i64),
				-(idx[p.index()] as i64),
			)
		};
		if let Some(&p) = placeholders_of(&layout, CellType::I)
			.iter()
			.min_by_key(|p| key(p))
		{
			layout.set_occupant(p, Occupant::Piece(BAL));
		}
	}

	// Second pass: re-plan knowing where uti and bal are, so walks avoid bal
	// and use gar's fast travel; keep the best of several tries.
	let (mut steps, final_player) =
		plans(grid, player, &layout, todo, &mut rng, tries).min_by_key(plan_score)?;
	let idx = order_index(&steps);

	// frz to the D cell nearest sau (by walking), ties to the later one.
	if unused(&layout, FRZ) {
		let dist = layout.find(SAU).map(|s| walk_distances(&layout, s));
		let far = 46;
		let key = |p: &Pos| {
			let d = dist.as_ref().and_then(|d| d[p.index()]).unwrap_or(far);
			(d, -(idx[p.index()] as i64))
		};
		if let Some(&p) = placeholders_of(&layout, CellType::D)
			.iter()
			.min_by_key(|p| key(p))
		{
			layout.set_occupant(p, Occupant::Piece(FRZ));
		}
	}

	by_priority(&mut layout, &idx);

	let (steps, final_player) = recost(grid, player, &layout, &steps).unwrap_or_else(|| {
		// Only if a walk no longer works, which a detour by way of spr could
		// cause by leaving rot open differently. Keep the plan as made.
		for st in &mut steps {
			st.occ = layout.get(st.pos).unwrap().occ;
		}
		(steps, final_player)
	});
	let mir_note = layout
		.find(MIR)
		.filter(|&m| rules::reach(&layout).active & m.bit() != 0)
		.map(|_| {
			"This plan uses mir activated as an X. The step counts don't include walking into mir \
		 from its opposite side and one other side to activate it."
				.to_string()
		});
	Some(Plan {
		steps,
		layout,
		final_player,
		mir_note,
	})
}
