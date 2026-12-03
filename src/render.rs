//! Drawing the grid in the terminal, with box-drawing characters and ANSI
//! colors.

use crate::geom::{CellType, Dir, NCOLS, NROWS, Pos};
use crate::grid::{Grid, Occupant};
use crate::pieces::{Color, Colors, ENT, GAR, PieceId, Role, UTI};

pub const RESET: &str = "\x1b[0m";
pub const YELLOW: &str = "\x1b[33m";
const BRIGHT_BLUE: &str = "\x1b[94m";

/// The border style of a cell, by its piece's role, or empty.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Border {
	Empty,
	Light,
	Heavy,
	Double,
}

impl Border {
	fn of(occ: Option<Occupant>) -> Border {
		match occ {
			None => Border::Empty,
			Some(Occupant::Any(_)) => Border::Light,
			Some(Occupant::Piece(p)) => match p.def().role {
				Role::Fixed => Border::Double,
				Role::Constrained => Border::Heavy,
				Role::Free => Border::Light,
			},
		}
	}

	fn style(self) -> &'static str {
		match self {
			Border::Empty => "\x1b[22;90m",
			Border::Heavy => "\x1b[1;37m",
			Border::Light | Border::Double => "\x1b[22;37m",
		}
	}

	/// (top left, top right, bottom left, bottom right, horizontal,
	/// vertical)
	fn glyphs(self) -> [char; 6] {
		match self {
			Border::Empty => ['╭', '╮', '╰', '╯', '─', '│'],
			Border::Light => ['┌', '┐', '└', '┘', '─', '│'],
			Border::Heavy => ['┏', '┓', '┗', '┛', '━', '┃'],
			Border::Double => ['╔', '╗', '╚', '╝', '═', '║'],
		}
	}

	/// A horizontal edge with a light connection leaving it upwards, and
	/// downwards.
	fn tees_vertical(self) -> (char, char) {
		match self {
			Border::Empty | Border::Light => ('┴', '┬'),
			Border::Heavy => ('┷', '┯'),
			Border::Double => ('╧', '╤'),
		}
	}

	/// A vertical edge with a light connection leaving it leftwards, and
	/// rightwards.
	fn tees_horizontal(self) -> (char, char) {
		match self {
			Border::Empty | Border::Light => ('┤', '├'),
			Border::Heavy => ('┨', '┠'),
			Border::Double => ('╢', '╟'),
		}
	}
}

const ANSI_FG: [(Color, &str); 7] = [
	(Color::Red, "\x1b[91m"),
	(Color::Blue, BRIGHT_BLUE),
	(Color::Black, "\x1b[90m"),
	(Color::Yellow, "\x1b[93m"),
	(Color::Orange, "\x1b[33m"),
	(Color::Violet, "\x1b[95m"),
	(Color::Green, "\x1b[92m"),
];

/// A piece's name (short or long) in its color.
pub fn colored_name(p: PieceId, name: &str) -> String {
	let colors = p.def().colors;
	match colors.iter().next() {
		_ if colors == Colors::ALL => {
			const RAINBOW: [u8; 8] = [95, 34, 94, 96, 92, 93, 33, 91];
			let chars: Vec<char> = name.chars().collect();
			let last = chars.len().saturating_sub(1).max(1);
			chars
				.iter()
				.enumerate()
				.map(|(i, c)| {
					let k = ((RAINBOW.len() - 1) * i) as f64 / last as f64;
					format!("\x1b[{}m{c}", RAINBOW[k.round() as usize])
				})
				.collect()
		}
		// Several colors (none yet besides all of them): the first.
		Some(c) => {
			let code = ANSI_FG.iter().find(|(k, _)| *k == c).unwrap().1;
			format!("{code}{name}")
		}
		None => name.to_string(),
	}
}

/// A piece's name in its color and its role's weight, then reset.
pub fn styled_name(p: PieceId, name: &str) -> String {
	format!(
		"{}{}{RESET}",
		Border::of(Some(Occupant::Piece(p))).style(),
		colored_name(p, name)
	)
}

/// The grid as lines of text.
pub fn render(grid: &Grid) -> Vec<String> {
	render_marked(grid, &[])
}

/// The grid as lines of text, with labels (three characters, shown in
/// yellow) in some empty cells.
pub fn render_marked(grid: &Grid, marks: &[(Pos, &str)]) -> Vec<String> {
	let uti_present = grid.has(UTI);
	let fixed = Border::Double;
	let [ftl, ftr, fbl, fbr, fh, fv] = fixed.glyphs();
	let mut lines = Vec::new();

	// The room above ant.
	let st = fixed.style();
	lines.push(format!("{:15}{st}{ftl}{fh}{fh}{fh}{ftr}{RESET}", ""));
	lines.push(format!(
		"{YELLOW}10{RESET}{:13}{st}{fv}{BRIGHT_BLUE}r46{st}{fv}{RESET}",
		""
	));
	lines.push(format!(
		"{:15}{st}{fbl}{fh}{}{fh}{fbr}{RESET}",
		"",
		fixed.tees_vertical().1
	));

	let occ_at = |pos: Pos| grid.get(pos).map(|c| c.occ);
	for row in (1..=NROWS).rev() {
		let (mut top, mut mid, mut bottom) = (String::new(), String::new(), String::new());
		for col in 0..NCOLS {
			let pos = Pos::new(col, row);
			let cell = grid.get(pos);
			let dirs = cell.map_or(Default::default(), |c| c.dirs);
			let border = Border::of(cell.map(|c| c.occ));
			let [tl, tr, bl, br, h, v] = border.glyphs();
			let (up, down) = border.tees_vertical();
			let (left, right) = border.tees_horizontal();
			let st = border.style();
			let last = col == NCOLS - 1;
			let gap = if last { "" } else { " " };

			let is_ant = occ_at(pos) == Some(Occupant::Piece(crate::pieces::ANT));
			let n = if dirs.contains(Dir::N) || is_ant {
				up
			} else {
				h
			};
			top += &format!("{st}{tl}{h}{n}{h}{tr}{gap}{RESET}");

			let w = if dirs.contains(Dir::W) { left } else { v };
			let w = if cell.is_some_and(|c| c.occ.is(GAR)) && uti_present {
				// A garage which might be open.
				' '
			} else {
				w
			};
			let name = match cell.map(|c| c.occ) {
				Some(Occupant::Piece(p)) => format!("{}{st}", colored_name(p, p.short())),
				Some(Occupant::Any(t)) => format!("?{t} "),
				None => match marks.iter().find(|(p, _)| *p == pos) {
					Some((_, m)) => format!("{YELLOW}{m:^3}{st}"),
					None => "   ".into(),
				},
			};
			let e = if dirs.contains(Dir::E) { right } else { v };
			mid += &format!("{st}{w}{name}{e}");
			if !last {
				let next = Pos::new(col + 1, row);
				let next_w = grid.get(next).is_some_and(|c| c.dirs.contains(Dir::W));
				mid += &match (dirs.contains(Dir::E), next_w) {
					(true, true) => "─".to_string(),
					(true, false) => "╴".to_string(),
					(false, true) => format!("{}╶{st}", Border::of(occ_at(next)).style()),
					(false, false) => " ".to_string(),
				};
			}
			mid += RESET;

			if occ_at(pos) == Some(Occupant::Piece(ENT)) {
				bottom += &format!("{st}{fv}{BRIGHT_BLUE}hal{st}{fv} {RESET}");
			} else {
				let s = if dirs.contains(Dir::S) { down } else { h };
				bottom += &format!("{st}{bl}{h}{s}{h}{br}{gap}{RESET}");
			}
		}
		lines.push(format!("   {top}"));
		lines.push(format!("{YELLOW}{row:2} {RESET}{mid}"));
		lines.push(format!("   {bottom}"));
	}

	lines.push(format!("{:15}{st}{fbl}{fh} {fh}{fbr}{RESET}", ""));
	let cols: Vec<String> = "ABCDE".chars().map(String::from).collect();
	lines.push(format!("     {YELLOW}{}{RESET}", cols.join("     ")));
	lines
}

/// The visible width of text with ANSI escapes in it.
pub fn visible_width(s: &str) -> usize {
	let mut width = 0;
	let mut in_escape = false;
	for c in s.chars() {
		if in_escape {
			if c == 'm' {
				in_escape = false;
			}
		} else if c == '\x1b' {
			in_escape = true;
		} else {
			width += 1;
		}
	}
	width
}

/// Remove ANSI escapes.
pub fn strip_ansi(s: &str) -> String {
	let mut out = String::new();
	let mut in_escape = false;
	for c in s.chars() {
		if in_escape {
			in_escape = c != 'm';
		} else if c == '\x1b' {
			in_escape = true;
		} else {
			out.push(c);
		}
	}
	out
}

/// Lay out styled items, separated by commas, in lines no wider than
/// `width` where possible.
pub fn wrap_items(items: &[String], width: usize) -> Vec<String> {
	let mut lines = Vec::new();
	let mut line = String::new();
	let mut line_width = 0;
	for (i, item) in items.iter().enumerate() {
		let piece = if i + 1 < items.len() {
			format!("{item},")
		} else {
			item.clone()
		};
		let w = visible_width(&piece);
		if line_width > 0 && line_width + 1 + w > width {
			lines.push(std::mem::take(&mut line));
			line_width = 0;
		}
		if line_width > 0 {
			line.push(' ');
			line_width += 1;
		}
		line += &piece;
		line_width += w;
	}
	if !line.is_empty() {
		lines.push(line);
	}
	lines
}

/// The pieces of a type not yet placed, as a styled list.
pub fn remaining_lines(grid: &Grid, t: CellType, width: usize) -> Vec<String> {
	let mut left: Vec<PieceId> = PieceId::pool()
		.filter(|&p| p.ctype() == t && !grid.has(p))
		.collect();
	left.sort_by_key(|p| p.def().long);
	let mut out = vec![format!("\"{t}\" remaining: {}", left.len())];
	let items: Vec<String> = left.iter().map(|&p| styled_name(p, p.def().long)).collect();
	out.extend(wrap_items(&items, width));
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn empty_grid() {
		let lines: Vec<String> = render(&Grid::new()).iter().map(|l| strip_ansi(l)).collect();
		assert_eq!(lines[0], "               ╔═══╗");
		assert_eq!(lines[1], "10             ║r46║");
		assert_eq!(lines[2], "               ╚═╤═╝");
		assert_eq!(lines[3], "   ╭───╮ ╭───╮ ╔═╧═╗ ╭───╮ ╭───╮");
		assert_eq!(lines[4], " 9 │   │ │   │╶╢ant╟╴│   │ │   │");
		assert_eq!(lines[5], "   ╰───╯ ╰───╯ ╚═╤═╝ ╰───╯ ╰───╯");
		assert_eq!(lines[6], "   ╭───╮ ╔═╧═╗ ╭───╮ ╭───╮ ╭───╮");
		assert_eq!(lines[7], " 8 │   │╶╢fou╟╴│   │ │   │ │   │");
		assert_eq!(lines[8], "   ╰───╯ ╚═══╝ ╰───╯ ╰───╯ ╰───╯");
		assert_eq!(lines[27], "   ╭───╮ ╭───╮ ╔═╧═╗ ╭───╮ ╭───╮");
		assert_eq!(lines[28], " 1 │   │ │   │╶╢ent╟╴│   │ │   │");
		assert_eq!(lines[29], "   ╰───╯ ╰───╯ ║hal║ ╰───╯ ╰───╯");
		assert_eq!(lines[30], "               ╚═ ═╝");
		assert_eq!(lines[31], "     A     B     C     D     E");
		assert!(lines.iter().all(|l| visible_width(l) <= 32));
	}

	#[test]
	fn wrapping() {
		let items: Vec<String> = ["aa", "bbb", "cc"].iter().map(|s| s.to_string()).collect();
		assert_eq!(wrap_items(&items, 8), ["aa, bbb,", "cc"]);
	}
}
