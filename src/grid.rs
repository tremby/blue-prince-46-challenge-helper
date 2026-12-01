//! A grid of placed cells, live or hypothetical, with bitboards of which
//! cells have a connection in each direction.

use crate::geom::{CellType, Dir, Dirs, NCELLS, Pos, iter_bits};
use crate::pieces::PieceId;
use std::fmt;

/// What occupies a cell: a named piece, or a solver placeholder standing in
/// for "some interchangeable piece of this type".
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Occupant {
	Piece(PieceId),
	Any(CellType),
}

impl Occupant {
	pub fn piece(self) -> Option<PieceId> {
		match self {
			Occupant::Piece(p) => Some(p),
			Occupant::Any(_) => None,
		}
	}

	pub fn is(self, p: PieceId) -> bool {
		self == Occupant::Piece(p)
	}
}

impl fmt::Display for Occupant {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		match self {
			Occupant::Piece(p) => write!(f, "{p}"),
			Occupant::Any(t) => write!(f, "?{t}"),
		}
	}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
	pub dirs: Dirs,
	pub occ: Occupant,
	/// The cell it was placed from; `None` for fixed cells, and for cells in
	/// layouts whose order hasn't been decided.
	pub from: Option<Pos>,
}

impl Cell {
	pub fn new(dirs: Dirs, occ: Occupant) -> Cell {
		Cell {
			dirs,
			occ,
			from: None,
		}
	}

	pub fn is_fixed(&self) -> bool {
		self.occ.piece().is_some_and(PieceId::is_fixed)
	}
}

#[derive(Clone, PartialEq, Eq)]
pub struct Grid {
	cells: [Option<Cell>; NCELLS],
	filled: u64,
	conn: [u64; 4],
	where_: [Option<Pos>; 45],
}

impl Default for Grid {
	fn default() -> Grid {
		Grid::empty()
	}
}

impl Grid {
	/// No cells at all, not even the fixed ones.
	pub fn empty() -> Grid {
		Grid {
			cells: [None; NCELLS],
			filled: 0,
			conn: [0; 4],
			where_: [None; 45],
		}
	}

	/// Just the fixed cells.
	pub fn new() -> Grid {
		let mut g = Grid::empty();
		for p in PieceId::all() {
			if let Some((pos, dirs)) = p.def().fixed {
				g.set(pos, Cell::new(dirs, Occupant::Piece(p)));
			}
		}
		g
	}

	pub fn get(&self, pos: Pos) -> Option<&Cell> {
		self.cells[pos.index()].as_ref()
	}

	/// Record the cell a filled cell was placed from.
	pub fn set_from(&mut self, pos: Pos, from: Option<Pos>) {
		if let Some(c) = self.cells[pos.index()].as_mut() {
			c.from = from;
		}
	}

	pub fn dirs(&self, pos: Pos) -> Dirs {
		self.get(pos).map_or(Dirs::NONE, |c| c.dirs)
	}

	pub fn is_filled(&self, pos: Pos) -> bool {
		self.filled & pos.bit() != 0
	}

	/// Bitboard of filled cells.
	pub fn filled(&self) -> u64 {
		self.filled
	}

	pub fn len(&self) -> usize {
		self.filled.count_ones() as usize
	}

	pub fn is_empty(&self) -> bool {
		self.filled == 0
	}

	/// Bitboard of cells with a connection in direction `d`.
	pub fn conn(&self, d: Dir) -> u64 {
		self.conn[d.index()]
	}

	pub fn conns(&self) -> [u64; 4] {
		self.conn
	}

	/// Where a named piece is, if placed.
	pub fn find(&self, p: PieceId) -> Option<Pos> {
		self.where_[p.index()]
	}

	pub fn has(&self, p: PieceId) -> bool {
		self.where_[p.index()].is_some()
	}

	/// Bitboard of the named pieces placed, by [`PieceId::bit`].
	pub fn pieces_placed(&self) -> u64 {
		PieceId::all()
			.filter(|&p| self.has(p))
			.fold(0, |acc, p| acc | p.bit())
	}

	/// Put a cell in an empty position.
	pub fn set(&mut self, pos: Pos, cell: Cell) {
		debug_assert!(!self.is_filled(pos), "{pos} already filled");
		self.cells[pos.index()] = Some(cell);
		self.filled |= pos.bit();
		for d in cell.dirs.iter() {
			self.conn[d.index()] |= pos.bit();
		}
		if let Occupant::Piece(p) = cell.occ {
			debug_assert!(self.where_[p.index()].is_none(), "{p} placed twice");
			self.where_[p.index()] = Some(pos);
		}
	}

	pub fn remove(&mut self, pos: Pos) -> Option<Cell> {
		let cell = self.cells[pos.index()].take()?;
		self.filled &= !pos.bit();
		for d in Dir::ALL {
			self.conn[d.index()] &= !pos.bit();
		}
		if let Occupant::Piece(p) = cell.occ {
			self.where_[p.index()] = None;
		}
		Some(cell)
	}

	/// Change the occupant of a filled cell.
	pub fn set_occupant(&mut self, pos: Pos, occ: Occupant) {
		let mut cell = self.remove(pos).expect("set_occupant on an empty cell");
		cell.occ = occ;
		self.set(pos, cell);
	}

	/// Filled cells, in index order.
	pub fn iter(&self) -> impl Iterator<Item = (Pos, &Cell)> {
		iter_bits(self.filled).map(move |p| (p, self.cells[p.index()].as_ref().unwrap()))
	}

	/// A copy with only the fixed cells and those in `keep`.
	pub fn subset(&self, keep: u64) -> Grid {
		let mut g = Grid::empty();
		for (p, c) in self.iter() {
			if c.is_fixed() || keep & p.bit() != 0 {
				g.set(p, *c);
			}
		}
		g
	}

	/// True if the filled cell `nb` has a connection pointing at `pos`.
	pub fn points_at(&self, nb: Pos, pos: Pos) -> bool {
		nb.direction_to(pos)
			.is_some_and(|d| self.dirs(nb).contains(d))
	}
}

impl fmt::Debug for Grid {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		f.debug_map()
			.entries(
				self.iter()
					.map(|(p, c)| (p.to_string(), (c.dirs.to_string(), c.occ))),
			)
			.finish()
	}
}

/// The fixed cells' positions.
pub fn fixed_cells() -> u64 {
	PieceId::all()
		.filter_map(|p| p.def().fixed)
		.fold(0, |acc, (pos, _)| acc | pos.bit())
}

pub const ENT_POS: Pos = Pos::new(2, 1);
pub const FOU_POS: Pos = Pos::new(1, 8);
pub const ENTRIES: u64 = ENT_POS.bit() | FOU_POS.bit();

#[cfg(test)]
mod tests {
	use super::*;
	use crate::pieces;

	#[test]
	fn entries_match_registry() {
		assert_eq!(pieces::fixed_pos(pieces::ENT), ENT_POS);
		assert_eq!(pieces::fixed_pos(pieces::FOU), FOU_POS);
		assert_eq!(Grid::new().len(), 3);
	}
}
