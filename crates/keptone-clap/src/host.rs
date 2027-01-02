// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The host, as the plugin calls it.

use core::ffi::CStr;
use core::sync::atomic::{AtomicBool, Ordering};
use std::ffi::CString;
use std::sync::OnceLock;

use crate::abi;

/// A host, with the tables of its extensions that Keptone calls.
#[derive(Debug)]
pub(crate) struct Host {
    /// The host itself, which every one of its functions is given.
    pub(crate) raw: *const abi::Host,
    /// Its functions.
    table: abi::Host,
    /// Those of its extensions, which a plugin may ask for from its `init` on.
    extensions: OnceLock<Extensions>,
    /// Whether it has been told that it called from the wrong thread.
    told: AtomicBool,
}

/// The tables of a host's extensions, none for one that it has not.
#[derive(Debug, Default)]
struct Extensions {
    params: Option<abi::HostParams>,
    state: Option<abi::HostState>,
    audio_ports: Option<abi::HostAudioPorts>,
    latency: Option<abi::HostLatency>,
    voice_info: Option<abi::HostVoiceInfo>,
    gui: Option<abi::HostGui>,
    context_menu: Option<abi::HostContextMenu>,
    log: Option<abi::HostLog>,
    thread_check: Option<abi::HostThreadCheck>,
}

/// What has a host call the plugin, from another thread.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Caller {
    raw: *const abi::Host,
    request: Option<unsafe extern "C" fn(*const abi::Host)>,
}

// SAFETY: any thread may call the function for the host.
unsafe impl Send for Caller {}

impl Caller {
    /// Has it do so, while the host lives, as it does for as long as the plugin's instance.
    pub(crate) fn call(self) {
        if let Some(request) = self.request {
            // SAFETY: the host lives.
            unsafe { request(self.raw) };
        }
    }
}

// SAFETY: the pointers are the host's, whose functions the interface has any thread call, or the
// main one alone, on which the plugin's functions that call those are.
unsafe impl Send for Host {}
// SAFETY: as above; what is Keptone's own here is a `OnceLock` and an atomic.
unsafe impl Sync for Host {}

impl Host {
    /// The host of a pointer, none where it is null.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to a host that lives for as long as this does.
    pub(crate) unsafe fn new(raw: *const abi::Host) -> Option<Self> {
        // SAFETY: the caller's.
        let table = *unsafe { raw.as_ref() }?;
        Some(Self {
            raw,
            table,
            extensions: OnceLock::new(),
            told: AtomicBool::new(false),
        })
    }

    /// Asks for the extensions: from the plugin's `init`.
    pub(crate) fn connect(&self) {
        self.extensions.get_or_init(|| Extensions {
            params: self.extension(abi::EXT_PARAMS),
            state: self.extension(abi::EXT_STATE),
            audio_ports: self.extension(abi::EXT_AUDIO_PORTS),
            latency: self.extension(abi::EXT_LATENCY),
            voice_info: self.extension(abi::EXT_VOICE_INFO),
            gui: self.extension(abi::EXT_GUI),
            context_menu: self.extension(abi::EXT_CONTEXT_MENU),
            log: self.extension(abi::EXT_LOG),
            thread_check: self.extension(abi::EXT_THREAD_CHECK),
        });
    }

    /// The table of an extension, as the type that its identifier's has.
    pub(crate) fn extension<T: Copy>(&self, id: &CStr) -> Option<T> {
        let get = self.table.get_extension?;
        // SAFETY: the host lives, and an identifier is a string that ends.
        let table = unsafe { get(self.raw, id.as_ptr()) };
        // SAFETY: it is null, or the table of that identifier, which the host keeps.
        unsafe { table.cast::<T>().as_ref() }.copied()
    }

    /// Calls a function of an extension's, where the host has it.
    fn call<T, R>(
        &self,
        table: impl Fn(&Extensions) -> Option<T>,
        call: impl FnOnce(T, *const abi::Host) -> R,
    ) -> Option<R> {
        let function = self.extensions.get().and_then(table);
        function.map(|function| call(function, self.raw))
    }

    /// Has the host ask for the parameters again. Main thread.
    pub(crate) fn rescan_params(&self, flags: u32) {
        self.call(
            |extensions| extensions.params?.rescan,
            // SAFETY: the host lives, and this is the main thread.
            |rescan, host| unsafe { rescan(host, flags) },
        );
    }

    /// Has it forget a parameter that there is no longer. Main thread.
    pub(crate) fn clear_param(&self, id: u32) {
        self.call(
            |extensions| extensions.params?.clear,
            // SAFETY: the host lives, and this is the main thread.
            |clear, host| unsafe { clear(host, id, abi::PARAM_CLEAR_ALL) },
        );
    }

    /// Has it call the audio thread's half, whether it renders or not. Main thread.
    pub(crate) fn request_process(&self) {
        self.call(
            |extensions| extensions.params?.request_flush,
            // SAFETY: the host lives, and this is not the audio thread.
            |request, host| unsafe { request(host) },
        );
        self.wake();
    }

    /// Has it process, where it let the plugin sleep. Any thread.
    pub(crate) fn wake(&self) {
        if let Some(request) = self.table.request_process {
            // SAFETY: the host lives.
            unsafe { request(self.raw) };
        }
    }

    /// Has it activate the plugin anew.
    pub(crate) fn request_restart(&self) {
        if let Some(request) = self.table.request_restart {
            // SAFETY: the host lives.
            unsafe { request(self.raw) };
        }
    }

    /// Has it call the plugin on the main thread, from any other.
    pub(crate) fn request_callback(&self) {
        self.caller().call();
    }

    /// What has it do so wherever it is taken, for as long as the host lives.
    pub(crate) const fn caller(&self) -> Caller {
        Caller {
            raw: self.raw,
            request: self.table.request_callback,
        }
    }

    /// What has it come for what a user has moved in the editor, with a block or with a flush, from any thread
    /// but the audio one, for as long as the host lives.
    pub(crate) fn fetcher(&self) -> Caller {
        let params = self.extensions.get().and_then(|extensions| extensions.params);
        Caller {
            raw: self.raw,
            request: params.and_then(|params| params.request_flush),
        }
    }

    /// Asks it for another size of the editor's window, and whether it gives that. Any thread, and with nothing
    /// held that a call of the host's may want meanwhile.
    pub(crate) fn request_resize(&self, [wide, high]: [u32; 2]) -> bool {
        let gives = self.call(
            |extensions| extensions.gui?.request_resize,
            // SAFETY: the host lives.
            |request, host| unsafe { request(host, wide, high) },
        );
        gives.unwrap_or(false)
    }

    /// Tells it that the editor's window has closed, for which it takes the editor down. Any thread, and
    /// with nothing held that a call of the host's may want meanwhile.
    pub(crate) fn editor_closed(&self) {
        self.call(
            |extensions| extensions.gui?.closed,
            // SAFETY: the host lives.
            |closed, host| unsafe { closed(host, true) },
        );
    }

    /// Has it show its own menu of a parameter at a place in the editor, where it has one for that. Main thread, on which
    /// it may do anything until the menu closes: nothing of the plugin's is held meanwhile.
    pub(crate) fn show_menu(&self, id: u32, [x, y]: [i32; 2]) {
        self.call(
            |extensions| {
                let menu = extensions.context_menu?;
                menu.can_popup.zip(menu.popup)
            },
            |(can, popup), host| {
                let target = abi::ContextMenuTarget {
                    kind: abi::CONTEXT_MENU_TARGET_KIND_PARAM,
                    id,
                };
                // SAFETY: the host lives, and this is the main thread.
                if unsafe { can(host) } {
                    // SAFETY: as above, and what the menu is of is there until the host answers.
                    unsafe { popup(host, &raw const target, 0, x, y) };
                }
            },
        );
    }

    /// Tells it that the state has changed though no parameter has. Main thread.
    pub(crate) fn mark_dirty(&self) {
        self.call(
            |extensions| extensions.state?.mark_dirty,
            // SAFETY: the host lives, and this is the main thread.
            |mark, host| unsafe { mark(host) },
        );
    }

    /// Has it ask for the channels of the port of audio again. Main thread, while the plugin is
    /// not active.
    pub(crate) fn rescan_channels(&self) {
        let flags = abi::AUDIO_PORTS_RESCAN_CHANNEL_COUNT | abi::AUDIO_PORTS_RESCAN_PORT_TYPE;
        self.call(
            |extensions| {
                let ports = extensions.audio_ports?;
                ports.is_rescan_flag_supported.zip(ports.rescan)
            },
            |(supported, rescan), host| {
                // SAFETY: the host lives, and this is the main thread.
                if unsafe { supported(host, flags) } {
                    // SAFETY: as above, and the plugin is not active.
                    unsafe { rescan(host, flags) };
                }
            },
        );
    }

    /// Tells it that the latency is another. Main thread, from `activate`.
    pub(crate) fn latency_changed(&self) {
        self.call(
            |extensions| extensions.latency?.changed,
            // SAFETY: the host lives, and is activating the plugin on this, the main thread.
            |changed, host| unsafe { changed(host) },
        );
    }

    /// Tells it that there are more voices or fewer. Main thread.
    pub(crate) fn voices_changed(&self) {
        self.call(
            |extensions| extensions.voice_info?.changed,
            // SAFETY: the host lives, and this is the main thread.
            |changed, host| unsafe { changed(host) },
        );
    }

    /// Writes a line into its log. Not from the audio thread, since it allocates.
    pub(crate) fn log(&self, severity: i32, line: &str) {
        // No line of Keptone's holds a 0.
        let Ok(line) = CString::new(line) else {
            return;
        };
        self.call(
            |extensions| extensions.log?.log,
            // SAFETY: the host lives, and the line is a string that ends.
            |log, host| unsafe { log(host, severity, line.as_ptr()) },
        );
    }

    /// Tells it once, in its log, that it called a function of the main thread's from another,
    /// where it says that it did.
    pub(crate) fn expect_main(&self) {
        self.call(
            |extensions| extensions.thread_check?.is_main_thread,
            |is_main, host| {
                // SAFETY: the host lives.
                if !unsafe { is_main(host) } && !self.told.swap(true, Ordering::Relaxed) {
                    self.log(
                        abi::LOG_HOST_MISBEHAVING,
                        "Keptone: a function of the main thread's was called from another",
                    );
                }
            },
        );
    }
}
