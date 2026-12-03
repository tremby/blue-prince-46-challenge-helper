//! Drafting: which cells to draft at next, what to look for there, and how
//! a draw's options compare.
//!
//! A draft fills one cell: the player, standing in a cell, commits to an
//! adjacent empty one which it points at, and the draft is complete when a
//! piece is placed there. Each draw offers three options (possibly
//! including pieces outside the 45), with orientations which can be
//! rotated clockwise, through the legal ones, for a gem each (free when
//! drafting from rot).
//!
//! Pieces without hard rules of their own are interchangeable as far as
//! solvability goes, so whether something keeps the grid solvable is
//! checked once per type and orientation, and separately for pieces with
//! hard rules.

use crate::geom::{CellType, Dirs, Pos};
use crate::grid::{Cell, Grid, Occupant};
use crate::pieces::{DIN, LOK, OBS, PAN, POL, PieceId, RM8, ROT, SPR};
use crate::plan::{Plan, priority};
use crate::rules::{self, HARD_RULE_PIECES};
use crate::search::{self, Limits, Outcome};
use crate::state::{DrawOptions, State};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// How long each feasibility check may take.
pub const CHECK_TIME: Duration = Duration::from_secs(1);

/// Whether something placed in the drafted cell keeps the grid solvable.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
	Solvable,
	Unsolvable,
	/// Not decided in time; most likely unsolvable.
	Unknown,
}

/// What could go in the drafted cell, as far as solvability goes: any
/// piece of a type without hard rules (a placeholder), or a particular
/// piece with them; and an orientation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Candidate {
	pub occ: Occupant,
	pub dirs: Dirs,
}

impl Candidate {
	/// The candidate standing for `piece` placed with `dirs` (for rot,
	/// structurally an X).
	pub fn of(piece: PieceId, dirs: Dirs) -> Candidate {
		if HARD_RULE_PIECES.contains(&piece) {
			Candidate {
				occ: Occupant::Piece(piece),
				dirs,
			}
		} else if piece == ROT {
			Candidate {
				occ: Occupant::Any(CellType::X),
				dirs: Dirs::ALL,
			}
		} else {
			Candidate {
				occ: Occupant::Any(piece.ctype()),
				dirs,
			}
		}
	}
}

/// Everything which could legally be placed in `cell` from `from` now.
pub fn candidates(state: &State, cell: Pos, from: Pos) -> Vec<Candidate> {
	let grid = &state.grid;
	let reach = state.reach();
	let legal = |c: &Candidate| rules::placement_ok(grid, &reach, cell, c.dirs, c.occ, from);
	let mut out = Vec::new();
	for t in CellType::ALL {
		let free_left = PieceId::pool()
			.any(|p| p.ctype() == t && !grid.has(p) && !HARD_RULE_PIECES.contains(&p));
		if free_left {
			out.extend(
				t.orientations(cell.allowed_dirs())
					.map(|dirs| Candidate {
						occ: Occupant::Any(t),
						dirs,
					})
					.filter(legal),
			);
		}
	}
	for &p in HARD_RULE_PIECES.iter().filter(|p| !grid.has(**p)) {
		out.extend(
			p.ctype()
				.orientations(cell.allowed_dirs())
				.map(|dirs| Candidate {
					occ: Occupant::Piece(p),
					dirs,
				})
				.filter(legal),
		);
	}
	out
}

/// Check each candidate, sharing them out between threads.
pub fn check(grid: &Grid, cell: Pos, from: Pos, cands: &[Candidate]) -> Vec<(Candidate, Fit)> {
	let next = AtomicUsize::new(0);
	let results = Mutex::new(vec![Fit::Unknown; cands.len()]);
	let threads = search::default_workers().min(cands.len()).max(1);
	std::thread::scope(|scope| {
		for _ in 0..threads {
			scope.spawn(|| {
				loop {
					let i = next.fetch_add(1, Ordering::Relaxed);
					let Some(c) = cands.get(i) else { break };
					let mut g = grid.clone();
					g.set(
						cell,
						Cell {
							from: Some(from),
							..Cell::new(c.dirs, c.occ)
						},
					);
					let limits = Limits {
						nodes: u64::MAX,
						time: CHECK_TIME,
						workers: 1,
					};
					let fit = match search::search(&g, limits).outcome {
						Outcome::Sat(_) => Fit::Solvable,
						Outcome::Unsat => Fit::Unsolvable,
						Outcome::Unknown => Fit::Unknown,
					};
					results.lock().unwrap()[i] = fit;
				}
			});
		}
	});
	cands
		.iter()
		.copied()
		.zip(results.into_inner().unwrap())
		.collect()
}

/// A cell to draft at soon, from the plan.
#[derive(Clone, Debug)]
pub struct Suggestion {
	pub cell: Pos,
	pub from: Pos,
	/// What the plan has there.
	pub piece: PieceId,
	pub dirs: Dirs,
	/// Whether it matters that this cell is drafted soon: the plan has a
	/// piece of high priority there, or one with hard rules.
	pub important: bool,
}

/// The first `n` cells the plan drafts at.
pub fn suggestions(plan: &Plan, n: usize) -> Vec<Suggestion> {
	plan.steps
		.iter()
		.take(n)
		.map(|st| {
			let piece = st.occ.piece().unwrap();
			Suggestion {
				cell: st.pos,
				from: st.source,
				piece,
				dirs: st.dirs,
				important: priority(piece) >= 2.0 || HARD_RULE_PIECES.contains(&piece),
			}
		})
		.collect()
}

/// Parse a draw's options: up to three, separated by commas or spaces,
/// each a piece's name, optionally with its orientation as offered after a
/// colon (`boi:nes`; the connection back to the cell drafted from may be
/// left out), or `other` for a piece outside the 45. Missing options are
/// `other`. Without an orientation, the piece must only have one which
/// could be placed. rot's orientation is its L.
pub fn parse_draw(state: &State, words: &[String]) -> Result<DrawOptions, String> {
	let draft = state
		.draft
		.as_ref()
		.ok_or("No draft is under way; start one with 'draft <cell>'.")?;
	let tokens: Vec<&str> = words
		.iter()
		.flat_map(|w| w.split(','))
		.map(str::trim)
		.filter(|t| !t.is_empty())
		.collect();
	if tokens.len() > 3 {
		return Err("A draw has three options at most.".into());
	}
	let mut out: DrawOptions = [None; 3];
	for (slot, token) in out.iter_mut().zip(tokens) {
		if token.eq_ignore_ascii_case("other") {
			continue;
		}
		let (name, dirs) = match token.split_once(':') {
			Some((n, d)) => (n, Some(Dirs::parse(d)?)),
			None => (token, None),
		};
		let piece = PieceId::resolve(name)?;
		if piece == RM8 {
			return Err(
				"rm8 is never drawn: it's placed with key 8 (from gal), at a locked edge ('place rm8')."
					.into(),
			);
		}
		if piece.is_fixed() || state.grid.has(piece) {
			return Err(format!(
				"{piece} isn't in the pool, so it can't have been offered."
			));
		}
		*slot = Some((
			piece,
			offered_dirs(state, draft.cell, draft.from, piece, dirs)?,
		));
	}
	Ok(out)
}

/// The orientation of `piece` as offered, from what was typed.
fn offered_dirs(
	state: &State,
	cell: Pos,
	from: Pos,
	piece: PieceId,
	typed: Option<Dirs>,
) -> Result<Dirs, String> {
	let back = cell.direction_to(from).unwrap();
	if piece == ROT {
		// rot's orientation is its L, which faces the cell drafted from.
		let l = typed.map_or(Dirs::of(&[back]), |d| d.with(back));
		return match l.cell_type() {
			Some(CellType::L | CellType::D) => Ok(l),
			_ => Err("rot's orientation is its L, as in rot:ne.".into()),
		};
	}
	let fits = legal_orientations(state, cell, from, piece);
	match typed {
		Some(d) => {
			let d = d.with(back);
			if fits.contains(&d) {
				Ok(d)
			} else {
				Err(format!("{piece} can't be offered as {d} here."))
			}
		}
		None => match fits.as_slice() {
			[d] => Ok(*d),
			[] => Err(format!("{piece} can't be placed here at all.")),
			_ => {
				let list: Vec<String> = fits.iter().map(|d| format!("{piece}:{d}")).collect();
				Err(format!(
					"Give {piece}'s orientation as offered: {}.",
					list.join(", ")
				))
			}
		},
	}
}

/// The orientations `piece` could be placed with in `cell`, from `from`.
pub fn legal_orientations(state: &State, cell: Pos, from: Pos, piece: PieceId) -> Vec<Dirs> {
	let reach = state.reach();
	let dirs: Vec<Dirs> = if piece == ROT {
		vec![Dirs::ALL]
	} else {
		piece.ctype().orientations(cell.allowed_dirs()).collect()
	};
	dirs.into_iter()
		.filter(|&d| {
			rules::placement_ok(&state.grid, &reach, cell, d, Occupant::Piece(piece), from)
		})
		.collect()
}

/// One option of a draw, and what can be made of it: as offered, and each
/// rotation, with the gems that costs and whether it keeps the grid
/// solvable.
#[derive(Clone, Debug)]
pub struct OptionAdvice {
	pub piece: PieceId,
	/// (orientation, gems to rotate to it, fit); the offered one first.
	pub choices: Vec<(Dirs, u32, Fit)>,
}

/// The rotations of `offered` in turn (clockwise, through legal ones only),
/// with the gems each costs.
fn rotations(
	state: &State,
	cell: Pos,
	from: Pos,
	piece: PieceId,
	offered: Dirs,
) -> Vec<(Dirs, u32)> {
	if piece == ROT {
		// Its L can't be rotated as an option; and any L is fine to walk
		// through once in it.
		return vec![(offered, 0)];
	}
	let legal = legal_orientations(state, cell, from, piece);
	let free = state.grid.get(from).is_some_and(|c| c.occ.is(ROT));
	let mut out = vec![(offered, 0)];
	let mut d = offered;
	for _ in 0..3 {
		d = d.rotate_cw();
		if legal.contains(&d) && !out.iter().any(|&(o, _)| o == d) {
			let gems = if free { 0 } else { out.len() as u32 };
			out.push((d, gems));
		}
	}
	out
}

/// The gems spent rotating `piece`, offered as `offered`, to `placed`, in
/// the open draft; 0 if `placed` isn't one of its rotations.
pub fn rotation_gems(state: &State, piece: PieceId, offered: Dirs, placed: Dirs) -> u32 {
	let Some(d) = &state.draft else { return 0 };
	rotations(state, d.cell, d.from, piece, offered)
		.into_iter()
		.find(|&(o, _)| o == placed)
		.map_or(0, |(_, g)| g)
}

/// Advice on each option of a draw, looking fits up in `fits` (as from
/// [`check`]) and checking any not there.
pub fn advise(
	state: &State,
	options: &DrawOptions,
	fits: &mut Vec<(Candidate, Fit)>,
) -> Vec<OptionAdvice> {
	let draft = state.draft.as_ref().unwrap();
	let (cell, from) = (draft.cell, draft.from);
	let mut wanted = Vec::new();
	let opts: Vec<(PieceId, Vec<(Dirs, u32)>)> = options
		.iter()
		.flatten()
		.map(|&(p, d)| (p, rotations(state, cell, from, p, d)))
		.collect();
	for (p, rots) in &opts {
		for &(d, _) in rots {
			let c = Candidate::of(*p, d);
			if !fits.iter().any(|(k, _)| *k == c) && !wanted.contains(&c) {
				wanted.push(c);
			}
		}
	}
	fits.extend(check(&state.grid, cell, from, &wanted));
	opts.into_iter()
		.map(|(piece, rots)| OptionAdvice {
			piece,
			choices: rots
				.into_iter()
				.map(|(d, gems)| {
					let c = Candidate::of(piece, d);
					let fit = fits
						.iter()
						.find(|(k, _)| *k == c)
						.map_or(Fit::Unknown, |(_, f)| *f);
					(d, gems, fit)
				})
				.collect(),
		})
		.collect()
}

/// How many steps of priority a gem spent rotating counts as, with
/// `filled` cells in the grid: gems are scarcer, and so worth more, early.
/// 2 up to 15 cells, falling evenly to 1 at 35. Provisional.
pub fn gem_weight(filled: usize) -> f64 {
	let t = (filled as f64 - 15.0) / 20.0;
	2.0 - t.clamp(0.0, 1.0)
}

/// When fishing for obs, take an option keeping the grid solvable of at
/// least this priority instead.
pub const FISH_UNLESS_PRIORITY: f64 = 2.0;

/// Pieces which give steps, or could.
pub const STEP_PIECES: [PieceId; 5] = [SPR, PAN, DIN, LOK, POL];

/// Steps are critically low when the player has fewer than this, or the
/// plan expects to go below it within its next [`NEAR_STEPS`] placements.
/// Provisional.
pub const CRITICAL_STEPS: i32 = 5;

/// How many placements ahead the plan counts when judging whether steps
/// are critically low. Plans further ahead are too pessimistic, not
/// counting on steps picked up along the way (other than spr's).
pub const NEAR_STEPS: usize = 3;

/// Below this many steps (now or by the plan), only steps matter: not
/// even obs, whose cheap redraws would otherwise help fish for them.
pub const DESPERATE_STEPS: i32 = 3;

/// Pieces worth redrawing for, and what's worth taking instead.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fishing {
	/// Pieces which, if offered, are taken over anything else, earlier ones
	/// first.
	pub targets: Vec<PieceId>,
	/// When none is offered, an option of at least this priority is taken
	/// instead of redrawing; with `None`, nothing is.
	pub unless: Option<f64>,
}

/// Whether `piece` could keep the grid solvable in the drafted cell, by
/// the feasibility checks.
pub fn could_fit(fits: &[(Candidate, Fit)], piece: PieceId) -> bool {
	let occ = if HARD_RULE_PIECES.contains(&piece) {
		Occupant::Piece(piece)
	} else {
		Occupant::Any(piece.ctype())
	};
	fits.iter()
		.any(|(c, f)| c.occ == occ && *f == Fit::Solvable)
}

/// What's worth redrawing for, given the feasibility checks for the drafted
/// cell, and the fewest steps the player has or is expected to have (from
/// the plan). With steps critically low, it's obs (its cheap redraws make
/// fishing for steps easier later) and then any piece which gives steps,
/// or could, whatever else is offered; with steps lower still, only the
/// latter. Otherwise it's obs, unless something of
/// [`FISH_UNLESS_PRIORITY`] is offered. Only pieces still to place, which
/// could keep the grid solvable here, count.
pub fn fishing(state: &State, fits: &[(Candidate, Fit)], lowest_steps: i32) -> Fishing {
	let open = |p: &PieceId| !state.grid.has(*p) && could_fit(fits, *p);
	if lowest_steps < CRITICAL_STEPS {
		let obs = (lowest_steps >= DESPERATE_STEPS).then_some(OBS);
		Fishing {
			targets: obs.into_iter().chain(STEP_PIECES).filter(open).collect(),
			unless: None,
		}
	} else {
		Fishing {
			targets: [OBS].into_iter().filter(open).collect(),
			unless: Some(FISH_UNLESS_PRIORITY),
		}
	}
}

/// What to do with a draw.
#[derive(Clone, Debug, PartialEq)]
pub enum Recommendation {
	/// Take this option in this orientation, rotating for this many gems.
	Take {
		piece: PieceId,
		dirs: Dirs,
		gems: u32,
	},
	/// Nothing offered keeps the grid solvable: redraw if possible.
	Redraw,
	/// Redraw, hoping for one of `targets`; if that's not possible, take
	/// `fallback` (piece, orientation, gems), if anything keeps the grid
	/// solvable.
	Fish {
		targets: Vec<PieceId>,
		fallback: Option<(PieceId, Dirs, u32)>,
	},
}

/// How many of the pieces still needed which cost gems to keep enough
/// gems for.
pub const RESERVE_PIECES: usize = 2;

/// Each gem an option would take from the reserve counts this many steps
/// of priority against it.
pub const RESERVE_WEIGHT: f64 = 3.0;

/// With the bracelet, a gem spent rotating counts this many steps of
/// priority.
pub const BRACELET_GEM_WEIGHT: f64 = 0.5;

/// What gems mean when weighing a draw's options.
#[derive(Clone, Debug)]
pub struct Gems {
	/// Gems the player has, by their counts.
	pub have: i32,
	pub bracelet: bool,
	/// Steps of priority a gem spent counts as.
	pub weight: f64,
	/// Pieces still needed which cost gems, soonest first.
	pub upcoming: Vec<PieceId>,
}

impl Gems {
	/// From the state, with the pieces in the order they're expected
	/// (from a plan; any not in it go last, by priority).
	pub fn new(state: &State, plan_order: &[PieceId]) -> Gems {
		let bracelet = state.resources.bracelet;
		let needed = |p: &PieceId| {
			!state.grid.has(*p)
				&& p.def().cost() > 0
				&& (HARD_RULE_PIECES.contains(p) || priority(*p) >= 1.0)
		};
		let mut upcoming: Vec<PieceId> = plan_order.iter().copied().filter(needed).collect();
		let mut rest: Vec<PieceId> = PieceId::pool()
			.filter(|p| needed(p) && !upcoming.contains(p))
			.collect();
		rest.sort_by(|a, b| priority(*b).total_cmp(&priority(*a)));
		upcoming.extend(rest);
		Gems {
			have: state.resources.get("gems"),
			bracelet,
			weight: if bracelet {
				BRACELET_GEM_WEIGHT
			} else {
				gem_weight(state.grid.len())
			},
			upcoming,
		}
	}

	/// What taking `piece`, rotated for `rotate` gems, costs.
	pub fn spend(&self, piece: PieceId, rotate: u32) -> i32 {
		rotate as i32
			+ if self.bracelet {
				0
			} else {
				piece.def().cost() as i32
			}
	}

	/// The gems to keep for the next needed pieces (other than `piece`, if
	/// given), and those pieces.
	pub fn reserve(&self, piece: Option<PieceId>) -> (i32, Vec<PieceId>) {
		if self.bracelet {
			return (0, Vec::new());
		}
		let next: Vec<PieceId> = self
			.upcoming
			.iter()
			.copied()
			.filter(|&p| Some(p) != piece)
			.take(RESERVE_PIECES)
			.collect();
		(next.iter().map(|p| p.def().cost() as i32).sum(), next)
	}

	/// How much spending `spend` gems on `piece` counts against it, in
	/// steps of priority.
	fn penalty(&self, piece: PieceId, spend: i32) -> f64 {
		let (reserve, _) = self.reserve(Some(piece));
		let short_before = (reserve - self.have).max(0);
		let short_after = (reserve - (self.have - spend)).max(0);
		self.weight * spend as f64 + RESERVE_WEIGHT * (short_after - short_before) as f64
	}
}

/// The best course. Options which can't be afforded, by the player's
/// counts, are set aside. Normally, it's the option keeping the grid
/// solvable with the highest priority, less what the gems it costs count
/// for (see [`Gems`]); or, if none does, a redraw. When fishing (see
/// [`Fishing`]), the first of the targets offered is taken, and if none is,
/// a redraw is better, unless something of high enough priority is
/// offered. There's no fishing for pieces the player can't afford.
pub fn recommend(advice: &[OptionAdvice], fish: &Fishing, gems: &Gems) -> Recommendation {
	let solvable = || {
		advice
			.iter()
			.flat_map(|a| a.choices.iter().map(move |&(d, g, f)| (a.piece, d, g, f)))
			.filter(|&(p, _, g, f)| f == Fit::Solvable && gems.spend(p, g) <= gems.have)
	};
	let score =
		|x: &(PieceId, Dirs, u32, Fit)| priority(x.0) - gems.penalty(x.0, gems.spend(x.0, x.2));
	let best = solvable()
		.max_by(|a, b| score(a).total_cmp(&score(b)).then(b.2.cmp(&a.2)))
		.map(|(p, d, g, _)| (p, d, g));
	let take =
		|(piece, dirs, gems): (PieceId, Dirs, u32)| Recommendation::Take { piece, dirs, gems };
	let targets: Vec<PieceId> = fish
		.targets
		.iter()
		.copied()
		.filter(|&t| gems.spend(t, 0) <= gems.have)
		.collect();
	if targets.is_empty() {
		return best.map_or(Recommendation::Redraw, take);
	}
	let rank = |p: PieceId| targets.iter().position(|&t| t == p);
	let hit = solvable()
		.filter_map(|x| Some((rank(x.0)?, x)))
		.min_by_key(|&(r, x)| (r, x.2));
	if let Some((_, (p, d, g, _))) = hit {
		return take((p, d, g));
	}
	match (best, fish.unless) {
		(Some(b), Some(unless)) if priority(b.0) >= unless => take(b),
		(fallback, _) => Recommendation::Fish { targets, fallback },
	}
}
