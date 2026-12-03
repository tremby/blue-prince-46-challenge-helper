//! Compare against answers recorded from the Python version on random
//! partial grids (see crosscheck/gen.py).

use pipes::geom::{CellType, Dirs, Pos};
use pipes::grid::{Cell, Grid, Occupant};
use pipes::pieces::{BOI, PMP, PieceId, SAU, UTI};
use pipes::rules::{self, Elevator, Player, Routes};
use pipes::search::{self, Limits, Outcome};
use pipes::state::State;
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize)]
struct Case {
	placed: Vec<Placed>,
	player: PlayerRec,
	reachable: Vec<String>,
	active: Vec<String>,
	budget: BudgetRec,
	type_slack: Vec<[u32; 2]>,
	queries: Vec<Query>,
	routes: Vec<RouteRec>,
	orders: Vec<OrderRec>,
	verify: Option<VerifyRec>,
}

#[derive(Deserialize)]
struct Placed {
	pos: String,
	dirs: String,
	piece: String,
	from: Option<String>,
}

#[derive(Deserialize)]
struct PlayerRec {
	pos: String,
	steps: i32,
	elevator: String,
	bal_entries: u32,
}

#[derive(Deserialize)]
struct BudgetRec {
	stubs: u32,
	loops: u32,
	cap: u32,
	joined: bool,
	mir_active: bool,
}

#[derive(Deserialize)]
struct Query {
	pos: String,
	dirs: String,
	piece: String,
	source: String,
	legal: bool,
}

#[derive(Deserialize)]
struct RouteRec {
	elevator: String,
	dest: String,
	route: Option<[u32; 3]>,
}

#[derive(Deserialize)]
struct OrderRec {
	extra: Vec<Placed>,
	ok: bool,
	stuck: Vec<String>,
}

#[derive(Deserialize)]
struct VerifyRec {
	result: String,
	seconds: f64,
	mir_x: bool,
}

fn c(s: &str) -> Pos {
	Pos::parse(s).unwrap()
}

fn d(s: &str) -> Dirs {
	Dirs::parse(s).unwrap()
}

fn occ(s: &str) -> Occupant {
	match s.strip_prefix('?') {
		Some(t) => Occupant::Any(CellType::from_letter(t.chars().next().unwrap()).unwrap()),
		None => Occupant::Piece(PieceId::resolve(s).unwrap()),
	}
}

fn elevator(s: &str) -> Elevator {
	if s == "up" {
		Elevator::Up
	} else {
		Elevator::Down
	}
}

fn bits(cells: &[String]) -> u64 {
	cells.iter().fold(0, |acc, s| acc | c(s).bit())
}

fn load_cases() -> Vec<Case> {
	let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/crosscheck.json");
	serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Pieces whose rules on the side they're placed from were added after the
/// Python version (boi's only in part).
const NEW_SIDE_RULES: [PieceId; 4] = [BOI, PMP, SAU, UTI];

/// Would placing `piece` at `pos` from `source` break one of the newer
/// rules?
fn breaks_new_rules(piece: &str, pos: &str, dirs: &str, source: &str) -> bool {
	let Ok(p) = PieceId::resolve(piece) else {
		return false;
	};
	let Some(back) = c(pos).direction_to(c(source)) else {
		return false;
	};
	NEW_SIDE_RULES.contains(&p) && !rules::source_side_ok(p, c(pos), d(dirs), back)
}

/// Could one of the newer rules bear on `piece` at `pos`? (boi in columns
/// A and E; pmp, sau, and uti in B1, D1, B9, and D9.)
fn near_new_rules(piece: &str, pos: &str) -> bool {
	let pos = c(pos);
	let beside_end = matches!(pos.col(), 1 | 3) && matches!(pos.row(), 1 | 9);
	match PieceId::resolve(piece) {
		Ok(BOI) => matches!(pos.col(), 0 | 4),
		Ok(PMP | SAU | UTI) => beside_end,
		_ => false,
	}
}

/// Cases recorded with a placement the newer rules forbid, which can't be
/// replayed.
fn replayable(case: &Case) -> bool {
	!case.placed.iter().any(|p| {
		p.from
			.as_deref()
			.is_some_and(|f| breaks_new_rules(&p.piece, &p.pos, &p.dirs, f))
	})
}

fn state_of(case: &Case) -> State {
	let mut s = State::new();
	let placements: Vec<_> = case
		.placed
		.iter()
		.map(|p| {
			(
				c(&p.pos),
				d(&p.dirs),
				PieceId::resolve(&p.piece).unwrap(),
				p.from.as_deref().map(c),
			)
		})
		.collect();
	s.load_placements(&placements).unwrap();
	let recorded: Vec<Pos> = placements.iter().map(|p| p.0).collect();
	assert_eq!(
		s.order, recorded,
		"recorded order should be legal as it stands"
	);
	s.player = Player {
		pos: c(&case.player.pos),
		steps: case.player.steps,
		elevator: elevator(&case.player.elevator),
		bal_entries: case.player.bal_entries,
		rot: Dirs::ALL,
		// The Python version had no spr bonus, nor key 8.
		spr_entered: true,
		key8: true,
	};
	s
}

#[test]
fn rules_agree() {
	let cases = load_cases();
	let mut queries = 0;
	let mut skipped = [0; 3];
	for (i, case) in cases.iter().enumerate() {
		if !replayable(case) {
			skipped[0] += 1;
			continue;
		}
		let s = state_of(case);
		let ctx = format!("case {i}: {:?}", s.grid);
		let r = s.reach();
		assert_eq!(r.reachable, bits(&case.reachable), "reachable, {ctx}");
		assert_eq!(r.active, bits(&case.active), "active, {ctx}");

		let b = rules::budget(&s.grid);
		let expect = &case.budget;
		assert_eq!(
			(b.stubs, b.loops, b.cap, b.joined, b.mir_active),
			(
				expect.stubs,
				expect.loops,
				expect.cap,
				expect.joined,
				expect.mir_active
			),
			"budget, {ctx}"
		);

		let slack: Vec<[u32; 2]> = rules::type_slack(&s.grid)
			.iter()
			.map(|t| [t.legal_cells, t.unplaced])
			.collect();
		assert_eq!(slack, case.type_slack, "type slack, {ctx}");

		for q in &case.queries {
			if breaks_new_rules(&q.piece, &q.pos, &q.dirs, &q.source) {
				skipped[1] += 1;
				continue;
			}
			let legal = rules::placement_ok(
				&s.grid,
				&r,
				c(&q.pos),
				d(&q.dirs),
				occ(&q.piece),
				c(&q.source),
			);
			let probs = rules::placement_problems(
				&s.grid,
				&r,
				c(&q.pos),
				d(&q.dirs),
				occ(&q.piece),
				Some(c(&q.source)),
			);
			assert_eq!(legal, probs.is_empty(), "placement_ok vs problems, {ctx}");
			assert_eq!(
				legal, q.legal,
				"{} {} at {} from {}: {probs:?}, {ctx}",
				q.piece, q.dirs, q.pos, q.source
			);
			queries += 1;
		}

		for e in [Elevator::Up, Elevator::Down] {
			// The Python version had rot open on every side.
			let routes = Routes::new(&s.grid, &r, s.player.pos, e, Dirs::ALL);
			for rec in case
				.routes
				.iter()
				.filter(|rec| elevator(&rec.elevator) == e)
			{
				let got = routes
					.to(c(&rec.dest))
					.map(|rt| [rt.weight, rt.steps, rt.bal_entries]);
				assert_eq!(
					got, rec.route,
					"route to {} with elevator {e}, {ctx}",
					rec.dest
				);
			}
		}

		for o in &case.orders {
			if case
				.placed
				.iter()
				.map(|p| (&p.piece, &p.pos))
				.chain(o.extra.iter().map(|x| (&x.piece, &x.pos)))
				.any(|(piece, pos)| near_new_rules(piece, pos))
			{
				skipped[2] += 1;
				continue;
			}
			let mut layout = s.grid.clone();
			for x in &o.extra {
				layout.set(c(&x.pos), Cell::new(d(&x.dirs), occ(&x.piece)));
			}
			let res = rules::find_order(&layout, 0);
			assert_eq!(res.ok(), o.ok, "order of {layout:?}");
			assert_eq!(res.stuck, bits(&o.stuck), "stuck cells of {layout:?}");
			if res.ok() {
				// The order found must replay legally.
				let mut g = layout.subset(0);
				for (pos, src) in res.order {
					let cell = *layout.get(pos).unwrap();
					assert!(rules::placement_ok(
						&g,
						&rules::reach(&g),
						pos,
						cell.dirs,
						cell.occ,
						src
					));
					g.set(pos, cell);
				}
			}
		}
	}
	eprintln!(
		"{} cases, {queries} placement queries; skipped for newer rules: {} cases, {} queries, {} orders",
		cases.len(),
		skipped[0],
		skipped[1],
		skipped[2]
	);
}

/// Check a solution's layout and plan: legal, and replayable through the
/// live state.
fn check_solution(s: &State, layout: &Grid, v: &search::Verification) {
	assert!(rules::layout_problems(layout).is_empty());
	for (pos, cell) in s.grid.iter() {
		assert_eq!(
			layout.get(pos).map(|l| (l.dirs, l.occ)),
			Some((cell.dirs, cell.occ))
		);
	}
	let plan = v.plan.as_ref().unwrap();
	let mut replay = s.clone();
	for st in &plan.steps {
		replay.apply_step(st).unwrap();
	}
	assert_eq!(replay.player, plan.final_player);
	assert_eq!(replay.grid.len(), 45);
}

#[test]
fn verify_agrees() {
	let cases = load_cases();
	let (mut python, mut rust) = (0.0, 0.0);
	let mut decided = 0;
	let mut only_rust = 0;
	for (i, case) in cases.iter().enumerate() {
		let Some(rec) = &case.verify else { continue };
		if !replayable(case) {
			continue;
		}
		let s = state_of(case);
		// Python not having decided is no reason Rust can't, but such grids
		// can be hard, so they get less time.
		let secs = if rec.result == "UNKNOWN" { 5 } else { 60 };
		let limits = Limits {
			nodes: u64::MAX,
			time: Duration::from_secs(secs),
			workers: 1,
		};
		let v = search::verify(&s.grid, s.player, limits);
		let r = &v.result;
		let got = match &r.outcome {
			Outcome::Sat(layout) => {
				check_solution(&s, layout, &v);
				"SAT"
			}
			Outcome::Unsat => "UNSAT",
			Outcome::Unknown => "UNKNOWN",
		};
		eprintln!(
			"case {i}: {} placed, python {} in {:.3} s, rust {got} in {:.3} s ({} nodes)",
			case.placed.len(),
			rec.result,
			rec.seconds,
			r.elapsed.as_secs_f64(),
			r.nodes
		);
		if rec.result != "UNKNOWN" {
			assert_ne!(got, "UNKNOWN", "case {i}: rust ran out of budget");
			decided += 1;
			python += rec.seconds;
			rust += r.elapsed.as_secs_f64();
			if rec.mir_x && got == "UNSAT" {
				panic!(
					"case {i}: Python solved it only with mir as an X: {:?}",
					s.grid
				);
			}
			assert_eq!(got, rec.result, "case {i}: {:?}", s.grid);
		} else if got != "UNKNOWN" {
			only_rust += 1;
		}
	}
	eprintln!(
		"{decided} decided by both (python {python:.1} s, rust {rust:.1} s); {only_rust} more by rust alone"
	);
}
