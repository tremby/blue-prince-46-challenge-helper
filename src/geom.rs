//! Grid geometry: positions, directions, direction sets, cell types, and
//! bitboards.
//!
//! The grid is 5 columns (A–E, left to right) by 9 rows (1–9, bottom to
//! top). A position's index is `(row - 1) * 5 + col`, so index order is
//! row-major from the bottom-left, and a set of positions fits in a `u64`.

use std::fmt;

pub const NCOLS: u8 = 5;
pub const NROWS: u8 = 9;
pub const NCELLS: usize = 45;

/// Every cell of the grid.
pub const ALL: u64 = (1 << NCELLS) - 1;

const COL_A: u64 = {
	let mut set = 0;
	let mut row = 0;
	while row < NROWS {
		set |= 1 << (row * NCOLS);
		row += 1;
	}
	set
};
const COL_E: u64 = COL_A << (NCOLS - 1);

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Pos(u8);

impl Pos {
	/// `col` 0–4 (A–E), `row` 1–9.
	pub const fn new(col: u8, row: u8) -> Pos {
		assert!(col < NCOLS && row >= 1 && row <= NROWS);
		Pos((row - 1) * NCOLS + col)
	}

	pub const fn from_index(i: usize) -> Pos {
		assert!(i < NCELLS);
		Pos(i as u8)
	}

	pub const fn index(self) -> usize {
		self.0 as usize
	}

	pub const fn bit(self) -> u64 {
		1 << self.0
	}

	pub const fn col(self) -> u8 {
		self.0 % NCOLS
	}

	/// 1-based, as written.
	pub const fn row(self) -> u8 {
		self.0 / NCOLS + 1
	}

	pub fn all() -> impl Iterator<Item = Pos> {
		(0..NCELLS).map(Pos::from_index)
	}

	pub fn neighbor(self, d: Dir) -> Option<Pos> {
		let (c, r) = (self.col() as i8, self.row() as i8);
		let (dc, dr) = d.delta();
		let (c, r) = (c + dc, r + dr);
		if (0..NCOLS as i8).contains(&c) && (1..=NROWS as i8).contains(&r) {
			Some(Pos::new(c as u8, r as u8))
		} else {
			None
		}
	}

	/// The direction from `self` to the adjacent `other`, if adjacent.
	pub fn direction_to(self, other: Pos) -> Option<Dir> {
		Dir::ALL
			.into_iter()
			.find(|&d| self.neighbor(d) == Some(other))
	}

	/// Directions which don't point off the grid from here.
	pub fn allowed_dirs(self) -> Dirs {
		let mut out = Dirs::ALL;
		if self.col() == 0 {
			out = out.without(Dir::W);
		}
		if self.col() == NCOLS - 1 {
			out = out.without(Dir::E);
		}
		if self.row() == 1 {
			out = out.without(Dir::S);
		}
		if self.row() == NROWS {
			out = out.without(Dir::N);
		}
		out
	}

	/// Parse a reference like `C1` (case-insensitive).
	pub fn parse(s: &str) -> Result<Pos, String> {
		let t = s.trim().to_ascii_uppercase();
		let bad = || format!("Bad cell reference: {s:?}");
		let mut chars = t.chars();
		let col = chars.next().ok_or_else(bad)?;
		let col = "ABCDE".find(col).ok_or_else(bad)? as u8;
		let row: u8 = chars.as_str().parse().map_err(|_| bad())?;
		if !(1..=NROWS).contains(&row) {
			return Err(format!("Row out of range in {s:?}"));
		}
		Ok(Pos::new(col, row))
	}
}

impl fmt::Display for Pos {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		let col = b"ABCDE"[self.col() as usize] as char;
		write!(f, "{}{}", col, self.row())
	}
}

/// The four cardinal directions, in clockwise order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Dir {
	N = 0,
	E = 1,
	S = 2,
	W = 3,
}

impl Dir {
	pub const ALL: [Dir; 4] = [Dir::N, Dir::E, Dir::S, Dir::W];

	pub const fn from_index(i: usize) -> Dir {
		Dir::ALL[i % 4]
	}

	pub const fn index(self) -> usize {
		self as usize
	}

	pub const fn cw(self) -> Dir {
		Dir::from_index(self as usize + 1)
	}

	pub const fn ccw(self) -> Dir {
		Dir::from_index(self as usize + 3)
	}

	pub const fn opposite(self) -> Dir {
		Dir::from_index(self as usize + 2)
	}

	pub const fn bit(self) -> u8 {
		1 << self as u8
	}

	pub const fn letter(self) -> char {
		match self {
			Dir::N => 'N',
			Dir::E => 'E',
			Dir::S => 'S',
			Dir::W => 'W',
		}
	}

	fn delta(self) -> (i8, i8) {
		match self {
			Dir::N => (0, 1),
			Dir::E => (1, 0),
			Dir::S => (0, -1),
			Dir::W => (-1, 0),
		}
	}

	pub fn from_letter(c: char) -> Option<Dir> {
		match c.to_ascii_uppercase() {
			'N' => Some(Dir::N),
			'E' => Some(Dir::E),
			'S' => Some(Dir::S),
			'W' => Some(Dir::W),
			_ => None,
		}
	}
}

/// A set of directions.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub struct Dirs(u8);

impl Dirs {
	pub const NONE: Dirs = Dirs(0);
	pub const ALL: Dirs = Dirs(0b1111);

	pub const fn from_bits(bits: u8) -> Dirs {
		Dirs(bits & 0b1111)
	}

	pub const fn bits(self) -> u8 {
		self.0
	}

	pub fn of(dirs: &[Dir]) -> Dirs {
		Dirs(dirs.iter().fold(0, |acc, d| acc | d.bit()))
	}

	pub const fn contains(self, d: Dir) -> bool {
		self.0 & d.bit() != 0
	}

	pub const fn with(self, d: Dir) -> Dirs {
		Dirs(self.0 | d.bit())
	}

	pub const fn without(self, d: Dir) -> Dirs {
		Dirs(self.0 & !d.bit())
	}

	pub const fn len(self) -> u32 {
		self.0.count_ones()
	}

	pub const fn is_empty(self) -> bool {
		self.0 == 0
	}

	pub const fn is_subset(self, other: Dirs) -> bool {
		self.0 & !other.0 == 0
	}

	pub const fn and(self, other: Dirs) -> Dirs {
		Dirs(self.0 & other.0)
	}

	pub const fn or(self, other: Dirs) -> Dirs {
		Dirs(self.0 | other.0)
	}

	pub const fn minus(self, other: Dirs) -> Dirs {
		Dirs(self.0 & !other.0)
	}

	pub fn iter(self) -> impl Iterator<Item = Dir> {
		Dir::ALL.into_iter().filter(move |&d| self.contains(d))
	}

	/// Turned a quarter clockwise.
	pub fn rotate_cw(self) -> Dirs {
		Dirs(((self.0 << 1) | (self.0 >> 3)) & 0b1111)
	}

	/// The one direction in a one-element set.
	pub fn single(self) -> Option<Dir> {
		if self.len() == 1 {
			self.iter().next()
		} else {
			None
		}
	}

	/// The structural type of a cell with these connections, if any.
	pub fn cell_type(self) -> Option<CellType> {
		Some(match self.len() {
			4 => CellType::X,
			3 => CellType::T,
			2 if self.0 == 0b0101 || self.0 == 0b1010 => CellType::I,
			2 => CellType::L,
			1 => CellType::D,
			_ => return None,
		})
	}

	/// Parse a direction spec like `NE`, `N,E`, or `n e`.
	pub fn parse(s: &str) -> Result<Dirs, String> {
		let mut out = Dirs::NONE;
		let mut any = false;
		for c in s.chars() {
			if c == ',' || c.is_whitespace() {
				continue;
			}
			let d = Dir::from_letter(c).ok_or_else(|| format!("Unknown direction: {c:?}"))?;
			out = out.with(d);
			any = true;
		}
		if !any {
			return Err("Empty direction spec".into());
		}
		Ok(out)
	}
}

/// Letters in N, E, S, W order, like `NES`.
impl fmt::Display for Dirs {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		for d in self.iter() {
			write!(f, "{}", d.letter())?;
		}
		Ok(())
	}
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum CellType {
	X = 0,
	T = 1,
	I = 2,
	L = 3,
	D = 4,
}

impl CellType {
	pub const ALL: [CellType; 5] = [
		CellType::X,
		CellType::T,
		CellType::I,
		CellType::L,
		CellType::D,
	];

	pub const fn index(self) -> usize {
		self as usize
	}

	pub const fn bit(self) -> u8 {
		1 << self as u8
	}

	pub fn letter(self) -> char {
		b"XTILD"[self as usize] as char
	}

	pub fn from_letter(c: char) -> Option<CellType> {
		CellType::ALL
			.into_iter()
			.find(|t| t.letter() == c.to_ascii_uppercase())
	}

	/// Every orientation of this type using only directions in `allowed`,
	/// in a fixed order.
	pub fn orientations(self, allowed: Dirs) -> impl Iterator<Item = Dirs> {
		(1..16u8)
			.map(Dirs)
			.filter(move |o| o.is_subset(allowed) && o.cell_type() == Some(self))
	}
}

impl fmt::Display for CellType {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		write!(f, "{}", self.letter())
	}
}

// ---- bitboards ---------------------------------------------------------------

/// Move every position in `set` one step in direction `d`, dropping those
/// which would leave the grid.
#[inline]
pub const fn shift(set: u64, d: Dir) -> u64 {
	match d {
		Dir::N => (set << NCOLS) & ALL,
		Dir::S => set >> NCOLS,
		Dir::E => (set & !COL_E) << 1,
		Dir::W => (set & !COL_A) >> 1,
	}
}

/// Positions adjacent to some position in `set`.
#[inline]
pub const fn neighbors(set: u64) -> u64 {
	shift(set, Dir::N) | shift(set, Dir::S) | shift(set, Dir::E) | shift(set, Dir::W)
}

/// Iterate the positions in a bitboard, in index order.
pub fn iter_bits(mut set: u64) -> impl Iterator<Item = Pos> {
	std::iter::from_fn(move || {
		if set == 0 {
			return None;
		}
		let i = set.trailing_zeros() as usize;
		set &= set - 1;
		Some(Pos::from_index(i))
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn positions() {
		let p = Pos::parse("c1").unwrap();
		assert_eq!((p.col(), p.row()), (2, 1));
		assert_eq!(p.to_string(), "C1");
		assert_eq!(Pos::parse("E9").unwrap().index(), 44);
		assert!(Pos::parse("F1").is_err());
		assert!(Pos::parse("A10").is_err());
		assert_eq!(p.neighbor(Dir::S), None);
		assert_eq!(p.neighbor(Dir::W), Some(Pos::new(1, 1)));
	}

	#[test]
	fn shifts_match_neighbors() {
		for p in Pos::all() {
			for d in Dir::ALL {
				let expect = p.neighbor(d).map_or(0, Pos::bit);
				assert_eq!(shift(p.bit(), d), expect, "{p} {d:?}");
			}
		}
	}

	#[test]
	fn rotation() {
		let d = Dirs::of(&[Dir::N, Dir::E]);
		assert_eq!(d.rotate_cw(), Dirs::of(&[Dir::E, Dir::S]));
		assert_eq!(Dirs::of(&[Dir::W]).rotate_cw(), Dirs::of(&[Dir::N]));
	}

	#[test]
	fn orientation_counts() {
		let mid = Pos::new(2, 5).allowed_dirs();
		let counts: Vec<usize> = CellType::ALL
			.iter()
			.map(|t| t.orientations(mid).count())
			.collect();
		assert_eq!(counts, [1, 4, 2, 4, 4]);
		let corner = Pos::new(0, 1).allowed_dirs();
		let counts: Vec<usize> = CellType::ALL
			.iter()
			.map(|t| t.orientations(corner).count())
			.collect();
		assert_eq!(counts, [0, 0, 0, 1, 2]);
	}
}
