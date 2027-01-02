// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A host's window on macOS, for the tests of the editors' windows there, and the main thread, the only
//! one on which AppKit has windows: a program without a harness gives its tests to [`run`]. What the
//! screen shows of a window the system's own program for that says ([`Host::shows`]).
#![allow(dead_code, reason = "each test takes a part of it")]
#![allow(clippy::too_many_arguments, reason = "a message has as many as it has")]

use keptone_platform::{Opening, Other, System, Window};
use keptone_sys::objc::{Held, Known, Method, Name, Object, Places, Point, Rect, Size, class, pool, register};
use keptone_sys::{linked, messages};
use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

messages! {
    classes = "+NSObject" {
        fn alloc = "alloc"() -> Object;
    }
    apps = "+NSApplication" {
        fn own = "sharedApplication"() -> Object;
    }
    app = "NSApplication" {
        fn set_policy = "setActivationPolicy:"(policy: isize) -> bool;
        fn begin = "finishLaunching"();
        fn next = "nextEventMatchingMask:untilDate:inMode:dequeue:"(
            mask: u64, until: Object, mode: Object, takes: bool,
        ) -> Object;
        fn send = "sendEvent:"(event: Object);
    }
    dates = "+NSDate" {
        fn after = "dateWithTimeIntervalSinceNow:"(seconds: f64) -> Object;
    }
    window = "NSWindow" {
        fn init = "initWithContentRect:styleMask:backing:defer:"(
            within: Rect, style: usize, backing: usize, waits: bool,
        ) -> Object;
        fn set_released = "setReleasedWhenClosed:"(is_released: bool);
        fn show = "orderFrontRegardless"();
        fn close = "close"();
        fn view = "contentView"() -> Object;
        fn number = "windowNumber"() -> isize;
        fn scale = "backingScaleFactor"() -> f64;
        fn set_view = "setContentView:"(view: Object);
        fn first = "firstResponder"() -> Object;
        fn set_first = "makeFirstResponder:"(who: Object) -> bool;
        fn send = "sendEvent:"(event: Object);
        fn shortcut = "performKeyEquivalent:"(event: Object) -> bool;
        fn set_appearance = "setAppearance:"(appearance: Object);
    }
    appearances = "+NSAppearance" {
        fn named = "appearanceNamed:"(name: Object) -> Object;
    }
    view = "NSView" {
        fn init = "initWithFrame:"(frame: Rect) -> Object;
        fn add = "addSubview:"(view: Object);
        fn children = "subviews"() -> Object;
        fn frame = "frame"() -> Rect;
        fn set_size = "setFrameSize:"(size: Size);
        fn hit = "hitTest:"(place: Point) -> Object;
        fn takes_the_first = "acceptsFirstMouse:"(event: Object) -> bool;
        fn first_down = "mouseDown:"(event: Object);
        fn first_up = "mouseUp:"(event: Object);
        fn second_down = "rightMouseDown:"(event: Object);
        fn second_up = "rightMouseUp:"(event: Object);
        fn moves = "mouseMoved:"(event: Object);
        fn drags = "mouseDragged:"(event: Object);
        fn leaves = "mouseExited:"(event: Object);
        fn scrolls = "scrollWheel:"(event: Object);
        fn method = "inputContext"() -> Object;
    }
    array = "NSArray" {
        fn count = "count"() -> usize;
        fn at = "objectAtIndex:"(place: usize) -> Object;
    }
    events = "+NSEvent" {
        fn pointer = "mouseEventWithType:location:modifierFlags:timestamp:windowNumber:context:eventNumber:clickCount:pressure:"(
            kind: usize, place: Point, keys: usize, time: f64, window: isize, context: Object, number: isize,
            clicks: isize, pressure: f32,
        ) -> Object;
        fn of = "eventWithCGEvent:"(event: *mut c_void) -> Object;
        fn key = "keyEventWithType:location:modifierFlags:timestamp:windowNumber:context:characters:charactersIgnoringModifiers:isARepeat:keyCode:"(
            kind: usize, place: Point, keys: usize, time: f64, window: isize, context: Object, written: Object,
            plain: Object, goes_on: bool, code: u16,
        ) -> Object;
    }
    event = "NSEvent" {
        fn kind = "type"() -> usize;
        fn written = "characters"() -> Object;
    }
    pictures = "+NSBitmapImageRep" {
        fn read = "imageRepWithContentsOfFile:"(path: Object) -> Object;
    }
    picture = "NSBitmapImageRep" {
        fn wide = "pixelsWide"() -> isize;
        fn high = "pixelsHigh"() -> isize;
        fn colour = "colorAtX:y:"(x: isize, y: isize) -> Object;
        fn space = "colorSpace"() -> Object;
        fn within = "bitmapImageRepByConvertingToColorSpace:renderingIntent:"(space: Object, how: isize) -> Object;
    }
    spaces = "+NSColorSpace" {
        fn srgb = "sRGBColorSpace"() -> Object;
    }
    space = "NSColorSpace" {
        fn name = "localizedName"() -> Object;
    }
    colour = "NSColor" {
        fn red = "redComponent"() -> f64;
        fn green = "greenComponent"() -> f64;
        fn blue = "blueComponent"() -> f64;
    }
    texts = "+NSString" {
        fn of = "stringWithUTF8String:"(text: *const c_char) -> Object;
    }
    text = "NSString" {
        fn bytes = "UTF8String"() -> *const c_char;
    }
    dressed = "NSAttributedString" {
        fn init = "initWithString:"(text: Object) -> Object;
    }
    client = "<NSTextInputClient>" {
        fn write = "insertText:replacementRange:"(text: Object, over: Places);
        fn compose = "setMarkedText:selectedRange:replacementRange:"(text: Object, chosen: Places, over: Places);
        fn end = "unmarkText"();
        fn is_writing = "hasMarkedText"() -> bool;
        fn written = "markedRange"() -> Places;
        fn selected = "selectedRange"() -> Places;
        fn part = "attributedSubstringForProposedRange:actualRange:"(of: Places, so: *mut Places) -> Object;
        fn looks = "validAttributesForMarkedText"() -> Object;
        fn place = "firstRectForCharacterRange:actualRange:"(of: Places, so: *mut Places) -> Rect;
        fn sign_at = "characterIndexForPoint:"(at: Point) -> usize;
        fn leave = "doCommandBySelector:"(command: Name);
    }
    boards = "+NSPasteboard" {
        fn general = "generalPasteboard"() -> Object;
    }
    board = "NSPasteboard" {
        fn clear = "clearContents"() -> isize;
        fn set_text = "setString:forType:"(text: Object, kind: Object) -> bool;
        fn text = "stringForType:"(kind: Object) -> Object;
    }
}

linked! {
    unsafe extern "AppKit" of kind "framework" {}
    unsafe extern "Foundation" of kind "framework" {}
    unsafe extern "CoreGraphics" of kind "framework" {
        fn CGEventCreateScrollWheelEvent2(*const c_void, u32, u32, i32, i32, i32) -> *mut c_void;
    }
}

// SAFETY: the variables of the frameworks' headers.
unsafe extern "C" {
    #[link_name = "NSDefaultRunLoopMode"]
    static DEFAULT_MODE: Object;
    #[link_name = "NSAppearanceNameAqua"]
    static LIGHT: Object;
    #[link_name = "NSAppearanceNameDarkAqua"]
    static DARK: Object;
    #[link_name = "NSPasteboardTypeString"]
    static TEXT: Object;
}

/// Sends a message to an object of the tests' own, or of the system's, which is there.
macro_rules! send {
    ($module:ident :: $message:ident($($argument:expr),* $(,)?)) => {{
        let send = $module::$message;
        // SAFETY: the object takes the message, and what goes with it is the tests' own.
        unsafe { send($($argument),*) }
    }};
}

/// The clipboard's text, as another program finds it.
pub fn clipboard() -> Option<String> {
    pool(|| {
        // SAFETY: the name is there from the start.
        let kind = unsafe { TEXT };
        let board = send!(boards::general(class(c"NSPasteboard")));
        let text = send!(board::text(board, kind));
        let bytes = send!(text::bytes(text));
        // SAFETY: the bytes end with a 0, and are there until the pool ends.
        (!bytes.is_null()).then(|| unsafe { CStr::from_ptr(bytes) }.to_str().unwrap().to_owned())
    })
}

/// Has it have another text, or nothing, as another program does.
pub fn fill_clipboard(text: Option<&str>) {
    pool(|| {
        let board = send!(boards::general(class(c"NSPasteboard")));
        send!(board::clear(board));
        if let Some(text) = text {
            let text = CString::new(text).unwrap();
            let text = send!(texts::of(class(c"NSString"), text.as_ptr()));
            // SAFETY: the name is there from the start.
            let kind = unsafe { TEXT };
            assert!(send!(board::set_text(board, text, kind)));
        }
    });
}

/// What the system's input method says to a view, and what it asks that.
#[derive(Clone, Copy, Debug)]
pub struct Input(pub Object);

/// `NSNotFound`, and no places.
pub const NOWHERE: usize = isize::MAX.cast_unsigned();
pub const NONE: Places = Places {
    from: NOWHERE,
    count: 0,
};

impl Input {
    /// A text that it has ended.
    pub fn write(self, text: &str) {
        pool(|| {
            let text = CString::new(text).unwrap();
            let text = send!(texts::of(class(c"NSString"), text.as_ptr()));
            send!(client::write(self.0, text, NONE));
        });
    }

    /// One that is being written, with what the user is choosing for by its words in UTF-16, with looks of its own or
    /// without any.
    pub fn compose(self, text: &str, chosen: Places, is_dressed: bool) {
        pool(|| {
            let text = CString::new(text).unwrap();
            let text = send!(texts::of(class(c"NSString"), text.as_ptr()));
            if is_dressed {
                let made = send!(classes::alloc(class(c"NSAttributedString")));
                let made = send!(dressed::init(made, text));
                // SAFETY: the message gives a holder of it.
                let dressed = unsafe { Held::given(made) }.unwrap();
                send!(client::compose(self.0, dressed.object(), chosen, NONE));
            } else {
                send!(client::compose(self.0, text, chosen, NONE));
            }
        });
    }

    /// That this is to stay as it is, and that a key is there for something else.
    pub fn end(self) {
        send!(client::end(self.0));
    }

    pub fn leave(self) {
        send!(client::leave(self.0, Known::new(c"moveLeft:").name()));
    }

    /// Which words of what the view has are being written, if any: whatever else it asks for is not told.
    pub fn written(self) -> Option<Places> {
        // The system has one for a view alone of which it knows that methods write in it.
        assert!(!send!(view::method(self.0)).is_none());
        let written = send!(client::written(self.0));
        assert_eq!(send!(client::is_writing(self.0)), written != NONE);
        assert_eq!(send!(client::selected(self.0)), NONE);
        assert_eq!(send!(client::sign_at(self.0, Point::default())), NOWHERE);
        assert!(send!(client::part(self.0, written, std::ptr::null_mut())).is_none());
        pool(|| {
            let looks = send!(client::looks(self.0));
            assert!(!looks.is_none());
            assert_eq!(send!(array::count(looks)), 0);
        });
        (written != NONE).then_some(written)
    }

    /// Where on the screen the user writes, from the lower left corner of that on.
    pub fn place(self) -> [f64; 4] {
        let Rect { at, size } = send!(client::place(self.0, Places::default(), std::ptr::null_mut()));
        [at.x, at.y, size.wide, size.high]
    }
}

/// Runs tests one after another on this thread, the process' first, and ends the program: with a failure where one of
/// them has failed, or has not ended within a minute. A word that the program is given picks those whose names have it.
pub fn run(tests: &[(&str, fn())]) {
    const LONGEST: Duration = Duration::from_secs(60);
    let word = std::env::args().skip(1).find(|word| !word.starts_with('-'));
    let picked = |name: &str| word.as_ref().is_none_or(|word| name.contains(word.as_str()));
    let app = send!(apps::own(class(c"NSApplication")));
    // It has windows, and none of the desktop's own signs that it is there.
    send!(app::set_policy(app, 1));
    send!(app::begin(app));
    let mut failed = 0;
    for (name, test) in tests.iter().filter(|(name, _)| picked(name)) {
        let has_ended = Arc::new(AtomicBool::new(false));
        let watch = std::thread::spawn({
            let (has_ended, name) = (Arc::clone(&has_ended), (*name).to_owned());
            move || {
                let begin = Instant::now();
                while !has_ended.load(Ordering::Acquire) {
                    if begin.elapsed() > LONGEST {
                        println!("test {name} ... has not ended");
                        std::process::exit(1);
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        });
        let is_ok = pool(|| catch_unwind(AssertUnwindSafe(test))).is_ok();
        has_ended.store(true, Ordering::Release);
        watch.join().unwrap();
        println!("test {name} ... {}", if is_ok { "ok" } else { "FAILED" });
        failed += i32::from(!is_ok);
    }
    std::process::exit(failed.min(1));
}

/// Has the main thread do for a moment what waits for it: what the system tells and what others have it do.
pub fn pump() {
    pool(|| {
        let app = send!(apps::own(class(c"NSApplication")));
        let until = send!(dates::after(class(c"NSDate"), 0.002));
        // SAFETY: the name of the mode, which is there from the start.
        let mode = unsafe { DEFAULT_MODE };
        let event = send!(app::next(app, u64::MAX, until, mode, true));
        if !event.is_none() {
            send!(app::send(app, event));
        }
    });
}

/// The same until something is so, which it is within ten seconds.
#[track_caller]
pub fn until(mut is_so: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !is_so() {
        assert!(
            begin.elapsed() < Duration::from_secs(10),
            "it is not so after ten seconds"
        );
        pump();
    }
}

/// What a pointer does with a view, each by the message that has it do so.
#[derive(Clone, Copy, Debug)]
pub enum Act {
    Move,
    Drag,
    Leave,
    Press,
    Release,
    PressSecond,
    ReleaseSecond,
}

/// Has a pointer do something on a view, at a place in points from the lower left corner of its window, with these of
/// AppKit's keys held.
pub fn act(on: Object, what: Act, [x, y]: [f64; 2], keys: usize) {
    let (kind, message): (usize, unsafe fn(Object, Object)) = match what {
        Act::Press => (1, view::first_down),
        Act::Release => (2, view::first_up),
        Act::PressSecond => (3, view::second_down),
        Act::ReleaseSecond => (4, view::second_up),
        Act::Move => (5, view::moves),
        Act::Drag => (6, view::drags),
        // It says no more than any other of the pointer's.
        Act::Leave => (5, view::leaves),
    };
    pool(|| {
        let (class, place) = (class(c"NSEvent"), Point { x, y });
        let event = send!(events::pointer(
            class,
            kind,
            place,
            keys,
            0.0,
            0,
            Object::NONE,
            0,
            1,
            1.0
        ));
        assert!(!event.is_none());
        // SAFETY: the view is there and takes the message, and so is the event.
        unsafe { message(on, event) };
    });
}

/// Has a user click on what lies at a place within a view that fills its window, in points from the lower left corner.
pub fn click(within: Object, place: [f64; 2]) {
    click_by([Act::Press, Act::Release], within, place);
}

/// The same with the second button, the one on the right.
pub fn click_right(within: Object, place: [f64; 2]) {
    click_by([Act::PressSecond, Act::ReleaseSecond], within, place);
}

fn click_by([presses, releases]: [Act; 2], within: Object, place: [f64; 2]) {
    let view = hit(within, place);
    assert!(!view.is_none());
    for what in [Act::Move, presses, releases] {
        act(view, what, place, 0);
    }
}

/// Turns a wheel on a view by so many lines, or has fingers go by so many points, up and to the left.
pub fn scroll(on: Object, is_in_points: bool, [up, left]: [i32; 2]) {
    let unit = u32::from(!is_in_points);
    // SAFETY: the function takes any numbers.
    let event = unsafe { CGEventCreateScrollWheelEvent2(std::ptr::null(), unit, 2, up, left, 0) };
    pool(|| {
        let own = send!(events::of(class(c"NSEvent"), event));
        assert!(!own.is_none());
        send!(view::scrolls(on, own));
    });
    // SAFETY: the function has given a holder of it.
    unsafe { keptone_sys::foundation::release(event.cast_const().cast()) };
}

/// The view of a window that is at a place, in points from the window's lower left corner.
pub fn hit(of: Object, [x, y]: [f64; 2]) -> Object {
    send!(view::hit(of, Point { x, y }))
}

/// Whether a view takes the click that brings its window to the front.
pub fn takes_the_first(of: Object) -> bool {
    send!(view::takes_the_first(of, Object::NONE))
}

/// Gives a view a size, as whoever has it in a window does.
pub fn resize(view: Object, [wide, high]: [f64; 2]) {
    send!(view::set_size(view, Size { wide, high }));
}

/// So many points as whole pixels of the display.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "within a display"
)]
pub fn pixels(points: [f64; 2], scale: f64) -> [u32; 2] {
    points.map(|side| (side * scale).round() as u32)
}

/// What a view has within it.
pub fn children(of: Object) -> Vec<Object> {
    // The list, which holds them, goes with the pool.
    pool(|| {
        let children = send!(view::children(of));
        (0..send!(array::count(children)))
            .map(|place| send!(array::at(children, place)))
            .collect()
    })
}

/// A view's points across and down.
pub fn size(of: Object) -> [f64; 2] {
    let Size { wide, high } = send!(view::frame(of)).size;
    [wide, high]
}

/// Whether it has so many.
pub fn has_size(of: Object, right: [f64; 2]) -> bool {
    size(of).map(f64::to_bits) == right.map(f64::to_bits)
}

std::thread_local! {
    /// Which keys have come to the hosts' own views: whether each was pressed or let go, and what it writes.
    static KEYS: RefCell<Vec<(bool, String)>> = const { RefCell::new(Vec::new()) };
}

/// A text of the system's.
fn read(text: Object) -> String {
    let bytes = send!(text::bytes(text));
    assert!(!bytes.is_null());
    // SAFETY: the bytes end with a 0, and lie in an object that is there meanwhile.
    unsafe { CStr::from_ptr(bytes) }.to_str().unwrap().to_owned()
}

unsafe extern "C" fn notes(_: Object, _: Name, event: Object) {
    let key = (send!(event::kind(event)) == DOWN, read(send!(event::written(event))));
    KEYS.with_borrow_mut(|keys| keys.push(key));
}

unsafe extern "C" fn yes(_: Object, _: Name) -> bool {
    true
}

/// `NSEventTypeKeyDown`; the next one is `NSEventTypeKeyUp`.
const DOWN: usize = 10;

/// The class of the view that is all of a host's window, which hears of the keys that nobody in it has a use for, and
/// has the keyboard at first.
fn hosts() -> Object {
    static CLASS: OnceLock<usize> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let methods = [
            Method::of::<unsafe extern "C" fn(Object, Name, Object)>(c"keyDown:", notes),
            Method::of::<unsafe extern "C" fn(Object, Name, Object)>(c"keyUp:", notes),
            Method::of::<unsafe extern "C" fn(Object, Name) -> bool>(c"acceptsFirstResponder", yes),
        ];
        // SAFETY: each function takes what comes with its message.
        let class = unsafe { register("KeptoneHost", c"NSView", &methods, &[]) };
        class.expect("a class").raw().expose_provenance()
    });
    Object::new(std::ptr::with_exposed_provenance_mut(*class))
}

/// Which keys have come to the hosts' own views since this was asked last: whether each was pressed or let go, and what
/// it writes.
pub fn struck() -> Vec<(bool, String)> {
    KEYS.take()
}

/// A window of a host's, in front of every other, without a frame.
#[derive(Debug)]
pub struct Host(Held);

impl Host {
    /// One of so many points across and down.
    pub fn new([wide, high]: [u32; 2]) -> Self {
        let frame = Rect {
            at: Point { x: 60.0, y: 60.0 },
            size: Size {
                wide: f64::from(wide),
                high: f64::from(high),
            },
        };
        let made = send!(classes::alloc(class(c"NSWindow")));
        // One that the system keeps the picture of, which is the only kind that it has any longer.
        let made = send!(window::init(made, frame, 0, 2, false));
        // SAFETY: the message gives a holder of it.
        let own = unsafe { Held::given(made) }.expect("a window");
        send!(window::set_released(own.object(), false));
        let view = send!(classes::alloc(hosts()));
        let view = send!(view::init(view, frame));
        // SAFETY: as above.
        let view = unsafe { Held::given(view) }.expect("a view");
        send!(window::set_view(own.object(), view.object()));
        send!(window::show(own.object()));
        pump();
        Self(own)
    }

    /// The view that is all of it.
    pub fn view(&self) -> Object {
        send!(window::view(self.0.object()))
    }

    /// Who in the window has the keyboard, or the window itself.
    pub fn focus(&self) -> Object {
        send!(window::first(self.0.object()))
    }

    /// Takes it for the window's own view.
    pub fn take_focus(&self) {
        assert!(send!(window::set_first(self.0.object(), self.view())));
        assert_eq!(self.focus(), self.view());
    }

    /// Has a user press a key and let it go, with these of AppKit's keys held: by what it writes with them, and with
    /// Shift alone. One that comes with Command held comes as a shortcut first, which nobody may have a use for.
    pub fn strike(&self, [written, plain]: [&str; 2], keys: usize) {
        const COMMAND: usize = 1 << 20;
        pool(|| {
            let text = |text: &str| {
                let text = CString::new(text).unwrap();
                send!(texts::of(class(c"NSString"), text.as_ptr()))
            };
            for kind in [DOWN, DOWN + 1] {
                let window = send!(window::number(self.0.object()));
                let (class, place, context) = (class(c"NSEvent"), Point::default(), Object::NONE);
                // The number that a keyboard has for it, by which an input method goes: that of `A` for every sign.
                let number = match plain {
                    "\r" => 36,
                    "\u{1b}" => 53,
                    "\u{f702}" => 123,
                    _ => 0,
                };
                let (written, plain) = (text(written), text(plain));
                let event = send!(events::key(
                    class, kind, place, keys, 0.0, window, context, written, plain, false, number
                ));
                assert!(!event.is_none());
                let is_first = kind == DOWN && keys & COMMAND != 0;
                if !(is_first && send!(window::shortcut(self.0.object(), event))) {
                    send!(window::send(self.0.object(), event));
                }
            }
        });
    }

    /// Has a user write digits, a line's end for Enter and an escape for Escape: whether there is a way to do so.
    pub fn write(&self, text: &str) -> bool {
        for sign in text.chars() {
            let sign = if sign == '\n' { '\r' } else { sign }.to_string();
            self.strike([&sign; 2], 0);
        }
        true
    }

    /// How many of the display's pixels a point has there.
    pub fn scale(&self) -> f64 {
        send!(window::scale(self.0.object()))
    }

    /// The editor's one view within it.
    #[track_caller]
    pub fn only(&self) -> Object {
        let children = children(self.view());
        let [own] = children.as_slice() else {
            panic!("{children:?}")
        };
        *own
    }

    /// Is dark from now on, or light, whatever the system says.
    pub fn wear(&self, is_dark: bool) {
        // SAFETY: the variables of the framework's.
        let name = unsafe { if is_dark { DARK } else { LIGHT } };
        let appearance = send!(appearances::named(class(c"NSAppearance"), name));
        send!(window::set_appearance(self.0.object(), appearance));
    }

    /// Opens a window of the editor's of so many points within it, on the thread that is to draw.
    pub fn within(&self, size: [u32; 2]) -> impl FnOnce() -> Option<Window> + Send + 'static {
        // SAFETY: the window's own view, which goes with it.
        let other = unsafe { Other::new(self.view().raw()) };
        let opening = Opening::new(System::AppKit, other, None, size).expect("a window within it");
        move || opening.window()
    }

    /// Waits until the screen has colours at places of the window, which count in points from its upper left corner, each
    /// as sRGB's codes. Where the system does not let the tests see the screen, it says so and goes on.
    #[track_caller]
    pub fn shows(&self, places: &[([f64; 2], u32)]) {
        self.looks(places, |seen| {
            seen.iter().zip(places).all(|(own, (_, there))| is_near(own, *there))
        });
    }

    /// Waits until the screen has another colour than this one at a place, as above.
    #[track_caller]
    pub fn hides(&self, place: [f64; 2], colour: u32) {
        self.looks(&[(place, colour)], |seen| !is_near(&seen[0], colour));
    }

    #[track_caller]
    fn looks(&self, places: &[([f64; 2], u32)], is_so: impl Fn(&[[f64; 3]]) -> bool) {
        let begin = Instant::now();
        loop {
            let Some(seen) = self.seen(places) else { return };
            if is_so(&seen) {
                return;
            }
            assert!(
                begin.elapsed() < Duration::from_secs(10),
                "{places:x?} is {seen:.1?} of\n{}",
                self.map()
            );
            for _ in 0..20 {
                pump();
            }
        }
    }

    /// What the screen shows of the window, by the codes of twelve places in each of eight rows.
    fn map(&self) -> String {
        let [wide, high] = size(self.view());
        let row = |y: u8| {
            let places = (0..12u8).map(|x| {
                let [x, y] = [x, y].map(|n| f64::from(n) + 0.5);
                ([x * wide / 12.0, y * high / 8.0], 0)
            });
            let seen = self.seen(&places.collect::<Vec<_>>()).unwrap_or_default();
            let codes = |[red, green, blue]: &[f64; 3]| format!("{red:3.0},{green:3.0},{blue:3.0}");
            seen.iter().map(codes).collect::<Vec<_>>().join(" | ")
        };
        (0..8).map(row).collect::<Vec<_>>().join("\n")
    }

    /// The codes of the pixels at places, none where the screen is not to be seen.
    fn seen(&self, places: &[([f64; 2], u32)]) -> Option<Vec<[f64; 3]>> {
        static REFUSED: OnceLock<()> = OnceLock::new();
        static SPACE: OnceLock<()> = OnceLock::new();
        static PICTURES: AtomicU32 = AtomicU32::new(0);
        if REFUSED.get().is_some() {
            return None;
        }
        let number = PICTURES.fetch_add(1, Ordering::Relaxed);
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("screen-{number}.png"));
        let window = send!(window::number(self.0.object()));
        // Of the window alone, without its shadow and without a sound.
        let ran = Command::new("/usr/sbin/screencapture")
            .args(["-x", "-o", &format!("-l{window}")])
            .arg(&path)
            .output();
        let seen = pool(|| {
            let text = CString::new(path.to_str()?).ok()?;
            let text = send!(texts::of(class(c"NSString"), text.as_ptr()));
            let read = send!(pictures::read(class(c"NSBitmapImageRep"), text));
            if read.is_none() {
                return None;
            }
            SPACE.get_or_init(|| {
                let space = send!(picture::space(read));
                let name = send!(space::name(space));
                let name = send!(text::bytes(name));
                // SAFETY: the text lies in an object that the pool around this holds.
                let name = (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) });
                println!("the screen's pictures have codes of {name:?}");
            });
            // sRGB's codes, whatever the display's own are. A pixel's colour has just its picture's, though it says that
            // they are those of a space with a gamma of 1.8.
            let srgb = send!(spaces::srgb(class(c"NSColorSpace")));
            let read = send!(picture::within(read, srgb, 0));
            assert!(!read.is_none());
            let sides = [send!(picture::wide(read)), send!(picture::high(read))];
            let scale = self.scale();
            let codes = |place: &([f64; 2], u32)| {
                let [x, y] = place.0.map(|side| whole(side * scale));
                assert!(x < sides[0] && y < sides[1], "{place:?} lies beyond {sides:?}");
                let own = send!(picture::colour(read, x, y));
                [
                    send!(colour::red(own)),
                    send!(colour::green(own)),
                    send!(colour::blue(own)),
                ]
                .map(|part| part * 255.0)
            };
            Some(places.iter().map(codes).collect())
        });
        let _ = std::fs::remove_file(&path);
        if seen.is_none() {
            println!("the screen is not to be seen: {ran:?}");
            let _ = REFUSED.set(());
        }
        seen
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        send!(window::close(self.0.object()));
        pump();
    }
}

/// How far a code on the screen may lie from the one that was drawn, as the display has colours of its own, to which
/// the system goes and from which the tests come back by whole codes.
const NEAR: f64 = 6.0;

/// Whether a pixel's codes are those of a colour.
fn is_near(own: &[f64; 3], there: u32) -> bool {
    let there = [16, 8, 0].map(|shift| f64::from(there >> shift & 0xff));
    own.iter().zip(there).all(|(own, there)| (own - there).abs() <= NEAR)
}

/// A place among pixels.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "within a display"
)]
fn whole(side: f64) -> isize {
    side.floor() as isize
}
