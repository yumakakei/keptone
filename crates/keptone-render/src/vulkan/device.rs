// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An instance of Vulkan, a device, and the device's objects, each of which goes
//! with its owner here: an object holds its device, and that its instance, so that
//! none goes before what was made of it.

use super::api::{
    self, BufferInfo, COHERENT, COLOUR, Create, Destroy, Extension, Functions, GetFunction, Handle, INCOMPLETE, Id,
    ImageInfo, InstanceInfo, LOCAL, MemoryInfo, MemoryProperties, Outcome, PLANE, PLANE_VIEW, Range, Requirements,
    USED_AS_TARGET, USED_FOR_COPIES, VISIBLE, ViewInfo, WHOLE_SIZE, WaylandInfo, Windows, XcbInfo,
};
use crate::gpu::Failure;
use keptone_platform::Lines;
use std::ffi::{CStr, c_char, c_void};
use std::mem::MaybeUninit;
use std::ptr::{NonNull, null, null_mut};
use std::rc::Rc;

/// Whether a call went well.
pub(super) fn went(function: &'static str, outcome: Outcome) -> Result<(), Failure> {
    if outcome < 0 {
        Err(Failure::Refused(function, outcome))
    } else {
        Ok(())
    }
}

/// All that a function lists, which says how many there are where it is given no
/// place for them.
pub(super) fn listed<T: Copy>(
    function: &'static str,
    blank: T,
    mut call: impl FnMut(&mut u32, *mut T) -> Outcome,
) -> Result<Vec<T>, Failure> {
    loop {
        let mut count = 0;
        went(function, call(&mut count, null_mut()))?;
        let mut list = vec![blank; size(count)];
        let outcome = call(&mut count, list.as_mut_ptr());
        went(function, outcome)?;
        // There may be more of them by now.
        if outcome != INCOMPLETE {
            list.truncate(size(count));
            return Ok(list);
        }
    }
}

/// What a function writes.
///
/// # Safety
///
/// `call` writes a whole `T` where its argument points to.
pub(super) unsafe fn written<T>(call: impl FnOnce(*mut T)) -> T {
    let mut place = MaybeUninit::uninit();
    call(place.as_mut_ptr());
    // SAFETY: `call` has written it, as the caller says.
    unsafe { place.assume_init() }
}

/// An instance of Vulkan.
#[derive(Debug)]
pub(super) struct Instance {
    pub(super) handle: Handle,
    pub(super) call: Functions,
    /// What draws on windows, where the system's Vulkan has it.
    pub(super) windows: Option<Windows>,
    /// What makes a surface of a window of X11's, and what of one of Wayland's.
    pub(super) of_xcb: Option<Create<XcbInfo>>,
    pub(super) of_wayland: Option<Create<WaylandInfo>>,
    /// The connections by which its drivers draw on windows, which stay until it has gone.
    pub(super) lines: Lines,
}

impl Instance {
    /// Makes one, with the extensions for windows that there are.
    ///
    /// # Safety
    ///
    /// `get` is the system's `vkGetInstanceProcAddr`.
    pub(super) unsafe fn new(get: GetFunction) -> Result<Rc<Self>, Failure> {
        const NAME: &str = "vkCreateInstance";
        const LIST: &CStr = c"vkEnumerateInstanceExtensionProperties";
        // SAFETY: a function that there is without an instance, and its type.
        let create: api::CreateInstance =
            unsafe { api::find(get, null_mut(), c"vkCreateInstance") }.ok_or(Failure::Absent(NAME))?;
        // SAFETY: a function that there is without an instance, and its type.
        let list: Option<api::InstanceExtensions> = unsafe { api::find(get, null_mut(), LIST) };
        let known = list.map(|function| {
            listed("vkEnumerateInstanceExtensionProperties", NO_EXTENSION, |count, list| {
                // SAFETY: no layer is named, and the list has room for so many.
                unsafe { function(null(), count, list) }
            })
        });
        let known = known.transpose()?.unwrap_or_default();
        let wanted = [api::SURFACE, api::XCB_SURFACE, api::WAYLAND_SURFACE];
        let extensions: Vec<*const c_char> = wanted
            .into_iter()
            .filter(|name| has(&known, name))
            .map(CStr::as_ptr)
            .collect();
        let about = api::AboutInfo {
            head: api::AboutInfo::HEAD,
            name: c"Keptone".as_ptr(),
            version: 0,
            engine: null(),
            engine_version: 0,
            api: api::VERSION,
        };
        let info = InstanceInfo {
            head: InstanceInfo::HEAD,
            flags: 0,
            application: &raw const about,
            layers: 0,
            layer_list: null(),
            extensions: count(extensions.len()),
            extension_list: extensions.as_ptr(),
        };
        let mut handle = null_mut();
        // SAFETY: what the description points to is there, and so is the place for the instance.
        went(NAME, unsafe { create(&raw const info, null(), &raw mut handle) })?;
        // SAFETY: the instance is this Vulkan's.
        let call = unsafe { Functions::find(get, handle) }.map_err(Failure::Absent)?;
        // SAFETY: as above.
        let windows = unsafe { Windows::find(get, handle) }.ok();
        // SAFETY: as above, and the function has this type.
        let of_xcb = unsafe { api::find(get, handle, c"vkCreateXcbSurfaceKHR") };
        // SAFETY: as above.
        let of_wayland = unsafe { api::find(get, handle, c"vkCreateWaylandSurfaceKHR") };
        Ok(Rc::new(Self {
            handle,
            call,
            windows: windows.filter(|_| has(&known, api::SURFACE)),
            of_xcb: of_xcb.filter(|_| has(&known, api::XCB_SURFACE)),
            of_wayland: of_wayland.filter(|_| has(&known, api::WAYLAND_SURFACE)),
            lines: Lines::default(),
        }))
    }
}

/// Whether an extension is one of a list.
pub(super) fn has(list: &[Extension], name: &CStr) -> bool {
    list.iter().any(|found| text(&found.name) == name.to_string_lossy())
}

/// What a list of extensions is filled with before it is one.
pub(super) const NO_EXTENSION: Extension = Extension {
    name: [0; 256],
    version: 0,
};

/// A string that a structure holds.
pub(super) fn text(characters: &[c_char]) -> String {
    let bytes = characters.iter().map(|character| character.to_ne_bytes()[0]);
    String::from_utf8_lossy(&bytes.take_while(|byte| *byte != 0).collect::<Vec<u8>>()).into_owned()
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: nothing of the instance's is left, as its devices hold it.
        unsafe { (self.call.destroy_instance)(self.handle, null()) };
    }
}

/// A device, and its one queue.
#[derive(Debug)]
pub(super) struct Open {
    pub(super) handle: Handle,
    pub(super) queue: Handle,
    /// The queue's family.
    pub(super) family: u32,
    pub(super) memory: MemoryProperties,
    /// The most pixels that an image has in a row or in a column.
    pub(super) longest: u32,
    /// Whether it draws on windows, and whether it tells who shows them what has changed.
    pub(super) windows: [bool; 2],
    pub(super) call: Functions,
    pub(super) physical: Handle,
    /// Goes after the device.
    pub(super) instance: Rc<Instance>,
}

impl Open {
    /// Makes an object of the device's.
    ///
    /// # Safety
    ///
    /// `create` and `destroy` are the device's functions for one kind of object, and everything that `info` points to
    /// is there and as Vulkan's specification asks for.
    pub(super) unsafe fn make<T>(
        self: &Rc<Self>,
        name: &'static str,
        (create, destroy): (Create<T>, Destroy),
        info: &T,
    ) -> Result<Object, Failure> {
        let mut id = 0;
        // SAFETY: the device is there, and the description is whole, as the caller says.
        went(name, unsafe { create(self.handle, info, null(), &raw mut id) })?;
        // SAFETY: the device has made it just now, and it goes by this function.
        Ok(unsafe { self.own(id, destroy) })
    }

    /// Lets an object of the device's go with its owner here.
    ///
    /// # Safety
    ///
    /// Nobody else lets it go, and `destroy` is the device's function that does for its kind.
    pub(super) unsafe fn own(self: &Rc<Self>, id: Id, destroy: Destroy) -> Object {
        Object {
            id,
            destroy,
            open: Rc::clone(self),
        }
    }

    /// Takes memory for a buffer or an image, of the first of some kinds of memory that the device has and that has
    /// room left.
    fn allocate(self: &Rc<Self>, needs: &Requirements, kinds: &[u32]) -> Result<Object, Failure> {
        let types = &self.memory.type_list[..size(self.memory.types).min(self.memory.type_list.len())];
        let mut failure = Failure::Absent("memory of the kind that is needed");
        for flags in kinds {
            for (kind, _) in (0..)
                .zip(types)
                .filter(|(kind, found)| needs.types >> kind & 1 == 1 && found.flags & flags == *flags)
            {
                let info = MemoryInfo {
                    head: MemoryInfo::HEAD,
                    size: needs.size,
                    kind,
                };
                let functions = (self.call.allocate_memory, self.call.free_memory);
                // SAFETY: the description points to nothing, and its kind of memory is one of the device's.
                match unsafe { self.make("vkAllocateMemory", functions, &info) } {
                    Ok(memory) => return Ok(memory),
                    Err(refused) => failure = refused,
                }
            }
        }
        Err(failure)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: nothing of the device's is left, as its objects hold it, and it does nothing any more, as each list of
        // commands is waited for before what it draws with goes.
        unsafe { (self.call.destroy_device)(self.handle, null()) };
    }
}

/// An object of a device's, which goes with this.
#[derive(Debug)]
pub(super) struct Object {
    pub(super) id: Id,
    destroy: Destroy,
    open: Rc<Open>,
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: the object is the device's, which this holds, and is not used after it: what the device still draws
        // with is held until it has.
        unsafe { (self.destroy)(self.open.handle, self.id, null()) };
    }
}

/// A buffer in memory that the processor writes or reads as well.
#[derive(Debug)]
pub(super) struct Room {
    pub(super) buffer: Object,
    /// Where the processor has it.
    bytes: NonNull<u8>,
    size: usize,
    _memory: Object,
}

impl Room {
    /// The kinds of memory for what the processor writes and the graphics processor reads: its own where there is
    /// such.
    pub(super) const WRITTEN: [u32; 2] = [LOCAL | VISIBLE | COHERENT, VISIBLE | COHERENT];

    /// Makes one of so many bytes at the least.
    pub(super) fn new(open: &Rc<Open>, size: usize, usage: u32, kinds: &[u32]) -> Result<Self, Failure> {
        let size = size.max(16);
        let info = BufferInfo {
            head: BufferInfo::HEAD,
            flags: 0,
            size: long(size),
            usage,
            sharing: 0,
            families: 0,
            family_list: null(),
        };
        let call = &open.call;
        // SAFETY: the description points to nothing.
        let buffer = unsafe { open.make("vkCreateBuffer", (call.create_buffer, call.destroy_buffer), &info) }?;
        let needs = |place: *mut Requirements| {
            // SAFETY: the buffer is the device's, and the place for what it needs is there.
            unsafe { (call.buffer_needs)(open.handle, buffer.id, place) };
        };
        // SAFETY: the function writes the whole of it.
        let needs = unsafe { written(needs) };
        let memory = open.allocate(&needs, kinds)?;
        // SAFETY: the memory is new, is of a kind and a size that the buffer can take, and both are the device's.
        went("vkBindBufferMemory", unsafe {
            (call.bind_buffer)(open.handle, buffer.id, memory.id, 0)
        })?;
        let mut bytes: *mut c_void = null_mut();
        // SAFETY: the memory is of a kind that the processor sees, and is given to it once.
        went("vkMapMemory", unsafe {
            (call.map_memory)(open.handle, memory.id, 0, WHOLE_SIZE, 0, &raw mut bytes)
        })?;
        Ok(Self {
            buffer,
            bytes: NonNull::new(bytes.cast()).ok_or(Failure::Absent("mapped memory"))?,
            size,
            _memory: memory,
        })
    }

    /// How many bytes it has.
    pub(super) const fn size(&self) -> usize {
        self.size
    }

    /// Writes items one after another from a byte on, the size of an item to the next.
    ///
    /// # Safety
    ///
    /// The graphics processor reads none of these bytes meanwhile.
    ///
    /// # Panics
    ///
    /// Where they do not lie within it.
    pub(super) unsafe fn write<T: Copy>(&self, from: usize, items: &[T]) {
        assert!(from.is_multiple_of(align_of::<T>()) && from + size_of_val(items) <= self.size);
        // SAFETY: the place lies within the buffer.
        let to = unsafe { self.bytes.add(from) };
        // SAFETY: the bytes lie within the buffer, which the system maps at the start of a page, and nothing else has
        // them, as the caller says of the graphics processor.
        unsafe {
            to.cast::<T>()
                .copy_from_nonoverlapping(NonNull::from(items).cast(), items.len());
        }
    }

    /// So many words from the start.
    ///
    /// # Safety
    ///
    /// The graphics processor has written them, or somebody has, and writes none of them meanwhile.
    ///
    /// # Panics
    ///
    /// Where they do not lie within it.
    pub(super) unsafe fn words(&self, count: usize) -> Vec<u32> {
        assert!(4 * count <= self.size);
        // SAFETY: the words lie within the buffer, which the system maps at the start of a page, and have been written.
        unsafe { std::slice::from_raw_parts(self.bytes.cast::<u32>().as_ptr(), count) }.to_vec()
    }
}

/// An image to draw on and to copy from, off the screen.
#[derive(Debug)]
pub(super) struct Picture {
    pub(super) view: Object,
    pub(super) image: Object,
    _memory: Object,
}

/// The whole of an image of one level and one layer.
pub(super) const WHOLE: Range = Range {
    aspect: COLOUR,
    level: 0,
    levels: 1,
    layer: 0,
    layers: 1,
};

impl Picture {
    /// Makes one.
    pub(super) fn new(open: &Rc<Open>, format: u32, [width, height]: [u32; 2]) -> Result<Self, Failure> {
        if ![width, height].iter().all(|side| (1..=open.longest).contains(side)) {
            return Err(Failure::Absent("images of this size"));
        }
        let info = ImageInfo {
            head: ImageInfo::HEAD,
            flags: 0,
            kind: PLANE,
            format,
            extent: [width, height, 1],
            levels: 1,
            layers: 1,
            samples: 1,
            tiling: 0,
            usage: USED_AS_TARGET | USED_FOR_COPIES,
            sharing: 0,
            families: 0,
            family_list: null(),
            layout: 0,
        };
        let call = &open.call;
        // SAFETY: the description points to nothing.
        let image = unsafe { open.make("vkCreateImage", (call.create_image, call.destroy_image), &info) }?;
        let needs = |place: *mut Requirements| {
            // SAFETY: the image is the device's, and the place for what it needs is there.
            unsafe { (call.image_needs)(open.handle, image.id, place) };
        };
        // SAFETY: the function writes the whole of it.
        let needs = unsafe { written(needs) };
        let memory = open.allocate(&needs, &[LOCAL, 0])?;
        // SAFETY: the memory is new, is of a kind and a size that the image can take, and both are the device's.
        went("vkBindImageMemory", unsafe {
            (call.bind_image)(open.handle, image.id, memory.id, 0)
        })?;
        // SAFETY: the image is the device's and has its memory, and goes after the view.
        let view = unsafe { view(open, image.id, format) }?;
        Ok(Self {
            view,
            image,
            _memory: memory,
        })
    }
}

/// A view of an image, by which commands draw on it.
///
/// # Safety
///
/// The image is the device's, of this format, one to draw on, and stays until the view has gone.
pub(super) unsafe fn view(open: &Rc<Open>, image: Id, format: u32) -> Result<Object, Failure> {
    let info = ViewInfo {
        head: ViewInfo::HEAD,
        flags: 0,
        image,
        kind: PLANE_VIEW,
        format,
        channels: [0; 4],
        range: WHOLE,
    };
    // SAFETY: the description points to nothing, and the image is as the caller says.
    unsafe {
        open.make(
            "vkCreateImageView",
            (open.call.create_view, open.call.destroy_view),
            &info,
        )
    }
}

/// A number of Vulkan's as a count of things in memory.
#[expect(clippy::as_conversions, reason = "a usize has 64 bits on every target")]
pub(super) const fn size(number: u32) -> usize {
    number as usize
}

/// How many there are, as Vulkan has it.
pub(super) fn count(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

/// A size as Vulkan has it.
#[expect(clippy::as_conversions, reason = "a usize has 64 bits on every target")]
const fn long(size: usize) -> u64 {
    size as u64
}
