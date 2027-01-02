// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Windows: objects of the system's that are signalled, among them an event for the calls.

use std::ffi::c_void;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// `MSG`, in the first place of which a message's window lies.
#[repr(C)]
#[derive(Debug)]
struct Message([usize; 6]);

// SAFETY: the declarations of synchapi.h.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(security: *const c_void, by_hand: i32, is_set: i32, name: *const u16) -> RawHandle;
    fn SetEvent(event: RawHandle) -> i32;
    fn ResetEvent(event: RawHandle) -> i32;
    fn WaitForSingleObject(object: RawHandle, milliseconds: u32) -> u32;
    fn WaitForMultipleObjects(count: u32, objects: *const RawHandle, all: i32, milliseconds: u32) -> u32;
    fn CreateWaitableTimerExW(security: *const c_void, name: *const u16, flags: u32, access: u32) -> RawHandle;
    fn SetWaitableTimer(
        timer: RawHandle,
        due: *const i64,
        period: i32,
        call: *const c_void,
        about: *const c_void,
        resume: i32,
    ) -> i32;
}

// SAFETY: the declarations of winuser.h.
#[link(name = "user32")]
unsafe extern "system" {
    fn MsgWaitForMultipleObjectsEx(count: u32, objects: *const RawHandle, milliseconds: u32, on: u32, how: u32) -> u32;
    fn PeekMessageW(message: *mut Message, window: *mut c_void, from: u32, to: u32, how: u32) -> i32;
}

/// `INFINITE`.
const FOR_EVER: u32 = u32::MAX;
/// `MAXIMUM_WAIT_OBJECTS`: a wait takes no more.
const MOST: usize = 64;

/// Waits until one of some objects is signalled, for so long at the most where that is given, and says which one has
/// ended it, whose signal is taken where the object is of a kind of which a wait takes it. It may end before, with none,
/// and where there are more objects than the system waits for at once, it does so after some milliseconds: whoever waits
/// asks the others.
#[must_use]
pub fn signalled(objects: &[BorrowedHandle<'_>], longest: Option<Duration>) -> Option<usize> {
    const OFTEN: Duration = Duration::from_millis(8);
    // One of them is the clock.
    let many = objects.len() >= MOST;
    let mut list: Vec<RawHandle> = objects.iter().take(MOST - 1).map(AsRawHandle::as_raw_handle).collect();
    let longest = if many {
        Some(longest.map_or(OFTEN, |longest| longest.min(OFTEN)))
    } else {
        longest
    };
    let count = list.len();
    let clock = longest.filter(|time| !time.is_zero()).and_then(clock);
    list.extend(clock.iter().map(AsRawHandle::as_raw_handle));
    // The system's own way to count the time goes by its ticks, of which each may take 15.6 ms.
    let milliseconds = match (longest, &clock) {
        (None, _) | (_, Some(_)) => FOR_EVER,
        (Some(time), None) => u32::try_from(time.as_micros().div_ceil(1000)).unwrap_or(FOR_EVER - 1),
    };
    let length = u32::try_from(list.len()).unwrap_or(0);
    // SAFETY: the list has so many objects, which are there as long as they are borrowed, and this holds the clock.
    let first = unsafe { WaitForMultipleObjects(length, list.as_ptr(), 0, milliseconds) };
    usize::try_from(first).ok().filter(|first| *first < count)
}

/// An object that is signalled after some time, by the finest clock that the system has for one.
fn clock(time: Duration) -> Option<OwnedHandle> {
    /// `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`.
    const FINEST: u32 = 2;
    /// `SYNCHRONIZE | TIMER_MODIFY_STATE`.
    const ACCESS: u32 = 0x0010_0002;
    // In units of 100 ns, and below 0 as it is counted from now on.
    let due = -i64::try_from(time.as_nanos().div_ceil(100)).unwrap_or(i64::MAX);
    // SAFETY: nothing is asked of its security, and it has no name.
    let clock = unsafe { CreateWaitableTimerExW(null(), null(), FINEST, ACCESS) };
    if clock.is_null() {
        return None;
    }
    // SAFETY: the system has made it just now, and nobody else has it.
    let clock = unsafe { OwnedHandle::from_raw_handle(clock) };
    // SAFETY: the clock is this thread's, and there is nothing to be called.
    let is_set = unsafe { SetWaitableTimer(clock.as_raw_handle(), &raw const due, 0, null(), null(), 0) };
    (is_set != 0).then_some(clock)
}

/// What other threads call the waiting one by.
#[derive(Clone, Debug)]
pub struct Caller(Arc<Line>);

#[derive(Debug)]
struct Line {
    called: AtomicBool,
    /// Signalled once by each call that finds nobody else's, until the waiting thread has seen it.
    event: OwnedHandle,
}

impl Caller {
    /// Has the waiting thread come back, now or as soon as it waits again. It calls the
    /// system, and is not for the audio thread.
    pub fn call(&self) {
        if !self.0.called.swap(true, Ordering::AcqRel) {
            // SAFETY: the event is there.
            unsafe { SetEvent(self.0.event.as_raw_handle()) };
        }
    }
}

/// The waiting thread's end.
#[derive(Debug)]
pub struct Called(Arc<Line>);

impl Called {
    /// Both ends, where the system has an object left for them.
    ///
    /// # Errors
    ///
    /// Where it has not.
    pub fn new() -> std::io::Result<(Self, Caller)> {
        // Whoever has waited for it lets it be signalled still.
        let by_hand = 1;
        // SAFETY: nothing is asked of its security, and it has no name.
        let event = unsafe { CreateEventW(null(), by_hand, 0, null()) };
        if event.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let line = Arc::new(Line {
            called: AtomicBool::new(false),
            // SAFETY: the system has made it just now, and nobody else has it.
            event: unsafe { OwnedHandle::from_raw_handle(event) },
        });
        let caller = Caller(Arc::clone(&line));
        Ok((Self(line), caller))
    }

    /// Waits until somebody calls, or has since this was last asked, and has the thread answer meanwhile what others
    /// ask of its windows: one that has them must never wait for another thread without that, which might wait for it.
    pub fn wait(&self) {
        /// `QS_SENDMESSAGE`, by which one comes back for messages that other threads have sent and wait for.
        const SENT: u32 = 0x40;
        while !self.0.called.load(Ordering::Acquire) {
            let event = self.0.event.as_raw_handle();
            // SAFETY: the event is there, the only one.
            let first = unsafe { MsgWaitForMultipleObjectsEx(1, &raw const event, FOR_EVER, SENT, 0) };
            if first != 0 {
                let mut message = Message([0; 6]);
                // Looking for a message has the window's procedure called for each of those, and leaves every other one
                // where it is.
                // SAFETY: the place for a message is there.
                unsafe { PeekMessageW(&raw mut message, null_mut(), 0, 0, SENT << 16) };
            }
        }
    }

    /// Whether anybody has called since this was last asked.
    pub fn take(&mut self) -> bool {
        if !self.0.called.load(Ordering::Acquire) {
            return false;
        }
        let event = self.0.event.as_raw_handle();
        // The call has signalled the event or is about to.
        // SAFETY: the event is there.
        unsafe { WaitForSingleObject(event, FOR_EVER) };
        // SAFETY: the event is there.
        unsafe { ResetEvent(event) };
        // What a caller has done before it called is seen from here on, by its word that it has.
        self.0.called.swap(false, Ordering::AcqRel)
    }
}

impl AsHandle for Called {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.0.event.as_handle()
    }
}

/// A message has the size that the system knows it by.
const _: () = assert!(size_of::<Message>() == 48);

#[cfg(test)]
mod tests {
    use super::super::tests::ends;
    use super::{Called, MOST, signalled};
    use std::os::windows::io::AsHandle;
    use std::time::{Duration, Instant};

    #[test]
    fn a_wait_for_objects_is_as_long_as_it_is_to_be() {
        ends(|| {
            let (waiting, _) = Called::new().unwrap();
            for micros in [2100, 9300] {
                let (begin, time) = (Instant::now(), Duration::from_micros(micros));
                let mut waits = 0;
                while begin.elapsed() < time {
                    let left = time.saturating_sub(begin.elapsed());
                    assert_eq!(signalled(&[waiting.as_handle()], Some(left)), None);
                    waits += 1;
                }
                // The system's clock may be a little early, and is not so again and again.
                assert!(waits <= 3, "{waits}");
            }
            // None at all, and far from an hour's end.
            let begin = Instant::now();
            assert_eq!(signalled(&[waiting.as_handle()], Some(Duration::ZERO)), None);
            assert!(begin.elapsed() < Duration::from_secs(1));
        });
    }

    #[test]
    fn a_wait_says_which_of_the_objects_is_signalled_and_leaves_a_call_there() {
        ends(|| {
            let ((other, _), (mut waiting, caller)) = (Called::new().unwrap(), Called::new().unwrap());
            let (begin, time) = (Instant::now(), Duration::from_millis(20));
            let calls = std::thread::spawn(move || {
                std::thread::sleep(time);
                caller.call();
            });
            for longest in [None, Some(Duration::from_secs(9)), Some(Duration::ZERO)] {
                let both = [other.as_handle(), waiting.as_handle()];
                assert_eq!(signalled(&both, longest), Some(1));
                assert!(begin.elapsed() >= time);
            }
            assert!(waiting.take());
            assert_eq!(signalled(&[waiting.as_handle()], Some(Duration::ZERO)), None);
            calls.join().unwrap();
        });
    }

    #[test]
    fn a_wait_for_more_objects_than_the_system_takes_ends_so_that_they_are_asked() {
        ends(|| {
            let many: Vec<_> = (0..2 * MOST).map(|_| Called::new().unwrap()).collect();
            let objects: Vec<_> = many.iter().map(|(called, _)| called.as_handle()).collect();
            assert_eq!(signalled(&objects, None), None);
            // One of the first is told as it is.
            many[MOST - 2].1.call();
            assert_eq!(signalled(&objects, None), Some(MOST - 2));
            assert_eq!(signalled(&objects[MOST - 1..], None), None);
        });
    }
}
