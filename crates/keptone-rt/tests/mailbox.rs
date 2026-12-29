// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The mailbox: its reader has the latest value that was left, once, however the two sides'
//! operations fall; between two threads, whole values alone, none before one already read,
//! and the last one at the end; and a value that a panic left half written is written over.

use core::hint::black_box;
use core::sync::atomic::{AtomicBool, Ordering};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread;
use std::time::{Duration, Instant};

use keptone_rt::mailbox;

#[test]
fn a_reader_has_the_latest_value_once() {
    // Every sequence of 14 operations, each a value left or a look.
    for sequence in 0..1_u32 << 14 {
        let (mut writer, mut reader) = mailbox([0_u32; 3]);
        let mut left = None;
        for number in 0..14 {
            if sequence >> number & 1 == 0 {
                writer.write(|value| *value = number + 1);
                left = Some(number + 1);
            } else {
                assert_eq!(reader.read(|value| *value), left.take(), "{sequence:b}, {number}");
            }
        }
    }
}

#[test]
fn threads_leave_and_read_whole_values() {
    let count: u64 = if cfg!(debug_assertions) { 100_000 } else { 2_000_000 };
    let (mut writer, mut reader) = mailbox([(); 3].map(|()| [0_u64; 40]));
    let (start, begun) = (Instant::now(), AtomicBool::new(false));
    let begun = &begun;
    thread::scope(|scope| {
        scope.spawn(move || {
            for number in 1..=count {
                writer.write(|value| {
                    for place in value.iter_mut() {
                        *black_box(place) = number;
                    }
                });
                // The first is read before the others come, however the system lets the threads run.
                while !begun.load(Ordering::Relaxed) {
                    assert!(start.elapsed() < Duration::from_mins(1), "the reader is gone");
                    thread::yield_now();
                }
            }
        });
        let (mut last, mut seen) = (0, 0);
        while last < count {
            let read = reader.read(|value| {
                assert!(value.iter().all(|&number| number == value[0]), "{value:?}");
                value[0]
            });
            match read {
                Some(number) => {
                    assert!(number > last, "{number} after {last}");
                    (last, seen) = (number, seen + 1);
                    begun.store(true, Ordering::Relaxed);
                }
                None => thread::yield_now(),
            }
        }
        assert!(reader.read(|_| ()).is_none());
        assert!(seen > 1, "{seen} values read");
    });
}

#[test]
fn a_reader_may_have_a_value_for_its_own() {
    // What it leaves in its place comes back to the writer, which writes over it, once each of the
    // three slots has been the writer's.
    let (mut writer, mut reader) = mailbox([(); 3].map(|()| None::<Box<u32>>));
    let mut came_back = Vec::new();
    for number in 0..6 {
        writer.write(|slot| came_back.push(slot.replace(Box::new(number))));
        let other = Some(Box::new(100 + number));
        assert_eq!(
            reader.read(|slot| core::mem::replace(slot, other)),
            Some(Some(Box::new(number)))
        );
    }
    let came_back: Vec<u32> = came_back.into_iter().flatten().map(|value| *value).collect();
    assert_eq!(came_back, [100, 101, 102]);
}

#[test]
fn a_value_left_half_written_is_written_over() {
    let (mut writer, mut reader) = mailbox([[0; 2]; 3]);
    writer.write(|value| *value = [1, 1]);
    let broken = catch_unwind(AssertUnwindSafe(|| {
        writer.write(|value| {
            value[0] = 2;
            panic!("half way");
        });
    }));
    assert!(broken.is_err());
    // The one before is still the latest, and the next goes where the panic was.
    assert_eq!(reader.read(|value| *value), Some([1, 1]));
    writer.write(|value| *value = [3, 3]);
    assert_eq!(reader.read(|value| *value), Some([3, 3]));
    // A reader's panic neither.
    writer.write(|value| *value = [4, 4]);
    assert!(catch_unwind(AssertUnwindSafe(|| reader.read(|_| panic!("a reader")))).is_err());
    for number in 5..9 {
        writer.write(|value| *value = [number; 2]);
        assert_eq!(reader.read(|value| *value), Some([number; 2]));
    }
}
