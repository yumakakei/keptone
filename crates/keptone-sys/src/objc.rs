// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Objective-C's runtime (`objc/runtime.h` and `objc/message.h` of macOS's SDK), by which
//! AppKit, Core Animation and Metal are called (docs/DESIGN.md §8.1): a method is a function
//! that the runtime finds by its name as an object is sent a message.
//!
//! What the crates send is declared by [`messages!`](crate::messages), each message with
//! what goes with it and what comes back, which the runtime itself knows of its own methods:
//! a test asks it.

use crate::declared::Passed;
use core::ffi::{CStr, c_char, c_void};
use core::ptr::{NonNull, null_mut};
use core::sync::atomic::{AtomicPtr, Ordering};
use std::ffi::CString;

/// An object, `id`, or a class. Any message may be sent to none, which does nothing and
/// gives 0.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Object(*mut c_void);

impl Object {
    /// None, `nil`.
    pub const NONE: Self = Self(null_mut());

    /// One by its address.
    #[must_use]
    pub const fn new(raw: *mut c_void) -> Self {
        Self(raw)
    }

    /// Its address.
    #[must_use]
    pub const fn raw(self) -> *mut c_void {
        self.0
    }

    /// Whether it is none.
    #[must_use]
    pub fn is_none(self) -> bool {
        self.0.is_null()
    }
}

/// A message's name as the runtime knows it, `SEL`.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name(*const c_void);

/// `struct objc_super`: an object, and the class from which on a method is looked for.
#[repr(C)]
struct Above {
    object: Object,
    class: Object,
}

// SAFETY: the declarations of the runtime's headers, and of what every compiler of Objective-C
// calls of it.
#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Object;
    fn sel_registerName(name: *const c_char) -> Name;
    fn objc_msgSend();
    fn objc_msgSendSuper();
    fn objc_retain(object: Object) -> Object;
    fn objc_release(object: Object);
    fn objc_autorelease(object: Object) -> Object;
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
    fn objc_getProtocol(name: *const c_char) -> Object;
    fn objc_allocateClassPair(above: Object, name: *const c_char, more: usize) -> Object;
    fn objc_registerClassPair(class: Object);
    fn class_addMethod(class: Object, name: Name, function: *const c_void, codes: *const c_char) -> bool;
    fn class_addProtocol(class: Object, protocol: Object) -> bool;
    fn class_addIvar(class: Object, name: *const c_char, size: usize, alignment: u8, codes: *const c_char) -> bool;
    fn class_getSuperclass(class: Object) -> Object;
    fn class_getName(class: Object) -> *const c_char;
    fn object_getInstanceVariable(object: Object, name: *const c_char, value: *mut *mut c_void) -> *mut c_void;
    fn object_setInstanceVariable(object: Object, name: *const c_char, value: *mut c_void) -> *mut c_void;
}

/// `Dl_info`: the file in which something lies, where that begins, and what is the nearest to it.
#[repr(C)]
struct Lies {
    file: *const c_char,
    file_begins: *mut c_void,
    nearest: *const c_char,
    nearest_begins: *mut c_void,
}

// SAFETY: the declarations of `dlfcn.h`.
unsafe extern "C" {
    fn dladdr(address: *const c_void, lies: *mut Lies) -> i32;
    fn dlopen(name: *const c_char, how: i32) -> *mut c_void;
}

/// Has the file in which a function lies stay for as long as the process: whoever has loaded it may let it go, while the
/// runtime has the function still.
fn stay(function: *const c_void) {
    /// `RTLD_LAZY | RTLD_NOLOAD | RTLD_NODELETE`: no file that is not there already.
    const STAYS: i32 = 0x1 | 0x10 | 0x80;
    let mut lies = Lies {
        file: core::ptr::null(),
        file_begins: null_mut(),
        nearest: core::ptr::null(),
        nearest_begins: null_mut(),
    };
    // SAFETY: the place for the answer is there, and any address may be asked for.
    if unsafe { dladdr(function, &raw mut lies) } != 0 {
        // SAFETY: the name is the file's own, which is there while its code runs.
        unsafe { dlopen(lies.file, STAYS) };
    }
}

/// A class of the system's or of one's own, none where there is none of the name.
#[must_use]
pub fn class(name: &CStr) -> Object {
    // SAFETY: the name is there.
    unsafe { objc_getClass(name.as_ptr()) }
}

/// Where the runtime keeps a message's name, once it has been asked for.
#[derive(Debug)]
pub struct Known {
    text: &'static CStr,
    name: AtomicPtr<c_void>,
}

impl Known {
    /// Of a name that has not been asked for yet.
    #[must_use]
    pub const fn new(text: &'static CStr) -> Self {
        Self {
            text,
            name: AtomicPtr::new(null_mut()),
        }
    }

    /// The name.
    pub fn name(&self) -> Name {
        let known = self.name.load(Ordering::Relaxed);
        if !known.is_null() {
            return Name(known);
        }
        // SAFETY: the text is there.
        let name = unsafe { sel_registerName(self.text.as_ptr()) };
        self.name.store(name.0.cast_mut(), Ordering::Relaxed);
        name
    }
}

/// The function that finds a message's method and goes on with it, as one of the method's own type: the same whatever
/// comes back, as it is on Apple's own processors, the only ones that macOS 27 runs on.
///
/// # Safety
///
/// `F` is a function of C's that takes an object, a message's name and what goes with that message, and gives what
/// comes back.
#[must_use]
pub unsafe fn sent<F: Copy>() -> F {
    let send: unsafe extern "C" fn() = objc_msgSend;
    // SAFETY: the runtime's function hands everything on as it has come, whatever the type is, as the caller says.
    unsafe { core::mem::transmute_copy(&send) }
}

/// How a type goes with a message, by the letters of the compiler's `@encode`, which the
/// runtime has of every method.
pub trait Encoded {
    /// The letters.
    const CODE: &'static str;
}

macro_rules! encoded {
    ($($type:ty = $code:literal),* $(,)?) => { $(impl Encoded for $type { const CODE: &'static str = $code; })* };
}

encoded! {
    () = "v", bool = "B", Object = "@", Name = ":", f32 = "f", f64 = "d", u16 = "S", i32 = "i", u32 = "I",
    i64 = "q", isize = "q", u64 = "Q", usize = "Q",
    Point = "{CGPoint=dd}", Size = "{CGSize=dd}", Rect = "{CGRect={CGPoint=dd}{CGSize=dd}}",
    Places = "{_NSRange=QQ}",
}

/// As one to anything, whatever it is to.
impl<T> Encoded for *const T {
    const CODE: &'static str = POINTER;
}

/// As above.
impl<T> Encoded for *mut T {
    const CODE: &'static str = POINTER;
}

/// How a pointer is encoded here.
pub const POINTER: &str = "^v";

impl Passed for Object {
    const AS: (char, usize) = <*mut c_void>::AS;
}

/// `CGPoint`: a place, to the right and up or down.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// To the right.
    pub x: f64,
    /// Down in a view that says so (`isFlipped`), and else up.
    pub y: f64,
}

/// `CGSize`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// Across.
    pub wide: f64,
    /// Down.
    pub high: f64,
}

/// `CGRect`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Its corner.
    pub at: Point,
    /// From there on.
    pub size: Size,
}

/// `NSRange`: some of a text's places, one after another.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Places {
    /// The first.
    pub from: usize,
    /// How many there are.
    pub count: usize,
}

/// A message: the name, and how what comes back and what goes with it are encoded.
pub type Message = (&'static CStr, &'static [&'static str]);

/// Declares messages to objects of the system's classes, in a module for each of these with a
/// function for each message, and a list `MESSAGES` of them for a test. A name in quotes is that
/// of a class, one after `+` that of a class whose own the messages are, and one in `<>` that of a
/// protocol that an object has.
#[macro_export]
macro_rules! messages {
    ($(
        $module:ident = $of:literal {
            $(fn $function:ident = $message:literal($($argument:ident: $type:ty),* $(,)?) $(-> $result:ty)?;)*
        }
    )*) => {
        $(
            #[doc = concat!("Messages to `", $of, "`.")]
            pub mod $module {
                #[allow(clippy::allow_attributes, unused_imports, reason = "some take none of them")]
                use super::*;
                $(
                    #[doc = concat!("`", $message, "`")]
                    ///
                    /// # Safety
                    ///
                    /// The object is there and takes the message, or is none, and what goes with that is as its
                    /// documentation asks for.
                    pub unsafe fn $function(object: $crate::objc::Object, $($argument: $type),*) $(-> $result)? {
                        type Function = unsafe extern "C" fn(
                            $crate::objc::Object, $crate::objc::Name, $($type),*
                        ) $(-> $result)?;
                        static KNOWN: $crate::objc::Known =
                            $crate::objc::Known::new($crate::objc::c_text(concat!($message, "\0")));
                        // SAFETY: the type is the method's, with the object and the name before the rest.
                        let send: Function = unsafe { $crate::objc::sent() };
                        // SAFETY: the caller's.
                        unsafe { send(object, KNOWN.name(), $($argument),*) }
                    }
                )*
            }
        )*
        /// Whose each message is, and the message.
        #[cfg(test)]
        #[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
        pub const MESSAGES: &[(&str, $crate::objc::Message)] = &[$($((
            $of,
            (
                $crate::objc::c_text(concat!($message, "\0")),
                &[
                    <fn() $(-> $result)? as $crate::objc::Gives>::CODE,
                    $(<$type as $crate::objc::Encoded>::CODE),*
                ],
            ),
        ),)*)*];
    };
}

/// A text that ends with a 0, as one of C's.
///
/// # Panics
///
/// Where it does not, or has another one.
#[must_use]
pub const fn c_text(text: &'static str) -> &'static CStr {
    match CStr::from_bytes_with_nul(text.as_bytes()) {
        Ok(text) => text,
        Err(_) => panic!("a text ends with a 0"),
    }
}

/// What a function gives, by its type without what it takes.
pub trait Gives {
    /// The letters of that.
    const CODE: &'static str;
}

impl<R: Encoded> Gives for fn() -> R {
    const CODE: &'static str = R::CODE;
}

/// A holder of an object, which lives for as long as anybody holds it.
#[derive(Debug, PartialEq, Eq)]
pub struct Held(NonNull<c_void>);

impl Held {
    /// One of an object that this is given a holder of, as those are that come from messages whose names begin with
    /// `alloc`, `init`, `new` or `copy`; none where there is no object.
    ///
    /// # Safety
    ///
    /// The object is none, or this is given a holder of it.
    #[must_use]
    pub unsafe fn given(object: Object) -> Option<Self> {
        NonNull::new(object.0).map(Self)
    }

    /// One more of an object that somebody else holds.
    ///
    /// # Safety
    ///
    /// The object is none, or somebody holds it.
    #[must_use]
    pub unsafe fn of(object: Object) -> Option<Self> {
        // SAFETY: the caller's.
        NonNull::new(unsafe { objc_retain(object) }.0).map(Self)
    }

    /// The object.
    #[must_use]
    pub const fn object(&self) -> Object {
        Object(self.0.as_ptr())
    }

    /// The object for somebody who holds it in the place of this.
    #[must_use]
    pub const fn give(self) -> Object {
        let object = self.object();
        core::mem::forget(self);
        object
    }

    /// The object for somebody who takes it over in the course of the call, as what most messages give is.
    #[must_use]
    pub fn hand_over(self) -> Object {
        // SAFETY: this has held it, and does no longer.
        unsafe { objc_autorelease(self.give()) }
    }
}

impl Clone for Held {
    fn clone(&self) -> Self {
        // SAFETY: this holds it.
        unsafe { objc_retain(self.object()) };
        Self(self.0)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: this has held it, and does no longer.
        unsafe { objc_release(self.object()) };
    }
}

/// Does something, after which the objects go that messages have given meanwhile and that
/// nobody has taken over.
pub fn pool<T>(what: impl FnOnce() -> T) -> T {
    struct Ends(*mut c_void);
    impl Drop for Ends {
        fn drop(&mut self) {
            // SAFETY: the pool of the function below, and the last that this thread has begun.
            unsafe { objc_autoreleasePoolPop(self.0) };
        }
    }
    // SAFETY: the function takes nothing.
    let _ends = Ends(unsafe { objc_autoreleasePoolPush() });
    what()
}

/// A function that is a method: it takes an object, the message's name and what goes with that.
pub trait Implements: Copy {
    /// How what comes back, the object, the name and the rest are encoded.
    fn codes() -> String;
}

macro_rules! implements {
    ($(($($argument:ident),*)),* $(,)?) => {
        $(impl<$($argument: Encoded,)* R: Encoded> Implements for unsafe extern "C" fn(Object, Name, $($argument),*) -> R {
            fn codes() -> String {
                [R::CODE, "@:", $($argument::CODE),*].concat()
            }
        })*
    };
}

implements!((), (A), (A, B), (A, B, C));

/// A method of a class of one's own.
#[derive(Debug)]
pub struct Method {
    name: &'static CStr,
    codes: String,
    function: *const c_void,
}

impl Method {
    /// One for a message.
    #[must_use]
    pub fn of<F: Implements>(name: &'static CStr, function: F) -> Self {
        Self {
            name,
            codes: F::codes(),
            // SAFETY: a function's pointer is one, as every type with this trait is such a function.
            function: unsafe { core::mem::transmute_copy(&function) },
        }
    }
}

/// The name of the pointer that each object of a class of one's own has.
const OWN: &CStr = c"keptone";

/// Registers a class below one of the system's, with these methods, a pointer of its own for each object, and protocols
/// that it has; none where there is none to lie below, or one of this file's of the name already. It stays with the
/// process, and with it the file in which its functions lie.
///
/// Its name has a number behind it that no other file's class has, where in memory this one lies: a class' name is the
/// whole process', which may have two versions of a plugin at once.
///
/// # Safety
///
/// The functions take what goes with their messages and give what comes back.
#[must_use]
pub unsafe fn register(name: &str, above: &CStr, methods: &[Method], protocols: &[&CStr]) -> Option<Object> {
    static HERE: u8 = 0;
    let name = CString::new(format!("{name}_{:x}", (&raw const HERE).addr())).ok()?;
    let above = NonNull::new(class(above).0)?;
    // SAFETY: the class and the name are there.
    let class = unsafe { objc_allocateClassPair(Object(above.as_ptr()), name.as_ptr(), 0) };
    if class.is_none() {
        return None;
    }
    let room = size_of::<*mut c_void>();
    let alignment = u8::try_from(align_of::<*mut c_void>().ilog2()).unwrap_or(3);
    // SAFETY: the class has not been registered yet, and the pointer is as large and lies as it is said.
    unsafe { class_addIvar(class, OWN.as_ptr(), room, alignment, c"^v".as_ptr()) };
    for Method { name, codes, function } in methods {
        stay(*function);
        let codes = CString::new(codes.as_str()).ok()?;
        // SAFETY: the function is such a method, as the caller says, and the texts are there.
        unsafe { class_addMethod(class, Known::new(name).name(), *function, codes.as_ptr()) };
    }
    for protocol in protocols {
        // SAFETY: the name is there.
        let protocol = unsafe { objc_getProtocol(protocol.as_ptr()) };
        if !protocol.is_none() {
            // SAFETY: the class has not been registered yet, and the protocol is there.
            unsafe { class_addProtocol(class, protocol) };
        }
    }
    // SAFETY: the class has all that it is to have.
    unsafe { objc_registerClassPair(class) };
    Some(class)
}

/// The name of a class that is there.
///
/// # Safety
///
/// The object is a class.
#[must_use]
pub unsafe fn class_name(class: Object) -> &'static CStr {
    // SAFETY: the class is there.
    let name = unsafe { class_getName(class) };
    // SAFETY: the name ends with a 0, and is there as long as the class, which is the process' own time.
    unsafe { CStr::from_ptr(name) }
}

/// The pointer of an object's own, null where it has been given none.
///
/// # Safety
///
/// The object is there, and is of a class that [`register`] has made.
#[must_use]
pub unsafe fn own(object: Object) -> *mut c_void {
    let mut own = null_mut();
    // SAFETY: the object has such a pointer, as the caller says, and the place for it is there.
    unsafe { object_getInstanceVariable(object, OWN.as_ptr(), &raw mut own) };
    own
}

/// Gives an object a pointer of its own.
///
/// # Safety
///
/// As [`own`].
pub unsafe fn give_own(object: Object, own: *mut c_void) {
    // SAFETY: the object has such a pointer, as the caller says.
    unsafe { object_setInstanceVariable(object, OWN.as_ptr(), own) };
}

/// Sends a message on to the method that the class above has, from the method of a class of one's own.
///
/// # Safety
///
/// `F` is a function of C's that takes a pointer, a message's name and what goes with that message, and gives what comes
/// back; `class` is the one whose method calls this, and the object is there and of that class. `send` calls the
/// function with what it is given and what goes with the message.
pub unsafe fn above<F: Copy, R>(
    object: Object,
    class: Object,
    name: Name,
    send: impl FnOnce(F, *const c_void, Name) -> R,
) -> R {
    // SAFETY: the class is there.
    let class = unsafe { class_getSuperclass(class) };
    let above = Above { object, class };
    let function: unsafe extern "C" fn() = objc_msgSendSuper;
    // SAFETY: the runtime's function hands everything on as it has come, whatever the type is, as the caller says.
    let function: F = unsafe { core::mem::transmute_copy(&function) };
    send(function, (&raw const above).cast(), name)
}

#[cfg(test)]
mod tests {
    use super::{Held, Method, Name, Object, above, class, class_name, give_own, own, pool, register};
    use core::ffi::c_void;
    use core::ptr::null_mut;
    use std::sync::{Arc, OnceLock};

    crate::messages! {
        classes = "+NSObject" {
            fn alloc = "alloc"() -> Object;
        }
        object = "NSObject" {
            fn init = "init"() -> Object;
            fn hash = "hash"() -> usize;
            fn twice = "keptoneTwice:"(number: f64) -> f64;
            fn sum = "keptoneSum:with:"(one: u32, other: i64) -> i64;
        }
    }

    unsafe extern "C" fn twice(_: Object, _: Name, number: f64) -> f64 {
        2.0 * number
    }

    unsafe extern "C" fn sum(_: Object, _: Name, one: u32, other: i64) -> i64 {
        i64::from(one) + other
    }

    /// Every bit of what the class above has is the other way round.
    unsafe extern "C" fn hash(object: Object, name: Name) -> usize {
        type Function = unsafe extern "C" fn(*const c_void, Name) -> usize;
        // SAFETY: the function goes on with what has come.
        let send = |function: Function, object, name| unsafe { function(object, name) };
        // SAFETY: the type is that of the message's method, and the object is of the class.
        !unsafe { above(object, counted(), name, send) }
    }

    unsafe extern "C" fn gone(object: Object, name: Name) {
        type Function = unsafe extern "C" fn(*const c_void, Name);
        // SAFETY: the object is of the class below.
        let counts = unsafe { own(object) }.cast_const().cast::<()>();
        if !counts.is_null() {
            // SAFETY: the object has held it, and does no longer.
            unsafe { Arc::decrement_strong_count(counts) };
        }
        // SAFETY: the function goes on with what has come.
        let send = |function: Function, object, name| unsafe { function(object, name) };
        // SAFETY: as in `hash`.
        unsafe { above(object, counted(), name, send) };
    }

    /// A class whose objects count as one more holder of what is their own.
    fn counted() -> Object {
        static CLASS: OnceLock<usize> = OnceLock::new();
        let class = CLASS.get_or_init(|| {
            let methods = [
                Method::of::<unsafe extern "C" fn(Object, Name, f64) -> f64>(c"keptoneTwice:", twice),
                Method::of::<unsafe extern "C" fn(Object, Name, u32, i64) -> i64>(c"keptoneSum:with:", sum),
                Method::of::<unsafe extern "C" fn(Object, Name) -> usize>(c"hash", hash),
                Method::of::<unsafe extern "C" fn(Object, Name)>(c"dealloc", gone),
            ];
            // SAFETY: each function takes what comes with its message, and gives what comes back.
            let class = unsafe { register("KeptoneCounted", c"NSObject", &methods, &[c"NSObject"]) };
            class.unwrap().raw().expose_provenance()
        });
        Object::new(core::ptr::with_exposed_provenance_mut(*class))
    }

    fn made(counts: Option<&Arc<()>>) -> Held {
        // SAFETY: the class is there.
        let made = unsafe { classes::alloc(counted()) };
        // SAFETY: what has just been made.
        let made = unsafe { object::init(made) };
        // SAFETY: the message gives a holder of it.
        let made = unsafe { Held::given(made) }.unwrap();
        if let Some(counts) = counts {
            // SAFETY: the object is of the class, and holds it from now on.
            unsafe { give_own(made.object(), Arc::into_raw(Arc::clone(counts)).cast_mut().cast()) };
        }
        made
    }

    #[test]
    fn an_object_goes_with_the_last_who_holds_it() {
        let counts = Arc::new(());
        let count = || Arc::strong_count(&counts);
        let one = made(Some(&counts));
        let other = one.clone();
        assert_eq!((one == other, count()), (true, 2));
        drop(one);
        assert_eq!(count(), 2);
        drop(other);
        assert_eq!(count(), 1);
        // One that is handed over goes at the end of the pool, but where somebody holds it by then.
        for keeps in [false, true] {
            let kept = pool(|| {
                let object = made(Some(&counts)).hand_over();
                assert_eq!(count(), 2);
                // SAFETY: the object is there until the pool ends.
                unsafe { Held::of(object) }.filter(|_| keeps)
            });
            assert_eq!(count(), 1 + usize::from(keeps));
            drop(kept);
            assert_eq!(count(), 1);
        }
        // And one that is given away, with whoever has it then.
        let object = made(Some(&counts)).give();
        assert_eq!(count(), 2);
        // SAFETY: the object has been given to this.
        drop(unsafe { Held::given(object) });
        assert_eq!(count(), 1);
    }

    #[test]
    fn an_object_answers_by_its_class_and_by_the_one_above() {
        let made = made(None);
        // SAFETY: the object is of the class, and has been given nothing of its own.
        assert_eq!(unsafe { own(made.object()) }, null_mut());
        // SAFETY: the object takes the message, and any number with it.
        let twice = unsafe { object::twice(made.object(), 2.25) };
        assert_eq!(twice.to_bits(), 4.5_f64.to_bits());
        // SAFETY: as above.
        assert_eq!(unsafe { object::sum(made.object(), 7, -1 << 40) }, 7 - (1 << 40));
        // The class above tells its objects by where they lie.
        // SAFETY: as above.
        let hash = unsafe { object::hash(made.object()) };
        assert_eq!(hash, !made.object().raw().addr());
        // Nobody answers for none, and what comes back is 0.
        // SAFETY: any message may be sent to none.
        let twice = unsafe { object::twice(Object::NONE, 2.25) };
        assert_eq!(twice.to_bits(), 0);
        // SAFETY: as above.
        assert_eq!(unsafe { object::sum(Object::NONE, 7, 8) }, 0);
    }

    #[test]
    fn a_class_has_a_name_of_this_file_s_own_and_is_there_once() {
        assert!(class(c"KeptoneCounted").is_none());
        // SAFETY: the class is there.
        let name = unsafe { class_name(counted()) };
        assert!(name.to_str().unwrap().starts_with("KeptoneCounted_"));
        assert_eq!(class(name), counted());
        // SAFETY: a class without methods.
        assert!(unsafe { register("KeptoneCounted", c"NSObject", &[], &[]) }.is_none());
        // SAFETY: as above.
        assert!(unsafe { register("KeptoneOther", c"KeptoneHasNoSuchClass", &[], &[]) }.is_none());
        // Of protocols that the runtime does not know it has none.
        // SAFETY: as above.
        assert!(unsafe { register("KeptoneOther", c"NSObject", &[], &[c"KeptoneNone"]) }.is_some());
    }
}
