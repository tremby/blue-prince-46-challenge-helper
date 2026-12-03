//! Rarity and pool state for drawing floorplans: a port of the Python resolver
//! (`crosscheck/blue_prince_state.py`), checked against it by `tests/rarity.rs`.
//!
//! Tables (rarity odds, fallback orders, usual and displayed rarities) come from
//! `data/draw_data.json`. The rules themselves are only prose in the data, so their
//! numbers are here, each with its source as in the Python.
//!
//! Rooms are keyed by their name in the data, since draws include floorplans
//! outside the puzzle's pieces.

use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rarity {
	Commonplace,
	Standard,
	Unusual,
	Rare,
}

impl Rarity {
	pub const ALL: [Rarity; 4] = [
		Rarity::Commonplace,
		Rarity::Standard,
		Rarity::Unusual,
		Rarity::Rare,
	];

	pub fn name(self) -> &'static str {
		match self {
			Rarity::Commonplace => "Commonplace",
			Rarity::Standard => "Standard",
			Rarity::Unusual => "Unusual",
			Rarity::Rare => "Rare",
		}
	}

	pub fn from_name(name: &str) -> Option<Rarity> {
		Rarity::ALL.into_iter().find(|r| r.name() == name)
	}

	pub fn index(self) -> usize {
		self as usize
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Veteran {
	#[default]
	Off,
	/// From the start of the game.
	On,
	/// Triggered by fast drafts during day 1; counts as on from day 2.
	ActivatedDay1,
}

/// Rarity-table era.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Era {
	Week1,
	Week2,
	Late,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Counters {
	pub guest_bedroom_drafts: u32,
	pub lavatory_drafts: u32,
	pub drafting_studio_drafts: u32,
	pub coat_check_draws: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Flags {
	/// Her Ladyship's Chamber drafted today.
	pub her_ladyship_drafted: bool,
	/// Mail Room package delivered today.
	pub package_delivered: bool,
	pub cloister_upgraded: bool,
	/// The Foundation has been drafted (it then stays on the estate).
	pub foundation_present: bool,
	/// Entered rank 4 with the Foundation.
	pub foundation_rank4_entered: bool,
	pub aquarium_experiment: bool,
	/// Gear Wrench picked up today.
	pub gear_wrench_picked: bool,
	/// Battery Pack picked up today.
	pub battery_pack_picked: bool,
	/// The West Gate is unlocked (permanent).
	pub west_gate_open: bool,
	/// Entered rank 3 with the Terrace.
	pub terrace_rank3_entered: bool,
}

/// Everything about the day and the save that the draws depend on.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DrawState {
	pub day: u32,
	pub veteran: Veteran,
	pub room46: bool,
	pub solarium: bool,
	pub counters: Counters,
	pub flags: Flags,
	/// For the forced draws (not used by the rules here).
	pub conservatory_in_pool: bool,
	/// For the forced draws (not used by the rules here).
	pub morning_rooms: u32,
	/// Rooms whose rarity was set by the Conservatory or the Gear Wrench.
	/// Their Dynamic Rarity is permanently ignored.
	pub overrides: BTreeMap<String, Rarity>,
	/// Floorplans with more than one copy in the pool (the Chamber of Mirrors' permanent
	/// duplicates); for the draws (not used by the rules here).
	pub copies: BTreeMap<String, u32>,
}

impl DrawState {
	pub fn new(day: u32) -> DrawState {
		DrawState {
			day,
			..DrawState::default()
		}
	}

	/// Veteran Mode in effect for whole-day rules (activated on day 1 counts from day 2).
	pub fn veteran_on(&self) -> bool {
		self.veteran == Veteran::On || (self.veteran == Veteran::ActivatedDay1 && self.day > 1)
	}

	pub fn activated_today(&self) -> bool {
		self.veteran == Veteran::ActivatedDay1 && self.day == 1
	}

	/// "Early Days [n]": the first n days, unless Veteran Mode or Room 46.
	pub fn early(&self, n: u32) -> bool {
		self.day <= n && !self.veteran_on() && !self.room46
	}
}

/// Bart's game, hardcoded until the tool can be configured (see the project notes).
/// Room names are the data's.
impl DrawState {
	pub fn current() -> DrawState {
		use Rarity::*;
		let overrides: [(Rarity, &[&str]); 4] = [
			(
				Commonplace,
				&[
					"Attic",
					"Trophy Room",
					"Study",
					"Utility Closet",
					"Boiler Room",
					"Coat Check",
					"Mail Room",
					"Observatory",
					"Aquarium",
					"Her Ladyship's Chamber",
					"West Wing Hall",
					"Courtyard",
					"Greenhouse",
					"Commissary",
					"Showroom",
					"Laundry Room",
					"Dovecote",
					"Clock Tower",
					"Vestibule",
					"Treasure Trove",
				],
			),
			(
				Standard,
				&[
					"Rotunda",
					"Parlor",
					"Pantry",
					"Drawing Room",
					"Pump Room",
					"Workshop",
					"Conference Room",
					"Master Bedroom",
					"Hallway",
					"East Wing Hall",
					"Secret Passage",
					"Foyer",
					"Great Hall",
					"Cloister",
					"Chapel",
					"Casino",
					"Mechanarium",
					"Throne Room",
					"Lost & Found",
				],
			),
			(
				Unusual,
				&[
					"Walk-In Closet",
					"Office",
					"Chamber of Mirrors",
					"Laboratory",
					"Guest Bedroom",
					"Passageway",
					"Patio",
					"Gymnasium",
					"Furnace",
				],
			),
			(
				Rare,
				&[
					"Rumpus Room",
					"Library",
					"Bedroom",
					"Servant's Quarters",
					"Bunk Room",
					"Corridor",
					"Lavatory",
					"Archives",
					"Darkroom",
				],
			),
		];
		DrawState {
			day: 150,
			veteran: Veteran::Off,
			room46: true,
			solarium: false,
			counters: Counters {
				// Bart: well over 8.
				drafting_studio_drafts: 8,
				..Counters::default()
			},
			flags: Flags {
				// At B8 (a fixed piece here).
				foundation_present: true,
				west_gate_open: true,
				..Flags::default()
			},
			conservatory_in_pool: true,
			morning_rooms: 0,
			overrides: overrides
				.iter()
				.flat_map(|&(r, rooms)| rooms.iter().map(move |room| (room.to_string(), r)))
				.collect(),
			copies: [
				("Parlor", 3),
				("Workshop", 2),
				("Den", 2),
				("Wine Cellar", 2),
				("Aquarium", 2),
				("Observatory", 2),
				("Dining Room", 2),
				("Cloister", 2),
			]
			.into_iter()
			.map(|(room, n)| (room.to_string(), n))
			.collect(),
		}
	}

	/// How many copies of a floorplan are in the pool (1 unless listed).
	pub fn copies(&self, room: &str) -> u32 {
		self.copies.get(room).copied().unwrap_or(1)
	}
}

/// Late slot 3 at ranks 6–9: the sheet and Fextralife disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LateSlot3 {
	#[default]
	Sheet,
	Fextralife,
}

/// Readings of the sources that aren't settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switches {
	/// "Day N" in the wiki means N or later (the wiki says so); false reads it as day N only.
	pub day_thresholds_onwards: bool,
	pub late_slot3: LateSlot3,
}

impl Default for Switches {
	fn default() -> Switches {
		Switches {
			day_thresholds_onwards: true,
			late_slot3: LateSlot3::Sheet,
		}
	}
}

/// Provisional (Fextralife; the V Mode post agrees on week 2 usually being days 6–24).
const ERA_W2_START: u32 = 6;
const ERA_LATE_START: u32 = 25;

struct Data {
	/// Per rank (index 0 is rank 1): w1, w2_s1, w2_s23, s1, s23, solarium_s23.
	rows: [[[f64; 4]; 6]; 9],
	/// Fextralife's late slot 3, ranks 6–9.
	fextralife_late_slot3: [[f64; 4]; 4],
	fallback: [[Rarity; 4]; 4],
	library_fallback: Vec<String>,
	usual: BTreeMap<String, Rarity>,
	displayed: BTreeMap<String, Rarity>,
	/// Every floorplan in the sheet, unlockable ones included.
	sheet: std::collections::BTreeSet<String>,
}

static DATA: LazyLock<Data> = LazyLock::new(load);

fn rarity(v: &Value) -> Rarity {
	Rarity::from_name(v.as_str().expect("rarity name")).expect("known rarity")
}

fn odds(v: &Value) -> [f64; 4] {
	let a = v.as_array().expect("odds array");
	assert_eq!(a.len(), 4);
	[0, 1, 2, 3].map(|i| a[i].as_f64().expect("number"))
}

fn load() -> Data {
	let d: Value = serde_json::from_str(include_str!("../data/draw_data.json")).expect("draw data");
	let table = &d["rarity_probability_table"];
	let rows = std::array::from_fn(|i| {
		let row = &table["rows"][(i + 1).to_string()];
		["w1", "w2_s1", "w2_s23", "s1", "s23", "solarium_s23"].map(|k| odds(&row[k]))
	});
	let fx = &table["fextralife_differences"]["late_slot3_ranks_6_9"]["fextralife"];
	let fextralife_late_slot3 = std::array::from_fn(|i| odds(&fx[(i + 6).to_string()]));
	let fb = &d["deck_structure"]["fallback_order_by_rolled_rarity"];
	let fallback = Rarity::ALL.map(|r| {
		let a = fb[r.name()].as_array().expect("fallback order");
		[0, 1, 2, 3].map(|i| rarity(&a[i]))
	});
	let library_fallback = fb["Library_any_roll"]
		.as_array()
		.expect("library fallback")
		.iter()
		.map(|v| v.as_str().expect("name").to_string())
		.collect();

	// The sheet's rows with no unlock; the first row of a name wins.
	let mut usual = BTreeMap::new();
	let mut sheet = std::collections::BTreeSet::new();
	for row in d["rooms_all_from_sheet"]["rows"].as_array().expect("rows") {
		sheet.insert(row["name"].as_str().expect("name").to_string());
		if row["unlock"].is_null()
			&& let Some(r) = row["rarity_usual_dynamic"]
				.as_str()
				.filter(|s| !s.is_empty())
		{
			let name = row["name"].as_str().expect("name").to_string();
			usual
				.entry(name)
				.or_insert(Rarity::from_name(r).expect("known rarity"));
		}
	}
	usual
		.entry("Mount Holly Gift Shop".to_string())
		.or_insert(Rarity::Unusual);
	// T's default Dynamic Rarity (the sheet says Commonplace).
	usual.insert("Billiard Room".to_string(), Rarity::Standard);

	let mut displayed = BTreeMap::new();
	for r in Rarity::ALL {
		for n in d["base_rarity_in_initial_pool"][r.name()]
			.as_array()
			.expect("pool list")
		{
			displayed.insert(n.as_str().expect("name").to_string(), r);
		}
	}
	for (n, v) in d["dynamic_rarity"]["rooms"].as_object().expect("rooms") {
		displayed.insert(n.clone(), rarity(&v["displayed"]));
	}

	Data {
		rows,
		fextralife_late_slot3,
		fallback,
		library_fallback,
		usual,
		displayed,
		sheet,
	}
}

/// A room's usual Dynamic Rarity (what applies when no rule does).
pub fn usual(room: &str) -> Option<Rarity> {
	DATA.usual.get(room).copied()
}

/// The rarity shown in the directory, and what resetting a room's rarity sets.
pub fn displayed(room: &str) -> Option<Rarity> {
	DATA.displayed.get(room).copied()
}

/// Whether the sheet has a floorplan of this name (unlockable ones included).
pub fn in_sheet(room: &str) -> bool {
	DATA.sheet.contains(room)
}

/// Every room with a usual rarity.
pub fn rooms_with_usual() -> impl Iterator<Item = &'static str> {
	DATA.usual.keys().map(String::as_str)
}

/// Every room with a displayed rarity.
pub fn rooms_with_displayed() -> impl Iterator<Item = &'static str> {
	DATA.displayed.keys().map(String::as_str)
}

fn day_ge(state: &DrawState, sw: &Switches, n: u32) -> bool {
	if sw.day_thresholds_onwards {
		state.day >= n
	} else {
		state.day == n
	}
}

/// With Veteran Mode, week 2 rates apply from day 2 (T, V Mode post).
pub fn era(state: &DrawState) -> Era {
	if state.day >= ERA_LATE_START {
		Era::Late
	} else if state.day >= ERA_W2_START || (state.veteran_on() && state.day >= 2) {
		Era::Week2
	} else {
		Era::Week1
	}
}

/// Percent chances of each rarity for a normal draw, by rank (1–9) and slot (1–3).
pub fn slot_rarity_distribution(rank: u8, slot: u8, state: &DrawState, sw: &Switches) -> [f64; 4] {
	assert!((1..=9).contains(&rank) && (1..=3).contains(&slot));
	let [w1, w2_s1, w2_s23, s1, s23, solarium] = DATA.rows[rank as usize - 1];
	let era = era(state);
	if state.solarium && slot >= 2 {
		return solarium;
	}
	match era {
		Era::Week1 => w1,
		Era::Week2 if slot == 1 => w2_s1,
		Era::Week2 => w2_s23,
		Era::Late if slot == 1 => s1,
		Era::Late if slot == 3 && rank >= 6 && sw.late_slot3 == LateSlot3::Fextralife => {
			DATA.fextralife_late_slot3[rank as usize - 6]
		}
		Era::Late => s23,
	}
}

/// Deck search order after rolling a rarity (source R).
pub fn fallback_order(rolled: Rarity, library: bool) -> [Rarity; 4] {
	if !library {
		return DATA.fallback[rolled.index()];
	}
	let mut out = Vec::with_capacity(4);
	for name in &DATA.library_fallback {
		let r = if name == "rolled" {
			rolled
		} else {
			Rarity::from_name(name).expect("known rarity")
		};
		if !out.contains(&r) {
			out.push(r);
		}
	}
	out.try_into().expect("four rarities")
}

/// Required eligible-floorplan counts for a deck to be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeckSizes {
	pub free: u32,
	/// By rarity.
	pub gem: [u32; 4],
}

pub fn required_deck_sizes(state: &DrawState) -> DeckSizes {
	let gem = if state.veteran_on() || state.room46 || state.day >= 16 {
		[5, 5, 4, 4]
	} else if state.day >= 8 {
		[4, 4, 3, 3]
	} else {
		[4, 3, 3, 3]
	};
	DeckSizes { free: 3, gem }
}

/// How many of the day's opening drafts are always Free draws (days 1–3 only).
pub fn forced_free_drafts(state: &DrawState) -> u32 {
	if state.day > 3 {
		0
	} else if state.veteran_on() {
		2
	} else {
		6 - state.day
	}
}

/// The chance that a room is blocked from drafting today (T: 1.7.3 and the V Mode post).
///
/// Separate from rarity: a blocked room can't be drafted at all that day.
pub fn drafting_blocks(state: &DrawState) -> BTreeMap<&'static str, f64> {
	let mut out = BTreeMap::new();
	let vet_or_46 = state.veteran_on() || state.room46;
	// Drafting Studio: activating Veteran Mode on day 1 does not remove its block.
	let mut p_free = 1.0;
	if state.day <= 2 && !vet_or_46 {
		p_free *= 0.05;
	}
	if state.counters.drafting_studio_drafts >= 8 {
		p_free *= 0.7;
	}
	if p_free < 1.0 {
		out.insert("Drafting Studio", 1.0 - p_free);
	}
	// Master Bedroom: activating Veteran Mode on day 1 does remove it.
	// The same holds for the Study and the Library (V Mode post); Room 46 lifting
	// those two is an inference from the Master Bedroom rule.
	let early_pool = !vet_or_46 && state.veteran != Veteran::ActivatedDay1;
	if state.day <= 2 && early_pool {
		out.insert("Master Bedroom", 0.95);
		out.insert("Study", 1.0);
	}
	if state.day <= 4 && early_pool {
		out.insert("Library", 0.8);
	}
	out
}

/// One possible start of day: its chance, and the rooms whose rarity differs from usual.
pub type Outcome = (f64, BTreeMap<String, Rarity>);

/// Day-start outcomes. Deterministic rules are folded into every outcome; random rules
/// (including joint events) are enumerated; permanent overrides are applied last.
pub fn day_start_events(state: &DrawState, sw: &Switches) -> Vec<Outcome> {
	use Rarity::*;
	let c = &state.counters;
	let f = &state.flags;
	let mut det: BTreeMap<String, Rarity> = BTreeMap::new();
	let mut set = |room: &str, r: Rarity| {
		det.insert(room.to_string(), r);
	};

	// Deterministic start-of-day rules.
	if state.early(2) {
		for (room, r) in [
			("Billiard Room", Unusual),
			("The Pool", Unusual),
			("Drafting Studio", Rare),
			("Pump Room", Rare),
			("Coat Check", Rare),
			("Freezer", Rare),
			("Observatory", Unusual),
			("Lavatory", Commonplace),
			("Archives", Rare),
		] {
			set(room, r);
		}
	}
	if state.early(1) {
		set("Commissary", Unusual);
		set("Darkroom", Unusual);
	}
	if state.early(4) {
		set("Library", Rare);
		set("Laboratory", Unusual);
		set("Gymnasium", Unusual);
	}
	if state.early(7) {
		set("Study", Rare);
		set("Master Bedroom", Rare);
	}
	if (4..8).contains(&c.drafting_studio_drafts) {
		set("Drafting Studio", Rare);
	}
	// T: "From Day 2 onwards, if not Room 46 or the West Gate unlocked".
	if day_ge(state, sw, 2) && !state.room46 && !f.west_gate_open {
		set("Utility Closet", Commonplace);
	}
	if f.her_ladyship_drafted {
		set("Walk-In Closet", Commonplace);
		set("Boudoir", Commonplace);
	}
	if f.package_delivered {
		set("Mail Room", Commonplace);
	}
	if f.cloister_upgraded {
		set("Cloister", Standard);
	}
	if f.aquarium_experiment {
		set("Aquarium", Commonplace);
	}
	// T: Foundation never drafted, and day 1–9 or Room 46 not reached: Rare.
	if !f.foundation_present && (state.day <= 9 || !state.room46) {
		set("Master Bedroom", Rare);
	}

	// Midday rules that become standing state.
	if state.activated_today() {
		for (room, r) in [
			("Billiard Room", Commonplace),
			("Utility Closet", Commonplace),
			("Library", Unusual),
			("Boiler Room", Standard),
			("Pump Room", Standard),
			("Workshop", Standard),
			("Laboratory", Standard),
			("Coat Check", Standard),
			("Freezer", Rare),
			("Archives", Unusual),
			("Gymnasium", Standard),
			("Darkroom", Standard),
			("Commissary", Commonplace),
		] {
			set(room, r);
		}
	}
	if f.gear_wrench_picked {
		set("Boiler Room", Standard);
		set("Workshop", Standard);
	}
	if f.battery_pack_picked {
		set("Workshop", Standard);
	}
	// T: Room 46 or Veteran Mode gives Unusual, overriding the day 21 check.
	if f.foundation_rank4_entered {
		if state.veteran_on() || state.room46 {
			set("The Foundation", Unusual);
		} else if state.day >= 21 {
			set("The Foundation", Standard);
		} else if state.day >= 7 {
			set("The Foundation", Unusual);
		}
	}
	if f.terrace_rank3_entered && state.day == 1 {
		set("Terrace", Unusual);
	}
	match c.coat_check_draws {
		0 => {}
		1 => set("Coat Check", Standard),
		_ => set("Coat Check", Unusual),
	}

	// Random events, each a list of (chance, overrides) summing to 1.
	type Event = Vec<(f64, Vec<(&'static str, Rarity)>)>;
	let mut events: Vec<Event> = Vec::new();
	// T (1.7.3): from day 10, only while Room 46 has not been reached.
	if day_ge(state, sw, 10) && !state.room46 {
		events.push(vec![
			(0.08, vec![("Chamber of Mirrors", Standard)]),
			(0.92, vec![]),
		]);
	}
	if day_ge(state, sw, 17) || state.room46 {
		events.push(vec![
			(0.6, vec![("Boiler Room", Standard)]),
			(0.4, vec![("Workshop", Standard)]),
		]);
	}
	if state.day >= 3 && !state.room46 && c.coat_check_draws == 0 {
		events.push(vec![
			(0.25, vec![("Coat Check", Commonplace)]),
			(0.75, vec![]),
		]);
	}
	if c.guest_bedroom_drafts >= 5 && !state.room46 {
		events.push(vec![
			(0.5, vec![("Guest Bedroom", Standard)]),
			(0.5, vec![]),
		]);
	}
	if c.lavatory_drafts >= 3 {
		events.push(vec![(0.4, vec![("Lavatory", Unusual)]), (0.6, vec![])]);
	}
	// T: Foundation drafted, day 7 or later.
	if state.day >= 7 && f.foundation_present {
		events.push(vec![
			(
				0.3,
				vec![("Billiard Room", Unusual), ("Master Bedroom", Standard)],
			),
			(0.7, vec![]),
		]);
	}
	if f.terrace_rank3_entered && state.day != 1 {
		events.push(vec![
			(0.4, vec![("Terrace", Commonplace)]),
			(0.6, vec![("Terrace", Standard)]),
		]);
	}

	let mut outcomes = vec![(1.0, det)];
	for event in &events {
		let mut next = Vec::with_capacity(outcomes.len() * event.len());
		for (p, merged) in &outcomes {
			for (q, ov) in event {
				let mut m = merged.clone();
				for &(room, r) in ov {
					m.insert(room.to_string(), r);
				}
				next.push((p * q, m));
			}
		}
		outcomes = next;
	}
	// Conservatory and Gear Wrench overrides win over every rule (assuming the joint
	// rolls still happen for the other room of an exclusive pair; the wiki doesn't say).
	for (_, m) in &mut outcomes {
		m.extend(state.overrides.iter().map(|(k, v)| (k.clone(), *v)));
	}
	outcomes
}

/// A room's Dynamic Rarity at the start of the day, as chances by rarity.
/// None if the room has no usual rarity and some outcome leaves it unset.
pub fn dynamic_rarity_distribution(
	room: &str,
	state: &DrawState,
	sw: &Switches,
) -> Option<[f64; 4]> {
	distribution(room, &day_start_events(state, sw))
}

fn distribution(room: &str, outcomes: &[Outcome]) -> Option<[f64; 4]> {
	let base = usual(room);
	let mut dist = [0.0; 4];
	for (p, ov) in outcomes {
		let r = ov.get(room).copied().or(base)?;
		dist[r.index()] += p;
	}
	Some(dist)
}

/// Rooms whose Dynamic Rarity may differ from their usual rarity today, with their
/// distributions.
pub fn deviations(state: &DrawState, sw: &Switches) -> BTreeMap<String, [f64; 4]> {
	let outcomes = day_start_events(state, sw);
	let mut rooms: Vec<&String> = outcomes.iter().flat_map(|(_, m)| m.keys()).collect();
	rooms.sort();
	rooms.dedup();
	let mut out = BTreeMap::new();
	for room in rooms {
		let Some(d) = distribution(room, &outcomes) else {
			continue;
		};
		let is_usual = usual(room).is_some_and(|u| {
			Rarity::ALL
				.iter()
				.all(|&r| (d[r.index()] - if r == u { 1.0 } else { 0.0 }).abs() < 1e-9)
		});
		if !is_usual {
			out.insert(room.clone(), d);
		}
	}
	out
}

/// Conservatory reset: sets the room to its displayed rarity (not its usual one), and
/// its Dynamic Rarity stays ignored from then on. Returns the rarity set, if known.
pub fn reset_rarity(room: &str, state: &mut DrawState) -> Option<Rarity> {
	let r = displayed(room).or(usual(room))?;
	state.overrides.insert(room.to_string(), r);
	Some(r)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn fallback_orders() {
		use Rarity::*;
		assert_eq!(
			fallback_order(Unusual, false),
			[Unusual, Standard, Commonplace, Rare]
		);
		assert_eq!(
			fallback_order(Standard, true),
			[Standard, Rare, Unusual, Commonplace]
		);
		assert_eq!(
			fallback_order(Rare, true),
			[Rare, Unusual, Standard, Commonplace]
		);
	}

	#[test]
	fn current_state() {
		let s = DrawState::current();
		let sw = Switches::default();
		assert_eq!(era(&s), Era::Late);
		assert_eq!(s.overrides.len(), 57);
		for room in s.overrides.keys().chain(s.copies.keys()) {
			assert!(in_sheet(room), "{room}");
		}
		assert_eq!(
			(s.copies("Parlor"), s.copies("Den"), s.copies("Study")),
			(3, 2, 1)
		);
		let blocks = drafting_blocks(&s);
		assert_eq!(blocks.keys().collect::<Vec<_>>(), [&"Drafting Studio"]);
		assert!((blocks["Drafting Studio"] - 0.3).abs() < 1e-12);
		// The only random rule left is the Foundation's, on the Billiard Room.
		let devs = deviations(&s, &sw);
		let random: Vec<_> = devs
			.keys()
			.filter(|r| !s.overrides.contains_key(*r))
			.collect();
		assert_eq!(random, ["Billiard Room"]);
		assert_eq!(devs["Billiard Room"], [0.0, 0.7, 0.3, 0.0]);
		for (room, &r) in &s.overrides {
			let mut want = [0.0; 4];
			want[r.index()] = 1.0;
			assert_eq!(
				dynamic_rarity_distribution(room, &s, &sw),
				Some(want),
				"{room}"
			);
		}
	}

	#[test]
	fn distributions_sum_to_one() {
		let mut s = DrawState::new(12);
		s.counters.lavatory_drafts = 3;
		s.flags.foundation_present = true;
		s.flags.terrace_rank3_entered = true;
		let sw = Switches::default();
		let total: f64 = day_start_events(&s, &sw).iter().map(|(p, _)| p).sum();
		assert!((total - 1.0).abs() < 1e-12);
		for d in deviations(&s, &sw).values() {
			assert!((d.iter().sum::<f64>() - 1.0).abs() < 1e-12);
		}
	}
}
