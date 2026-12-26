// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The library's entry, which a host looks for by its name, and the factory of its one plugin.

use core::ffi::{CStr, c_char, c_void};
use core::ptr;

use crate::abi;
use crate::instance::Instance;

/// What the plugin is, and its identifier, which never changes.
static DESCRIPTOR: Shared<abi::PluginDescriptor> = Shared(abi::PluginDescriptor {
    clap_version: abi::VERSION,
    id: ID.as_ptr(),
    name: c"Keptone".as_ptr(),
    vendor: c"Yuma Kakei".as_ptr(),
    url: PAGE.as_ptr(),
    manual_url: PAGE.as_ptr(),
    support_url: ISSUES.as_ptr(),
    version: VERSION.as_ptr(),
    description: c"A six-operator FM synthesizer that reads the patches of the DX7's family".as_ptr(),
    features: FEATURES.0.as_ptr(),
});

const ID: &CStr = c"jp.yumakakei.keptone";
const PAGE: &CStr = ended(concat!(env!("CARGO_PKG_REPOSITORY"), "\0"));
const ISSUES: &CStr = ended(concat!(env!("CARGO_PKG_REPOSITORY"), "/issues\0"));
const VERSION: &CStr = ended(concat!(env!("CARGO_PKG_VERSION"), "\0"));

/// A text of the crate's manifest, which has been given its end, as C has it.
const fn ended(text: &str) -> &CStr {
    match CStr::from_bytes_with_nul(text.as_bytes()) {
        Ok(text) => text,
        Err(_) => c"",
    }
}

/// The features, a null pointer after the last.
static FEATURES: Shared<[*const c_char; abi::FEATURES.len() + 1]> = Shared({
    let mut features = [ptr::null(); abi::FEATURES.len() + 1];
    let mut n = 0;
    while n < abi::FEATURES.len() {
        features[n] = abi::FEATURES[n].as_ptr();
        n += 1;
    }
    features
});

/// The factory's functions.
static FACTORY: abi::PluginFactory = abi::PluginFactory {
    get_plugin_count: Some(count),
    get_plugin_descriptor: Some(describe),
    create_plugin: Some(create),
};

/// The entry that a host looks for in the library, by this name.
#[unsafe(no_mangle)]
pub static clap_entry: abi::PluginEntry = abi::PluginEntry {
    clap_version: abi::VERSION,
    init: Some(init),
    deinit: Some(deinit),
    get_factory: Some(get_factory),
};

/// Something that never changes, and points at nothing that does.
struct Shared<T>(T);

// SAFETY: whoever reads it reads what is there from the library's start to its end; and its
// pointers are to strings and arrays of the library's own, which are too.
unsafe impl<T> Sync for Shared<T> {}

/// What the plugin is, as an instance and the factory give it.
pub(crate) const fn descriptor() -> *const abi::PluginDescriptor {
    &raw const DESCRIPTOR.0
}

/// There is nothing to prepare, however often a host calls this.
unsafe extern "C" fn init(_: *const c_char) -> bool {
    true
}

/// Nor to take down.
unsafe extern "C" fn deinit() {}

/// Whether a host's string is one of Keptone's.
///
/// # Safety
///
/// The pointer is null, or one to a string that ends.
unsafe fn is(given: *const c_char, own: &CStr) -> bool {
    if given.is_null() {
        return false;
    }
    // SAFETY: the caller's.
    let given = unsafe { CStr::from_ptr(given) };
    given == own
}

/// The factory of plugins, for its identifier.
unsafe extern "C" fn get_factory(id: *const c_char) -> *const c_void {
    // SAFETY: a host's identifier, a string that ends.
    if unsafe { is(id, abi::PLUGIN_FACTORY_ID) } {
        (&raw const FACTORY).cast()
    } else {
        ptr::null()
    }
}

/// The library has one plugin.
unsafe extern "C" fn count(_: *const abi::PluginFactory) -> u32 {
    1
}

/// What the one at a place is.
unsafe extern "C" fn describe(_: *const abi::PluginFactory, place: u32) -> *const abi::PluginDescriptor {
    if place == 0 { descriptor() } else { ptr::null() }
}

/// An instance of the plugin, for its identifier, not yet initialized.
unsafe extern "C" fn create(
    _: *const abi::PluginFactory,
    host: *const abi::Host,
    id: *const c_char,
) -> *const abi::Plugin {
    // SAFETY: a host's identifier, a string that ends.
    if !unsafe { is(id, ID) } {
        return ptr::null();
    }
    // SAFETY: the host, which outlives what it makes.
    unsafe { Instance::make(host) }
}
