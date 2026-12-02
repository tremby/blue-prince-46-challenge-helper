//! Tests for the rules, the live state, the search, and the planner, ported
//! from the Python version's test_pipes.py.

use pipes::geom::{Dirs, Pos};
use pipes::pieces::{self, PieceId};
use pipes::rules::{self, Elevator};
use pipes::search::{self, Limits, Outcome};
use pipes::state::State;
use std::time::Duration;

fn c(s: &str) -> Pos {
	Pos::parse(s).unwrap()
}

fn d(s: &str) -> Dirs {
	Dirs::parse(s).unwrap()
}

fn p(s: &str) -> PieceId {
	PieceId::resolve(s).unwrap()
}

/// A state with the given (cell, dirs, piece) placements made in order.
fn placed(steps: &[(&str, &str, &str)]) -> State {
	let mut s = State::new();
	for &(cell, dirs, piece) in steps {
		s.place(c(cell), d(dirs), p(piece), None).unwrap();
	}
	s
}

#[test]
fn must_connect_back() {
	let mut s = State::new();
	assert!(s.place(c("C2"), d("EW"), pieces::GAL, None).is_err());
}

#[test]
fn source_must_be_reachable() {
	let mut s = State::new();
	// ant points down at C8, but nothing has reached ant yet.
	assert!(
		s.place(c("C8"), d("N"), pieces::STU, Some(c("C9")))
			.is_err()
	);
}

#[test]
fn can_connect_to_unreachable_neighbor() {
	// An L at C8 placed from B8 also connects up to ant, reaching it.
	let s = placed(&[("C8", "WN", "lab")]);
	assert!(s.reach().contains(c("C9")));
}

#[test]
fn prerequisites() {
	let mut s = State::new();
	assert!(s.place(c("C8"), d("WS"), pieces::RM8, None).is_err());
	s.place(c("C2"), d("NS"), pieces::GAL, None).unwrap();
	// gal has to be walked into, for key 8.
	assert!(s.place(c("C8"), d("WS"), pieces::RM8, None).is_err());
	s.move_to(c("C2")).unwrap();
	s.place(c("C8"), d("WS"), pieces::RM8, None).unwrap();
	assert!(s.place(c("D1"), d("W"), pieces::SAU, None).is_err());
}

#[test]
fn rm8_wrong_turn() {
	let mut s = placed(&[("C2", "NS", "gal")]);
	// From B8, heading east: right is south, so W+N turns left.
	assert!(s.place(c("C8"), d("WN"), pieces::RM8, None).is_err());
}

#[test]
fn gar_orientation() {
	let base = [
		("C2", "NS", "gal"),
		("C3", "SW", "obs"),
		("B3", "EW", "wor"),
		("A3", "EN", "lab"),
	];
	let mut s = placed(&base);
	assert!(s.place(c("A4"), d("N"), pieces::GAR, None).is_err());
	let mut s = placed(&base);
	s.place(c("A4"), d("S"), pieces::GAR, None).unwrap();
}

fn mir_setup() -> State {
	placed(&[
		("C2", "NSEW", "rot"),
		("B2", "EN", "obs"),
		("D2", "WN", "lab"),
		("C3", "S", "mir"),
		("B3", "SE", "par"),
		("D3", "SN", "wor"),
		("D4", "SW", "pan"),
	])
}

#[test]
fn mir_needs_opposite_side() {
	assert_eq!(mir_setup().reach().active, 0);
}

#[test]
fn mir_activates() {
	let mut s = mir_setup();
	s.place(c("C4"), d("ES"), pieces::BIL, None).unwrap();
	let r = s.reach();
	assert_eq!(r.active, c("C3").bit());
	use pipes::geom::Dir;
	assert_eq!(
		rules::mir_activation_sides(&s.grid, c("C3"), r.reachable),
		Some((Dir::N, Dir::W))
	);
}

#[test]
fn cant_place_from_inactive_mir() {
	let mut s = placed(&[("C2", "NS", "gal"), ("C3", "S", "mir")]);
	assert!(
		s.place(c("B3"), d("E"), pieces::STU, Some(c("C3")))
			.is_err()
	);
}

#[test]
fn walk_and_undo() {
	let mut s = placed(&[("C2", "NS", "gal"), ("C3", "SE", "obs")]);
	assert_eq!(s.player.pos, c("C2"));
	assert_eq!(s.player.steps, 59);
	s.move_to(c("B8")).unwrap(); // C2 > C1, then fast travel to fou for 3
	assert_eq!(s.player.steps, 55);
	assert_eq!(s.player.elevator, Elevator::Up);
	s.undo().unwrap();
	assert_eq!(s.player.pos, c("C2"));
	assert_eq!(s.player.steps, 59);
}

#[test]
fn elevator() {
	let mut s = State::new();
	s.move_to(c("B8")).unwrap();
	s.set_elevator(Elevator::Down);
	assert!(s.route_to(c("C1")).is_none());
}

#[test]
fn clear_refuses_to_strand() {
	let mut s = placed(&[
		("C2", "NS", "gal"),
		("C3", "SE", "obs"),
		("D3", "WN", "lab"),
	]);
	assert!(s.clear(c("C3")).is_err());
	s.clear_many(&[c("C3"), c("D3")]).unwrap();
	assert_eq!(s.order, [c("C2")]);
}

#[test]
fn load_infers_order() {
	let mut s = State::new();
	s.load_placements(&[
		(c("D3"), d("WN"), pieces::LAB, None),
		(c("C3"), d("SE"), pieces::OBS, None),
		(c("C2"), d("NS"), pieces::GAL, None),
	])
	.unwrap();
	assert_eq!(s.order, [c("C2"), c("C3"), c("D3")]);
}

/// A full solve from a partly filled grid, then the plan replayed through
/// the live state, which must accept every step and end where the plan
/// says.
#[test]
fn solve_and_replay() {
	let mut s = placed(&[("C2", "NS", "gal")]);
	let limits = Limits {
		nodes: u64::MAX,
		time: Duration::from_secs(120),
		workers: 1,
	};
	let v = search::verify(&s.grid, s.player, limits);
	let Outcome::Sat(_) = v.result.outcome else {
		panic!("not solved: {}", v.result.note);
	};
	let plan = v.plan.unwrap();
	assert_eq!(rules::layout_problems(&plan.layout), Vec::<String>::new());
	for st in &plan.steps {
		s.apply_step(st).unwrap();
	}
	assert_eq!(s.player, plan.final_player);
	assert_eq!(s.grid.len(), 45);
}

#[test]
fn parallel_solve_agrees() {
	let s = placed(&[("C2", "NS", "gal")]);
	let limits = Limits {
		nodes: u64::MAX,
		time: Duration::from_secs(120),
		workers: 4,
	};
	let r = search::search(&s.grid, limits);
	let Outcome::Sat(layout) = r.outcome else {
		panic!("not solved: {}", r.note);
	};
	assert!(rules::layout_problems(&layout).is_empty());
}

/// rot at C2, placed from ent, open on `open`; then lab at D2, placed from
/// rot.
fn rot_setup(open: &str) -> State {
	let mut s = State::new();
	s.place(c("C2"), d(open), pieces::ROT, None).unwrap();
	s
}

#[test]
fn rot_placed_with_its_l() {
	let s = rot_setup("SE");
	assert_eq!(s.grid.dirs(c("C2")), Dirs::ALL);
	assert_eq!(s.player.rot, d("SE"));
	// Without an L, only the side it was placed from is known.
	assert_eq!(rot_setup("NESW").player.rot, d("S"));
	// The L has to face the cell it's placed from.
	assert!(
		State::new()
			.place(c("C2"), d("NE"), pieces::ROT, None)
			.is_err()
	);
}

#[test]
fn rot_only_entered_through_open_sides() {
	let mut s = rot_setup("SE");
	s.place(c("D2"), d("WN"), pieces::LAB, None).unwrap();
	assert_eq!(s.player.pos, c("C2"));
	// Leaving towards D2 leaves it open that way and back the way we came.
	s.move_to(c("D2")).unwrap();
	assert_eq!(s.player.rot, d("SE"));
	s.move_to(c("C1")).unwrap();
	// Turned to face north and east, it can't be entered from ent.
	s.set_rot(d("NE")).unwrap();
	assert!(s.route_to(c("C2")).is_none());
	assert!(s.route_to(c("D2")).is_none());
	let check = pipes::checks::run_all(&s);
	let (_, status, msg) = check.iter().find(|c| c.0 == "rot").unwrap();
	assert_eq!(*status, pipes::checks::Status::Violated, "{msg}");
	s.undo().unwrap();
	assert!(s.route_to(c("D2")).is_some());
}

#[test]
fn rot_saved() {
	let s = rot_setup("SE");
	let json = pipes::save::to_json(&s);
	let mut t = State::new();
	pipes::save::load_json(&mut t, &json).unwrap();
	assert_eq!(t.player.rot, d("SE"));
	// Older files without it: just the side it was placed from.
	let old = json.replace(
		"\"rot\": [\n      \"E\",\n      \"S\"\n    ]",
		"\"rot\": []",
	);
	assert_ne!(old, json);
	let mut t = State::new();
	pipes::save::load_json(&mut t, &old).unwrap();
	assert_eq!(t.player.rot, d("S"));
}

#[test]
fn spr_bonus_on_first_entry() {
	let mut s = placed(&[("C2", "NS", "spr"), ("C3", "SE", "obs")]);
	// Placing obs from spr walked into it, with 5 cells filled.
	assert!(s.player.spr_entered);
	assert_eq!(s.player.steps, 60 - 1 + 4);
	assert_eq!(s.pickups.len(), 1);
	s.move_to(c("C1")).unwrap();
	s.move_to(c("C3")).unwrap();
	assert_eq!(s.player.steps, 63 - 1 - 2);
	s.undo().unwrap();
	s.undo().unwrap();
	s.undo().unwrap();
	assert!(!s.player.spr_entered);
	assert_eq!((s.player.steps, s.pickups.len()), (60, 0));
}

/// Walking into spr may take steps to 0, but running out before then ends
/// the game, so there's no bonus.
#[test]
fn spr_reached_on_last_step() {
	let mut s = placed(&[
		("C2", "NS", "gal"),
		("D1", "WN", "lab"),
		("D2", "SN", "spr"),
	]);
	s.move_to(c("C2")).unwrap();
	// C2, C1, D1, D2: 3 steps.
	s.set_steps(3);
	s.move_to(c("D2")).unwrap();
	assert!(s.player.spr_entered);
	// 0 left on reaching spr, then 6 from its bonus.
	assert_eq!(s.player.steps, 6);
	s.undo().unwrap();
	s.set_steps(2);
	let _ = s.move_to(c("D2"));
	assert!(!s.player.spr_entered);
	assert!(s.player.steps < 1);
}

#[test]
fn pickups_recorded_and_saved() {
	let mut s = placed(&[("C2", "NS", "spr")]);
	s.pickup(pipes::state::StepSource::Pan, 3).unwrap();
	s.pickup(pipes::state::StepSource::Spr, 4).unwrap();
	assert!(s.pickup(pipes::state::StepSource::Spr, 4).is_err());
	assert_eq!(s.player.steps, 67);
	let mut t = State::new();
	pipes::save::load_json(&mut t, &pipes::save::to_json(&s)).unwrap();
	assert_eq!(t.pickups, s.pickups);
	assert!(t.player.spr_entered);
}

/// With steps short, the plan goes by way of spr for its bonus, and the
/// plan replays.
#[test]
fn plan_detours_by_spr() {
	let mut s = placed(&[
		("C2", "NS", "gal"),
		("D1", "WN", "lab"),
		("D2", "SN", "spr"),
	]);
	s.move_to(c("C2")).unwrap();
	assert!(!s.player.spr_entered);
	s.set_steps(3);
	let limits = Limits {
		nodes: u64::MAX,
		time: Duration::from_secs(60),
		workers: 1,
	};
	let v = search::verify(&s.grid, s.player, limits);
	let plan = v.plan.expect("a plan");
	let st = plan
		.steps
		.iter()
		.find(|st| st.spr_bonus > 0)
		.expect("spr's bonus taken");
	assert!(st.spr_bonus > 6, "taken late, with more cells filled");
	for st in &plan.steps {
		s.apply_step(st).unwrap();
	}
	assert_eq!(s.player, plan.final_player);
}

#[test]
fn resources_set_undone_and_saved() {
	let mut s = State::new();
	let mut r = s.resources;
	r.counts[pipes::state::Resources::index("gems").unwrap()] = 5;
	s.set_resources(r);
	assert_eq!(s.resources.get("gems"), 5);
	let mut t = State::new();
	pipes::save::load_json(&mut t, &pipes::save::to_json(&s)).unwrap();
	assert_eq!(t.resources, s.resources);
	s.undo().unwrap();
	assert_eq!(s.resources.get("gems"), 0);
	assert_eq!(pipes::state::Resources::index("die"), Ok(0));
	assert_eq!(pipes::state::Resources::index("key"), Ok(3));
}

/// From the start, obs comes among the first placements, and of the free
/// D pieces, cck before any without a priority.
#[test]
fn plans_follow_priorities() {
	let s = State::new();
	let limits = Limits {
		nodes: u64::MAX,
		time: Duration::from_secs(60),
		workers: 1,
	};
	let plan = search::verify(&s.grid, s.player, limits)
		.plan
		.expect("a plan");
	let at = |p: PieceId| {
		plan.steps
			.iter()
			.position(|st| st.occ.piece() == Some(p))
			.unwrap()
	};
	assert!(at(pieces::OBS) < 3, "obs at {}", at(pieces::OBS));
	assert!(at(pieces::OBS) < at(pieces::LAB));
	for d in [
		pieces::STU,
		pieces::WLK,
		pieces::ATT,
		pieces::STO,
		pieces::WCL,
		pieces::VAU,
		pieces::MRM,
	] {
		assert!(at(pieces::CCK) < at(d), "cck after {d}");
	}
}

/// Plans fetch key 8 from gal before placing rm8, and the plan replays.
#[test]
fn plan_fetches_key8() {
	let mut s = placed(&[("B1", "EW", "gal")]);
	assert!(!s.player.key8);
	let limits = Limits {
		nodes: u64::MAX,
		time: Duration::from_secs(60),
		workers: 1,
	};
	let v = search::verify(&s.grid, s.player, limits);
	let plan = v.plan.expect("a plan");
	let rm8 = plan
		.steps
		.iter()
		.position(|st| st.occ.is(pipes::pieces::RM8))
		.expect("rm8 placed");
	assert!(
		plan.steps[..=rm8]
			.iter()
			.any(|st| st.path[1..].iter().any(|&(p, _)| p == c("B1"))),
		"gal entered by rm8"
	);
	for st in &plan.steps {
		s.apply_step(st).unwrap();
	}
	assert_eq!(s.player, plan.final_player);
	assert!(s.player.key8);
}

#[test]
fn key8_saved() {
	let mut s = placed(&[("B1", "EW", "gal")]);
	s.move_to(c("B1")).unwrap();
	assert!(s.player.key8);
	let mut t = State::new();
	pipes::save::load_json(&mut t, &pipes::save::to_json(&s)).unwrap();
	assert!(t.player.key8);
}

/// Saved under its earlier name.
#[test]
fn key8_old_name_loads() {
	let mut s = placed(&[("B1", "EW", "gal")]);
	s.move_to(c("B1")).unwrap();
	let json = pipes::save::to_json(&s).replace("\"key8\"", "\"gal_key\"");
	assert!(json.contains("gal_key"));
	let mut t = State::new();
	pipes::save::load_json(&mut t, &json).unwrap();
	assert!(t.player.key8);
}
