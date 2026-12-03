//! Checks that the piece registry agrees with the draw data in
//! `data/draw_data.json`, and that the data is internally sane.

use pipes::geom::CellType;
use pipes::pieces::{self, POOL_TOTALS, PieceId};
use serde_json::Value;

const DATA: &str = include_str!("../data/draw_data.json");

/// Every pool piece with its room number in the data.
const ROOMS: [(PieceId, u64); 42] = [
	(pieces::SPR, 3),
	(pieces::ROT, 4),
	(pieces::PAR, 5),
	(pieces::BIL, 6),
	(pieces::GAL, 7),
	(pieces::RM8, 8),
	(pieces::CLO, 9),
	(pieces::WLK, 10),
	(pieces::ATT, 11),
	(pieces::STO, 12),
	(pieces::NOO, 13),
	(pieces::GAR, 14),
	(pieces::MUS, 15),
	(pieces::LOK, 16),
	(pieces::DEN, 17),
	(pieces::WCL, 18),
	(pieces::TRO, 19),
	(pieces::BAL, 20),
	(pieces::PAN, 21),
	(pieces::RUM, 22),
	(pieces::VAU, 23),
	(pieces::OFF, 24),
	(pieces::DRW, 25),
	(pieces::STU, 26),
	(pieces::LIB, 27),
	(pieces::MIR, 28),
	(pieces::POL, 29),
	(pieces::DRF, 30),
	(pieces::UTI, 31),
	(pieces::BOI, 32),
	(pieces::PMP, 33),
	(pieces::SEC, 34),
	(pieces::WOR, 35),
	(pieces::LAB, 36),
	(pieces::SAU, 37),
	(pieces::CCK, 38),
	(pieces::MRM, 39),
	(pieces::FRZ, 40),
	(pieces::DIN, 41),
	(pieces::OBS, 42),
	(pieces::CNF, 43),
	(pieces::AQM, 44),
];

/// Pieces whose registry cost differs from the data's base cost.
/// The trophy room's cost is axed (the data keeps the original 5); the
/// pantry is free in the data. Remove each as the registry catches up.
const COST_EXCEPTIONS: [PieceId; 2] = [pieces::TRO, pieces::PAN];

fn data() -> Value {
	serde_json::from_str(DATA).expect("data/draw_data.json parses")
}

/// A column of `rooms_1_45` by name.
fn col(data: &Value, name: &str) -> usize {
	data["rooms_1_45"]["columns"]
		.as_array()
		.unwrap()
		.iter()
		.position(|c| c == name)
		.unwrap_or_else(|| panic!("no column {name}"))
}

fn room<'a>(data: &'a Value, no: u64) -> &'a Vec<Value> {
	data["rooms_1_45"]["rows"]
		.as_array()
		.unwrap()
		.iter()
		.find(|r| r[0] == no)
		.unwrap_or_else(|| panic!("no room {no}"))
		.as_array()
		.unwrap()
}

fn layout_type(layout: &str) -> CellType {
	match layout {
		"4-Door" => CellType::X,
		"T" => CellType::T,
		"Straight" => CellType::I,
		"L" => CellType::L,
		"Dead End" => CellType::D,
		other => panic!("unknown layout {other}"),
	}
}

#[test]
fn rarity_rows_sum_to_100() {
	let d = data();
	let rows = &d["rarity_probability_table"]["rows"];
	for rank in 1..=9 {
		for (era, row) in rows[rank.to_string()].as_object().unwrap() {
			let sum: f64 = row
				.as_array()
				.unwrap()
				.iter()
				.map(|v| v.as_f64().unwrap())
				.sum();
			assert!(
				(sum - 100.0).abs() < 1e-9,
				"rank {rank} {era} sums to {sum}"
			);
		}
	}
}

#[test]
fn layouts_match_registry() {
	let d = data();
	let layout = col(&d, "layout");
	for (piece, no) in ROOMS {
		let row = room(&d, no);
		assert_eq!(
			layout_type(row[layout].as_str().unwrap()),
			piece.ctype(),
			"{piece} (room {no}, {})",
			row[1]
		);
	}
	let mut totals = [0u8; 5];
	for no in 3..=44 {
		totals[layout_type(room(&d, no)[layout].as_str().unwrap()).index()] += 1;
	}
	assert_eq!(totals, POOL_TOTALS);
}

#[test]
fn costs_match_registry() {
	let d = data();
	let gem = col(&d, "gem_cost");
	for (piece, no) in ROOMS {
		if COST_EXCEPTIONS.contains(&piece) {
			continue;
		}
		assert_eq!(
			piece.def().cost as u64,
			room(&d, no)[gem].as_u64().unwrap(),
			"{piece} (room {no}, {})",
			room(&d, no)[1]
		);
	}
}

#[test]
fn patch_1_7_colour_chances() {
	let d = data();
	let colours = &d["priority_draws"]["conditional_filters_v1_7"]["colour_filters"];
	for (colour, chance) in [
		("Blue", 0.4),
		("Black", 0.4),
		("Violet", 0.28),
		("Orange", 0.3),
		("Green", 0.4),
		("Yellow", 0.3),
		("Red", 0.3),
	] {
		assert_eq!(colours[colour]["chance"], chance, "{colour}");
	}
	// The sheet's copy of the Blueprints and Shops chances is updated too.
	for row in d["priority_draws"]["sheet_room_chance_buffs"]["rows"]
		.as_array()
		.unwrap()
	{
		let label = row["label"].as_str().unwrap();
		if label.starts_with("Blueprints (King)") {
			assert_eq!(row["chance"], 0.4);
		}
		if label.starts_with("Shops (King)") {
			assert_eq!(row["chance"], 0.3);
		}
	}
}
