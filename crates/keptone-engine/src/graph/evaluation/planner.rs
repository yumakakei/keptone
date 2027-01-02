// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! How the plan of a graph is made (docs/MATH.md §8.2): its strongly connected components, each in an
//! order of its own, put one after another so that each comes after those that it hears.
//!
//! All of it is worked out in rooms that are taken before, so that the audio thread can do it where a part's
//! graph becomes another. What an operator reaches along the edges is kept a bit an operator, and the time goes
//! with the operators' number cubed, as the room for a graph's edges does with its square.

use keptone_math::room::filled;
use keptone_model::graph::{Edge, Graph, Kind};

use super::{Closing, Loop, Modulator, Plan, Role, Run, Share, Stage};

/// Room for what the making of a plan works out on its way, for graphs of so many operators or fewer.
#[derive(Debug, Clone)]
pub struct Planner {
    /// The operators that each reaches along one edge or several, a bit each in a row of words.
    reached: Vec<u64>,
    /// The least operator of those that each lies on loops with, itself for one that lies on none with another.
    component: Vec<usize>,
    /// The least of those that each hangs together with: that hear one another, however far off, or lie on loops, all
    /// of which hang together, since their steps are taken together.
    part: Vec<usize>,
    /// How many edges from other components each component waits for, by its least operator: 0 between two plans, as each
    /// has come after all that it waited for.
    waits: Vec<usize>,
    /// Which operators have their place.
    is_placed: Vec<bool>,
}

/// The edges of a graph between its first so many operators.
fn played(graph: &Graph, count: usize) -> impl Iterator<Item = &Edge> {
    graph.edges().iter().filter(move |edge| edge.from.max(edge.to) < count)
}

/// How many operators a word has a bit for.
const BITS: usize = 64;

impl Planner {
    /// One with room for graphs of so many operators, none where the memory cannot be had.
    #[must_use]
    pub fn room(operators: usize) -> Option<Self> {
        Some(Self {
            reached: filled(operators.checked_mul(operators.div_ceil(BITS))?, 0)?,
            component: filled(operators, 0)?,
            part: filled(operators, 0)?,
            waits: filled(operators, 0)?,
            is_placed: filled(operators, false)?,
        })
    }

    /// Makes the plan of a graph for so many operators in the room of another, its κ 1 and every factor, neither
    /// allocating nor freeing memory, and tells whether it did: false, and nothing made, where either has no room for so
    /// many. An operator after the graph's own has no edge and is no carrier; one of the graph's after the last of so many is
    /// none, nor is an edge to it or from it (MATH §8.4).
    #[must_use]
    pub fn plan(&mut self, graph: &Graph, count: usize, into: &mut Plan) -> bool {
        if count > self.part.len() || !into.has_room_for(count) {
            return false;
        }
        into.clear();
        self.reach(graph, count);
        self.hang_together(graph, count);
        let carriers = graph.carriers().iter().filter(|k| **k < count);
        into.carriers.extend(carriers);
        for k in 0..count {
            let edges = graph.edges_to(k).iter().filter(|edge| edge.from < count);
            into.runs.push(Run {
                start: into.modulators.len(),
                len: edges.clone().count(),
            });
            into.modulators.extend(edges.map(|edge| Modulator {
                from: edge.from,
                factor: 1.0,
                share: match edge.kind {
                    Kind::Modulation => Share::Whole,
                    Kind::Feedback if self.component[edge.from] == self.component[k] => Share::Returned,
                    Kind::Feedback => Share::Fed,
                },
            }));
            into.roles.push(Role {
                carries: graph.carriers().binary_search(&k).is_ok(),
                modulates: false,
                part: 0,
            });
        }
        for modulator in &into.modulators {
            into.roles[modulator.from].modulates |= modulator.share != Share::Returned;
        }
        self.is_placed[..count].fill(false);
        for first in 0..count {
            if self.part[first] != first {
                continue;
            }
            let start = into.stages.len();
            while let Some(k) = self.next(first, count) {
                let stage = if self.reaches(k, k) {
                    Stage::Feedback(self.order(graph, count, self.component[k], into))
                } else {
                    self.is_placed[k] = true;
                    Stage::Operator(k)
                };
                into.stages.push(stage);
                let own = self.component[k];
                for edge in played(graph, count).filter(|edge| self.component[edge.from] == own) {
                    let to = self.component[edge.to];
                    self.waits[to] -= usize::from(to != own);
                }
            }
            for k in (first..count).filter(|k| self.part[*k] == first) {
                into.roles[k].part = into.parts.len();
            }
            let len = into.stages.len() - start;
            into.parts.push(Run { start, len });
        }
        true
    }

    /// Whether an operator's output goes to another, or back to itself, along one edge or several.
    fn reaches(&self, from: usize, to: usize) -> bool {
        let words = self.part.len().div_ceil(BITS);
        self.reached[words * from + to / BITS] >> (to % BITS) & 1 == 1
    }

    /// Finds which operators each reaches, by Warshall's way: whoever reaches the first, then the second and so on,
    /// reaches what that one does. Then which of them lie on loops together, and how many edges each of these
    /// components waits for.
    fn reach(&mut self, graph: &Graph, count: usize) {
        let words = self.part.len().div_ceil(BITS);
        self.reached.fill(0);
        for edge in played(graph, count) {
            self.reached[words * edge.from + edge.to / BITS] |= 1 << (edge.to % BITS);
        }
        for through in 0..count {
            for from in 0..count {
                if from != through && self.reaches(from, through) {
                    for word in 0..words {
                        let more = self.reached[words * through + word];
                        self.reached[words * from + word] |= more;
                    }
                }
            }
        }
        for k in 0..count {
            let with = |other: &usize| self.reaches(k, *other) && self.reaches(*other, k);
            self.component[k] = (0..k).find(with).unwrap_or(k);
        }
        for edge in played(graph, count) {
            let to = self.component[edge.to];
            self.waits[to] += usize::from(self.component[edge.from] != to);
        }
    }

    /// Finds which operators hang together: each edge has all that go with one of its ends go with the least of those
    /// that go with either.
    fn hang_together(&mut self, graph: &Graph, count: usize) {
        let looped = (0..count).find(|k| self.reaches(*k, *k));
        for k in 0..count {
            self.part[k] = looped.filter(|_| self.reaches(k, k)).unwrap_or(k);
        }
        for edge in played(graph, count) {
            let (a, b) = (self.part[edge.from], self.part[edge.to]);
            let (least, other) = (a.min(b), a.max(b));
            let all = self.part[..count].iter_mut();
            all.filter(|part| **part == other).for_each(|part| *part = least);
        }
    }

    /// The highest operator that has no place yet of those that hang together with one, and whose component waits for
    /// nobody.
    fn next(&self, first: usize, count: usize) -> Option<usize> {
        let is_next = |k: &usize| self.part[*k] == first && !self.is_placed[*k] && self.waits[self.component[*k]] == 0;
        (first..count).rev().find(is_next)
    }

    /// Puts the operators of a component that lie on loops in an order in which each comes after those that it hears
    /// but along feedback edges, the highest first of those whose modulators all have their place; there is one, since
    /// every loop of a graph has a feedback edge. And finds these, by the operators that they leave and then by those
    /// that they enter.
    fn order(&mut self, graph: &Graph, count: usize, own: usize, into: &mut Plan) -> Loop {
        let start = into.members.len();
        loop {
            let waits = |k: usize| {
                let heard = graph.edges_to(k).iter().filter(|edge| edge.from < count);
                let mut heard = heard.filter(|edge| edge.kind == Kind::Modulation);
                heard.any(|edge| self.component[edge.from] == own && !self.is_placed[edge.from])
            };
            let is_next = |k: &usize| self.component[*k] == own && !self.is_placed[*k] && !waits(*k);
            let Some(k) = (own..count).rev().find(is_next) else {
                break;
            };
            self.is_placed[k] = true;
            into.members.push(k);
        }
        let order = Run {
            start,
            len: into.members.len() - start,
        };
        let [closings, sources] = [into.closing.len(), into.sources.len()];
        for from in (own..count).filter(|k| self.component[*k] == own) {
            let before = into.closing.len();
            let left = played(graph, count).enumerate();
            let left = left.filter(|(_, edge)| edge.from == from && edge.kind == Kind::Feedback);
            let closes = left.filter(|(_, edge)| self.component[edge.to] == own);
            // The plan has its edges in the graph's order.
            into.closing.extend(closes.map(|(place, edge)| Closing {
                from,
                to: edge.to,
                edge: place,
            }));
            if into.closing.len() > before {
                into.sources.push(from);
            }
        }
        Loop {
            order,
            closing: Run {
                start: closings,
                len: into.closing.len() - closings,
            },
            sources: Run {
                start: sources,
                len: into.sources.len() - sources,
            },
        }
    }
}
