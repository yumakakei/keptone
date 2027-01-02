// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The loop gain B of operators on loops among them (docs/MATH.md §9.6). M says by how many radians the
//! outputs that the loops feed back move one another at the most, and B is 1 − det(I − M) as long as the
//! largest eigenvalue of M lies below 1, which it does where every leading principal minor of I − M is above
//! 0, and only there. Of numbers it is found by elimination, whose pivots are those minors' quotients; of
//! functions over a stretch of time as power series, each minor with its bound, without a division (§12.11).

use keptone_math::MinMax;
use keptone_math::room::filled;
use keptone_math::series::Series;

/// The loop gains of up to so many outputs: their matrix, and room to work them out.
#[derive(Debug, Clone)]
pub struct LoopGain {
    /// M, row by row: how much the output of a row grows with that of a column.
    matrix: Vec<Series>,
    /// The leading principal minors of I − M, from that of the first row on.
    minors: Vec<Series>,
    /// The terms of a characteristic polynomial, from the highest power on, and those of the next one.
    terms: Vec<Series>,
    next: Vec<Series>,
    /// What a row and a column more make of it.
    border: Vec<Series>,
    /// The column, led on through the rows before, and where the next step leads it.
    ways: Vec<Series>,
    further: Vec<Series>,
    /// Numbers of the matrix.
    numbers: Vec<f64>,
}

impl LoopGain {
    /// Those of so many outputs at the most, none where the memory cannot be had.
    #[must_use]
    pub fn new(count: usize) -> Option<Self> {
        let squared = count.checked_mul(count)?;
        let more = count.checked_add(1)?;
        Some(Self {
            matrix: filled(squared, Series::ZERO)?,
            minors: filled(count, Series::ZERO)?,
            terms: filled(more, Series::ZERO)?,
            next: filled(more, Series::ZERO)?,
            border: filled(more, Series::ZERO)?,
            ways: filled(count, Series::ZERO)?,
            further: filled(count, Series::ZERO)?,
            numbers: filled(squared, 0.0)?,
        })
    }

    /// Of a matrix of so many rows, how much the output of a row grows with that of a column.
    pub fn set(&mut self, count: usize, (row, column): (usize, usize), grown: Series) {
        self.matrix[count * row + column] = grown;
    }

    /// The only one of a matrix of one row, which is B itself.
    #[must_use]
    pub fn first(&self) -> &Series {
        &self.matrix[0]
    }

    /// B of a number for each of the matrix's functions, none where the largest eigenvalue of these numbers is not
    /// below 1.
    ///
    /// Elimination without rows being exchanged: of such a matrix each pivot of I − M is above 0, and no
    /// smaller than what is left of 1 by the loops through its row, so that the steps are stable.
    pub fn of(&mut self, count: usize, number: impl Fn(&Series) -> f64) -> Option<f64> {
        let numbers = &mut self.numbers[..count * count];
        for (place, (own, grown)) in numbers.iter_mut().zip(&self.matrix).enumerate() {
            let one = if place % (count + 1) == 0 { 1.0 } else { 0.0 };
            *own = one - number(grown);
        }
        let mut left = 1.0;
        for pivot in 0..count {
            let over = numbers[count * pivot + pivot];
            if !(over > 0.0 && over < f64::INFINITY) {
                return None;
            }
            left *= over;
            for row in pivot + 1..count {
                let share = numbers[count * row + pivot] / over;
                for column in pivot + 1..count {
                    numbers[count * row + column] -= share * numbers[count * pivot + column];
                }
            }
        }
        (left > 0.0).then_some(1.0 - left)
    }

    /// The leading principal minors of I − M over the stretch, from that of the first row to that of all of them,
    /// which is 1 − B.
    ///
    /// Samuelson's and Berkowitz's way: the characteristic polynomial of the first r rows and columns is that of
    /// the first r − 1 times a triangular matrix whose columns are 1, −m and the −RⱼA^kC for k from 0 on, each
    /// one row further down, of the border that the r-th row R, the r-th column C and the corner m make about
    /// the matrix A before it; and at 1 it is det(I − M) of these rows.
    pub fn minors(&mut self, count: usize) -> &[Series] {
        let Self {
            matrix,
            minors,
            terms,
            next,
            border,
            ways,
            further,
            ..
        } = self;
        let at = |row: usize, column: usize| &matrix[count * row + column];
        terms[0] = Series::still(1.0);
        for last in 0..count {
            border[0] = Series::still(1.0);
            border[1] = at(last, last).scaled(-1.0);
            for (row, way) in ways[..last].iter_mut().enumerate() {
                *way = *at(row, last);
            }
            for (steps, border) in border[2..last + 2].iter_mut().enumerate() {
                let led = |row: usize, ways: &[Series]| {
                    let ways = ways[..last].iter().enumerate();
                    ways.fold(Series::ZERO, |sum, (column, way)| {
                        sum.plus(&product(at(row, column), way))
                    })
                };
                *border = led(last, ways).scaled(-1.0);
                if steps + 2 <= last {
                    for (row, further) in further[..last].iter_mut().enumerate() {
                        *further = led(row, ways);
                    }
                    core::mem::swap(ways, further);
                }
            }
            for (power, next) in next[..last + 2].iter_mut().enumerate() {
                let before = terms[..=last.min(power)].iter().enumerate();
                *next = before.fold(Series::ZERO, |sum, (of, term)| {
                    sum.plus(&product(&border[power - of], term))
                });
            }
            core::mem::swap(terms, next);
            minors[last] = terms[..last + 2].iter().fold(Series::ZERO, |sum, term| sum.plus(term));
        }
        &minors[..count]
    }
}

/// The product of two functions, many of which are 0 where no edge joins two operators.
fn product(a: &Series, b: &Series) -> Series {
    if *a == Series::ZERO || *b == Series::ZERO {
        Series::ZERO
    } else {
        a.times(b)
    }
}

/// The least that a function of no negative value is over its stretch, as far as its terms tell, and the most.
#[must_use]
pub fn range(grown: &Series) -> [f64; 2] {
    [(grown.middle() - grown.around()).at_least(0.0), grown.largest(1.0)]
}

#[cfg(test)]
mod tests {
    use keptone_math::MinMax;
    use keptone_math::series::Series;
    use keptone_math::{exp2, log2};

    use super::{LoopGain, range};

    /// u = 2⁻⁵³.
    const U: f64 = f64::EPSILON / 2.0;

    /// The outputs of a `SplitMix64` generator.
    struct Random(u64);

    impl Random {
        fn unit(&mut self) -> f64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            f64::from(u32::try_from((z ^ (z >> 31)) >> 32).expect("32 bits")) / 4_294_967_296.0
        }

        fn between(&mut self, low: f64, high: f64) -> f64 {
            self.unit().mul_add(high - low, low)
        }
    }

    /// A random matrix of functions none of which is negative, some of them 0: how much outputs grow with one another
    /// along ways of several operators, whose gains move.
    fn drawn(random: &mut Random, count: usize) -> Vec<Series> {
        let most = 1.5 / (1.0 + 0.3 * f64::from(u32::try_from(count).expect("a few")));
        (0..count * count)
            .map(|_| {
                if random.unit() < 0.3 {
                    return Series::ZERO;
                }
                let size = most * exp2(random.between(-4.0, 1.0));
                let gain = Series::power(size, random.between(-1.0, 1.0));
                let factor = Series::line(1.0, random.between(-0.5, 0.5));
                gain.times(&factor)
            })
            .collect()
    }

    /// The gains of a matrix.
    fn of(matrix: &[Series], count: usize) -> LoopGain {
        let mut loops = LoopGain::new(6).expect("room");
        for (place, grown) in matrix.iter().enumerate() {
            loops.set(count, (place / count, place % count), *grown);
        }
        loops
    }

    /// A determinant by rows, as the sum over every choice of a column for each.
    fn determinant(rows: &[Vec<f64>]) -> f64 {
        let [first, rest @ ..] = rows else {
            return 1.0;
        };
        let minor = |column: usize| -> Vec<Vec<f64>> {
            let without = |row: &Vec<f64>| {
                row.iter()
                    .enumerate()
                    .filter(|(k, _)| *k != column)
                    .map(|(_, x)| *x)
                    .collect()
            };
            rest.iter().map(without).collect()
        };
        let signed = first.iter().enumerate();
        signed
            .map(|(column, x)| if column % 2 == 0 { 1.0 } else { -1.0 } * x * determinant(&minor(column)))
            .sum()
    }

    /// The largest eigenvalue of a matrix of no negative entry: by how much it makes a vector grow, which its powers
    /// bring nearer and nearer to an eigenvector, each time a little of the vector kept so that none of them
    /// goes round.
    fn eigenvalue(matrix: &[f64], count: usize) -> f64 {
        let (mut vector, mut grown) = (vec![1.0; count], 0.0);
        for _ in 0..2000 {
            let rows = matrix.chunks(count).zip(&vector);
            let moved: Vec<f64> = rows
                .map(|(row, own)| row.iter().zip(&vector).map(|(a, b)| a * b).sum::<f64>() + 0.1 * own)
                .collect();
            grown = moved.iter().fold(0.0, |most: f64, x| most.at_least(*x));
            vector = moved.iter().map(|x| x / grown).collect();
        }
        grown - 0.1
    }

    /// Each leading principal minor of I − M, as a function over the stretch, is the determinant of its numbers at every
    /// place, within the roundings of sums of as many products and what the series says that it leaves out.
    #[test]
    fn minors_are_determinants_at_every_place() {
        let mut random = Random(0x6d69_6e6f_7273);
        let mut worst = 0.0_f64;
        for case in 0..300 {
            let count = 1 + case % 6;
            let matrix = drawn(&mut random, count);
            let mut loops = of(&matrix, count);
            let minors = loops.minors(count).to_vec();
            assert_eq!(minors.len(), count);
            for s in [-1.0, -0.6, 0.0, 0.37, 1.0] {
                let less =
                    |row: usize, column: usize| f64::from(u8::from(row == column)) - matrix[count * row + column].at(s);
                for (last, minor) in minors.iter().enumerate() {
                    let rows: Vec<Vec<f64>> = (0..=last)
                        .map(|row| (0..=last).map(|column| less(row, column)).collect())
                        .collect();
                    let sizes = rows.iter().map(|row| row.iter().map(|x| x.abs()).sum::<f64>());
                    let bound = 64.0 * U * sizes.fold(1.0, |bound, size| bound * (1.0 + size));
                    let error = (minor.at(s) - determinant(&rows)).abs();
                    assert!(
                        error <= bound + minor.rest(),
                        "case {case}, {last} at {s}: {error:e} beyond {bound:e}"
                    );
                    worst = worst.at_least(error / bound);
                }
            }
        }
        println!("the worst error {worst:.3} of its bound");
    }

    /// B is there where the largest eigenvalue lies below 1 and nowhere else, as 1 − det(I − M); it is above 0 and below 1,
    /// and no entry grows without it; by the least and the most of functions it holds them all.
    #[test]
    fn a_loop_gain_is_there_where_the_largest_eigenvalue_is_below_1() {
        let mut random = Random(0x6761_696e);
        let (mut below, mut above) = (0, 0);
        for case in 0..600 {
            let count = 1 + case % 6;
            let matrix = drawn(&mut random, count);
            let mut loops = of(&matrix, count);
            let numbers: Vec<f64> = matrix.iter().map(|grown| grown.at(0.2)).collect();
            let largest = eigenvalue(&numbers, count);
            let gain = loops.of(count, |grown| grown.at(0.2));
            if (largest - 1.0).abs() > 1e-6 {
                assert_eq!(gain.is_some(), largest < 1.0, "case {case}: {gain:?} at {largest}");
            }
            let Some(gain) = gain else {
                above += 1;
                continue;
            };
            below += 1;
            let rows: Vec<Vec<f64>> = (0..count)
                .map(|row| {
                    (0..count)
                        .map(|k| f64::from(u8::from(row == k)) - numbers[count * row + k])
                        .collect()
                })
                .collect();
            assert!((gain - (1.0 - determinant(&rows))).abs() <= 1e-14, "case {case}");
            assert!((0.0..1.0).contains(&gain));
            let most = loops.of(count, |grown| range(grown)[1]);
            let least = loops.of(count, |grown| range(grown)[0]);
            assert!(least.is_some_and(|least| least <= gain * (1.0 + 1e-12)));
            assert!(most.is_none_or(|most| most >= gain * (1.0 - 1e-12)));
            let mut raised = matrix.clone();
            let own = &mut raised[case % (count * count)];
            *own = own.raised(0.01);
            let more = of(&raised, count).of(count, |grown| grown.at(0.2));
            assert!(more.is_none_or(|more| more >= gain), "case {case}");
        }
        assert!(below > 100 && above > 100, "{below}, {above}");
    }

    /// What the share that is heard at once leaves (MATH §9.6): with 1 − w = min(1, (1 − B)/(1 − β₀)) of every entry
    /// of M, det(I − (1 − w)M) is no less than 1 − β₀ from an onset β₀ of 1 − 1/e on, and below that no less than
    /// 2^(−log₂ e/(e(1 − β₀))).
    #[test]
    fn what_is_heard_at_once_stays_away_from_a_gain_of_1() {
        let mut random = Random(0x006f_6e73_6574);
        let e = core::f64::consts::E;
        for onset in [0.9, 0.7, 0.632_12, 0.4, 0.0] {
            let least = if onset >= 1.0 - 1.0 / e {
                1.0 - onset
            } else {
                exp2(-core::f64::consts::LOG2_E / (e * (1.0 - onset)))
            };
            let (mut closest, mut seen) = (f64::INFINITY, 0);
            for case in 0..2000 {
                let count = 1 + case % 6;
                let matrix = drawn(&mut random, count);
                let mut loops = of(&matrix, count);
                // As near to the onset and to 1 as anywhere.
                let size = random.between(0.2, 3.0);
                let Some(gain) = loops.of(count, |grown| size * grown.at(0.0)) else {
                    continue;
                };
                let share = ((1.0 - gain) / (1.0 - onset)).at_most(1.0);
                let heard = loops.of(count, |grown| share * size * grown.at(0.0));
                let left = 1.0 - heard.expect("a smaller one");
                assert!(
                    left >= least * (1.0 - 1e-9),
                    "{onset}, case {case}: {left} below {least}"
                );
                closest = closest.at_most(left / least);
                seen += 1;
            }
            println!(
                "onset {onset}: {closest:.4} times the least, of {seen}, {:.2} octaves",
                log2(closest)
            );
            assert!(seen > 500);
        }
    }
}
