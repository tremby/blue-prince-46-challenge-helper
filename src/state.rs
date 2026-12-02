//! The live puzzle: placements in the order they were made, the player's
//! position, step count, elevator, and which way rot is open, and undo
//! history.

use crate::geom::{CellType, Dir, Dirs, Pos};
use crate::grid::{Cell, ENT_POS, Grid, Occupant};
use crate::pieces::{GAL, PieceId, RM8, ROT};
use crate::plan::PlanStep;
use crate::rules::{self, Elevator, Player, Problem, Reach, Route, Routes};

#[derive(Clone, PartialEq, Eq)]
struct Snapshot {
	grid: Grid,
	order: Vec<Pos>,
	player: Player,
	pickups: Vec<Pickup>,
	resources: Resources,
	draft: Option<Draft>,
}

/// One draw's three options: each a piece and its orientation as offered,
/// or `None` for one outside the 45.
pub type DrawOptions = [Option<(PieceId, Dirs)>; 3];

/// A draft under way: committed to placing a piece in `cell`, from `from`,
/// where the player stands. It's complete when a piece is placed there.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Draft {
	pub cell: Pos,
	pub from: Pos,
	/// The draws so far, as recorded (recording them is optional).
	pub draws: Vec<DrawOptions>,
}

const GEMS: usize = 2;

/// Counts of resources, as the player last said. They help weigh choices,
/// but never rule anything out, since they may be out of date.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Resources {
	pub counts: [i32; 5],
	/// Whether the player has the bracelet: then pieces cost no gems, and
	/// gems are only good for rotating options.
	pub bracelet: bool,
}

impl Resources {
	pub const NAMES: [&str; 5] = ["dice", "coins", "gems", "keys", "stars"];

	pub fn index(name: &str) -> Result<usize, String> {
		let key = name.to_ascii_lowercase();
		Resources::NAMES
			.iter()
			.position(|n| {
				*n == key
					|| n.strip_suffix('s') == Some(key.as_str())
					|| (*n == "dice" && key == "die")
			})
			.ok_or_else(|| {
				format!(
					"Unknown resource {name:?}; one of {}.",
					Resources::NAMES.join(", ")
				)
			})
	}

	pub fn get(&self, name: &str) -> i32 {
		self.counts[Resources::index(name).unwrap()]
	}
}

/// Where steps were picked up from. spr's bonus is recorded automatically;
/// the rest are recorded by the player.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StepSource {
	Spr,
	/// din's lunch box, once carried into row 5 or above.
	Lunch,
	/// din's dinner.
	Dinner,
	Pan,
	Obs,
	Lok,
	Mir,
	Other,
}

impl StepSource {
	pub const ALL: [StepSource; 8] = [
		StepSource::Spr,
		StepSource::Lunch,
		StepSource::Dinner,
		StepSource::Pan,
		StepSource::Obs,
		StepSource::Lok,
		StepSource::Mir,
		StepSource::Other,
	];

	pub fn name(self) -> &'static str {
		match self {
			StepSource::Spr => "spr",
			StepSource::Lunch => "lunch",
			StepSource::Dinner => "dinner",
			StepSource::Pan => "pan",
			StepSource::Obs => "obs",
			StepSource::Lok => "lok",
			StepSource::Mir => "mir",
			StepSource::Other => "other",
		}
	}

	pub fn parse(s: &str) -> Result<StepSource, String> {
		let key = s.to_ascii_lowercase();
		StepSource::ALL
			.into_iter()
			.find(|x| x.name() == key)
			.ok_or_else(|| {
				let names: Vec<&str> = StepSource::ALL.iter().map(|x| x.name()).collect();
				format!("Unknown step source {s:?}; one of {}.", names.join(", "))
			})
	}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pickup {
	pub source: StepSource,
	pub steps: i32,
}

#[derive(Clone)]
pub struct State {
	pub grid: Grid,
	/// Positions of placed pool pieces, in placement order.
	pub order: Vec<Pos>,
	pub player: Player,
	/// Steps picked up, in order.
	pub pickups: Vec<Pickup>,
	pub resources: Resources,
	pub draft: Option<Draft>,
	history: Vec<Snapshot>,
	batch_depth: usize,
	batch_before: Option<Snapshot>,
	/// Bumped by every recorded change, so a plan made earlier can tell it's
	/// stale.
	pub version: u64,
}

impl Default for State {
	fn default() -> State {
		State::new()
	}
}

/// Why a placement is illegal: problems whatever the source, then those
/// specific to each source.
pub struct PlacementReport {
	pub common: Vec<Problem>,
	pub by_source: Vec<(Pos, Vec<Problem>)>,
}

impl State {
	pub fn new() -> State {
		State {
			grid: Grid::new(),
			order: Vec::new(),
			player: Player::default(),
			pickups: Vec::new(),
			resources: Resources::default(),
			draft: None,
			history: Vec::new(),
			batch_depth: 0,
			batch_before: None,
			version: 0,
		}
	}

	fn snapshot(&self) -> Snapshot {
		Snapshot {
			grid: self.grid.clone(),
			order: self.order.clone(),
			player: self.player,
			pickups: self.pickups.clone(),
			resources: self.resources,
			draft: self.draft.clone(),
		}
	}

	fn restore(&mut self, s: Snapshot) {
		self.grid = s.grid;
		self.order = s.order;
		self.player = s.player;
		self.pickups = s.pickups;
		self.resources = s.resources;
		self.draft = s.draft;
	}

	/// Run `f` as a single undo step. Nothing is recorded if nothing changed;
	/// if `f` fails partway, whatever it changed is still recorded.
	pub fn batch<T>(
		&mut self,
		f: impl FnOnce(&mut State) -> Result<T, String>,
	) -> Result<T, String> {
		if self.batch_depth == 0 {
			self.batch_before = Some(self.snapshot());
		}
		self.batch_depth += 1;
		let result = f(self);
		self.batch_depth -= 1;
		if self.batch_depth == 0 {
			let before = self.batch_before.take().unwrap();
			if before != self.snapshot() {
				self.history.push(before);
				self.version += 1;
			}
		}
		result
	}

	pub fn can_undo(&self) -> bool {
		!self.history.is_empty()
	}

	/// Revert the most recent undo step. Returns the positions whose
	/// contents changed.
	pub fn undo(&mut self) -> Result<Vec<Pos>, String> {
		let before = self.history.pop().ok_or("Nothing to undo.")?;
		let changed = Pos::all()
			.filter(|&p| before.grid.get(p) != self.grid.get(p))
			.collect();
		self.restore(before);
		self.version += 1;
		Ok(changed)
	}

	// ---- reachability and walking ----

	pub fn reach(&self) -> Reach {
		rules::reach(&self.grid)
	}

	pub fn routes(&self) -> Routes {
		Routes::new(
			&self.grid,
			&self.reach(),
			self.player.pos,
			self.player.elevator,
			self.player.rot,
		)
	}

	/// The cheapest walk from the player's position to `dest`.
	pub fn route_to(&self, dest: Pos) -> Option<Route> {
		self.routes().to(dest)
	}

	/// Walk the player to `dest` by the cheapest route, spending steps.
	pub fn move_to(&mut self, dest: Pos) -> Result<Route, String> {
		let route = self
			.route_to(dest)
			.ok_or_else(|| format!("{dest} can't be walked to from {}.", self.player.pos))?;
		self.batch(|s| {
			let bonus = s.player.walk(&s.grid, &route);
			if bonus > 0 {
				s.pickups.push(Pickup {
					source: StepSource::Spr,
					steps: bonus as i32,
				});
			}
			Ok(())
		})?;
		Ok(route)
	}

	/// Put the player at `pos` without spending anything (a correction).
	pub fn set_position(&mut self, pos: Pos) -> Result<(), String> {
		if !self.reach().contains(pos) {
			return Err(format!("{pos} isn't reachable."));
		}
		self.batch(|s| {
			s.player.pos = pos;
			Ok(())
		})
	}

	pub fn set_steps(&mut self, steps: i32) {
		let _ = self.batch(|s| {
			s.player.steps = steps;
			Ok(())
		});
	}

	/// Make one step of a plan: walk by way of its `via` cell if any, then
	/// place from its source.
	pub fn apply_step(&mut self, st: &PlanStep) -> Result<(), String> {
		self.batch(|s| {
			if let Some(via) = st.via {
				s.move_to(via)?;
			}
			s.place(st.pos, st.dirs, st.occ.piece().unwrap(), Some(st.source))?;
			Ok(())
		})
	}

	/// Cells which could be drafted from `from` at `cell`: reachable
	/// neighbours pointing at it.
	pub fn draft_sources(&self, cell: Pos) -> Vec<Pos> {
		let r = self.reach();
		Dir::ALL
			.into_iter()
			.filter_map(|d| cell.neighbor(d).map(|nb| (d, nb)))
			.filter(|&(d, nb)| {
				r.contains(nb)
					&& rules::effective_dirs(&self.grid, nb, r.active).contains(d.opposite())
			})
			.map(|(_, nb)| nb)
			.collect()
	}

	/// Start drafting at the empty cell `cell`, from `from` (chosen as for
	/// placing if not given), walking there first.
	pub fn start_draft(
		&mut self,
		cell: Pos,
		from: Option<Pos>,
	) -> Result<(Pos, Option<Route>), String> {
		if let Some(d) = &self.draft {
			return Err(format!(
				"You're already drafting {} from {}; place a piece there to finish (or 'draft cancel').",
				d.cell, d.from
			));
		}
		if self.grid.is_filled(cell) {
			return Err(format!("{cell} isn't empty."));
		}
		let sources = self.draft_sources(cell);
		if sources.is_empty() {
			return Err(format!(
				"Nothing reachable points at {cell}, so it can't be drafted."
			));
		}
		let from = match from {
			Some(f) if sources.contains(&f) => f,
			Some(f) => return Err(format!("{f} isn't a reachable cell pointing at {cell}.")),
			None => self.choose_source(&sources),
		};
		self.batch(|s| {
			let route = if s.player.pos != from {
				Some(s.move_to(from)?)
			} else {
				None
			};
			s.draft = Some(Draft {
				cell,
				from,
				draws: Vec::new(),
			});
			Ok((from, route))
		})
	}

	/// Record a draw's options in the open draft.
	pub fn record_draw(&mut self, options: DrawOptions) -> Result<(), String> {
		if self.draft.is_none() {
			return Err("No draft is under way; start one with 'draft <cell>'.".into());
		}
		self.batch(|s| {
			s.draft.as_mut().unwrap().draws.push(options);
			Ok(())
		})
	}

	/// Drop the open draft (a correction: in play, a draft can't be backed
	/// out of).
	pub fn cancel_draft(&mut self) -> Result<(), String> {
		if self.draft.is_none() {
			return Err("No draft is under way.".into());
		}
		self.batch(|s| {
			s.draft = None;
			Ok(())
		})
	}

	/// Set resource counts, as one undo step.
	pub fn set_resources(&mut self, resources: Resources) {
		let _ = self.batch(|s| {
			s.resources = resources;
			Ok(())
		});
	}

	/// Record steps picked up. Recording spr's bonus by hand (if it wasn't
	/// picked up automatically) marks it taken.
	pub fn pickup(&mut self, source: StepSource, steps: i32) -> Result<(), String> {
		if source == StepSource::Spr && self.player.spr_entered {
			return Err("spr's bonus has already been taken.".into());
		}
		self.batch(|s| {
			s.player.steps += steps;
			if source == StepSource::Spr {
				s.player.spr_entered = true;
			}
			s.pickups.push(Pickup { source, steps });
			Ok(())
		})
	}

	/// Say which sides rot can be walked into through (a correction): an L,
	/// or a single side if the other isn't known.
	pub fn set_rot(&mut self, open: Dirs) -> Result<(), String> {
		if !self.grid.has(ROT) {
			return Err("rot isn't placed.".into());
		}
		if !matches!(open.cell_type(), Some(CellType::L | CellType::D)) {
			return Err(ROT_DIRS.into());
		}
		self.batch(|s| {
			s.player.rot = open;
			Ok(())
		})
	}

	/// The sides rot is open on, assumed when nothing says: the side it was
	/// placed from. Empty if it isn't placed.
	pub fn default_rot(&self) -> Dirs {
		self.grid
			.find(ROT)
			.and_then(|p| Some(Dirs::of(&[p.direction_to(self.grid.get(p)?.from?)?])))
			.unwrap_or(Dirs::NONE)
	}

	pub fn set_elevator(&mut self, elevator: Elevator) {
		let _ = self.batch(|s| {
			s.player.elevator = elevator;
			Ok(())
		});
	}

	// ---- placement ----

	pub fn legal_sources(&self, pos: Pos, dirs: Dirs, piece: PieceId) -> Vec<Pos> {
		rules::legal_sources(&self.grid, &self.reach(), pos, dirs, Occupant::Piece(piece))
	}

	/// Why `piece` can't be placed at `pos` with `dirs`, from each neighbor.
	pub fn placement_report(&self, pos: Pos, dirs: Dirs, piece: PieceId) -> PlacementReport {
		let reach = self.reach();
		let all: Vec<(Pos, Vec<Problem>)> = Dir::ALL
			.into_iter()
			.filter_map(|d| pos.neighbor(d))
			.map(|src| {
				let probs = rules::placement_problems(
					&self.grid,
					&reach,
					pos,
					dirs,
					Occupant::Piece(piece),
					Some(src),
				);
				(src, probs)
			})
			.collect();
		let common: Vec<Problem> = match all.first() {
			Some((_, first)) => first
				.iter()
				.filter(|p| all.iter().all(|(_, ps)| ps.contains(p)))
				.cloned()
				.collect(),
			None => Vec::new(),
		};
		let by_source = all
			.into_iter()
			.map(|(src, ps)| {
				(
					src,
					ps.into_iter()
						.filter(|p| !common.contains(p))
						.collect::<Vec<_>>(),
				)
			})
			.filter(|(_, ps)| !ps.is_empty())
			.collect();
		PlacementReport { common, by_source }
	}

	/// Pick the source to place from: the player's position if possible,
	/// otherwise the cheapest to walk to.
	pub fn choose_source(&self, sources: &[Pos]) -> Pos {
		if sources.contains(&self.player.pos) {
			return self.player.pos;
		}
		let routes = self.routes();
		sources
			.iter()
			.filter_map(|&s| routes.weight_to(s).map(|w| (w, s.col(), s.row(), s)))
			.min()
			.map_or(sources[0], |t| t.3)
	}

	/// Place `piece` at the empty cell `pos`, from `source` (chosen
	/// automatically if not given), walking the player there first. Leaves
	/// the state unchanged if it isn't legal. Returns the source and the
	/// route walked, if any.
	///
	/// rot is an X, but `dirs` may instead be its L as offered, the sides it
	/// can be walked into through; that must include the side it's placed
	/// from. Without an L, only that side is taken to be open.
	pub fn place(
		&mut self,
		pos: Pos,
		dirs: Dirs,
		piece: PieceId,
		source: Option<Pos>,
	) -> Result<(Pos, Option<Route>), String> {
		let (dirs, rot_open) = match (piece, dirs.cell_type()) {
			(ROT, Some(CellType::X)) => (dirs, None),
			(ROT, Some(CellType::L)) => (Dirs::ALL, Some(dirs)),
			(ROT, _) => return Err(ROT_DIRS.into()),
			_ => (dirs, None),
		};
		let faces = |src: Pos| rot_open.is_none_or(|o| o.contains(pos.direction_to(src).unwrap()));
		if piece.is_fixed() {
			return Err(format!(
				"{piece} ({}) is a fixed piece, placed automatically; it can't be placed manually.",
				piece.def().long
			));
		}
		if let Some(at) = self.grid.find(piece) {
			return Err(format!(
				"{piece} ({}) has already been placed at {at}.",
				piece.def().long
			));
		}
		let source = match &self.draft {
			Some(d) if d.cell != pos => {
				return Err(format!(
					"You're drafting {}; place the drafted piece there (or 'draft cancel').",
					d.cell
				));
			}
			Some(d) if source.is_some_and(|s| s != d.from) => {
				return Err(format!("You're drafting {} from {}.", d.cell, d.from));
			}
			Some(d) => Some(d.from),
			None => source,
		};
		if let Some(c) = self.grid.get(pos) {
			return Err(if c.is_fixed() {
				format!("{pos} is a fixed cell.")
			} else {
				format!("{pos} already holds {}; clear it first.", c.occ)
			});
		}
		let source = match source {
			None => {
				let mut sources = self.legal_sources(pos, dirs, piece);
				if sources.is_empty() {
					return Err(self.describe_problems(pos, dirs, piece));
				}
				sources.retain(|&src| faces(src));
				if sources.is_empty() {
					return Err(format!(
						"rot's L must be open towards the cell it's placed from, and {} isn't one.",
						rot_open.unwrap()
					));
				}
				self.choose_source(&sources)
			}
			Some(src) => {
				let probs = rules::placement_problems(
					&self.grid,
					&self.reach(),
					pos,
					dirs,
					Occupant::Piece(piece),
					Some(src),
				);
				if !probs.is_empty() {
					return Err(format!(
						"Can't place {piece} at {pos} from {src}: {}.",
						join(&probs)
					));
				}
				if !faces(src) {
					return Err(format!(
						"rot's L must be open towards {src}, the cell it's placed from."
					));
				}
				src
			}
		};
		// What it costs: the piece, unless the player has the bracelet; and
		// within a draft, rotating it from how it was drawn.
		let cost = if self.resources.bracelet {
			0
		} else {
			piece.def().cost as i32
		};
		let drawn = self.draft.as_ref().and_then(|d| {
			d.draws
				.last()?
				.iter()
				.flatten()
				.find(|(p, _)| *p == piece)
				.copied()
		});
		let rotating = drawn.map_or(0, |(_, offered)| {
			let placed = if piece == ROT { offered } else { dirs };
			crate::draft::rotation_gems(self, piece, offered, placed) as i32
		});
		let route = self.batch(|s| {
			let route = if s.player.pos != source {
				Some(s.move_to(source)?)
			} else {
				None
			};
			if piece == RM8 && !s.player.gal_key {
				return Err(match s.grid.find(GAL) {
					Some(gal) => format!(
						"rm8 needs gal's key: walk into gal first (goto {gal}), or place from a cell \
						 the way to which passes through it."
					),
					None => "rm8 needs gal's key, from gal, which isn't placed yet.".into(),
				});
			}
			let gems = &mut s.resources.counts[GEMS];
			*gems = (*gems - cost - rotating).max(0);
			s.grid.set(
				pos,
				Cell {
					from: Some(source),
					..Cell::new(dirs, Occupant::Piece(piece))
				},
			);
			s.order.push(pos);
			s.draft = None;
			if piece == ROT {
				s.player.rot = rot_open.unwrap_or(Dirs::of(&[pos.direction_to(source).unwrap()]));
			}
			Ok(route)
		})?;
		Ok((source, route))
	}

	pub fn describe_problems(&self, pos: Pos, dirs: Dirs, piece: PieceId) -> String {
		let reach = self.reach();
		let head = format!("Can't place {piece} at {pos} {dirs}: ");
		let pointing: Vec<Pos> = Dir::ALL
			.into_iter()
			.filter_map(|d| pos.neighbor(d).map(|nb| (d, nb)))
			.filter(|&(d, nb)| {
				reach.contains(nb)
					&& rules::effective_dirs(&self.grid, nb, reach.active).contains(d.opposite())
			})
			.map(|(_, nb)| nb)
			.collect();
		if pointing.is_empty() {
			return head + "no reachable cell has a connection pointing at it.";
		}
		let report = self.placement_report(pos, dirs, piece);
		let mut parts: Vec<String> = report.common.iter().map(|p| p.to_string()).collect();
		let mut pointing = pointing;
		pointing.sort_by_key(|p| p.to_string());
		for src in pointing {
			if let Some((_, probs)) = report.by_source.iter().find(|(s, _)| *s == src) {
				parts.push(format!("from {src}: {}", join_with(probs, ", ")));
			}
		}
		head + &parts.join("; ") + "."
	}

	/// Remove several placed pieces at once, returning them to the pool.
	/// Every later placement must still be legal without them (possibly
	/// from a different source); otherwise nothing is cleared and the error
	/// names the cells which would be stranded. Returns the removed cells.
	pub fn clear_many(&mut self, positions: &[Pos]) -> Result<Vec<(Pos, Cell)>, String> {
		let mut drop = 0u64;
		for &pos in positions {
			let c = self
				.grid
				.get(pos)
				.ok_or_else(|| format!("{pos} is already empty."))?;
			if c.is_fixed() {
				return Err(format!("{pos} is a fixed cell and cannot be cleared."));
			}
			drop |= pos.bit();
		}
		let new_order: Vec<Pos> = self
			.order
			.iter()
			.copied()
			.filter(|p| drop & p.bit() == 0)
			.collect();
		let (rebuilt, stranded) = self.replay(&new_order);
		if !stranded.is_empty() {
			let names: Vec<String> = stranded
				.iter()
				.map(|&p| format!("{p} [{}]", self.grid.get(p).unwrap().occ))
				.collect();
			return Err(format!(
				"Clearing that would strand later placements, which could no longer be placed from \
				 anywhere: {}. Clear those too, or undo instead.",
				names.join(", ")
			));
		}
		let mut removed = Vec::new();
		let mut seen = 0u64;
		for &p in positions {
			if seen & p.bit() == 0 {
				removed.push((p, *self.grid.get(p).unwrap()));
				seen |= p.bit();
			}
		}
		self.batch(|s| {
			s.grid = rebuilt;
			s.order = new_order;
			if !s.reach().contains(s.player.pos) {
				s.player.pos = ENT_POS;
			}
			if !s.grid.has(ROT) {
				s.player.rot = Dirs::NONE;
			}
			Ok(())
		})?;
		Ok(removed)
	}

	pub fn clear(&mut self, pos: Pos) -> Result<Cell, String> {
		Ok(self.clear_many(&[pos])?[0].1)
	}

	/// Rebuild the grid by replaying `order` from the fixed cells, keeping
	/// each placement's source where it's still legal and otherwise finding
	/// another. Returns the grid and the stranded positions.
	fn replay(&self, order: &[Pos]) -> (Grid, Vec<Pos>) {
		let mut grid = self.grid.subset(0);
		let mut stranded = Vec::new();
		for &pos in order {
			let mut cell = *self.grid.get(pos).unwrap();
			let reach = rules::reach(&grid);
			let keep = cell.from.is_some_and(|src| {
				rules::placement_ok(&grid, &reach, pos, cell.dirs, cell.occ, src)
			});
			if !keep {
				match rules::legal_sources(&grid, &reach, pos, cell.dirs, cell.occ).first() {
					Some(&src) => cell.from = Some(src),
					None => {
						stranded.push(pos);
						continue;
					}
				}
			}
			grid.set(pos, cell);
		}
		(grid, stranded)
	}

	/// Replace the grid with the given placements, in the order they were
	/// made. Placements without a recorded source, or out of order, are
	/// ordered and sourced automatically where possible. Doesn't touch the
	/// player or history.
	pub fn load_placements(
		&mut self,
		placements: &[(Pos, Dirs, PieceId, Option<Pos>)],
	) -> Result<(), String> {
		let mut layout = Grid::new();
		for &(pos, dirs, piece, from) in placements {
			if layout.is_filled(pos) {
				return Err(format!("{pos} appears more than once."));
			}
			if layout.has(piece) {
				return Err(format!("{piece} appears more than once."));
			}
			if dirs.cell_type() != Some(piece.ctype()) {
				return Err(format!(
					"{piece} at {pos} is a {} cell, not {dirs}.",
					piece.ctype()
				));
			}
			layout.set(
				pos,
				Cell {
					from,
					..Cell::new(dirs, Occupant::Piece(piece))
				},
			);
		}
		// First try the order given, as recorded.
		let mut grid = Grid::new();
		let mut order = Vec::new();
		for &(pos, ..) in placements {
			let cell = *layout.get(pos).unwrap();
			let reach = rules::reach(&grid);
			match cell.from {
				Some(src) if rules::placement_ok(&grid, &reach, pos, cell.dirs, cell.occ, src) => {
					grid.set(pos, cell);
					order.push(pos);
				}
				_ => break,
			}
		}
		if order.len() < placements.len() {
			let res = rules::find_order(&layout, 0);
			if !res.ok() {
				let cells: Vec<String> = crate::geom::iter_bits(res.stuck)
					.map(|p| p.to_string())
					.collect();
				return Err(format!(
					"These placements can't all be made legally; stuck at {}.",
					cells.join(", ")
				));
			}
			grid = Grid::new();
			order.clear();
			for (pos, src) in res.order {
				grid.set(
					pos,
					Cell {
						from: Some(src),
						..*layout.get(pos).unwrap()
					},
				);
				order.push(pos);
			}
		}
		self.grid = grid;
		self.order = order;
		Ok(())
	}

	pub fn remaining_cells(&self) -> Vec<Pos> {
		Pos::all().filter(|&p| !self.grid.is_filled(p)).collect()
	}

	/// Walking distances from `sources`, never entering `blocked`.
	pub fn distances_from(&self, sources: &[Pos], blocked: u64) -> [Option<u32>; 45] {
		let active = self.reach().active;
		let mut dist = [None; 45];
		let mut frontier: Vec<Pos> = sources
			.iter()
			.copied()
			.filter(|&s| self.grid.is_filled(s) && blocked & s.bit() == 0)
			.collect();
		for s in &frontier {
			dist[s.index()] = Some(0);
		}
		while !frontier.is_empty() {
			let mut next = Vec::new();
			for cur in frontier {
				let d = dist[cur.index()].unwrap();
				for nb in rules::walk_neighbors(&self.grid, cur, active) {
					if blocked & nb.bit() == 0 && dist[nb.index()].is_none() {
						dist[nb.index()] = Some(d + 1);
						next.push(nb);
					}
				}
			}
			frontier = next;
		}
		dist
	}

	/// The placement number (1-based) of a piece, if placed from the pool.
	pub fn placement_number(&self, piece: PieceId) -> Option<usize> {
		let pos = self.grid.find(piece)?;
		self.order.iter().position(|&p| p == pos).map(|i| i + 1)
	}
}

const ROT_DIRS: &str = "rot's open sides are an L, as in NE, or one side if the other isn't known.";

fn join(probs: &[Problem]) -> String {
	join_with(probs, "; ")
}

fn join_with(probs: &[Problem], sep: &str) -> String {
	probs
		.iter()
		.map(|p| p.to_string())
		.collect::<Vec<_>>()
		.join(sep)
}
