//! Tests for drafting: the open draft in the live state, reading draws, and
//! advice on them.

use pipes::draft::{self, Candidate, Fit, Recommendation};
use pipes::geom::{CellType, Dirs, Pos};
use pipes::grid::Occupant;
use pipes::pieces;
use pipes::repl::{Repl, plain};
use pipes::state::State;

fn c(s: &str) -> Pos {
	Pos::parse(s).unwrap()
}

fn d(s: &str) -> Dirs {
	Dirs::parse(s).unwrap()
}

fn words(s: &str) -> Vec<String> {
	s.split_whitespace().map(String::from).collect()
}

#[test]
fn draft_commits_to_a_cell() {
	let mut s = State::new();
	s.place(c("C2"), d("NS"), pieces::GAL, None).unwrap();
	s.move_to(c("C1")).unwrap();
	let (from, route) = s.start_draft(c("C3"), None).unwrap();
	assert_eq!(from, c("C2"));
	assert!(route.is_some());
	assert_eq!(s.player.pos, c("C2"));
	assert!(s.start_draft(c("B1"), None).is_err());
	// Only the drafted cell can be placed.
	assert!(s.place(c("B1"), d("E"), pieces::STU, None).is_err());
	s.place(c("C3"), d("SE"), pieces::OBS, None).unwrap();
	assert!(s.draft.is_none());
	s.undo().unwrap();
	assert_eq!(s.draft.as_ref().map(|d| d.cell), Some(c("C3")));
	s.cancel_draft().unwrap();
	assert!(s.draft.is_none());
}

#[test]
fn draws_read() {
	let mut s = State::new();
	assert!(draft::parse_draw(&s, &words("obs")).is_err(), "no draft");
	s.start_draft(c("C2"), None).unwrap();
	// obs could be offered as ES or SW, so needs saying.
	assert!(draft::parse_draw(&s, &words("obs")).is_err());
	// The connection back can be left out; stu has one orientation; missing
	// options are other.
	let opts = draft::parse_draw(&s, &words("obs:e, stu")).unwrap();
	assert_eq!(
		opts,
		[
			Some((pieces::OBS, d("ES"))),
			Some((pieces::STU, d("S"))),
			None
		]
	);
	assert!(
		draft::parse_draw(&s, &words("obs:n")).is_err(),
		"NS isn't an L"
	);
	assert!(draft::parse_draw(&s, &words("ent")).is_err());
	assert!(draft::parse_draw(&s, &words("a b c d")).is_err());
}

#[test]
fn checks_and_advice() {
	let mut s = State::new();
	s.start_draft(c("C2"), None).unwrap();
	let cands = draft::candidates(&s, c("C2"), c("C1"));
	assert!(cands.contains(&Candidate {
		occ: Occupant::Any(CellType::L),
		dirs: d("ES")
	}));
	assert!(cands.iter().all(|k| k.dirs.contains(pipes::geom::Dir::S)));
	let mut fits = draft::check(&s.grid, c("C2"), c("C1"), &cands);
	assert!(fits.iter().any(|(_, f)| *f == Fit::Solvable));

	// obs offered as SW: rotating clockwise skips NW and NE (no connection
	// back), so ES is one gem away.
	let opts = [
		Some((pieces::OBS, d("SW"))),
		Some((pieces::STU, d("S"))),
		None,
	];
	let advice = draft::advise(&s, &opts, &mut fits);
	let rots: Vec<(Dirs, u32)> = advice[0].choices.iter().map(|&(d, g, _)| (d, g)).collect();
	assert_eq!(rots, [(d("SW"), 0), (d("ES"), 1)]);
	// obs, the top priority, as offered if that keeps it solvable.
	let rec = draft::recommend(&advice, Some(pieces::OBS), 1.0);
	assert!(
		matches!(
			rec,
			Recommendation::Take {
				piece: pieces::OBS,
				gems: 0,
				..
			}
		),
		"{rec:?}"
	);
}

#[test]
fn gems_worth_more_early() {
	assert_eq!(draft::gem_weight(5), 2.0);
	assert_eq!(draft::gem_weight(25), 1.5);
	assert_eq!(draft::gem_weight(40), 1.0);
	// Rotating lab (1.5) for a gem against stu (0) as offered: worth it late,
	// not early.
	let advice = vec![
		draft::OptionAdvice {
			piece: pieces::STU,
			choices: vec![(d("S"), 0, Fit::Solvable)],
		},
		draft::OptionAdvice {
			piece: pieces::LAB,
			choices: vec![(d("SW"), 0, Fit::Unsolvable), (d("ES"), 1, Fit::Solvable)],
		},
	];
	let take = |w| match draft::recommend(&advice, None, w) {
		Recommendation::Take { piece, .. } => piece,
		r => panic!("{r:?}"),
	};
	assert_eq!(take(draft::gem_weight(5)), pieces::STU);
	assert_eq!(take(draft::gem_weight(40)), pieces::LAB);
}

#[test]
fn redraw_when_nothing_fits() {
	let advice = vec![draft::OptionAdvice {
		piece: pieces::STU,
		choices: vec![(d("S"), 0, Fit::Unsolvable)],
	}];
	assert_eq!(draft::recommend(&advice, None, 1.0), Recommendation::Redraw);
}

#[test]
fn fishing_for_obs() {
	let opt = |piece, dirs: &str, fit| draft::OptionAdvice {
		piece,
		choices: vec![(d(dirs), 0, fit)],
	};
	let stu = opt(pieces::STU, "S", Fit::Solvable);
	// Without fishing, take what's offered.
	assert!(matches!(
		draft::recommend(std::slice::from_ref(&stu), None, 1.0),
		Recommendation::Take {
			piece: pieces::STU,
			..
		}
	));
	// Fishing for obs: redraw, falling back on stu.
	assert_eq!(
		draft::recommend(std::slice::from_ref(&stu), Some(pieces::OBS), 1.0),
		Recommendation::Fish {
			target: pieces::OBS,
			fallback: Some((pieces::STU, d("S"), 0))
		}
	);
	// Unless obs is offered, or something of high priority.
	let obs = opt(pieces::OBS, "ES", Fit::Solvable);
	assert!(matches!(
		draft::recommend(&[stu.clone(), obs], Some(pieces::OBS), 1.0),
		Recommendation::Take {
			piece: pieces::OBS,
			..
		}
	));
	let cck = opt(pieces::CCK, "S", Fit::Solvable);
	assert!(matches!(
		draft::recommend(&[stu, cck], Some(pieces::OBS), 1.0),
		Recommendation::Take {
			piece: pieces::CCK,
			..
		}
	));
}

#[test]
fn draft_saved() {
	let mut s = State::new();
	s.start_draft(c("C2"), None).unwrap();
	s.record_draw(draft::parse_draw(&s, &words("obs:es rot:e")).unwrap())
		.unwrap();
	let mut t = State::new();
	pipes::save::load_json(&mut t, &pipes::save::to_json(&s)).unwrap();
	assert_eq!(t.draft, s.draft);
}

#[test]
fn repl_drafting() {
	let mut r = Repl::new();
	let mut run = |line: &str| {
		let mut out = String::new();
		r.execute(line, &mut out);
		plain(&out)
	};
	let out = run("show");
	assert!(out.contains("Draft next: "), "{out}");
	let out = run("draft C2");
	assert!(
		out.contains("Drafting C2 from C1.") && out.contains("Keeps the grid solvable:"),
		"{out}"
	);
	let out = run("draw stu");
	assert!(
		out.contains("Redraw, fishing for obs (by your counts you can't). If you can't, take stu"),
		"{out}"
	);
	run("res dice 2");
	let out = run("draw stu, other");
	assert!(
		out.contains("Redraw, fishing for obs, with a die (you have 2)."),
		"{out}"
	);
	// Commas are optional.
	let out = run("draw obs:sw stu");
	assert!(
		out.contains("rotated to ES (1 gem) keeps it solvable"),
		"{out}"
	);
	assert!(out.contains("Take obs: place obs SW."), "{out}");
	// Placing takes the drafted cell, and the orientation as drawn.
	let out = run("place obs");
	assert!(
		out.starts_with("Placed C2 as L SW [obs (observatory)] from C1."),
		"{out}"
	);
}
