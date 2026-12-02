//! The interactive command line: commands, argument parsing, and
//! completion. Terminal handling lives in main.rs.

use crate::checks;
use crate::draft::{self, Candidate, Fit, Recommendation, Suggestion};
use crate::geom::{CellType, Dir, Dirs, Pos, iter_bits};
use crate::grid::{ENT_POS, FOU_POS, Grid, Occupant};
use crate::pieces::{GAL, OBS, PieceId, RM8, ROT, Role, SPR, STU};
use crate::plan::{self, PlanStep};
use crate::render::{self, RESET};
use crate::rules::{self, Elevator, Hop, Route};
use crate::save;
use crate::search::{self, Limits, Outcome};
use crate::state::{Resources, State, StepSource};
use std::fmt::Write;
use std::time::Duration;

pub const HELP: &str = "\
Commands (short forms in brackets):
  draft [d] [<cell> [from <cell>] | cancel]
      Drafting fills one cell: standing in a cell, you commit to an empty
      one it points at, and it's done when a piece is placed there. The
      cells worth drafting at next (from a quick plan) are numbered on the
      grid, '!' marking where it matters. 'draft' alone says more about
      them; 'draft C5' starts a draft there (walking to the cell to draft
      from), and says what would keep the grid solvable; 'draft cancel'
      drops it (a correction).
  draw <option> [option] [option]
      Record a draw's three options, and get advice: whether each keeps the
      grid solvable as offered, or rotated (with the gems it costs), and
      which to take, or whether to redraw. Some pieces cost gems (unless
      you have the bracelet); those you can't afford are set aside, and
      gems are kept, where possible, for the next two needed pieces which
      cost them. An option is a piece with its
      orientation as offered, as in boi:nes (the connection back can be
      left out, and so can the orientation if only one is possible), or
      'other' for a piece outside the 45; missing options are 'other'.
      Options are separated by spaces, commas, or both. While obs is still
      to place, and an L could go here, it says to redraw (fishing for obs)
      unless obs is offered, or something of priority 2 or more (and if
      you have a gem for obs). With steps critically low (under 5, now or
      within the plan's next 3 placements), it fishes for obs and then pieces giving steps (spr,
      pan, din, lok, pol) which could go here, whatever else is offered;
      under 3, only the latter.
  place [p] <cell> <piece> [dirs] [from <cell>]
      Place a piece in an empty cell. The arguments can come in any order:
      a cell is a letter and a digit, directions are N, E, S, and W (alone or
      combined, as in NE or N,E), and a piece is its short code or long name.
      The piece is placed from a reachable neighbour pointing at the cell,
      and must connect back to it. Without 'from', that's the cell you're
      in if possible, or else the cheapest to walk to; you walk there first.
      Without directions, the orientation is inferred: among those which
      could be placed now, the one matching the most neighbouring
      connections. If several tie, you're asked to choose.
        place A5 S gar
        place gar A5
        place C8 rm8 from B8
  clear [x] [cell or piece ...]
      Return pieces to the pool, by cell or by name; with none, clear
      everything but the fixed cells. Every later placement must still be
      possible without them (perhaps from another source), or nothing is
      cleared. Steps aren't refunded; undo does that.
  undo [u]
      Undo the last change, however many cells it touched, including your
      position, steps, and the elevator.
  show [s]                 Print the grid.
  steps [n | +n | -n]      Show, set, or adjust the step count.
  goto [g] <cell>          Walk somewhere by the cheapest route.
  at <cell>                Say where you are, without spending anything.
  elevator [up | down]     Show or set the elevator.
  pickup <what> <steps>    Record steps picked up (from lunch, dinner, pan,
                           obs, lok, mir, or other). spr's bonus is picked
                           up automatically on first walking into it: as
                           many steps as there are filled cells. gal's key
                           (for rm8) is picked up on first walking into gal.
  pickups                  List the steps picked up.
  res [<resource> <n | +n | -n> ...]
                           Show, set, or adjust resource counts (dice, coins,
                           gems, keys, stars), as in 'res gems 5 keys +1',
                           and whether you have the bracelet, as in
                           'res bracelet yes'. Gems paid for pieces and
                           rotations come off when placing. Counts help
                           weigh choices, but never rule anything out.
  rot [L]                  Show or correct the sides rot can be walked into
                           through: an L like NE, or one side if the other
                           isn't known. Walking out of rot changes them; when
                           placing rot, give its L as offered (place D5 rot NE).
  dist <cell>              The cheapest walk there, and graph distances from
                           C1 and B8.
  status [st]              Pool counts by type.
  pieces [cells] [filter ...]
      List pieces. Filters: fixed, constrained, free, a type letter, placed,
      unplaced. '#' marks fixed pieces and '*' constrained ones.
  info [i] <cell>          About one cell.
  options [o] <cell>       Every type and orientation still possible in an
                           empty cell, given the pool.
  check [c]                Progress, the connection budget, rule pieces still
                           to place and how much room they have, and the soft
                           preferences so far.
  hints                    Quick local advice; necessary conditions only.
  verify [v] [nodes] [seconds] [threads]
      Search for a way to complete the grid (defaults: no node limit, 60
      seconds, a thread per CPU). Reports SAT with a plan, UNSAT if there's
      provably no completion, or UNKNOWN if the budget ran out first.
  apply [a]                Commit the plan from the last verify, as one undo
                           step. Any change to the grid in between
                           invalidates it.
  save <file>, load <file> JSON, including order, sources, and the player.
  help [h, ?]              This text.
  quit [q, exit]           Leave.

Tab completion offers only what could succeed: for place, empty cells
something reachable points at, unplaced pieces, directions, and 'from'
followed by cells which could be placed from; for clear, what's on the
board.";

/// What's been checked for a drafted cell: the placement order, cell, and
/// cell drafted from it was for, and the results.
type FitsCache = (Vec<Pos>, Pos, Pos, Vec<(Candidate, Fit)>);

pub enum Flow {
	Continue,
	Quit,
}

pub struct Repl {
	pub state: State,
	/// The plan from the last verify, and the state version it was for.
	pending: Option<(u64, Vec<PlanStep>)>,
	/// Terminal width, for laying out the grid and the pool side by side.
	pub width: usize,
	/// Cells to draft at next, or why there are none, for a state version.
	suggested: Option<(u64, Result<Vec<Suggestion>, String>)>,
	/// What's been checked for the drafted cell, for a grid and draft.
	fits: Option<FitsCache>,
	/// The pieces of the last quick plan, in order: what's expected next.
	plan_order: Vec<PieceId>,
	/// The fewest steps the last quick plan expects to have over its next
	/// few placements.
	plan_lowest: Option<i32>,
}

impl Default for Repl {
	fn default() -> Repl {
		Repl::new()
	}
}

type Out<'a> = &'a mut String;
type CmdResult = Result<(), String>;

type Command = fn(&mut Repl, &[String], Out) -> CmdResult;

const COMMANDS: &[(&str, Command)] = &[
	("place", Repl::cmd_place),
	("p", Repl::cmd_place),
	("clear", Repl::cmd_clear),
	("x", Repl::cmd_clear),
	("undo", Repl::cmd_undo),
	("u", Repl::cmd_undo),
	("show", Repl::cmd_show),
	("s", Repl::cmd_show),
	("status", Repl::cmd_status),
	("st", Repl::cmd_status),
	("pieces", Repl::cmd_pieces),
	("cells", Repl::cmd_pieces),
	("info", Repl::cmd_info),
	("i", Repl::cmd_info),
	("options", Repl::cmd_options),
	("o", Repl::cmd_options),
	("dist", Repl::cmd_dist),
	("steps", Repl::cmd_steps),
	("goto", Repl::cmd_goto),
	("g", Repl::cmd_goto),
	("at", Repl::cmd_at),
	("elevator", Repl::cmd_elevator),
	("rot", Repl::cmd_rot),
	("pickup", Repl::cmd_pickup),
	("draft", Repl::cmd_draft),
	("d", Repl::cmd_draft),
	("draw", Repl::cmd_draw),
	("pickups", Repl::cmd_pickups),
	("res", Repl::cmd_res),
	("resources", Repl::cmd_res),
	("check", Repl::cmd_check),
	("c", Repl::cmd_check),
	("hints", Repl::cmd_hints),
	("verify", Repl::cmd_verify),
	("v", Repl::cmd_verify),
	("apply", Repl::cmd_apply),
	("a", Repl::cmd_apply),
	("save", Repl::cmd_save),
	("load", Repl::cmd_load),
];

const CONTROL_WORDS: &[&str] = &["help", "h", "?", "quit", "exit", "q"];
const FILTER_WORDS: &[&str] = &[
	"fixed",
	"constrained",
	"free",
	"placed",
	"unplaced",
	"x",
	"t",
	"i",
	"l",
	"d",
];

/// Split a command line into words, honoring quotes and backslashes.
pub fn split_words(line: &str) -> Result<Vec<String>, String> {
	let mut words = Vec::new();
	let mut word = String::new();
	let mut in_word = false;
	let mut quote: Option<char> = None;
	let mut chars = line.chars();
	while let Some(c) = chars.next() {
		match (quote, c) {
			(Some(q), c) if c == q => quote = None,
			(Some('"'), '\\') | (None, '\\') => {
				word.push(chars.next().ok_or("No escaped character")?);
				in_word = true;
			}
			(Some(_), c) => word.push(c),
			(None, '"' | '\'') => {
				quote = Some(c);
				in_word = true;
			}
			(None, c) if c.is_whitespace() => {
				if in_word {
					words.push(std::mem::take(&mut word));
					in_word = false;
				}
			}
			(None, c) => {
				word.push(c);
				in_word = true;
			}
		}
	}
	if quote.is_some() {
		return Err("No closing quotation".into());
	}
	if in_word {
		words.push(word);
	}
	Ok(words)
}

/// What a `place` argument looks like.
enum Token {
	Cell(Pos),
	Dirs(Dirs),
	Piece(PieceId),
	Unknown,
}

fn classify(token: &str) -> Token {
	let t = token.trim();
	let b = t.as_bytes();
	if b.len() == 2
		&& "ABCDEabcde".contains(b[0] as char)
		&& b[1].is_ascii_digit()
		&& let Ok(p) = Pos::parse(t)
	{
		return Token::Cell(p);
	}
	if let Ok(d) = Dirs::parse(t) {
		return Token::Dirs(d);
	}
	if let Ok(p) = PieceId::resolve(t) {
		return Token::Piece(p);
	}
	Token::Unknown
}

fn piece_tag(p: PieceId) -> String {
	format!("{p} ({})", p.def().long)
}

fn route_str(path: &[(Pos, Hop)]) -> String {
	let mut out = path[0].0.to_string();
	for &(pos, how) in &path[1..] {
		out += if how == Hop::Fast { " >> " } else { " > " };
		out += &pos.to_string();
	}
	out
}

fn walked(route: &Route) -> String {
	let bal = if route.bal_entries > 0 {
		format!(", entering bal {} time(s)", route.bal_entries)
	} else {
		String::new()
	};
	format!(
		"Walked {}: {} step(s){bal}.",
		route_str(&route.path),
		route.steps
	)
}

/// rot's open sides, as words.
fn rot_open(open: Dirs) -> String {
	match open.len() {
		0 => "closed on every side".into(),
		1 => format!("open on {} (and one side next to it, not yet known)", open),
		_ => format!("open on {}", open),
	}
}

fn capitalize(s: &str) -> String {
	let mut c = s.chars();
	c.next()
		.map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn suggestion_str(s: &Suggestion) -> String {
	let mark = if s.important { " (matters)" } else { "" };
	let key = if s.piece == RM8 { " with the key" } else { "" };
	format!("{} from {} for {}{key}{mark}", s.cell, s.from, s.piece)
}

fn arg_cell(args: &[String], usage: &str) -> Result<Pos, String> {
	Pos::parse(args.first().ok_or_else(|| format!("Usage: {usage}"))?)
}

fn sorted_dirs(d: Dirs) -> String {
	let mut v: Vec<char> = d.iter().map(Dir::letter).collect();
	v.sort();
	v.into_iter()
		.map(String::from)
		.collect::<Vec<_>>()
		.join(",")
}

impl Repl {
	pub fn new() -> Repl {
		Repl {
			state: State::new(),
			pending: None,
			suggested: None,
			fits: None,
			plan_order: Vec::new(),
			plan_lowest: None,
			width: 80,
		}
	}

	/// Run one command line, writing what it prints to `out`.
	pub fn execute(&mut self, line: &str, out: Out) -> Flow {
		let words = match split_words(line) {
			Ok(w) => w,
			Err(e) => {
				let _ = writeln!(out, "Parse error: {e}");
				return Flow::Continue;
			}
		};
		let Some(cmd) = words.first().map(|w| w.to_lowercase()) else {
			return Flow::Continue;
		};
		match cmd.as_str() {
			"quit" | "exit" | "q" => return Flow::Quit,
			"help" | "h" | "?" => {
				let _ = writeln!(out, "{HELP}");
				return Flow::Continue;
			}
			_ => {}
		}
		match COMMANDS.iter().find(|(name, _)| *name == cmd) {
			None => {
				let _ = writeln!(out, "Unknown command {cmd:?}. Type 'help'.");
			}
			Some((_, f)) => {
				if let Err(e) = f(self, &words[1..], out) {
					let _ = writeln!(out, "Error: {e}");
				}
			}
		}
		Flow::Continue
	}

	fn player_str(&self) -> String {
		let p = &self.state.player;
		let rot = match self.state.grid.find(ROT) {
			Some(pos) => format!("; rot at {pos} {}", rot_open(p.rot)),
			None => String::new(),
		};
		let key = if p.gal_key {
			"; gal's key held"
		} else if self.state.grid.has(GAL) && !self.state.grid.has(RM8) {
			"; gal's key not taken yet"
		} else {
			""
		};
		let spr = if p.spr_entered {
			"; spr's bonus taken"
		} else if self.state.grid.has(SPR) {
			"; spr's bonus not taken yet"
		} else {
			""
		};
		format!(
			"You're in {} with {} step(s) left; elevator {}; bal entered {} time(s){rot}{spr}{key}.",
			p.pos, p.steps, p.elevator, p.bal_entries
		)
	}

	// ---- place ----

	/// Among the orientations of `piece` at `pos` (those which could be
	/// placed now, if any), the one matching the most neighboring
	/// connections: (best if unique, its score, the tied ones otherwise).
	fn infer_orientation(&self, pos: Pos, piece: PieceId) -> (Option<Dirs>, u32, Vec<Dirs>) {
		let mut oris: Vec<Dirs> = piece.ctype().orientations(pos.allowed_dirs()).collect();
		let legal: Vec<Dirs> = oris
			.iter()
			.copied()
			.filter(|&o| !self.state.legal_sources(pos, o, piece).is_empty())
			.collect();
		if !legal.is_empty() {
			oris = legal;
		}
		if oris.is_empty() {
			return (None, 0, Vec::new());
		}
		let score = |o: Dirs| o.iter().filter(|&d| self.matches(pos, d)).count() as u32;
		let best = oris.iter().map(|&o| score(o)).max().unwrap();
		let tied: Vec<Dirs> = oris.into_iter().filter(|&o| score(o) == best).collect();
		if tied.len() == 1 {
			(Some(tied[0]), best, Vec::new())
		} else {
			(None, best, tied)
		}
	}

	/// Whether the neighbor of `pos` in direction `d` points at it.
	fn matches(&self, pos: Pos, d: Dir) -> bool {
		pos.neighbor(d)
			.is_some_and(|nb| self.state.grid.points_at(nb, pos))
	}

	fn cmd_place(&mut self, args: &[String], out: Out) -> CmdResult {
		if args.is_empty() {
			return Err(
				"Usage: place <cell> <piece> [dirs] [from <cell>] (any order; see 'help')".into(),
			);
		}
		let mut args: Vec<String> = args.to_vec();
		let mut source = None;
		if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("from")) {
			let cell = args
				.get(i + 1)
				.ok_or("'from' needs a cell after it, e.g. 'from C1'.")?;
			source = Some(Pos::parse(cell)?);
			args.drain(i..i + 2);
		}
		let (mut cell, mut piece, mut dirs) = (None, None, Dirs::NONE);
		let (mut extra_cells, mut extra_pieces, mut unknown) = (vec![], vec![], vec![]);
		for a in &args {
			match classify(a) {
				Token::Cell(p) if cell.is_none() => cell = Some(p),
				Token::Cell(_) => extra_cells.push(a.clone()),
				Token::Dirs(d) => dirs = dirs.or(d),
				Token::Piece(p) if piece.is_none() => piece = Some(p),
				Token::Piece(_) => extra_pieces.push(a.clone()),
				Token::Unknown => unknown.push(format!("{a:?}")),
			}
		}

		let mut note = None;
		// Within a draft: the drafted cell, and a piece's orientation as
		// last drawn.
		if let Some(d) = &self.state.draft {
			cell = cell.or(Some(d.cell));
			let drawn = d
				.draws
				.last()
				.and_then(|dr| dr.iter().flatten().find(|(q, _)| Some(*q) == piece));
			if dirs.is_empty()
				&& let Some(&(_, o)) = drawn
			{
				dirs = o;
				note = Some(format!("orientation {o}, as drawn"));
			}
		}
		if dirs.is_empty()
			&& unknown.is_empty()
			&& extra_cells.is_empty()
			&& extra_pieces.is_empty()
			&& let (Some(pos), Some(p)) = (cell, piece)
		{
			let (best, score, tied) = self.infer_orientation(pos, p);
			if let Some(o) = best {
				dirs = o;
				note = Some(if score > 0 {
					let from: Vec<String> = o
						.iter()
						.filter(|&d| self.matches(pos, d))
						.map(|d| pos.neighbor(d).unwrap().to_string())
						.collect();
					format!(
						"orientation inferred as {o}, matching connections from {}",
						from.join(", ")
					)
				} else {
					format!("orientation inferred as {o}, the only one which fits here")
				});
			} else if !tied.is_empty() {
				let opts: Vec<String> = tied.iter().map(|o| o.to_string()).collect();
				return Err(format!(
					"Can't infer an orientation for {p} at {pos}: {} orientations tie for the most matched \
					 connections ({score}); please give one: {}.",
					tied.len(),
					opts.join(", ")
				));
			}
		}

		let mut problems = Vec::new();
		if !unknown.is_empty() {
			problems.push(format!(
				"don't recognize {} as a cell, direction, or piece",
				unknown.join(", ")
			));
		}
		if !extra_cells.is_empty() {
			problems.push(format!(
				"more than one cell given (extra: {})",
				extra_cells.join(", ")
			));
		}
		if !extra_pieces.is_empty() {
			problems.push(format!(
				"more than one piece given (extra: {})",
				extra_pieces.join(", ")
			));
		}
		if cell.is_none() {
			problems.push("no cell given (e.g. A5)".into());
		}
		if dirs.is_empty() {
			problems
				.push("no direction given (e.g. N, S, E, W), and none could be inferred".into());
		}
		if piece.is_none() {
			problems.push("no piece given (e.g. gar, garage)".into());
		}
		if !problems.is_empty() {
			return Err(format!(
				"Usage: place <cell> <piece> [dirs]: {}.",
				problems.join("; ")
			));
		}
		let (pos, piece) = (cell.unwrap(), piece.unwrap());
		let gems_before = self.state.resources.get("gems");
		let (src, route) = self.state.place(pos, dirs, piece, source)?;
		let paid = gems_before - self.state.resources.get("gems");
		let dirs = self.state.grid.dirs(pos);
		let t = dirs.cell_type().map_or("?".into(), |t| t.to_string());
		let _ = write!(
			out,
			"Placed {pos} as {t} {dirs} [{}] from {src}.",
			piece_tag(piece)
		);
		if piece == ROT {
			let _ = write!(out, " It's {}.", rot_open(self.state.player.rot));
			if self.state.player.rot.len() == 1 {
				let _ = write!(out, " Give its other open side with 'rot', as in 'rot NE'.");
			}
		}
		if let Some(n) = note {
			let _ = write!(out, "  ({n})");
		}
		let _ = writeln!(out);
		if let Some(r) = route {
			let _ = writeln!(out, "{}", walked(&r));
		}
		if paid > 0 {
			let left = self.state.resources.get("gems");
			let _ = writeln!(
				out,
				"Paid {paid} gem{}; {left} left.",
				if paid == 1 { "" } else { "s" }
			);
		}
		self.cmd_show(&[], out)
	}

	// ---- clear and undo ----

	fn clear_target(&self, token: &str) -> Result<Pos, String> {
		if token.len() == 2 {
			let pos = Pos::parse(token)?;
			let c = self
				.state
				.grid
				.get(pos)
				.ok_or_else(|| format!("{pos} is already empty."))?;
			if c.is_fixed() {
				return Err(format!("{pos} is a fixed cell and cannot be cleared."));
			}
			return Ok(pos);
		}
		let p = PieceId::resolve(token)?;
		if p.is_fixed() {
			return Err(format!("{token} is a fixed piece and cannot be cleared."));
		}
		self.state
			.grid
			.find(p)
			.ok_or_else(|| format!("{token} ({p}) is not currently placed anywhere."))
	}

	fn cmd_clear(&mut self, args: &[String], out: Out) -> CmdResult {
		if args.is_empty() {
			let targets = self.state.order.clone();
			if targets.is_empty() {
				let _ = writeln!(
					out,
					"Nothing to clear: the grid only has the fixed cells on it."
				);
				return Ok(());
			}
			self.state.clear_many(&targets)?;
			let _ = writeln!(
				out,
				"Cleared the entire grid: {} cell(s) returned to the pool (fixed cells kept). Undo reverts \
				 all of it in one step.",
				targets.len()
			);
			return self.cmd_show(&[], out);
		}
		let mut targets = Vec::new();
		for a in args {
			let pos = self.clear_target(a)?;
			if targets.contains(&pos) {
				return Err(format!(
					"{a:?} refers to {pos}, which another argument already targets."
				));
			}
			targets.push(pos);
		}
		let removed = self.state.clear_many(&targets)?;
		if let [(pos, prev)] = removed.as_slice() {
			let t = prev.dirs.cell_type().unwrap();
			let p = prev.occ.piece().unwrap();
			let _ = writeln!(
				out,
				"Cleared {pos}: was {t} {} [{}]. Returned to the pool.",
				prev.dirs,
				piece_tag(p)
			);
		} else {
			let list: Vec<String> = removed
				.iter()
				.map(|(p, c)| format!("{p} [{}]", c.occ))
				.collect();
			let _ = writeln!(
				out,
				"Cleared {} cell(s) in one step: {}. Returned to the pool.",
				removed.len(),
				list.join(", ")
			);
		}
		self.cmd_show(&[], out)
	}

	fn cmd_undo(&mut self, _: &[String], out: Out) -> CmdResult {
		let changed = self.state.undo()?;
		let _ = match changed.as_slice() {
			[] => writeln!(out, "Undid the last change."),
			[p] => writeln!(out, "Undid the last change, at {p}."),
			_ => {
				let cells: Vec<String> = changed.iter().map(|p| p.to_string()).collect();
				writeln!(
					out,
					"Undid the last change ({} cells in one step): {}.",
					changed.len(),
					cells.join(", ")
				)
			}
		};
		self.cmd_show(&[], out)
	}

	// ---- looking at things ----

	pub fn show_grid(&self, grid: &Grid, out: Out) {
		self.show_grid_marked(grid, &[], out);
	}

	pub fn show_grid_marked(&self, grid: &Grid, marks: &[(Pos, &str)], out: Out) {
		const GRID_WIDTH: usize = 32;
		let min_width = GRID_WIDTH + 1 + "\"X\" remaining: nn".len();
		let gap = (self.width.saturating_sub(min_width)).clamp(1, 2);
		let status_width = self.width.max(min_width) - gap - GRID_WIDTH;
		let grid_lines = render::render_marked(grid, marks);
		let mut status = Vec::new();
		for (i, t) in CellType::ALL.into_iter().enumerate() {
			if i > 0 {
				status.push(String::new());
			}
			status.extend(render::remaining_lines(grid, t, status_width));
		}
		if status.len() < grid_lines.len() {
			let pad = (grid_lines.len() - status.len()).div_ceil(2);
			status.splice(0..0, std::iter::repeat_n(String::new(), pad));
		}
		for i in 0..grid_lines.len().max(status.len()) {
			let g = grid_lines.get(i).map_or("", String::as_str);
			let s = status.get(i).map_or("", String::as_str);
			let pad = GRID_WIDTH.saturating_sub(render::visible_width(g));
			let line = format!("{g}{:pad$}{:gap$}{s}", "", "");
			let _ = writeln!(out, "{}", line.trim_end());
		}
	}

	fn cmd_show(&mut self, _: &[String], out: Out) -> CmdResult {
		let labels: Vec<(Pos, String)> = match &self.state.draft {
			Some(d) => vec![(d.cell, "<>".to_string())],
			None => match self.suggest() {
				Ok(list) => list
					.iter()
					.enumerate()
					.map(|(i, s)| {
						(
							s.cell,
							format!("{}{}", i + 1, if s.important { "!" } else { "" }),
						)
					})
					.collect(),
				Err(_) => Vec::new(),
			},
		};
		let marks: Vec<(Pos, &str)> = labels.iter().map(|(p, l)| (*p, l.as_str())).collect();
		self.show_grid_marked(&self.state.grid, &marks, out);
		let _ = writeln!(out, "{}", self.player_str());
		let _ = writeln!(out, "{}", self.resources_str());
		match &self.state.draft {
			Some(d) => {
				let _ = writeln!(
					out,
					"Drafting {} from {} ({} draw(s) recorded); 'draw' records a draw's options.",
					d.cell,
					d.from,
					d.draws.len()
				);
			}
			None => {
				let _ = match self.suggest() {
					Ok(list) if !list.is_empty() => {
						let items: Vec<String> = list.iter().map(suggestion_str).collect();
						writeln!(out, "Draft next: {}.", items.join("; "))
					}
					Ok(_) => Ok(()),
					Err(e) => writeln!(out, "{e}"),
				};
			}
		}
		Ok(())
	}

	/// Cells to draft at next, from a quick plan, cached until the state
	/// changes.
	fn suggest(&mut self) -> Result<Vec<Suggestion>, String> {
		let version = self.state.version;
		if let Some((v, s)) = &self.suggested
			&& *v == version
		{
			return s.clone();
		}
		self.plan_lowest = None;
		let result = if self.state.grid.len() == 45 {
			Ok(Vec::new())
		} else {
			let limits = Limits {
				nodes: u64::MAX,
				time: Duration::from_secs(1),
				workers: search::default_workers(),
			};
			let v = search::verify(&self.state.grid, self.state.player, limits);
			match (v.plan, v.result.outcome) {
				(Some(plan), _) => {
					self.plan_order = plan.steps.iter().filter_map(|st| st.occ.piece()).collect();
					self.plan_lowest = plan
						.steps
						.iter()
						.take(draft::NEAR_STEPS)
						.map(|st| st.steps_left)
						.min();
					Ok(draft::suggestions(&plan, 3))
				}
				(None, Outcome::Unsat) => Err("No way to complete the grid from here.".into()),
				(None, Outcome::Sat(_)) => Err(v.result.note),
				(None, Outcome::Unknown) => {
					Err("No plan found within a second; try 'verify'.".into())
				}
			}
		};
		self.suggested = Some((version, result.clone()));
		result
	}

	/// What's been checked for the open draft's cell, checking it if need
	/// be.
	fn draft_fits(&mut self) -> Vec<(Candidate, Fit)> {
		let d = self.state.draft.clone().unwrap();
		if let Some((order, cell, from, fits)) = &self.fits
			&& *order == self.state.order
			&& *cell == d.cell
			&& *from == d.from
		{
			return fits.clone();
		}
		let cands = draft::candidates(&self.state, d.cell, d.from);
		let fits = draft::check(&self.state.grid, d.cell, d.from, &cands);
		self.fits = Some((self.state.order.clone(), d.cell, d.from, fits.clone()));
		fits
	}

	/// What to look for in the open draft.
	fn look_for(&mut self, out: Out) {
		let fits = self.draft_fits();
		let mut groups: Vec<(Fit, String, Vec<Dirs>)> = Vec::new();
		for (c, fit) in &fits {
			let label = match c.occ {
				Occupant::Any(t) => t.to_string(),
				Occupant::Piece(p) => p.to_string(),
			};
			match groups.iter_mut().find(|(f, l, _)| f == fit && *l == label) {
				Some(g) => g.2.push(c.dirs),
				None => groups.push((*fit, label, vec![c.dirs])),
			}
		}
		let notable = |t: CellType| -> String {
			let mut ps: Vec<PieceId> = PieceId::pool()
				.filter(|&p| p.ctype() == t && !self.state.grid.has(p) && plan::priority(p) > 0.0)
				.filter(|p| !rules::HARD_RULE_PIECES.contains(p))
				.collect();
			ps.sort_by(|a, b| plan::priority(*b).total_cmp(&plan::priority(*a)));
			if ps.is_empty() {
				String::new()
			} else {
				let names: Vec<&str> = ps.iter().map(|p| p.short()).collect();
				format!(" (notably {})", names.join(", "))
			}
		};
		for (fit, heading) in [
			(Fit::Solvable, "Keeps the grid solvable:"),
			(Fit::Unsolvable, "Would make it unsolvable:"),
			(
				Fit::Unknown,
				"Undecided within a second, so most likely unsolvable:",
			),
		] {
			let lines: Vec<String> = groups
				.iter()
				.filter(|(f, ..)| *f == fit)
				.map(|(_, label, dirs)| {
					let ds: Vec<String> = dirs.iter().map(|d| d.to_string()).collect();
					let extra = match CellType::from_letter(label.chars().next().unwrap()) {
						Some(t) if label.len() == 1 && fit == Fit::Solvable => notable(t),
						_ => String::new(),
					};
					format!("  {label:4} {}{extra}", ds.join(", "))
				})
				.collect();
			if !lines.is_empty() {
				let _ = writeln!(out, "{heading}\n{}", lines.join("\n"));
			}
		}
		if fits.is_empty() {
			let _ = writeln!(out, "Nothing left in the pool can go here.");
		}
		if fits
			.iter()
			.any(|(c, f)| c.occ == Occupant::Piece(RM8) && *f == Fit::Solvable)
		{
			let _ = writeln!(
				out,
				"rm8 is never drawn: if this edge is locked, place it with gal's key ('place rm8'){}.",
				if self.state.player.gal_key {
					""
				} else {
					"; you'd need to fetch the key from gal first"
				}
			);
		}
	}

	fn cmd_draft(&mut self, args: &[String], out: Out) -> CmdResult {
		match args.first().map(|a| a.to_lowercase()).as_deref() {
			None => match self.state.draft.clone() {
				Some(d) => {
					let _ = writeln!(out, "Drafting {} from {}.", d.cell, d.from);
					self.look_for(out);
				}
				None => {
					let list = self.suggest()?;
					if list.is_empty() {
						let _ = writeln!(out, "Nothing left to draft.");
					}
					for (i, s) in list.iter().enumerate() {
						let _ = writeln!(
							out,
							"  {}. {} from {}: the plan has {} ({}) there{}{}.",
							i + 1,
							s.cell,
							s.from,
							s.piece,
							s.dirs,
							if s.important { ", which matters" } else { "" },
							if s.piece == RM8 {
								" (placed with gal's key, if the edge is locked)"
							} else {
								""
							}
						);
					}
				}
			},
			Some("cancel") => {
				self.state.cancel_draft()?;
				let _ = writeln!(out, "Draft cancelled.");
			}
			Some(_) => {
				let cell = Pos::parse(&args[0])?;
				let from = match args.get(1).map(|a| a.to_lowercase()).as_deref() {
					None => None,
					Some("from") => Some(Pos::parse(
						args.get(2).ok_or("'from' needs a cell after it.")?,
					)?),
					Some(_) => return Err("Usage: draft [<cell> [from <cell>] | cancel]".into()),
				};
				let (from, route) = self.state.start_draft(cell, from)?;
				if let Some(r) = route {
					let _ = writeln!(out, "{}", walked(&r));
				}
				let _ = writeln!(out, "Drafting {cell} from {from}.");
				if let Ok(list) = self.suggest_for_draft(cell) {
					let _ = writeln!(out, "{list}");
				}
				self.look_for(out);
			}
		}
		Ok(())
	}

	/// The ways to redraw available by the player's counts.
	fn redraw_ways(&self) -> Vec<String> {
		let r = &self.state.resources;
		let mut ways = Vec::new();
		if r.get("dice") > 0 {
			ways.push(format!("a die (you have {})", r.get("dice")));
		}
		if self.state.grid.has(OBS) && r.get("stars") > 0 {
			ways.push(format!("a star (you have {})", r.get("stars")));
		}
		if self.state.grid.has(STU) && r.get("gems") > 0 {
			ways.push(format!("a gem (you have {})", r.get("gems")));
		}
		ways
	}

	/// What the plan made before the draft has at `cell`, if anything.
	fn suggest_for_draft(&self, cell: Pos) -> Result<String, ()> {
		let (_, Ok(list)) = self.suggested.as_ref().ok_or(())? else {
			return Err(());
		};
		let s = list.iter().find(|s| s.cell == cell).ok_or(())?;
		Ok(format!("The plan had {} ({}) here.", s.piece, s.dirs))
	}

	fn cmd_draw(&mut self, args: &[String], out: Out) -> CmdResult {
		let options = draft::parse_draw(&self.state, args)?;
		self.state.record_draw(options)?;
		let mut fits = self.draft_fits();
		let advice = draft::advise(&self.state, &options, &mut fits);
		if let Some(cache) = self.fits.as_mut() {
			cache.3 = fits;
		}
		let fit_str = |f: Fit| match f {
			Fit::Solvable => "keeps it solvable",
			Fit::Unsolvable => "makes it unsolvable",
			Fit::Unknown => "undecided (most likely unsolvable)",
		};
		let gems = draft::Gems::new(&self.state, &self.plan_order);
		let afford = |piece: PieceId, rotate: u32| {
			let spend = gems.spend(piece, rotate);
			if spend > gems.have {
				", but you can't afford it by your counts"
			} else {
				""
			}
		};
		let mut advice_iter = advice.iter();
		for (i, opt) in options.iter().enumerate() {
			let line = match opt {
				None => "other".to_string(),
				Some(_) => {
					let a = advice_iter.next().unwrap();
					let parts: Vec<String> = a
						.choices
						.iter()
						.map(|&(d, g, f)| {
							let how = match g {
								0 if d == a.choices[0].0 => format!("{d} as offered"),
								0 => format!("rotated to {d}, free from rot,"),
								g => format!(
									"rotated to {d} ({g} gem{})",
									if g == 1 { "" } else { "s" }
								),
							};
							format!("{how} {}{}", fit_str(f), afford(a.piece, g))
						})
						.collect();
					let cost = match (gems.bracelet, a.piece.def().cost) {
						(true, _) | (_, 0) => String::new(),
						(false, c) => format!(" (costs {c} gem{})", if c == 1 { "" } else { "s" }),
					};
					format!("{}{cost}: {}", a.piece, parts.join("; "))
				}
			};
			let _ = writeln!(out, "  {}. {line}", i + 1);
		}
		let fits = &self.fits.as_ref().unwrap().3;
		let steps = self.state.player.steps;
		let lowest = self.plan_lowest.map_or(steps, |l| l.min(steps));
		let fish = draft::fishing(&self.state, fits, lowest);
		let take_str = |piece: PieceId, dirs: Dirs, gems: u32| {
			let rotate = match gems {
				0 => String::new(),
				g => format!(
					", rotated to {dirs} ({g} gem{})",
					if g == 1 { "" } else { "s" }
				),
			};
			format!("take {piece}{rotate}: place {piece} {dirs}")
		};
		let ways = self.redraw_ways();
		let by_counts = if ways.is_empty() {
			" (by your counts you can't)".to_string()
		} else {
			format!(", with {}", ways.join(", or "))
		};
		let rec = draft::recommend(&advice, &fish, &gems);
		let _ = match &rec {
			Recommendation::Take { piece, dirs, gems } => {
				writeln!(out, "{}.", capitalize(&take_str(*piece, *dirs, *gems)))
			}
			Recommendation::Redraw => writeln!(
				out,
				"Nothing offered keeps the grid solvable: redraw{by_counts}. Otherwise take an \
				 undecided option if there is one."
			),
			Recommendation::Fish { targets, fallback } => {
				let otherwise = match fallback {
					Some((p, d, g)) => format!("If you can't, {}.", take_str(*p, *d, *g)),
					None => "If you can't, nothing offered keeps the grid solvable.".into(),
				};
				let names: Vec<&str> = targets.iter().map(|p| p.short()).collect();
				let names = match names.split_last() {
					Some((last, [])) => last.to_string(),
					Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
					None => unreachable!("fishing for nothing"),
				};
				let why = if fish.unless.is_none() {
					" (steps are low)"
				} else {
					""
				};
				writeln!(
					out,
					"Redraw, fishing for {names}{why}{by_counts}. {otherwise}"
				)
			}
		};
		// Gems kept for the next needed pieces, besides any piece to take.
		let (taking, left) = match rec {
			Recommendation::Take { piece, gems: g, .. } => {
				(Some(piece), gems.have - gems.spend(piece, g))
			}
			_ => (None, gems.have),
		};
		let (reserve, for_pieces) = gems.reserve(taking);
		if reserve > 0 {
			let names: Vec<&str> = for_pieces.iter().map(|p| p.short()).collect();
			let names = names.join(" and ");
			let count = format!("{left} gem{}", if left == 1 { "" } else { "s" });
			let lead = match taking {
				Some(_) => format!("That leaves {count}"),
				None => format!("You have {count}"),
			};
			let _ = if left >= reserve {
				writeln!(out, "{lead}, enough for {names} ({reserve}).")
			} else {
				writeln!(out, "{lead}, short of the {reserve} for {names}.")
			};
		}
		Ok(())
	}

	fn cmd_status(&mut self, _: &[String], out: Out) -> CmdResult {
		for t in CellType::ALL {
			let of_type = |role: Role| {
				PieceId::pool().filter(move |p| p.ctype() == t && p.def().role == role)
			};
			let free: Vec<PieceId> = of_type(Role::Free).collect();
			let free_left = free.iter().filter(|p| !self.state.grid.has(**p)).count();
			let list = |placed: bool| {
				let mut v: Vec<&str> = of_type(Role::Constrained)
					.filter(|p| self.state.grid.has(*p) == placed)
					.map(|p| p.short())
					.collect();
				v.sort();
				if v.is_empty() {
					"-".to_string()
				} else {
					v.join(", ")
				}
			};
			let _ = writeln!(
				out,
				"{t}: free remaining {free_left}/{}; constrained placed: {}; constrained pending: {}",
				free.len(),
				list(true),
				list(false)
			);
		}
		let filled = self.state.grid.len();
		let _ = writeln!(
			out,
			"\nFilled {filled}/45 cells ({} remaining). Use 'pieces' for the full roster.",
			45 - filled
		);
		Ok(())
	}

	fn cmd_pieces(&mut self, args: &[String], out: Out) -> CmdResult {
		let filters: Vec<String> = args.iter().map(|a| a.to_lowercase()).collect();
		let role_filter = filters.iter().find_map(|f| match f.as_str() {
			"fixed" => Some(Role::Fixed),
			"constrained" => Some(Role::Constrained),
			"free" => Some(Role::Free),
			_ => None,
		});
		let type_filter = filters.iter().find_map(|f| {
			if f.len() == 1 {
				CellType::from_letter(f.chars().next()?)
			} else {
				None
			}
		});
		let placed_only = filters.iter().any(|f| f == "placed");
		let unplaced_only = filters.iter().any(|f| f == "unplaced");
		for (role, name, mark) in [
			(Role::Fixed, "FIXED", '#'),
			(Role::Constrained, "CONSTRAINED", '*'),
			(Role::Free, "FREE", ' '),
		] {
			if role_filter.is_some_and(|r| r != role) {
				continue;
			}
			let mut items: Vec<PieceId> = PieceId::all().filter(|p| p.def().role == role).collect();
			items.sort_by_key(|p| (p.ctype(), p.short()));
			let shown: Vec<String> = items
				.iter()
				.filter(|p| type_filter.is_none_or(|t| p.ctype() == t))
				.filter(|p| {
					let placed = self.state.grid.has(**p);
					!(placed_only && !placed || unplaced_only && placed)
				})
				.map(|&p| {
					let at = self
						.state
						.grid
						.find(p)
						.map_or("-".to_string(), |pos| pos.to_string());
					format!(
						"  {mark} {:4} {:18} ({})  -> {at}",
						p.short(),
						p.def().long,
						p.ctype()
					)
				})
				.collect();
			if !shown.is_empty() {
				let _ = writeln!(out, "-- {name} ({}/{} shown) --", shown.len(), items.len());
				let _ = writeln!(out, "{}", shown.join("\n"));
			}
		}
		Ok(())
	}

	fn cmd_info(&mut self, args: &[String], out: Out) -> CmdResult {
		let pos = arg_cell(args, "info <cell>")?;
		let Some(c) = self.state.grid.get(pos) else {
			let _ = writeln!(out, "{pos}: empty");
			return Ok(());
		};
		let p = c.occ.piece().unwrap();
		let t = c.dirs.cell_type().unwrap();
		let mut line = format!("{pos}: {t} {}, {}", c.dirs, piece_tag(p));
		match p.def().role {
			Role::Fixed => line += " [fixed]",
			Role::Constrained => line += " <constrained>",
			Role::Free => line += " <free>",
		}
		if let (Some(n), Some(from)) = (self.state.placement_number(p), c.from) {
			line += &format!(", placement #{n} from {from}");
		}
		let _ = writeln!(out, "{line}");
		Ok(())
	}

	fn cmd_options(&mut self, args: &[String], out: Out) -> CmdResult {
		let pos = arg_cell(args, "options <cell>")?;
		if let Some(c) = self.state.grid.get(pos) {
			let p = c.occ.piece().unwrap();
			if c.is_fixed() {
				let _ = writeln!(out, "{pos} is a fixed cell ({p}): nothing to place there.");
			} else {
				let _ = writeln!(
					out,
					"{pos} already holds {}. 'clear {pos}' first to see fresh options.",
					piece_tag(p)
				);
			}
			return Ok(());
		}
		let incoming: Vec<Dir> = Dir::ALL
			.into_iter()
			.filter(|&d| self.matches(pos, d))
			.collect();
		if incoming.is_empty() {
			let _ = writeln!(
				out,
				"{pos}: empty. No neighbour has a connection pointing here."
			);
		} else {
			let desc: Vec<String> = incoming
				.iter()
				.map(|&d| format!("{} (from {})", d.letter(), pos.neighbor(d).unwrap()))
				.collect();
			let _ = writeln!(
				out,
				"{pos}: empty. Incoming connection(s) waiting here: {}",
				desc.join(", ")
			);
		}
		let mut any = false;
		for t in CellType::ALL {
			let oris: Vec<Dirs> = t.orientations(pos.allowed_dirs()).collect();
			if oris.is_empty() {
				continue;
			}
			let grid = &self.state.grid;
			let left = |role: Role| {
				PieceId::pool()
					.filter(move |p| p.ctype() == t && p.def().role == role && !grid.has(*p))
			};
			let free_left = left(Role::Free).count();
			let mut constrained: Vec<&str> = left(Role::Constrained)
				.filter(|&p| crate::pieces::position_ok(p, pos))
				.map(|p| p.short())
				.collect();
			constrained.sort();
			if free_left == 0 && constrained.is_empty() {
				continue;
			}
			any = true;
			let mut avail = Vec::new();
			if free_left > 0 {
				avail.push(format!("{free_left} free"));
			}
			if !constrained.is_empty() {
				avail.push(constrained.join(", "));
			}
			let _ = writeln!(out, "\n  {t}  ({})", avail.join("; "));
			let score = |o: Dirs| incoming.iter().filter(|&&d| o.contains(d)).count();
			let mut scored: Vec<(Dirs, usize)> = oris.iter().map(|&o| (o, score(o))).collect();
			scored.sort_by_key(|&(_, s)| std::cmp::Reverse(s));
			let best = scored[0].1;
			let unique = scored.iter().filter(|&&(_, s)| s == best).count() == 1;
			for (o, s) in scored {
				let flag = match (s == best, unique, best > 0) {
					(false, ..) => "",
					(true, true, true) => "  <- would be inferred",
					(true, true, false) => "  <- the only orientation possible here",
					(true, false, _) => "  <- tied for best (ambiguous)",
				};
				let _ = writeln!(
					out,
					"      {o:4}  ({s}/{} connection(s) matched){flag}",
					o.len()
				);
			}
		}
		if !any {
			let _ = writeln!(out, "\n  Nothing in the pool can go here.");
		}
		Ok(())
	}

	// ---- walking ----

	fn cmd_dist(&mut self, args: &[String], out: Out) -> CmdResult {
		let pos = arg_cell(args, "dist <cell>")?;
		let from = |e: Pos| {
			self.state.distances_from(&[e], 0)[pos.index()]
				.map_or("unreachable".to_string(), |d| d.to_string())
		};
		let _ = writeln!(
			out,
			"{pos}: graph distance from C1 = {}, from B8 = {}",
			from(ENT_POS),
			from(FOU_POS)
		);
		let here = self.state.player.pos;
		match self.state.route_to(pos) {
			None => {
				let _ = writeln!(out, "Can't walk there from {here}.");
			}
			Some(r) => {
				let bal = if r.bal_entries > 0 {
					format!(", entering bal {} time(s)", r.bal_entries)
				} else {
					String::new()
				};
				let _ = writeln!(
					out,
					"Cheapest walk from {here}: {}, {} step(s){bal}; elevator {} afterwards.",
					route_str(&r.path),
					r.steps,
					r.elevator
				);
			}
		}
		Ok(())
	}

	fn cmd_steps(&mut self, args: &[String], out: Out) -> CmdResult {
		if let Some(a) = args.first() {
			let n: i32 = a.parse().map_err(|_| format!("Not a number: {a:?}"))?;
			let steps = if a.starts_with(['+', '-']) {
				self.state.player.steps + n
			} else {
				n
			};
			self.state.set_steps(steps);
		}
		let _ = writeln!(out, "{}", self.player_str());
		Ok(())
	}

	fn cmd_goto(&mut self, args: &[String], out: Out) -> CmdResult {
		let route = self.state.move_to(arg_cell(args, "goto <cell>")?)?;
		let _ = writeln!(out, "{}\n{}", walked(&route), self.player_str());
		Ok(())
	}

	fn cmd_at(&mut self, args: &[String], out: Out) -> CmdResult {
		self.state.set_position(arg_cell(args, "at <cell>")?)?;
		let _ = writeln!(out, "{}", self.player_str());
		Ok(())
	}

	fn cmd_elevator(&mut self, args: &[String], out: Out) -> CmdResult {
		if let Some(a) = args.first() {
			self.state.set_elevator(match a.to_lowercase().as_str() {
				"up" => Elevator::Up,
				"down" => Elevator::Down,
				_ => return Err("The elevator is either 'up' or 'down'.".into()),
			});
		}
		let _ = writeln!(out, "{}", self.player_str());
		Ok(())
	}

	fn cmd_pickup(&mut self, args: &[String], out: Out) -> CmdResult {
		let names: Vec<&str> = StepSource::ALL.iter().map(|x| x.name()).collect();
		let usage = || format!("Usage: pickup <{}> <steps>", names.join(" | "));
		let [what, n] = args else { return Err(usage()) };
		let source = StepSource::parse(what)?;
		let steps: i32 = n.parse().map_err(|_| usage())?;
		self.state.pickup(source, steps)?;
		let _ = writeln!(out, "{}", self.player_str());
		Ok(())
	}

	/// Resource counts, as words.
	fn resources_str(&self) -> String {
		let parts: Vec<String> = Resources::NAMES
			.iter()
			.zip(self.state.resources.counts)
			.map(|(name, n)| format!("{name} {n}"))
			.collect();
		let bracelet = if self.state.resources.bracelet {
			"yes"
		} else {
			"no"
		};
		format!("Resources: {}; bracelet {bracelet}.", parts.join(", "))
	}

	fn cmd_res(&mut self, args: &[String], out: Out) -> CmdResult {
		if !args.len().is_multiple_of(2) {
			return Err("Usage: res [<resource> <n | +n | -n> | bracelet <yes | no> ...]".into());
		}
		let mut r = self.state.resources;
		for pair in args.chunks(2) {
			if pair[0].eq_ignore_ascii_case("bracelet") {
				r.bracelet = match pair[1].to_ascii_lowercase().as_str() {
					"yes" | "y" | "on" | "1" | "true" => true,
					"no" | "n" | "off" | "0" | "false" => false,
					v => return Err(format!("The bracelet is 'yes' or 'no', not {v:?}.")),
				};
				continue;
			}
			let i = Resources::index(&pair[0])?;
			let n: i32 = pair[1]
				.parse()
				.map_err(|_| format!("Not a number: {:?}", pair[1]))?;
			let count = if pair[1].starts_with(['+', '-']) {
				r.counts[i] + n
			} else {
				n
			};
			r.counts[i] = count.max(0);
		}
		if !args.is_empty() {
			self.state.set_resources(r);
		}
		let _ = writeln!(out, "{}", self.resources_str());
		Ok(())
	}

	fn cmd_pickups(&mut self, _: &[String], out: Out) -> CmdResult {
		if self.state.pickups.is_empty() {
			let _ = writeln!(out, "No steps picked up yet.");
		}
		for p in &self.state.pickups {
			let _ = writeln!(out, "  {:+4} from {}", p.steps, p.source.name());
		}
		Ok(())
	}

	fn cmd_rot(&mut self, args: &[String], out: Out) -> CmdResult {
		if let Some(a) = args.first() {
			self.state.set_rot(
				Dirs::parse(&args.join(" ")).map_err(|_| format!("Not directions: {a:?}"))?,
			)?;
		}
		let _ = match self.state.grid.find(ROT) {
			Some(pos) => writeln!(out, "rot at {pos} is {}.", rot_open(self.state.player.rot)),
			None => writeln!(out, "rot isn't placed."),
		};
		Ok(())
	}

	// ---- checks and advice ----

	fn cmd_check(&mut self, _: &[String], out: Out) -> CmdResult {
		for (name, status, msg) in checks::run_all(&self.state) {
			let _ = writeln!(out, "  [{status:9}] {name:12} {msg}");
		}
		Ok(())
	}

	fn cmd_hints(&mut self, _: &[String], out: Out) -> CmdResult {
		let b = rules::budget(&self.state.grid);
		let _ = writeln!(
			out,
			"Connection budget so far: stubs + 2 * loops = {} (at most {} in the finished grid).",
			b.used, b.cap
		);
		let _ = writeln!(
			out,
			"(Quick local advice, not a search: it can tell you a cell or piece is definitely stuck, but \
			 something which looks fine here can still turn out to be a problem later. Use 'verify' for a \
			 guarantee.)\n"
		);
		let hints = checks::frontier_hints(&self.state);
		if hints.is_empty() {
			let _ = writeln!(out, "No dangling connections yet: nothing to advise on.");
		} else {
			let _ = writeln!(
				out,
				"-- {} cell(s) with a connection pointing at them --",
				hints.len()
			);
			let letters = |ts: &[CellType]| {
				ts.iter()
					.map(|t| t.to_string())
					.collect::<Vec<_>>()
					.join(",")
			};
			for h in hints {
				let mut line = format!(
					"  {:3} requests {:5}",
					h.pos.to_string(),
					sorted_dirs(h.requested)
				);
				if h.full.is_empty() {
					line += "  ** NOTHING left in the pool can fully match here **";
				} else {
					line += &format!("  full match OK with: {}", letters(&h.full));
				}
				if !h.partial.is_empty() {
					line += &format!("  (would add a stub if using: {})", letters(&h.partial));
				}
				let _ = writeln!(out, "{line}");
			}
		}
		let _ = writeln!(out);
		let chances = checks::last_chances(&self.state);
		let none: Vec<_> = chances.iter().filter(|(_, c)| c.is_empty()).collect();
		let low: Vec<_> = chances
			.iter()
			.filter(|(_, c)| (1..=2).contains(&c.len()))
			.collect();
		if !none.is_empty() {
			let _ = writeln!(out, "-- ALREADY UNSATISFIABLE --");
			for (p, _) in &none {
				let _ = writeln!(out, "  {}: no valid position left at all.", piece_tag(*p));
			}
		}
		if !low.is_empty() {
			let _ = writeln!(out, "-- Last chance / running low on room --");
			for (p, cells) in &low {
				let list: Vec<String> = cells.iter().map(|c| c.to_string()).collect();
				let _ = writeln!(
					out,
					"  {}: only {} valid position(s) left: {}",
					piece_tag(*p),
					cells.len(),
					list.join(", ")
				);
			}
		}
		if none.is_empty() && low.is_empty() {
			let _ = writeln!(out, "No constrained piece is running low on room yet.");
		}
		Ok(())
	}

	// ---- verify and apply ----

	fn cmd_verify(&mut self, args: &[String], out: Out) -> CmdResult {
		let num = |i: usize| -> Result<Option<f64>, String> {
			args.get(i)
				.map(|a| a.parse::<f64>().map_err(|_| format!("Not a number: {a:?}")))
				.transpose()
		};
		let nodes = num(0)?.map_or(u64::MAX, |n| n as u64);
		let seconds = num(1)?.unwrap_or(60.0);
		let workers = num(2)?.map_or(search::default_workers(), |n| (n as usize).max(1));
		let limits = Limits {
			nodes,
			time: Duration::from_secs_f64(seconds),
			workers,
		};
		let v = search::verify(&self.state.grid, self.state.player, limits);
		let r = &v.result;
		let outcome = match r.outcome {
			Outcome::Sat(_) => "SAT",
			Outcome::Unsat => "UNSAT",
			Outcome::Unknown => "UNKNOWN",
		};
		let _ = writeln!(
			out,
			"Result: {outcome}  ({} nodes, {:.2} s, {workers} thread(s))",
			r.nodes,
			r.elapsed.as_secs_f64()
		);
		if !r.note.is_empty() {
			let _ = writeln!(out, "{}", r.note);
		}
		let Some(plan) = v.plan else { return Ok(()) };
		let _ = writeln!(out);
		self.show_grid(&plan.layout, out);
		if plan.steps.is_empty() {
			let _ = writeln!(
				out,
				"\nThe grid is already complete: nothing left to place."
			);
			return Ok(());
		}
		let _ = writeln!(
			out,
			"\nTo get there, place these {} piece(s) in this order ('!' marks step counts below 1):",
			plan.steps.len()
		);
		for (i, st) in plan.steps.iter().enumerate() {
			let p = st.occ.piece().unwrap();
			let walk = if st.walk > 0 {
				format!("walk {:2}", st.walk)
			} else {
				" ".repeat(7)
			};
			let flag = if st.steps_left < 1 { "!" } else { " " };
			let mut notes = String::new();
			if st.bal_entries > 0 {
				notes += "  (enters bal)";
			}
			let via_gal = st
				.via
				.is_some_and(|v| plan.layout.get(v).is_some_and(|c| c.occ.is(GAL)));
			if via_gal {
				notes += "  (by way of gal, for its key)";
			}
			if st.spr_bonus > 0 {
				let via = if st.via.is_some() && !via_gal {
					"by way of spr, "
				} else {
					""
				};
				notes += &format!("  ({via}+{} from spr)", st.spr_bonus);
			}
			let _ = writeln!(
				out,
				"  {:2}. place {:3} {:4} {p} from {}   {walk}  steps left {:3}{flag}   ({}, {}){notes}",
				i + 1,
				st.pos.to_string(),
				st.dirs.to_string(),
				st.source,
				st.steps_left,
				p.def().long,
				p.ctype()
			);
		}
		let lowest = plan.lowest_steps();
		let low = if lowest < 1 {
			format!(", below 1 at the lowest ({lowest}), so you'd need more steps")
		} else {
			String::new()
		};
		let _ = writeln!(
			out,
			"\nProjected steps left at the end: {}{low}. bal entered {} time(s) on the way.",
			plan.final_player.steps,
			plan.bal_entries()
		);
		if let Some(note) = &plan.mir_note {
			let _ = writeln!(out, "{note}");
		}
		let _ = writeln!(
			out,
			"Type 'apply' to make all of these placements now, or make them yourself."
		);
		self.pending = Some((self.state.version, plan.steps));
		Ok(())
	}

	fn cmd_apply(&mut self, _: &[String], out: Out) -> CmdResult {
		let steps = match &self.pending {
			Some((version, steps)) if *version == self.state.version => steps.clone(),
			_ => {
				return Err(
					"No plan to apply. Run 'verify' first, and don't change the grid in between."
						.into(),
				);
			}
		};
		let total = steps.len();
		let mut applied = 0;
		let result = self.state.batch(|s| {
			for st in &steps {
				s.apply_step(st)?;
				applied += 1;
			}
			Ok(())
		});
		self.pending = None;
		if let Err(e) = result {
			return Err(format!(
				"Stopped after applying {applied}/{total} placements: {e}"
			));
		}
		let _ = writeln!(
			out,
			"Applied all {applied} placement(s) from the plan (undo reverts all of it in one step)."
		);
		self.cmd_show(&[], out)
	}

	// ---- files ----

	fn cmd_save(&mut self, args: &[String], out: Out) -> CmdResult {
		let path = args.first().ok_or("Usage: save <file>")?;
		std::fs::write(path, save::to_json(&self.state) + "\n").map_err(|e| e.to_string())?;
		let _ = writeln!(out, "Saved to {path}.");
		Ok(())
	}

	fn cmd_load(&mut self, args: &[String], out: Out) -> CmdResult {
		let path = args.first().ok_or("Usage: load <file>")?;
		let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
		save::load_json(&mut self.state, &json)?;
		let _ = writeln!(
			out,
			"Loaded {path} ({} placements).",
			self.state.order.len()
		);
		self.cmd_show(&[], out)
	}

	// ---- completion ----

	/// Words to offer for the word being typed, given the words before it.
	pub fn complete(&self, before: &[String], word: &str) -> Vec<String> {
		let pool: Vec<String> = match before.first() {
			None => COMMANDS
				.iter()
				.map(|(n, _)| *n)
				.chain(CONTROL_WORDS.iter().copied())
				.map(String::from)
				.collect(),
			Some(cmd) => {
				let args = &before[1..];
				match cmd.to_lowercase().as_str() {
					"place" | "p" => self.place_completion(args),
					"clear" | "x" => self.clear_completion(args),
					"info" | "i" | "dist" | "goto" | "g" | "at" | "options" | "o"
						if args.is_empty() =>
					{
						Pos::all().map(|p| p.to_string()).collect()
					}
					"elevator" if args.is_empty() => vec!["up".into(), "down".into()],
					"res" | "resources" if args.len().is_multiple_of(2) => {
						Resources::NAMES.map(String::from).to_vec()
					}
					"draft" | "d" if args.is_empty() => {
						let mut v: Vec<String> = iter_bits(checks::frontier(&self.state))
							.map(|p| p.to_string())
							.collect();
						v.push("cancel".into());
						v
					}
					"draw" if args.len() < 3 => {
						let mut v: Vec<String> = PieceId::pool()
							.filter(|p| !self.state.grid.has(*p))
							.map(|p| p.short().to_string())
							.collect();
						v.push("other".into());
						v
					}
					"pickup" if args.is_empty() => StepSource::ALL
						.iter()
						.map(|x| x.name().to_string())
						.collect(),
					"rot" if args.is_empty() => ["NE", "ES", "SW", "NW", "N", "E", "S", "W"]
						.map(String::from)
						.to_vec(),
					"pieces" | "cells" => FILTER_WORDS.iter().map(|s| s.to_string()).collect(),
					_ => Vec::new(),
				}
			}
		};
		let lower = word.to_lowercase();
		let mut out: Vec<String> = pool
			.into_iter()
			.filter(|w| w.to_lowercase().starts_with(&lower))
			.collect();
		out.sort_by_key(|w| w.to_lowercase());
		out.dedup();
		out
	}

	fn place_completion(&self, args: &[String]) -> Vec<String> {
		let (mut has_cell, mut has_piece, mut has_from) = (false, false, false);
		let mut target = None;
		for (i, a) in args.iter().enumerate() {
			if a.eq_ignore_ascii_case("from") {
				has_from = true;
				continue;
			}
			if i > 0 && args[i - 1].eq_ignore_ascii_case("from") {
				continue;
			}
			match classify(a) {
				Token::Cell(p) => {
					has_cell = true;
					target = Some(p);
				}
				Token::Piece(_) => has_piece = true,
				_ => {}
			}
		}
		let r = self.state.reach();
		if args.last().is_some_and(|a| a.eq_ignore_ascii_case("from")) {
			return match target {
				Some(t) => Dir::ALL
					.into_iter()
					.filter_map(|d| t.neighbor(d).map(|nb| (d, nb)))
					.filter(|&(d, nb)| {
						r.contains(nb)
							&& rules::effective_dirs(&self.state.grid, nb, r.active)
								.contains(d.opposite())
					})
					.map(|(_, nb)| nb.to_string())
					.collect(),
				None => iter_bits(r.reachable).map(|p| p.to_string()).collect(),
			};
		}
		let mut pool: Vec<String> = ["N", "S", "E", "W"].iter().map(|s| s.to_string()).collect();
		if !has_from {
			pool.push("from".into());
		}
		if !has_cell {
			pool.extend(iter_bits(checks::frontier(&self.state)).map(|p| p.to_string()));
		}
		if !has_piece {
			for p in PieceId::pool().filter(|p| !self.state.grid.has(*p)) {
				pool.push(p.short().into());
				pool.push(p.def().long.into());
			}
		}
		pool
	}

	fn clear_completion(&self, args: &[String]) -> Vec<String> {
		let given: Vec<Pos> = args
			.iter()
			.filter_map(|a| self.clear_target(a).ok())
			.collect();
		let mut pool = Vec::new();
		for &pos in &self.state.order {
			if given.contains(&pos) {
				continue;
			}
			let p = self.state.grid.get(pos).unwrap().occ.piece().unwrap();
			pool.push(pos.to_string());
			pool.push(p.short().into());
			pool.push(p.def().long.into());
		}
		pool
	}
}

/// Strip color from command output, for tests.
pub fn plain(s: &str) -> String {
	render::strip_ansi(s).replace(RESET, "")
}

#[cfg(test)]
mod tests {
	use super::*;

	fn run(r: &mut Repl, line: &str) -> String {
		let mut out = String::new();
		r.execute(line, &mut out);
		plain(&out)
	}

	#[test]
	fn split() {
		assert_eq!(
			split_words(r#"save "my file.json""#).unwrap(),
			["save", "my file.json"]
		);
		assert_eq!(
			split_words("place C2 N,S gal").unwrap(),
			["place", "C2", "N,S", "gal"]
		);
		assert!(split_words("save \"x").is_err());
	}

	#[test]
	fn place_in_any_order_with_inference() {
		let mut r = Repl::new();
		let out = run(&mut r, "place gal C2");
		assert!(
			out.starts_with("Placed C2 as I NS [gal (gallery)] from C1."),
			"{out}"
		);
		let out = run(&mut r, "p ES C3 obs");
		assert!(out.contains("Placed C3 as L ES"), "{out}");
		let out = run(&mut r, "place D3 lab");
		assert!(out.contains("2 orientations tie"), "{out}");
		let out = run(&mut r, "place D3 lab N,W");
		assert!(out.contains("Placed D3"), "{out}");
		assert_eq!(r.state.order.len(), 3);
		let out = run(&mut r, "place D3 stu");
		assert!(out.starts_with("Error: D3 already holds lab"), "{out}");
	}

	#[test]
	fn place_errors() {
		let mut r = Repl::new();
		let out = run(&mut r, "place C2 bogus");
		assert!(out.contains("don't recognize \"bogus\""), "{out}");
		let out = run(&mut r, "place C2 EW gal");
		assert!(out.starts_with("Error: Can't place gal at C2 EW"), "{out}");
	}

	#[test]
	fn undo_clear_and_apply() {
		let mut r = Repl::new();
		run(&mut r, "place C2 NS gal");
		run(&mut r, "place C3 SE obs");
		assert!(run(&mut r, "clear C2").contains("strand"));
		run(&mut r, "clear obs");
		assert_eq!(r.state.order.len(), 1);
		run(&mut r, "undo");
		assert_eq!(r.state.order.len(), 2);
		let out = run(&mut r, "verify 1000000000 30 1");
		assert!(out.starts_with("Result: SAT"), "{out}");
		run(&mut r, "apply");
		assert_eq!(r.state.grid.len(), 45);
		run(&mut r, "undo");
		assert_eq!(r.state.grid.len(), 5);
	}

	#[test]
	fn completion() {
		let r = Repl::new();
		let words = |line: &str| split_words(line).unwrap();
		assert_eq!(r.complete(&[], "pl"), ["place"]);
		let words_c = r.complete(&words("place"), "C");
		assert!(words_c.contains(&"C2".to_string()) && words_c.contains(&"C8".to_string()));
		assert!(!words_c.contains(&"C3".to_string()) && words_c.contains(&"cck".to_string()));
		assert!(
			r.complete(&words("place C2"), "g")
				.contains(&"gal".to_string())
		);
		assert_eq!(r.complete(&words("place C2 gal from"), ""), ["C1"]);
		assert!(r.complete(&words("clear"), "").is_empty());
	}

	#[test]
	fn show_fits_width() {
		let mut r = Repl::new();
		r.width = 60;
		let out = run(&mut r, "show");
		let grid_lines: Vec<&str> = out
			.lines()
			.take_while(|l| !l.starts_with("You're"))
			.collect();
		assert!(grid_lines.iter().all(|l| l.chars().count() <= 60), "{out}");
		assert!(out.contains("\"X\" remaining: 1"));
	}
}
