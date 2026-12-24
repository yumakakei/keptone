// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The gains of the output (docs/MATH.md §14): `output.gain` and each part's volume and
//! expression, which a change moves in a straight line, and the host samples of them that the
//! output has yet to take, since a host sample of the output stands for an instant of the
//! input Nₗₐₜ samples before it (§10.5).

use std::collections::VecDeque;

use crate::binary64::{count_f64, finite};

/// The line by which a number goes from a host sample on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
    /// The host sample at which it starts.
    start: u64,
    /// The number there.
    from: f64,
    /// The number that it goes to.
    to: f64,
}

/// A number of the output's over the host's samples, which its changes move in lines.
#[derive(Debug)]
pub(super) struct Lines {
    /// The length of a line in host samples.
    length: f64,
    /// The lines from the one at the output's instant on, each up to the start of the next,
    /// one at the least.
    lines: VecDeque<Line>,
}

impl Clone for Lines {
    /// A copy with the room that it has.
    fn clone(&self) -> Self {
        let mut lines = VecDeque::with_capacity(self.lines.capacity());
        lines.extend(&self.lines);
        Self {
            length: self.length,
            lines,
        }
    }
}

impl Lines {
    /// A number that holds still, with room for a line at each of so many host samples after
    /// the output's instant; none where the memory cannot be had.
    pub(super) fn new(number: f64, length: f64, latency: u64) -> Option<Self> {
        let mut lines = VecDeque::new();
        lines
            .try_reserve_exact(usize::try_from(latency).ok()?.checked_add(2)?)
            .ok()?;
        lines.push_back(Line {
            start: 0,
            from: number,
            to: number,
        });
        Some(Self { length, lines })
    }

    /// Takes the number that it was last moved to from the first sample on.
    pub(super) fn reset(&mut self) {
        let to = self.lines.back().map_or(0.0, |line| line.to);
        self.rest(to);
    }

    /// Takes a number from the first sample on.
    pub(super) fn rest(&mut self, number: f64) {
        self.lines.clear();
        self.lines.push_back(Line {
            start: 0,
            from: number,
            to: number,
        });
    }

    /// A line's number at a host sample at or after its start, (1 − r)·g₀ + r·g₁ with r the
    /// share of its length that has gone: within u(|g₀| + |g₁| + |g|)·3/2 of it, r rounding
    /// within u of itself, 1 − r within u/2, each product once and the sum once.
    fn along(&self, line: Line, sample: u64) -> f64 {
        let gone = count_f64(sample.saturating_sub(line.start));
        if gone >= self.length {
            return line.to;
        }
        let share = gone / self.length;
        finite((1.0 - share).mul_add(line.from, share * line.to))
    }

    /// Moves it from where it is at a host sample to another number. Of two changes at one
    /// sample the later alone stands.
    pub(super) fn set(&mut self, sample: u64, number: f64) {
        let Some(&last) = self.lines.back() else {
            return;
        };
        let line = Line {
            start: sample,
            from: self.along(last, sample),
            to: number,
        };
        if last.start == sample
            && let Some(last) = self.lines.back_mut()
        {
            *last = Line {
                from: last.from,
                ..line
            };
        } else {
            self.lines.push_back(line);
        }
    }

    /// The number at a host sample, the output's instant, and no sample before it from there
    /// on.
    pub(super) fn at(&mut self, sample: u64) -> f64 {
        while self.lines.get(1).is_some_and(|next| next.start <= sample) {
            self.lines.pop_front();
        }
        self.lines.front().map_or(0.0, |&line| self.along(line, sample))
    }
}

/// A part's volume and expression, the positions of MIDI's controllers 7 and 11 or of the
/// host's parameters in their place, which scale its sum by (V·E)² (docs/MATH.md §14).
#[derive(Debug, Clone)]
pub(super) struct Level {
    /// V.
    pub(super) volume: Lines,
    /// E.
    pub(super) expression: Lines,
}

impl Level {
    /// Both at 1, as they rest, with the lines of [`Lines::new`].
    pub(super) fn new(length: f64, latency: u64) -> Option<Self> {
        Some(Self {
            volume: Lines::new(1.0, length, latency)?,
            expression: Lines::new(1.0, length, latency)?,
        })
    }

    /// Takes both back to 1.
    pub(super) fn reset(&mut self) {
        let Self { volume, expression } = self;
        volume.rest(1.0);
        expression.rest(1.0);
    }

    /// The factor at a host sample, as [`Lines::at`] takes each.
    pub(super) fn at(&mut self, sample: u64) -> f64 {
        let product = finite(self.volume.at(sample) * self.expression.at(sample));
        finite(product * product)
    }
}

#[cfg(test)]
mod tests {
    use super::Lines;

    #[test]
    fn a_sample_takes_the_line_that_reaches_it_however_many_none_took() {
        // An engine that rests asks for no sample's.
        let mut gain = Lines::new(1.0, 2.0, 4).expect("room for the lines");
        for (sample, to) in (10..14).zip([2.0, 3.0, 4.0, 5.0]) {
            gain.set(sample, to);
        }
        // At 14 the last line, from 13 on, has gone half its way from where the one before it was.
        assert_eq!(gain.clone().at(100).to_bits(), 5.0_f64.to_bits());
        let from = [2.0, 3.0, 4.0].into_iter().fold(1.0, |from, to| 0.5 * from + 0.5 * to);
        assert_eq!(gain.at(14).to_bits(), (0.5 * from + 2.5_f64).to_bits());
    }
}
