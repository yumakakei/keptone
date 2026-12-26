// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The host, as the plugin's main thread calls it.

use core::ffi::c_void;
use core::fmt;
use core::mem::ManuallyDrop;
use core::ptr::NonNull;
use std::sync::Mutex;

use keptone_rt::open;

use crate::abi::{
    self, FUnknown, IComponentHandler, IComponentHandler2Vtbl, IComponentHandlerVtbl, IUnitHandlerVtbl, Interface, Tuid,
};

/// The table of an interface of the host's, none where a pointer on the way to it is null.
///
/// # Safety
///
/// The pointer is null, or one to an interface that lives, whose table begins with the functions of
/// `T`.
pub(crate) unsafe fn table<T: Copy>(raw: *mut Interface<T>) -> Option<T> {
    // SAFETY: the caller's.
    let interface = unsafe { raw.as_ref() }?;
    // SAFETY: an interface that lives points at its table.
    unsafe { interface.vtbl.as_ref() }.copied()
}

/// An interface of the host's, of whose object Keptone is a holder for as long as this is there.
struct Held<T>(NonNull<Interface<T>>);

// SAFETY: the pointer is the host's, whose functions the interface has the main thread call, on
// which the plugin's functions that call those are.
unsafe impl<T> Send for Held<T> {}

impl<T> fmt::Debug for Held<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Held").field(&self.0).finish()
    }
}

impl<T> Clone for Held<T> {
    fn clone(&self) -> Self {
        if let Some(add) = self.unknown().and_then(|table| table.add_ref) {
            // SAFETY: the object lives, whose holder this is.
            unsafe { add(self.raw()) };
        }
        Self(self.0)
    }
}

impl<T> Drop for Held<T> {
    fn drop(&mut self) {
        if let Some(release) = self.unknown().and_then(|table| table.release) {
            // SAFETY: as above, and this is no holder from here on.
            unsafe { release(self.raw()) };
        }
    }
}

impl<T> Held<T> {
    /// Another holder of an interface that someone else holds, none where the pointer is null.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to an interface that lives, whose table is a `T`.
    unsafe fn of(raw: *mut Interface<T>) -> Option<Self> {
        // Not one of its holders, but what makes one.
        let known = ManuallyDrop::new(Self(NonNull::new(raw)?));
        Some(Self::clone(&known))
    }

    /// The pointer that its functions are given.
    const fn raw(&self) -> *mut c_void {
        self.0.as_ptr().cast()
    }

    /// The three functions with which its table begins.
    fn unknown(&self) -> Option<abi::FUnknownVtbl> {
        // SAFETY: the object lives, whose holder this is, and every table begins with them.
        unsafe { table(self.0.as_ptr().cast::<FUnknown>()) }
    }

    /// All of its functions.
    fn table(&self) -> Option<T>
    where
        T: Copy,
    {
        // SAFETY: the object lives, whose holder this is.
        unsafe { table(self.0.as_ptr()) }
    }

    /// Another interface of the same object's, whose table is the one of its identifier.
    fn other<U>(&self, id: &Tuid) -> Option<Held<U>> {
        let query = self.unknown()?.query_interface?;
        let mut object = core::ptr::null_mut();
        // SAFETY: the object lives, whose holder this is, and here is room for a pointer.
        let result = unsafe { query(self.raw(), id.as_ptr(), &raw mut object) };
        // The object has counted this holder.
        (result == abi::OK).then_some(Held(NonNull::new(object.cast())?))
    }
}

/// What a host gives the controller, by which it is told of what has changed.
#[derive(Debug, Clone)]
struct Handlers {
    first: Held<IComponentHandlerVtbl>,
    second: Option<Held<IComponentHandler2Vtbl>>,
    units: Option<Held<IUnitHandlerVtbl>>,
}

/// A host, which hears nothing until it has given the controller its handler.
#[derive(Debug, Default)]
pub(crate) struct Host(Mutex<Option<Handlers>>);

impl Host {
    /// Takes the host's handler, in the place of the one before, or none.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to such an interface of the host's.
    pub(crate) unsafe fn meet(&self, raw: *mut IComponentHandler) {
        // SAFETY: the caller's.
        let handlers = unsafe { Held::of(raw) }.map(|first| Handlers {
            second: first.other(&abi::ICOMPONENT_HANDLER2),
            units: first.other(&abi::IUNIT_HANDLER),
            first,
        });
        let before = open(&self.0).map(|mut held| core::mem::replace(&mut *held, handlers));
        // It is let go of once nothing here is in use any longer.
        drop(before);
    }

    /// Its handlers, held for a call, in which it may well give another.
    fn handlers(&self) -> Option<Handlers> {
        open(&self.0)?.clone()
    }

    /// Tells it what of the plugin is others than it was, [`abi::PARAM_VALUES_CHANGED`] and its like.
    pub(crate) fn restart(&self, flags: i32) {
        if let Some(Handlers { first, .. }) = self.handlers()
            && let Some(restart) = first.table().and_then(|table| table.restart_component)
        {
            // SAFETY: the host's object lives, whose holder this is, and this is the main thread.
            unsafe { restart(first.raw(), flags) };
        }
    }

    /// Tells it that the state has changed though no parameter has.
    pub(crate) fn mark_dirty(&self) {
        if let Some(second) = self.handlers().and_then(|handlers| handlers.second)
            && let Some(set_dirty) = second.table().and_then(|table| table.set_dirty)
        {
            // SAFETY: as above.
            unsafe { set_dirty(second.raw(), 1) };
        }
    }

    /// Tells it that the programs of a list have other names.
    pub(crate) fn renamed(&self, list: i32) {
        if let Some(units) = self.handlers().and_then(|handlers| handlers.units)
            && let Some(notify) = units.table().and_then(|table| table.notify_program_list_change)
        {
            // SAFETY: as above.
            unsafe { notify(units.raw(), list, abi::ALL_PROGRAMS) };
        }
    }
}
