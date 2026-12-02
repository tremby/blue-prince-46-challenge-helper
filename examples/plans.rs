//! Write solutions with plans, from random points of random play, as JSON
//! lines for crosscheck/check_plans.py to replay through the Python version
//! (see the readme).
//!
//!     cargo run --release --example plans [count] > plans.jsonl

use pipes::geom::{Dir, Pos, iter_bits};
use pipes::grid::Occupant;
use pipes::pieces::PieceId;
use pipes::rules;
use pipes::search::{self, Limits, Outcome};
use pipes::state::State;
use serde_json::json;
use std::time::Duration;

fn main() {
	let count: u64 = std::env::args().nth(1).map_or(20, |s| s.parse().unwrap());
	let limits = Limits {
		nodes: u64::MAX,
		time: Duration::from_secs(5),
		workers: 1,
	};
	for seed in 0..count {
		let mut rng = fastrand::Rng::with_seed(seed);
		let target = rng.usize(0..40);
		let mut s = State::new();
		// The Python version has no gal's key.
		s.player.gal_key = true;
		let mut tries = 0;
		while s.grid.len() < target + 3 && tries < 300 {
			tries += 1;
			let reach = s.reach();
			let conns = rules::effective_conns(&s.grid, reach.active);
			let frontier: Vec<Pos> = iter_bits(rules::pointed_at(
				conns,
				reach.reachable,
				!s.grid.filled() & pipes::geom::ALL,
			))
			.collect();
			if frontier.is_empty() {
				break;
			}
			let pos = frontier[rng.usize(..frontier.len())];
			let unplaced: Vec<PieceId> = PieceId::pool().filter(|&p| !s.grid.has(p)).collect();
			let piece = unplaced[rng.usize(..unplaced.len())];
			let oris: Vec<_> = piece
				.ctype()
				.orientations(pos.allowed_dirs())
				.filter(|o| {
					Dir::ALL.into_iter().all(|d| match pos.neighbor(d) {
						Some(nb) if s.grid.is_filled(nb) => {
							o.contains(d) == s.grid.dirs(nb).contains(d.opposite())
						}
						_ => true,
					})
				})
				.collect();
			if oris.is_empty() {
				continue;
			}
			let dirs = oris[rng.usize(..oris.len())];
			let sources = rules::legal_sources(&s.grid, &reach, pos, dirs, Occupant::Piece(piece));
			if sources.is_empty() {
				continue;
			}
			let mut t = s.clone();
			t.place(pos, dirs, piece, Some(sources[rng.usize(..sources.len())]))
				.unwrap();
			if matches!(search::search(&t.grid, limits).outcome, Outcome::Sat(_)) {
				s = t;
			}
		}
		// The Python version had no spr bonus.
		s.player.spr_entered = true;
		let v = search::verify(&s.grid, s.player, limits);
		let Some(plan) = v.plan else { continue };
		let cell = |p: Pos| p.to_string();
		let placed: Vec<_> = s
			.order
			.iter()
			.map(|&p| {
				let c = s.grid.get(p).unwrap();
				json!({"pos": cell(p), "dirs": c.dirs.to_string(), "piece": c.occ.to_string(),
					"from": c.from.map(cell)})
			})
			.collect();
		// The elevator after each walk, from replaying the plan here.
		let mut replay = s.clone();
		let steps: Vec<_> = plan
			.steps
			.iter()
			.map(|st| {
				replay.apply_step(st).unwrap();
				json!({"pos": cell(st.pos), "dirs": st.dirs.to_string(), "piece": st.occ.to_string(),
					"source": cell(st.source), "steps_left": st.steps_left, "bal_entries": st.bal_entries,
					"elevator": replay.player.elevator.to_string()})
			})
			.collect();
		let player = |p: &rules::Player| {
			json!({"pos": cell(p.pos), "steps": p.steps, "elevator": p.elevator.to_string(),
				"bal_entries": p.bal_entries})
		};
		println!(
			"{}",
			json!({"placed": placed, "player": player(&s.player), "steps": steps,
				"final": player(&plan.final_player)})
		);
	}
}
