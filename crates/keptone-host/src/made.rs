// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user makes in an editor and no parameter names (docs/DESIGN.md §5), names and graphs, one after
//! another, for every thread to read.

use core::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// Things that have been made, each with its number from 1 on. One thread alone puts them there, and nothing that is
/// there changes or goes, so that whoever is told of a number finds what it has without waiting, and the audio thread
/// without a call of the system.
#[derive(Debug)]
pub(crate) struct Made<T> {
    /// Rows of places, each of twice as many as the one before, which are there from the first thing on that lies in
    /// them.
    rows: [OnceLock<Box<[OnceLock<T>]>>; 64],
    /// How many there are.
    count: AtomicU64,
}

impl<T> Default for Made<T> {
    fn default() -> Self {
        Self {
            rows: [const { OnceLock::new() }; 64],
            count: AtomicU64::new(0),
        }
    }
}

impl<T> Made<T> {
    /// The row of a number, and its place there: 1 lies in the first, 2 and 3 in the second, and so on.
    fn place(number: u64) -> Option<(usize, usize)> {
        let row = number.checked_ilog2()?;
        Some((usize::try_from(row).ok()?, usize::try_from(number - (1 << row)).ok()?))
    }

    /// Puts something there, and gives its number: on the one thread that does.
    pub(crate) fn put(&self, thing: T) -> u64 {
        let number = self.count.load(Ordering::Relaxed) + 1;
        if let Some((row, place)) = Self::place(number) {
            let places = self.rows[row].get_or_init(|| (0..1_usize << row).map(|_| OnceLock::new()).collect());
            // Nobody else has put anything in its place.
            let _ = places[place].set(thing);
        }
        self.count.store(number, Ordering::Release);
        number
    }

    /// What a number has, none where nothing has it.
    pub(crate) fn get(&self, number: u64) -> Option<&T> {
        let (row, place) = Self::place(number)?;
        self.rows.get(row)?.get()?.get(place)?.get()
    }

    /// Every one that there is, in the order of their numbers.
    pub(crate) fn every(&self) -> impl Iterator<Item = &T> {
        let numbers = 1..=self.count.load(Ordering::Acquire);
        numbers.filter_map(|number| self.get(number))
    }
}

impl<T: Clone> Clone for Made<T> {
    fn clone(&self) -> Self {
        let copy = Self::default();
        self.every().for_each(|thing| {
            copy.put(thing.clone());
        });
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::Made;
    use std::sync::Arc;

    #[test]
    fn what_is_made_is_found_by_its_number() {
        let made = Made::default();
        assert!(made.get(0).is_none() && made.get(1).is_none() && made.get(u64::MAX).is_none());
        for n in 1..=100_u64 {
            assert_eq!(made.put(n * n), n);
            assert!((0..=102).all(|m| made.get(m).copied() == (1..=n).contains(&m).then_some(m * m)));
        }
        let copy = made.clone();
        assert_eq!((copy.get(100), copy.put(7), made.get(101)), (Some(&10_000), 101, None));
    }

    /// Another thread that is told of a number finds what it has, while more is put there.
    #[test]
    fn another_thread_finds_what_it_is_told_of() {
        let made = Arc::new(Made::default());
        let (tell, told) = std::sync::mpsc::channel();
        let other = {
            let made = Arc::clone(&made);
            std::thread::spawn(move || {
                let mut count = 0;
                for number in told {
                    assert_eq!(made.get(number), Some(&(number, number + 1)));
                    count += 1;
                }
                count
            })
        };
        for n in 1..=5_000_u64 {
            tell.send(made.put((n, n + 1))).expect("the other thread");
        }
        drop(tell);
        assert_eq!(other.join().expect("it ends"), 5_000);
    }
}
