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

/// Gems for advice: `have` of them, each counting as `weight` steps, and
/// nothing to keep any for.
fn gems(have: i32, weight: f64) -> draft::Gems {
	draft::Gems {
		have,
		bracelet: false,
		weight,
		upcoming: Vec::new(),
	}
}

fn obs_fishing() -> draft::Fishing {
	draft::Fishing {
		targets: vec![pieces::OBS],
		unless: Some(draft::FISH_UNLESS_PRIORITY),
	}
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
	let rec = draft::recommend(&advice, &obs_fishing(), &gems(5, 1.0));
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
	// Rotating cck (2) for a gem against stu (0) as offered: worth it late,
	// not early.
	let advice = vec![
		draft::OptionAdvice {
			piece: pieces::STU,
			choices: vec![(d("S"), 0, Fit::Solvable)],
		},
		draft::OptionAdvice {
			piece: pieces::CCK,
			choices: vec![(d("S"), 0, Fit::Unsolvable), (d("W"), 1, Fit::Solvable)],
		},
	];
	let take = |w| match draft::recommend(&advice, &draft::Fishing::default(), &gems(5, w)) {
		Recommendation::Take { piece, .. } => piece,
		r => panic!("{r:?}"),
	};
	assert_eq!(take(draft::gem_weight(5)), pieces::STU);
	assert_eq!(take(draft::gem_weight(40)), pieces::CCK);
}

#[test]
fn paying_for_pieces() {
	let opt = |piece, dirs: &str, rotate, fit| draft::OptionAdvice {
		piece,
		choices: vec![(d(dirs), rotate, fit)],
	};
	let stu = opt(pieces::STU, "S", 0, Fit::Solvable);
	let gar = opt(pieces::GAR, "S", 0, Fit::Solvable);
	let rot = opt(pieces::ROT, "NESW", 0, Fit::Solvable);
	let rec = |advice: &[draft::OptionAdvice], g: &draft::Gems| match draft::recommend(
		advice,
		&draft::Fishing::default(),
		g,
	) {
		Recommendation::Take { piece, .. } => piece,
		r => panic!("{r:?}"),
	};
	// gar (2) costs a gem: taken if there is one.
	assert_eq!(rec(&[stu.clone(), gar.clone()], &gems(1, 1.0)), pieces::GAR);
	// Not if there isn't.
	assert_eq!(rec(&[stu.clone(), gar.clone()], &gems(0, 1.0)), pieces::STU);
	// Spending the last gem on gar is fine with nothing else to keep it for,
	// but not when obs and boi are still needed.
	let mut keeping = gems(1, 1.0);
	keeping.upcoming = vec![pieces::OBS, pieces::BOI, pieces::LAB];
	assert_eq!(keeping.reserve(None), (2, vec![pieces::OBS, pieces::BOI]));
	assert_eq!(
		keeping.reserve(Some(pieces::OBS)),
		(2, vec![pieces::BOI, pieces::LAB])
	);
	assert_eq!(rec(&[stu.clone(), gar.clone()], &keeping), pieces::STU);
	// Enough for both: gar again.
	keeping.have = 3;
	assert_eq!(rec(&[stu.clone(), gar.clone()], &keeping), pieces::GAR);
	// rot (3) is unaffordable with 2, so set aside, even if it's the only
	// way to keep the grid solvable.
	keeping.have = 2;
	assert_eq!(
		draft::recommend(
			std::slice::from_ref(&rot),
			&draft::Fishing::default(),
			&keeping
		),
		Recommendation::Redraw
	);
	// With the bracelet, pieces are free, nothing is kept back, and gems
	// count for less.
	let mut bracelet = gems(0, draft::BRACELET_GEM_WEIGHT);
	bracelet.bracelet = true;
	bracelet.upcoming = vec![pieces::OBS, pieces::BOI];
	assert_eq!(bracelet.reserve(None), (0, Vec::new()));
	assert_eq!(rec(&[stu.clone(), rot], &bracelet), pieces::ROT);
	// Rotating still has to be paid for.
	let gar_rotated = opt(pieces::GAR, "W", 1, Fit::Solvable);
	assert_eq!(
		rec(&[stu.clone(), gar_rotated.clone()], &bracelet),
		pieces::STU
	);
	bracelet.have = 1;
	assert_eq!(rec(&[stu, gar_rotated], &bracelet), pieces::GAR);
}

#[test]
fn no_fishing_for_what_cant_be_paid() {
	let stu = draft::OptionAdvice {
		piece: pieces::STU,
		choices: vec![(d("S"), 0, Fit::Solvable)],
	};
	assert!(matches!(
		draft::recommend(std::slice::from_ref(&stu), &obs_fishing(), &gems(0, 1.0)),
		Recommendation::Take {
			piece: pieces::STU,
			..
		}
	));
}

#[test]
fn paid_on_placing() {
	let mut s = State::new();
	s.resources.counts[2] = 4;
	// gal is free.
	s.place(c("C2"), d("NS"), pieces::GAL, None).unwrap();
	assert_eq!(s.resources.get("gems"), 4);
	// obs costs one, and rotating it as drawn (SW) to ES another.
	s.start_draft(c("C3"), None).unwrap();
	s.record_draw(draft::parse_draw(&s, &words("obs:sw")).unwrap())
		.unwrap();
	s.place(c("C3"), d("ES"), pieces::OBS, None).unwrap();
	assert_eq!(s.resources.get("gems"), 2);
	s.undo().unwrap();
	assert_eq!(s.resources.get("gems"), 4);
	// With the bracelet, only the rotation.
	s.resources.bracelet = true;
	s.place(c("C3"), d("ES"), pieces::OBS, None).unwrap();
	assert_eq!(s.resources.get("gems"), 3);
}

#[test]
fn redraw_when_nothing_fits() {
	let advice = vec![draft::OptionAdvice {
		piece: pieces::STU,
		choices: vec![(d("S"), 0, Fit::Unsolvable)],
	}];
	assert_eq!(
		draft::recommend(&advice, &draft::Fishing::default(), &gems(5, 1.0)),
		Recommendation::Redraw
	);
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
		draft::recommend(
			std::slice::from_ref(&stu),
			&draft::Fishing::default(),
			&gems(5, 1.0)
		),
		Recommendation::Take {
			piece: pieces::STU,
			..
		}
	));
	// Fishing for obs: redraw, falling back on stu.
	assert_eq!(
		draft::recommend(std::slice::from_ref(&stu), &obs_fishing(), &gems(5, 1.0)),
		Recommendation::Fish {
			targets: vec![pieces::OBS],
			fallback: Some((pieces::STU, d("S"), 0))
		}
	);
	// Unless obs is offered, or something of high priority.
	let obs = opt(pieces::OBS, "ES", Fit::Solvable);
	assert!(matches!(
		draft::recommend(&[stu.clone(), obs], &obs_fishing(), &gems(5, 1.0)),
		Recommendation::Take {
			piece: pieces::OBS,
			..
		}
	));
	let cck = opt(pieces::CCK, "S", Fit::Solvable);
	assert!(matches!(
		draft::recommend(&[stu, cck], &obs_fishing(), &gems(5, 1.0)),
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
	run("res gems 3");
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
	assert!(out.contains("That leaves 2 gems, enough for "), "{out}");
	// Placing takes the drafted cell, and the orientation as drawn.
	let out = run("place obs");
	assert!(
		out.starts_with("Placed C2 as L SW [obs (observatory)] from C1."),
		"{out}"
	);
	assert!(out.contains("Paid 1 gem; 2 left."), "{out}");
}

#[test]
fn bracelet_kept() {
	let mut r = Repl::new();
	let mut out = String::new();
	r.execute("res bracelet yes", &mut out);
	assert!(plain(&out).contains("bracelet yes"), "{out}");
	let mut s = State::new();
	s.resources.bracelet = true;
	let mut t = State::new();
	pipes::save::load_json(&mut t, &pipes::save::to_json(&s)).unwrap();
	assert!(t.resources.bracelet);
}

#[test]
fn fishing_for_steps() {
	let mut s = State::new();
	s.start_draft(c("C2"), None).unwrap();
	let cands = draft::candidates(&s, c("C2"), c("C1"));
	let mut fits = draft::check(&s.grid, c("C2"), c("C1"), &cands);
	// With steps to spare, obs; with few, obs first (for cheap redraws),
	// then pieces giving steps; with fewer still, only those.
	let fish = draft::fishing(&s, &fits, 20);
	assert_eq!(fish.targets, [pieces::OBS]);
	let fish = draft::fishing(&s, &fits, 4);
	assert_eq!(fish.targets.first(), Some(&pieces::OBS), "{fish:?}");
	assert!(fish.targets.contains(&pieces::SPR), "{fish:?}");
	assert!(fish.targets.contains(&pieces::PAN), "{fish:?}");
	assert_eq!(fish.unless, None);
	let fish = draft::fishing(&s, &fits, 2);
	assert!(!fish.targets.contains(&pieces::OBS), "{fish:?}");
	assert!(fish.targets.contains(&pieces::SPR), "{fish:?}");
	fits.clear();
	assert!(draft::fishing(&s, &fits, 4).targets.is_empty());

	let opt = |piece, dirs: &str| draft::OptionAdvice {
		piece,
		choices: vec![(d(dirs), 0, Fit::Solvable)],
	};
	let steps = draft::Fishing {
		targets: vec![pieces::OBS, pieces::SPR, pieces::PAN],
		unless: None,
	};
	// Steps matter more than cck when they're low.
	assert!(matches!(
		draft::recommend(
			&[opt(pieces::STU, "S"), opt(pieces::CCK, "S")],
			&steps,
			&gems(5, 1.0)
		),
		Recommendation::Fish {
			fallback: Some((pieces::CCK, _, 0)),
			..
		}
	));
	assert!(matches!(
		draft::recommend(
			&[opt(pieces::CCK, "S"), opt(pieces::SPR, "NS")],
			&steps,
			&gems(5, 1.0)
		),
		Recommendation::Take {
			piece: pieces::SPR,
			..
		}
	));
	// obs comes first, though it costs a gem and spr doesn't.
	assert!(matches!(
		draft::recommend(
			&[opt(pieces::SPR, "NS"), opt(pieces::OBS, "ES")],
			&steps,
			&gems(5, 2.0)
		),
		Recommendation::Take {
			piece: pieces::OBS,
			..
		}
	));
}

/// rm8 is never drawn, but placed with gal's key during a draft.
#[test]
fn rm8_not_drawn() {
	let mut s = State::new();
	s.place(c("C2"), d("NS"), pieces::GAL, None).unwrap();
	s.start_draft(c("C8"), None).unwrap();
	let err = draft::parse_draw(&s, &words("rm8")).unwrap_err();
	assert!(err.contains("never drawn"), "{err}");
	// Not without gal's key.
	let err = s.place(c("C8"), d("WS"), pieces::RM8, None).unwrap_err();
	assert!(err.contains("gal's key"), "{err}");
	assert!(s.draft.is_some());
	s.cancel_draft().unwrap();
	s.move_to(c("C2")).unwrap();
	assert!(s.player.gal_key);
	s.start_draft(c("C8"), None).unwrap();
	s.place(c("C8"), d("WS"), pieces::RM8, None).unwrap();
	assert!(s.draft.is_none());
}
