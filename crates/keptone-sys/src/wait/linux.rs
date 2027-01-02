// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Linux: files that have something to read, as the connections to a display have, or room for more, as a pipe to
//! another program has, and one that counts the calls (`eventfd`). What is written to a pipe that nobody reads any more
//! ends the process, which is the host's, by a signal, unless that is kept back ([`give`]).

use std::ffi::{c_int, c_long, c_short, c_uint, c_ulong, c_void};
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// `struct pollfd`.
#[repr(C)]
struct Watched {
    file: c_int,
    asked: c_short,
    seen: c_short,
}

/// `sigset_t`, a bit for each signal.
#[repr(C)]
struct Signals([u64; 16]);

/// `struct timespec`.
#[repr(C)]
struct Time {
    seconds: c_long,
    nanoseconds: c_long,
}

unsafe extern "C" {
    fn poll(list: *mut Watched, count: c_ulong, milliseconds: c_int) -> c_int;
    fn eventfd(count: c_uint, flags: c_int) -> c_int;
    fn sigemptyset(signals: *mut Signals) -> c_int;
    fn sigaddset(signals: *mut Signals, signal: c_int) -> c_int;
    fn sigismember(signals: *const Signals, signal: c_int) -> c_int;
    fn sigpending(signals: *mut Signals) -> c_int;
    fn sigtimedwait(signals: *const Signals, about: *mut c_void, longest: *const Time) -> c_int;
    fn pthread_sigmask(how: c_int, signals: *const Signals, before: *mut Signals) -> c_int;
}

/// That no program that the process starts has the file, `EFD_CLOEXEC`.
const OWN: c_int = 0o200_0000;

/// That there is something to read, `POLLIN`, and that there is room for more, `POLLOUT`.
const READABLE: c_short = 1;
const WRITABLE: c_short = 4;

/// Waits until one of some files has something to read or is no longer there, for so
/// long at the most where that is given, and says which of them it is. It may end
/// before, with none.
#[must_use]
pub fn readable(files: &[BorrowedFd<'_>], longest: Option<Duration>) -> Vec<bool> {
    ready(files, &[], longest).0
}

/// Waits for the same, or until one of some others has room for more or nobody reads from it any more, and says of both
/// which of them it is.
#[must_use]
pub fn ready(reads: &[BorrowedFd<'_>], writes: &[BorrowedFd<'_>], longest: Option<Duration>) -> (Vec<bool>, Vec<bool>) {
    let of = |asked: c_short| {
        move |file: &BorrowedFd<'_>| Watched {
            file: file.as_raw_fd(),
            asked,
            seen: 0,
        }
    };
    let own = reads.iter().map(of(READABLE)).chain(writes.iter().map(of(WRITABLE)));
    let mut list: Vec<Watched> = own.collect();
    // Whole milliseconds, the next one, so that nobody comes back too early again and again.
    let longest = longest.map_or(-1, |time| {
        c_int::try_from(time.as_micros().div_ceil(1000)).unwrap_or(c_int::MAX)
    });
    let count = c_ulong::try_from(list.len()).unwrap_or(0);
    // SAFETY: the list is there and has so many entries, and its files are open as long as they are borrowed.
    let found = unsafe { poll(list.as_mut_ptr(), count, longest) };
    // Where it fails, as a signal lets it, the list says nothing.
    let mut seen: Vec<bool> = list.iter().map(|file| found > 0 && file.seen != 0).collect();
    let writes = seen.split_off(reads.len());
    (seen, writes)
}

/// Writes to a pipe, and says how much of it has gone: where nobody reads from it any more that is an error and nothing
/// else. The signal that the system sends the thread for it, which ends the process where that has not said anything else,
/// is taken back before it does anything.
///
/// # Errors
///
/// Where nobody reads from it, or the system has another reason.
pub fn give(mut file: &File, bytes: &[u8]) -> std::io::Result<usize> {
    /// `SIGPIPE`, and how a thread's signals are kept back: some more of them, `SIG_BLOCK`, or these alone,
    /// `SIG_SETMASK`.
    const PIPE: c_int = 13;
    const MORE: c_int = 0;
    const ALONE: c_int = 2;
    let [mut own, mut before, mut waiting] = [(); 3].map(|()| Signals([0; 16]));
    // SAFETY: the set is there.
    unsafe { sigemptyset(&raw mut own) };
    // SAFETY: as above, and the signal is one.
    unsafe { sigaddset(&raw mut own, PIPE) };
    // SAFETY: the sets are there.
    unsafe { pthread_sigmask(MORE, &raw const own, &raw mut before) };
    // SAFETY: the set is there.
    unsafe { sigpending(&raw mut waiting) };
    // SAFETY: as above, and the signal is one.
    let was_waiting = unsafe { sigismember(&raw const waiting, PIPE) } == 1;
    let gone = file.write(bytes);
    if gone.as_ref().is_err_and(|error| error.kind() == ErrorKind::BrokenPipe) && !was_waiting {
        let now = Time {
            seconds: 0,
            nanoseconds: 0,
        };
        // SAFETY: the set and the time are there, and nothing is to be said about the signal.
        unsafe { sigtimedwait(&raw const own, std::ptr::null_mut(), &raw const now) };
    }
    // SAFETY: the set is there.
    unsafe { pthread_sigmask(ALONE, &raw const before, std::ptr::null_mut()) };
    gone
}

/// What other threads call the waiting one by.
#[derive(Clone, Debug)]
pub struct Caller(Arc<Line>);

#[derive(Debug)]
struct Line {
    called: AtomicBool,
    /// How many calls there are to be seen, one at the most.
    count: File,
}

impl Caller {
    /// Has the waiting thread come back, now or as soon as it waits again. It calls the
    /// system, and is not for the audio thread.
    pub fn call(&self) {
        if !self.0.called.swap(true, Ordering::AcqRel) {
            let _ = (&self.0.count).write(&1u64.to_ne_bytes());
        }
    }
}

/// The waiting thread's end.
#[derive(Debug)]
pub struct Called(Arc<Line>);

impl Called {
    /// Both ends, where the system has a file left.
    ///
    /// # Errors
    ///
    /// Where it has not.
    pub fn new() -> std::io::Result<(Self, Caller)> {
        // SAFETY: the function takes two numbers.
        let count = unsafe { eventfd(0, OWN) };
        if count < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the system has made it just now, and nobody else has it.
        let count = unsafe { OwnedFd::from_raw_fd(count) };
        let line = Arc::new(Line {
            called: AtomicBool::new(false),
            count: count.into(),
        });
        let caller = Caller(Arc::clone(&line));
        Ok((Self(line), caller))
    }

    /// Waits until somebody calls, or has since this was last asked.
    pub fn wait(&self) {
        while !self.0.called.load(Ordering::Acquire) {
            let _ = readable(&[self.as_fd()], None);
        }
    }

    /// Whether anybody has called since this was last asked.
    pub fn take(&mut self) -> bool {
        if !self.0.called.load(Ordering::Acquire) {
            return false;
        }
        // The call has been counted, or is about to be.
        let _ = (&self.0.count).read_exact(&mut [0; 8]);
        // What a caller has done before it called is seen from here on, by its word that it has.
        self.0.called.swap(false, Ordering::AcqRel)
    }
}

impl AsFd for Called {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.count.as_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::ends;
    use super::{Called, give, readable, ready};
    use std::ffi::c_int;
    use std::fs::File;
    use std::io::{ErrorKind, Read};
    use std::os::fd::AsFd;
    use std::time::{Duration, Instant};

    /// Does something in a process of its own that the system ends, as it does any other, where it writes to a pipe without
    /// a reader: a test by its name, which does it there.
    fn alone(name: &str, what: impl FnOnce()) {
        /// `SIGPIPE`, and the way in which the system ends a process where nobody has said anything else, as Rust's own programs
        /// have: `SIG_DFL`.
        const PIPE: c_int = 13;
        const AS_EVER: usize = 0;
        unsafe extern "C" {
            fn signal(signal: c_int, what: usize) -> usize;
        }
        if std::env::var_os("KEPTONE_ALONE").is_some() {
            // SAFETY: nothing of the process' own is called at the signal.
            unsafe { signal(PIPE, AS_EVER) };
            what();
            return;
        }
        let mut own = std::process::Command::new(std::env::current_exe().unwrap());
        let status = own.arg(name).env("KEPTONE_ALONE", "1").status().unwrap();
        assert!(status.success(), "{status}");
    }

    #[test]
    fn a_call_for_which_nobody_waits_any_more_ends_no_process() {
        alone("a_call_for_which_nobody_waits_any_more_ends_no_process", || {
            let (waiting, caller) = Called::new().unwrap();
            drop(waiting);
            caller.call();
        });
    }

    #[test]
    fn what_nobody_reads_any_more_ends_no_process() {
        alone("what_nobody_reads_any_more_ends_no_process", || {
            let pipe = || {
                let (reader, writer) = std::io::pipe().unwrap();
                (reader, File::from(std::os::fd::OwnedFd::from(writer)))
            };
            let (mut reader, writer) = pipe();
            assert_eq!(give(&writer, b"some").unwrap(), 4);
            let mut came = [0; 4];
            reader.read_exact(&mut came).unwrap();
            assert_eq!(&came, b"some");
            for _ in 0..3 {
                let (reader, writer) = pipe();
                drop(reader);
                assert_eq!(give(&writer, b"some").unwrap_err().kind(), ErrorKind::BrokenPipe);
            }
        });
    }

    #[test]
    fn a_pipe_has_room_until_it_is_full_and_again_once_somebody_reads() {
        ends(|| {
            let (mut reader, writer) = std::io::pipe().unwrap();
            let writer = File::from(std::os::fd::OwnedFd::from(writer));
            let now = Some(Duration::ZERO);
            let state = |reader: &std::io::PipeReader| ready(&[reader.as_fd()], &[writer.as_fd()], now);
            assert_eq!(state(&reader), (vec![false], vec![true]));
            let mut count = 0;
            while state(&reader).1 == [true] {
                count += give(&writer, &[7; 4096]).unwrap();
            }
            assert_eq!(state(&reader), (vec![true], vec![false]));
            let mut all = vec![0; count];
            reader.read_exact(&mut all).unwrap();
            assert!(all.iter().all(|byte| *byte == 7));
            assert_eq!(state(&reader), (vec![false], vec![true]));
            // A reader that has gone is told as well, so that whoever writes finds out.
            drop(reader);
            assert_eq!(ready(&[], &[writer.as_fd()], None), (vec![], vec![true]));
        });
    }

    #[test]
    fn a_wait_for_files_is_as_long_as_it_is_to_be() {
        ends(|| {
            let (waiting, _) = Called::new().unwrap();
            let (begin, time) = (Instant::now(), Duration::from_micros(2100));
            assert_eq!(readable(&[waiting.as_fd()], Some(time)), [false]);
            assert!(begin.elapsed() >= time);
        });
    }

    #[test]
    fn a_wait_says_which_of_the_files_has_something_and_sleeps_until_then() {
        ends(|| {
            let ((other, _), (mut waiting, caller)) = (Called::new().unwrap(), Called::new().unwrap());
            let calls = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(20));
                caller.call();
            });
            let mut waits = 0;
            while readable(&[other.as_fd(), waiting.as_fd()], None) != [false, true] {
                waits += 1;
            }
            // It has slept meanwhile, and not come back again and again.
            assert!(waits <= 2, "{waits}");
            assert!(waiting.take());
            calls.join().unwrap();
        });
    }
}
