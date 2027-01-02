// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The library's entries, which a host looks for by their names, and the factory of its one class.

use core::ffi::{CStr, c_char, c_void};

use crate::abi::{self, FUnknown, FUnknownVtbl, IPluginFactory3, IPluginFactory3Vtbl, Tresult, Tuid};
use crate::instance::Instance;
use crate::object::Face;
use crate::text::{ascii, units};

#[cfg(not(any(windows, target_os = "macos")))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod win32;

/// The plugin's identifier, the UUID of version 5 \[RFC-9562\] of `keptone.yumakakei.jp` among the
/// domain names, 84895621-bf18-524d-be03-f9a08f1781b8, which never changes.
pub const CLASS: Tuid = abi::uid([0x8489_5621, 0xbf18_524d, 0xbe03_f9a0, 0x8f17_81b8]);

const NAME: &str = "Keptone";
const VENDOR: &str = "Yuma Kakei";
const PAGE: &str = env!("CARGO_PKG_REPOSITORY");
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The factory's table.
static TABLE: IPluginFactory3Vtbl = IPluginFactory3Vtbl {
    unknown: FUnknownVtbl {
        query_interface: Some(query_interface),
        add_ref: Some(add_ref),
        release: Some(release),
    },
    get_factory_info: Some(get_factory_info),
    count_classes: Some(count_classes),
    get_class_info: Some(get_class_info),
    create_instance: Some(create_instance),
    get_class_info2: Some(get_class_info2),
    get_class_info_unicode: Some(get_class_info_unicode),
    set_host_context: Some(set_host_context),
};

/// The factory, which is there for as long as the library is, whoever holds it.
static FACTORY: Face<IPluginFactory3Vtbl> = Face::new(&TABLE);

/// The factory, for a host that has loaded the library.
#[must_use]
#[unsafe(export_name = "GetPluginFactory")]
pub extern "system" fn factory() -> *mut IPluginFactory3 {
    (&raw const FACTORY).cast::<IPluginFactory3>().cast_mut()
}

/// The factory's other interfaces, which are itself.
unsafe extern "system" fn query_interface(
    this: *mut c_void,
    asked: *const c_char,
    object: *mut *mut c_void,
) -> Tresult {
    if object.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    // SAFETY: null, or an identifier of a host's.
    let asked = unsafe { asked.cast::<Tuid>().as_ref() };
    let own = [
        abi::FUNKNOWN,
        abi::IPLUGIN_FACTORY,
        abi::IPLUGIN_FACTORY2,
        abi::IPLUGIN_FACTORY3,
    ];
    let known = asked.is_some_and(|asked| own.contains(asked));
    // SAFETY: the host's room for it.
    unsafe { object.write(if known { this } else { core::ptr::null_mut() }) };
    if known { abi::OK } else { abi::NO_INTERFACE }
}

/// It counts no holders, since it outlives them all.
unsafe extern "system" fn add_ref(_: *mut c_void) -> u32 {
    1
}

/// Nor does it lose any.
unsafe extern "system" fn release(_: *mut c_void) -> u32 {
    1
}

/// Who made the library.
unsafe extern "system" fn get_factory_info(_: *mut c_void, info: *mut abi::PFactoryInfo) -> Tresult {
    if info.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    let made = abi::PFactoryInfo {
        vendor: ascii(VENDOR),
        url: ascii(PAGE),
        email: ascii(""),
        flags: abi::FACTORY_IS_UNICODE,
    };
    // SAFETY: the host's room for it.
    unsafe { info.write(made) };
    abi::OK
}

/// The library has one class.
unsafe extern "system" fn count_classes(_: *mut c_void) -> i32 {
    1
}

/// What the class at a place is, where a host has room for it.
///
/// # Safety
///
/// The pointer is null, or to room for such a structure.
unsafe fn describe<T>(place: i32, info: *mut T, class: impl FnOnce() -> T) -> Tresult {
    if place != 0 || info.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    // SAFETY: the caller's.
    unsafe { info.write(class()) };
    abi::OK
}

unsafe extern "system" fn get_class_info(_: *mut c_void, place: i32, info: *mut abi::PClassInfo) -> Tresult {
    let class = || abi::PClassInfo {
        cid: CLASS,
        cardinality: abi::MANY_INSTANCES,
        category: ascii(text(abi::AUDIO_EFFECT_CLASS)),
        name: ascii(NAME),
    };
    // SAFETY: the host's room for it.
    unsafe { describe(place, info, class) }
}

unsafe extern "system" fn get_class_info2(_: *mut c_void, place: i32, info: *mut abi::PClassInfo2) -> Tresult {
    let class = || abi::PClassInfo2 {
        cid: CLASS,
        cardinality: abi::MANY_INSTANCES,
        category: ascii(text(abi::AUDIO_EFFECT_CLASS)),
        name: ascii(NAME),
        // Its component and its controller are one object, which lie in one process.
        class_flags: 0,
        sub_categories: ascii(text(abi::INSTRUMENT_SYNTH)),
        vendor: ascii(VENDOR),
        version: ascii(VERSION),
        sdk_version: ascii(text(abi::SDK_VERSION)),
    };
    // SAFETY: the host's room for it.
    unsafe { describe(place, info, class) }
}

unsafe extern "system" fn get_class_info_unicode(_: *mut c_void, place: i32, info: *mut abi::PClassInfoW) -> Tresult {
    let class = || abi::PClassInfoW {
        cid: CLASS,
        cardinality: abi::MANY_INSTANCES,
        category: ascii(text(abi::AUDIO_EFFECT_CLASS)),
        name: units(NAME),
        class_flags: 0,
        sub_categories: ascii(text(abi::INSTRUMENT_SYNTH)),
        vendor: units(VENDOR),
        version: units(VERSION),
        sdk_version: units(text(abi::SDK_VERSION)),
    };
    // SAFETY: the host's room for it.
    unsafe { describe(place, info, class) }
}

/// One of the interface's own strings.
fn text(string: &'static CStr) -> &'static str {
    string.to_str().unwrap_or_default()
}

/// An instance of the class of an identifier, by its interface of another.
unsafe extern "system" fn create_instance(
    _: *mut c_void,
    class: *const c_char,
    interface: *const c_char,
    object: *mut *mut c_void,
) -> Tresult {
    if object.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    // SAFETY: the host's room for a pointer.
    unsafe { object.write(core::ptr::null_mut()) };
    // SAFETY: null, or an identifier of the host's.
    if unsafe { class.cast::<Tuid>().as_ref() } != Some(&CLASS) {
        return abi::NO_INTERFACE;
    }
    // SAFETY: as above, and the host's room for a pointer.
    unsafe { Instance::make(interface, object) }
}

/// The host, of which the factory asks nothing.
unsafe extern "system" fn set_host_context(_: *mut c_void, _: *mut FUnknown) -> Tresult {
    abi::OK
}
