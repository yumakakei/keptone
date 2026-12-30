// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What watches the plugin's audio thread in the tests that drive it as a host does
//! (docs/DESIGN.md §9.2), of whatever format it is.
//!
//! The test's allocator passes every call on to the system's, and ends the process where one
//! comes from the audio thread, whose calls the host makes inside [`audio`]. Where the tests are
//! built for LLVM's sanitizer of real-time contexts (`ci/sanitizers.sh`), that watches the
//! plugin's functions of the audio thread beside it. The host's own functions are outside both
//! ([`hosted`]), but in a canary ([`clumsily`]).

#![allow(
    dead_code,
    unreachable_pub,
    reason = "each of the tests drives the plugin with some of it"
)]

use core::cell::Cell;
use core::ptr;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::alloc::{GlobalAlloc, Layout, System};
use std::backtrace::Backtrace;

/// Which of the interface's threads a thread is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Main,
    Audio,
    /// Neither of the two.
    Other,
}

thread_local! {
    /// The thread's role, that of the main one but inside [`audio`].
    static ROLE: Cell<Role> = const { Cell::new(Role::Main) };
    /// Whether it is in the plugin's hands as the audio thread, and may not allocate.
    static WATCHED: Cell<bool> = const { Cell::new(false) };
    /// Whether the host allocates as it is asked how many events there are ([`clumsily`]).
    static CLUMSY: Cell<bool> = const { Cell::new(false) };
}

/// The system's allocator, but for the audio thread, which may not call it; it counts the bytes
/// that the process has.
struct Watch;

/// How many bytes the process has of it.
static HELD: AtomicUsize = AtomicUsize::new(0);

/// The bytes that the process has allocated and not freed.
pub fn held() -> usize {
    HELD.load(Ordering::Relaxed)
}

/// The most bytes that one allocation may have, more than any test needs: what a plugin asks for
/// beyond them it is not given, whatever the system would do.
pub const MOST: usize = 1 << 32;

static ASKED: AtomicUsize = AtomicUsize::new(0);

/// The bytes of the largest allocation that the process has asked for, given or not.
pub fn largest() -> usize {
    ASKED.load(Ordering::Relaxed)
}

/// Counts an allocation in the place of another, of no bytes where there was none; false where it
/// is more than [`MOST`].
fn counted_in(bytes: usize, freed: usize) -> bool {
    ASKED.fetch_max(bytes, Ordering::Relaxed);
    if bytes > MOST {
        return false;
    }
    HELD.fetch_add(bytes, Ordering::Relaxed);
    HELD.fetch_sub(freed, Ordering::Relaxed);
    true
}

#[global_allocator]
static ALLOCATOR: Watch = Watch;

/// Ends the process, and says where, if the thread may not call an allocator; but leaves the
/// canary to the sanitizer, where the tests are built for it. It ends with a status and not by a
/// signal, since a desktop reports that as a crash, and the canary ends so in every run.
fn watch(call: &str) {
    if CLUMSY.get() && cfg!(keptone_rtsan) {
        return;
    }
    // One that panics allocates as it says why, and the process ends with that by itself.
    if !std::thread::panicking() && WATCHED.replace(false) {
        let trace = Backtrace::force_capture();
        eprintln!("the audio thread {call}:\n{trace}");
        std::process::exit(1);
    }
}

// SAFETY: every call is the system allocator's, with the arguments that it was given, or gives
// no memory.
unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        watch("allocates");
        if !counted_in(layout.size(), 0) {
            return ptr::null_mut();
        }
        // SAFETY: the caller's.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, memory: *mut u8, layout: Layout) {
        watch("frees");
        HELD.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's.
        unsafe { System.dealloc(memory, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        watch("allocates");
        if !counted_in(layout.size(), 0) {
            return ptr::null_mut();
        }
        // SAFETY: the caller's.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, memory: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        watch("allocates");
        if !counted_in(size, layout.size()) {
            return ptr::null_mut();
        }
        // SAFETY: the caller's.
        unsafe { System.realloc(memory, layout, size) }
    }
}

/// Calls the plugin as the audio thread, which may not allocate while it is in it.
pub fn audio<R>(call: impl FnOnce() -> R) -> R {
    let role = ROLE.replace(Role::Audio);
    WATCHED.set(true);
    let result = call();
    WATCHED.set(false);
    ROLE.set(role);
    result
}

/// Calls the plugin as a thread that is neither the main one nor the audio thread.
pub fn elsewhere<R>(call: impl FnOnce() -> R) -> R {
    let role = ROLE.replace(Role::Other);
    let result = call();
    ROLE.set(role);
    result
}

/// Has the host allocate inside the plugin's functions, as it is asked how many events there are:
/// what the watchers of the audio thread are to find.
pub fn clumsily<R>(call: impl FnOnce() -> R) -> R {
    CLUMSY.set(true);
    let result = call();
    CLUMSY.set(false);
    result
}

/// The sanitizer's switch for a thread, as its runtime has it (`rtsan_interface.h`).
#[cfg(keptone_rtsan)]
mod sanitizer {
    unsafe extern "C" {
        #[link_name = "__rtsan_disable"]
        fn disable();
        #[link_name = "__rtsan_enable"]
        fn enable();
    }

    /// Runs what it is not to watch.
    pub fn unwatched<R>(call: impl FnOnce() -> R) -> R {
        // SAFETY: a function without arguments, which counts itself until the one below.
        unsafe { disable() };
        let result = call();
        // SAFETY: as above.
        unsafe { enable() };
        result
    }
}

#[cfg(not(keptone_rtsan))]
mod sanitizer {
    /// Runs what there is no sanitizer to watch.
    pub fn unwatched<R>(call: impl FnOnce() -> R) -> R {
        call()
    }
}

/// Which of the threads calls.
pub fn role() -> Role {
    ROLE.get()
}

/// Whether the host is to allocate where it may not ([`clumsily`]).
pub fn is_clumsy() -> bool {
    CLUMSY.get()
}

/// What a function of the host's does, which may allocate whoever calls it.
pub fn hosted<R>(call: impl FnOnce() -> R) -> R {
    let watched = WATCHED.replace(false);
    let result = sanitizer::unwatched(call);
    WATCHED.set(watched);
    result
}
