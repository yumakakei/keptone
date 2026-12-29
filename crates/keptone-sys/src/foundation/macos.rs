// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! CoreFoundation of macOS (`CFBase.h`, `CFString.h`, `CFNumber.h`, `CFData.h`, `CFArray.h`,
//! `CFDictionary.h`, `CFRunLoop.h` and `CFDate.h` of its SDK).

use core::ffi::c_void;
use core::ptr::{self, NonNull};
use std::sync::Arc;

use super::{CfArray, CfData, CfDictionary, CfNumber, CfString, CfType};

/// Functions by which an array or a dictionary holds its objects, and by which it compares them.
#[repr(C)]
struct CallBacks {
    hidden: [u8; 0],
}

/// `CFRunLoopRef` and `CFRunLoopTimerRef`, to what nothing is known of.
#[repr(C)]
struct RunLoop {
    hidden: [u8; 0],
}

/// See [`RunLoop`].
#[repr(C)]
struct RunLoopTimer {
    hidden: [u8; 0],
}

/// `CFRange`.
#[repr(C)]
struct Range {
    location: isize,
    length: isize,
}

/// `CFRunLoopTimerContext`: what a timer is about, and how it is held.
#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: Option<unsafe extern "C" fn(*const c_void) -> *const c_void>,
    release: Option<unsafe extern "C" fn(*const c_void)>,
    copy_description: Option<unsafe extern "C" fn(*const c_void) -> *const CfString>,
}

/// `kCFStringEncodingUTF8`.
const UTF8: u32 = 0x0800_0100;
/// `kCFNumberSInt32Type`.
const SINT32: isize = 3;

// SAFETY: the declarations of CoreFoundation's headers. Those that are safe take nothing.
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    #[link_name = "kCFTypeArrayCallBacks"]
    static ARRAY_CALL_BACKS: CallBacks;
    #[link_name = "kCFTypeDictionaryKeyCallBacks"]
    static KEY_CALL_BACKS: CallBacks;
    #[link_name = "kCFTypeDictionaryValueCallBacks"]
    static VALUE_CALL_BACKS: CallBacks;
    #[link_name = "kCFRunLoopCommonModes"]
    static COMMON_MODES: *const CfString;

    #[link_name = "CFRelease"]
    fn cf_release(object: *const CfType);
    #[link_name = "CFGetTypeID"]
    fn type_of(object: *const CfType) -> usize;
    #[link_name = "CFStringGetTypeID"]
    safe fn string_type() -> usize;
    #[link_name = "CFNumberGetTypeID"]
    safe fn number_type() -> usize;
    #[link_name = "CFDataGetTypeID"]
    safe fn data_type() -> usize;
    #[link_name = "CFArrayGetTypeID"]
    safe fn array_type() -> usize;
    #[link_name = "CFDictionaryGetTypeID"]
    safe fn dictionary_type() -> usize;
    #[link_name = "CFStringCreateWithBytes"]
    fn string_create(
        allocator: *const c_void,
        bytes: *const u8,
        count: isize,
        encoding: u32,
        external: u8,
    ) -> *const CfString;
    #[link_name = "CFStringGetLength"]
    fn string_length(string: *const CfString) -> isize;
    #[link_name = "CFStringGetBytes"]
    fn string_bytes(
        string: *const CfString,
        range: Range,
        encoding: u32,
        loss: u8,
        external: u8,
        buffer: *mut u8,
        room: isize,
        used: *mut isize,
    ) -> isize;
    #[link_name = "CFNumberCreate"]
    fn number_create(allocator: *const c_void, kind: isize, value: *const c_void) -> *const CfNumber;
    #[link_name = "CFNumberGetValue"]
    fn number_value(number: *const CfNumber, kind: isize, value: *mut c_void) -> u8;
    #[link_name = "CFDataCreate"]
    fn data_create(allocator: *const c_void, bytes: *const u8, count: isize) -> *const CfData;
    #[link_name = "CFDataGetLength"]
    fn data_length(data: *const CfData) -> isize;
    #[link_name = "CFDataGetBytePtr"]
    fn data_bytes(data: *const CfData) -> *const u8;
    #[link_name = "CFArrayCreate"]
    fn array_create(
        allocator: *const c_void,
        items: *const *const CfType,
        count: isize,
        holds: *const CallBacks,
    ) -> *const CfArray;
    #[link_name = "CFArrayGetCount"]
    fn array_count(array: *const CfArray) -> isize;
    #[link_name = "CFArrayGetValueAtIndex"]
    fn array_item(array: *const CfArray, place: isize) -> *const CfType;
    #[link_name = "CFDictionaryCreate"]
    fn dictionary_create(
        allocator: *const c_void,
        keys: *const *const CfType,
        values: *const *const CfType,
        count: isize,
        holds_keys: *const CallBacks,
        holds_values: *const CallBacks,
    ) -> *const CfDictionary;
    #[link_name = "CFDictionaryGetValue"]
    fn dictionary_value(dictionary: *const CfDictionary, key: *const CfType) -> *const CfType;
    #[link_name = "CFAbsoluteTimeGetCurrent"]
    safe fn now() -> f64;
    #[link_name = "CFRunLoopGetMain"]
    safe fn main_loop() -> *mut RunLoop;
    #[link_name = "CFRunLoopTimerCreate"]
    fn timer_create(
        allocator: *const c_void,
        first: f64,
        interval: f64,
        flags: usize,
        order: isize,
        call: unsafe extern "C" fn(*mut RunLoopTimer, *mut c_void),
        context: *mut Context,
    ) -> *mut RunLoopTimer;
    #[link_name = "CFRunLoopAddTimer"]
    fn add_timer(run_loop: *mut RunLoop, timer: *mut RunLoopTimer, mode: *const CfString);
    #[link_name = "CFRunLoopTimerInvalidate"]
    fn invalidate(timer: *mut RunLoopTimer);
}

/// How many there are, as CoreFoundation counts them.
fn count(things: usize) -> Option<isize> {
    isize::try_from(things).ok()
}

/// Whether an object is one of a kind, by the kind's number.
///
/// # Safety
///
/// The pointer is null, or one to an object that someone holds for as long as the call takes.
unsafe fn is(object: *const CfType, kind: usize) -> bool {
    // SAFETY: the caller's.
    !object.is_null() && unsafe { type_of(object) } == kind
}

/// Lets go of an object, which goes with the last who holds it.
///
/// # Safety
///
/// The pointer is null, or one to an object that the caller holds and holds no longer after this.
pub unsafe fn release(object: *const CfType) {
    if !object.is_null() {
        // SAFETY: the caller's.
        unsafe { cf_release(object) };
    }
}

/// A new text, which the caller holds, or null where there is no memory for it.
#[must_use]
pub fn text(text: &str) -> *const CfString {
    let Some(bytes) = count(text.len()) else {
        return ptr::null();
    };
    // SAFETY: as many bytes as it says, of which it makes a copy.
    unsafe { string_create(ptr::null(), text.as_ptr(), bytes, UTF8, 0) }
}

/// What a text says, a question mark in the place of what no character is; none for what is no
/// text.
///
/// # Safety
///
/// The pointer is null, or one to an object that someone holds for as long as the call takes.
#[must_use]
pub unsafe fn read_text(text: *const CfString) -> Option<String> {
    // SAFETY: the caller's.
    if !unsafe { is(text.cast(), string_type()) } {
        return None;
    }
    // SAFETY: as above.
    let length = unsafe { string_length(text) };
    let whole = || Range { location: 0, length };
    let mut used = 0;
    // SAFETY: without a buffer it says how many bytes there are.
    unsafe { string_bytes(text, whole(), UTF8, b'?', 0, ptr::null_mut(), 0, &raw mut used) };
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(usize::try_from(used).ok()?).ok()?;
    bytes.resize(usize::try_from(used).ok()?, 0_u8);
    // SAFETY: a buffer of as many bytes as it said.
    unsafe { string_bytes(text, whole(), UTF8, b'?', 0, bytes.as_mut_ptr(), used, &raw mut used) };
    String::from_utf8(bytes).ok()
}

/// A new number, which the caller holds, or null where there is no memory for it.
#[must_use]
pub fn number(value: i32) -> *const CfNumber {
    // SAFETY: a number of the kind that it says.
    unsafe { number_create(ptr::null(), SINT32, (&raw const value).cast()) }
}

/// What a number is, none for what is none and for one that 32 bits do not hold as it is.
///
/// # Safety
///
/// As [`read_text`].
#[must_use]
pub unsafe fn read_number(number: *const CfNumber) -> Option<i32> {
    // SAFETY: the caller's.
    if !unsafe { is(number.cast(), number_type()) } {
        return None;
    }
    let mut value = 0_i32;
    // SAFETY: room for a number of the kind that it says.
    let whole = unsafe { number_value(number, SINT32, (&raw mut value).cast()) };
    (whole != 0).then_some(value)
}

/// New bytes, which the caller holds, or null where there is no memory for them.
#[must_use]
pub fn data(bytes: &[u8]) -> *const CfData {
    let Some(length) = count(bytes.len()) else {
        return ptr::null();
    };
    // SAFETY: as many bytes as it says, of which it makes a copy.
    unsafe { data_create(ptr::null(), bytes.as_ptr(), length) }
}

/// A copy of bytes, none for what is none, or where there is no memory for it.
///
/// # Safety
///
/// As [`read_text`].
#[must_use]
pub unsafe fn read_data(data: *const CfData) -> Option<Vec<u8>> {
    // SAFETY: the caller's.
    if !unsafe { is(data.cast(), data_type()) } {
        return None;
    }
    // SAFETY: as above.
    let length = usize::try_from(unsafe { data_length(data) }).ok()?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length).ok()?;
    if length > 0 {
        // SAFETY: as above.
        let raw = unsafe { data_bytes(data) };
        // SAFETY: as many bytes as it says, which lie there for as long as the object does.
        bytes.extend_from_slice(unsafe { core::slice::from_raw_parts(raw, length) });
    }
    Some(bytes)
}

/// A new array, which the caller holds and which holds its objects, or null where there is no memory
/// for it.
///
/// # Safety
///
/// Each pointer is one to an object that someone holds for as long as the call takes.
#[must_use]
pub unsafe fn array(items: &[*const CfType]) -> *const CfArray {
    let Some(length) = count(items.len()) else {
        return ptr::null();
    };
    // SAFETY: as many objects as it says, and the caller's.
    unsafe { array_create(ptr::null(), items.as_ptr(), length, &raw const ARRAY_CALL_BACKS) }
}

/// The objects of an array, which it goes on holding; none for what is no array.
///
/// # Safety
///
/// As [`read_text`].
#[must_use]
pub unsafe fn items(array: *const CfArray) -> Option<Vec<*const CfType>> {
    // SAFETY: the caller's.
    if !unsafe { is(array.cast(), array_type()) } {
        return None;
    }
    // SAFETY: as above.
    let length = unsafe { array_count(array) };
    // SAFETY: as above, for each of the places that there are.
    let item = |place| unsafe { array_item(array, place) };
    Some((0..length).map(item).collect())
}

/// A new dictionary, which the caller holds and which holds its keys and its objects, or null where
/// there is no memory for it.
///
/// # Safety
///
/// As [`array()`], for the keys too.
#[must_use]
pub unsafe fn dictionary(entries: &[(*const CfString, *const CfType)]) -> *const CfDictionary {
    let Some(length) = count(entries.len()) else {
        return ptr::null();
    };
    let keys: Vec<*const CfType> = entries.iter().map(|(key, _)| key.cast()).collect();
    let values: Vec<*const CfType> = entries.iter().map(|&(_, value)| value).collect();
    let (holds_keys, holds_values) = (&raw const KEY_CALL_BACKS, &raw const VALUE_CALL_BACKS);
    // SAFETY: as many of each as it says, and the caller's.
    unsafe {
        dictionary_create(
            ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            length,
            holds_keys,
            holds_values,
        )
    }
}

/// A dictionary's object under a key, which it goes on holding; null where it has none, and for what is no
/// dictionary.
///
/// # Safety
///
/// As [`read_text`], for the dictionary and for the key, which is not null.
#[must_use]
pub unsafe fn entry(dictionary: *const CfDictionary, key: *const CfString) -> *const CfType {
    // SAFETY: the caller's.
    if !unsafe { is(dictionary.cast(), dictionary_type()) } {
        return ptr::null();
    }
    // SAFETY: as above.
    unsafe { dictionary_value(dictionary, key.cast()) }
}

/// What a timer calls, and about what.
struct Called<T> {
    about: Arc<T>,
    call: fn(&T),
}

/// Whoever has this counts as one more who holds what a timer calls.
unsafe extern "C" fn retain_called<T>(info: *const c_void) -> *const c_void {
    // SAFETY: the pointer of an `Arc` that is still held.
    unsafe { Arc::increment_strong_count(info.cast::<Called<T>>()) };
    info
}

/// As one less.
unsafe extern "C" fn release_called<T>(info: *const c_void) {
    // SAFETY: as above, by the one who no longer holds it.
    unsafe { Arc::decrement_strong_count(info.cast::<Called<T>>()) };
}

/// The main thread, as the time has come.
unsafe extern "C" fn time_has_come<T>(_: *mut RunLoopTimer, info: *mut c_void) {
    // SAFETY: the timer holds it for as long as this takes, whoever lets go of the timer meanwhile.
    if let Some(called) = unsafe { info.cast::<Called<T>>().as_ref() } {
        (called.call)(&called.about);
    }
}

/// A timer of the main thread's run loop, which goes with this.
#[derive(Debug)]
pub struct Timer {
    raw: NonNull<c_void>,
}

// SAFETY: a run loop and its timers may be reached from any thread.
unsafe impl Send for Timer {}
// SAFETY: as above.
unsafe impl Sync for Timer {}

impl Timer {
    /// One that calls a function every so many seconds on the main thread, about something that it
    /// holds until it has gone and no call of it is under way; none where there is no memory for it.
    #[must_use]
    pub fn every<T: Send + Sync + 'static>(seconds: f64, about: Arc<T>, call: fn(&T)) -> Option<Self> {
        let called = Arc::new(Called { about, call });
        let mut context = Context {
            version: 0,
            info: Arc::as_ptr(&called).cast_mut().cast(),
            retain: Some(retain_called::<T>),
            release: Some(release_called::<T>),
            copy_description: None,
        };
        let (first, call) = (now() + seconds, time_has_come::<T>);
        // SAFETY: a context of version 0, of which it makes a copy that holds what it is about.
        let raw = unsafe { timer_create(ptr::null(), first, seconds, 0, 0, call, &raw mut context) };
        let timer = NonNull::new(raw)?;
        // SAFETY: the name of the modes, which is there from the start.
        let modes = unsafe { COMMON_MODES };
        // SAFETY: the main thread's loop, and the timer that has just been made.
        unsafe { add_timer(main_loop(), timer.as_ptr(), modes) };
        Some(Self { raw: timer.cast() })
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        // SAFETY: the timer, which this holds.
        unsafe { invalidate(self.raw.as_ptr().cast()) };
        // SAFETY: as above, and it holds it no longer.
        unsafe { cf_release(self.raw.as_ptr().cast_const().cast()) };
    }
}
