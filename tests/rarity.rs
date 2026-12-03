//! Checks the rarity resolver against the Python version's answers, recorded in
//! `tests/draw_state.json` by `crosscheck/draw_state_gen.py`.

use pipes::rarity::{
	self, DrawState, Era, LateSlot3, Rarity, Switches, Veteran, deviations, drafting_blocks, era,
	fallback_order, forced_free_drafts, required_deck_sizes, slot_rarity_distribution,
};
use serde_json::Value;
use std::collections::BTreeMap;

const FIXTURE: &str = include_str!("draw_state.json");
const TOLERANCE: f64 = 1e-6;

fn fixture() -> Value {
	serde_json::from_str(FIXTURE).expect("fixture")
}

fn rarity_of(v: &Value) -> Rarity {
	Rarity::from_name(v.as_str().expect("rarity name")).expect("known rarity")
}

fn odds(v: &Value) -> [f64; 4] {
	let a = v.as_array().expect("odds");
	[0, 1, 2, 3].map(|i| a[i].as_f64().expect("number"))
}

/// A distribution recorded as {rarity: chance}, with missing rarities at 0.
fn distribution(v: &Value) -> [f64; 4] {
	let mut d = [0.0; 4];
	for (k, p) in v.as_object().expect("distribution") {
		d[Rarity::from_name(k).expect("known rarity").index()] = p.as_f64().expect("number");
	}
	d
}

fn close(a: &[f64; 4], b: &[f64; 4]) -> bool {
	a.iter().zip(b).all(|(x, y)| (x - y).abs() < TOLERANCE)
}

fn state(v: &Value) -> DrawState {
	let mut s = DrawState::new(v["day"].as_u64().expect("day") as u32);
	s.veteran = match v["veteran"].as_str().expect("veteran") {
		"off" => Veteran::Off,
		"on" => Veteran::On,
		"activated_day1" => Veteran::ActivatedDay1,
		other => panic!("unknown Veteran Mode {other}"),
	};
	s.room46 = v["room46"].as_bool().expect("room46");
	s.solarium = v["solarium"].as_bool().expect("solarium");
	let c = &v["counters"];
	let count = |k: &str| c[k].as_u64().expect("counter") as u32;
	s.counters.guest_bedroom_drafts = count("guest_bedroom_drafts");
	s.counters.lavatory_drafts = count("lavatory_drafts");
	s.counters.drafting_studio_drafts = count("drafting_studio_drafts");
	s.counters.coat_check_draws = count("coat_check_draws");
	for f in v["flags"].as_array().expect("flags") {
		let flag = match f.as_str().expect("flag") {
			"her_ladyship_drafted" => &mut s.flags.her_ladyship_drafted,
			"package_delivered" => &mut s.flags.package_delivered,
			"cloister_upgraded" => &mut s.flags.cloister_upgraded,
			"foundation_present" => &mut s.flags.foundation_present,
			"foundation_rank4_entered" => &mut s.flags.foundation_rank4_entered,
			"aquarium_experiment" => &mut s.flags.aquarium_experiment,
			"gear_wrench_picked" => &mut s.flags.gear_wrench_picked,
			"battery_pack_picked" => &mut s.flags.battery_pack_picked,
			"west_gate_open" => &mut s.flags.west_gate_open,
			"terrace_rank3_entered" => &mut s.flags.terrace_rank3_entered,
			other => panic!("unknown flag {other}"),
		};
		*flag = true;
	}
	for (room, r) in v["overrides"].as_object().expect("overrides") {
		s.overrides.insert(room.clone(), rarity_of(r));
	}
	s
}

fn switches(v: &Value) -> Switches {
	Switches {
		day_thresholds_onwards: v["day_thresholds_onwards"].as_bool().expect("switch"),
		late_slot3: match v["late_slot3"].as_str().expect("switch") {
			"sheet" => LateSlot3::Sheet,
			"fextralife" => LateSlot3::Fextralife,
			other => panic!("unknown late slot 3 source {other}"),
		},
	}
}

#[test]
fn usual_and_reset_rarities() {
	let f = fixture();
	let usual = f["usual"].as_object().expect("usual");
	assert_eq!(rarity::rooms_with_usual().count(), usual.len());
	for (room, r) in usual {
		assert_eq!(rarity::usual(room), Some(rarity_of(r)), "{room}");
	}
	for (room, r) in f["reset"].as_object().expect("reset") {
		let mut s = DrawState::new(1);
		assert_eq!(
			rarity::reset_rarity(room, &mut s),
			Some(rarity_of(r)),
			"{room}"
		);
		assert_eq!(s.overrides.get(room), Some(&rarity_of(r)));
	}
}

#[test]
fn fallback_orders() {
	let f = fixture();
	for (kind, library) in [("normal", false), ("library", true)] {
		for r in Rarity::ALL {
			let want: Vec<Rarity> = f["fallback"][kind][r.name()]
				.as_array()
				.expect("order")
				.iter()
				.map(rarity_of)
				.collect();
			assert_eq!(fallback_order(r, library).to_vec(), want, "{kind} {r:?}");
		}
	}
}

#[test]
fn matches_python() {
	let f = fixture();
	let cases = f["cases"].as_array().expect("cases");
	assert!(cases.len() > 500);
	for (i, case) in cases.iter().enumerate() {
		let s = state(&case["state"]);
		let sw = switches(&case["switches"]);
		let ctx = format!("case {i}: {}", case["state"]);

		let want_era = match case["era"].as_str().expect("era") {
			"Week1" => Era::Week1,
			"Week2" => Era::Week2,
			"Late" => Era::Late,
			other => panic!("unknown era {other}"),
		};
		assert_eq!(era(&s), want_era, "{ctx}");

		let sizes = required_deck_sizes(&s);
		let ds = &case["deck_sizes"];
		assert_eq!(sizes.free as u64, ds["free"].as_u64().unwrap(), "{ctx}");
		let gem: Vec<u32> = ds["gem"]
			.as_array()
			.unwrap()
			.iter()
			.map(|v| v.as_u64().unwrap() as u32)
			.collect();
		assert_eq!(sizes.gem.to_vec(), gem, "{ctx}");

		assert_eq!(
			forced_free_drafts(&s) as u64,
			case["forced_free_drafts"].as_u64().unwrap(),
			"{ctx}"
		);

		let blocks = drafting_blocks(&s);
		let want = case["drafting_blocks"].as_object().unwrap();
		assert_eq!(blocks.len(), want.len(), "{ctx}: {blocks:?}");
		for (room, p) in want {
			let got = blocks.get(room.as_str()).copied();
			assert!(
				got.is_some_and(|g| (g - p.as_f64().unwrap()).abs() < TOLERANCE),
				"{ctx}: {room} blocked {got:?}, want {p}"
			);
		}

		let devs = deviations(&s, &sw);
		let want: BTreeMap<&String, [f64; 4]> = case["deviations"]
			.as_object()
			.unwrap()
			.iter()
			.map(|(k, v)| (k, distribution(v)))
			.collect();
		assert_eq!(
			devs.keys().collect::<Vec<_>>(),
			want.keys().copied().collect::<Vec<_>>(),
			"{ctx}"
		);
		for (room, d) in &want {
			assert!(
				close(&devs[*room], d),
				"{ctx}: {room} {:?}, want {d:?}",
				devs[*room]
			);
		}

		for rank in 1..=9u8 {
			for slot in 1..=3u8 {
				let want = odds(&case["slot_odds"][rank as usize - 1][slot as usize - 1]);
				let got = slot_rarity_distribution(rank, slot, &s, &sw);
				assert!(close(&got, &want), "{ctx}: rank {rank} slot {slot}");
			}
		}
	}
}
