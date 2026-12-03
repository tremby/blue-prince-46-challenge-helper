//! Status checks and quick local advice on the live, possibly partial, grid.
//!
//! Hard rules are enforced at placement time, so a grid built through
//! [`State::place`] can't break them. The checks report what's still
//! pending, what's running out of room, and how the soft preferences are
//! going. The hints are necessary conditions only, not a proof.

use crate::geom::{ALL, CellType, Dir, Dirs, Pos, iter_bits};
use crate::pieces::{
	BAL, BOI, FRZ, GAL, GAR, LAB, LOK, MIR, OBS, PMP, POL, PieceId, RM8, ROT, Role, SAU, UTI,
};
use crate::rules::{self, Budget};
use crate::state::State;
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
	/// Satisfied.
	Sat,
	/// Can't be satisfied any more.
	Violated,
	/// Not decided yet.
	Pending,
	/// A soft preference: information only.
	Note,
}

impl fmt::Display for Status {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		f.pad(match self {
			Status::Sat => "SAT",
			Status::Violated => "VIOLATED",
			Status::Pending => "PENDING",
			Status::Note => "NOTE",
		})
	}
}

/// Empty cells which some reachable cell points at.
pub fn frontier(state: &State) -> u64 {
	let r = state.reach();
	rules::pointed_at(
		rules::effective_conns(&state.grid, r.active),
		r.reachable,
		ALL & !state.grid.filled(),
	)
}

fn cell_list(cells: impl IntoIterator<Item = Pos>) -> String {
	cells
		.into_iter()
		.map(|p| p.to_string())
		.collect::<Vec<_>>()
		.join(", ")
}

fn check_progress(state: &State) -> (Status, String) {
	let r = state.reach();
	let remaining = 45 - state.grid.len();
	if remaining == 0 {
		let unreached = state.grid.filled() & !r.reachable;
		if unreached != 0 {
			return (
				Status::Violated,
				format!(
					"Grid full, but not walkable from an entry: {}.",
					cell_list(iter_bits(unreached))
				),
			);
		}
		return (
			Status::Sat,
			"Grid full, and every cell is walkable from an entry.".into(),
		);
	}
	if frontier(state) == 0 {
		return (
			Status::Violated,
			format!(
				"{remaining} cell(s) left, but no reachable cell has a connection pointing at an empty \
				 one, so nothing more can be placed."
			),
		);
	}
	(
		Status::Pending,
		format!("{}/45 cells filled.", state.grid.len()),
	)
}

pub fn describe_budget(b: &Budget) -> String {
	format!(
		"stubs + 2 * loops = {} + 2 * {} = {}; the finished grid can have at most {} ({}{}).",
		b.stubs,
		b.loops,
		b.used,
		b.cap,
		if b.joined {
			"entries joined"
		} else {
			"entries not joined yet"
		},
		if b.mir_active { ", mir activated" } else { "" }
	)
}

fn check_budget(state: &State) -> (Status, String) {
	let b = rules::budget(&state.grid);
	let status = if b.used > b.cap {
		Status::Violated
	} else if state.grid.len() == 45 {
		Status::Sat
	} else {
		Status::Pending
	};
	(status, describe_budget(&b))
}

fn check_piece(state: &State, p: PieceId) -> (Status, String) {
	if let Some(pos) = state.grid.find(p) {
		return (Status::Sat, format!("{p} placed at {pos}."));
	}
	let room = rules::room_for(&state.grid, p);
	let missing: Vec<&str> = rules::prerequisites(p)
		.iter()
		.filter(|q| !state.grid.has(**q))
		.map(|q| q.short())
		.collect();
	let mut bits = Vec::new();
	if !missing.is_empty() {
		bits.push(format!("waiting for {}", missing.join(", ")));
	}
	if room.is_empty() {
		return (
			Status::Violated,
			format!("{p}: no empty cell left where it's allowed."),
		);
	}
	if room.len() <= 3 {
		bits.push(format!(
			"only {} cell(s) left: {}",
			room.len(),
			cell_list(room)
		));
	}
	let extra = if bits.is_empty() {
		String::new()
	} else {
		format!(" ({})", bits.join("; "))
	};
	(Status::Pending, format!("{p} not placed yet{extra}."))
}

fn check_mir(state: &State) -> (Status, String) {
	let Some(pos) = state.grid.find(MIR) else {
		return check_piece(state, MIR);
	};
	let r = state.reach();
	if let Some((opp, side)) = rules::mir_activation_sides(&state.grid, pos, r.reachable)
		&& r.active & pos.bit() != 0
	{
		return (
			Status::Sat,
			format!(
				"mir at {pos} is activated (accessed via {} and {}).",
				opp.letter(),
				side.letter()
			),
		);
	}
	if rules::mir_activation_possible(&state.grid) {
		(
			Status::Sat,
			format!("mir at {pos} is not activated (it still could be)."),
		)
	} else {
		(
			Status::Sat,
			format!("mir at {pos} is not activated (and now can't be)."),
		)
	}
}

/// Whether rot's open sides, and where the player is, leave reachable
/// cells which can't be walked to now.
fn check_rot(state: &State) -> (Status, String) {
	let Some(pos) = state.grid.find(ROT) else {
		return (Status::Note, "rot not placed yet.".into());
	};
	let open = state.player.rot;
	let cut_off = state.reach().reachable & !state.routes().reachable();
	if cut_off == 0 {
		return (
			Status::Sat,
			format!("rot at {pos} is open on {open}; nothing is cut off."),
		);
	}
	(
		Status::Violated,
		format!(
			"rot at {pos} is open on {open}, so from here you can't walk to {}.",
			cell_list(iter_bits(cut_off))
		),
	)
}

fn early_note(state: &State, p: PieceId) -> (Status, String) {
	match state.placement_number(p) {
		None => (
			Status::Note,
			format!("{p} not placed yet (best placed as early as possible)."),
		),
		Some(n) => (
			Status::Note,
			format!("{p} was placement #{n} (earlier is better)."),
		),
	}
}

fn note_mir_late(state: &State) -> (Status, String) {
	match state.placement_number(MIR) {
		None => (
			Status::Note,
			"mir not placed yet (best placed as late as possible).".into(),
		),
		Some(n) => (
			Status::Note,
			format!("mir was placement #{n} (later is better)."),
		),
	}
}

fn note_bal(state: &State) -> (Status, String) {
	match state.grid.find(BAL) {
		None => (Status::Note, "bal not placed yet.".into()),
		Some(pos) => (
			Status::Note,
			format!(
				"bal at {pos} has been entered {} time(s) so far (fewer and later is better).",
				state.player.bal_entries
			),
		),
	}
}

fn note_frz(state: &State) -> (Status, String) {
	let Some(frz) = state.grid.find(FRZ) else {
		return (
			Status::Note,
			"frz not placed yet (best near sau, or else placed late).".into(),
		);
	};
	let Some(sau) = state.grid.find(SAU) else {
		return (Status::Note, format!("frz at {frz}; sau not placed yet."));
	};
	let d = state.distances_from(&[sau], 0)[frz.index()];
	let d = d.map_or("not connected,".to_string(), |d| d.to_string());
	(
		Status::Note,
		format!("frz is {d} step(s) from sau (shorter is better)."),
	)
}

/// Every check, by name.
pub fn run_all(state: &State) -> Vec<(&'static str, Status, String)> {
	let mut out = vec![
		("progress", check_progress(state)),
		("budget", check_budget(state)),
	];
	for p in [RM8, GAL, GAR, POL, LOK, PMP, SAU, BOI, UTI] {
		out.push((p.short(), check_piece(state, p)));
	}
	out.push(("mir", check_mir(state)));
	out.push(("rot", check_rot(state)));
	out.push(("obs early", early_note(state, OBS)));
	out.push(("lab early", early_note(state, LAB)));
	out.push(("mir late", note_mir_late(state)));
	out.push(("bal", note_bal(state)));
	out.push(("frz", note_frz(state)));
	out.into_iter()
		.map(|(name, (status, msg))| (name, status, msg))
		.collect()
}

// ---- quick local advice -------------------------------------------------------

/// For a cell some filled neighbor points at: the directions a piece there
/// would need to complete those connections, the types left in the pool
/// which could, and those which could only go there by leaving a stub.
pub struct FrontierHint {
	pub pos: Pos,
	pub requested: Dirs,
	pub full: Vec<CellType>,
	pub partial: Vec<CellType>,
}

pub fn frontier_hints(state: &State) -> Vec<FrontierHint> {
	let slack = rules::type_slack(&state.grid);
	let mut out = Vec::new();
	for pos in Pos::all().filter(|&p| !state.grid.is_filled(p)) {
		let requested = Dirs::of(
			&Dir::ALL
				.into_iter()
				.filter(|&d| {
					pos.neighbor(d)
						.is_some_and(|nb| state.grid.points_at(nb, pos))
				})
				.collect::<Vec<_>>(),
		);
		if requested.is_empty() {
			continue;
		}
		let (mut full, mut partial) = (Vec::new(), Vec::new());
		for t in CellType::ALL {
			if slack[t.index()].unplaced == 0 {
				continue;
			}
			let mut oris = t.orientations(pos.allowed_dirs()).peekable();
			if oris.peek().is_none() {
				continue;
			}
			if oris.any(|o| requested.is_subset(o)) {
				full.push(t);
			} else {
				partial.push(t);
			}
		}
		out.push(FrontierHint {
			pos,
			requested,
			full,
			partial,
		});
	}
	out
}

/// Constrained pieces not yet placed, and the empty cells they could still
/// go in, by type and position rule.
pub fn last_chances(state: &State) -> Vec<(PieceId, Vec<Pos>)> {
	PieceId::pool()
		.filter(|&p| p.def().role == Role::Constrained && !state.grid.has(p))
		.map(|p| (p, rules::room_for(&state.grid, p)))
		.collect()
}
