//! Turn a solved layout into a concrete plan: the order to place the
//! remaining cells in, the cell to place each from, how the player walks
//! between them, and what that costs in steps.
//!
//! The layout may hold placeholders for pieces which are interchangeable as
//! far as hard rules go. Their identities are chosen here, from the plan, to
//! suit the soft preferences:
//!
//! - obs, then lab, go to the earliest-placed L cells;
//! - bal goes to an I cell the plan never walks into, if there is one (or
//!   else the one entered least, and latest);
//! - uti goes to the earliest-placed D cell, since once it and gar are both
//!   placed there are more fast-travel links;
//! - frz goes to the D cell with the shortest walk from sau, ties going to
//!   the later-placed one;
//! - every other placeholder gets any remaining piece of its type.
//!
//! Planning is greedy: at each point, among all placements currently legal,
//! walk to the cheapest one (bal entries counted as
//! [`rules::BAL_ENTRY_WEIGHT`] steps), preferring L cells while obs is still
//! to place (by up to [`OBS_EARLY_BONUS`] steps), and holding mir back until
//! nothing else can be placed. Several plans are made this way, the later
//! ones with random noise added to walking costs, and the best kept (see
//! [`plan_score`]). The result is sensible, not necessarily step-optimal.

use crate::geom::{CellType, Dirs, Pos, iter_bits};
use crate::grid::{Cell, Grid, Occupant};
use crate::pieces::{BAL, FRZ, LAB, MIR, OBS, PieceId, SAU, SPR, UTI};
use crate::rules::{self, Hop, Player, Routes};

/// Pieces whose identity is chosen here to suit the preferences.
pub const SOFT_PIECES: [PieceId; 5] = [OBS, LAB, BAL, FRZ, UTI];

/// How many extra steps a plan will walk to place an L (to become obs)
/// sooner, while obs is still to place.
pub const OBS_EARLY_BONUS: f64 = 3.0;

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

/// The walk to `src`. spr's bonus grows as the grid fills, so it's kept
/// in reserve: if the walk would take steps below 1, and spr is placed but
/// its bonus not yet taken, the walk goes by way of spr if that leaves more
/// steps.
fn walk_to(grid: &Grid, reach: &rules::Reach, routes: &Routes, player: Player, src: Pos) -> Walk {
	let route = routes.to(src).unwrap();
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
	let Some(spr) = grid.find(SPR) else {
		return plain;
	};
	if direct.steps >= 1 || player.spr_entered || spr == src {
		return plain;
	}
	let Some(first) = routes.to(spr) else {
		return plain;
	};
	let mut detour = player;
	let bonus = detour.walk(grid, &first);
	let Some(second) = Routes::new(grid, reach, spr, detour.elevator, detour.rot).to(src) else {
		return plain;
	};
	detour.walk(grid, &second);
	if detour.steps <= direct.steps {
		return plain;
	}
	let mut path = first.path;
	path.extend_from_slice(&second.path[1..]);
	Walk {
		player: detour,
		steps: first.steps + second.steps,
		bal_entries: first.bal_entries + second.bal_entries,
		via: Some(spr),
		spr_bonus: bonus,
		path,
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
	mut noise: Option<(&mut fastrand::Rng, f64)>,
) -> Option<Sim> {
	let mut grid = grid.clone();
	let mut player = player;
	let mut todo = todo;
	let mut obs_done = grid.has(OBS);
	let mut steps = Vec::with_capacity(todo.count_ones() as usize);
	while todo != 0 {
		let reach = rules::reach(&grid);
		let routes = Routes::new(&grid, &reach, player.pos, player.elevator, player.rot);
		let mut best: Option<((bool, f64, usize), Pos, Pos)> = None;
		for pos in iter_bits(todo) {
			let cell = layout.get(pos).unwrap();
			for src in rules::legal_sources(&grid, &reach, pos, cell.dirs, cell.occ) {
				let Some(w) = routes.weight_to(src) else {
					continue;
				};
				let mut weight = w as f64;
				if let Some((rng, amount)) = noise.as_mut() {
					weight += rng.f64() * *amount;
				}
				if !obs_done && cell.occ == Occupant::Any(CellType::L) {
					weight -= OBS_EARLY_BONUS;
				}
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
		));
		todo &= !pos.bit();
		if cell.occ.is(OBS) || cell.occ == Occupant::Any(CellType::L) {
			obs_done = true;
		}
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
) -> PlanStep {
	let walk = walk_to(grid, reach, routes, *player, src);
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
	PlanStep {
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
	}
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
		routes.weight_to(st.source)?;
		let cell = *layout.get(st.pos).unwrap();
		out.push(take_step(
			&mut grid,
			&mut player,
			&reach,
			&routes,
			st.pos,
			cell,
			st.source,
		));
	}
	Some((out, player))
}

/// Up to `count` plans, the first without noise and the rest with. Some
/// may get stuck (if rot ends up closed towards where it's needed), and are
/// left out.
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
		let noise = if i == 0 {
			None
		} else {
			Some((&mut *rng, amount))
		};
		simulate(grid, player, layout, todo, noise)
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
/// entries into bal, then how late the first L (obs) is placed, then (more
/// being better) the steps left at the end.
pub fn plan_score(sim: &Sim, layout: &Grid) -> (i32, u32, usize, i32) {
	let (steps, final_player) = sim;
	let lowest = steps
		.iter()
		.map(|s| s.steps_left)
		.min()
		.unwrap_or(final_player.steps);
	let first_l = steps
		.iter()
		.position(|s| layout.get(s.pos).unwrap().occ == Occupant::Any(CellType::L))
		.unwrap_or(steps.len());
	let bals = steps.iter().map(|s| s.bal_entries).sum();
	((1 - lowest).max(0), bals, first_l, -final_player.steps)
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

	// First pass: plan with placeholders, to decide where uti and bal go.
	let (steps, _) = plans(grid, player, &layout, todo, &mut rng, tries).next()?;
	let idx = order_index(&steps);
	if unused(&layout, UTI)
		&& let Some(&first) = placeholders_of(&layout, CellType::D)
			.iter()
			.min_by_key(|p| idx[p.index()])
	{
		layout.set_occupant(first, Occupant::Piece(UTI));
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
	let (mut steps, final_player) = plans(grid, player, &layout, todo, &mut rng, tries)
		.min_by_key(|sim| plan_score(sim, &layout))?;
	let idx = order_index(&steps);

	// obs, then lab, to the earliest L cells.
	let mut early_ls = placeholders_of(&layout, CellType::L);
	early_ls.sort_by_key(|p| idx[p.index()]);
	let mut early_ls = early_ls.into_iter();
	for p in [OBS, LAB] {
		if unused(&layout, p)
			&& let Some(pos) = early_ls.next()
		{
			layout.set_occupant(pos, Occupant::Piece(p));
		}
	}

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

	// Everything else: any remaining piece of the right type, alphabetically.
	let mut available: Vec<PieceId> = PieceId::pool().filter(|&p| unused(&layout, p)).collect();
	available.sort_by_key(|p| p.short());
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
