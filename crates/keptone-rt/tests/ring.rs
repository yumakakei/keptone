// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The ring against a queue of the standard library's, operation by operation, for every
//! count of slots from 1 to 8; what becomes of values that no one takes; and between two
//! threads, each value once and in the order in which it was sent.

use core::num::NonZeroUsize;
use std::collections::VecDeque;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use keptone_rt::{Receiver, Sender, ring};

/// A ring of so many slots.
fn of<T>(slots: usize) -> (Sender<T>, Receiver<T>) {
    ring(NonZeroUsize::new(slots).expect("a count above 0")).expect("memory")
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
}

#[test]
fn a_ring_is_a_queue_of_so_many() {
    let mut random = Random(0x7269_6E67);
    for slots in 1..=8 {
        let (mut sender, mut receiver) = of(slots);
        let mut queue = VecDeque::new();
        let (mut full, mut empty) = (0, 0);
        // As many sends as takes, in runs that fill it and empty it.
        let mut sends = true;
        for number in 0..20_000_u32 {
            assert_eq!(sender.room(), slots - queue.len());
            assert_eq!(receiver.is_empty(), queue.is_empty());
            if random.next().is_multiple_of(5) {
                sends = !sends;
            }
            if sends {
                let given = sender.send(number);
                if queue.len() == slots {
                    assert_eq!(given, Err(number));
                    full += 1;
                } else {
                    assert_eq!(given, Ok(()));
                    queue.push_back(number);
                }
            } else {
                empty += u32::from(queue.is_empty());
                assert_eq!(receiver.receive(), queue.pop_front());
            }
        }
        assert!(full > 100 && empty > 100, "{slots}: {full}, {empty}");
    }
}

#[test]
fn a_ring_drops_what_no_one_takes_once() {
    let value = Arc::new(());
    let (mut sender, mut receiver) = of(4);
    for _ in 0..3 {
        sender.send(Arc::clone(&value)).expect("room");
    }
    assert_eq!(Arc::strong_count(&value), 4);
    // What is taken is the taker's, and its slot keeps nothing of it.
    drop(receiver.receive().expect("a value"));
    assert_eq!(Arc::strong_count(&value), 3);
    drop(sender);
    assert_eq!(Arc::strong_count(&value), 3);
    drop(receiver);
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
        assert!(start.elapsed() < Duration::from_mins(1), "the other thread is gone");
        thread::yield_now();
    }
}

#[test]
fn threads_pass_each_value_once_and_in_order() {
    // Numbers go over in boxes and come back in the same ones by a second ring, as the
    // objects do that the audio thread exchanges.
    let count: u64 = if cfg!(debug_assertions) { 40_000 } else { 400_000 };
    for slots in [1, 2, 7, 64] {
        let (mut there, mut arrivals) = of::<Box<u64>>(slots);
        let (mut back, mut returns) = of::<Box<u64>>(slots);
        thread::scope(|scope| {
            scope.spawn(move || {
                for number in 0..count {
                    let mut value = patiently(|| arrivals.receive());
                    assert_eq!(*value, number);
                    *value = !number;
                    let mut kept = Some(value);
                    patiently(|| {
                        kept = back.send(kept.take()?).err();
                        kept.is_none().then_some(())
                    });
                }
                assert!(arrivals.receive().is_none());
            });
            let (mut sent, mut returned) = (0, 0);
            while returned < count {
                // As many as there is room for, and then one that comes back.
                while sent < count && there.send(Box::new(sent)).is_ok() {
                    sent += 1;
                }
                let value = patiently(|| returns.receive());
                assert_eq!(*value, !returned);
                returned += 1;
            }
        });
    }
}

#[test]
fn a_ring_beyond_memory_is_none() {
    let slots = NonZeroUsize::new(usize::MAX / 8).expect("a count above 0");
    assert!(ring::<u64>(slots).is_none());
}
