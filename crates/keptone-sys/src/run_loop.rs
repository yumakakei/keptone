// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A thread's run loop on macOS (`CFRunLoop.h` of its SDK), by which the system calls it back
//! and other threads do.

use crate::foundation::{CfType, release};
use core::ffi::c_void;
use core::ptr::{self, NonNull};
use core::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// `CFRunLoopSourceContext`: what a source is about, and what it does.
#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: Option<unsafe extern "C" fn(*const c_void) -> *const c_void>,
    release: Option<unsafe extern "C" fn(*const c_void)>,
    copy_description: Option<unsafe extern "C" fn(*const c_void) -> *const c_void>,
    equal: Option<unsafe extern "C" fn(*const c_void, *const c_void) -> u8>,
    hash: Option<unsafe extern "C" fn(*const c_void) -> usize>,
    schedule: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void)>,
    cancel: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void)>,
    perform: Option<unsafe extern "C" fn(*mut c_void)>,
}

// SAFETY: the declarations of CoreFoundation's headers. Those that are safe take nothing.
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    #[link_name = "kCFRunLoopDefaultMode"]
    static DEFAULT: *const c_void;

    #[link_name = "CFRetain"]
    fn retain(object: *const CfType) -> *const CfType;
    #[link_name = "CFRunLoopGetCurrent"]
    safe fn current() -> *mut c_void;
    #[link_name = "CFRunLoopWakeUp"]
    fn wake_up(run_loop: *mut c_void);
    #[link_name = "CFRunLoopStop"]
    fn stop_loop(run_loop: *mut c_void);
    #[link_name = "CFRunLoopRunInMode"]
    fn run_in(mode: *const c_void, seconds: f64, once: u8) -> i32;
    #[link_name = "CFRunLoopAddSource"]
    fn add_source(run_loop: *mut c_void, source: *mut c_void, mode: *const c_void);
    #[link_name = "CFRunLoopSourceCreate"]
    fn source_create(allocator: *const c_void, order: isize, context: *mut Context) -> *mut c_void;
    #[link_name = "CFRunLoopSourceSignal"]
    fn source_signal(source: *mut c_void);
    #[link_name = "CFRunLoopSourceInvalidate"]
    fn source_invalidate(source: *mut c_void);
}

fn mode() -> *const c_void {
    // SAFETY: the name of the mode, which is there from the start.
    unsafe { DEFAULT }
}

/// The run loop of a thread.
#[derive(Debug)]
pub struct Loop(NonNull<c_void>);

// SAFETY: a run loop may be reached from any thread.
unsafe impl Send for Loop {}
// SAFETY: as above.
unsafe impl Sync for Loop {}

impl Loop {
    /// This thread's.
    ///
    /// # Panics
    ///
    /// Never, as every thread has one.
    #[must_use]
    pub fn own() -> Self {
        // SAFETY: the loop is there as long as the thread is, and with this for longer.
        let own = unsafe { retain(current().cast_const().cast()) };
        Self(NonNull::new(own.cast_mut().cast()).expect("a thread has a run loop"))
    }

    /// Has it look whether anything is to be done.
    pub fn wake(&self) {
        // SAFETY: this holds the loop.
        unsafe { wake_up(self.0.as_ptr()) };
    }

    /// Has it do what a source is for.
    pub fn add(&self, source: &Source) {
        // SAFETY: both are held.
        unsafe { add_source(self.0.as_ptr(), source.0.as_ptr(), mode()) };
    }
}

impl Drop for Loop {
    fn drop(&mut self) {
        // SAFETY: this has held it, and does no longer.
        unsafe { release(self.0.as_ptr().cast_const().cast()) };
    }
}

/// Something that ends what a run loop does as it is signalled.
#[derive(Debug)]
pub struct Source(NonNull<c_void>);

// SAFETY: a source may be reached from any thread.
unsafe impl Send for Source {}
// SAFETY: as above.
unsafe impl Sync for Source {}

unsafe extern "C" fn nothing(_: *mut c_void) {}

impl Source {
    /// One, where there is memory for it.
    #[must_use]
    pub fn new() -> Option<Self> {
        // A loop takes two sources that are about the same thing for one, and only the first of them: each of these is
        // about a number of its own, which nobody follows.
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let mut context = Context {
            version: 0,
            info: ptr::without_provenance_mut(NEXT.fetch_add(1, Ordering::Relaxed)),
            retain: None,
            release: None,
            copy_description: None,
            equal: None,
            hash: None,
            schedule: None,
            cancel: None,
            perform: Some(nothing),
        };
        // SAFETY: a context of version 0, of which it makes a copy.
        NonNull::new(unsafe { source_create(ptr::null(), 0, &raw mut context) }).map(Self)
    }

    /// Signals it.
    pub fn signal(&self) {
        // SAFETY: this holds it.
        unsafe { source_signal(self.0.as_ptr()) };
    }

    /// Takes it from whatever loop has it, for good.
    pub fn end(&self) {
        // SAFETY: this holds it.
        unsafe { source_invalidate(self.0.as_ptr()) };
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        // SAFETY: this has held it, and does no longer.
        unsafe { release(self.0.as_ptr().cast_const().cast()) };
    }
}

/// Runs this thread's loop until one of its sources has been served, somebody has it
/// [`stop`], or some time is over. It may come back before.
pub fn run(longest: Option<Duration>) {
    // Some ten years where there is no end to it, as the loop takes seconds.
    let seconds = longest.map_or(3e8, |longest| longest.as_secs_f64());
    // SAFETY: the mode is the system's own.
    unsafe { run_in(mode(), seconds, 1) };
}

/// Ends what this thread's loop does, from within something that it does.
pub fn stop() {
    // SAFETY: this thread's loop, which is there.
    unsafe { stop_loop(current()) };
}
