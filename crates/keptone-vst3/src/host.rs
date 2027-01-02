// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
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

use keptone_host::edits::Edit;
use keptone_rt::open;

use crate::abi::{
    self, FUnknown, IComponentHandler, IComponentHandler2Vtbl, IComponentHandler3Vtbl, IComponentHandlerVtbl,
    IHostApplicationVtbl, IPlugView, IUnitHandlerVtbl, IWaylandHostVtbl, Interface, Tuid,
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
pub(crate) struct Held<T>(NonNull<Interface<T>>);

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
    pub(crate) unsafe fn of(raw: *mut Interface<T>) -> Option<Self> {
        // Not one of its holders, but what makes one.
        let known = ManuallyDrop::new(Self(NonNull::new(raw)?));
        Some(Self::clone(&known))
    }

    /// The pointer that its functions are given.
    pub(crate) const fn raw(&self) -> *mut c_void {
        self.0.as_ptr().cast()
    }

    /// The three functions with which its table begins.
    fn unknown(&self) -> Option<abi::FUnknownVtbl> {
        // SAFETY: the object lives, whose holder this is, and every table begins with them.
        unsafe { table(self.0.as_ptr().cast::<FUnknown>()) }
    }

    /// All of its functions.
    pub(crate) fn table(&self) -> Option<T>
    where
        T: Copy,
    {
        // SAFETY: the object lives, whose holder this is.
        unsafe { table(self.0.as_ptr()) }
    }

    /// Another interface of the same object's, whose table is the one of its identifier.
    pub(crate) fn other<U>(&self, id: &Tuid) -> Option<Held<U>> {
        let query = self.unknown()?.query_interface?;
        let mut object = core::ptr::null_mut();
        // SAFETY: the object lives, whose holder this is, and here is room for a pointer.
        let result = unsafe { query(self.raw(), id.as_ptr(), &raw mut object) };
        // The object has counted this holder. What comes with another result is none.
        NonNull::new(object.cast()).filter(|_| result == abi::OK).map(Held)
    }
}

/// What a host gives the controller, by which it is told of what has changed.
#[derive(Debug, Clone)]
struct Handlers {
    first: Held<IComponentHandlerVtbl>,
    second: Option<Held<IComponentHandler2Vtbl>>,
    third: Option<Held<IComponentHandler3Vtbl>>,
    units: Option<Held<IUnitHandlerVtbl>>,
}

/// A host, which hears nothing until it has given the controller its handler.
#[derive(Debug, Default)]
pub(crate) struct Host {
    handlers: Mutex<Option<Handlers>>,
    /// What it is to its plugins, from the instance's beginning to its end.
    application: Mutex<Option<Held<IHostApplicationVtbl>>>,
}

impl Host {
    /// Takes what the host gives an instance as it begins, or none at its end.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to an interface of the host's.
    pub(crate) unsafe fn begin(&self, context: *mut FUnknown) {
        // SAFETY: the caller's.
        let application = unsafe { Held::of(context) }.and_then(|context| context.other(&abi::IHOST_APPLICATION));
        let before = open(&self.application).map(|mut held| core::mem::replace(&mut *held, application));
        // It is let go of once nothing here is in use any longer.
        drop(before);
    }

    /// The compositor of Wayland's that it is to its plugins, if it is one.
    pub(crate) fn wayland(&self) -> Option<Held<IWaylandHostVtbl>> {
        let application = open(&self.application)?.clone()?;
        let create = application.table()?.create_instance?;
        let (mut id, mut object) = (abi::IWAYLAND_HOST, core::ptr::null_mut());
        let id = id.as_mut_ptr();
        // SAFETY: the host's object lives, whose holder this is, and here is room for a pointer.
        let result = unsafe { create(application.raw(), id, id, &raw mut object) };
        // The object has counted this holder. What comes with another result is none.
        NonNull::new(object.cast()).filter(|_| result == abi::OK).map(Held)
    }

    /// Takes the host's handler, in the place of the one before, or none.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to such an interface of the host's.
    pub(crate) unsafe fn meet(&self, raw: *mut IComponentHandler) {
        // SAFETY: the caller's.
        let handlers = unsafe { Held::of(raw) }.map(|first| Handlers {
            second: first.other(&abi::ICOMPONENT_HANDLER2),
            third: first.other(&abi::ICOMPONENT_HANDLER3),
            units: first.other(&abi::IUNIT_HANDLER),
            first,
        });
        let before = open(&self.handlers).map(|mut held| core::mem::replace(&mut *held, handlers));
        // It is let go of once nothing here is in use any longer.
        drop(before);
    }

    /// Its handlers, held for a call, in which it may well give another.
    fn handlers(&self) -> Option<Handlers> {
        open(&self.handlers)?.clone()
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

    /// Tells it what a user does to a parameter in the editor, which it records, and which it sends the
    /// processor as its own word.
    pub(crate) fn edit(&self, edit: Edit) {
        let Some(Handlers { first, .. }) = self.handlers() else {
            return;
        };
        let (Some(table), id) = (first.table(), edit.parameter().id().bits()) else {
            return;
        };
        match edit {
            Edit::Begin(_) => {
                if let Some(begin) = table.begin_edit {
                    // SAFETY: the host's object lives, whose holder this is, and this is the main thread.
                    unsafe { begin(first.raw(), id) };
                }
            }
            Edit::Value(parameter, value) => {
                if let Some(perform) = table.perform_edit {
                    // SAFETY: as above.
                    unsafe { perform(first.raw(), id, parameter.normalized(value)) };
                }
            }
            Edit::End(_) => {
                if let Some(end) = table.end_edit {
                    // SAFETY: as above.
                    unsafe { end(first.raw(), id) };
                }
            }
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

    /// Has it show its own menu of a parameter at a place in a view of the plugin's, where it has one
    /// \[VST3-CONTEXT-MENU\], during which it may do anything: nothing of the plugin's is held meanwhile.
    pub(crate) fn show_menu(&self, view: *mut IPlugView, id: u32, [x, y]: [i32; 2]) {
        let Some(third) = self.handlers().and_then(|handlers| handlers.third) else {
            return;
        };
        let Some(create) = third.table().and_then(|table| table.create_context_menu) else {
            return;
        };
        // SAFETY: the host's object lives, whose holder this is, and so does the view; and this is the main thread.
        let menu = unsafe { create(third.raw(), view, &raw const id) };
        // The menu has counted this holder.
        if let Some(menu) = NonNull::new(menu).map(Held)
            && let Some(popup) = menu.table().and_then(|table| table.popup)
        {
            // SAFETY: the menu lives, whose holder this is, and this is the main thread.
            unsafe { popup(menu.raw(), x, y) };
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
