// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! macOS: the run loop of a thread, which the system itself calls back by too, and for the calls
//! a source of it.

use crate::run_loop::{Loop, Source};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

/// What other threads call the waiting one by.
#[derive(Clone, Debug)]
pub struct Caller(Arc<Line>);

#[derive(Debug)]
struct Line {
    called: AtomicBool,
    /// For a thread that waits by itself.
    lock: Mutex<()>,
    calls: Condvar,
    /// For one that waits by its run loop, and that loop once it does.
    source: Source,
    loops: OnceLock<Loop>,
}

impl Caller {
    /// Has the waiting thread come back, now or as soon as it waits again. It calls the
    /// system, and is not for the audio thread.
    pub fn call(&self) {
        let line = &self.0;
        if line.called.swap(true, Ordering::AcqRel) {
            return;
        }
        // Whoever has looked just before has begun to wait once this has the lock.
        drop(line.lock.lock().unwrap_or_else(PoisonError::into_inner));
        line.calls.notify_all();
        // A source that is signalled has its loop come back at once as it runs again.
        line.source.signal();
        if let Some(run_loop) = line.loops.get() {
            run_loop.wake();
        }
    }
}

/// The waiting thread's end.
#[derive(Debug)]
pub struct Called(Arc<Line>);

impl Called {
    /// Both ends, where there is memory for them.
    ///
    /// # Errors
    ///
    /// Where there is none.
    pub fn new() -> std::io::Result<(Self, Caller)> {
        let line = Arc::new(Line {
            called: AtomicBool::new(false),
            lock: Mutex::default(),
            calls: Condvar::new(),
            source: Source::new().ok_or(std::io::ErrorKind::OutOfMemory)?,
            loops: OnceLock::new(),
        });
        Ok((Self(Arc::clone(&line)), Caller(line)))
    }

    /// Waits until somebody calls, or has since this was last asked. The thread does nothing
    /// else meanwhile, and its run loop does not run.
    pub fn wait(&self) {
        let mut lock = self.0.lock.lock().unwrap_or_else(PoisonError::into_inner);
        while !self.0.called.load(Ordering::Acquire) {
            lock = self.0.calls.wait(lock).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Has a call end what this thread's run loop does ([`run`](crate::run_loop::run)), from now
    /// on and on this thread alone.
    pub fn join(&self) {
        self.0.loops.get_or_init(|| {
            let run_loop = Loop::own();
            run_loop.add(&self.0.source);
            run_loop
        });
    }

    /// Whether anybody has called since this was last asked.
    pub fn take(&mut self) -> bool {
        // What a caller has done before it called is seen from here on, by its word that it has.
        self.0.called.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Called {
    fn drop(&mut self) {
        // The loop lets go of it.
        self.0.source.end();
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::ends;
    use super::Called;
    use crate::run_loop::run;
    use std::time::{Duration, Instant};

    #[test]
    fn a_run_loop_runs_as_long_as_it_is_to_or_until_a_call() {
        ends(|| {
            let ((other, by), (mut waiting, caller)) = (Called::new().unwrap(), Called::new().unwrap());
            other.join();
            waiting.join();
            let (begin, time) = (Instant::now(), Duration::from_micros(2100));
            run(Some(time));
            assert!(begin.elapsed() >= time);
            // One call before it runs, and one while it does.
            for before in [true, false, true, false] {
                let (begin, time, caller) = (Instant::now(), Duration::from_millis(20), caller.clone());
                if before {
                    caller.call();
                    run(None);
                } else {
                    let calls = std::thread::spawn(move || {
                        std::thread::sleep(time);
                        caller.call();
                    });
                    let mut waits = 0;
                    while !waiting.0.called.load(super::Ordering::Acquire) {
                        run(None);
                        waits += 1;
                    }
                    // It has slept meanwhile, and not come back again and again.
                    assert!(waits <= 2 && begin.elapsed() >= time, "{waits}");
                    calls.join().unwrap();
                }
                assert!(waiting.take() && !waiting.take());
            }
            // One whose end has gone calls nobody, and the loop goes on without it.
            drop(other);
            by.call();
            let begin = Instant::now();
            run(Some(time));
            assert!(begin.elapsed() >= time);
        });
    }
}
