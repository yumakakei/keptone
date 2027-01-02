// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The editor, on the main thread (docs/DESIGN.md §7.2, §8.1): a view of AppKit's, which a host asks
//! for by a class that it finds by name \[AUDIO-UNIT\].
//!
//! The view is the host's to place and to let go of. It holds the instance and the editor, which lies
//! in it as in a window of a host's of another format, and closes with it.

mod api;

use core::cell::RefCell;
use core::ffi::c_void;
use core::ptr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use keptone_platform::{Other, System};
use keptone_sys::objc::{Held, Method, Name, Object, Point, Rect, Size};
use keptone_sys::objc::{above, class, class_name, give_own, own, pool, register};
use keptone_ui::held;

use crate::abi::{AudioUnit, AudioUnitCocoaViewInfo};
use crate::unit::Unit;
use crate::{editor, foundation};

/// Whether there is an editor.
pub(crate) const IS_THERE: bool = true;

/// What a view has: an instance, and its editor.
#[derive(Debug)]
struct Editor {
    held: RefCell<held::Held>,
    unit: Arc<Unit>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.held.get_mut().close();
        // The plugin lets go of what it had for the editor.
        self.unit.waits.store(true, Ordering::Release);
        self.unit.attend();
    }
}

/// What a host is told of the editor: the name of the class that makes the views, and where it lies.
pub(crate) fn info() -> Option<AudioUnitCocoaViewInfo> {
    pool(|| {
        let factory = factories()?;
        // The system says of a class that has been made as the program runs that it lies in the program's own bundle,
        // and that is where a host then finds it.
        // SAFETY: both classes are there.
        let bundle = unsafe { api::bundles::of(class(c"NSBundle"), factory) };
        // SAFETY: the bundle is there, or none.
        let place = unsafe { api::bundle::place(bundle) };
        // SAFETY: the place is there as long as the pool around this, or none.
        let place = unsafe { Held::of(place) }?;
        // SAFETY: the class is there.
        let name = unsafe { class_name(factory) }.to_str().ok()?;
        let name = foundation::text(name)?;
        Some(AudioUnitCocoaViewInfo {
            bundle: place.give().raw().cast_const().cast(),
            class: [name.give()],
        })
    })
}

/// A class of this file's, which stays with the process.
fn made(
    kept: &OnceLock<usize>,
    name: &str,
    above: &core::ffi::CStr,
    methods: &[Method],
    has: &[&core::ffi::CStr],
) -> Option<Object> {
    let class = kept.get_or_init(|| {
        // SAFETY: each function below takes what comes with its message, and gives what comes back.
        let class = unsafe { register(name, above, methods, has) };
        class.unwrap_or(Object::NONE).raw().expose_provenance()
    });
    let class = Object::new(ptr::with_exposed_provenance_mut(*class));
    (!class.is_none()).then_some(class)
}

/// The class by which a host asks for a view: the one that it makes an object of, `AUCocoaUIBase`.
fn factories() -> Option<Object> {
    static CLASS: OnceLock<usize> = OnceLock::new();
    let methods = [
        Method::of::<unsafe extern "C" fn(Object, Name) -> u32>(c"interfaceVersion", version),
        Method::of::<unsafe extern "C" fn(Object, Name, AudioUnit, Size) -> Object>(
            c"uiViewForAudioUnit:withSize:",
            view_for,
        ),
        Method::of::<unsafe extern "C" fn(Object, Name) -> Object>(c"description", description),
    ];
    made(&CLASS, "KeptoneViews", c"NSObject", &methods, &[c"AUCocoaUIBase"])
}

/// The class of the views.
fn views() -> Option<Object> {
    static CLASS: OnceLock<usize> = OnceLock::new();
    let methods = [
        Method::of::<unsafe extern "C" fn(Object, Name, Size)>(c"setFrameSize:", sized),
        Method::of::<unsafe extern "C" fn(Object, Name)>(c"dealloc", gone),
    ];
    made(&CLASS, "KeptoneUnitView", c"NSView", &methods, &[])
}

/// The version of the interface, of which there is one.
unsafe extern "C" fn version(_: Object, _: Name) -> u32 {
    0
}

/// What a host may call the views of this class.
unsafe extern "C" fn description(_: Object, _: Name) -> Object {
    let name = foundation::text("Keptone").map(foundation::Held::give);
    let name = Object::new(name.unwrap_or_default().cast_mut().cast());
    // SAFETY: a text is an object of Foundation's too, and this has just been given a holder of it.
    unsafe { Held::given(name) }.map_or(Object::NONE, Held::hand_over)
}

/// A new view of an instance's, for the host to hold. The size is one that it would like, and the editor has its own.
unsafe extern "C" fn view_for(_: Object, _: Name, unit: AudioUnit, _: Size) -> Object {
    let view = pool(|| view_of(unit));
    view.map_or(Object::NONE, Held::hand_over)
}

fn view_of(unit: AudioUnit) -> Option<Held> {
    let (seen, attend) = editor::of(unit)?;
    let unit = editor::known(unit)?;
    let mut held = held::Held::new(System::AppKit, false, unit.plugin.last())?;
    let [wide, high] = held.size().map(f64::from);
    let frame = Rect {
        at: Point::default(),
        size: Size { wide, high },
    };
    // SAFETY: the class is there.
    let view = unsafe { api::classes::alloc(views()?) };
    // SAFETY: what has just been made, or none.
    let view = unsafe { api::view::init(view, frame) };
    // SAFETY: the message gives a holder of it.
    let view = unsafe { Held::given(view) }?;
    // SAFETY: the view is there. A host that lets its user change the size of its window changes the view's with it.
    unsafe { api::view::set_resizing(view.object(), api::WIDE_WITH_IT | api::HIGH_WITH_IT) };
    // SAFETY: the view is there for as long as the editor in it, which it has.
    let other = unsafe { Other::new(view.object().raw()) };
    let own = view.object();
    let attend = move || {
        attend();
        look(own);
    };
    let is_open = held.open_attended(other, seen, attend);
    let editor = Box::new(Editor {
        held: RefCell::new(held),
        unit,
    });
    // SAFETY: the view is of a class that has such a pointer, and has the editor to itself until it goes.
    unsafe { give_own(view.object(), Box::into_raw(editor).cast()) };
    is_open.then_some(view)
}

/// Gives a view another size, where everything in it has another one by now, which its host sees of it.
fn look(view: Object) {
    // SAFETY: the view is of such a class, and there as long as the editor in it, which has called for this.
    let own = unsafe { own(view) }.cast_const().cast::<Editor>();
    // SAFETY: the view has it until it goes, on this thread, and has been given none as it is made.
    let editor = unsafe { own.as_ref() };
    let size = editor.and_then(|editor| editor.held.try_borrow_mut().ok()?.asks());
    if let Some([wide, high]) = size.map(|size| size.map(f64::from)) {
        // SAFETY: the view is there.
        unsafe { api::view::set_size(view, Size { wide, high }) };
    }
}

/// The view has another size, by the class above first, and the editor with it.
unsafe extern "C" fn sized(view: Object, name: Name, size: Size) {
    type Function = unsafe extern "C" fn(*const c_void, Name, Size);
    // SAFETY: the function goes on with what has come.
    let send = |function: Function, view, name| unsafe { function(view, name, size) };
    if let Some(class) = views() {
        // SAFETY: the type is that of the message's method, and the view is of the class.
        unsafe { above(view, class, name, send) };
    }
    // SAFETY: the view is of such a class.
    let own = unsafe { own(view) }.cast_const().cast::<Editor>();
    // SAFETY: the view has it until it goes, on this thread, and has been given none as it is made.
    let editor = unsafe { own.as_ref() };
    if let Some(mut held) = editor.and_then(|editor| editor.held.try_borrow_mut().ok()) {
        held.resize([size.wide, size.high].map(whole));
    }
}

unsafe extern "C" fn gone(view: Object, name: Name) {
    type Function = unsafe extern "C" fn(*const c_void, Name);
    // SAFETY: the view is of such a class.
    let editor = unsafe { own(view) }.cast::<Editor>();
    // SAFETY: as above.
    unsafe { give_own(view, ptr::null_mut()) };
    if !editor.is_null() {
        // SAFETY: the view has had it to itself, and has it no longer.
        drop(unsafe { Box::from_raw(editor) });
    }
    // SAFETY: the function goes on with what has come.
    let send = |function: Function, view, name| unsafe { function(view, name) };
    if let Some(class) = views() {
        // SAFETY: the type is that of the message's method, and the view is of the class.
        unsafe { above(view, class, name, send) };
    }
}

/// The nearest whole number of points, 0 below 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the nearest that a u32 holds"
)]
const fn whole(points: f64) -> u32 {
    points.round() as u32
}
