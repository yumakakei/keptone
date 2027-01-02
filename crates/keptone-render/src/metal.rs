// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The drawing by a graphics processor through Metal \[METAL\], on macOS (docs/DESIGN.md
//! §8.3).
//!
//! A frame is one buffer of shapes, one of the masks' words, and a call for each run of
//! shapes that one of the three programs of shaders/shapes.metal draws. A device has the
//! programs and the masks, which everything that is drawn by it shares; what is drawn on
//! has a buffer for its shapes, which it takes again once the graphics processor has done
//! with them. All of it belongs to one thread.
//!
//! A window's image has nothing of what it showed before once it is drawn on again, so
//! that a frame that differs anywhere from the last one is drawn as a whole.

mod api;

use crate::colour::Colour;
use crate::damage::Marks;
use crate::gpu::list::{List, Program};
use crate::gpu::{self, Failure, Shown};
use crate::scene::{Masks, Rect, Scene, Shape};
use keptone_platform::{Place, Window};
use keptone_sys::objc::{Held, Object, class, pool};
use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::ptr::NonNull;
use std::rc::Rc;

/// The system's graphics processors.
#[derive(Debug)]
pub struct Metal {
    processors: Vec<Processor>,
}

/// A graphics processor.
#[derive(Debug)]
pub struct Processor {
    device: Held,
    name: String,
}

impl Processor {
    /// What the system calls it.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether it is a program that runs on the processor itself, which macOS has none of.
    #[must_use]
    pub const fn is_software(&self) -> bool {
        false
    }
}

/// An object's text.
fn read(text: Object) -> String {
    // SAFETY: the object is a text, or none.
    let bytes = unsafe { api::text::read(text) };
    if bytes.is_null() {
        return String::new();
    }
    // SAFETY: the bytes end with a 0, and stay as long as the text, which the pool around this has.
    unsafe { CStr::from_ptr(bytes) }.to_string_lossy().into_owned()
}

/// A text for a message, which goes with the pool around it.
fn text(text: &str) -> Object {
    let text = CString::new(text).unwrap_or_default();
    // SAFETY: the class is there, and the text ends with a 0.
    unsafe { api::texts::of(class(c"NSString"), text.as_ptr()) }
}

/// A holder of what a message has made, or why there is none.
///
/// # Safety
///
/// The object is none, or this is given a holder of it.
unsafe fn made(message: &'static str, object: Object) -> Result<Held, Failure> {
    // SAFETY: the caller's.
    unsafe { Held::given(object) }.ok_or(Failure::Refused(message, 0))
}

/// The same of what one makes that tells why it has not.
///
/// # Safety
///
/// As [`made`], and what is told is there or none.
unsafe fn made_or(message: &'static str, object: Object, failure: Object) -> Result<Held, Failure> {
    // SAFETY: the failure is one, or none, whose number is 0.
    let code = unsafe { api::failure::code(failure) };
    // SAFETY: the caller's.
    let held = unsafe { Held::given(object) };
    held.ok_or(Failure::Refused(message, i32::try_from(code).unwrap_or(-1)))
}

impl Metal {
    /// Finds the graphics processors that the system has.
    ///
    /// # Errors
    ///
    /// Where there is no Metal.
    pub fn new() -> Result<Self, Failure> {
        pool(|| {
            // SAFETY: the function takes nothing.
            let all = unsafe { api::MTLCopyAllDevices() };
            // SAFETY: it gives a holder of an array.
            let all = unsafe { made("MTLCopyAllDevices", all) }?;
            // SAFETY: the array is there.
            let count = unsafe { api::array::count(all.object()) };
            let processor = |place| {
                // SAFETY: the array has so many.
                let device = unsafe { api::array::at(all.object(), place) };
                // SAFETY: the array holds it.
                let device = unsafe { Held::of(device) }?;
                // SAFETY: the device is there.
                let name = read(unsafe { api::device::name(device.object()) });
                Some(Processor { device, name })
            };
            Ok(Self {
                processors: (0..count).filter_map(processor).collect(),
            })
        })
    }

    /// The graphics processors, by whose places here [`Self::open`] takes them.
    #[must_use]
    pub fn processors(&self) -> &[Processor] {
        &self.processors
    }

    /// Opens one of them.
    ///
    /// # Errors
    ///
    /// Where there are not so many, or its driver cannot give what is needed.
    pub fn open(&self, place: usize) -> Result<Device, Failure> {
        let processor = self
            .processors
            .get(place)
            .ok_or(Failure::Absent("such graphics processor"))?;
        let device = processor.device.clone();
        pool(|| {
            // SAFETY: the device is there.
            let queue = unsafe { api::device::queue(device.object()) };
            // SAFETY: the message gives a holder of it.
            let queue = unsafe { made("newCommandQueue", queue) }?;
            Ok(Device(Rc::new(Shared {
                programs: Programs::new(device.object())?,
                frame: RefCell::default(),
                queue,
                device,
            })))
        })
    }
}

/// The system's graphics processors that draw by Metal.
///
/// # Errors
///
/// Where the system has none of it.
pub fn devices(_: bool) -> Result<gpu::Devices, Failure> {
    let system = Metal::new()?;
    Ok(Box::new((0..system.processors.len()).map(move |place| {
        let device = system.open(place);
        let device = device.map(|device| -> Box<dyn gpu::Device> { Box::new(device) });
        (system.processors[place].name.clone(), device)
    })))
}

/// A graphics processor that draws, with its programs and the masks.
#[derive(Debug)]
pub struct Device(Rc<Shared>);

/// What everything that a device draws on shares.
#[derive(Debug)]
struct Shared {
    programs: Programs,
    frame: RefCell<Frame>,
    queue: Held,
    device: Held,
}

/// What the frames are made with one after another.
#[derive(Debug, Default)]
struct Frame {
    list: List,
    masks: Stored,
}

/// The masks as the graphics processor has them.
#[derive(Debug, Default)]
struct Stored {
    room: Option<Rc<Room>>,
    words: usize,
    name: u64,
}

impl Stored {
    /// The buffer that has every word of a store: the one that there is with those that it lacks written behind the
    /// others, or a larger one, or one for another store.
    fn with(&mut self, shared: &Shared, masks: &Masks) -> Result<Rc<Room>, Failure> {
        let words = masks.words();
        let bytes = size_of_val(words);
        let kept = self
            .room
            .take()
            .filter(|room| masks.name() == self.name && bytes <= room.size);
        let room = if let Some(room) = kept {
            room
        } else {
            self.words = 0;
            Rc::new(Room::new(shared, bytes.next_power_of_two().max(1 << 20))?)
        };
        // SAFETY: the graphics processor reads the words before these alone, as every shape that it draws has a mask
        // among them.
        unsafe { room.write(4 * self.words, &words[self.words..]) };
        (self.words, self.name) = (words.len(), masks.name());
        self.room = Some(Rc::clone(&room));
        Ok(room)
    }
}

/// A buffer in memory that both processors see.
#[derive(Debug)]
struct Room {
    bytes: NonNull<u8>,
    size: usize,
    buffer: Held,
}

impl Room {
    /// Makes one of so many bytes at the least.
    fn new(shared: &Shared, size: usize) -> Result<Self, Failure> {
        let size = size.max(16);
        // SAFETY: the device is there.
        let buffer = unsafe { api::device::buffer(shared.device.object(), size, api::SEEN_BY_BOTH) };
        // SAFETY: the message gives a holder of it.
        let buffer = unsafe { made("newBufferWithLength:options:", buffer) }?;
        // SAFETY: the buffer is there.
        let bytes = unsafe { api::buffer::bytes(buffer.object()) };
        Ok(Self {
            bytes: NonNull::new(bytes.cast()).ok_or(Failure::Absent("memory that both processors see"))?,
            size,
            buffer,
        })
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
    unsafe fn write<T: Copy>(&self, from: usize, items: &[T]) {
        assert!(from.is_multiple_of(align_of::<T>()) && from + size_of_val(items) <= self.size);
        // SAFETY: the place lies within the buffer.
        let to = unsafe { self.bytes.add(from) };
        // SAFETY: the bytes lie within the buffer, which the system has at the start of a page, and nothing else has
        // them, as the caller says of the graphics processor.
        unsafe {
            to.cast::<T>()
                .copy_from_nonoverlapping(NonNull::from(items).cast(), items.len());
        }
    }
}

/// The three programs, each at its place in [`Program::ALL`].
#[derive(Debug)]
struct Programs([Held; 3]);

impl Programs {
    fn new(device: Object) -> Result<Self, Failure> {
        // SAFETY: the class is there, or it is none.
        let options = unsafe { api::classes::alloc(class(c"MTLCompileOptions")) };
        // SAFETY: what has just been made, or none.
        let options = unsafe { api::options::init(options) };
        // SAFETY: the message gives a holder of it.
        let options = unsafe { made("MTLCompileOptions", options) }?;
        // What is worked out differs from the formulas by the roundings alone.
        // SAFETY: the options are there.
        unsafe { api::options::set_mathematics(options.object(), api::AS_IEEE_HAS_IT) };
        let source = text(include_str!("../shaders/shapes.metal"));
        let mut failure = Object::NONE;
        // SAFETY: the device, the source and the options are there, and so is the place for a failure.
        let library = unsafe { api::device::library(device, source, options.object(), &raw mut failure) };
        // SAFETY: the message gives a holder of it, and what it tells stays with the pool around this.
        let library = unsafe { made_or("newLibraryWithSource:options:error:", library, failure) }?;
        let function = |name: &str| {
            // SAFETY: the library and the name are there.
            let function = unsafe { api::library::function(library.object(), text(name)) };
            // SAFETY: the message gives a holder of it.
            unsafe { made("newFunctionWithName:", function) }
        };
        let corners = function("corners")?;
        let pipeline = |program: Program| {
            let name = match program {
                Program::Solid => "solid",
                Program::Mask => "mask",
                Program::Formula => "formula",
            };
            pipeline(device, &corners, &function(name)?, program == Program::Mask)
        };
        let [solid, mask, formula] = Program::ALL.map(pipeline);
        Ok(Self([solid?, mask?, formula?]))
    }
}

/// A program with all that the device has to know of how it draws: each shape as two triangles, whose corners the first
/// stage works out from their numbers, and its light added to what it leaves of the light below, by the second output's
/// shares for each channel where there are two.
fn pipeline(device: Object, corners: &Held, pixels: &Held, two: bool) -> Result<Held, Failure> {
    // SAFETY: the class is there, or it is none.
    let info = unsafe { api::classes::alloc(class(c"MTLRenderPipelineDescriptor")) };
    // SAFETY: what has just been made, or none.
    let info = unsafe { api::pipeline_info::init(info) };
    // SAFETY: the message gives a holder of it.
    let info = unsafe { made("MTLRenderPipelineDescriptor", info) }?;
    // SAFETY: both are there.
    unsafe { api::pipeline_info::set_corners(info.object(), corners.object()) };
    // SAFETY: as above.
    unsafe { api::pipeline_info::set_pixels(info.object(), pixels.object()) };
    // SAFETY: the description is there.
    let targets = unsafe { api::pipeline_info::targets(info.object()) };
    // SAFETY: it has some of them.
    let target = unsafe { api::pipeline_targets::at(targets, 0) };
    let below = if two {
        [api::REST_OF_SECOND, api::REST_OF_SECOND_ALPHA]
    } else {
        [api::REST; 2]
    };
    // SAFETY: the target is there.
    unsafe { api::pipeline_target::set_format(target, api::CODED) };
    // SAFETY: as above.
    unsafe { api::pipeline_target::set_blending(target, true) };
    // SAFETY: as above.
    unsafe { api::pipeline_target::set_light(target, api::ONE) };
    // SAFETY: as above.
    unsafe { api::pipeline_target::set_below(target, below[0]) };
    // SAFETY: as above.
    unsafe { api::pipeline_target::set_opacity(target, api::ONE) };
    // SAFETY: as above.
    unsafe { api::pipeline_target::set_opacity_below(target, below[1]) };
    let mut failure = Object::NONE;
    // SAFETY: the device and the description are there, and so is the place for a failure.
    let pipeline = unsafe { api::device::pipeline(device, info.object(), &raw mut failure) };
    // SAFETY: the message gives a holder of it, and what it tells stays with the pool around this.
    unsafe { made_or("newRenderPipelineStateWithDescriptor:error:", pipeline, failure) }
}

/// What a frame is drawn on.
#[derive(Clone, Copy, Debug)]
struct Target {
    texture: Object,
    size: [u32; 2],
    /// Whether it begins from black, and else from what is there.
    is_new: bool,
    /// What is to be shown of a window once it has been drawn, or none.
    drawable: Object,
}

/// What draws one frame after another: the frame's shapes, which are taken again once the graphics processor has done
/// with them.
#[derive(Debug)]
struct Slot {
    /// What the graphics processor does, where nobody has waited for that.
    commands: Option<Held>,
    shapes: Option<Room>,
    /// The masks that it draws with, which there may be other ones of by now.
    masks: Option<Rc<Room>>,
    shared: Rc<Shared>,
}

impl Slot {
    fn new(shared: &Rc<Shared>) -> Self {
        Self {
            commands: None,
            shapes: None,
            masks: None,
            shared: Rc::clone(shared),
        }
    }

    /// Waits until the graphics processor has done what it was last given.
    fn wait(&mut self) -> Result<(), Failure> {
        let Some(commands) = self.commands.take() else {
            return Ok(());
        };
        // SAFETY: the commands are there, and have been handed over.
        unsafe { api::commands::wait(commands.object()) };
        self.masks = None;
        // SAFETY: the commands are there.
        if unsafe { api::commands::status(commands.object()) } != api::FAILED {
            return Ok(());
        }
        // SAFETY: as above.
        let failure = pool(|| {
            // SAFETY: as above.
            let failure = unsafe { api::commands::failure(commands.object()) };
            // SAFETY: the failure is there as long as the pool around this, or it is none.
            unsafe { api::failure::code(failure) }
        });
        Err(Failure::Refused(
            "MTLCommandBuffer",
            i32::try_from(failure).unwrap_or(-1),
        ))
    }

    /// Draws parts of a scene that share no pixel, from black on.
    fn draw(&mut self, target: &Target, shapes: &[Shape], masks: &Masks, parts: &[Rect]) -> Result<(), Failure> {
        self.wait()?;
        let shared = Rc::clone(&self.shared);
        let mut frame = shared.frame.borrow_mut();
        let Frame { list, masks: stored } = &mut *frame;
        if target.is_new {
            list.fill(shapes, masks.words().len(), parts);
        } else {
            // What does not begin from black as a whole has black below the rest.
            let mut ground = Scene::new(Rect::new(0, 0, i32::MAX, i32::MAX));
            for part in parts {
                ground.solid(*part, Colour([0.0, 0.0, 0.0, 1.0]));
            }
            let shapes: Vec<Shape> = ground.shapes().iter().chain(shapes).copied().collect();
            list.fill(&shapes, masks.words().len(), parts);
        }
        let masks = stored.with(&shared, masks)?;
        let bytes = size_of_val(list.shapes.as_slice());
        let kept = self.shapes.take().filter(|room| bytes <= room.size);
        let room = if let Some(room) = kept {
            room
        } else {
            Room::new(&shared, bytes.next_power_of_two().max(1 << 16))?
        };
        // SAFETY: the graphics processor has done with the shapes that it was given before.
        unsafe { room.write(0, &list.shapes) };
        let buffers = [&room.buffer, &masks.buffer].map(Held::object);
        let commands = pool(|| record(&shared, target, buffers, list))?;
        (self.shapes, self.masks) = (Some(room), Some(masks));
        self.commands = Some(commands);
        Ok(())
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        // Where that fails the device is lost, and does nothing any more.
        let _ = self.wait();
    }
}

/// Hands a frame over to the graphics processor, whose buffers have the list's shapes and every word of their masks.
fn record(shared: &Shared, target: &Target, buffers: [Object; 2], list: &List) -> Result<Held, Failure> {
    // SAFETY: the queue is there.
    let commands = unsafe { api::queue::commands(shared.queue.object()) };
    // SAFETY: the commands are there as long as the pool around this, or none.
    let commands = unsafe { Held::of(commands) }.ok_or(Failure::Refused("commandBuffer", 0))?;
    // SAFETY: the class is there.
    let pass = unsafe { api::passes::new(class(c"MTLRenderPassDescriptor")) };
    // SAFETY: the pass is there.
    let targets = unsafe { api::pass::targets(pass) };
    // SAFETY: it has some of them.
    let on = unsafe { api::pass_targets::at(targets, 0) };
    // SAFETY: both are there.
    unsafe { api::pass_target::set_texture(on, target.texture) };
    // SAFETY: the target is there.
    unsafe { api::pass_target::set_beginning(on, if target.is_new { api::CLEARS } else { api::KEEPS }) };
    // SAFETY: as above.
    unsafe { api::pass_target::set_end(on, api::STORES) };
    // SAFETY: as above.
    unsafe { api::pass_target::set_ground(on, api::Colour([0.0, 0.0, 0.0, 1.0])) };
    // SAFETY: the commands and the pass are there.
    let encoder = unsafe { api::commands::encoder(commands.object(), pass) };
    if encoder.is_none() {
        return Err(Failure::Refused("renderCommandEncoderWithDescriptor:", 0));
    }
    let [width, height] = target.size.map(single);
    // The target's upper side is where its second axis has 1.
    let map = [2.0 / width, -2.0 / height, -1.0, 1.0];
    // SAFETY: so many bytes are there, of which the message makes a copy.
    unsafe { api::encoder::set_corner_bytes(encoder, (&raw const map).cast(), size_of_val(&map), 0) };
    // SAFETY: the buffer is there, and stays until the slot has waited.
    unsafe { api::encoder::set_corner_buffer(encoder, buffers[0], 0, 1) };
    // SAFETY: as above.
    unsafe { api::encoder::set_pixel_buffer(encoder, buffers[1], 0, 0) };
    for run in &list.runs {
        let pipeline = shared.programs.0[run.program.place()].object();
        // SAFETY: the program is the device's, for targets of this one's format.
        unsafe { api::encoder::set_pipeline(encoder, pipeline) };
        let [count, first] = [run.count, run.first].map(size);
        // SAFETY: the program has all that it reads: these shapes of the first buffer and the second one's words.
        unsafe { api::encoder::draw(encoder, api::STRIP, 0, 4, count, first) };
    }
    // SAFETY: the encoder is there, and has not ended yet.
    unsafe { api::encoder::end(encoder) };
    if !target.drawable.is_none() {
        // SAFETY: the drawable is there, and is the one whose texture is drawn on.
        unsafe { api::commands::show(commands.object(), target.drawable) };
    }
    // SAFETY: the commands are there, and nothing is written into them any more.
    unsafe { api::commands::commit(commands.object()) };
    Ok(commands)
}

fn size(count: u32) -> usize {
    usize::try_from(count).unwrap_or(usize::MAX)
}

/// An image's side as a place on it.
fn side(length: u32) -> i32 {
    i32::try_from(length).unwrap_or(i32::MAX)
}

/// An image's side as the programs have it.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "an image's sides are far below 2²⁴"
)]
const fn single(length: u32) -> f32 {
    length as f32
}

/// The longest side that an image of any of these graphics processors may have.
const LONGEST: u32 = 16_384;

/// An image off the screen: for tests, and for pictures of the editor.
#[derive(Debug)]
pub struct Image {
    slot: Slot,
    texture: Held,
    size: [u32; 2],
    drawn: bool,
}

impl Device {
    /// An image off the screen of so many pixels wide and high, to draw on and to read.
    ///
    /// # Errors
    ///
    /// Where the graphics processor has no images of this size, or no memory left for it.
    pub fn image(&self, width: u32, height: u32) -> Result<Image, Failure> {
        if ![width, height].iter().all(|side| (1..=LONGEST).contains(side)) {
            return Err(Failure::Absent("images of this size"));
        }
        let shared = &self.0;
        let texture = pool(|| {
            // SAFETY: the class is there.
            let info = unsafe {
                api::texture_infos::plane(
                    class(c"MTLTextureDescriptor"),
                    api::CODED,
                    size(width),
                    size(height),
                    false,
                )
            };
            // SAFETY: the description is there.
            unsafe { api::texture_info::set_usage(info, api::DRAWN_ON) };
            // SAFETY: as above.
            unsafe { api::texture_info::set_storage(info, api::SHARED) };
            // SAFETY: the device and the description are there.
            let texture = unsafe { api::device::texture(shared.device.object(), info) };
            // SAFETY: the message gives a holder of it.
            unsafe { made("newTextureWithDescriptor:", texture) }
        })?;
        Ok(Image {
            slot: Slot::new(shared),
            texture,
            size: [width, height],
            drawn: false,
        })
    }

    /// Draws on a window from now on, whose place stays for as long as this does.
    ///
    /// # Errors
    ///
    /// Where the window has gone.
    pub fn surface(&self, window: &Window) -> Result<Surface, Failure> {
        let place = window.place().ok_or(Failure::Absent("window for who draws"))?;
        place.draw_by(self.0.device.clone(), api::CODED);
        Ok(Surface {
            slots: [Slot::new(&self.0), Slot::new(&self.0)],
            turn: 0,
            shown: Marks::default(),
            place,
        })
    }
}

impl Image {
    /// Draws parts of a scene anew, from black on, and leaves the rest as it is. The parts share no pixel. The first
    /// time all of it is drawn, whatever they are.
    ///
    /// # Errors
    ///
    /// Where the graphics processor has no memory left or is lost.
    pub fn draw(&mut self, shapes: &[Shape], masks: &Masks, parts: &[Rect]) -> Result<(), Failure> {
        let whole = Rect::new(0, 0, side(self.size[0]), side(self.size[1]));
        let parts: Vec<Rect> = if self.drawn {
            let parts = parts.iter().map(|part| part.within(whole));
            parts.filter(|part| !part.is_empty()).collect()
        } else {
            vec![whole]
        };
        let target = Target {
            texture: self.texture.object(),
            size: self.size,
            is_new: !self.drawn,
            drawable: Object::NONE,
        };
        self.slot.draw(&target, shapes, masks, &parts)?;
        self.drawn = true;
        Ok(())
    }

    /// Its rows one after another, a pixel as 0xffRRGGBB by sRGB's codes, and black before anything is drawn.
    ///
    /// # Errors
    ///
    /// Where the graphics processor has no memory left or is lost.
    pub fn pixels(&mut self) -> Result<Vec<u32>, Failure> {
        let [wide, high] = self.size.map(size);
        let mut pixels = vec![0xff00_0000; wide * high];
        self.slot.wait()?;
        if self.drawn {
            let region = api::Region {
                from: [0; 3],
                size: [wide, high, 1],
            };
            // SAFETY: the texture has these pixels, which nothing draws on any more, and there is room for all of them.
            unsafe { api::texture::read(self.texture.object(), pixels.as_mut_ptr().cast(), 4 * wide, region, 0) };
        }
        Ok(pixels.into_iter().map(|pixel| pixel | 0xff00_0000).collect())
    }
}

/// A window that a device draws on.
#[derive(Debug)]
pub struct Surface {
    /// One draws while the graphics processor may still have the other's.
    slots: [Slot; 2],
    turn: usize,
    /// What the window shows.
    shown: Marks,
    /// The window stays until this has gone.
    place: Place,
}

impl Surface {
    /// Draws a frame of so many pixels, where it differs from what the window shows, and has it shown. `ask` is called
    /// just before that: the window's word for the next frame comes with this one.
    ///
    /// # Errors
    ///
    /// Where the graphics processor has no memory left or is lost.
    pub fn draw(
        &mut self,
        shapes: &[Shape],
        masks: &Masks,
        asked: [u32; 2],
        ask: impl FnOnce(),
    ) -> Result<Shown, Failure> {
        if asked.iter().any(|side| *side > LONGEST) {
            return Ok(Shown::Gone);
        }
        let next = Marks::new(shapes, masks, asked.map(side));
        if next == self.shown {
            return Ok(Shown::Same);
        }
        let Some(layer) = self.place.raw() else {
            return Ok(Shown::Later);
        };
        let slot = &mut self.slots[self.turn];
        slot.wait()?;
        // The image goes back to the layer once nobody holds it, which the pool's end sees to.
        let is_drawn = pool(|| {
            // SAFETY: the layer is there.
            let drawable = unsafe { api::layer::next(layer) };
            // SAFETY: the image is there, or none.
            let texture = unsafe { api::drawable::texture(drawable) };
            // SAFETY: the texture is there, or none.
            let sides = [unsafe { api::texture::width(texture) }, unsafe {
                api::texture::height(texture)
            }];
            // There is none where the display has taken none of the last ones, and one of another size where the view
            // has that by now, of which its window hears soon.
            if sides != asked.map(size) {
                return Ok(false);
            }
            let target = Target {
                texture,
                size: asked,
                is_new: true,
                drawable,
            };
            let whole = Rect::new(0, 0, side(asked[0]), side(asked[1]));
            ask();
            slot.draw(&target, shapes, masks, &[whole]).map(|()| true)
        })?;
        if !is_drawn {
            return Ok(Shown::Later);
        }
        self.turn ^= 1;
        self.shown = next;
        Ok(Shown::Drawn)
    }

    /// What the window showed is lost, and the next frame is drawn whatever it is.
    pub fn forget(&mut self) {
        self.shown = Marks::default();
    }
}

impl gpu::Device for Device {
    fn surface(&self, window: &Window) -> Result<Box<dyn gpu::Surface>, Failure> {
        Ok(Box::new(Self::surface(self, window)?))
    }
}

impl gpu::Surface for Surface {
    fn draw(
        &mut self,
        shapes: &[Shape],
        masks: &Masks,
        size: [u32; 2],
        ask: &mut dyn FnMut(),
    ) -> Result<Shown, Failure> {
        Self::draw(self, shapes, masks, size, ask)
    }

    fn forget(&mut self) {
        Self::forget(self);
    }
}
