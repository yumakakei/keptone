// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The drawing by a graphics processor through Direct3D 12 \[D3D12\], on Windows
//! (docs/DESIGN.md §8.3).
//!
//! A frame is one buffer of shapes, one of the masks' words, and a call for each run
//! of shapes that one of the three programs of shaders/shapes.hlsl draws. A device
//! has the programs and the masks, which everything that is drawn by it shares; what
//! is drawn on has a list of commands and a buffer for its shapes, which it takes
//! again once the graphics processor has done with them. All of it belongs to one
//! thread.

#[expect(
    non_snake_case,
    clippy::too_many_arguments,
    reason = "the names and what the functions take are the interfaces' own"
)]
mod api;
mod surface;

use crate::gpu::list::{List, Program};
use crate::gpu::{self, Failure};
use crate::scene::{Masks, Rect, Shape};
use api::{
    Adapter, AdapterInfo, Allocator, At, Barrier, Blend, BlendInfo, Blob, Code, Com, Commands, Constants, CopyPlace,
    DepthInfo, Edges, Face, Factory, Fence, Guid, InputInfo, Interface, Laid, MemoryInfo, Outcome, Parameter, Pipeline,
    PipelineInfo, Places, PlacesInfo, Queue, QueueInfo, RasterInfo, Resource, ResourceInfo, Rows, Samples, Signature,
    SignatureInfo, StreamInfo, Turn, ViewInfo, Viewport,
};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::rc::Rc;

pub use surface::Surface;

/// Whether a call went well.
fn went(function: &'static str, outcome: Outcome) -> Result<(), Failure> {
    if outcome < 0 {
        Err(Failure::Refused(function, outcome))
    } else {
        Ok(())
    }
}

/// What a function gives that makes an object.
///
/// # Safety
///
/// `make` writes a pointer to an object of this interface, whose holder the caller is, where it succeeds.
unsafe fn made<T: Interface>(
    function: &'static str,
    make: impl FnOnce(*const Guid, *mut *mut c_void) -> Outcome,
) -> Result<Com<T>, Failure> {
    // SAFETY: as the caller says.
    unsafe { Com::made(make) }.map_err(|outcome| Failure::Refused(function, outcome))
}

/// The system's Direct3D 12, and the graphics processors that it has.
#[derive(Debug)]
pub struct Direct3D {
    processors: Vec<Processor>,
    factory: Rc<Com<Factory>>,
}

/// A graphics processor.
#[derive(Debug)]
pub struct Processor {
    adapter: Com<Adapter>,
    name: String,
    software: bool,
}

impl Processor {
    /// What its driver calls it.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether it is a program that runs on the processor itself.
    #[must_use]
    pub const fn is_software(&self) -> bool {
        self.software
    }
}

impl Direct3D {
    /// Finds the graphics processors that the system has, first the one of its first display.
    ///
    /// # Errors
    ///
    /// Where the system has none of DXGI.
    pub fn new() -> Result<Self, Failure> {
        // SAFETY: the places for the object are there.
        let make = |id, place| unsafe { api::CreateDXGIFactory2(0, id, place) };
        // SAFETY: the function makes an object of the interface that is named.
        let factory: Com<Factory> = unsafe { made("CreateDXGIFactory2", make) }?;
        let adapter = |number: u32| {
            // SAFETY: the place for the object is there.
            let make = |_, place| unsafe { factory.EnumAdapters1(number, place) };
            // SAFETY: the function gives a holder of an adapter, whose interface this is.
            unsafe { made("IDXGIFactory1::EnumAdapters1", make) }.ok()
        };
        let processors = (0..).map_while(adapter).filter_map(processor).collect();
        Ok(Self {
            processors,
            factory: Rc::new(factory),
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
        // SAFETY: the adapter is there, and so are the places for the object.
        let make = |id, place| unsafe { api::D3D12CreateDevice(processor.adapter.raw(), api::LEVEL, id, place) };
        // SAFETY: the function makes an object of the interface that is named.
        let device: Com<api::Device> = unsafe { made("D3D12CreateDevice", make) }?;
        let mut model = api::MODEL;
        // SAFETY: what is asked for takes a number of four bytes, the highest that is known here, and leaves the
        // highest that the driver has.
        let outcome = unsafe { device.CheckFeatureSupport(api::SHADER_MODEL, (&raw mut model).cast(), 4) };
        if outcome < 0 || model < api::MODEL {
            return Err(Failure::Absent("Direct3D 12 with programs of model 6"));
        }
        let info = QueueInfo {
            kind: api::DIRECT,
            priority: 0,
            flags: 0,
            node: 0,
        };
        // SAFETY: the description and the places for the object are there.
        let queue = |id, place| unsafe { device.CreateCommandQueue(&raw const info, id, place) };
        // SAFETY: the places for the object are there.
        let fence = |id, place| unsafe { device.CreateFence(0, 0, id, place) };
        Ok(Device(Rc::new(Shared {
            programs: Programs::new(&device)?,
            frame: RefCell::default(),
            // SAFETY: the function makes an object of the interface that is named.
            queue: unsafe { made("ID3D12Device::CreateCommandQueue", queue) }?,
            // SAFETY: as above.
            fence: unsafe { made("ID3D12Device::CreateFence", fence) }?,
            turn: Cell::new(0),
            device,
            factory: Rc::clone(&self.factory),
        })))
    }
}

/// The system's graphics processors that draw by Direct3D 12: its hardware first, and after it, where they are asked
/// for, the programs that stand for one.
///
/// # Errors
///
/// Where the system has none of DXGI.
pub fn devices(with_software: bool) -> Result<gpu::Devices, Failure> {
    let system = Direct3D::new()?;
    let of = |software: bool| {
        let processors = system.processors.iter().enumerate();
        processors.filter_map(move |(place, processor)| (processor.software == software).then_some(place))
    };
    let places: Vec<usize> = of(false).chain(of(true).filter(|_| with_software)).collect();
    Ok(Box::new(places.into_iter().map(move |place| {
        let device = system.open(place);
        let device = device.map(|device| -> Box<dyn gpu::Device> { Box::new(device) });
        (system.processors[place].name.clone(), device)
    })))
}

/// What the system says of a graphics processor.
fn processor(adapter: Com<Adapter>) -> Option<Processor> {
    let mut about = AdapterInfo {
        name: [0; 128],
        vendor: 0,
        device: 0,
        system: 0,
        revision: 0,
        own: 0,
        kept: 0,
        shared: 0,
        id: [0; 2],
        flags: 0,
    };
    // SAFETY: the place for the description is there.
    let outcome = unsafe { adapter.GetDesc1(&raw mut about) };
    let name: Vec<u16> = about.name.into_iter().take_while(|letter| *letter != 0).collect();
    (outcome >= 0).then(|| Processor {
        adapter,
        name: String::from_utf16_lossy(&name),
        software: about.flags & api::SOFTWARE != 0,
    })
}

/// A graphics processor that draws, with its programs and the masks.
#[derive(Debug)]
pub struct Device(Rc<Shared>);

/// What everything that a device draws on shares.
#[derive(Debug)]
struct Shared {
    programs: Programs,
    frame: RefCell<Frame>,
    queue: Com<Queue>,
    /// What says how far the graphics processor has come: it is given a higher number after each list of commands.
    fence: Com<Fence>,
    /// The last of these numbers.
    turn: Cell<u64>,
    device: Com<api::Device>,
    factory: Rc<Com<Factory>>,
}

impl Shared {
    /// Waits until the graphics processor has come so far. Where the device is lost it says so at once.
    fn wait(&self, turn: u64) -> Result<(), Failure> {
        // SAFETY: the fence is there.
        if unsafe { self.fence.GetCompletedValue() } < turn {
            // Without an event the function itself waits.
            // SAFETY: the fence is there, and the queue is to signal this value.
            went("SetEventOnCompletion", unsafe {
                self.fence.SetEventOnCompletion(turn, null_mut())
            })?;
        }
        Ok(())
    }

    /// Waits until the graphics processor has done everything that it has been given, the showing of images too.
    fn idle(&self) -> Result<(), Failure> {
        let turn = self.signal()?;
        self.wait(turn)
    }

    /// Has the fence's next number come once everything has been done that the queue has so far.
    fn signal(&self) -> Result<u64, Failure> {
        let turn = self.turn.get() + 1;
        // SAFETY: the fence is the device's.
        went("ID3D12CommandQueue::Signal", unsafe {
            self.queue.Signal(self.fence.raw(), turn)
        })?;
        self.turn.set(turn);
        Ok(turn)
    }

    /// Makes memory for a buffer or an image.
    fn resource(&self, memory: u32, info: &ResourceInfo, state: u32) -> Result<Com<Resource>, Failure> {
        let memory = MemoryInfo {
            kind: memory,
            page: 0,
            pool: 0,
            node: 0,
            seen_by: 0,
        };
        let device = &self.device;
        let make = |id, place| {
            // SAFETY: both descriptions and the places for the object are there, and nothing is said of a colour.
            unsafe { device.CreateCommittedResource(&raw const memory, 0, info, state, null(), id, place) }
        };
        // SAFETY: the function makes an object of the interface that is named.
        unsafe { made("ID3D12Device::CreateCommittedResource", make) }
    }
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
            let size = bytes.next_power_of_two().max(1 << 20);
            Rc::new(Room::new(shared, size, api::WRITTEN)?)
        };
        // SAFETY: the graphics processor reads the words before these alone, as every shape that it draws has a mask
        // among them.
        unsafe { room.write(4 * self.words, &words[self.words..]) };
        (self.words, self.name) = (words.len(), masks.name());
        self.room = Some(Rc::clone(&room));
        Ok(room)
    }
}

/// A buffer in memory that the processor writes or reads as well.
#[derive(Debug)]
struct Room {
    /// Where the processor has it.
    bytes: NonNull<u8>,
    size: usize,
    /// Where the graphics processor has it.
    address: u64,
    buffer: Com<Resource>,
}

impl Room {
    /// Makes one of so many bytes at the least, that the processor writes or that it reads.
    fn new(shared: &Shared, size: usize, memory: u32) -> Result<Self, Failure> {
        let size = size.max(16);
        let info = ResourceInfo {
            kind: api::BUFFER,
            alignment: 0,
            wide: u64::try_from(size).unwrap_or(u64::MAX),
            high: 1,
            layers: 1,
            levels: 1,
            format: 0,
            samples: ONCE,
            layout: api::IN_ROWS,
            flags: 0,
        };
        let state = if memory == api::WRITTEN {
            api::BEING_READ
        } else {
            api::BEING_COPIED_TO
        };
        let buffer = shared.resource(memory, &info, state)?;
        let mut bytes: *mut c_void = null_mut();
        // SAFETY: the memory is of a kind that the processor sees, and is given to it once, for as long as it is there.
        went("Map", unsafe { buffer.Map(0, null(), &raw mut bytes) })?;
        Ok(Self {
            bytes: NonNull::new(bytes.cast()).ok_or(Failure::Absent("mapped memory"))?,
            size,
            // SAFETY: the buffer is there.
            address: unsafe { buffer.GetGPUVirtualAddress() },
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
        // SAFETY: the bytes lie within the buffer, which the system maps at the start of a page, and nothing else has
        // them, as the caller says of the graphics processor.
        unsafe {
            to.cast::<T>()
                .copy_from_nonoverlapping(NonNull::from(items).cast(), items.len());
        }
    }

    /// So many words from one of them on.
    ///
    /// # Safety
    ///
    /// The graphics processor has written them, and writes none of them meanwhile.
    ///
    /// # Panics
    ///
    /// Where they do not lie within it.
    unsafe fn words(&self, from: usize, count: usize) -> &[u32] {
        assert!(4 * (from + count) <= self.size);
        // SAFETY: the word lies within the buffer, which the system maps at the start of a page.
        let from = unsafe { self.bytes.cast::<u32>().add(from) };
        // SAFETY: the words lie within the buffer, and have been written.
        unsafe { std::slice::from_raw_parts(from.as_ptr(), count) }
    }
}

/// Each pixel once.
const ONCE: Samples = Samples { count: 1, quality: 0 };

/// The three programs, each at its place in [`Program::ALL`], and what each of them is given.
#[derive(Debug)]
struct Programs {
    pipelines: [Com<Pipeline>; 3],
    signature: Com<Signature>,
}

/// How many words the programs are given: what takes a place in pixels to the target's, and the first shape of a run.
const WORDS: u32 = 5;

impl Programs {
    fn new(device: &Com<api::Device>) -> Result<Self, Failure> {
        let signature = signature(device)?;
        let pipeline = |program: Program| {
            let code: &[u8] = match program {
                Program::Solid => program!("solid"),
                Program::Mask => program!("mask"),
                Program::Formula => program!("formula"),
            };
            // SAFETY: the code is one of the programs that read what the signature has, as the shaders say.
            unsafe { pipeline(device, code, &signature, program == Program::Mask) }
        };
        let [solid, mask, formula] = Program::ALL.map(pipeline);
        Ok(Self {
            pipelines: [solid?, mask?, formula?],
            signature,
        })
    }
}

/// What the programs are given: the words, the shapes, and the masks' words.
fn signature(device: &Com<api::Device>) -> Result<Com<Signature>, Failure> {
    let parameter = |kind, register, count, seen_by| Parameter {
        kind,
        gap: 0,
        constants: Constants {
            register,
            space: 0,
            count,
        },
        rest: 0,
        seen_by,
    };
    let parameters = [
        parameter(api::NUMBERS, 0, WORDS, api::BY_CORNERS),
        parameter(api::READ, 0, 0, api::BY_CORNERS),
        parameter(api::READ, 1, 0, api::BY_PIXELS),
    ];
    let info = SignatureInfo {
        parameters: count(parameters.len()),
        parameter_list: parameters.as_ptr(),
        samplers: 0,
        sampler_list: null(),
        flags: 0,
    };
    let make = |_, place| {
        // SAFETY: the description and the place for the object are there, and nobody asks for what may be wrong.
        unsafe { api::D3D12SerializeRootSignature(&raw const info, api::VERSION, place, null_mut()) }
    };
    // SAFETY: the function gives a holder of such an object.
    let bytes: Com<Blob> = unsafe { made("D3D12SerializeRootSignature", make) }?;
    // SAFETY: the object is there.
    let from = unsafe { bytes.GetBufferPointer() };
    // SAFETY: the object is there.
    let length = unsafe { bytes.GetBufferSize() };
    // SAFETY: the bytes are there, so many of them, and so are the places for the object.
    let make = |id, place| unsafe { device.CreateRootSignature(0, from, length, id, place) };
    // SAFETY: the function makes an object of the interface that is named.
    unsafe { made("ID3D12Device::CreateRootSignature", make) }
}

/// A stage that a program has not.
const NONE: Code = Code {
    bytes: null(),
    count: 0,
};

const fn code(bytes: &[u8]) -> Code {
    Code {
        bytes: bytes.as_ptr().cast(),
        count: bytes.len(),
    }
}

/// Both sides of a triangle, filled.
const RASTER: RasterInfo = RasterInfo {
    fill: api::FILLED,
    cull: api::BOTH_SIDES,
    front: 0,
    bias: 0,
    bias_clamp: 0.0,
    bias_slope: 0.0,
    clip: 1,
    samples: 0,
    lines: 0,
    forced: 0,
    conservative: 0,
};
const FACE: Face = Face {
    fail: api::KEEP,
    depth_fail: api::KEEP,
    pass: api::KEEP,
    compare: api::ALWAYS,
};
/// Shapes lie on one another in their order.
const DEPTH: DepthInfo = DepthInfo {
    on: 0,
    writes: 0,
    compare: api::ALWAYS,
    stencil: 0,
    reads: 0,
    changes: 0,
    front: FACE,
    back: FACE,
};

/// A program with all that the device has to know of how it draws: each shape as two triangles, whose corners the first
/// stage works out from their numbers, and its light added to what it leaves of the light below, by the second output's
/// shares for each channel where there are two.
///
/// # Safety
///
/// The code is a program's second stage, and reads what the signature has.
unsafe fn pipeline(
    device: &Com<api::Device>,
    pixel: &[u8],
    signature: &Com<Signature>,
    two: bool,
) -> Result<Com<Pipeline>, Failure> {
    let below = if two {
        [api::REST_OF_SECOND, api::REST_OF_SECOND_ALPHA]
    } else {
        [api::REST; 2]
    };
    let blend = Blend {
        on: 1,
        logic: 0,
        light: api::ONE,
        below: below[0],
        with: api::ADD,
        opacity: api::ONE,
        opacity_below: below[1],
        opacity_with: api::ADD,
        logic_with: api::NO_LOGIC,
        channels: u8::try_from(api::EVERY_CHANNEL).unwrap_or(u8::MAX),
    };
    let info = PipelineInfo {
        signature: signature.raw(),
        vertex: code(program!("vertex")),
        pixel: code(pixel),
        domain: NONE,
        hull: NONE,
        geometry: NONE,
        stream: StreamInfo {
            list: null(),
            count: 0,
            strides: null(),
            stride_count: 0,
            stream: 0,
        },
        blend: BlendInfo {
            by_coverage: 0,
            one_by_one: 0,
            targets: [blend; 8],
        },
        samples_drawn: u32::MAX,
        raster: RASTER,
        depth: DEPTH,
        input: InputInfo { list: null(), count: 0 },
        cut: 0,
        topology: api::TRIANGLES,
        targets: 1,
        formats: [api::BGRA_CODED, 0, 0, 0, 0, 0, 0, 0],
        depth_format: 0,
        samples: ONCE,
        node: 0,
        cached: NONE,
        flags: 0,
    };
    // SAFETY: what the description points to is there and as the caller says, and so are the places for the object.
    let make = |id, place| unsafe { device.CreateGraphicsPipelineState(&raw const info, id, place) };
    // SAFETY: the function makes an object of the interface that is named.
    unsafe { made("ID3D12Device::CreateGraphicsPipelineState", make) }
}

/// Places for the views of a few images that are drawn on.
#[derive(Debug)]
struct Views {
    first: At,
    step: usize,
    _places: Com<Places>,
}

impl Views {
    fn new(shared: &Shared, count: u32) -> Result<Self, Failure> {
        let info = PlacesInfo {
            kind: api::TARGETS,
            count,
            flags: 0,
            node: 0,
        };
        let device = &shared.device;
        // SAFETY: the description and the places for the object are there.
        let make = |id, place| unsafe { device.CreateDescriptorHeap(&raw const info, id, place) };
        // SAFETY: the function makes an object of the interface that is named.
        let places: Com<Places> = unsafe { made("ID3D12Device::CreateDescriptorHeap", make) }?;
        // SAFETY: the device is there.
        let step = unsafe { device.GetDescriptorHandleIncrementSize(api::TARGETS) };
        Ok(Self {
            first: places.start(),
            step: size(step),
            _places: places,
        })
    }

    /// Makes the view of an image at one of the places, coded as sRGB by the hardware.
    ///
    /// # Safety
    ///
    /// There are so many places, the image is the device's, of this format and to be drawn on, and the graphics
    /// processor draws by none of the views meanwhile.
    unsafe fn set(&self, shared: &Shared, place: usize, image: &Com<Resource>) -> At {
        let info = ViewInfo {
            format: api::BGRA_CODED,
            kind: api::PLANE_VIEW,
            plane: [0; 2],
            rest: [0; 2],
        };
        let place = At {
            place: self.first.place + place * self.step,
        };
        // SAFETY: as the caller says.
        unsafe {
            shared
                .device
                .CreateRenderTargetView(image.raw(), &raw const info, place);
        }
        place
    }
}

/// What a frame is drawn on.
#[derive(Clone, Copy, Debug)]
struct Target {
    image: *mut c_void,
    view: At,
    size: [u32; 2],
    /// What the image is used for before and after.
    uses: u32,
}

/// What draws one frame after another: a list of commands and the frame's shapes, which are taken again once the
/// graphics processor has done with them.
#[derive(Debug)]
struct Slot {
    commands: Com<Commands>,
    allocator: Com<Allocator>,
    /// How far the graphics processor has to come before it has done, where nobody has waited for that.
    until: Option<u64>,
    shapes: Option<Room>,
    /// The masks that it draws with, which there may be other ones of by now.
    masks: Option<Rc<Room>>,
    shared: Rc<Shared>,
}

impl Slot {
    fn new(shared: &Rc<Shared>) -> Result<Self, Failure> {
        let device = &shared.device;
        // SAFETY: the places for the object are there.
        let make = |id, place| unsafe { device.CreateCommandAllocator(api::DIRECT, id, place) };
        // SAFETY: the function makes an object of the interface that is named.
        let allocator: Com<Allocator> = unsafe { made("ID3D12Device::CreateCommandAllocator", make) }?;
        let make = |id, place| {
            // SAFETY: the allocator is there, and so are the places for the object.
            unsafe { device.CreateCommandList(0, api::DIRECT, allocator.raw(), null_mut(), id, place) }
        };
        // SAFETY: the function makes an object of the interface that is named.
        let commands: Com<Commands> = unsafe { made("ID3D12Device::CreateCommandList", make) }?;
        // SAFETY: the list is being written as it is made.
        went("ID3D12GraphicsCommandList::Close", unsafe { commands.Close() })?;
        Ok(Self {
            commands,
            allocator,
            until: None,
            shapes: None,
            masks: None,
            shared: Rc::clone(shared),
        })
    }

    /// Waits until the graphics processor has done what it was last given.
    fn wait(&mut self) -> Result<(), Failure> {
        // Where waiting fails the device is lost, and does nothing any more.
        if let Some(turn) = self.until.take() {
            self.shared.wait(turn)?;
            self.masks = None;
        }
        Ok(())
    }

    /// Has what a function writes into the list of commands done.
    ///
    /// # Safety
    ///
    /// The commands are ones that the device can do, and what they use stays as it is until the next [`Self::wait`].
    unsafe fn run(&mut self, record: impl FnOnce(&Com<Commands>)) -> Result<(), Failure> {
        self.wait()?;
        let (shared, commands) = (&self.shared, &self.commands);
        // SAFETY: the graphics processor has done with what was written into it.
        went("ID3D12CommandAllocator::Reset", unsafe { self.allocator.Reset() })?;
        // SAFETY: the list is not being written, and the allocator is its own.
        went("ID3D12GraphicsCommandList::Reset", unsafe {
            commands.Reset(self.allocator.raw(), null_mut())
        })?;
        record(commands);
        // SAFETY: the list is being written since above.
        went("ID3D12GraphicsCommandList::Close", unsafe { commands.Close() })?;
        let list = commands.raw();
        // SAFETY: the list has been closed, and the queue is this thread's alone, as nothing of the device's can go to
        // another one.
        unsafe { shared.queue.ExecuteCommandLists(1, &raw const list) };
        self.until = Some(shared.signal()?);
        Ok(())
    }

    /// Draws parts of a scene that share no pixel, from black on.
    ///
    /// # Safety
    ///
    /// The target is the device's, is used for nothing else, and stays until the next [`Self::wait`].
    unsafe fn draw(&mut self, target: &Target, shapes: &[Shape], masks: &Masks, parts: &[Rect]) -> Result<(), Failure> {
        self.wait()?;
        let shared = Rc::clone(&self.shared);
        let mut frame = shared.frame.borrow_mut();
        let Frame { list, masks: stored } = &mut *frame;
        list.fill(shapes, masks.words().len(), parts);
        let masks = stored.with(&shared, masks)?;
        let bytes = size_of_val(list.shapes.as_slice());
        let kept = self.shapes.take().filter(|room| bytes <= room.size);
        let room = if let Some(room) = kept {
            room
        } else {
            Room::new(&shared, bytes.next_power_of_two().max(1 << 16), api::WRITTEN)?
        };
        // SAFETY: the graphics processor has done with the shapes that it was given before.
        unsafe { room.write(0, &list.shapes) };
        let buffers = [room.address, masks.address];
        (self.shapes, self.masks) = (Some(room), Some(masks));
        let record = |commands: &Com<Commands>| {
            // SAFETY: the list is being written, the target is as the caller says, and the buffers have what the
            // shapes and their masks take.
            unsafe { record(commands, &shared.programs, target, buffers, list, parts) };
        };
        // SAFETY: the target stays as the caller says, and this holds the buffers until it has waited.
        unsafe { self.run(record) }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        // Where that fails the device is lost, and does nothing any more.
        let _ = self.wait();
    }
}

/// Lets an image be used in another way once it has been in one.
///
/// # Safety
///
/// The list is being written, and the image is the device's, and is or is about to be as the first use has it.
unsafe fn turn(commands: &Com<Commands>, resource: *mut c_void, [before, after]: [u32; 2]) {
    let barrier = Barrier {
        kind: api::TURNS,
        flags: 0,
        turn: Turn {
            resource,
            part: 0,
            before,
            after,
        },
    };
    // SAFETY: the barrier's description is there and is as the caller says.
    unsafe { commands.ResourceBarrier(1, &raw const barrier) };
}

/// Writes the commands of a frame.
///
/// # Safety
///
/// The list is being written, the target and the buffers are the device's, and the buffers hold the list's shapes and
/// every word of their masks.
unsafe fn record(
    commands: &Com<Commands>,
    programs: &Programs,
    target: &Target,
    buffers: [u64; 2],
    list: &List,
    parts: &[Rect],
) {
    let [width, height] = target.size;
    let whole = Edges {
        left: 0,
        top: 0,
        right: side(width),
        bottom: side(height),
    };
    // SAFETY: the list is being written, and the image is the device's, as the caller says.
    unsafe { turn(commands, target.image, [target.uses, api::BEING_DRAWN_ON]) };
    // SAFETY: the view is there, one of them.
    unsafe { commands.OMSetRenderTargets(1, &raw const target.view, 0, null()) };
    let viewport = Viewport {
        x: 0.0,
        y: 0.0,
        wide: single(width),
        high: single(height),
        near: 0.0,
        far: 1.0,
    };
    // SAFETY: the viewport is there.
    unsafe { commands.RSSetViewports(1, &raw const viewport) };
    // SAFETY: the area is there.
    unsafe { commands.RSSetScissorRects(1, &raw const whole) };
    let areas: Vec<Edges> = parts.iter().copied().map(edges).collect();
    if !areas.is_empty() {
        // SAFETY: the areas lie within the target that is drawn on, and are there.
        unsafe { commands.ClearRenderTargetView(target.view, &raw const BLACK, count(areas.len()), areas.as_ptr()) };
    }
    // SAFETY: the signature is the device's.
    unsafe { commands.SetGraphicsRootSignature(programs.signature.raw()) };
    let give = |from: u32, words: &[u32]| {
        // SAFETY: the words lie within what the signature has for them, and are there.
        unsafe { commands.SetGraphicsRoot32BitConstants(0, count(words.len()), words.as_ptr().cast(), from) };
    };
    // The target's upper side is where its second axis has 1.
    let map = [2.0 / single(width), -2.0 / single(height), -1.0, 1.0];
    give(0, &map.map(f32::to_bits));
    for (place, address) in (1..).zip(buffers) {
        // SAFETY: the signature has these two, and the buffers are the device's.
        unsafe { commands.SetGraphicsRootShaderResourceView(place, address) };
    }
    // SAFETY: the list is being written.
    unsafe { commands.IASetPrimitiveTopology(api::STRIP) };
    for run in &list.runs {
        // SAFETY: the program is the device's, for targets of this one's format.
        unsafe { commands.SetPipelineState(programs.pipelines[run.program.place()].raw()) };
        give(4, &[run.first]);
        // SAFETY: the program has all that it reads: these shapes of the first buffer and the second one's words.
        unsafe { commands.DrawInstanced(4, run.count, 0, 0) };
    }
    // SAFETY: the list is being written, and the image is the device's, as the caller says.
    unsafe { turn(commands, target.image, [api::BEING_DRAWN_ON, target.uses]) };
}

static BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// A part of a target as the system has it.
const fn edges(part: Rect) -> Edges {
    Edges {
        left: part.left,
        top: part.top,
        right: part.right,
        bottom: part.bottom,
    }
}

/// A count as the system has it.
fn count(length: usize) -> u32 {
    u32::try_from(length).unwrap_or(u32::MAX)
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

/// An image off the screen: for tests, and for pictures of the editor.
#[derive(Debug)]
pub struct Image {
    slot: Slot,
    plane: Com<Resource>,
    view: At,
    size: [u32; 2],
    drawn: bool,
    _views: Views,
}

impl Device {
    /// An image off the screen of so many pixels wide and high, to draw on and to read.
    ///
    /// # Errors
    ///
    /// Where the graphics processor has no images of this size, or no memory left for it.
    pub fn image(&self, width: u32, height: u32) -> Result<Image, Failure> {
        let shared = &self.0;
        if ![width, height].iter().all(|side| (1..=api::LONGEST).contains(side)) {
            return Err(Failure::Absent("images of this size"));
        }
        let info = ResourceInfo {
            kind: api::PLANE,
            alignment: 0,
            wide: u64::from(width),
            high: height,
            layers: 1,
            levels: 1,
            format: api::BGRA_CODED,
            samples: ONCE,
            layout: 0,
            flags: api::TARGET,
        };
        let plane = shared.resource(api::ITS_OWN, &info, api::BEING_COPIED)?;
        let views = Views::new(shared, 1)?;
        Ok(Image {
            slot: Slot::new(shared)?,
            // SAFETY: there is one place, and the image is the device's, of this format and to be drawn on.
            view: unsafe { views.set(shared, 0, &plane) },
            plane,
            size: [width, height],
            drawn: false,
            _views: views,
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
            image: self.plane.raw(),
            view: self.view,
            size: self.size,
            uses: api::BEING_COPIED,
        };
        // SAFETY: the image is the device's, nothing else uses it, and it goes after the slot, which waits as it goes.
        unsafe { self.slot.draw(&target, shapes, masks, &parts) }?;
        self.drawn = true;
        Ok(())
    }

    /// Its rows one after another, a pixel as 0xffRRGGBB by sRGB's codes, and black before anything is drawn.
    ///
    /// # Errors
    ///
    /// Where the graphics processor has no memory left or is lost.
    pub fn pixels(&mut self) -> Result<Vec<u32>, Failure> {
        if !self.drawn {
            return Ok(vec![0xff00_0000; size(self.size[0]) * size(self.size[1])]);
        }
        // SAFETY: the image is the device's, about to be copied, and nothing else uses it.
        unsafe { pixels(&mut self.slot, self.plane.raw(), self.size, api::BEING_COPIED) }
    }
}

/// The pixels of an image, its rows one after another.
///
/// # Safety
///
/// The image is the device's, of so many pixels, and is used in this way before and after.
unsafe fn pixels(
    slot: &mut Slot,
    image: *mut c_void,
    [width, height]: [u32; 2],
    uses: u32,
) -> Result<Vec<u32>, Failure> {
    // Each row of a buffer begins at a multiple of so many bytes.
    let row = (4 * width).next_multiple_of(api::ROW);
    let room = Room::new(&slot.shared, size(row) * size(height), api::READ_BACK)?;
    let to = CopyPlace {
        resource: room.buffer.raw(),
        kind: api::COPY_ROWS,
        laid: Laid {
            offset: 0,
            rows: Rows {
                format: api::BGRA_CODED,
                wide: width,
                high: height,
                deep: 1,
                row,
            },
        },
    };
    let from = CopyPlace {
        resource: image,
        kind: api::COPY_IMAGE,
        // The first part of it, by the first word.
        laid: Laid {
            offset: 0,
            rows: Rows {
                format: 0,
                wide: 0,
                high: 0,
                deep: 0,
                row: 0,
            },
        },
    };
    let is_turned = uses != api::BEING_COPIED;
    let record = |commands: &Com<Commands>| {
        if is_turned {
            // SAFETY: the list is being written, and the image is as the caller says.
            unsafe { turn(commands, image, [uses, api::BEING_COPIED]) };
        }
        // SAFETY: the list is being written, the image is one to be copied, and the buffer has room for all of it.
        unsafe { commands.CopyTextureRegion(&raw const to, 0, 0, 0, &raw const from, null()) };
        if is_turned {
            // SAFETY: as above.
            unsafe { turn(commands, image, [api::BEING_COPIED, uses]) };
        }
    };
    // SAFETY: the image and the buffer stay until the wait after this.
    unsafe { slot.run(record) }?;
    slot.wait()?;
    let rows = (0..size(height)).flat_map(|y| {
        // SAFETY: the graphics processor has written the row, and has done.
        unsafe { room.words(y * size(row) / 4, size(width)) }
    });
    Ok(rows.map(|pixel| pixel | 0xff00_0000).collect())
}
