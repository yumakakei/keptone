// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A thread that waits for several things at once, and what other threads call it back by
//! (docs/DESIGN.md §8.4).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod win32;

#[cfg(target_os = "linux")]
pub use linux::{Called, Caller, give, readable, ready};
#[cfg(target_os = "macos")]
pub use macos::{Called, Caller};
#[cfg(windows)]
pub use win32::{Called, Caller, signalled};

#[cfg(test)]
mod tests {
    use super::Called;
    use std::time::{Duration, Instant};

    /// Runs something that may wait for ever where it is wrong, for some seconds at the most.
    pub fn ends(what: impl FnOnce() + Send + 'static) {
        let (begin, thread) = (Instant::now(), std::thread::spawn(what));
        while !thread.is_finished() {
            assert!(begin.elapsed() < Duration::from_secs(10), "it waits for ever");
            std::thread::sleep(Duration::from_millis(1));
        }
        thread.join().unwrap();
    }

    #[test]
    fn calls_before_anybody_waits_are_one() {
        ends(|| {
            let (mut waiting, caller) = Called::new().unwrap();
            assert!(!waiting.take());
            // More than a pipe has room for.
            for _ in 0..200_000 {
                caller.call();
            }
            waiting.wait();
            assert!(waiting.take());
            assert!(!waiting.take());
            // Nobody is there any more to be called.
            drop(waiting);
            caller.call();
        });
    }

    #[test]
    fn a_call_from_another_thread_ends_a_wait_without_end() {
        ends(|| {
            let (mut waiting, caller) = Called::new().unwrap();
            for _ in 0..3 {
                let (begin, time, caller) = (Instant::now(), Duration::from_millis(20), caller.clone());
                let other = std::thread::spawn(move || {
                    std::thread::sleep(time);
                    caller.call();
                });
                waiting.wait();
                assert!(begin.elapsed() >= time);
                assert!(waiting.take());
                other.join().unwrap();
            }
        });
    }
}
