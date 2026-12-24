// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The memory that a preparation takes (docs/DESIGN.md §5). Every table, filter, voice and
//! record of an engine takes its room here, in vectors whose length is known beforehand, and
//! never grows one on the audio thread; so that a preparation that asks for more than it may
//! have is refused before it has taken that, where the system would grant it and then end a
//! program as the memory is written.

use core::cell::Cell;

thread_local! {
    /// The bytes that a preparation on the thread may still take, none where nothing says.
    static LEFT: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Puts back what the thread might take before, at its end.
struct Before(Option<u64>);

impl Drop for Before {
    fn drop(&mut self) {
        LEFT.set(self.0);
    }
}

/// Runs a preparation, whose vectors on this thread may take so many bytes in all, as the
/// functions here count them, or as many as the system grants where none are given. What it
/// gives back on its way counts as taken all the same.
pub fn within<R>(bytes: Option<u64>, prepare: impl FnOnce() -> R) -> R {
    let _before = Before(LEFT.replace(bytes));
    prepare()
}

/// The bytes that the thread's preparation may still take, none where nothing says.
#[must_use]
pub fn left() -> Option<u64> {
    LEFT.get()
}

/// Counts the room for so many values as taken; none where it is more than is left.
#[must_use]
pub fn take<T>(count: usize) -> Option<()> {
    let bytes = u64::try_from(count.checked_mul(size_of::<T>())?).ok()?;
    if let Some(left) = LEFT.get() {
        LEFT.set(Some(left.checked_sub(bytes)?));
    }
    Some(())
}

/// An empty vector with room for so many values, taken now; none where the memory cannot be
/// had.
#[must_use]
pub fn empty<T>(count: usize) -> Option<Vec<T>> {
    take::<T>(count)?;
    let mut values = Vec::new();
    values.try_reserve_exact(count).ok()?;
    Some(values)
}

/// A vector of so many copies of a value, its memory taken and written now; none where it cannot
/// be had.
#[must_use]
pub fn filled<T: Clone>(count: usize, value: T) -> Option<Vec<T>> {
    let mut values = empty(count)?;
    values.resize(count, value);
    Some(values)
}

/// A vector of these values, its memory taken now; none where it cannot be had.
#[must_use]
pub fn copy<T: Clone>(values: &[T]) -> Option<Vec<T>> {
    let mut copy = empty(values.len())?;
    copy.extend_from_slice(values);
    Some(copy)
}

/// So many values, each made in its turn, with whatever room it takes of its own; none where the
/// memory cannot be had, or one of them cannot be made. Each takes as much as the first, so that
/// more of them than there is memory for are refused once that is made.
#[must_use]
pub fn each<T>(count: usize, mut make: impl FnMut() -> Option<T>) -> Option<Vec<T>> {
    let mut values = empty(count)?;
    let before = LEFT.get();
    for made in 0..count {
        values.push(make()?);
        if made == 0
            && let Some((before, left)) = before.zip(LEFT.get())
        {
            let others = u64::try_from(count - 1).ok()?;
            let needed = (before - left).checked_mul(others)?;
            left.checked_sub(needed)?;
        }
    }
    Some(values)
}

#[cfg(test)]
mod tests {
    use super::{copy, each, empty, filled, take, within};

    #[test]
    fn a_preparation_takes_what_it_may() {
        let eight = |count| within(Some(80), || (filled(count, 0.0_f64), empty::<u8>(8)));
        // Nine numbers and eight bytes, and not a byte more.
        let (numbers, bytes) = eight(9);
        assert_eq!(numbers.expect("room"), [0.0; 9]);
        assert_eq!(bytes.expect("room").capacity(), 8);
        let (numbers, bytes) = eight(10);
        assert!(numbers.is_some() && bytes.is_none());
        assert!(eight(11).0.is_none());
        // One within another, after which the first has what it had left.
        within(Some(100), || {
            assert!(take::<u32>(10).is_some());
            within(Some(8), || {
                assert!(take::<u64>(2).is_none() && take::<u64>(1).is_some());
            });
            within(None, || assert!(take::<u64>(1000).is_some()));
            assert!(take::<u8>(61).is_none() && take::<u8>(60).is_some());
            assert!(take::<u8>(1).is_none() && take::<u8>(0).is_some());
        });
        // Each of a few that take room of their own.
        let made = |count| within(Some(200), || each(count, || filled(8, 1_u8)));
        assert_eq!(made(6).expect("room"), vec![vec![1; 8]; 6]);
        assert!(made(7).is_none());
        // More than there is room for are not begun.
        let mut begun = 0;
        let refused = within(Some(1 << 20), || {
            each(1 << 10, || {
                begun += 1;
                filled(2048, 0_u8)
            })
        });
        assert!(refused.is_none() && begun == 1);
        let copied = |bytes| within(Some(bytes), || copy(&[1_u16, 2, 3]));
        assert_eq!(copied(6), Some(vec![1, 2, 3]));
        assert_eq!(copied(5), None);
        // Without a bound, as much as there can be.
        assert!(take::<u8>(usize::MAX).is_some() && take::<u16>(usize::MAX).is_none());
        assert!(empty::<u64>(usize::MAX / 8).is_none());
    }
}
