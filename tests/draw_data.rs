//! Checks that the piece registry agrees with the draw data in
//! `data/draw_data.json`, and that the data is internally sane.

use pipes::exits::Exit;
use pipes::geom::{CellType, Dir, Pos};
use pipes::pieces::{self, Color, POOL_TOTALS, PieceId};
use pipes::rules;
use serde_json::Value;
use std::collections::BTreeSet;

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
		assert_eq!(
			piece.def().base_cost as u64,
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

#[test]
fn original_colors_match_sheet() {
	let d = data();
	let rows = d["rooms_all_from_sheet"]["rows"].as_array().unwrap();
	for (piece, _) in ROOMS {
		let name = room_name(&d, piece);
		let row = rows
			.iter()
			.find(|r| r["name"] == name.as_str() && r["unlock"].is_null())
			.unwrap_or_else(|| panic!("{name} not in the sheet"));
		let want: Vec<Color> = match row["colour"].as_str().unwrap() {
			"All" => Color::ALL.to_vec(),
			"Blue" => vec![Color::Blue],
			other => panic!("{piece}: unexpected sheet colour {other}"),
		};
		assert_eq!(
			piece.def().original_colors.iter().collect::<Vec<_>>(),
			want,
			"{piece}"
		);
	}
}

/// The data's name for a pool piece.
fn room_name(data: &Value, p: PieceId) -> String {
	let no = ROOMS.iter().find(|r| r.0 == p).unwrap().1;
	room(data, no)[col(data, "name")]
		.as_str()
		.unwrap()
		.to_string()
}

fn sheet_names(data: &Value) -> BTreeSet<String> {
	data["rooms_all_from_sheet"]["rows"]
		.as_array()
		.unwrap()
		.iter()
		.map(|r| r["name"].as_str().unwrap().to_string())
		.collect()
}

fn strings(v: &Value) -> BTreeSet<String> {
	v.as_array()
		.unwrap()
		.iter()
		.map(|s| s.as_str().unwrap().to_string())
		.collect()
}

fn allowed_exits(data: &Value, name: &str) -> BTreeSet<String> {
	strings(&data["exit_lists"]["allowed_exits"][name])
}

#[test]
fn exit_list_names_are_rooms() {
	let d = data();
	let names = sheet_names(&d);
	let lists = d["exit_lists"]["allowed_exits"].as_object().unwrap();
	for name in lists.keys() {
		assert!(names.contains(name), "{name}");
	}
	let mir = &d["chamber_of_mirrors"];
	let mut mentioned = strings(&mir["mirror_rooms"]);
	mentioned.extend(strings(&mir["mirror_copy_lists"]["identical"]));
	mentioned.extend(strings(&mir["mirror_copy_lists"]["never_added"]));
	for key in ["missing_exits", "changed"] {
		mentioned.extend(
			mir["mirror_copy_lists"][key]
				.as_object()
				.unwrap()
				.keys()
				.cloned(),
		);
	}
	let dup = &mir["permanent_duplicates"];
	mentioned.extend(strings(&dup["near_entrance_options"]));
	mentioned.extend(strings(&dup["far_options"]));
	mentioned.extend(dup["missing_exits"].as_object().unwrap().keys().cloned());
	for name in &mentioned {
		assert!(lists.contains_key(name), "{name} has no exit list");
	}
}

/// The rank rule on the Garage's lists (`exit_lists.dynamic`).
fn dynamic_ok(name: &str, pos: Pos) -> bool {
	name != "Garage" || (4..=8).contains(&pos.row())
}

/// Each of the 42 (except rm8, never drafted normally) can be drafted at
/// every exit its hard rules allow, and nowhere they forbid.
#[test]
fn exit_lists_match_hard_rules() {
	let d = data();
	for &(p, _) in &ROOMS {
		if p == pieces::RM8 {
			continue;
		}
		let name = room_name(&d, p);
		let lists = allowed_exits(&d, &name);
		assert!(!lists.is_empty(), "{name}");
		for pos in Pos::all() {
			for back in Dir::ALL {
				let Some(exit) = Exit::of(pos, back) else {
					continue;
				};
				let by_rules = pieces::position_ok(p, pos)
					&& p.ctype().orientations(pos.allowed_dirs()).any(|o| {
						o.contains(back)
							&& rules::orientation_ok(p, pos, o)
							&& rules::source_side_ok(p, pos, o, back)
					});
				let by_data = lists.contains(exit.name()) && dynamic_ok(&name, pos);
				assert_eq!(
					by_rules,
					by_data,
					"{p} ({name}) into {pos} from {} ({exit})",
					back.letter()
				);
			}
		}
	}
}

/// The Chamber of Mirrors post's tables agree with the placement post on
/// where the originals can go.
#[test]
fn mirror_tables_match_exit_lists() {
	let d = data();
	let copies = &d["chamber_of_mirrors"]["mirror_copy_lists"];
	for (name, exits) in copies["changed"].as_object().unwrap() {
		let original: BTreeSet<String> = exits
			.as_object()
			.unwrap()
			.iter()
			.filter(|(_, v)| !v["original"].is_null())
			.map(|(e, _)| e.clone())
			.collect();
		assert_eq!(original, allowed_exits(&d, name), "{name}");
	}
	let dup = &d["chamber_of_mirrors"]["permanent_duplicates"];
	for table in [&copies["missing_exits"], &dup["missing_exits"]] {
		for (name, missing) in table.as_object().unwrap() {
			let lists = allowed_exits(&d, name);
			for e in strings(missing) {
				assert!(lists.contains(&e), "{name} can't lose {e}");
			}
		}
	}
}
