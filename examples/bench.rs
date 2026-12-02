//! Simulate play with a feasibility check before every placement, the way
//! the drafting assistant will, and time the checks.
//!
//! Each grid checked is printed with its outcome, so the same grids can be
//! checked again later to compare versions:
//!
//!     cargo run --release --example bench play [games] [seconds] > corpus.txt
//!     cargo run --release --example bench run corpus.txt [seconds] [workers]

use pipes::geom::{ALL, Dir, Dirs, Pos, iter_bits};
use pipes::grid::Occupant;
use pipes::pieces::PieceId;
use pipes::rules;
use pipes::search::{self, Limits, Outcome};
use pipes::state::State;
use std::time::Duration;

fn main() {
	let args: Vec<String> = std::env::args().collect();
	match args.get(1).map(String::as_str) {
		Some("play") => play(&args[2..]),
		Some("run") => run(&args[2..]),
		_ => {
			eprintln!("usage: bench play [games] [seconds] | bench run <file> [seconds] [workers]")
		}
	}
}

fn outcome_name(o: &Outcome) -> &'static str {
	match o {
		Outcome::Sat(_) => "SAT",
		Outcome::Unsat => "UNSAT",
		Outcome::Unknown => "UNKNOWN",
	}
}

fn limits(secs: f64, workers: usize) -> Limits {
	Limits {
		nodes: u64::MAX,
		time: Duration::from_secs_f64(secs),
		workers,
	}
}

/// A random legal placement, matching its filled neighbors exactly if
/// `neat` and possible.
fn random_placement(
	s: &State,
	rng: &mut fastrand::Rng,
	neat: bool,
) -> Option<(Pos, Dirs, PieceId, Pos)> {
	let reach = s.reach();
	let conns = rules::effective_conns(&s.grid, reach.active);
	let frontier: Vec<Pos> = iter_bits(rules::pointed_at(
		conns,
		reach.reachable,
		ALL & !s.grid.filled(),
	))
	.collect();
	if frontier.is_empty() {
		return None;
	}
	let unplaced: Vec<PieceId> = PieceId::pool().filter(|&p| !s.grid.has(p)).collect();
	for attempt in 0..400 {
		let pos = frontier[rng.usize(..frontier.len())];
		let piece = unplaced[rng.usize(..unplaced.len())];
		let mut oris: Vec<Dirs> = piece.ctype().orientations(pos.allowed_dirs()).collect();
		if neat && attempt < 300 {
			oris.retain(|o| {
				Dir::ALL.into_iter().all(|d| match pos.neighbor(d) {
					Some(nb) if s.grid.is_filled(nb) => {
						o.contains(d) == s.grid.dirs(nb).contains(d.opposite())
					}
					_ => true,
				})
			});
		}
		if oris.is_empty() {
			continue;
		}
		let dirs = oris[rng.usize(..oris.len())];
		let sources = rules::legal_sources(&s.grid, &reach, pos, dirs, Occupant::Piece(piece));
		if !sources.is_empty() {
			return Some((pos, dirs, piece, sources[rng.usize(..sources.len())]));
		}
	}
	None
}

fn play(args: &[String]) {
	let games: u64 = args.first().map_or(5, |s| s.parse().unwrap());
	let secs: f64 = args.get(1).map_or(1.0, |s| s.parse().unwrap());
	let mut checks = 0;
	for game in 0..games {
		let mut rng = fastrand::Rng::with_seed(game);
		let mut s = State::new();
		'game: while s.grid.len() < 45 {
			// Try candidates until one keeps the grid solvable.
			for _ in 0..30 {
				let neat = rng.f64() < 0.8;
				let Some((pos, dirs, piece, src)) = random_placement(&s, &mut rng, neat) else {
					break 'game;
				};
				let mut t = s.clone();
				t.place(pos, dirs, piece, Some(src)).unwrap();
				let outcome = outcome_name(&search::search(&t.grid, limits(secs, 1)).outcome);
				checks += 1;
				let cells: Vec<String> = t
					.order
					.iter()
					.map(|&p| {
						let c = t.grid.get(p).unwrap();
						format!("{p}:{}:{}:{}", c.dirs, c.occ, c.from.unwrap())
					})
					.collect();
				println!("{outcome} {}", cells.join(" "));
				if outcome == "SAT" {
					s = t;
					continue 'game;
				}
			}
			break;
		}
		eprintln!("game {game}: reached {} cells", s.grid.len());
	}
	eprintln!("{checks} checks");
}

struct Sample {
	filled: usize,
	secs: f64,
	outcome: &'static str,
}

fn run(args: &[String]) {
	let text = std::fs::read_to_string(&args[0]).unwrap();
	let secs: f64 = args.get(1).map_or(1.0, |s| s.parse().unwrap());
	let workers: usize = args.get(2).map_or(1, |s| s.parse().unwrap());
	let mut samples = Vec::new();
	let mut changed = 0;
	for line in text.lines() {
		let mut words = line.split_whitespace();
		let before = words.next().unwrap();
		let mut s = State::new();
		for w in words {
			let parts: Vec<&str> = w.split(':').collect();
			s.place(
				Pos::parse(parts[0]).unwrap(),
				Dirs::parse(parts[1]).unwrap(),
				PieceId::resolve(parts[2]).unwrap(),
				Some(Pos::parse(parts[3]).unwrap()),
			)
			.unwrap();
		}
		let r = search::search(&s.grid, limits(secs, workers));
		let outcome = outcome_name(&r.outcome);
		if before != "UNKNOWN" && outcome != "UNKNOWN" && before != outcome {
			println!("DISAGREE: was {before}, now {outcome}: {line}");
		}
		if before != outcome {
			changed += 1;
		}
		if outcome == "UNKNOWN" && std::env::var_os("SHOW_UNKNOWN").is_some() {
			println!("{line}");
		}
		samples.push(Sample {
			filled: s.grid.len(),
			secs: r.elapsed.as_secs_f64(),
			outcome,
		});
	}
	println!(
		"{} checks, limit {secs} s each; {changed} outcomes differ from the corpus",
		samples.len()
	);
	println!(
		"{:>8} {:>8} {:>6} {:>8} {:>8} {:>8} {:>8}",
		"filled", "outcome", "count", "median", "p90", "p99", "max"
	);
	for (lo, hi) in [(3, 10), (10, 20), (20, 30), (30, 46)] {
		for outcome in ["SAT", "UNSAT", "UNKNOWN"] {
			let mut t: Vec<f64> = samples
				.iter()
				.filter(|s| s.filled >= lo && s.filled < hi && s.outcome == outcome)
				.map(|s| s.secs)
				.collect();
			if t.is_empty() {
				continue;
			}
			t.sort_by(|a, b| a.partial_cmp(b).unwrap());
			let q = |f: f64| t[((t.len() - 1) as f64 * f).round() as usize];
			println!(
				"{:>8} {:>8} {:>6} {:>8.4} {:>8.4} {:>8.4} {:>8.4}",
				format!("{lo}-{}", hi - 1),
				outcome,
				t.len(),
				q(0.5),
				q(0.9),
				q(0.99),
				t[t.len() - 1]
			);
		}
	}
}
