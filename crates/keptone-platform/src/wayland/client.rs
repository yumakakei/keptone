// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the window needs of libwayland-client, and the interfaces of the protocol's
//! extensions, declared by hand \[WAYLAND\].
//!
//! A request goes out and an event is heard by its name, which the tables of an
//! interface have with the kinds of what comes with it: the core protocol's lie in the
//! library, the extensions' here. A request is held against its table as it goes out,
//! so that none can hand the library what it would take for something else.
//! `tests/wayland_layout.rs` holds the library's functions and structures against its
//! headers, and the tables against the protocols' own descriptions.

use keptone_sys::functions;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::fd::{BorrowedFd, FromRawFd, OwnedFd};
use std::ptr::{NonNull, null, null_mut};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// `struct wl_message`: a request's or an event's name, the kinds of what comes with it by a letter each, and the
/// interfaces of the objects among them.
#[repr(C)]
#[derive(Debug)]
pub struct Message {
    pub name: *const c_char,
    pub signature: *const c_char,
    pub types: *const *const Interface,
}

/// `struct wl_interface`.
#[repr(C)]
#[derive(Debug)]
pub struct Interface {
    pub name: *const c_char,
    pub version: c_int,
    /// `method_count`.
    pub requests: c_int,
    /// `methods`.
    pub request_list: *const Message,
    /// `event_count`.
    pub events: c_int,
    /// `events`.
    pub event_list: *const Message,
}

impl Interface {
    /// Its name.
    pub fn name(&self) -> &'static CStr {
        // SAFETY: the name of every one is a string that ends, and stays for ever.
        unsafe { CStr::from_ptr(self.name) }
    }
}

// SAFETY: the tables are never written to.
unsafe impl Sync for Message {}
// SAFETY: as above.
unsafe impl Sync for Interface {}

/// The interfaces of what comes with a message, which the library asks for where it makes an object of an event alone:
/// none of the extensions' does.
struct Types([*const Interface; 8]);
// SAFETY: the table is never written to.
unsafe impl Sync for Types {}
static NONE: Types = Types([null(); 8]);

const fn message(name: &'static CStr, signature: &'static CStr) -> Message {
    Message {
        name: name.as_ptr(),
        signature: signature.as_ptr(),
        types: NONE.0.as_ptr(),
    }
}

macro_rules! interfaces {
    ($($(#[$note:meta])* $name:ident = $own:literal, $version:literal {
        $($request:literal($requested:literal)),* $(,)? ; $($event:literal($told:literal)),* $(,)?
    })*) => {
        $($(#[$note])* pub static $name: Interface = {
            static REQUESTS: &[Message] = &[$(message($request, $requested)),*];
            static EVENTS: &[Message] = &[$(message($event, $told)),*];
            Interface {
                name: $own.as_ptr(),
                version: $version,
                requests: length(REQUESTS),
                request_list: REQUESTS.as_ptr(),
                events: length(EVENTS),
                event_list: EVENTS.as_ptr(),
            }
        };)*
    };
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "a few messages"
)]
const fn length(messages: &[Message]) -> c_int {
    messages.len() as c_int
}

interfaces! {
    /// Windows of the desktop's.
    XDG_WM_BASE = c"xdg_wm_base", 1 {
        c"destroy"(c""), c"create_positioner"(c"n"), c"get_xdg_surface"(c"no"), c"pong"(c"u");
        c"ping"(c"u"),
    }
    /// A surface that is one.
    XDG_SURFACE = c"xdg_surface", 1 {
        c"destroy"(c""), c"get_toplevel"(c"n"), c"get_popup"(c"n?oo"), c"set_window_geometry"(c"iiii"),
        c"ack_configure"(c"u");
        c"configure"(c"u"),
    }
    /// One of its own.
    XDG_TOPLEVEL = c"xdg_toplevel", 1 {
        c"destroy"(c""), c"set_parent"(c"?o"), c"set_title"(c"s"), c"set_app_id"(c"s"), c"show_window_menu"(c"ouii"),
        c"move"(c"ou"), c"resize"(c"ouu"), c"set_max_size"(c"ii"), c"set_min_size"(c"ii"), c"set_maximized"(c""),
        c"unset_maximized"(c""), c"set_fullscreen"(c"?o"), c"unset_fullscreen"(c""), c"set_minimized"(c"");
        c"configure"(c"iia"), c"close"(c""),
    }
    /// What gives a surface another size than its pixels'.
    WP_VIEWPORTER = c"wp_viewporter", 1 { c"destroy"(c""), c"get_viewport"(c"no"); }
    /// A surface's of it.
    WP_VIEWPORT = c"wp_viewport", 1 { c"destroy"(c""), c"set_source"(c"ffff"), c"set_destination"(c"ii"); }
    /// What tells a scale that is no whole number.
    WP_FRACTIONAL_SCALE_MANAGER = c"wp_fractional_scale_manager_v1", 1 {
        c"destroy"(c""), c"get_fractional_scale"(c"no");
    }
    /// A surface's of it.
    WP_FRACTIONAL_SCALE = c"wp_fractional_scale_v1", 1 { c"destroy"(c""); c"preferred_scale"(c"u") }
    /// The pointer's pictures by their names.
    WP_CURSOR_SHAPE_MANAGER = c"wp_cursor_shape_manager_v1", 1 {
        c"destroy"(c""), c"get_pointer"(c"no"), c"get_tablet_tool_v2"(c"no");
    }
    /// A pointer's of it.
    WP_CURSOR_SHAPE_DEVICE = c"wp_cursor_shape_device_v1", 1 { c"destroy"(c""), c"set_shape"(c"uu"); }
    /// Windows of other programs', by strings that those hand over.
    ZXDG_IMPORTER = c"zxdg_importer_v2", 1 { c"destroy"(c""), c"import_toplevel"(c"ns"); }
    /// One of them.
    ZXDG_IMPORTED = c"zxdg_imported_v2", 1 { c"destroy"(c""), c"set_parent_of"(c"o"); c"destroyed"(c"") }
    /// What brings a window to the front that another program's user has asked for.
    XDG_ACTIVATION = c"xdg_activation_v1", 1 {
        c"destroy"(c""), c"get_activation_token"(c"n"), c"activate"(c"so");
    }
    /// The input methods of the desktop's seats.
    ZWP_TEXT_INPUT_MANAGER = c"zwp_text_input_manager_v3", 1 { c"destroy"(c""), c"get_text_input"(c"no"); }
    /// A seat's.
    ZWP_TEXT_INPUT = c"zwp_text_input_v3", 1 {
        c"destroy"(c""), c"enable"(c""), c"disable"(c""), c"set_surrounding_text"(c"sii"),
        c"set_text_change_cause"(c"u"), c"set_content_type"(c"uu"), c"set_cursor_rectangle"(c"iiii"), c"commit"(c"");
        c"enter"(c"o"), c"leave"(c"o"), c"preedit_string"(c"?sii"), c"commit_string"(c"?s"),
        c"delete_surrounding_text"(c"uu"), c"done"(c"u"),
    }
    /// Who draws a window's frame.
    ZXDG_DECORATION_MANAGER = c"zxdg_decoration_manager_v1", 1 {
        c"destroy"(c""), c"get_toplevel_decoration"(c"no");
    }
    /// A window's of it.
    ZXDG_TOPLEVEL_DECORATION = c"zxdg_toplevel_decoration_v1", 1 {
        c"destroy"(c""), c"set_mode"(c"u"), c"unset_mode"(c"");
        c"configure"(c"u"),
    }
}

/// `union wl_argument`.
#[repr(C)]
#[derive(Clone, Copy)]
pub union Argument {
    number: u32,
    pointer: *mut c_void,
}

/// `wl_dispatcher_func_t`.
type Dispatcher = unsafe extern "C" fn(*const c_void, *mut c_void, u32, *const Message, *mut Argument) -> c_int;

functions! {
    /// libwayland-client's.
    unsafe extern Library in c"libwayland-client.so.0" {
        fn wl_display_connect(*const c_char) -> *mut c_void;
        fn wl_display_disconnect(*mut c_void);
        fn wl_display_get_fd(*mut c_void) -> c_int;
        fn wl_display_get_error(*mut c_void) -> c_int;
        fn wl_display_flush(*mut c_void) -> c_int;
        fn wl_display_create_queue(*mut c_void) -> *mut c_void;
        fn wl_event_queue_destroy(*mut c_void);
        fn wl_display_roundtrip_queue(*mut c_void, *mut c_void) -> c_int;
        fn wl_display_dispatch_queue_pending(*mut c_void, *mut c_void) -> c_int;
        fn wl_display_prepare_read_queue(*mut c_void, *mut c_void) -> c_int;
        fn wl_display_read_events(*mut c_void) -> c_int;
        fn wl_display_cancel_read(*mut c_void);
        fn wl_proxy_marshal_array_flags(*mut c_void, u32, *const Interface, u32, u32, *mut Argument) -> *mut c_void;
        fn wl_proxy_add_dispatcher(*mut c_void, Dispatcher, *const c_void, *mut c_void) -> c_int;
        fn wl_proxy_destroy(*mut c_void);
        fn wl_proxy_create_wrapper(*mut c_void) -> *mut c_void;
        fn wl_proxy_wrapper_destroy(*mut c_void);
        fn wl_proxy_set_queue(*mut c_void, *mut c_void);
        fn wl_proxy_get_version(*mut c_void) -> u32;
    }
}

/// The core protocol's interfaces that the window takes, from the library.
#[derive(Clone, Copy, Debug)]
pub struct Core {
    pub display: &'static Interface,
    pub registry: &'static Interface,
    pub compositor: &'static Interface,
    pub surface: &'static Interface,
    pub callback: &'static Interface,
    pub seat: &'static Interface,
    pub pointer: &'static Interface,
    pub keyboard: &'static Interface,
    pub shm: &'static Interface,
    pub shm_pool: &'static Interface,
    pub buffer: &'static Interface,
    pub subcompositor: &'static Interface,
    pub subsurface: &'static Interface,
    pub data_device_manager: &'static Interface,
    pub data_device: &'static Interface,
    pub data_source: &'static Interface,
    pub data_offer: &'static Interface,
}

impl Core {
    fn new() -> Option<Self> {
        // SAFETY: the system's own library, which has no code that runs as it is loaded.
        let library = unsafe { keptone_sys::library::Library::open(c"libwayland-client.so.0") }?;
        let interface = |name: &CStr| {
            let found: NonNull<Interface> = library.find(name)?.cast();
            // SAFETY: the variable of this name is an interface, which stays as the library does, for ever, and is never
            // written to.
            Some(unsafe { found.as_ref() })
        };
        Some(Self {
            display: interface(c"wl_display_interface")?,
            registry: interface(c"wl_registry_interface")?,
            compositor: interface(c"wl_compositor_interface")?,
            surface: interface(c"wl_surface_interface")?,
            callback: interface(c"wl_callback_interface")?,
            seat: interface(c"wl_seat_interface")?,
            pointer: interface(c"wl_pointer_interface")?,
            keyboard: interface(c"wl_keyboard_interface")?,
            shm: interface(c"wl_shm_interface")?,
            shm_pool: interface(c"wl_shm_pool_interface")?,
            buffer: interface(c"wl_buffer_interface")?,
            subcompositor: interface(c"wl_subcompositor_interface")?,
            subsurface: interface(c"wl_subsurface_interface")?,
            data_device_manager: interface(c"wl_data_device_manager_interface")?,
            data_device: interface(c"wl_data_device_interface")?,
            data_source: interface(c"wl_data_source_interface")?,
            data_offer: interface(c"wl_data_offer_interface")?,
        })
    }
}

/// An object of the protocol's on the client's side, by whose interface its messages go.
#[derive(Clone, Copy, Debug)]
pub struct Object {
    raw: NonNull<c_void>,
    of: &'static Interface,
}

impl PartialEq for Object {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}

/// What comes with a request.
#[derive(Clone, Copy, Debug)]
pub enum Word<'a> {
    Int(i32),
    Uint(u32),
    Text(&'a CStr),
    Object(Option<Object>),
    /// A file, which the library copies.
    File(c_int),
    /// The place of the object that the request makes.
    New,
}

impl Word<'_> {
    /// Its letter in a signature.
    const fn letter(self) -> u8 {
        match self {
            Self::Int(_) => b'i',
            Self::Uint(_) => b'u',
            Self::Text(_) => b's',
            Self::Object(_) => b'o',
            Self::File(_) => b'h',
            Self::New => b'n',
        }
    }

    fn argument(self) -> Argument {
        // All of the entry is set, whatever its kind.
        let mut argument = Argument { pointer: null_mut() };
        match self {
            Self::Int(number) | Self::File(number) => argument.number = number.cast_unsigned(),
            Self::Uint(number) => argument.number = number,
            Self::Text(text) => argument.pointer = text.as_ptr().cast_mut().cast(),
            Self::Object(Some(object)) => argument.pointer = object.raw.as_ptr(),
            Self::Object(None) | Self::New => {}
        }
        argument
    }
}

/// What comes with an event.
#[derive(Debug)]
pub enum Value {
    Int(i32),
    Uint(u32),
    /// A number with a fraction of eight bits.
    Fixed(f64),
    /// An object by its place alone, none where that is null.
    Object(*mut c_void),
    /// One that the event has made, heard by whoever hears the event, for that one to take ([`Client::adopt`]).
    New(*mut c_void),
    Text(CString),
    /// A file, which is closed with this.
    File(OwnedFd),
    /// A list, or no text where there could be one, neither of which anybody looks at.
    Other,
}

/// Who hears the events of some objects.
pub trait Hear {
    /// Hears an event of an object by its name.
    fn hear(&self, object: *mut c_void, name: &'static CStr, values: Vec<Value>);
}

/// The words of a message by their kinds, from the letters of its signature: `?` before one that may be null, and
/// digits before all of them for the version that brought the message.
fn kinds(signature: &CStr) -> impl Iterator<Item = u8> {
    let letters = signature.to_bytes().iter().copied();
    letters.filter(u8::is_ascii_alphabetic)
}

/// Every event of an object that somebody hears comes here.
///
/// # Safety
///
/// `ears` points to a `T` that is there, and the library calls with a message and as many words as that has.
unsafe extern "C" fn dispatch<T: Hear>(
    ears: *const c_void,
    object: *mut c_void,
    _: u32,
    message: *const Message,
    words: *mut Argument,
) -> c_int {
    let ears_of = ears;
    // SAFETY: whoever hears is there, as the caller says.
    let ears = unsafe { &*ears.cast::<T>() };
    // SAFETY: the message is one of an interface's, whose tables stay for ever.
    let message = unsafe { &*message };
    // SAFETY: its name and its signature are strings that end.
    let name = unsafe { CStr::from_ptr(message.name) };
    // SAFETY: as above.
    let signature = unsafe { CStr::from_ptr(message.signature) };
    let values = kinds(signature).enumerate().map(|(place, kind)| {
        // SAFETY: there are as many words as letters.
        let word = unsafe { words.add(place) };
        // SAFETY: as above.
        let word = unsafe { word.read() };
        // SAFETY: every word is one number or one pointer, whose first half is the number.
        let number = unsafe { word.number };
        match kind {
            b'i' => Value::Int(number.cast_signed()),
            b'u' => Value::Uint(number),
            b'f' => Value::Fixed(f64::from(number.cast_signed()) / 256.0),
            // SAFETY: the file is the event's, for whoever hears it to close.
            b'h' => Value::File(unsafe { OwnedFd::from_raw_fd(number.cast_signed()) }),
            // SAFETY: the word is a pointer by its letter.
            b'o' => Value::Object(unsafe { word.pointer }),
            b'n' => {
                // SAFETY: as above.
                let made = unsafe { word.pointer };
                // What is said of it comes right after this, before anybody could have asked to hear it.
                if let Some(library) = Library::load().filter(|_| !made.is_null()) {
                    // SAFETY: the object is the event's own, and whoever hears that stays longer than what it has made.
                    unsafe { (library.wl_proxy_add_dispatcher)(made, dispatch::<T>, ears_of, null_mut()) };
                }
                Value::New(made)
            }
            // SAFETY: as above.
            b's' => match NonNull::new(unsafe { word.pointer }) {
                // SAFETY: the text ends, and stays until it has been copied.
                Some(text) => Value::Text(unsafe { CStr::from_ptr(text.as_ptr().cast()) }.to_owned()),
                None => Value::Other,
            },
            _ => Value::Other,
        }
    });
    ears.hear(object, name, values.collect());
    0
}

/// A connection to a compositor, with a queue of its own for what it hears, so that it shares neither with whoever else
/// has the connection.
#[derive(Debug)]
pub struct Client {
    library: Library,
    pub core: Core,
    display: NonNull<c_void>,
    queue: NonNull<c_void>,
    /// Whether the connection ends with this.
    is_own: bool,
    /// What has been made and has not gone.
    made: Mutex<Vec<NonNull<c_void>>>,
}

// SAFETY: the library's functions may be called on one connection by any thread, and on each queue by one at a time,
// as the window that has it does.
unsafe impl Send for Client {}
// SAFETY: as above.
unsafe impl Sync for Client {}

impl Drop for Client {
    fn drop(&mut self) {
        // What nobody has let go goes with the connection.
        for object in self.made().drain(..) {
            // SAFETY: the object is there, and nobody uses it any more, as whoever does holds this.
            unsafe { (self.library.wl_proxy_destroy)(object.as_ptr()) };
        }
        // SAFETY: no object is left on the queue.
        unsafe { (self.library.wl_event_queue_destroy)(self.queue.as_ptr()) };
        if self.is_own {
            // SAFETY: nobody uses the connection any more.
            unsafe { (self.library.wl_display_disconnect)(self.display.as_ptr()) };
        }
    }
}

impl Client {
    /// Connects to a compositor by its socket, or to the one that the environment names.
    pub fn new(socket: Option<&CStr>) -> Option<Self> {
        let (library, core) = (Library::load()?, Core::new()?);
        // SAFETY: the name is null or a string that ends.
        let display = unsafe { (library.wl_display_connect)(socket.map_or(null(), CStr::as_ptr)) };
        let display = NonNull::new(display)?;
        let client = Self::with((library, core), display, true);
        if client.is_none() {
            // SAFETY: nobody else uses the connection.
            unsafe { (library.wl_display_disconnect)(display.as_ptr()) };
        }
        client
    }

    /// One by a connection that somebody else has opened, and closes once this has gone.
    ///
    /// # Safety
    ///
    /// It is one of libwayland-client's, which stays for as long as this.
    pub unsafe fn of(display: NonNull<c_void>) -> Option<Self> {
        Self::with((Library::load()?, Core::new()?), display, false)
    }

    fn with((library, core): (Library, Core), display: NonNull<c_void>, is_own: bool) -> Option<Self> {
        // SAFETY: the connection is there.
        let queue = unsafe { (library.wl_display_create_queue)(display.as_ptr()) };
        Some(Self {
            library,
            core,
            display,
            queue: NonNull::new(queue)?,
            is_own,
            made: Mutex::default(),
        })
    }

    /// A surface that somebody else has made by the same connection.
    ///
    /// # Safety
    ///
    /// It is one, and stays for as long as this is used.
    pub const unsafe fn surface(&self, raw: NonNull<c_void>) -> Object {
        Object {
            raw,
            of: self.core.surface,
        }
    }

    fn made(&self) -> MutexGuard<'_, Vec<NonNull<c_void>>> {
        self.made.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes an object that a request has made.
    fn keep(&self, raw: *mut c_void, of: &'static Interface) -> Option<Object> {
        let raw = NonNull::new(raw)?;
        self.made().push(raw);
        Some(Object { raw, of })
    }

    /// Takes an object that an event has made ([`Value::New`]).
    pub fn adopt(&self, raw: *mut c_void, of: &'static Interface) -> Option<Object> {
        self.keep(raw, of)
    }

    /// libwayland's connection, for a graphics processor's driver.
    pub const fn display(&self) -> *mut c_void {
        self.display.as_ptr()
    }

    /// The registry of what the compositor has, heard on this one's queue.
    pub fn registry(&self) -> Option<Object> {
        self.make_first(c"get_registry", self.core.registry)
    }

    /// What says once that the compositor has answered everything so far, heard there too.
    pub fn answered(&self) -> Option<Object> {
        self.make_first(c"sync", self.core.callback)
    }

    /// Makes an object by the connection itself.
    fn make_first(&self, request: &CStr, gives: &'static Interface) -> Option<Object> {
        // SAFETY: the connection is there.
        let display = unsafe { (self.library.wl_proxy_create_wrapper)(self.display.as_ptr()) };
        let raw = NonNull::new(display)?;
        // SAFETY: both are this connection's.
        unsafe { (self.library.wl_proxy_set_queue)(display, self.queue.as_ptr()) };
        let of = self.core.display;
        let made = self.make(Object { raw, of }, request, gives, &[Word::New]);
        // SAFETY: the wrapper is this one's own, and what it has made does not need it.
        unsafe { (self.library.wl_proxy_wrapper_destroy)(display) };
        made
    }

    /// Sends a request of an object's by its name, with words of the kinds that its interface has for it.
    pub fn ask(&self, object: Object, request: &CStr, words: &[Word<'_>]) {
        self.send(object, request, null(), 0, words, 0);
    }

    /// Sends one that makes an object, which hears on this one's queue as its maker does.
    pub fn make(&self, by: Object, request: &CStr, of: &'static Interface, words: &[Word<'_>]) -> Option<Object> {
        // SAFETY: the object is there.
        let version = unsafe { (self.library.wl_proxy_get_version)(by.raw.as_ptr()) };
        self.keep(self.send(by, request, of, version, words, 0), of)
    }

    /// Takes something that the compositor has by its number, of the least of two versions.
    pub fn bind(&self, registry: Object, number: u32, of: &'static Interface, version: u32) -> Option<Object> {
        let words = [
            Word::Uint(number),
            Word::Text(of.name()),
            Word::Uint(version),
            Word::New,
        ];
        self.keep(self.send(registry, c"bind", of, version, &words, 0), of)
    }

    /// Lets an object go: by the request that says so to the compositor, or on this side alone where its interface has
    /// none in this version. The object is nobody's after it.
    ///
    /// # Safety
    ///
    /// Nobody uses the object any more.
    pub unsafe fn end(&self, object: Object) {
        const DESTROY: u32 = 1;
        self.made().retain(|made| *made != object.raw);
        // SAFETY: the object is there.
        let version = unsafe { (self.library.wl_proxy_get_version)(object.raw.as_ptr()) };
        let is_it = |name: &CStr, signature: &CStr| {
            let since: u32 = signature
                .to_str()
                .ok()
                .filter(|digits| !digits.is_empty())
                .map_or(1, |digits| digits.parse().unwrap_or(u32::MAX));
            [c"destroy", c"release"].contains(&name) && since <= version
        };
        if let Some((name, _)) = object.requests().find(|(name, signature)| is_it(name, signature)) {
            self.send(object, name, null(), version, &[], DESTROY);
        } else {
            // SAFETY: the object is there, and nobody uses it any more, as the caller says.
            unsafe { (self.library.wl_proxy_destroy)(object.raw.as_ptr()) };
        }
    }

    /// Has the events of an object heard.
    ///
    /// # Safety
    ///
    /// Whoever hears stays where it is until the object has gone.
    pub unsafe fn hear<T: Hear>(&self, object: Object, ears: &T) {
        let ears = std::ptr::from_ref(ears).cast();
        // SAFETY: the object is there and has nobody that hears it yet, and whoever does stays, as the caller says.
        unsafe { (self.library.wl_proxy_add_dispatcher)(object.raw.as_ptr(), dispatch::<T>, ears, null_mut()) };
    }

    /// Sends a request that has these words by its object's interface.
    ///
    /// # Panics
    ///
    /// Where the interface has no such request, or one with other words.
    fn send(
        &self,
        object: Object,
        request: &CStr,
        gives: *const Interface,
        version: u32,
        words: &[Word<'_>],
        flags: u32,
    ) -> *mut c_void {
        let mut requests = (0..).zip(object.requests());
        let found = requests.find(|(_, (name, _))| *name == request);
        let (number, (_, signature)) = found.expect("the interface has the request");
        assert!(
            kinds(signature).eq(words.iter().map(|word| word.letter())),
            "{request:?} has other words"
        );
        let mut list: Vec<Argument> = words.iter().map(|word| word.argument()).collect();
        let (raw, list) = (object.raw.as_ptr(), list.as_mut_ptr());
        // SAFETY: the object is there, the request is one of its interface's by this number, and the words are of the
        // kinds that it has for it.
        unsafe { (self.library.wl_proxy_marshal_array_flags)(raw, number, gives, version, flags, list) }
    }

    /// Whether the compositor is there and has nothing to complain of.
    pub fn is_well(&self) -> bool {
        // SAFETY: the connection is there.
        unsafe { (self.library.wl_display_get_error)(self.display.as_ptr()) == 0 }
    }

    /// Sends what has been asked for, and says whether that is all sent: not where the compositor has not read what
    /// came before.
    pub fn flush(&self) -> bool {
        // SAFETY: the connection is there.
        let sent = unsafe { (self.library.wl_display_flush)(self.display.as_ptr()) };
        sent >= 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::WouldBlock
    }

    /// Waits until the compositor has answered everything so far, and has its events heard.
    pub fn round(&self) -> bool {
        // SAFETY: the connection and the queue are there, and the queue is this thread's.
        unsafe { (self.library.wl_display_roundtrip_queue)(self.display.as_ptr(), self.queue.as_ptr()) >= 0 }
    }

    /// Has the events heard that have come so far.
    pub fn listen(&self) {
        // SAFETY: as above.
        unsafe { (self.library.wl_display_dispatch_queue_pending)(self.display.as_ptr(), self.queue.as_ptr()) };
    }

    /// Says that this thread is about to wait for the connection's file, so that no other thread takes away what comes:
    /// [`Self::read`] has to follow. Not where events have come that nobody has heard.
    pub fn prepare(&self) -> bool {
        // SAFETY: as above.
        unsafe { (self.library.wl_display_prepare_read_queue)(self.display.as_ptr(), self.queue.as_ptr()) == 0 }
    }

    /// Takes what has come, where the file has something to read.
    pub fn read(&self, readable: bool) {
        if readable {
            // SAFETY: this thread has said that it is about to read.
            unsafe { (self.library.wl_display_read_events)(self.display.as_ptr()) };
        } else {
            // SAFETY: as above.
            unsafe { (self.library.wl_display_cancel_read)(self.display.as_ptr()) };
        }
    }

    /// The connection's file.
    pub fn file(&self) -> BorrowedFd<'_> {
        // SAFETY: the connection is there.
        let file = unsafe { (self.library.wl_display_get_fd)(self.display.as_ptr()) };
        // SAFETY: the file is the connection's, which stays as long as this is borrowed.
        unsafe { BorrowedFd::borrow_raw(file) }
    }
}

impl Object {
    /// The names and the signatures of its interface's requests, in the order of their numbers.
    fn requests(&self) -> impl Iterator<Item = (&'static CStr, &'static CStr)> {
        let requests: &'static [Message] = match usize::try_from(self.of.requests) {
            // SAFETY: the interface has a table of so many requests, which stays for ever.
            Ok(count) if count > 0 => unsafe { std::slice::from_raw_parts(self.of.request_list, count) },
            // Such as have none have no table.
            _ => &[],
        };
        requests.iter().map(|message| {
            // SAFETY: the name is a string that ends, and stays for ever.
            let name = unsafe { CStr::from_ptr(message.name) };
            // SAFETY: so is the signature.
            (name, unsafe { CStr::from_ptr(message.signature) })
        })
    }

    /// Whether an event's object is this one.
    pub fn is(&self, object: *mut c_void) -> bool {
        self.raw.as_ptr() == object
    }

    /// The library's own of it, for a graphics processor's driver.
    pub const fn raw(&self) -> *mut c_void {
        self.raw.as_ptr()
    }
}

#[cfg(test)]
mod tests {
    use super::{Client, Word};
    use std::ffi::{CStr, CString};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[test]
    fn a_request_goes_out_with_its_own_words_alone() {
        let Some(socket) = std::env::var_os("KEPTONE_WAYLAND") else {
            return;
        };
        let socket = CString::new(socket.into_encoded_bytes()).unwrap();
        let client = Client::new(Some(&socket)).unwrap();
        let registry = client.registry().unwrap();
        let fails = |request: &CStr, words: &[Word<'_>]| {
            catch_unwind(AssertUnwindSafe(|| client.ask(registry, request, words))).is_err()
        };
        assert!(fails(c"bind", &[Word::Uint(1)]));
        assert!(fails(
            c"bind",
            &[Word::Int(1), Word::Text(c"wl_shm"), Word::Uint(1), Word::New]
        ));
        assert!(fails(c"unbind", &[]));
        assert!(client.round() && client.is_well());
    }
}
