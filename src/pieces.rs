//! The piece registry: every one of the 45 cells of a finished grid is a
//! distinct named piece. Three are fixed in place; the other 42 make up the
//! pool.

use crate::geom::{CellType, Dir, Dirs, Pos};
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
	/// Pre-placed, not drawn from the pool.
	Fixed,
	/// A pool piece with rules or preferences of its own, or otherwise of
	/// interest; only affects how it's drawn.
	Constrained,
	Free,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Color {
	Red,
	Blue,
	Black,
	Yellow,
	Orange,
	Violet,
	Green,
}

impl Color {
	pub const ALL: [Color; 7] = [
		Color::Red,
		Color::Blue,
		Color::Black,
		Color::Yellow,
		Color::Orange,
		Color::Violet,
		Color::Green,
	];
}

/// A set of colors; a floorplan counts fully as each of its colors.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Colors(u8);

impl Colors {
	pub const ALL: Colors = Colors((1 << Color::ALL.len()) - 1);

	pub const fn one(c: Color) -> Colors {
		Colors(1 << c as u8)
	}

	pub const fn has(self, c: Color) -> bool {
		self.0 & (1 << c as u8) != 0
	}

	pub fn iter(self) -> impl Iterator<Item = Color> {
		Color::ALL.into_iter().filter(move |&c| self.has(c))
	}
}

const BLUE: Colors = Colors::one(Color::Blue);
const VIOLET: Colors = Colors::one(Color::Violet);
const RED: Colors = Colors::one(Color::Red);

#[derive(Debug)]
pub struct PieceDef {
	pub short: &'static str,
	pub long: &'static str,
	pub ctype: CellType,
	pub role: Role,
	/// Its colors now, which decide which color boosts apply in draws.
	pub colors: Colors,
	/// Its colors before any upgrade.
	pub original_colors: Colors,
	/// The upgrade it has in this game, where that matters (named as Bart
	/// gave them; other upgrades aren't modelled).
	pub upgrade: Option<&'static str>,
	/// Fixed pieces only: position and connections.
	pub fixed: Option<(Pos, Dirs)>,
	/// Fixed pieces only: whether it's an entry.
	pub entry: bool,
	/// The gem cost it was created with, which decides its deck in draws.
	pub base_cost: u8,
	/// Whether its cost has been axed to 0 (permanently, in this game).
	pub axed: bool,
}

impl PieceDef {
	/// Gems to pay on choosing it from a draw (unless the player has the
	/// bracelet).
	pub const fn cost(&self) -> u8 {
		if self.axed { 0 } else { self.base_cost }
	}
}

/// A piece, as an index into [`PIECES`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct PieceId(u8);

impl PieceId {
	pub const fn index(self) -> usize {
		self.0 as usize
	}

	pub const fn bit(self) -> u64 {
		1 << self.0
	}

	pub fn def(self) -> &'static PieceDef {
		&PIECES[self.0 as usize]
	}

	pub fn short(self) -> &'static str {
		self.def().short
	}

	pub fn ctype(self) -> CellType {
		self.def().ctype
	}

	pub fn is_fixed(self) -> bool {
		self.def().role == Role::Fixed
	}

	pub fn all() -> impl Iterator<Item = PieceId> {
		(0..PIECES.len() as u8).map(PieceId)
	}

	pub fn pool() -> impl Iterator<Item = PieceId> {
		PieceId::all().filter(|p| !p.is_fixed())
	}

	/// Find a piece by short code or long name, case-insensitively.
	pub fn resolve(token: &str) -> Result<PieceId, String> {
		let key = token.trim().to_ascii_lowercase();
		PieceId::all()
			.find(|p| p.def().short == key || p.def().long == key)
			.ok_or_else(|| format!("Unknown piece {token:?}."))
	}
}

impl fmt::Display for PieceId {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		f.write_str(self.short())
	}
}

const fn dirs(bits: u8) -> Dirs {
	Dirs::from_bits(bits)
}

const N: u8 = Dir::N.bit();
const E: u8 = Dir::E.bit();
const S: u8 = Dir::S.bit();
const W: u8 = Dir::W.bit();

macro_rules! roster {
	($($id:ident = $short:literal, $long:literal, $t:ident, $role:ident $(, $key:ident: $val:expr)*;)*) => {
		roster!(@consts 0u8; $($id)*);
		pub static PIECES: &[PieceDef] = &[$(
			PieceDef {
				short: $short,
				long: $long,
				ctype: CellType::$t,
				role: Role::$role,
				..roster!(@defaults $($key: $val),*)
			},
		)*];
	};
	(@consts $n:expr; $id:ident $($rest:ident)*) => {
		pub const $id: PieceId = PieceId($n);
		roster!(@consts $n + 1; $($rest)*);
	};
	(@consts $n:expr;) => {};
	(@defaults $($key:ident: $val:expr),*) => {
		PieceDef {
			$($key: $val,)*
			..DEFAULT
		}
	};
}

const DEFAULT: PieceDef = PieceDef {
	short: "",
	long: "",
	ctype: CellType::X,
	role: Role::Free,
	colors: BLUE,
	original_colors: BLUE,
	upgrade: None,
	fixed: None,
	entry: false,
	base_cost: 0,
	axed: false,
};

roster! {
	ENT = "ent", "entrance-hall", T, Fixed,
		fixed: Some((Pos::new(2, 1), dirs(W | N | E))), entry: true;
	ANT = "ant", "antechamber", T, Fixed, fixed: Some((Pos::new(2, 9), dirs(W | E | S)));
	FOU = "fou", "foundation", T, Fixed,
		fixed: Some((Pos::new(1, 8), dirs(W | N | E))), entry: true;

	RM8 = "rm8", "room-8", L, Constrained;
	PMP = "pmp", "pump-room", L, Constrained;
	OBS = "obs", "observatory", L, Constrained, base_cost: 1;
	GAL = "gal", "gallery", I, Constrained;
	LOK = "lok", "locker-room", I, Constrained, base_cost: 1;
	BAL = "bal", "ballroom", I, Constrained, base_cost: 2;
	GAR = "gar", "garage", D, Constrained, base_cost: 1;
	SAU = "sau", "sauna", D, Constrained;
	FRZ = "frz", "freezer", D, Constrained;
	MIR = "mir", "chamber-of-mirrors", D, Constrained;
	POL = "pol", "pool", T, Constrained, base_cost: 1;
	BOI = "boi", "boiler-room", T, Constrained, base_cost: 1;

	ROT = "rot", "rotunda", X, Free, base_cost: 3;
	DEN = "den", "den", T, Free;
	DRW = "drw", "drawing-room", T, Free, base_cost: 1;
	SEC = "sec", "security", T, Free, base_cost: 1;
	DIN = "din", "dining-room", T, Free;
	AQM = "aqm", "aquarium", T, Free, colors: Colors::ALL, original_colors: Colors::ALL,
		upgrade: Some("starfish aquarium"), base_cost: 1;
	CNF = "cnf", "conference-room", T, Free;
	SPR = "spr", "spare-room", I, Constrained, colors: VIOLET,
		upgrade: Some("spare master bedroom");
	RUM = "rum", "rumpus-room", I, Free, base_cost: 1;
	DRF = "drf", "drafting-studio", I, Free, base_cost: 2;
	WOR = "wor", "workshop", I, Free;
	PAR = "par", "parlor", L, Constrained, colors: RED, upgrade: Some("funeral parlor");
	BIL = "bil", "billiard-room", L, Free;
	NOO = "noo", "nook", L, Free;
	MUS = "mus", "music-room", L, Free, base_cost: 2;
	TRO = "tro", "trophy-room", L, Free, base_cost: 5, axed: true;
	PAN = "pan", "pantry", L, Free;
	OFF = "off", "office", L, Free, base_cost: 2;
	LIB = "lib", "library", L, Free;
	LAB = "lab", "laboratory", L, Free, base_cost: 1;
	CLO = "clo", "closet", D, Constrained, colors: RED, upgrade: Some("empty closet");
	STU = "stu", "study", D, Free;
	WLK = "wlk", "walk-in-closet", D, Free, base_cost: 1;
	ATT = "att", "attic", D, Free, base_cost: 3, axed: true;
	STO = "sto", "storeroom", D, Free;
	WCL = "wcl", "wine-cellar", D, Free;
	VAU = "vau", "vault", D, Free, base_cost: 3;
	UTI = "uti", "utility-closet", D, Constrained;
	CCK = "cck", "coat-check", D, Free;
	MRM = "mrm", "mail-room", D, Free;
}

/// The two entries.
pub const ENTRY_PIECES: [PieceId; 2] = [ENT, FOU];

pub fn fixed_pos(p: PieceId) -> Pos {
	p.def().fixed.expect("not a fixed piece").0
}

/// Pool pieces of each type, indexed by [`CellType::index`].
pub const POOL_TOTALS: [u8; 5] = [1, 8, 7, 12, 14];

/// Positional rules for the pieces which have one.
pub fn position_ok(p: PieceId, pos: Pos) -> bool {
	let (col, row) = (pos.col(), pos.row());
	match p {
		RM8 => row == 8,
		GAR => col == 0 && (4..=8).contains(&row),
		MIR => (1..=3).contains(&col) && (2..=8).contains(&row),
		BOI => row != 1 && row != 9,
		_ => true,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn costs() {
		let total: u32 = PieceId::all().map(|p| p.def().cost() as u32).sum();
		assert_eq!(total, 25);
		let base: u32 = PieceId::all().map(|p| p.def().base_cost as u32).sum();
		assert_eq!(base, 33);
		assert_eq!(
			(
				ROT.def().cost(),
				VAU.def().cost(),
				ENT.def().cost(),
				OBS.def().cost(),
				ATT.def().cost(),
				TRO.def().cost()
			),
			(3, 3, 0, 1, 0, 0)
		);
	}

	#[test]
	fn colors() {
		let non_blue: Vec<PieceId> = PieceId::all().filter(|p| p.def().colors != BLUE).collect();
		assert_eq!(non_blue, [AQM, SPR, PAR, CLO]);
		assert!(PieceId::all().all(|p| p.def().original_colors.has(Color::Blue)));
		assert_eq!(AQM.def().colors.iter().count(), 7);
		for p in PieceId::all() {
			let d = p.def();
			assert_eq!(d.upgrade.is_some(), d.colors != BLUE || p == AQM, "{p}");
		}
	}

	#[test]
	fn roster() {
		assert_eq!(PIECES.len(), 45);
		let mut totals = [0u8; 5];
		for p in PieceId::pool() {
			totals[p.ctype().index()] += 1;
		}
		assert_eq!(totals, POOL_TOTALS);
		for p in PieceId::all() {
			assert_eq!(p.def().short.len(), 3);
			for q in PieceId::all() {
				if p != q {
					let (a, b) = (p.def(), q.def());
					assert!(a.short != b.short && a.short != b.long && a.long != b.long);
				}
			}
			// The REPL tells pieces and directions apart by how they look.
			assert!(Dirs::parse(p.def().short).is_err() && Dirs::parse(p.def().long).is_err());
			if let Some((_, d)) = p.def().fixed {
				assert_eq!(d.cell_type(), Some(p.ctype()));
			}
		}
		assert_eq!(PieceId::resolve("Garage"), Ok(GAR));
		assert_eq!(MRM.index(), 44);
	}
}
