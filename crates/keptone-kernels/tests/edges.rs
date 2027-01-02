// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! The kernels read and write nothing beside what they are given (docs/DESIGN.md §10): each slice ends where memory that
//! nobody may touch begins, or begins where such memory ends, so that the system stops the test at the first access beyond.
#![cfg(target_os = "linux")]

use std::ffi::{c_int, c_void};
use std::ops::{Deref, DerefMut};

use keptone_kernels::grid::{Cell, Laid, into_cells};
use keptone_kernels::operator::{Operator, outputs};
use keptone_kernels::{Eight, Level};

/// The system's memory pages are no larger on any of its architectures here.
const PAGE: usize = 65_536;

const NOTHING: c_int = 0;
const READ_AND_WRITE: c_int = 3;
const PRIVATE_AND_ANONYMOUS: c_int = 0x22;

unsafe extern "C" {
    fn mmap(at: *mut c_void, length: usize, allowed: c_int, kind: c_int, file: c_int, offset: i64) -> *mut c_void;
    fn mprotect(at: *mut c_void, length: usize, allowed: c_int) -> c_int;
    fn munmap(at: *mut c_void, length: usize) -> c_int;
}

/// A slice at an edge of the memory that may be touched.
struct Edged<T> {
    /// A page that may not be touched, one that may and one that may not.
    pages: *mut c_void,
    first: *mut T,
    count: usize,
}

impl<T: Copy> Edged<T> {
    /// The values at the end of that memory, or at its start.
    fn of(values: &[T], at_end: bool) -> Self {
        let bytes = size_of_val(values);
        assert!(bytes <= PAGE && align_of::<T>() <= 64);
        // SAFETY: a mapping of the system's own choosing, of no file.
        let pages = unsafe { mmap(std::ptr::null_mut(), 3 * PAGE, NOTHING, PRIVATE_AND_ANONYMOUS, -1, 0) };
        assert!(pages.addr() != usize::MAX, "the system gives the memory");
        // SAFETY: the mapping's second page.
        let middle = unsafe { pages.byte_add(PAGE) };
        // SAFETY: the same page, which nobody uses yet.
        let allowed = unsafe { mprotect(middle, PAGE, READ_AND_WRITE) };
        assert_eq!(allowed, 0, "the system lets it be used");
        // SAFETY: still in that page, as the values fill no more than it.
        let first: *mut T = unsafe { middle.byte_add(if at_end { PAGE - bytes } else { 0 }) }.cast();
        // SAFETY: room for as many values, aligned for them as their size is a multiple of their alignment and the page's
        // too, and apart from where they come from.
        unsafe { std::ptr::copy_nonoverlapping(values.as_ptr(), first, values.len()) };
        Self {
            pages,
            first,
            count: values.len(),
        }
    }
}

impl<T> Deref for Edged<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        // SAFETY: as many values stand there as long as the mapping does.
        unsafe { std::slice::from_raw_parts(self.first, self.count) }
    }
}

impl<T> DerefMut for Edged<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        // SAFETY: as above, and nobody else knows of them.
        unsafe { std::slice::from_raw_parts_mut(self.first, self.count) }
    }
}

impl<T> Drop for Edged<T> {
    fn drop(&mut self) {
        // SAFETY: the whole mapping, whose values are of types that need nothing when they go.
        unsafe { munmap(self.pages, 3 * PAGE) };
    }
}

/// Numbers that go up from 0 to 1.
fn rising(eights: usize) -> Vec<Eight> {
    let count = f64::from(u16::try_from(8 * eights).expect("a few"));
    let mut gone = 0.0;
    let mut next = || {
        gone += 1.0;
        gone / count
    };
    (0..eights).map(|_| std::array::from_fn(|_| next())).collect()
}

#[test]
fn the_cells_loop_stays_within_its_slices() {
    for level in Level::available() {
        for at_end in [false, true] {
            for eights in [1, 2, 3, 15, 16, 17] {
                let values = rising(eights);
                let [nodes, rests, weights, given] = [0, 1, 2, 3].map(|_| Edged::of(&values, at_end));
                let laid = Laid {
                    nodes: &nodes,
                    rests: &rests,
                    weights: &weights,
                    start: 0.0,
                    length: 7.5,
                    share: 1.0,
                };
                let mut cells = Edged::of(&[Cell::EMPTY; 8], at_end);
                into_cells(level, &laid, &given, &mut cells);
                assert!(cells[7] != Cell::EMPTY, "{}", level.name());
            }
        }
    }
}

#[test]
fn the_operators_loop_stays_within_its_slices() {
    for level in Level::available() {
        for at_end in [false, true] {
            for eights in [1, 2, 3, 15, 16, 17] {
                let values = rising(eights);
                let [nodes, rests, places, heard] = [0, 1, 2, 3].map(|_| Edged::of(&values, at_end));
                for (terms, step) in [(1, 0.1), (2, 3.0), (25, 0.1), (32, 3.0)] {
                    let terms = Edged::of(&vec![0.01; terms], at_end);
                    for heard in [None, Some(&heard[..])] {
                        let operator = Operator {
                            nodes: &nodes,
                            rests: &rests,
                            places: &places,
                            start: (0.1, 0.0),
                            step: (step, 0.0),
                            bend: &terms,
                            heard,
                            gain: &terms,
                        };
                        let mut out = Edged::of(&vec![[7.0; 8]; eights], at_end);
                        outputs(level, &operator, &mut out);
                        assert!(out.iter().flatten().all(|out| out.abs() < 1.0), "{}", level.name());
                    }
                }
            }
        }
    }
}
