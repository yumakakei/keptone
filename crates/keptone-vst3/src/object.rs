// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//! Objects that a host holds by their interfaces, each interface by the pointer to a field of the
//! object, which goes once nobody holds it any more.

use core::ffi::{c_char, c_void};
use core::fmt;
use core::ops::Deref;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::abi::{self, FUnknownVtbl, Interface, Tresult, Tuid};

/// An interface of Keptone's own, whose table is one of the library's.
#[repr(transparent)]
#[derive(Debug)]
pub(crate) struct Face<T: 'static>(Interface<T>);

// SAFETY: whoever has it only reads its pointer, which is to a table that is there for as long as the
// library is and that nobody writes.
unsafe impl<T: Sync> Sync for Face<T> {}
// SAFETY: as above.
unsafe impl<T: Sync> Send for Face<T> {}

impl<T> Face<T> {
    /// One with a table.
    pub(crate) const fn new(table: &'static T) -> Self {
        Self(Interface {
            vtbl: core::ptr::from_ref(table).cast_mut(),
        })
    }
}

/// An object with interfaces.
///
/// # Safety
///
/// For each identifier the list says how many bytes the field that is its interface lies behind the
/// object, whose memory is a box's.
pub(crate) unsafe trait Object: Send + Sync + Sized + 'static {
    /// The interfaces, those that are the beginning of another among them.
    const FACES: &'static [(Tuid, usize)];

    /// How many hold it.
    fn holders(&self) -> &AtomicU32;
}

/// The object of the pointer to one of its interfaces, none where that is null.
///
/// # Safety
///
/// The pointer is null, or one to the interface that lies so many bytes behind such an object, which
/// someone holds.
pub(crate) unsafe fn of<'a, T: Object, const FACE: usize>(face: *mut c_void) -> Option<&'a T> {
    if face.is_null() {
        return None;
    }
    // SAFETY: the caller's; the pointer came of one to the whole object.
    let object = unsafe { face.byte_sub(FACE) };
    // SAFETY: as above.
    unsafe { object.cast::<T>().as_ref() }
}

/// A holder of an object.
pub(crate) struct Own<T: Object>(NonNull<T>);

// SAFETY: an object is every thread's, and whichever lets go of it last lets it go.
unsafe impl<T: Object> Send for Own<T> {}
// SAFETY: as above.
unsafe impl<T: Object> Sync for Own<T> {}

impl<T: Object> Own<T> {
    /// The holder of a new object, which counts one.
    pub(crate) fn new(object: T) -> Self {
        Self(NonNull::from(Box::leak(Box::new(object))))
    }

    /// The pointer to the object, which is that of the interface that lies first in it.
    pub(crate) const fn raw(&self) -> *mut T {
        self.0.as_ptr()
    }

    /// Another holder of the object of the pointer to one of its interfaces, none where that is null.
    ///
    /// # Safety
    ///
    /// As [`of`] has it.
    pub(crate) unsafe fn of<const FACE: usize>(face: *mut c_void) -> Option<Self> {
        // SAFETY: the caller's.
        let object = unsafe { of::<T, FACE>(face) }?;
        object.holders().fetch_add(1, Ordering::Relaxed);
        // SAFETY: as above.
        let raw = unsafe { face.byte_sub(FACE) };
        NonNull::new(raw.cast()).map(Self)
    }
}

impl<T: Object> Clone for Own<T> {
    fn clone(&self) -> Self {
        self.holders().fetch_add(1, Ordering::Relaxed);
        Self(self.0)
    }
}

impl<T: Object> Deref for Own<T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: the object lives, whose holder this is.
        unsafe { self.0.as_ref() }
    }
}

impl<T: Object> Drop for Own<T> {
    fn drop(&mut self) {
        // SAFETY: as above, and this is no holder from here on.
        unsafe { let_go(self.0.as_ptr()) };
    }
}

impl<T: Object> fmt::Debug for Own<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Own").field(&self.0).finish()
    }
}

/// One holder less, with the last of whom the object goes; how many there are left.
///
/// # Safety
///
/// The pointer is one of the object's own box, which its caller holds and does not use again.
pub(crate) unsafe fn let_go<T: Object>(raw: *mut T) -> u32 {
    // SAFETY: the caller's.
    let left = unsafe { &*raw }.holders().fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the pointer of the box, which nobody holds any longer.
        drop(unsafe { Box::from_raw(raw) });
    }
    left
}

/// The three functions of the interface that lies so many bytes behind an object.
pub(crate) const fn unknown<T: Object, const FACE: usize>() -> FUnknownVtbl {
    FUnknownVtbl {
        query_interface: Some(query_interface::<T, FACE>),
        add_ref: Some(add_ref::<T, FACE>),
        release: Some(release::<T, FACE>),
    }
}

/// Any thread: another interface, whose holder the caller then is.
pub(crate) unsafe extern "system" fn query_interface<T: Object, const FACE: usize>(
    face: *mut c_void,
    asked: *const c_char,
    object: *mut *mut c_void,
) -> Tresult {
    if face.is_null() || object.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    // SAFETY: null, or an identifier of the host's.
    let asked = unsafe { asked.cast::<Tuid>().as_ref() };
    let found = T::FACES.iter().find(|(id, _)| Some(id) == asked);
    let Some(&(_, other)) = found else {
        // SAFETY: the host's room for a pointer.
        unsafe { object.write(core::ptr::null_mut()) };
        return abi::NO_INTERFACE;
    };
    // SAFETY: the host gives back what it was given.
    unsafe { add_ref::<T, FACE>(face) };
    // SAFETY: as above, a pointer that came of one to the whole object.
    let whole = unsafe { face.byte_sub(FACE) };
    // SAFETY: the interface lies in the object.
    let other = unsafe { whole.byte_add(other) };
    // SAFETY: the host's room for a pointer.
    unsafe { object.write(other) };
    abi::OK
}

/// Any thread: one holder more.
unsafe extern "system" fn add_ref<T: Object, const FACE: usize>(face: *mut c_void) -> u32 {
    // SAFETY: the host gives back what it was given.
    let object = unsafe { of::<T, FACE>(face) };
    object.map_or(0, |object| object.holders().fetch_add(1, Ordering::Relaxed) + 1)
}

/// Any thread: one less.
unsafe extern "system" fn release<T: Object, const FACE: usize>(face: *mut c_void) -> u32 {
    if face.is_null() {
        return 0;
    }
    // SAFETY: the host gives back what it was given.
    let whole = unsafe { face.byte_sub(FACE) };
    // SAFETY: as above, a pointer that came of one to the whole object.
    unsafe { let_go(whole.cast::<T>()) }
}
