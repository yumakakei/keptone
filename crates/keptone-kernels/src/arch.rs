// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The kernels in assembly (docs/DESIGN.md §10) and their calls, which are the same on every processor. The naked functions
//! stand in a folder for each architecture, and where a level of instructions has none for a loop, its portable form
//! serves.
//!
//! Every kernel is a leaf: it calls nothing, moves no stack pointer, and changes no register that its calling convention
//! keeps. It takes one pointer, to all that it is given, the memory in which it works among it.

use core::mem::MaybeUninit;

use crate::grid::{self, Cell, Laid, ROUND};
use crate::numbers::{NUMBERS, Numbers};
use crate::operator::{self, NEAR, Operator};
use crate::terms::{INVERSES, ORDER, Side, TURNS, Waves};
use crate::{Eight, Level};

#[cfg(all(target_arch = "aarch64", target_endian = "little"))]
#[path = "aarch64/mod.rs"]
mod machine;
#[cfg(not(any(all(target_arch = "aarch64", target_endian = "little"), target_arch = "x86_64")))]
#[path = "other/mod.rs"]
mod machine;
#[cfg(target_arch = "x86_64")]
#[path = "x86_64/mod.rs"]
mod machine;

/// How many numbers [`IntoCells`]'s kernels keep between their two passes: of each node seven, and of one row of them eight
/// more, where the mark after the last node stands.
const KEPT: usize = 7 * grid::MOST + 8;

/// Memory in which a kernel works, of any content, as it reads only what it has written.
#[repr(C, align(64))]
struct Work<const N: usize>(MaybeUninit<[f64; N]>);

/// What the kernels of [`crate::grid::into_cells`] are given, by whose places they know it.
#[repr(C)]
struct IntoCells {
    nodes: *const Eight,
    rests: *const Eight,
    weights: *const Eight,
    values: *const Eight,
    /// How many bytes each of these has, 64 or more.
    bytes: usize,
    cells: *mut Cell,
    /// The last cell's number.
    last: u64,
    work: *mut Work<KEPT>,
    /// By how many halves of a step the nodes go on over [0, 1], and where they start from the first cell's middle.
    slope: f64,
    from: f64,
    share: f64,
    round: f64,
}

/// [`crate::grid::into_cells`] by the kernel of a level, for 1 to [`grid::MOST`] nodes and a cell or more: whether the level has one
/// and has done it.
pub fn into_cells(level: Level, laid: &Laid<'_>, values: &[Eight], cells: &mut [Cell]) -> bool {
    let Some(kernel) = machine::into_cells(level.set()) else {
        return false;
    };
    let count = values.len();
    let Some(last) = cells.len().checked_sub(1).and_then(|last| u32::try_from(last).ok()) else {
        return false;
    };
    assert!(
        (1..=grid::MOST / 8).contains(&count)
            && [laid.nodes, laid.rests, laid.weights]
                .iter()
                .all(|own| own.len() == count),
        "as many nodes, rests and weights as values, and no more than there is room for"
    );
    let mut work = Work(MaybeUninit::uninit());
    let given = IntoCells {
        nodes: laid.nodes.as_ptr(),
        rests: laid.rests.as_ptr(),
        weights: laid.weights.as_ptr(),
        values: values.as_ptr(),
        bytes: size_of_val(values),
        cells: cells.as_mut_ptr(),
        last: u64::from(last),
        work: &raw mut work,
        slope: 2.0 * laid.length,
        from: 2.0f64.mul_add(laid.start, -1.0),
        share: laid.share,
        round: ROUND,
    };
    // SAFETY: the kernel is one of a level that this processor has, as who holds a level knows. It reads so many bytes of the
    // four slices, which have them, reads and writes the cells up to the last one, whatever the numbers are, and works in
    // the memory that it is given, which has room for what so many nodes ask for.
    unsafe { machine::run(kernel, &raw const given) };
    true
}

/// How many numbers [`Outputs`]'s kernels keep: of each node four, and a few of the kernels' own.
const KEPT_OF_OUTPUTS: usize = 4 * operator::MOST + 8;

/// How many terms a series may have for [`Outputs`]'s kernels.
const MOST_TERMS: usize = 32;

/// Turns that nobody adds.
static NOTHING: Eight = [0.0; 8];

/// What the kernels of [`crate::operator::outputs`] are given, by whose places they know it.
#[repr(C)]
struct Outputs {
    nodes: *const Eight,
    rests: *const Eight,
    places: *const Eight,
    heard: *const Eight,
    out: *mut Eight,
    /// How many bytes each of these has, 64 or more; of the turns that others add 64 alone where there are none.
    bytes: usize,
    work: *mut Work<KEPT_OF_OUTPUTS>,
    numbers: *const Numbers,
    /// The terms of the bend and of the gain, and how many there are of each.
    bend: *const f64,
    bends: usize,
    gain: *const f64,
    gains: usize,
    /// Whether the step is more than half a turn, 1 or 0.
    goes_far: u64,
    start: f64,
    step: f64,
    step_rest: f64,
    /// The bend's first term with the start's rest.
    bend_first: f64,
    /// Whether others add any turns, 1 or 0.
    hears: usize,
    gain_first: f64,
}

/// [`crate::operator::outputs`] by the kernel of a level: whether the level has one and has done it, which takes 1 to
/// [`operator::MOST`] nodes, no fewer than there are outputs in any slice, and series of 1 to [`MOST_TERMS`] terms.
#[inline]
pub fn outputs(level: Level, operator: &Operator<'_>, out: &mut [Eight]) -> bool {
    let Operator {
        nodes,
        rests,
        places,
        start,
        step,
        bend,
        heard,
        gain,
    } = *operator;
    let count = out.len();
    let others = heard.unwrap_or(nodes);
    let (Some(kernel), Some(bend_first), Some(gain_first)) =
        (machine::outputs(level.set()), bend.first(), gain.first())
    else {
        return false;
    };
    let fits = count.wrapping_sub(1) < operator::MOST / 8
        && nodes.len() >= count
        && rests.len() >= count
        && places.len() >= count
        && others.len() >= count
        && bend.len() <= MOST_TERMS
        && gain.len() <= MOST_TERMS;
    if !fits {
        return false;
    }
    let mut work = Work(MaybeUninit::uninit());
    let given = Outputs {
        nodes: nodes.as_ptr(),
        rests: rests.as_ptr(),
        places: places.as_ptr(),
        heard: heard.map_or(&raw const NOTHING, <[Eight]>::as_ptr),
        out: out.as_mut_ptr(),
        bytes: size_of_val(out),
        work: &raw mut work,
        numbers: &raw const NUMBERS,
        bend: bend.as_ptr(),
        bends: bend.len(),
        gain: gain.as_ptr(),
        gains: gain.len(),
        goes_far: u64::from(step.0.abs() > NEAR),
        start: start.0,
        step: step.0,
        step_rest: step.1,
        bend_first: bend_first + start.1,
        hears: usize::from(heard.is_some()),
        gain_first: *gain_first,
    };
    // SAFETY: the kernel is one of a level that this processor has, as who holds a level knows. It reads so many bytes of the
    // slices, which have them, of the turns that nobody adds the one vector, the terms of both series from the second to the
    // last one, and the numbers; it writes so many bytes of the outputs and works in the memory that it is given, which has
    // room for what so many nodes ask for.
    unsafe { machine::run(kernel, &raw const given) };
    true
}

/// What the kernels of [`Waves::go_on`] are given, by whose places they know it.
#[repr(C)]
struct GoOn {
    /// The waves, of as many flows as the kernel is for, and as many of the phases' terms.
    waves: *mut f64,
    phases: *const f64,
    n: usize,
    /// 1/n and 2πn.
    inverse: f64,
    turns: f64,
}

/// [`Waves::go_on`] by the kernel of a level: whether there is one for so many flows and it has done it.
#[inline]
pub fn go_on<const W: usize>(level: Level, waves: &mut Waves<W>, n: usize, phases: &Side<W>) -> bool {
    let Some(kernel) = machine::go_on(level.set(), W) else {
        return false;
    };
    assert!((1..=ORDER).contains(&n), "a term after the constant ones");
    let given = GoOn {
        waves: (&raw mut *waves).cast(),
        phases: (&raw const *phases).cast(),
        n,
        inverse: INVERSES[n],
        turns: TURNS[n],
    };
    // SAFETY: the kernel is one of a level that this processor has, as who holds a level knows, and one for so many flows,
    // whose waves it knows by the places of their rows. n being no more than the last term's number, it reads and writes
    // rows of these alone, of the gain's too, whose terms it takes no further than to the n-th one, and reads so many
    // numbers of the phases' terms.
    unsafe { machine::run(kernel, &raw const given) };
    true
}
