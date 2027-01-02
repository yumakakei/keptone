// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The drawing by a graphics processor through Vulkan 1.3 \[VULKAN\], on Linux
//! (docs/DESIGN.md §8.3).
//!
//! A frame is one buffer of shapes, one of the masks' words, and a call for each run
//! of shapes that one of the three programs of shaders/shapes.hlsl draws. A device
//! has the programs and the masks, which everything that is drawn by it shares; what
//! is drawn on has a list of commands and a buffer for its shapes, which it takes
//! again once the graphics processor has done with them. All of it belongs to one
//! thread.

mod api;
mod device;
mod surface;

use crate::gpu::list::{List, Program};
use crate::gpu::{self, Failure};
use crate::scene::{Masks, Rect, Shape};
use api::{
    AssemblyInfo, BeginInfo, Binding, Blend, BlendInfo, Clear, ClearArea, CommandsInfo, Copied, Copy_, DynamicInfo,
    DynamicRendering, FenceInfo, GetFunction, Handle, Id, ImageBarrier, InputInfo, LayoutInfo, MemoryBarrier,
    ModuleInfo, Part, PipelineInfo, PoolInfo, Properties, PushRange, QueueFamily, QueueInfo, RasterInfo, RenderingInfo,
    SamplesInfo, SetInfo, StageInfo, SubmitInfo, TargetInfo, TargetsInfo, Viewport, ViewportInfo, Write,
};
use device::{
    Instance, NO_EXTENSION, Object, Open, Picture, Room, WHOLE, count, has, listed, size, text, went, written,
};
use keptone_sys::library::Library;
use std::cell::RefCell;
use std::ffi::CStr;
use std::ptr::{null, null_mut};
use std::rc::Rc;

/// The system's Vulkan, and the graphics processors that it has.
#[derive(Debug)]
pub struct Vulkan {
    instance: Rc<Instance>,
    processors: Vec<Processor>,
}

/// A graphics processor that can draw scenes.
#[derive(Debug)]
pub struct Processor {
    handle: Handle,
    family: u32,
    /// The most pixels that an image has in a row or in a column.
    longest: u32,
    /// Whether it draws on windows, and whether it tells who shows them what has changed.
    windows: [bool; 2],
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

impl Vulkan {
    /// Finds the system's Vulkan and what it has that can draw scenes, first the graphics processor that the system
    /// prefers.
    ///
    /// # Errors
    ///
    /// Where the system has no Vulkan 1.3.
    pub fn new() -> Result<Self, Failure> {
        // SAFETY: the system's loader of Vulkan may be loaded at any time, and by any thread.
        let library = unsafe { Library::open(c"libvulkan.so.1") }.ok_or(Failure::Absent("Vulkan"))?;
        let get = library
            .find(c"vkGetInstanceProcAddr")
            .ok_or(Failure::Absent("vkGetInstanceProcAddr"))?;
        // SAFETY: the function of this name has this type by Vulkan's specification.
        let get = unsafe { std::mem::transmute::<*mut std::ffi::c_void, GetFunction>(get.as_ptr()) };
        // SAFETY: the function is the system's.
        let instance = unsafe { Instance::new(get) }?;
        let devices = listed("vkEnumeratePhysicalDevices", null_mut(), |count, list| {
            // SAFETY: the instance is there, and the list has room for so many.
            unsafe { (instance.call.enumerate_devices)(instance.handle, count, list) }
        })?;
        let processors = devices.into_iter().filter_map(|handle| processor(&instance, handle));
        Ok(Self {
            processors: processors.collect(),
            instance,
        })
    }

    /// The graphics processors that can draw scenes, by whose places here [`Self::open`] takes them.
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
        let instance = &self.instance;
        let processor = self
            .processors
            .get(place)
            .ok_or(Failure::Absent("such graphics processor"))?;
        let queue_info = QueueInfo {
            head: QueueInfo::HEAD,
            flags: 0,
            family: processor.family,
            count: 1,
            priorities: &raw const PRIORITY,
        };
        let rendering = DynamicRendering {
            head: DynamicRendering::HEAD,
            on: 1,
        };
        let mut features = [0; 55];
        features[api::TWO_OUTPUTS] = 1;
        let windows = processor.windows.map(|has| has && instance.windows.is_some());
        let more = [api::SWAPCHAIN, api::INCREMENTAL_PRESENT].into_iter().zip(windows);
        let extensions: Vec<_> = more
            .filter_map(|(name, has)| (has && windows[0]).then_some(name))
            .chain([api::PUSH_DESCRIPTOR])
            .map(CStr::as_ptr)
            .collect();
        let info = api::DeviceInfo {
            head: api::DeviceInfo::HEAD.before(&rendering),
            flags: 0,
            queues: 1,
            queue_list: &raw const queue_info,
            layers: 0,
            layer_list: null(),
            extensions: count(extensions.len()),
            extension_list: extensions.as_ptr(),
            features: &raw const features,
        };
        let mut handle = null_mut();
        // SAFETY: the processor is the instance's, has the queue, the features and the extension, and what the
        // description points to is there.
        went("vkCreateDevice", unsafe {
            (instance.call.create_device)(processor.handle, &raw const info, null(), &raw mut handle)
        })?;
        let queue = |place| {
            // SAFETY: the device has been made with this queue, and the place for it is there.
            unsafe { (instance.call.get_queue)(handle, processor.family, 0, place) };
        };
        let memory = |place| {
            // SAFETY: the processor is the instance's, and the place for its memory's kinds is there.
            unsafe { (instance.call.device_memory)(processor.handle, place) };
        };
        let open = Rc::new(Open {
            handle,
            // SAFETY: the function writes it.
            queue: unsafe { written(queue) },
            family: processor.family,
            longest: processor.longest,
            windows: [windows[0], windows[0] && windows[1]],
            // SAFETY: the function writes the whole of it.
            memory: unsafe { written(memory) },
            call: instance.call,
            physical: processor.handle,
            instance: Rc::clone(instance),
        });
        Ok(Device(Rc::new(Shared {
            programs: Programs::new(&open)?,
            frame: RefCell::default(),
            open,
        })))
    }
}

/// The system's graphics processors that draw by Vulkan: its hardware first, and after it, where they are asked for,
/// the programs that stand for one.
///
/// # Errors
///
/// Where the system has no Vulkan 1.3.
pub fn devices(with_software: bool) -> Result<gpu::Devices, Failure> {
    let vulkan = Vulkan::new()?;
    let of = |software: bool| {
        let processors = vulkan.processors.iter().enumerate();
        processors.filter_map(move |(place, processor)| (processor.software == software).then_some(place))
    };
    let places: Vec<usize> = of(false).chain(of(true).filter(|_| with_software)).collect();
    Ok(Box::new(places.into_iter().map(move |place| {
        let device = vulkan.open(place);
        let device = device.map(|device| -> Box<dyn gpu::Device> { Box::new(device) });
        (vulkan.processors[place].name.clone(), device)
    })))
}

/// The one queue's.
static PRIORITY: f32 = 0.0;

/// What a device of the system's is, if it can draw scenes.
fn processor(instance: &Instance, handle: Handle) -> Option<Processor> {
    let call = &instance.call;
    let properties = |place| {
        // SAFETY: the device is the instance's, and the place is there.
        unsafe { (call.device_properties)(handle, place) };
    };
    // SAFETY: the function writes the whole of it.
    let properties: Properties = unsafe { written(properties) };
    let features = |place| {
        // SAFETY: the device is the instance's, and the place is there.
        unsafe { (call.device_features)(handle, place) };
    };
    // SAFETY: the function writes the whole of it.
    let features: api::Features = unsafe { written(features) };
    let extensions = listed("vkEnumerateDeviceExtensionProperties", NO_EXTENSION, |count, list| {
        // SAFETY: the device is the instance's, and the list has room for so many.
        unsafe { (call.device_extensions)(handle, null(), count, list) }
    });
    let extensions = extensions.ok()?;
    let windows = [api::SWAPCHAIN, api::INCREMENTAL_PRESENT].map(|name| has(&extensions, name));
    let families = listed("vkGetPhysicalDeviceQueueFamilyProperties", NO_FAMILY, |count, list| {
        // SAFETY: the device is the instance's, and the list has room for so many.
        unsafe { (call.device_queues)(handle, count, list) };
        0
    });
    let family = families
        .ok()?
        .iter()
        .position(|family| family.flags & api::GRAPHICS != 0)?;
    (properties.api >= api::VERSION && features[api::TWO_OUTPUTS] != 0 && has(&extensions, api::PUSH_DESCRIPTOR)).then(
        || Processor {
            handle,
            family: count(family),
            longest: properties.limits.plane,
            windows,
            name: text(&properties.name),
            software: properties.kind == api::SOFTWARE,
        },
    )
}

const NO_FAMILY: QueueFamily = QueueFamily {
    flags: 0,
    count: 0,
    time_bits: 0,
    granularity: [0; 3],
};

/// The format of what is drawn on, coded as sRGB by the hardware.
const FORMAT: u32 = api::BGRA;

pub use surface::Surface;

/// A graphics processor that draws, with its programs and the masks.
#[derive(Debug)]
pub struct Device(Rc<Shared>);

impl Device {
    /// An image off the screen of so many pixels wide and high, to draw on and to read.
    ///
    /// # Errors
    ///
    /// Where the graphics processor has no images of this size, or no memory left for it.
    pub fn image(&self, width: u32, height: u32) -> Result<Image, Failure> {
        let shared = &self.0;
        Ok(Image {
            slot: Slot::new(shared)?,
            picture: Picture::new(&shared.open, FORMAT, [width, height])?,
            size: [width, height],
            drawn: false,
        })
    }
}

/// What everything that a device draws on shares.
#[derive(Debug)]
struct Shared {
    programs: Programs,
    frame: RefCell<Frame>,
    open: Rc<Open>,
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
    fn with(&mut self, open: &Rc<Open>, masks: &Masks) -> Result<Rc<Room>, Failure> {
        let words = masks.words();
        let bytes = size_of_val(words);
        let kept = self
            .room
            .take()
            .filter(|room| masks.name() == self.name && bytes <= room.size());
        let room = if let Some(room) = kept {
            room
        } else {
            self.words = 0;
            let size = bytes.next_power_of_two().max(1 << 20);
            Rc::new(Room::new(open, size, api::USED_BY_SHADERS, &Room::WRITTEN)?)
        };
        // SAFETY: the graphics processor reads the words before these alone, as every shape that it draws has a mask
        // among them.
        unsafe { room.write(4 * self.words, &words[self.words..]) };
        (self.words, self.name) = (words.len(), masks.name());
        self.room = Some(Rc::clone(&room));
        Ok(room)
    }
}

/// The three programs, each at its place in [`Program::ALL`].
#[derive(Debug)]
struct Programs {
    pipelines: [Object; 3],
    layout: Object,
    _set: Object,
}

/// How many bytes the programs are pushed: what takes a place in pixels to the target's, and the first shape of a run.
const PUSHED: u32 = 20;

impl Programs {
    fn new(open: &Rc<Open>) -> Result<Self, Failure> {
        let call = &open.call;
        let binding = |place, stages| Binding {
            place,
            kind: api::BUFFERS,
            count: 1,
            stages,
            samplers: null(),
        };
        // The shapes, and the masks' words.
        let bindings = [binding(0, api::VERTEX), binding(1, api::FRAGMENT)];
        let info = SetInfo {
            head: SetInfo::HEAD,
            flags: api::PUSHED,
            bindings: count(bindings.len()),
            binding_list: bindings.as_ptr(),
        };
        let functions = (call.create_set_layout, call.destroy_set_layout);
        // SAFETY: the bindings are there.
        let set = unsafe { open.make("vkCreateDescriptorSetLayout", functions, &info) }?;
        let range = PushRange {
            stages: api::VERTEX,
            offset: 0,
            size: PUSHED,
        };
        let info = LayoutInfo {
            head: LayoutInfo::HEAD,
            flags: 0,
            sets: 1,
            set_list: &raw const set.id,
            ranges: 1,
            range_list: &raw const range,
        };
        // SAFETY: the set's layout is the device's, and it and the range are there.
        let layout = unsafe {
            open.make(
                "vkCreatePipelineLayout",
                (call.create_layout, call.destroy_layout),
                &info,
            )
        }?;
        let vertex = module(open, program!("vertex"))?;
        let pipeline = |program: Program| {
            let (code, name): (&[u8], _) = match program {
                Program::Solid => (program!("solid"), c"solid"),
                Program::Mask => (program!("mask"), c"mask"),
                Program::Formula => (program!("formula"), c"formula"),
            };
            let fragment = module(open, code)?;
            let stages = [
                stage(api::VERTEX, &vertex, c"vertex"),
                stage(api::FRAGMENT, &fragment, name),
            ];
            // SAFETY: the stages' modules and the layout are the device's and are there, and the programs read what
            // the layout has, as the shaders say.
            unsafe { pipeline(open, &stages, &layout, program == Program::Mask) }
        };
        let [solid, mask, formula] = Program::ALL.map(pipeline);
        Ok(Self {
            pipelines: [solid?, mask?, formula?],
            layout,
            _set: set,
        })
    }
}

/// A program as the device is given it.
fn module(open: &Rc<Open>, code: &[u8]) -> Result<Object, Failure> {
    let words: Vec<u32> = code
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect();
    let info = ModuleInfo {
        head: ModuleInfo::HEAD,
        flags: 0,
        size: size_of_val(words.as_slice()),
        code: words.as_ptr(),
    };
    let functions = (open.call.create_module, open.call.destroy_module);
    // SAFETY: the words are there, and are a program that the compiler of the shaders has found valid.
    unsafe { open.make("vkCreateShaderModule", functions, &info) }
}

/// One of the two stages of a program, by the name of its function in the shaders.
const fn stage(stage: u32, module: &Object, name: &'static CStr) -> StageInfo {
    StageInfo {
        head: StageInfo::HEAD,
        flags: 0,
        stage,
        module: module.id,
        name: name.as_ptr(),
        constants: null(),
    }
}

/// No vertices are read: the first stage works each corner out from its number.
const INPUT: InputInfo = InputInfo {
    head: InputInfo::HEAD,
    flags: 0,
    bindings: 0,
    binding_list: null(),
    attributes: 0,
    attribute_list: null(),
};
/// Four corners are two triangles.
const ASSEMBLY: AssemblyInfo = AssemblyInfo {
    head: AssemblyInfo::HEAD,
    flags: 0,
    topology: api::STRIP,
    restart: 0,
};
/// One of each, which come with the commands.
const VIEWPORT: ViewportInfo = ViewportInfo {
    head: ViewportInfo::HEAD,
    flags: 0,
    viewports: 1,
    viewport_list: null(),
    scissors: 1,
    scissor_list: null(),
};
/// Both sides of a triangle, filled.
const RASTER: RasterInfo = RasterInfo {
    head: RasterInfo::HEAD,
    flags: 0,
    clamp: 0,
    discard: 0,
    polygon: 0,
    cull: 0,
    front: 0,
    bias: 0,
    bias_constant: 0.0,
    bias_clamp: 0.0,
    bias_slope: 0.0,
    line: 1.0,
};
/// A pixel once, whose share its program works out.
const SAMPLES: SamplesInfo = SamplesInfo {
    head: SamplesInfo::HEAD,
    flags: 0,
    samples: 1,
    shading: 0,
    least: 0.0,
    mask: null(),
    to_coverage: 0,
    to_one: 0,
};

/// A program with all that the device has to know of how it draws: each shape as two triangles, and its light added to
/// what it leaves of the light below, by the second output's shares for each channel where there are two.
///
/// # Safety
///
/// What the stages and the layout name is the device's and is there, and the programs read what the layout has.
unsafe fn pipeline(open: &Rc<Open>, stages: &[StageInfo; 2], layout: &Object, two: bool) -> Result<Object, Failure> {
    let (input, assembly, viewport, raster, samples) = (INPUT, ASSEMBLY, VIEWPORT, RASTER, SAMPLES);
    let below = if two {
        [api::REST_OF_SECOND, api::REST_OF_SECOND_ALPHA]
    } else {
        [api::REST; 2]
    };
    let blend = Blend {
        on: 1,
        light: api::ONE,
        below: below[0],
        with: 0,
        opacity: api::ONE,
        opacity_below: below[1],
        opacity_with: 0,
        channels: 15,
    };
    let blend = BlendInfo {
        head: BlendInfo::HEAD,
        flags: 0,
        logic: 0,
        logic_with: 0,
        targets: 1,
        target_list: &raw const blend,
        constants: [0.0; 4],
    };
    let later = [api::DYNAMIC_VIEWPORT, api::DYNAMIC_SCISSOR];
    let dynamic = DynamicInfo {
        head: DynamicInfo::HEAD,
        flags: 0,
        states: count(later.len()),
        state_list: later.as_ptr(),
    };
    let format = FORMAT;
    let targets = TargetsInfo {
        head: TargetsInfo::HEAD,
        views: 0,
        targets: 1,
        format_list: &raw const format,
        depth: 0,
        stencil: 0,
    };
    let info = PipelineInfo {
        head: PipelineInfo::HEAD.before(&targets),
        flags: 0,
        stages: count(stages.len()),
        stage_list: stages.as_ptr(),
        input: &raw const input,
        assembly: &raw const assembly,
        tessellation: null(),
        viewport: &raw const viewport,
        raster: &raw const raster,
        samples: &raw const samples,
        depth: null(),
        blend: &raw const blend,
        dynamic: &raw const dynamic,
        layout: layout.id,
        pass: 0,
        subpass: 0,
        base: 0,
        base_index: -1,
    };
    let mut id = 0;
    // SAFETY: what the description points to is there, and what it names too, as the caller says.
    went("vkCreateGraphicsPipelines", unsafe {
        (open.call.create_pipelines)(open.handle, 0, 1, &raw const info, null(), &raw mut id)
    })?;
    // SAFETY: the device has made it just now, and it goes by this function.
    Ok(unsafe { open.own(id, open.call.destroy_pipeline) })
}

/// What an image is laid out for, and who uses it so and how.
#[derive(Clone, Copy, Debug)]
struct Use {
    layout: u32,
    stage: u32,
    access: u32,
}

/// Nothing that is to be kept.
const NEW: Use = Use {
    layout: api::ANY_LAYOUT,
    stage: api::STAGE_TARGET,
    access: 0,
};
/// Being drawn on.
const DRAWN_ON: Use = Use {
    layout: api::TARGET_LAYOUT,
    stage: api::STAGE_TARGET,
    access: api::READS_TARGET | api::WRITES_TARGET,
};
/// Being copied.
const COPIED: Use = Use {
    layout: api::COPY_LAYOUT,
    stage: api::STAGE_COPY,
    access: api::READS_COPY,
};

/// What a frame is drawn on.
#[derive(Clone, Copy, Debug)]
struct Target {
    image: Id,
    view: Id,
    size: [u32; 2],
    /// What the image was used for before, and what it is to be used for next.
    uses: [Use; 2],
    /// What says that a window's image may be drawn on, and what is to say that it has been.
    turns: Option<[Id; 2]>,
}

/// What draws one frame after another: a list of commands and the frame's shapes, which are taken again once the
/// graphics processor has done with them.
#[derive(Debug)]
struct Slot {
    commands: Handle,
    /// Goes before the commands' pool, and after the graphics processor has done.
    done: Object,
    _pool: Object,
    /// Whether the graphics processor has been given something that nobody has waited for.
    busy: bool,
    shapes: Option<Room>,
    /// The masks that it draws with, which there may be other ones of by now.
    masks: Option<Rc<Room>>,
    shared: Rc<Shared>,
}

impl Slot {
    fn new(shared: &Rc<Shared>) -> Result<Self, Failure> {
        let open = &shared.open;
        let call = &open.call;
        let info = PoolInfo {
            head: PoolInfo::HEAD,
            flags: api::RESET_ONE_BY_ONE,
            family: open.family,
        };
        // SAFETY: the description points to nothing, and the family is the one that the device was made with.
        let pool = unsafe { open.make("vkCreateCommandPool", (call.create_pool, call.destroy_pool), &info) }?;
        let info = CommandsInfo {
            head: CommandsInfo::HEAD,
            pool: pool.id,
            level: 0,
            count: 1,
        };
        let mut commands = null_mut();
        // SAFETY: the pool is the device's, and the place for the one list is there.
        went("vkAllocateCommandBuffers", unsafe {
            (call.allocate_commands)(open.handle, &raw const info, &raw mut commands)
        })?;
        let info = FenceInfo {
            head: FenceInfo::HEAD,
            flags: 0,
        };
        // SAFETY: the description points to nothing.
        let done = unsafe { open.make("vkCreateFence", (call.create_fence, call.destroy_fence), &info) }?;
        Ok(Self {
            commands,
            done,
            _pool: pool,
            busy: false,
            shapes: None,
            masks: None,
            shared: Rc::clone(shared),
        })
    }

    /// Waits until the graphics processor has done what it was last given.
    fn wait(&mut self) -> Result<(), Failure> {
        // Where waiting fails the device is lost, and does nothing any more.
        if std::mem::take(&mut self.busy) {
            let open = &self.shared.open;
            // SAFETY: the fence is the device's, and what signals it has been given to the queue.
            went("vkWaitForFences", unsafe {
                (open.call.wait_for_fences)(open.handle, 1, &raw const self.done.id, 1, u64::MAX)
            })?;
            // SAFETY: the fence is the device's, and nothing that the queue has is to signal it.
            went("vkResetFences", unsafe {
                (open.call.reset_fences)(open.handle, 1, &raw const self.done.id)
            })?;
            self.masks = None;
        }
        Ok(())
    }

    /// Has what a function writes into the list of commands done.
    ///
    /// # Safety
    ///
    /// The commands are ones that the device can do, and what they use stays as it is until the next [`Self::wait`]. The
    /// semaphores are the device's, the first is signalled or about to be, and nobody waits for the second yet.
    unsafe fn run(&mut self, turns: Option<[Id; 2]>, record: impl FnOnce(&Open, Handle)) -> Result<(), Failure> {
        self.wait()?;
        let open = &self.shared.open;
        let info = BeginInfo {
            head: BeginInfo::HEAD,
            flags: api::ONCE,
            inherited: null(),
        };
        // SAFETY: the graphics processor has done with the list, whose pool lets one be begun again.
        went("vkBeginCommandBuffer", unsafe {
            (open.call.begin_commands)(self.commands, &raw const info)
        })?;
        record(open, self.commands);
        // SAFETY: the list has been begun above.
        went("vkEndCommandBuffer", unsafe { (open.call.end_commands)(self.commands) })?;
        let (some, [got, drawn]) = (u32::from(turns.is_some()), turns.unwrap_or_default());
        // Nothing is drawn on the image before it may be; the shapes are looked at meanwhile.
        let stage = NEW.stage;
        let info = SubmitInfo {
            head: SubmitInfo::HEAD,
            waits: some,
            wait_list: &raw const got,
            wait_stages: &raw const stage,
            commands: 1,
            command_list: &raw const self.commands,
            signals: some,
            signal_list: &raw const drawn,
        };
        // SAFETY: the list has been ended, the fence is not signalled and nothing else is to signal it, and the queue
        // is this thread's alone, as nothing of the device's can go to another one.
        went("vkQueueSubmit", unsafe {
            (open.call.submit)(open.queue, 1, &raw const info, self.done.id)
        })?;
        self.busy = true;
        Ok(())
    }

    /// Draws parts of a scene that share no pixel, from black on.
    ///
    /// # Safety
    ///
    /// The target is the device's, is used for nothing else, and stays until the next [`Self::wait`]. Its semaphores are
    /// as [`Self::run`] asks for.
    unsafe fn draw(&mut self, target: &Target, shapes: &[Shape], masks: &Masks, parts: &[Rect]) -> Result<(), Failure> {
        self.wait()?;
        let shared = Rc::clone(&self.shared);
        let mut frame = shared.frame.borrow_mut();
        let Frame { list, masks: stored } = &mut *frame;
        list.fill(shapes, masks.words().len(), parts);
        let masks = stored.with(&shared.open, masks)?;
        let bytes = size_of_val(list.shapes.as_slice());
        let kept = self.shapes.take().filter(|room| bytes <= room.size());
        let room = if let Some(room) = kept {
            room
        } else {
            let size = bytes.next_power_of_two().max(1 << 16);
            Room::new(&shared.open, size, api::USED_BY_SHADERS, &Room::WRITTEN)?
        };
        // SAFETY: the graphics processor has done with the shapes that it was given before.
        unsafe { room.write(0, &list.shapes) };
        let buffers = [room.buffer.id, masks.buffer.id];
        (self.shapes, self.masks) = (Some(room), Some(masks));
        let record = |open: &Open, commands: Handle| {
            // SAFETY: the list is being written, the target is as the caller says, and the buffers have what the
            // shapes and their masks take.
            unsafe { record(open, commands, &shared.programs, target, buffers, list, parts) };
        };
        // SAFETY: the target stays as the caller says, and this holds the buffers until it has waited.
        unsafe { self.run(target.turns, record) }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        // Where that fails the device is lost, and does nothing any more.
        let _ = self.wait();
    }
}

/// Writes the commands of a frame.
///
/// # Safety
///
/// The list is being written, the target and the buffers are the device's, and the buffers hold the list's shapes and
/// every word of their masks.
unsafe fn record(
    open: &Open,
    commands: Handle,
    programs: &Programs,
    target: &Target,
    buffers: [Id; 2],
    list: &List,
    parts: &[Rect],
) {
    let call = &open.call;
    let [width, height] = target.size;
    let whole = parts == [Rect::new(0, 0, side(width), side(height))];
    // SAFETY: the list is being written, and the image is the device's, as the caller says.
    unsafe { turn(open, commands, target.image, [target.uses[0], DRAWN_ON]) };
    let area = api::Area {
        at: [0; 2],
        extent: target.size,
    };
    let on = TargetInfo {
        head: TargetInfo::HEAD,
        view: target.view,
        layout: DRAWN_ON.layout,
        resolve: 0,
        resolve_view: 0,
        resolve_layout: 0,
        load: if whole { api::CLEAR } else { api::LOAD },
        store: api::STORE,
        clear: BLACK,
    };
    let info = RenderingInfo {
        head: RenderingInfo::HEAD,
        flags: 0,
        area,
        layers: 1,
        views: 0,
        targets: 1,
        target_list: &raw const on,
        depth: null(),
        stencil: null(),
    };
    // SAFETY: the list is being written, and the image is laid out to be drawn on.
    unsafe { (call.begin_rendering)(commands, &raw const info) };
    let viewport = Viewport {
        x: 0.0,
        y: 0.0,
        width: single(width),
        height: single(height),
        near: 0.0,
        far: 1.0,
    };
    // SAFETY: the list is being written, and the viewport is there.
    unsafe { (call.set_viewport)(commands, 0, 1, &raw const viewport) };
    // SAFETY: the list is being written, and the area is there.
    unsafe { (call.set_scissor)(commands, 0, 1, &raw const area) };
    if !whole && !parts.is_empty() {
        let clear = Clear {
            aspect: api::COLOUR,
            target: 0,
            value: BLACK,
        };
        let areas: Vec<ClearArea> = parts.iter().map(|part| cleared(*part)).collect();
        // SAFETY: the areas lie within the target that is drawn on, and are there.
        unsafe { (call.clear)(commands, 1, &raw const clear, count(areas.len()), areas.as_ptr()) };
    }
    let parts = buffers.map(|buffer| Part {
        buffer,
        offset: 0,
        size: api::WHOLE_SIZE,
    });
    let writes = [0, 1].map(|n| Write {
        head: Write::HEAD,
        set: 0,
        place: count(n),
        element: 0,
        count: 1,
        kind: api::BUFFERS,
        images: null(),
        buffers: &raw const parts[n],
        texels: null(),
    });
    let layout = programs.layout.id;
    // SAFETY: the layout has these two buffers, which are the device's, and their descriptions are there.
    unsafe { (call.push_descriptors)(commands, 0, layout, 0, count(writes.len()), writes.as_ptr()) };
    let push = |from: u32, words: &[u32]| {
        let bytes = count(size_of_val(words));
        // SAFETY: the words lie within what the layout has for them, and are there.
        unsafe { (call.push_constants)(commands, layout, api::VERTEX, from, bytes, words.as_ptr().cast()) };
    };
    let map = [2.0 / single(width), 2.0 / single(height), -1.0, -1.0];
    push(0, &map.map(f32::to_bits));
    for run in &list.runs {
        let pipeline = programs.pipelines[run.program.place()].id;
        // SAFETY: the program is the device's, for targets of this one's format.
        unsafe { (call.bind_pipeline)(commands, 0, pipeline) };
        push(16, &[run.first]);
        // SAFETY: the program has all that it reads: these shapes of the first buffer and the second one's words.
        unsafe { (call.draw)(commands, 4, run.count, 0, 0) };
    }
    // SAFETY: the rendering has been begun above.
    unsafe { (call.end_rendering)(commands) };
    // SAFETY: the list is being written, and the image is the device's, as the caller says.
    unsafe { turn(open, commands, target.image, [DRAWN_ON, target.uses[1]]) };
}

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The part of a target that is made black.
fn cleared(part: Rect) -> ClearArea {
    let extent = |from: i32, to: i32| u32::try_from(to - from).unwrap_or(0);
    ClearArea {
        area: api::Area {
            at: [part.left, part.top],
            extent: [extent(part.left, part.right), extent(part.top, part.bottom)],
        },
        layer: 0,
        layers: 1,
    }
}

/// Lets an image be used in another way once it has been in one.
///
/// # Safety
///
/// The list is being written, outside of any rendering, and the image is the device's, and is or is about to be as the
/// first use has it.
unsafe fn turn(open: &Open, commands: Handle, image: Id, [from, to]: [Use; 2]) {
    let barrier = ImageBarrier {
        head: ImageBarrier::HEAD,
        from: from.access,
        to: to.access,
        before: from.layout,
        after: to.layout,
        family_from: api::SAME_FAMILY,
        family_to: api::SAME_FAMILY,
        image,
        range: WHOLE,
    };
    let (none, images) = (null(), &raw const barrier);
    // SAFETY: the list is being written, and the barrier's description is there and is as the caller says.
    unsafe { (open.call.barrier)(commands, from.stage, to.stage, 0, 0, none, 0, null(), 1, images) };
}

/// An image off the screen: for tests, and for pictures of the editor.
#[derive(Debug)]
pub struct Image {
    slot: Slot,
    picture: Picture,
    size: [u32; 2],
    drawn: bool,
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
            image: self.picture.image.id,
            view: self.picture.view.id,
            size: self.size,
            uses: [if self.drawn { COPIED } else { NEW }, COPIED],
            turns: None,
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
        let [width, height] = self.size;
        let pixels = size(width) * size(height);
        if !self.drawn {
            return Ok(vec![0xff00_0000; pixels]);
        }
        let kinds = [api::VISIBLE | api::COHERENT | api::CACHED, api::VISIBLE | api::COHERENT];
        let room = Room::new(&self.slot.shared.open, 4 * pixels, api::USED_TO_COPY_TO, &kinds)?;
        let image = self.picture.image.id;
        let record = |open: &Open, commands: Handle| {
            let copy = Copy_ {
                offset: 0,
                row: 0,
                height: 0,
                from: Copied {
                    aspect: api::COLOUR,
                    level: 0,
                    layer: 0,
                    layers: 1,
                },
                at: [0; 3],
                extent: [width, height, 1],
            };
            let (from, to) = (COPIED.layout, room.buffer.id);
            // SAFETY: the list is being written, the image is laid out to be copied, and the buffer has room for it.
            unsafe { (open.call.copy_image)(commands, image, from, to, 1, &raw const copy) };
            let barrier = MemoryBarrier {
                head: MemoryBarrier::HEAD,
                from: api::WRITES_COPY,
                to: api::READS_AS_HOST,
            };
            let (from, to) = (api::STAGE_COPY, api::STAGE_HOST);
            // SAFETY: the list is being written, and the barrier's description is there.
            unsafe { (open.call.barrier)(commands, from, to, 0, 1, &raw const barrier, 0, null(), 0, null()) };
        };
        // SAFETY: the image and the buffer stay until the wait after this.
        unsafe { self.slot.run(None, record) }?;
        self.slot.wait()?;
        // SAFETY: the graphics processor has written the pixels, and has done.
        Ok(unsafe { room.words(pixels) })
    }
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
