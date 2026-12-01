//! The interactive command line: commands, argument parsing, and
//! completion. Terminal handling lives in main.rs.

use crate::checks;
use crate::geom::{CellType, Dir, Dirs, Pos, iter_bits};
use crate::grid::{ENT_POS, FOU_POS, Grid};
use crate::pieces::{PieceId, ROT, Role, SPR};
use crate::plan::PlanStep;
use crate::render::{self, RESET};
use crate::rules::{self, Elevator, Hop, Route};
use crate::save;
use crate::search::{self, Limits, Outcome};
use crate::state::{Resources, State, StepSource};
use std::fmt::Write;
use std::time::Duration;

pub const HELP: &str = "\
Commands (short forms in brackets):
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
                           many steps as there are filled cells.
  pickups                  List the steps picked up.
  res [<resource> <n | +n | -n> ...]
                           Show, set, or adjust resource counts (dice, coins,
                           gems, keys, stars), as in 'res gems 5 keys +1'.
                           They help weigh choices, but never rule anything
                           out.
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
		let spr = if p.spr_entered {
			"; spr's bonus taken"
		} else if self.state.grid.has(SPR) {
			"; spr's bonus not taken yet"
		} else {
			""
		};
		format!(
			"You're in {} with {} step(s) left; elevator {}; bal entered {} time(s){rot}{spr}.",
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
		let (src, route) = self.state.place(pos, dirs, piece, source)?;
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
		const GRID_WIDTH: usize = 32;
		let min_width = GRID_WIDTH + 1 + "\"X\" remaining: nn".len();
		let gap = (self.width.saturating_sub(min_width)).clamp(1, 2);
		let status_width = self.width.max(min_width) - gap - GRID_WIDTH;
		let grid_lines = render::render(grid);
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
		self.show_grid(&self.state.grid, out);
		let _ = writeln!(out, "{}", self.player_str());
		let _ = writeln!(out, "{}", self.resources_str());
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
		format!("Resources: {}.", parts.join(", "))
	}

	fn cmd_res(&mut self, args: &[String], out: Out) -> CmdResult {
		if !args.len().is_multiple_of(2) {
			return Err("Usage: res [<resource> <n | +n | -n> ...]".into());
		}
		let mut r = self.state.resources;
		for pair in args.chunks(2) {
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
			if st.spr_bonus > 0 {
				let via = if st.via.is_some() {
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
		let grid_lines: Vec<&str> = out.lines().filter(|l| !l.starts_with("You're")).collect();
		assert!(grid_lines.iter().all(|l| l.chars().count() <= 60), "{out}");
		assert!(out.contains("\"X\" remaining: 1"));
	}
}
