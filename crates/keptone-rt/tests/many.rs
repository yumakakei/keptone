// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The queue of many producers against one of the standard library's, operation by operation, for
//! every count of places from 1 to 8; a value that comes while an earlier one is still on its way;
//! what becomes of values that no one takes; and between threads, each value once, those of a thread in
//! their order and those of a run with none between them.

use core::cell::RefCell;
use core::num::NonZeroUsize;
use core::sync::atomic::{AtomicU64, Ordering};
use std::collections::VecDeque;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use keptone_rt::{Entrance, Exit, many};

/// A queue of so many places.
fn of<T>(places: usize) -> (Entrance<T>, Exit<T>) {
    many(NonZeroUsize::new(places).expect("a count above 0")).expect("memory")
}

/// The outputs of a `SplitMix64` generator, one after another.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// One of so many numbers from 0.
    fn below(&mut self, count: usize) -> usize {
        let count = u64::try_from(count).expect("a small count");
        usize::try_from(self.next() % count).expect("a small number")
    }
}

#[test]
fn it_is_a_queue_of_so_many() {
    let mut random = Random(0x6D61_6E79);
    for places in 1..=8 {
        let (entrance, mut exit) = of(places);
        let mut queue = VecDeque::new();
        let (mut number, mut full, mut empty, mut runs) = (0_u32, 0, 0, 0);
        let mut puts = true;
        for _ in 0..20_000 {
            if random.next().is_multiple_of(5) {
                puts = !puts;
            }
            if !puts {
                empty += u32::from(queue.is_empty());
                assert_eq!(exit.take(), queue.pop_front());
            } else if random.next().is_multiple_of(2) {
                let put = entrance.put(number);
                if queue.len() == places {
                    assert_eq!(put, Err(number));
                    full += 1;
                } else {
                    assert_eq!(put, Ok(()));
                    queue.push_back(number);
                }
                number += 1;
            } else {
                // A run, of none or of more than there are places too.
                let count = random.below(places + 3);
                let made = RefCell::new(Vec::new());
                let put = entrance.put_all(count, |place| {
                    let value = number + u32::try_from(place).expect("a small number");
                    made.borrow_mut().push(value);
                    value
                });
                assert_eq!(put, queue.len() + count <= places);
                // Where there is no room it asks for no value.
                assert_eq!(made.borrow().len(), if put { count } else { 0 });
                queue.extend(made.into_inner());
                runs += u32::from(put && count > 1);
                number += 10;
            }
        }
        assert!(full > 50 && empty > 100, "{places}: {full}, {empty}");
        assert!(runs > 100 || places == 1, "{places}: {runs}");
    }
}

#[test]
fn what_comes_after_a_value_on_its_way_waits_with_it() {
    let (entrance, exit) = of(8);
    let exit = RefCell::new(exit);
    entrance.put(1).expect("room");
    let put = entrance.put_all(3, |place| {
        // What was in before can be taken, and nothing of the run before it is there.
        let taken = exit.borrow_mut().take();
        assert_eq!(taken, [Some(1), Some(10), Some(11)][place]);
        assert_eq!(exit.borrow_mut().take(), None);
        if place == 1 {
            entrance.put(2).expect("room");
        }
        [10, 11, 12][place]
    });
    assert!(put);
    let mut exit = exit.into_inner();
    assert_eq!([exit.take(), exit.take(), exit.take()], [Some(12), Some(2), None]);
}

#[test]
fn it_drops_what_no_one_takes_once() {
    let value = Arc::new(());
    let (entrance, mut exit) = of(4);
    entrance.put(Arc::clone(&value)).expect("room");
    assert!(entrance.put_all(2, |_| Arc::clone(&value)));
    assert_eq!(Arc::strong_count(&value), 4);
    drop(exit.take().expect("a value"));
    assert_eq!(Arc::strong_count(&value), 3);
    drop(exit);
    assert_eq!(Arc::strong_count(&value), 3);
    drop(entrance);
    assert_eq!(Arc::strong_count(&value), 1);
}

/// What a try gives once it gives something. After a minute of nothing it fails, so that a
/// thread whose other one has failed ends too, and the test with it.
fn patiently<T>(mut attempt: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = attempt() {
            return value;
        }
        assert!(start.elapsed() < Duration::from_mins(1), "the other threads are gone");
        thread::yield_now();
    }
}

/// A value: whose it is, its number, and how many of its run are still to come.
type Marked = Box<(usize, u64, usize)>;

#[test]
fn threads_put_each_value_in_once_and_in_their_order() {
    let each: u64 = if cfg!(debug_assertions) { 10_000 } else { 100_000 };
    for (producers, places) in [(1, 1), (2, 1), (2, 2), (3, 5), (5, 64)] {
        let (entrance, mut exit) = of::<Marked>(places);
        let entrance = &entrance;
        thread::scope(|scope| {
            for producer in 0..producers {
                scope.spawn(move || {
                    let mut random = Random(u64::try_from(producer).expect("a small number"));
                    let mut number = 0;
                    while number < each {
                        let left = usize::try_from(each - number).unwrap_or(usize::MAX);
                        let count = (1 + random.below(4)).clamp(1, Ord::min(places, left));
                        let of_run = |place: usize| {
                            let number = number + u64::try_from(place).expect("a small number");
                            Box::new((producer, number, count - 1 - place))
                        };
                        patiently(|| {
                            let put = if count == 1 {
                                entrance.put(of_run(0)).is_ok()
                            } else {
                                entrance.put_all(count, of_run)
                            };
                            put.then_some(())
                        });
                        number += u64::try_from(count).expect("a small number");
                    }
                });
            }
            let mut next = vec![0_u64; producers];
            let mut run: Option<(usize, usize)> = None;
            for _ in 0..each * u64::try_from(producers).expect("a small number") {
                let value = patiently(|| exit.take());
                let (producer, number, to_come) = *value;
                assert_eq!(number, next[producer]);
                next[producer] += 1;
                if let Some((of, left)) = run {
                    assert_eq!((producer, to_come), (of, left - 1), "another's value lies in a run");
                }
                run = (to_come > 0).then_some((producer, to_come));
            }
            assert!(next.iter().all(|&count| count == each));
            assert!(exit.take().is_none());
        });
    }
}

#[test]
fn it_refuses_no_one_while_there_is_room() {
    // Of each thread one value at the most lies there: the next goes in once that has been taken.
    let each: u64 = if cfg!(debug_assertions) { 5000 } else { 50_000 };
    let taken = [const { AtomicU64::new(0) }; 3];
    let (entrance, mut exit) = of::<usize>(taken.len());
    let entrance = &entrance;
    thread::scope(|scope| {
        for (producer, taken) in taken.iter().enumerate() {
            scope.spawn(move || {
                for number in 0..each {
                    patiently(|| (taken.load(Ordering::Acquire) == number).then_some(()));
                    assert_eq!(entrance.put(producer), Ok(()), "{number}");
                }
            });
        }
        for _ in 0..each * 3 {
            let producer = patiently(|| exit.take());
            taken[producer].fetch_add(1, Ordering::Release);
        }
    });
}

#[test]
fn one_beyond_memory_is_none() {
    let places = NonZeroUsize::new(usize::MAX / 8).expect("a count above 0");
    assert!(many::<u64>(places).is_none());
}
