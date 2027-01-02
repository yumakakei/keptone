// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A stretch of time over which a voice's laws are worked out as power series (docs/MATH.md
//! §11.3, §12.10), and what a law of the instrument is made of there: lines between whole steps
//! (§0.6) and limits (§0.7).
//!
//! Such a law is one form as long as what it is taken of stays between two whole steps or on one
//! side of a limit. Each of them takes the form that holds just after the stretch's start, and
//! asks for a shorter stretch where the series that it is taken of leaves that form's cell before
//! the end; so that a law is written here as MATH has it, whatever of it moves.

use keptone_math::MinMax;
use keptone_math::series::Series;

use crate::control::Limited;
use crate::positions::Way;
use crate::time::Quantum;

/// How far from a stretch's start a cell of a law is chosen, 2⁻³⁰ samples: a corner of a
/// continuous law nearer than that, as one that the last stretch ended at and that rounds to
/// either side of its end, is passed over.
const AHEAD: f64 = 1.0 / 1_073_741_824.0;

/// The length up to which a stretch is taken whatever its laws do in it, by their values about
/// its middle: 2⁻⁴⁵ samples.
const LEAST: f64 = 1.0 / 35_184_372_088_832.0;

/// Why a stretch is taken shorter.
#[derive(Debug, Clone, Copy)]
pub(super) enum Shorter {
    /// One of its laws changes its form at a place before its end.
    To(f64),
    /// One of its laws makes no series that is near enough to it over so long a time.
    Half,
    /// Binary64 does not hold what one of its laws gives, however short it is.
    Never,
}

/// A stretch on its way: where it starts and ends in its quantum.
#[derive(Debug, Clone, Copy)]
pub(super) struct Span {
    pub quantum: Quantum,
    pub start: f64,
    pub end: f64,
}

impl Span {
    /// Half its length.
    pub fn half(&self) -> f64 {
        (self.end - self.start) / 2.0
    }

    /// Whether it is so short that its laws' cells are chosen by its middle and kept.
    pub fn is_brief(&self) -> bool {
        self.end - self.start <= 2.0 * AHEAD
    }

    /// Whether it is so short that it is taken whatever its laws do.
    pub fn is_least(&self) -> bool {
        self.end - self.start <= LEAST
    }

    /// Where in it the cell of a law is chosen, in s.
    pub fn chosen(&self) -> f64 {
        if self.is_brief() {
            0.0
        } else {
            AHEAD / self.half() - 1.0
        }
    }

    /// A series of a brief stretch where a longer one's cells are chosen, along its slope.
    pub fn soon(&self, x: &Series) -> f64 {
        x.slope_at(0.0).mul_add(AHEAD / self.half() - 1.0, x.middle())
    }

    /// Asks for it to end at so much of s, where that is nearer than its end.
    pub fn before_end(&self, s: f64) -> Result<(), Shorter> {
        let place = Quantum::nearest((1.0 + s).mul_add(self.half(), self.start));
        if place < self.end {
            Err(Shorter::To(place))
        } else {
            Ok(())
        }
    }

    /// A line in time over it, by its value and its slope a sample at its start: its value in the middle and how far it
    /// goes from there to the end.
    pub fn middled(&self, (value, slope): (f64, f64)) -> [f64; 2] {
        let half = self.half();
        [slope.mul_add(half, value), slope * half]
    }

    /// The same as a series.
    pub fn line(&self, line: (f64, f64)) -> Series {
        let [middle, moved] = self.middled(line);
        Series::line(middle, moved)
    }

    /// A way over it, as the side of its end on which the middle lies has it.
    pub fn way(&self, way: &Way) -> Series {
        self.line(way.course(self.quantum.at(self.start), self.half()))
    }

    /// Asks for a shorter one where a series, or what it may leave out, is larger than a number
    /// somewhere on it, and gives it up where it is so at the middle or over the least stretch.
    pub fn holds(&self, x: &Series, most: f64) -> Result<(), Shorter> {
        if x.largest(1.0) <= most {
            Ok(())
        } else if x.middle().abs() <= most && !self.is_least() {
            Err(Shorter::Half)
        } else {
            Err(Shorter::Never)
        }
    }

    /// Has it end where a series leaves what lies between two numbers.
    fn keep(&self, x: &Series, low: f64, high: f64) -> Result<(), Shorter> {
        if x.holds() || self.is_brief() {
            return Ok(());
        }
        x.leaves(low, high, self.chosen())
            .map_or(Ok(()), |s| self.before_end(s))
    }

    /// Whether a series lies below a number, or comes down from it: as it does just after the
    /// start and up to where that changes.
    pub fn is_below(&self, x: &Series, bound: f64) -> Result<bool, Shorter> {
        // One that stays on its side asks for nothing.
        let (middle, around) = (x.middle(), x.around());
        if middle + around < bound {
            return Ok(true);
        } else if middle - around > bound {
            return Ok(false);
        }
        let chosen = self.chosen();
        let there = x.at(chosen);
        let below = there < bound || (there <= bound && x.slope_at(chosen) < 0.0);
        if below {
            self.keep(x, f64::NEG_INFINITY, bound)?;
        } else {
            self.keep(x, bound, f64::INFINITY)?;
        }
        Ok(below)
    }

    /// The whole number at a series or below it, and how far above that it lies, 0 to 1, up to
    /// where it comes to the next.
    pub fn cell(&self, x: &Series) -> Result<(f64, Series), Shorter> {
        // One that stays between two whole numbers, or on one, asks for nothing.
        let (middle, around) = (x.middle(), x.around());
        let whole = (middle - around).floor();
        if x.holds() || (whole < middle - around && middle + around < whole + 1.0) {
            return Ok((whole, x.raised(-whole)));
        }
        let chosen = self.chosen();
        let there = x.at(chosen);
        let mut whole = there.floor();
        if there <= whole && x.slope_at(chosen) < 0.0 {
            whole -= 1.0;
        }
        self.keep(x, whole, whole + 1.0)?;
        Ok((whole, x.raised(-whole)))
    }

    /// Has it end where the first of some numbers comes to a whole one, each of which would have it
    /// end there by itself.
    pub fn before_steps<'x>(&self, numbers: impl IntoIterator<Item = &'x Series>) -> Result<(), Shorter> {
        let first = numbers
            .into_iter()
            .fold(self.end, |first, number| match self.cell(number) {
                Err(Shorter::To(place)) => first.at_most(place),
                _ => first,
            });
        if first < self.end {
            Err(Shorter::To(first))
        } else {
            Ok(())
        }
    }

    /// A law of whole steps between them, in lines (MATH §0.6), the law itself a series.
    pub fn between(&self, x: &Series, mut law: impl FnMut(f64) -> Result<Series, Shorter>) -> Result<Series, Shorter> {
        let (whole, part) = self.cell(x)?;
        let below = law(whole)?;
        if part.holds() && part.middle() == 0.0 {
            return Ok(below);
        }
        let above = law(whole + 1.0)?;
        Ok(below.plus(&above.less(&below).times(&part)))
    }

    /// The same of a law whose steps are numbers.
    pub fn steps(&self, x: &Series, law: impl Fn(f64) -> f64) -> Result<Series, Shorter> {
        let (whole, part) = self.cell(x)?;
        let below = law(whole);
        if part.holds() && part.middle() == 0.0 {
            return Ok(Series::still(below));
        }
        Ok(part.scaled(law(whole + 1.0) - below).raised(below))
    }

    /// A series where it lies between two numbers, and the nearer of them elsewhere.
    pub fn held(&self, x: &Series, low: f64, high: f64) -> Result<Series, Shorter> {
        Ok(if self.is_below(x, low)? {
            Series::still(low)
        } else if self.is_below(x, high)? {
            *x
        } else {
            Series::still(high)
        })
    }

    /// A law of a parameter on its scale's ends and between them, and what the law as written adds
    /// to that beyond them (MATH §0.7).
    pub fn twice(
        &self,
        x: &Series,
        (low, high): (f64, f64),
        law: impl Fn(&Series) -> Result<Series, Shorter>,
    ) -> Result<Twice, Shorter> {
        let nearer = self.held(x, low, high)?;
        let on_scale = law(&nearer)?;
        let beyond = if nearer == *x {
            Series::ZERO
        } else {
            law(x)?.less(&on_scale)
        };
        Ok(Twice { on_scale, beyond })
    }

    /// A limit at most a bound (MATH §0.7): the instrument's value held at it, and what lies
    /// beyond the scales passing it.
    pub fn at_most(&self, x: &Twice, bound: f64) -> Result<Twice, Shorter> {
        let within = self.is_below(&x.on_scale, bound)?;
        Ok(if within { *x } else { x.held_at(bound) })
    }

    /// A limit at least a bound, likewise.
    pub fn at_least(&self, x: &Twice, bound: f64) -> Result<Twice, Shorter> {
        let below = self.is_below(&x.on_scale, bound)?;
        Ok(if below { x.held_at(bound) } else { *x })
    }
}

/// A law's value over a stretch in the two evaluations of MATH §0.7: the instrument's, with each
/// parameter beyond its scale at the scale's nearer end, and what the parameters as they are add
/// to it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Twice {
    pub on_scale: Series,
    pub beyond: Series,
}

impl Twice {
    /// 0.
    pub const ZERO: Self = Self {
        on_scale: Series::ZERO,
        beyond: Series::ZERO,
    };

    /// One that holds still.
    pub fn still(value: Limited) -> Self {
        Self {
            on_scale: Series::still(value.on_scale),
            beyond: Series::still(value.value - value.on_scale),
        }
    }

    /// Its value, the first evaluation's.
    pub fn value(&self) -> Series {
        self.on_scale.plus(&self.beyond)
    }

    /// It and another.
    pub fn plus(&self, other: &Self) -> Self {
        Self {
            on_scale: self.on_scale.plus(&other.on_scale),
            beyond: self.beyond.plus(&other.beyond),
        }
    }

    /// It less another.
    pub fn less(&self, other: &Self) -> Self {
        Self {
            on_scale: self.on_scale.less(&other.on_scale),
            beyond: self.beyond.less(&other.beyond),
        }
    }

    /// It times what moves the same in both.
    pub fn times(&self, factor: &Series) -> Self {
        Self {
            on_scale: self.on_scale.times(factor),
            beyond: self.beyond.times(factor),
        }
    }

    /// It times a number.
    pub fn scaled(&self, by: f64) -> Self {
        Self {
            on_scale: self.on_scale.scaled(by),
            beyond: self.beyond.scaled(by),
        }
    }

    /// It with the instrument's value at a bound.
    const fn held_at(&self, bound: f64) -> Self {
        Self {
            on_scale: Series::still(bound),
            beyond: self.beyond,
        }
    }
}

#[cfg(test)]
mod tests {
    use keptone_math::MinMax;
    use keptone_math::series::Series;

    use super::{LEAST, Shorter, Span};
    use crate::time::Quantum;

    /// A line that goes along a whole number, no further from it than it rounds by, or toward it so
    /// slowly that it takes longer than the quantum, is taken over the quantum in a few stretches,
    /// and so is one of two terms whose slope is 0.
    #[test]
    fn a_line_along_a_step_is_taken_as_it_goes() {
        let whole = [0.0, 1.0, 5.0, 62.0, 1e6];
        let near = whole.into_iter().flat_map(|whole: f64| {
            let apart = f64::EPSILON * whole.at_least(1.0);
            (-3_i32..=3).map(move |ulps| (whole, f64::from(ulps).mul_add(apart, whole)))
        });
        let slopes = [0.0, 1e-19, -1e-19, 1e-17, -1e-17, 3e-16, -3e-16, 1e-13, -1e-13];
        for ((whole, near), slope) in near.flat_map(|line| slopes.map(|slope: f64| (line, slope))) {
            for by_bound in [true, false] {
                let law = |span: &Span, x: &Series| {
                    if by_bound {
                        span.is_below(x, whole).map(|_| ())
                    } else {
                        span.cell(x).map(|_| ())
                    }
                };
                let (mut start, mut stretches) = (0.0, 0);
                while start < Quantum::END {
                    let mut span = Span {
                        quantum: Quantum::of(0),
                        start,
                        end: Quantum::END,
                    };
                    stretches += 1;
                    assert!(stretches < 20, "{near} by {slope}: at {start}");
                    // A line's own slope less another's.
                    let x = |span: &Span| {
                        let steeper = span.line((slope.mul_add(start, near), slope + 1.0));
                        steeper.less(&span.line((0.0, 1.0)))
                    };
                    while let Err(Shorter::To(end)) = law(&span, &x(&span)) {
                        span.end = end;
                    }
                    start = span.end;
                }
            }
        }
    }

    /// A law whose series says nothing of it, or says too much at the stretch's ends alone, is
    /// tried over a shorter stretch, and given up where binary64 does not hold it at the middle or
    /// over the least stretch.
    #[test]
    fn a_stretch_is_tried_shorter_before_a_law_is_given_up() {
        let over = |length: f64| Span {
            quantum: Quantum::of(0),
            start: 0.0,
            end: length,
        };
        let unknown = Series::line(1.0, 2000.0).exp2();
        assert_eq!(unknown.rest(), f64::INFINITY);
        let (long, least) = (over(4.0), over(LEAST));
        assert!(long.holds(&Series::line(3.0, 1.0), 4.0).is_ok());
        for steep in [unknown, Series::line(3.0, 1.5)] {
            assert!(matches!(long.holds(&steep, 4.0), Err(Shorter::Half)));
            assert!(matches!(least.holds(&steep, 4.0), Err(Shorter::Never)));
        }
        for high in [Series::still(5.0), Series::still(f64::NAN), Series::line(5.0, 1.0)] {
            assert!(matches!(long.holds(&high, 4.0), Err(Shorter::Never)));
        }
    }

    /// A number that lies on a whole step, or on a limit, and moves too slowly to leave it before
    /// the place at which a stretch's cells are chosen lies on the side to which it goes.
    #[test]
    fn a_number_on_a_step_or_a_limit_lies_on_the_side_to_which_it_goes() {
        let span = Span {
            quantum: Quantum::of(3),
            start: 2.5,
            end: 9.0,
        };
        for slope in [1e-20, 1e-200] {
            for step in [-2.0, 0.0, 3.0] {
                let (up, down) = (span.line((step, slope)), span.line((step, -slope)));
                assert!(!span.is_below(&up, step).expect("a side"), "{step} and {slope:e}");
                assert!(span.is_below(&down, step).expect("a side"), "{step} and -{slope:e}");
                let (whole, part) = span.cell(&up).expect("a cell");
                assert_eq!((whole, part.middle().round()), (step, 0.0));
                let (whole, part) = span.cell(&down).expect("a cell");
                assert_eq!((whole, part.middle().round()), (step - 1.0, 1.0));
            }
        }
        // One that holds still there lies on the step and not below the limit.
        assert!(!span.is_below(&Series::still(3.0), 3.0).expect("a side"));
        assert_eq!(span.cell(&Series::still(3.0)).expect("a cell").0, 3.0);
    }
}
