//! Exit types: which list of floorplans a draft draws from, by the cell
//! drafted into and the side it's drafted from. The lists themselves are
//! in `data/draw_data.json`, under `exit_lists`.

use crate::geom::{Dir, Pos};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Exit {
	Center,
	Corner,
	SouthEdge,
	SouthPierce,
	NorthEdge,
	NorthPierce,
	WestAdvance,
	WestRetreat,
	WestPierce,
	EastAdvance,
	EastRetreat,
	EastPierce,
}

impl Exit {
	/// The name used in the data.
	pub fn name(self) -> &'static str {
		match self {
			Exit::Center => "center",
			Exit::Corner => "corner",
			Exit::SouthEdge => "south_edge",
			Exit::SouthPierce => "south_pierce",
			Exit::NorthEdge => "north_edge",
			Exit::NorthPierce => "north_pierce",
			Exit::WestAdvance => "west_advance",
			Exit::WestRetreat => "west_retreat",
			Exit::WestPierce => "west_pierce",
			Exit::EastAdvance => "east_advance",
			Exit::EastRetreat => "east_retreat",
			Exit::EastPierce => "east_pierce",
		}
	}

	/// The exit for drafting into `pos` from its neighbour on side `back`
	/// (the side of the new cell which connects back). None for C1 and C9,
	/// which are never drafted into, and for a side off the grid.
	pub fn of(pos: Pos, back: Dir) -> Option<Exit> {
		pos.neighbor(back)?;
		let (col, row) = (pos.col(), pos.row());
		let edge_col = col == 0 || col == 4;
		let edge_row = row == 1 || row == 9;
		Some(match (edge_col, edge_row) {
			(true, true) => Exit::Corner,
			(false, false) => Exit::Center,
			(false, true) => {
				if col == 2 {
					return None;
				}
				let sideways = matches!(back, Dir::E | Dir::W);
				match (row == 1, sideways) {
					(true, true) => Exit::SouthEdge,
					(true, false) => Exit::SouthPierce,
					(false, true) => Exit::NorthEdge,
					(false, false) => Exit::NorthPierce,
				}
			}
			(true, false) => match (col == 0, back) {
				(true, Dir::S) => Exit::WestAdvance,
				(true, Dir::N) => Exit::WestRetreat,
				(true, _) => Exit::WestPierce,
				(false, Dir::S) => Exit::EastAdvance,
				(false, Dir::N) => Exit::EastRetreat,
				(false, _) => Exit::EastPierce,
			},
		})
	}
}

impl fmt::Display for Exit {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		f.write_str(self.name())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn c(s: &str) -> Pos {
		Pos::parse(s).unwrap()
	}

	#[test]
	fn exits() {
		assert_eq!(Exit::of(c("C5"), Dir::W), Some(Exit::Center));
		assert_eq!(Exit::of(c("A1"), Dir::E), Some(Exit::Corner));
		assert_eq!(Exit::of(c("B1"), Dir::E), Some(Exit::SouthEdge));
		assert_eq!(Exit::of(c("D1"), Dir::N), Some(Exit::SouthPierce));
		assert_eq!(Exit::of(c("B9"), Dir::W), Some(Exit::NorthEdge));
		assert_eq!(Exit::of(c("D9"), Dir::S), Some(Exit::NorthPierce));
		assert_eq!(Exit::of(c("A5"), Dir::S), Some(Exit::WestAdvance));
		assert_eq!(Exit::of(c("A5"), Dir::N), Some(Exit::WestRetreat));
		assert_eq!(Exit::of(c("A5"), Dir::E), Some(Exit::WestPierce));
		assert_eq!(Exit::of(c("E5"), Dir::S), Some(Exit::EastAdvance));
		assert_eq!(Exit::of(c("E5"), Dir::N), Some(Exit::EastRetreat));
		assert_eq!(Exit::of(c("E5"), Dir::W), Some(Exit::EastPierce));
		assert_eq!(Exit::of(c("C1"), Dir::N), None);
		assert_eq!(Exit::of(c("A5"), Dir::W), None);
	}
}
