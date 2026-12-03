"""Resolve Blue Prince draw parameters for any game state.

Reference implementation of the rules in blue_prince_draw_model.md.
Every rule carries a confidence tag; ambiguous wiki wording is exposed as
a module-level switch rather than silently decided.
Source T (TFMurphy's Dynamic Rarity post for 1.7.3, and his V Mode post)
supersedes the wiki on dynamic rarity where they differ.

Data comes from data/draw_data.json in this repository.
"""

import itertools
import json
import pathlib
from dataclasses import dataclass, field

DATA = json.loads((pathlib.Path(__file__).parent.parent / "data" / "draw_data.json").read_text())
RARITIES = ("Commonplace", "Standard", "Unusual", "Rare")

# Provisional (Fextralife; T's V Mode post agrees on Week 2 usually being Days 6-24).
ERA_W2_START = 6
ERA_LATE_START = 25

# Confirmed by the wiki Rarity page: "Day numbers are 'at least'", so "Day N" means N or later.
# "Early Days [n]" is shorthand for "not Day n+1 and not Veteran Mode and not Room 46".
DAY_THRESHOLDS_ARE_ONWARDS = True

# Late slot 3, ranks 6-9: "sheet" or "fextralife" (see model doc, section 3.3).
LATE_SLOT3_SOURCE = "sheet"


@dataclass
class State:
	day: int = 1
	# "off", "on" (Veteran Mode from the start), or "activated_day1" (triggered by fast drafts
	# during Day 1; only meaningful when day == 1, afterwards treat as "on").
	veteran: str = "off"
	room46: bool = False
	solarium: bool = False
	counts: dict = field(default_factory=dict)  # guest_bedroom_drafts, lavatory_drafts, drafting_studio_drafts, coat_check_draws
	flags: set = field(default_factory=set)  # see FLAGS below
	# Rooms whose rarity was set via Conservatory or Gear Wrench: {room: rarity}.
	# Their Dynamic Rarity is permanently ignored, so none of the rules below apply to them.
	permanent_overrides: dict = field(default_factory=dict)

	def veteran_on(self):
		return self.veteran == "on" or (self.veteran == "activated_day1" and self.day > 1)

	def activated_today(self):
		return self.veteran == "activated_day1" and self.day == 1

	def early(self, n):
		"""'Early Days [n]': first n days, unless Veteran Mode or Room 46."""
		return self.day <= n and not self.veteran_on() and self.veteran != "on" and not self.room46


FLAGS = {
	"her_ladyship_drafted": "Her Ladyship's Chamber drafted today",
	"package_delivered": "Mail Room package delivered today",
	"cloister_upgraded": "Cloister upgraded",
	"foundation_present": "Foundation drafted (it then stays on the estate)",
	"foundation_rank4_entered": "Entered Rank 4 with the Foundation",
	"aquarium_experiment": "Aquarium experiment active",
	"gear_wrench_picked": "Gear Wrench picked up today",
	"battery_pack_picked": "Battery Pack picked up today",
	"west_gate_open": "West Gate unlocked (permanent)",
	"terrace_rank3_entered": "Entered Rank 3 with the Terrace",
}


def day_ge(state, n):
	return state.day >= n if DAY_THRESHOLDS_ARE_ONWARDS else state.day == n


def rarity_era(day, veteran=False):
	"""Rarity-table era. With Veteran Mode, Week 2 rates apply from Day 2 (T, V Mode post)."""
	if day >= ERA_LATE_START:
		return "late"
	if day >= ERA_W2_START or (veteran and day >= 2):
		return "w2"
	return "w1"


def slot_rarity_distribution(rank, slot, state):
	"""Percent [Commonplace, Standard, Unusual, Rare] for a normal draw."""
	row = DATA["rarity_probability_table"]["rows"][str(rank)]
	era = rarity_era(state.day, state.veteran_on())
	if state.solarium and slot in (2, 3):
		return row["solarium_s23"]
	if era == "w1":
		return row["w1"]
	if slot == 1:
		return row["w2_s1"] if era == "w2" else row["s1"]
	if era == "late" and slot == 3 and rank >= 6 and LATE_SLOT3_SOURCE == "fextralife":
		return {6: [30, 43, 22, 5], 7: [19, 49, 24, 8], 8: [19, 45, 24, 12], 9: [19, 41, 24, 16]}[rank]
	return row["w2_s23"] if era == "w2" else row["s23"]


def fallback_order(rolled, library=False):
	"""Deck search order after rolling a rarity (source R)."""
	i = RARITIES.index(rolled)
	if library:
		return [rolled] + [r for r in reversed(RARITIES) if r != rolled]
	return [rolled] + list(reversed(RARITIES[:i])) + list(RARITIES[i + 1:])


def required_deck_sizes(state):
	"""Required eligible-floorplan counts, as {free, gem:[C,S,U,R]}."""
	if state.veteran_on() or state.veteran == "on" or state.room46 or state.day >= 16:
		gem = [5, 5, 4, 4]
	elif state.day >= 8:
		gem = [4, 4, 3, 3]
	else:
		gem = [4, 3, 3, 3]
	return {"free": 3, "gem": gem}


def forced_free_drafts(state):
	"""Number of opening drafts of the day that are always Free draws (Days 1-3 only)."""
	if state.day > 3:
		return 0
	if state.veteran == "on" or state.veteran_on():
		return 2
	return 6 - state.day


def drafting_blocks(state):
	"""Chance {room: p} that a room is blocked from drafting today (T: 1.7.3 and the V Mode post).

	Separate from rarity: a blocked room can't be drafted at all that day.
	"""
	out = {}
	vet_or_46 = state.veteran == "on" or state.veteran_on() or state.room46
	# Drafting Studio: activating Veteran Mode on Day 1 does not remove its Day 1 block.
	p_free = 1.0
	if state.day <= 2 and not vet_or_46:
		p_free *= 0.05
	if state.counts.get("drafting_studio_drafts", 0) >= 8:
		p_free *= 0.7
	if p_free < 1.0:
		out["Drafting Studio"] = round(1.0 - p_free, 6)
	# Master Bedroom: activating Veteran Mode on Day 1 does remove it.
	# The same holds for the Study and the Library (V Mode post); Room 46 lifting
	# those two is an inference from the Master Bedroom rule.
	early_pool = not vet_or_46 and state.veteran != "activated_day1"
	if state.day <= 2 and early_pool:
		out["Master Bedroom"] = 0.95
		out["Study"] = 1.0
	if state.day <= 4 and early_pool:
		out["Library"] = 0.8
	return out


# ---- dynamic rarity -------------------------------------------------------

USUAL = {}
for _row in DATA["rooms_all_from_sheet"]["rows"]:
	if _row["unlock"] is None and _row["rarity_usual_dynamic"]:
		USUAL.setdefault(_row["name"], _row["rarity_usual_dynamic"])
USUAL["Mount Holly Gift Shop"] = USUAL.get("Mount Holly Gift Shop", "Unusual")
USUAL["Billiard Room"] = "Standard"  # T's default Dynamic Rarity (the sheet says Commonplace)


def day_start_events(state):
	"""Enumerate day-start outcomes as a list of (probability, {room: rarity}).

	Deterministic rules are folded into every outcome; random rules (including joint
	events) are enumerated. Flags and counters default to off/zero.
	"""
	c = state.counts
	fl = state.flags
	vet_act = state.activated_today()
	det = {}

	def set_(room, rarity):
		det[room] = rarity

	# deterministic start-of-day rules
	if state.early(2):
		for room, r in (("Billiard Room", "Unusual"), ("The Pool", "Unusual"), ("Drafting Studio", "Rare"),
				("Pump Room", "Rare"), ("Coat Check", "Rare"), ("Freezer", "Rare"), ("Observatory", "Unusual"),
				("Lavatory", "Commonplace"), ("Archives", "Rare")):
			set_(room, r)
	if state.early(1):
		set_("Commissary", "Unusual")
		set_("Darkroom", "Unusual")
	if state.early(4):
		set_("Library", "Rare")
		set_("Laboratory", "Unusual")
		set_("Gymnasium", "Unusual")
	if state.early(7):
		set_("Study", "Rare")
		set_("Master Bedroom", "Rare")
	if c.get("drafting_studio_drafts", 0) in range(4, 8):
		set_("Drafting Studio", "Rare")
	# T: "From Day 2 onwards, if not Room 46 or the West Gate unlocked".
	if day_ge(state, 2) and not state.room46 and "west_gate_open" not in fl:
		set_("Utility Closet", "Commonplace")
	if "her_ladyship_drafted" in fl:
		set_("Walk-In Closet", "Commonplace")
		set_("Boudoir", "Commonplace")
	if "package_delivered" in fl:
		set_("Mail Room", "Commonplace")
	if "cloister_upgraded" in fl:
		set_("Cloister", "Standard")
	if "aquarium_experiment" in fl:
		set_("Aquarium", "Commonplace")
	# T: Foundation never drafted, and Day 1-9 or Room 46 not reached: Rare.
	if "foundation_present" not in fl and (state.day <= 9 or not state.room46):
		set_("Master Bedroom", "Rare")

	# midday rules that become standing state
	if vet_act:
		for room, r in (("Billiard Room", "Commonplace"), ("Utility Closet", "Commonplace"), ("Library", "Unusual"),
				("Boiler Room", "Standard"), ("Pump Room", "Standard"), ("Workshop", "Standard"),
				("Laboratory", "Standard"), ("Coat Check", "Standard"), ("Freezer", "Rare"),
				("Archives", "Unusual"), ("Gymnasium", "Standard"), ("Darkroom", "Standard"),
				("Commissary", "Commonplace")):
			set_(room, r)
	if "gear_wrench_picked" in fl:
		set_("Boiler Room", "Standard")
		set_("Workshop", "Standard")
	if "battery_pack_picked" in fl:
		set_("Workshop", "Standard")
	# T: Room 46 or Veteran Mode gives Unusual, overriding the Day 21 check.
	if "foundation_rank4_entered" in fl:
		if state.veteran_on() or state.veteran == "on" or state.room46:
			set_("The Foundation", "Unusual")
		elif state.day >= 21:
			set_("The Foundation", "Standard")
		elif state.day >= 7:
			set_("The Foundation", "Unusual")
	if "terrace_rank3_entered" in fl and state.day == 1:
		set_("Terrace", "Unusual")
	coat = c.get("coat_check_draws", 0)
	if coat == 1:
		set_("Coat Check", "Standard")
	elif coat >= 2:
		set_("Coat Check", "Unusual")

	# random events: list of lists of (p, overrides)
	events = []
	# T (1.7.3): from Day 10, only while Room 46 has NOT been reached (the wiki said "and Room 46").
	if day_ge(state, 10) and not state.room46:
		events.append([(0.08, {"Chamber of Mirrors": "Standard"}), (0.92, {})])
	if (day_ge(state, 17) or state.room46):
		events.append([(0.6, {"Boiler Room": "Standard"}), (0.4, {"Workshop": "Standard"})])
	if state.day >= 3 and not state.room46 and coat == 0:
		events.append([(0.25, {"Coat Check": "Commonplace"}), (0.75, {})])
	if c.get("guest_bedroom_drafts", 0) >= 5 and not state.room46:
		events.append([(0.5, {"Guest Bedroom": "Standard"}), (0.5, {})])
	if c.get("lavatory_drafts", 0) >= 3:
		events.append([(0.4, {"Lavatory": "Unusual"}), (0.6, {})])
	# T: Foundation drafted, Day 7 or later.
	if state.day >= 7 and "foundation_present" in fl:
		events.append([(0.3, {"Billiard Room": "Unusual", "Master Bedroom": "Standard"}), (0.7, {})])
	if "terrace_rank3_entered" in fl and state.day != 1:
		events.append([(0.4, {"Terrace": "Commonplace"}), (0.6, {"Terrace": "Standard"})])

	outcomes = []
	for combo in itertools.product(*events) if events else [()]:
		p = 1.0
		merged = dict(det)
		for q, ov in combo:
			p *= q
			merged.update(ov)
		# Conservatory / Gear Wrench overrides win over every rule (assumes the joint rolls
		# still happen for the other room of an exclusive pair; the wiki does not say).
		merged.update(state.permanent_overrides)
		outcomes.append((p, merged))
	return outcomes


DISPLAYED = {}
for _lst in RARITIES:
	for _n in DATA["base_rarity_in_initial_pool"][_lst]:
		DISPLAYED[_n] = _lst
for _n, _v in DATA["dynamic_rarity"]["rooms"].items():
	DISPLAYED[_n] = _v["displayed"]


def reset_rarity(room, state):
	"""Conservatory reset: sets the room to its DISPLAYED rarity (not its usual dynamic rarity)
	and its Dynamic Rarity stays ignored from then on (wiki Rarity and Conservatory pages)."""
	state.permanent_overrides[room] = DISPLAYED.get(room, USUAL.get(room))


def dynamic_rarity_distribution(room, state, permanent_overrides=None):
	"""Marginal distribution {rarity: probability} of a room's Dynamic Rarity at day start."""
	if permanent_overrides and room in permanent_overrides:
		return {permanent_overrides[room]: 1.0}
	dist = {}
	base = USUAL.get(room)
	for p, ov in day_start_events(state):
		r = ov.get(room, base)
		dist[r] = dist.get(r, 0.0) + p
	return {k: round(v, 6) for k, v in dist.items()}


def deviations(state):
	"""Rooms whose distribution differs from their usual rarity in this state."""
	out = {}
	rooms = {room for _, ov in day_start_events(state) for room in ov}
	for room in sorted(rooms):
		d = dynamic_rarity_distribution(room, state)
		if d != {USUAL.get(room): 1.0}:
			out[room] = d
	return out


def build_grid(max_day=30):
	grid = []
	for day in range(1, max_day + 1):
		for veteran in ("off", "on", "activated_day1"):
			if veteran == "activated_day1" and day != 1:
				continue
			for room46 in (False, True):
				s = State(day=day, veteran=veteran, room46=room46)
				grid.append({
					"day": day, "veteran": veteran, "room46": room46,
					"rarity_era": rarity_era(day, s.veteran_on()),
					"required_deck_sizes": required_deck_sizes(s),
					"forced_free_drafts": forced_free_drafts(s),
					"drafting_blocks": drafting_blocks(s),
					"rooms_differing_from_usual": deviations(s),
				})
	return grid


if __name__ == "__main__":
	grid = build_grid()
	out = pathlib.Path(__file__).with_name("blue_prince_state_grid.json")
	out.write_text(json.dumps({
		"note": "Generated by blue_prince_state.py with all event flags off and counters at zero. Day 25 onwards is identical to Day 30. Rooms not listed in a state use their usual rarity (rooms_all_from_sheet).",
		"usual_rarity": USUAL,
		"grid": grid,
	}, indent="\t"))
	print(len(grid), "states written")
