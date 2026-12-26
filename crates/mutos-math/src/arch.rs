// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of MUTOS. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The kernels in assembly of the functions of signals (docs/DESIGN.md §7), and what calls them, which is the same on every
//! processor. The naked functions stand in a folder for each architecture. Where a set of instructions has none, the
//! portable forms serve ([`crate::slices`]).
//!
//! Every kernel is a leaf that calls nothing, moves no stack pointer and changes no register that its calling convention
//! keeps. It takes its constants and its working memory from its caller.

use std::mem::MaybeUninit;

use crate::level::Level;
use crate::numbers::NUMBERS;

#[cfg(all(target_arch = "aarch64", target_endian = "little"))]
#[path = "aarch64/mod.rs"]
mod machine;
#[cfg(not(any(all(target_arch = "aarch64", target_endian = "little"), target_arch = "x86_64")))]
#[path = "other/mod.rs"]
mod machine;
#[cfg(target_arch = "x86_64")]
#[path = "x86_64/mod.rs"]
mod machine;

use machine::{Both, Kernel, kernels, run, run_both};

/// What a kernel keeps of a batch from one pass to the next, six rows of eight vectors of 512 bits, and behind them what it
/// puts away of its caller's.
#[repr(C, align(64))]
pub struct Scratch(MaybeUninit<[u64; 6 * 64 + 8]>);

impl Scratch {
    /// Memory of any content, as a kernel reads only what it has written.
    fn new() -> Self {
        Self(MaybeUninit::uninit())
    }
}

/// Kernels on vectors of a kind: how many numbers a vector has, a power of 2, how many a batch, the kernels on narrower
/// vectors, if there are any, and a kernel for each function.
#[derive(Debug)]
pub struct Kernels {
    lanes: usize,
    batch: usize,
    narrower: Option<&'static Kernels>,
    pub exp2: Kernel,
    pub exp: Kernel,
    pub db_to_gain: Kernel,
    pub exp2m1: Kernel,
    pub log2: Kernel,
    pub gain_to_db: Kernel,
    pub log2p1: Kernel,
    pub sin2pi: Kernel,
    pub cos2pi: Kernel,
    pub tanpi: Kernel,
    pub tanh: Kernel,
    pub ln_cosh: Kernel,
    sin_cos_2pi: Both,
}

impl Kernels {
    /// Those of a level for so many numbers, if it has some.
    pub fn of(level: Level, count: usize) -> Option<&'static Self> {
        kernels(level.set(), count)
    }

    /// How many of so many numbers whole vectors take: by the bits of the count, as a division would take the time of some of
    /// a short slice's numbers.
    #[inline]
    fn whole(&self, count: usize) -> usize {
        count & self.lanes.wrapping_neg()
    }

    /// The values by the kernel that `which` names, as far as whole vectors go, and the others by that on narrower vectors
    /// and then by the function of one number, which also takes a batch in which the kernel found a number that it does not
    /// take.
    pub fn run(&self, which: impl Fn(&Self) -> Kernel + Copy, values: &mut [f64], one: impl Fn(f64) -> f64 + Copy) {
        let kernel = which(self);
        let (mut whole, rest) = values.split_at_mut(self.whole(values.len()));
        let mut scratch = Scratch::new();
        while !whole.is_empty() {
            let bytes = size_of_val(whole);
            // SAFETY: the kernel is one of a level that this processor has, as who holds a level knows; it reads and writes
            // these values, whole vectors of them, and the scratch.
            let left = unsafe { run(kernel, whole.as_mut_ptr(), bytes, &raw const NUMBERS, &raw mut scratch) };
            if left == 0 {
                break;
            }
            let left = left / size_of::<f64>();
            let from = whole.len() - left;
            let (batch, after) = whole[from..].split_at_mut(self.batch.min(left));
            for value in batch {
                *value = one(*value);
            }
            whole = after;
        }
        if rest.is_empty() {
            return;
        }
        if let Some(narrower) = self.narrower {
            narrower.run(which, rest, one);
        } else {
            for value in rest {
                *value = one(*value);
            }
        }
    }

    /// The sines and the cosines of phases, of which there are as many of each: the kernel takes every number.
    pub fn both(&self, turns: &[f64], sines: &mut [f64], cosines: &mut [f64]) {
        assert!(
            sines.len() == turns.len() && cosines.len() == turns.len(),
            "as many sines and cosines as phases"
        );
        let whole = self.whole(turns.len());
        if whole > 0 {
            let mut scratch = Scratch::new();
            let bytes = whole * size_of::<f64>();
            let results = [sines.as_mut_ptr(), cosines.as_mut_ptr()];
            let (numbers, scratch) = (&raw const NUMBERS, &raw mut scratch);
            // SAFETY: as in `run`; the kernel reads so many bytes of the phases, and writes as many of the sines and of the
            // cosines, of which there are no fewer.
            unsafe { run_both(self.sin_cos_2pi, turns.as_ptr(), bytes, numbers, scratch, results) };
        }
        if whole == turns.len() {
            return;
        }
        let (turns, sines, cosines) = (&turns[whole..], &mut sines[whole..], &mut cosines[whole..]);
        if let Some(narrower) = self.narrower {
            narrower.both(turns, sines, cosines);
        } else {
            for ((&x, sine), cosine) in turns.iter().zip(sines).zip(cosines) {
                (*sine, *cosine) = crate::sin_cos_2pi(x);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Kernels;
    use crate::level::Level;
    use crate::slices;

    /// Every function of a slice, with the function of one number, and numbers that their kernels take and do not.
    type Function = (fn(Level, &mut [f64]), fn(f64) -> f64);
    const FUNCTIONS: [Function; 12] = [
        (slices::exp2, crate::exp2),
        (slices::exp, crate::exp),
        (slices::db_to_gain, crate::db_to_gain),
        (slices::exp2m1, crate::exp2m1),
        (slices::log2, crate::log2),
        (slices::gain_to_db, crate::gain_to_db),
        (slices::log2p1, crate::log2p1),
        (slices::sin2pi, crate::sin2pi),
        (slices::cos2pi, crate::cos2pi),
        (slices::tanpi, crate::tanpi),
        (slices::tanh, crate::tanh),
        (slices::ln_cosh, crate::ln_cosh),
    ];

    /// A number that the memory around the values keeps.
    const MARK: f64 = 1234.5;

    /// Whether two results are the same but for a few units in the last place.
    fn near(a: f64, b: f64) -> bool {
        a.is_nan() && b.is_nan() || a.to_bits() == b.to_bits() || (a - b).abs() <= 4.0 * f64::EPSILON * b.abs()
    }

    /// The kernels take as much of a slice as whole vectors can, whose results would be as good without them, but late.
    #[test]
    fn whole_vectors_take_all_that_they_can() {
        for level in Level::available() {
            for count in 0..100 {
                let mut lists: Vec<&Kernels> = Kernels::of(level, count).into_iter().collect();
                while let Some(narrower) = lists.last().and_then(|kernels| kernels.narrower) {
                    lists.push(narrower);
                }
                for kernels in lists {
                    assert_eq!(
                        kernels.whole(count),
                        count - count % kernels.lanes,
                        "of {count} numbers"
                    );
                }
            }
        }
    }

    /// The kernels run as the unit tests have them run, with a look at the registers that they have to give back
    /// (`run_checked.rs`): over slices of every length up to some batches, at every place in a cache line, with numbers at
    /// some places that the kernels leave to the functions of one.
    #[test]
    fn kernels_keep_what_is_not_theirs() {
        for level in Level::available() {
            let Some(kernels) = Kernels::of(level, usize::MAX) else {
                continue;
            };
            for length in 0..=3 * kernels.batch + 5 {
                for special in [None, Some(length / 3)] {
                    let start = 8 + length % 8;
                    let x: Vec<f64> = (0..length)
                        .map(|i| {
                            if Some(i) == special {
                                f64::INFINITY
                            } else {
                                0.01 + 0.013 * f64::from(u8::try_from(i % 250).unwrap_or(0))
                            }
                        })
                        .collect();
                    let place = |numbers: &[f64]| {
                        let mut memory = vec![MARK; length + 24];
                        memory[start..][..length].copy_from_slice(numbers);
                        memory
                    };
                    let marks = |memory: &[f64]| {
                        memory[..start]
                            .iter()
                            .chain(&memory[start + length..])
                            .all(|x| x.to_bits() == MARK.to_bits())
                    };
                    for (index, (slice, one)) in FUNCTIONS.into_iter().enumerate() {
                        let mut memory = place(&x);
                        slice(level, &mut memory[start..][..length]);
                        assert!(
                            marks(&memory),
                            "function {index} at {} over {length} numbers writes beside them",
                            level.name()
                        );
                        for (&x, &y) in x.iter().zip(&memory[start..]) {
                            assert!(near(y, one(x)), "function {index} at {}: {y} at {x}", level.name());
                        }
                    }
                    let turns = place(&x);
                    let [mut sines, mut cosines] = [vec![MARK; length + 24], vec![MARK; length + 24]];
                    slices::sin_cos_2pi(
                        level,
                        &turns[start..][..length],
                        &mut sines[start..][..length],
                        &mut cosines[start..][..length],
                    );
                    assert!(
                        marks(&sines) && marks(&cosines),
                        "both at {} write beside their places",
                        level.name()
                    );
                    for (i, &x) in x.iter().enumerate() {
                        assert!(near(sines[start + i], crate::sin2pi(x)) && near(cosines[start + i], crate::cos2pi(x)));
                    }
                }
            }
        }
    }
}
