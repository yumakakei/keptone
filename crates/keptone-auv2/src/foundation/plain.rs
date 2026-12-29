// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What stands in the place of CoreFoundation where there is none: objects of Rust's, each behind a
//! pointer that an [`Arc`] has given, with the functions of [`keptone_sys::foundation`], and a run
//! loop for each thread, whose timers are called where a test turns it.

use core::cell::RefCell;
use core::fmt;
use std::sync::{Arc, Weak};

use keptone_sys::foundation::{CfArray, CfData, CfDictionary, CfNumber, CfString, CfType};

/// An object, which knows of what kind it is.
#[derive(Debug)]
enum Object {
    Text(String),
    Number(i32),
    Data(Vec<u8>),
    Array(Vec<Arc<Self>>),
    Dictionary(Vec<(String, Arc<Self>)>),
}

/// A new object behind a pointer, which the caller holds.
fn raw<T>(object: Object) -> *const T {
    Arc::into_raw(Arc::new(object)).cast()
}

/// The object of a pointer, none where it is null.
///
/// # Safety
///
/// The pointer is null, or one to an object that someone holds for as long as the reference is
/// used.
unsafe fn object<'a, T>(raw: *const T) -> Option<&'a Object> {
    // SAFETY: the caller's; every object here is one of these.
    unsafe { raw.cast::<Object>().as_ref() }
}

/// One more who holds an object.
///
/// # Safety
///
/// The pointer is one to an object that someone holds for as long as the call takes.
unsafe fn held<T>(raw: *const T) -> Arc<Object> {
    let raw = raw.cast::<Object>();
    // SAFETY: the caller's; the pointer is an `Arc`'s.
    unsafe { Arc::increment_strong_count(raw) };
    // SAFETY: as above, with the count that has just been added.
    unsafe { Arc::from_raw(raw) }
}

pub(super) unsafe fn release(object: *const CfType) {
    if !object.is_null() {
        // SAFETY: the caller's, whose count it is; the pointer is an `Arc`'s.
        unsafe { Arc::decrement_strong_count(object.cast::<Object>()) };
    }
}

pub(super) fn text(text: &str) -> *const CfString {
    raw(Object::Text(text.to_owned()))
}

pub(super) unsafe fn read_text(text: *const CfString) -> Option<String> {
    // SAFETY: the caller's.
    match unsafe { object(text) }? {
        Object::Text(text) => Some(text.clone()),
        _ => None,
    }
}

pub(super) fn number(value: i32) -> *const CfNumber {
    raw(Object::Number(value))
}

pub(super) unsafe fn read_number(number: *const CfNumber) -> Option<i32> {
    // SAFETY: the caller's.
    match unsafe { object(number) }? {
        Object::Number(value) => Some(*value),
        _ => None,
    }
}

pub(super) fn data(bytes: &[u8]) -> *const CfData {
    raw(Object::Data(bytes.to_vec()))
}

pub(super) unsafe fn read_data(data: *const CfData) -> Option<Vec<u8>> {
    // SAFETY: the caller's.
    match unsafe { object(data) }? {
        Object::Data(bytes) => Some(bytes.clone()),
        _ => None,
    }
}

pub(super) unsafe fn array(items: &[*const CfType]) -> *const CfArray {
    // SAFETY: the caller's.
    let hold = |&item: &*const CfType| unsafe { held(item) };
    raw(Object::Array(items.iter().map(hold).collect()))
}

pub(super) unsafe fn items(array: *const CfArray) -> Option<Vec<*const CfType>> {
    // SAFETY: the caller's.
    match unsafe { object(array) }? {
        Object::Array(items) => Some(items.iter().map(|item| Arc::as_ptr(item).cast()).collect()),
        _ => None,
    }
}

pub(super) unsafe fn dictionary(entries: &[(*const CfString, *const CfType)]) -> *const CfDictionary {
    let entry = |&(key, value): &(*const CfString, *const CfType)| {
        // SAFETY: the caller's.
        let key = unsafe { read_text(key) }.unwrap_or_default();
        // SAFETY: as above.
        (key, unsafe { held(value) })
    };
    raw(Object::Dictionary(entries.iter().map(entry).collect()))
}

pub(super) unsafe fn entry(dictionary: *const CfDictionary, key: *const CfString) -> *const CfType {
    // SAFETY: the caller's.
    let (Some(Object::Dictionary(entries)), Some(key)) = (unsafe { object(dictionary) }, unsafe { read_text(key) })
    else {
        return core::ptr::null();
    };
    let found = entries.iter().find(|(name, _)| *name == key);
    found.map_or(core::ptr::null(), |(_, value)| Arc::as_ptr(value).cast())
}

/// What a timer calls.
type Call = dyn Fn() + Send + Sync;

thread_local! {
    /// The timers of the thread's loop, of those that are still there.
    static TIMERS: RefCell<Vec<Weak<Call>>> = const { RefCell::new(Vec::new()) };
}

/// A timer of the run loop of the thread that has made it, which goes with this.
pub struct Timer {
    /// It is there for as long as this is.
    _call: Arc<Call>,
}

impl fmt::Debug for Timer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Timer")
    }
}

impl Timer {
    /// One that calls a function about something each time that the loop is turned.
    #[must_use]
    pub fn every<T: Send + Sync + 'static>(_: f64, about: Arc<T>, call: fn(&T)) -> Option<Self> {
        let call: Arc<Call> = Arc::new(move || call(&about));
        TIMERS.with_borrow_mut(|timers| {
            timers.retain(|timer| timer.strong_count() > 0);
            timers.push(Arc::downgrade(&call));
        });
        Some(Self { _call: call })
    }
}

/// Turns the calling thread's run loop once: the time of each of its timers has come.
pub fn turn() {
    let calls: Vec<Arc<Call>> = TIMERS.with_borrow_mut(|timers| {
        timers.retain(|timer| timer.strong_count() > 0);
        timers.iter().filter_map(Weak::upgrade).collect()
    });
    for call in calls {
        call();
    }
}
