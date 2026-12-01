//! Search one grid given as `pos:dirs:piece` placements, in order.
//!
//!     cargo run --release --example probe -- [seconds] [workers] C2:NS:gal ...

use pipes::geom::{Dirs, Pos};
use pipes::pieces::PieceId;
use pipes::search::{self, Limits, Outcome};
use pipes::state::State;
use std::time::Duration;

fn main() {
	let mut args = std::env::args().skip(1);
	let secs: f64 = args.next().unwrap().parse().unwrap();
	let workers: usize = args.next().unwrap().parse().unwrap();
	let mut s = State::new();
	for a in args {
		let parts: Vec<&str> = a.split(':').collect();
		let (pos, dirs, piece) = (
			Pos::parse(parts[0]).unwrap(),
			Dirs::parse(parts[1]).unwrap(),
			PieceId::resolve(parts[2]).unwrap(),
		);
		s.place(pos, dirs, piece, None).unwrap();
	}
	let r = search::search(
		&s.grid,
		Limits {
			nodes: u64::MAX,
			time: Duration::from_secs_f64(secs),
			workers,
		},
	);
	let outcome = match &r.outcome {
		Outcome::Sat(l) => format!("SAT {l:?}"),
		Outcome::Unsat => "UNSAT".into(),
		Outcome::Unknown => "UNKNOWN".into(),
	};
	println!(
		"{outcome} in {:.2} s, {} nodes",
		r.elapsed.as_secs_f64(),
		r.nodes
	);
}
