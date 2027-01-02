// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How long a stretch's next panels are, and by which rule each (docs/MATH.md §11.2).
//!
//! From one voice to another panels of the most nodes come over about as many turns of the fastest carrier's
//! phase, and from one stretch of a voice to the next over almost the same. So a voice keeps how many they
//! were, and a look for its next panels takes them as long as these turns take at the fastest that a carrier
//! may turn there: up to four panels one after another, each with regions of several heights about it, whose
//! bounds ([`super::bound`]) are taken side by side. Of each panel the region that asks for the fewest nodes
//! tells the rule, and how much longer or shorter the next ones may be.
//!
//! A panel that did for all of a stretch by a bound that holds always does for the next stretches as well, as long
//! as no operator does more than it did there, so that a voice at rest takes no looks.

use core::f64::consts::TAU;

use keptone_math::panel::{COUNT, Eight, REGIONS, Region};
use keptone_math::room::filled;

use super::bound::{GOAL, Holds, Most, Tried, WIDE, each, larger, octaves, within};
use super::flow::{FURTHEST, Under};
use super::panels::{Nodes, Stretch};
use super::{Plan, Stage};
use crate::binary64::count_f64;
use crate::time::Quantum;

/// How many panels one after another are looked at together.
const PIECES: usize = 4;

/// Which regions are looked at about each of so many panels, by their places among [`REGIONS`].
const LOOKS: [&[usize]; PIECES] = [&[0, 2, 6, 7, 8, 9, 10, 11], &[0, 1, 2, 6], &[0, 2], &[0, 2]];

/// The region about each half of a panel, and how far from the panel's middle the two reach, in its lengths: the lowest
/// about the whole panel holds them, so that where no rule does for that, one may do for its halves by the same bound.
const HALVES: usize = 2;
const BOTH: f64 = 0.25 + 0.5 * REGIONS[HALVES].half_width;
const _: () = assert!(0.5 * REGIONS[HALVES].height <= REGIONS[0].height && BOTH >= REGIONS[0].half_width);

/// The regions that are looked at about a panel that is as long as the flow's steps let it be, those that ask for
/// the fewest nodes first.
const STEPPED: [usize; 9] = [11, 10, 9, 8, 7, 6, 5, 1, 0];

/// Whether steps tell anything of all of a region about a panel that is so many of them long.
fn tells(region: &Region, steps: f64) -> bool {
    let (across, beyond) = (region.height * steps, (region.half_width - 0.5).mul_add(steps, 1.0));
    across.mul_add(across, beyond * beyond) <= FURTHEST * FURTHEST
}

/// A panel that did for all of a stretch for some of a plan's parts, by a bound that holds always: so it does for
/// any that is no longer on which their operators do no more than they did then.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Kept {
    /// The part before which they end; the first of them has it.
    to: usize,
    /// How long the stretch was, in samples.
    length: f64,
    /// The panel's rule.
    rule: usize,
    /// How many more stretches it is taken for before another look, as fewer nodes may do by then.
    left: u32,
}

impl Kept {
    /// None.
    const NONE: Self = Self {
        to: 0,
        length: 0.0,
        rule: 0,
        left: 0,
    };

    /// For how many stretches it is taken.
    const STRETCHES: u32 = 64;
}

/// What a voice's last panels say of its next.
#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    /// How many turns a panel may come over that a carrier's phase makes as fast as it can.
    turns: f64,
    /// How long a stretch is tried at first, in samples.
    pub(crate) length: f64,
    /// The panels kept, by the first of the parts that each is of, and what each operator did at the most then and
    /// how much of its output it heard, and the size of each edge's factor, by its place among the plan's; none
    /// where there is no room for them.
    kept: Vec<Kept>,
    did: Vec<(Most, f64)>,
    carried: Vec<f64>,
}

impl Hint {
    /// That of a voice that has had no stretch, without room for any panel to be kept.
    pub const NONE: Self = Self {
        turns: 24.0,
        length: f64::INFINITY,
        kept: Vec::new(),
        did: Vec::new(),
        carried: Vec::new(),
    };

    /// The same with room for those of a graph of so many operators, none where the memory cannot be had.
    #[must_use]
    pub fn new(operators: usize) -> Option<Self> {
        Some(Self {
            kept: filled(operators, Kept::NONE)?,
            did: filled(operators, (Most::NONE, 0.0))?,
            carried: filled(operators.checked_mul(operators)?, 0.0)?,
            ..Self::NONE
        })
    }

    /// Forgets all that was learnt, as for a new voice.
    pub fn renew(&mut self) {
        self.length = Self::NONE.length;
        self.forget();
    }

    /// Forgets what was learnt of a stretch's panels, of a voice for which nothing held.
    pub(super) fn forget(&mut self) {
        self.turns = Self::NONE.turns;
        self.kept.fill(Kept::NONE);
        self.did.fill((Most::NONE, 0.0));
        self.carried.fill(0.0);
    }

    /// The rule of the panel kept that does for all of a stretch for some parts, if one does.
    fn again(&mut self, plan: &Plan, stretch: &Stretch<'_>, nodes: &Nodes) -> Option<usize> {
        let (from, to) = nodes.parts;
        let kept = self.kept.get_mut(from)?;
        // The flow has steps to take first, and tells other sizes than the operators' own.
        if nodes.stepped || kept.to != to || kept.left == 0 || 2.0 * stretch.half > kept.length {
            return None;
        }
        let own = plan
            .roles
            .iter()
            .enumerate()
            .filter(|(_, role)| (from..to).contains(&role.part));
        for (k, _) in own {
            let (most, fed) = &self.did[k];
            if !nodes.most[k].is_within(most) || plan.returned(stretch, k) > *fed {
                return None;
            }
            let edges = plan.runs[k];
            let mut carried = edges.of(stretch.weights).iter().zip(edges.of(&self.carried));
            if carried.any(|(weight, carried)| !weight.holds() || weight.at(0.0).abs() > *carried) {
                return None;
            }
        }
        kept.left -= 1;
        Some(kept.rule)
    }

    /// Keeps a panel that did for all of a stretch for some parts.
    fn keep(&mut self, plan: &Plan, stretch: &Stretch<'_>, nodes: &Nodes, rule: usize) {
        let (from, to) = nodes.parts;
        if self.kept.len() < plan.roles.len() {
            return;
        }
        // None of those that share a part with it is any longer.
        for (first, kept) in self.kept.iter_mut().enumerate() {
            if first < to && kept.to > from {
                *kept = Kept::NONE;
            }
        }
        self.kept[from] = Kept {
            to,
            length: 2.0 * stretch.half,
            rule,
            left: Kept::STRETCHES,
        };
        for (k, role) in plan.roles.iter().enumerate() {
            if (from..to).contains(&role.part) {
                self.did[k] = (nodes.most[k], plan.returned(stretch, k));
                for edge in plan.runs[k].places() {
                    self.carried[edge] = stretch.weights[edge].at(0.0).abs();
                }
            }
        }
    }
}

/// The next panels of a stretch, for each of which a rule does.
#[derive(Debug, Clone, Copy)]
pub(super) struct Coming {
    /// Where each ends in the stretch, and its rule by its place among [`RULES`](keptone_math::panel::RULES).
    panels: [(f64, usize); 2 * PIECES],
    /// How many there are, and how many of them have been taken.
    count: usize,
    taken: usize,
}

impl Coming {
    /// None.
    pub(super) const NONE: Self = Self {
        panels: [(0.0, 0); 2 * PIECES],
        count: 0,
        taken: 0,
    };

    /// One alone.
    fn one(end: f64, rule: usize) -> Self {
        let mut one = Self::NONE;
        one.push(end, rule);
        one
    }

    /// One more.
    fn push(&mut self, end: f64, rule: usize) {
        self.panels[self.count] = (end, rule);
        self.count += 1;
    }

    /// The next one.
    pub(super) fn next(&mut self) -> Option<(f64, usize)> {
        let next = *self.panels[..self.count].get(self.taken)?;
        self.taken += 1;
        Some(next)
    }
}

/// What a look for a stretch's next panels came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    /// There are some.
    Found,
    /// None before the flow has gone on.
    Waits,
    /// None that would do for all of the graph's parts together, each of which is to have its own.
    Apart,
    /// None is short enough, or none is left.
    Nothing,
}

/// How long a panel may be, as a voice's last ones say.
#[derive(Debug, Clone, Copy)]
struct Guess {
    /// Its length in samples.
    length: f64,
    /// The most turns a sample that a carrier's phase makes there.
    speed: f64,
    /// Whether the flow's steps are what limits it, and how long the shortest of those under it could have been.
    by_steps: bool,
    shortest: f64,
}

impl Guess {
    /// None.
    const NONE: Self = Self {
        length: 0.0,
        speed: 0.0,
        by_steps: false,
        shortest: f64::INFINITY,
    };
}

/// How many of the flow's steps a panel is long at the most: about as many as leave its steps to tell something of
/// the lowest region.
const STEPS: f64 = 31.0;

/// How many turns the carriers' phases may make on a stretch at the most for one panel to do for all parts of
/// a graph.
const FEW: f64 = 8.0;

impl Nodes {
    /// How long the panel from a place on may be that is to come over so many turns, where the carriers' phases
    /// turn so fast.
    fn guess(&self, [still, flowing]: [f64; 2], turns: f64, start: f64) -> Guess {
        let mut guess = Guess {
            length: turns / still,
            speed: still,
            ..Guess::NONE
        };
        if !self.stepped {
            return guess;
        }
        for (before, could, step) in self.flow.steps_from(start) {
            if before >= guess.length {
                break;
            }
            let speed = if flowing > 0.0 {
                flowing.mul_add(self.flow.fastest(step), still)
            } else {
                still
            };
            let [by_turns, by_steps] = [turns / speed, STEPS * could];
            let most = within(by_turns, by_steps);
            if most <= before {
                // It ends where what is slower does.
                guess.length = before;
                break;
            }
            if most < guess.length {
                (guess.length, guess.by_steps) = (most, by_steps <= by_turns);
            }
            guess.speed = larger(speed, guess.speed);
            guess.shortest = within(could, guess.shortest);
        }
        guess
    }

    /// The next panels of a stretch that is so long, each as long as so many turns let it be: up to so many, and
    /// none longer than a cap. None where the first of them has to wait for the flow.
    fn cut(&self, (whole, speed): (f64, [f64; 2]), turns: f64, (most, cap): (usize, f64)) -> Option<Cut> {
        let mut cut = Cut {
            ends: [self.from; PIECES + 1],
            guesses: [Guess::NONE; PIECES],
            count: 0,
        };
        while cut.count < most && cut.ends[cut.count] < whole {
            let start = cut.ends[cut.count];
            let (rest, guess) = (whole - start, self.guess(speed, turns, start));
            let length = within(guess.length, cap);
            let mut end = whole;
            if length < rest {
                // Half of what is left at the most, so that no short one is left for the end.
                let near = Quantum::nearest(start + within(length, 0.5 * rest));
                end = within(larger(near, start + Quantum::GRAIN), whole);
            }
            if self.stepped && self.flow.reached() < end {
                if cut.count > 0 {
                    break;
                }
                if !self.flow.is_full() {
                    return None;
                }
                end = self.flow.reached();
            }
            cut.guesses[cut.count] = guess;
            cut.count += 1;
            cut.ends[cut.count] = end;
        }
        Some(cut)
    }
}

/// About how many nodes the next panels are to ask for at the most, a little less than the rule has that
/// has the most.
const ASKED: f64 = 118.0;
const _: () = assert!(COUNT == 128);

/// About how many nodes a rule has to have by a region in which what it integrates is so many octaves
/// large: ∞ where the region tells of none that has as many.
#[inline]
fn asked(region: &Region, size: f64) -> f64 {
    // The rules' own factors come to an octave or two.
    let asked = (size + if region.moved { 52.0 } else { 51.0 }) * region.nodes;
    match (region.moved, asked <= 56.0) {
        (true, true) => 64.0,
        (false, false) => f64::INFINITY,
        _ => asked,
    }
}

/// Panels that follow one another, as they are tried.
#[derive(Debug, Clone, Copy)]
struct Cut {
    /// Where the first starts and each of them ends, in samples from the stretch's start.
    ends: [f64; PIECES + 1],
    /// What each is as long as.
    guesses: [Guess; PIECES],
    /// How many there are.
    count: usize,
}

impl Cut {
    /// How long one of them is.
    fn length(&self, number: usize) -> f64 {
        self.ends[number + 1] - self.ends[number]
    }

    /// The bounds that are of one of them: as many each, and the last what is left.
    fn bounds(&self, number: usize) -> core::ops::Range<usize> {
        let heights = WIDE / self.count;
        let first = number * heights;
        first..if number + 1 == self.count {
            WIDE
        } else {
            first + heights
        }
    }

    /// Which of them each bound is of, and by which of the [`REGIONS`].
    fn regions(&self) -> [(usize, usize); WIDE] {
        let mut regions = [(0, 0); WIDE];
        for number in 0..self.count {
            let Guess { by_steps, shortest, .. } = self.guesses[number];
            let first = if by_steps {
                let steps = self.length(number) / shortest;
                STEPPED.iter().position(|region| tells(&REGIONS[*region], steps))
            } else {
                None
            };
            for (place, region) in regions[self.bounds(number)].iter_mut().enumerate() {
                let own = if by_steps {
                    STEPPED[(first.unwrap_or(STEPPED.len()) + place).min(STEPPED.len() - 1)]
                } else {
                    LOOKS[self.count - 1].get(place).copied().unwrap_or(1)
                };
                *region = (number, own);
            }
        }
        regions
    }

    /// These with those regions about them.
    fn tried(&self, regions: &[(usize, usize); WIDE], nodes: &Nodes) -> Tried {
        let mut under = [Under::NONE; PIECES];
        if nodes.stepped {
            for (number, under) in under.iter_mut().enumerate().take(self.count) {
                *under = nodes.flow.under((self.ends[number], self.ends[number + 1]));
            }
        }
        let lengths = each(|i| self.length(regions[i].0));
        Tried {
            middles: each(|i| f64::midpoint(self.ends[regions[i].0], self.ends[regions[i].0 + 1])),
            lengths,
            heights: each(|i| lengths[i] * REGIONS[regions[i].1].height),
            reaches: each(|i| {
                let own = regions[i].1;
                lengths[i] * if own == 0 { BOTH } else { REGIONS[own].half_width }
            }),
            under: core::array::from_fn(|i| under[regions[i].0]),
        }
    }

    /// Those of them, from the first on, for which a rule does, one that is too long in halves where one does for
    /// these; and how many turns the next ones may come over, by how large the integrand is in each region, ∞ where
    /// these say nothing of that.
    fn told(&self, regions: &[(usize, usize); WIDE], heights: &Eight, sizes: &Eight) -> (Coming, f64) {
        let grown = sizes.map(octaves);
        let asks = each(|i| asked(&REGIONS[regions[i].1], grown[i]));
        let (mut panels, mut found, mut turns) = (Coming::NONE, true, f64::INFINITY);
        for number in 0..self.count {
            // The region that asks for the fewest nodes.
            let own = self.bounds(number);
            let first = own.start;
            let best = own.fold(first, |best, i| if asks[i] < asks[best] { i } else { best });
            let (length, region) = (self.length(number), &REGIONS[regions[best].1]);
            // How long a panel might be whose region of 0.14 lengths' height has room for as many octaves
            // as a rule of so many nodes leaves, what is inside a region growing as it is high.
            let may = if grown[best] < 500.0 {
                let room = (1.04 * ASKED - 54.0) / 0.14 * heights[best];
                if 8.0 * length * grown[best] > room {
                    room / grown[best]
                } else {
                    8.0 * length
                }
            } else {
                0.2 * length
            };
            // What it says of the next ones, where it was as long as they were taken to be.
            let guess = &self.guesses[number];
            if !guess.by_steps && (may < length || length > 0.9 * guess.length) {
                turns = within(may * guess.speed, turns);
            }
            if !found {
                continue;
            }
            let (start, end) = (self.ends[number], self.ends[number + 1]);
            let halves = &REGIONS[HALVES];
            let middle = Quantum::nearest(f64::midpoint(start, end));
            if sizes[best] * region.least <= GOAL {
                let does = |left_out: &f64| sizes[best] * left_out <= GOAL;
                panels.push(end, region.left_out.iter().position(does).unwrap_or(0));
            } else if regions[first].1 == 0 && sizes[first] * halves.least <= GOAL && start < middle && middle < end {
                let does = |left_out: &f64| sizes[first] * left_out <= GOAL;
                let rule = halves.left_out.iter().position(does).unwrap_or(0);
                panels.push(middle, rule);
                panels.push(end, rule);
            } else {
                found = false;
            }
        }
        (panels, turns)
    }
}

impl Plan {
    /// How many turns a unit of the outputs that an operator's loops feed back to it at once adds in the middle of
    /// a stretch, each edge's by its size.
    fn returned(&self, stretch: &Stretch<'_>, operator: usize) -> f64 {
        let closing = self.closing.iter().filter(|edge| edge.to == operator);
        closing
            .map(|edge| stretch.feedings[edge.edge].at_once.middle().abs())
            .sum()
    }

    /// About how many turns a sample the carriers' phases make on a stretch at the most, where the outputs that
    /// the flow gives change by so much a sample.
    fn speed(&self, stretch: &Stretch<'_>, nodes: &mut Nodes, flowing: f64) -> f64 {
        let mut fastest = 0.0;
        for stage in self.stages_of(nodes.parts) {
            let order: &[usize] = match stage {
                Stage::Operator(k) => core::slice::from_ref(k),
                Stage::Feedback(stage) => self.order(stage),
            };
            for &k in order {
                let own = &nodes.most[k];
                nodes.speeds[k] = if nodes.flows && nodes.flowing[k] {
                    flowing
                } else {
                    let speed = self.modulators(k).fold(own.speed[0], |sum, (from, edge)| {
                        let weight = &stretch.weights[edge];
                        let moved = weight.steepest(1.0) / stretch.half * nodes.most[from].gain[0];
                        weight.largest(1.0).mul_add(nodes.speeds[from], sum) + moved
                    });
                    if self.roles[k].carries && own.gain[0] > 0.0 && speed > fastest {
                        fastest = speed;
                    }
                    (TAU * own.gain[0]).mul_add(speed, own.slope[0])
                };
            }
        }
        fastest
    }

    /// Finds the next panels of a stretch, of as many that are left, from where the last one ended.
    pub(super) fn look_ahead(&self, stretch: &Stretch<'_>, nodes: &mut Nodes, hint: &mut Hint, left: u64) -> Look {
        let (from, whole) = (nodes.from, 2.0 * stretch.half);
        if left == 0 {
            return Look::Nothing;
        }
        if from == 0.0
            && let Some(rule) = hint.again(self, stretch, nodes)
        {
            nodes.coming = Coming::one(whole, rule);
            return Look::Found;
        }
        let speed = nodes.speed.unwrap_or_else(|| {
            let still = self.speed(stretch, nodes, 0.0);
            let more = if nodes.stepped {
                self.speed(stretch, nodes, 1.0) - still
            } else {
                0.0
            };
            [still, more]
        });
        nodes.speed = Some(speed);
        if nodes.together {
            // One panel for all of them where it takes few nodes, or panels of its own for each.
            if nodes.guess(speed, FEW, 0.0).length < whole {
                return Look::Apart;
            }
            if nodes.stepped && nodes.flow.reached() < whole && !nodes.flow.is_full() {
                nodes.flow.allow(left);
                return Look::Waits;
            }
        }
        // After panels that were too long the next one is looked at by itself.
        let mut most = (PIECES, f64::INFINITY);
        loop {
            let Some(cut) = nodes.cut((whole, speed), hint.turns, most) else {
                nodes.flow.allow(left);
                return Look::Waits;
            };
            // Even panels twice as long would be more than are left.
            if 2.0 * cut.length(0) * count_f64(left) < whole - from {
                return Look::Nothing;
            }
            // Where the phases make few turns on a panel, it does whatever they are; one that does so for all of the
            // stretch is kept, and so looked for with some room.
            let turns = |number: usize| cut.guesses[number].speed * cut.length(number);
            let holds = if (0..cut.count).any(|number| turns(number) > 3.0) {
                Holds::There
            } else if !nodes.stepped && from == 0.0 && cut.count == 1 && cut.length(0) >= whole {
                Holds::Always
            } else {
                Holds::Anywhere
            };
            if holds == Holds::Always {
                for most in &mut nodes.most {
                    *most = most.raised();
                }
            }
            let regions = cut.regions();
            let tried = cut.tried(&regions, nodes);
            let sizes = self.left_out(stretch, &tried, nodes, holds);
            let (panels, turns) = cut.told(&regions, &tried.heights, &sizes);
            if turns < f64::INFINITY {
                // One panel tells less of the next ones than several do.
                hint.turns = within(turns, if cut.count > 2 { 4.0 } else { 1.2 } * hint.turns);
            }
            if panels.count > 0 {
                if holds == Holds::Always && panels.count == 1 {
                    hint.keep(self, stretch, nodes, panels.panels[0].1);
                }
                nodes.coming = panels;
                return Look::Found;
            }
            if cut.length(0) <= Quantum::GRAIN {
                return Look::Nothing;
            }
            most = (1, 0.6 * cut.length(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use keptone_math::exp2;
    use keptone_math::series::Series;
    use keptone_model::graph::{Edge, Graph, Kind};

    use super::super::panels::{Feeding, Loops, Signal, Turns, Weight};
    use super::*;

    /// What a case does otherwise, and half the length of the stretch on which it does.
    type Change = (fn(&mut Case), f64);

    /// Three pairs of operators, of which the last one's modulator hears itself.
    fn pairs() -> Plan {
        let edge = |from, to, kind| Edge { from, to, kind };
        let edges = [
            edge(1, 0, Kind::Modulation),
            edge(3, 2, Kind::Modulation),
            edge(5, 4, Kind::Modulation),
            edge(5, 5, Kind::Feedback),
        ];
        let graph = Graph::new(6, edges, [0, 2, 4]).expect("a graph");
        Plan::new(&graph).expect("memory")
    }

    /// What six operators do over a stretch of half a length, their gains falling by so many octaves in a sample, and what
    /// the edge of the second pair carries.
    #[derive(Clone)]
    struct Case {
        plan: Plan,
        speeds: [f64; 6],
        gains: [f64; 6],
        fall: f64,
        bend: f64,
        fed: f64,
        weight: Weight,
    }

    impl Case {
        /// Looks for the panel of all of a stretch of half a length: whether anew, and its rule.
        fn look(&self, hint: &mut Hint, half: f64) -> (bool, usize) {
            let signals: Vec<Signal> = (0..6)
                .map(|k| Signal {
                    turns: Turns {
                        start: (0.17 * self.gains[k], 0.0),
                        speed: (self.speeds[k], 0.0),
                        bend: if k == 3 {
                            Series::line(0.0, self.bend * half)
                        } else {
                            Series::ZERO
                        },
                    },
                    gain: Series::power(self.gains[k], -self.fall * half),
                })
                .collect();
            let feedings = self.plan.fed(
                (5, 5),
                &Feeding {
                    at_once: Series::still(self.fed),
                    lagged: Series::ZERO,
                },
            );
            let mut weights = [Weight::ONE; 36];
            weights[self.plan.runs[2].start] = self.weight;
            let stretch = Stretch {
                half,
                signals: &signals,
                feedings: &feedings,
                weights: &weights,
                lag: 1.5,
            };
            let mut nodes = Nodes::new(6, 240.0, 1.0).expect("room");
            let mut loops = Loops::new(6).expect("room");
            self.plan.begin(&stretch, &mut loops, &mut nodes, u64::MAX);
            let before = hint.kept.first().map_or(0, |kept| kept.left);
            assert_eq!(self.plan.look_ahead(&stretch, &mut nodes, hint, 1), Look::Found);
            let (end, rule) = nodes.coming.next().expect("a panel");
            assert_eq!((end, nodes.coming.next()), (2.0 * half, None));
            // Another look keeps its own panel.
            let after = hint.kept.first().map_or(0, |kept| kept.left);
            assert!(after == before.saturating_sub(1) || after == Kept::STRETCHES);
            (after == Kept::STRETCHES || hint.kept.is_empty(), rule)
        }
    }

    /// Of panels that are looked at side by side each takes the rule that its own regions ask for, and those
    /// before the first for which none does are taken.
    #[test]
    fn each_panel_takes_the_rule_of_its_own_regions() {
        let ends = [0.0, 1.0, 2.0, 3.0, 4.0];
        let guesses = [Guess {
            length: 1.0,
            speed: 1.0,
            ..Guess::NONE
        }; PIECES];
        for count in 1..=PIECES {
            let cut = Cut { ends, guesses, count };
            let regions = cut.regions();
            let heights = each(|i| REGIONS[regions[i].1].height);
            // In the first region of each panel so many octaves, and nothing told of the others.
            let octaves_of = |number: usize| [0.0, 14.0, 5.0, 9.0][number];
            let sizes = each(|i| {
                let (number, _) = regions[i];
                if cut.bounds(number).start == i {
                    exp2(octaves_of(number))
                } else {
                    f64::INFINITY
                }
            });
            let (mut panels, _) = cut.told(&regions, &heights, &sizes);
            let rules: Vec<usize> = (0..count)
                .map(|number| {
                    let left_out = &REGIONS[regions[cut.bounds(number).start].1].left_out;
                    let does = |left_out: &f64| exp2(octaves_of(number)) * left_out <= GOAL;
                    left_out.iter().position(does).expect("a rule")
                })
                .collect();
            assert!(rules.windows(2).all(|rules| rules[0] != rules[1]), "{rules:?}");
            for (number, rule) in rules.into_iter().enumerate() {
                assert_eq!(panels.next(), Some((ends[number + 1], rule)), "{count}: {number}");
            }
            assert_eq!(panels.next(), None);
        }
        // One for which none does ends them.
        let cut = Cut {
            ends,
            guesses,
            count: PIECES,
        };
        let regions = cut.regions();
        let sizes = each(|i| if regions[i].0 == 2 { f64::INFINITY } else { 1.0 });
        let (panels, _) = cut.told(&regions, &[0.1; WIDE], &sizes);
        assert_eq!(panels.count, 2);
    }

    /// Where no rule does for a panel and one does for its halves by the bound of its lowest region, it comes in
    /// halves; where none does for these either, or where they would be no longer than the time's own steps, it ends
    /// what is found.
    #[test]
    fn a_panel_that_is_too_long_comes_in_halves() {
        let guesses = [Guess {
            length: 1.0,
            speed: 1.0,
            ..Guess::NONE
        }; PIECES];
        let found = |ends: [f64; PIECES + 1], size: f64| {
            let count = PIECES;
            let cut = Cut { ends, guesses, count };
            let regions = cut.regions();
            // So large about the second, as its lowest region tells, and 1 about the others.
            let sizes = each(|i| match regions[i] {
                (1, 0) => size,
                (1, _) => f64::INFINITY,
                _ => 1.0,
            });
            let (mut panels, _) = cut.told(&regions, &[0.1; WIDE], &sizes);
            core::iter::from_fn(|| panels.next()).collect::<Vec<_>>()
        };
        let (whole, halves) = (&REGIONS[0], &REGIONS[HALVES]);
        let ends = [0.0, 1.0, 2.0, 3.0, 4.0];
        let size = 0.9 * GOAL / whole.least;
        assert_eq!(found(ends, size).len(), 4);
        let (some, most) = (4.0 * GOAL / whole.least, 0.9 * GOAL / halves.least);
        for size in [some, (some * most).sqrt(), most] {
            let does = |left_out: &f64| size * left_out <= GOAL;
            let rule = halves.left_out.iter().position(does).expect("a rule");
            let panels = found(ends, size);
            assert_eq!(panels.len(), 5, "{size}");
            assert_eq!(panels[1..3], [(1.5, rule), (2.0, rule)], "{size}");
        }
        assert_eq!(found(ends, 1.2 * GOAL / halves.least).len(), 1);
        let short = [0.0, 1.0, 1.0 + Quantum::GRAIN, 2.0, 3.0];
        assert_eq!(found(short, some).len(), 1);
    }

    /// A panel that did for a stretch does for the next ones as long as their operators do no more, and not on a
    /// longer stretch.
    #[test]
    fn a_panel_is_kept_while_nothing_does_more() {
        let mut case = Case {
            plan: pairs(),
            speeds: [0.01, 0.012, 0.014, 0.016, 0.018, 0.02],
            gains: [0.5; 6],
            fall: 0.012,
            bend: 0.0,
            fed: 0.1,
            weight: Weight::line([0.9, 0.0]),
        };
        let mut hint = Hint::new(6).expect("room");
        let (anew, rule) = case.look(&mut hint, 8.0);
        assert!(anew);
        assert_eq!(case.look(&mut hint, 8.0), (false, rule));
        assert_eq!(case.look(&mut hint, 5.0), (false, rule));
        // All fall by an octave, and turn a little faster.
        case.gains = [0.25; 6];
        case.speeds = case.speeds.map(|speed| 1.03 * speed);
        assert_eq!(case.look(&mut hint, 8.0), (false, rule));
        // Each does more in one way alone: it turns faster, bends more, is louder, changes faster, changes more for
        // its size, and is heard more by itself or by another.
        let changes: [Change; 7] = [
            (|case| case.speeds[3] *= 1.05, 8.0),
            (|case| (case.speeds[3], case.bend) = (0.005, 0.0001), 8.0),
            (|case| (case.gains[1], case.fall) = (0.6, 0.0), 8.0),
            (|case| (case.gains, case.fall) = ([0.5; 6], 0.014), 5.0),
            (|case| case.fall = 0.016, 8.0),
            (|case| case.fed = 0.12, 8.0),
            (|case| case.weight = Weight::line([-0.95, 0.0]), 8.0),
        ];
        for (n, (change, half)) in changes.into_iter().enumerate() {
            let (mut other, mut hint) = (case.clone(), hint.clone());
            change(&mut other);
            assert!(other.look(&mut hint, half).0, "change {n}");
            assert!(!other.look(&mut hint, half).0, "change {n}");
        }
        assert!(case.look(&mut hint.clone(), 8.5).0);
        // An edge that carries less does no more, but one that moves asks for another look each time.
        let (mut other, mut own) = (case.clone(), hint.clone());
        other.weight = Weight::line([0.4, 0.0]);
        assert!(!other.look(&mut own, 8.0).0);
        other.weight = Weight::line([0.4, 0.1]);
        assert!(other.look(&mut own, 8.0).0 && other.look(&mut own, 8.0).0);
        // After so many stretches another look is taken, since fewer nodes may do by then.
        let again = (0..100).find(|_| case.look(&mut hint, 8.0).0);
        assert_eq!(again, Some(61));
        hint.renew();
        assert!(case.look(&mut hint, 8.0).0);
        // One without room keeps none.
        let mut bare = Hint::NONE;
        for _ in 0..2 {
            assert!(case.look(&mut bare, 8.0).0);
        }
    }
}
