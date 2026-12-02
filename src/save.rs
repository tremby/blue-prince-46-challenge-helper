//! Saving and loading the live state as JSON, in the same format as the
//! Python version.

use crate::geom::{Dirs, Pos};
use crate::pieces::PieceId;
use crate::rules::{Elevator, Player};
use crate::state::{Draft, DrawOptions, Pickup, Resources, State, StepSource};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
struct SaveFile {
	placed: Vec<Placement>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	player: Option<SavedPlayer>,
	/// Steps picked up, in order.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pickups: Vec<SavedPickup>,
	/// Resource counts by name, and "bracelet": 1 if the player has it.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	resources: BTreeMap<String, i32>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	draft: Option<SavedDraft>,
}

/// A draft under way. Each draw is three options, each a piece and its
/// orientation as offered ("boi:ENS"), or "other".
#[derive(Serialize, Deserialize)]
struct SavedDraft {
	cell: String,
	from: String,
	#[serde(default)]
	draws: Vec<Vec<String>>,
}

#[derive(Serialize, Deserialize)]
struct SavedPickup {
	from: String,
	steps: i32,
}

#[derive(Serialize, Deserialize)]
struct Placement {
	pos: String,
	/// Direction letters, sorted alphabetically.
	dirs: Vec<String>,
	piece: String,
	#[serde(default)]
	from: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SavedPlayer {
	pos: String,
	steps: i32,
	elevator: String,
	#[serde(default)]
	bal_entries: u32,
	/// The sides rot can be walked into through, sorted alphabetically.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	rot: Vec<String>,
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	spr_entered: bool,
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	gal_key: bool,
}

fn dir_letters(d: Dirs) -> Vec<String> {
	let mut v: Vec<String> = d.iter().map(|d| d.letter().to_string()).collect();
	v.sort();
	v
}

pub fn to_json(state: &State) -> String {
	let placed = state
		.order
		.iter()
		.map(|&p| {
			let c = state.grid.get(p).unwrap();
			Placement {
				pos: p.to_string(),
				dirs: dir_letters(c.dirs),
				piece: c.occ.to_string(),
				from: c.from.map(|f| f.to_string()),
			}
		})
		.collect();
	let pl = &state.player;
	let file = SaveFile {
		placed,
		player: Some(SavedPlayer {
			pos: pl.pos.to_string(),
			steps: pl.steps,
			elevator: pl.elevator.to_string(),
			bal_entries: pl.bal_entries,
			rot: dir_letters(pl.rot),
			spr_entered: pl.spr_entered,
			gal_key: pl.gal_key,
		}),
		pickups: state
			.pickups
			.iter()
			.map(|p| SavedPickup {
				from: p.source.name().into(),
				steps: p.steps,
			})
			.collect(),
		draft: state.draft.as_ref().map(|d| SavedDraft {
			cell: d.cell.to_string(),
			from: d.from.to_string(),
			draws: d
				.draws
				.iter()
				.map(|dr| {
					dr.iter()
						.map(|o| o.map_or("other".into(), |(p, dirs)| format!("{p}:{dirs}")))
						.collect()
				})
				.collect(),
		}),
		resources: Resources::NAMES
			.iter()
			.zip(state.resources.counts)
			.filter(|&(_, n)| n != 0)
			.map(|(name, n)| (name.to_string(), n))
			.chain(
				state
					.resources
					.bracelet
					.then(|| ("bracelet".to_string(), 1)),
			)
			.collect(),
	};
	serde_json::to_string_pretty(&file).unwrap()
}

/// Replace the state's grid (and player, if saved) with those in `json`,
/// as one undo step. Files saved before placement order was recorded have
/// no sources; their placements are put in a legal order if there is one.
pub fn load_json(state: &mut State, json: &str) -> Result<(), String> {
	let file: SaveFile = serde_json::from_str(json).map_err(|e| format!("Bad save file: {e}"))?;
	let mut placements = Vec::new();
	for p in &file.placed {
		let dirs = Dirs::parse(&p.dirs.join(" "))?;
		let from = p.from.as_deref().map(Pos::parse).transpose()?;
		placements.push((Pos::parse(&p.pos)?, dirs, PieceId::resolve(&p.piece)?, from));
	}
	let player = match &file.player {
		Some(pl) => Some(Player {
			pos: Pos::parse(&pl.pos)?,
			steps: pl.steps,
			elevator: match pl.elevator.as_str() {
				"up" => Elevator::Up,
				"down" => Elevator::Down,
				e => return Err(format!("Bad elevator state {e:?}.")),
			},
			bal_entries: pl.bal_entries,
			rot: if pl.rot.is_empty() {
				Dirs::NONE
			} else {
				Dirs::parse(&pl.rot.join(" "))?
			},
			spr_entered: pl.spr_entered,
			gal_key: pl.gal_key,
		}),
		None => None,
	};
	let pickups = file
		.pickups
		.iter()
		.map(|p| {
			Ok(Pickup {
				source: StepSource::parse(&p.from)?,
				steps: p.steps,
			})
		})
		.collect::<Result<Vec<_>, String>>()?;
	let draft = match &file.draft {
		None => None,
		Some(d) => {
			let mut draws = Vec::new();
			for dr in &d.draws {
				let mut opts: DrawOptions = [None; 3];
				for (slot, o) in opts.iter_mut().zip(dr) {
					if let Some((p, dirs)) = o.split_once(':') {
						*slot = Some((PieceId::resolve(p)?, Dirs::parse(dirs)?));
					}
				}
				draws.push(opts);
			}
			Some(Draft {
				cell: Pos::parse(&d.cell)?,
				from: Pos::parse(&d.from)?,
				draws,
			})
		}
	};
	let mut resources = Resources::default();
	for (name, &n) in &file.resources {
		if name == "bracelet" {
			resources.bracelet = n != 0;
		} else {
			resources.counts[Resources::index(name)?] = n;
		}
	}
	let mut fresh = State::new();
	fresh.load_placements(&placements)?;
	state.batch(|s| {
		s.grid = fresh.grid;
		s.order = fresh.order;
		if let Some(pl) = player {
			s.player = pl;
		}
		s.pickups = pickups;
		s.resources = resources;
		s.draft = draft;
		// Files saved before rot's open sides were recorded, or with rot not
		// placed.
		if s.player.rot.is_empty() || !s.grid.has(crate::pieces::ROT) {
			s.player.rot = s.default_rot();
		}
		// Files saved before gal's key was recorded: placing rm8 took it.
		s.player.gal_key |= s.grid.has(crate::pieces::RM8);
		Ok(())
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::pieces;

	#[test]
	fn round_trip() {
		let mut s = State::new();
		let c = |x: &str| Pos::parse(x).unwrap();
		s.place(c("C2"), Dirs::parse("NS").unwrap(), pieces::GAL, None)
			.unwrap();
		s.place(c("C3"), Dirs::parse("SE").unwrap(), pieces::OBS, None)
			.unwrap();
		let json = to_json(&s);
		assert!(json.contains("\"dirs\": [\n        \"E\",\n        \"S\"\n      ]"));
		let mut t = State::new();
		load_json(&mut t, &json).unwrap();
		assert_eq!(t.order, s.order);
		assert_eq!(t.player, s.player);
		assert!(t.grid == s.grid);
	}

	#[test]
	fn python_format_without_sources() {
		let json = r#"{"placed": [
			{"pos": "D3", "dirs": ["N", "W"], "piece": "lab"},
			{"pos": "C3", "dirs": ["E", "S"], "piece": "obs"},
			{"pos": "C2", "dirs": ["N", "S"], "piece": "gal"}]}"#;
		let mut s = State::new();
		load_json(&mut s, json).unwrap();
		assert_eq!(s.order.len(), 3);
		assert_eq!(s.player, Player::default());
	}
}
