// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An instance of the plugin: one object, which is the component, its processor and its controller
//! (docs/DESIGN.md §7.2), its interfaces and those who hold it, and what the main thread does.

use core::ffi::{c_char, c_void};
use core::mem::offset_of;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::collections::HashMap;
use std::sync::Mutex;

use keptone_host::io::Message;
use keptone_host::plugin::{Ask, Error, Plugin, Shape};
use keptone_rt::open;

use crate::abi::{self, FUnknownVtbl, Interface, Tresult, Tuid};
use crate::changes::Row;
use crate::host::Host;
use crate::parameters::{CHANNELS, Target};
use crate::processor::Renders;
use crate::{component, controller, mapping, processor};

/// An interface of Keptone's own, whose table is one of the library's.
#[repr(transparent)]
#[derive(Debug)]
pub(crate) struct Face<T: 'static>(Interface<T>);

// SAFETY: whoever has it only reads its pointer, which is to a table that is there for as long as the
// library is and that nobody writes.
unsafe impl<T: Sync> Sync for Face<T> {}
// SAFETY: as above.
unsafe impl<T: Sync> Send for Face<T> {}

impl<T> Face<T> {
    /// One with a table.
    pub(crate) const fn new(table: &'static T) -> Self {
        Self(Interface {
            vtbl: core::ptr::from_ref(table).cast_mut(),
        })
    }
}

/// An instance of the plugin.
#[repr(C)]
#[derive(Debug)]
pub(crate) struct Instance {
    /// Its interfaces: a host knows it by pointers to these, from each of which it lies as many bytes
    /// back as [`FACES`] says.
    component: Face<abi::IComponentVtbl>,
    processor: Face<abi::IAudioProcessorVtbl>,
    requirements: Face<abi::IProcessContextRequirementsVtbl>,
    controller: Face<abi::IEditControllerVtbl>,
    units: Face<abi::IUnitInfoVtbl>,
    mapping: Face<abi::IMidiMappingVtbl>,
    mapping2: Face<abi::IMidiMapping2Vtbl>,
    expressions: Face<abi::INoteExpressionControllerVtbl>,
    fingers: Face<abi::INoteExpressionPhysicalUIMappingVtbl>,
    /// How many hold it.
    holders: AtomicU32,
    pub(crate) host: Host,
    /// Keptone, for the threads that call it.
    pub(crate) plugin: Plugin,
    /// What the audio thread has for a block.
    pub(crate) renders: Mutex<Renders>,
    /// Whether something waits for the main thread, and whether the host had no room for a value that
    /// the audio thread sent it, for which it is then to ask.
    pub(crate) waits: AtomicBool,
    pub(crate) missed: AtomicBool,
    main: Mutex<Main>,
}

/// What the main thread has.
#[derive(Debug)]
struct Main {
    /// The host's sample rate.
    rate: f64,
    /// What the host has been told of the parameters and of the output.
    told: Option<Shape>,
    /// The normalized values of the parameters that are none of Keptone's own, where the host has set
    /// one.
    set: HashMap<u32, f64>,
}

/// How many bytes each interface lies behind the instance.
pub(crate) const COMPONENT: usize = offset_of!(Instance, component);
pub(crate) const PROCESSOR: usize = offset_of!(Instance, processor);
pub(crate) const REQUIREMENTS: usize = offset_of!(Instance, requirements);
pub(crate) const CONTROLLER: usize = offset_of!(Instance, controller);
pub(crate) const UNITS: usize = offset_of!(Instance, units);
pub(crate) const MAPPING: usize = offset_of!(Instance, mapping);
pub(crate) const MAPPING2: usize = offset_of!(Instance, mapping2);
pub(crate) const EXPRESSIONS: usize = offset_of!(Instance, expressions);
pub(crate) const FINGERS: usize = offset_of!(Instance, fingers);

/// The interfaces, by their identifiers, those that are the beginning of another among them.
const FACES: [(Tuid, usize); 11] = [
    (abi::FUNKNOWN, COMPONENT),
    (abi::IPLUGIN_BASE, COMPONENT),
    (abi::ICOMPONENT, COMPONENT),
    (abi::IAUDIO_PROCESSOR, PROCESSOR),
    (abi::IPROCESS_CONTEXT_REQUIREMENTS, REQUIREMENTS),
    (abi::IEDIT_CONTROLLER, CONTROLLER),
    (abi::IUNIT_INFO, UNITS),
    (abi::IMIDI_MAPPING, MAPPING),
    (abi::IMIDI_MAPPING2, MAPPING2),
    (abi::INOTE_EXPRESSION_CONTROLLER, EXPRESSIONS),
    (abi::INOTE_EXPRESSION_PHYSICAL_UI_MAPPING, FINGERS),
];

/// Every thread of a host's has the instance.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Instance>();
};

impl Instance {
    /// Makes one, and gives its interface of an identifier.
    ///
    /// # Safety
    ///
    /// The first pointer is null, or one to an identifier; the second one to room for a pointer.
    pub(crate) unsafe fn make(interface: *const c_char, object: *mut *mut c_void) -> Tresult {
        let Some(renders) = Renders::new() else {
            return abi::OUT_OF_MEMORY;
        };
        let instance = Box::new(Self {
            component: Face::new(&component::TABLE),
            processor: Face::new(&processor::TABLE),
            requirements: Face::new(&processor::REQUIREMENTS_TABLE),
            controller: Face::new(&controller::TABLE),
            units: Face::new(&controller::UNITS_TABLE),
            mapping: Face::new(&mapping::TABLE),
            mapping2: Face::new(&mapping::TABLE2),
            expressions: Face::new(&mapping::EXPRESSIONS_TABLE),
            fingers: Face::new(&mapping::FINGERS_TABLE),
            holders: AtomicU32::new(1),
            host: Host::default(),
            plugin: Plugin::new(),
            renders: Mutex::new(renders),
            waits: AtomicBool::new(false),
            missed: AtomicBool::new(false),
            main: Mutex::new(Main {
                rate: 0.0,
                told: None,
                set: HashMap::new(),
            }),
        });
        // A system's `Mutex` may take what it needs at its first use, which is here.
        drop(open(&instance.renders));
        let raw = Box::into_raw(instance).cast::<c_void>();
        // The component is the first of them.
        // SAFETY: the instance's own pointer, and the caller's.
        let result = unsafe { query_interface::<COMPONENT>(raw, interface, object) };
        // SAFETY: as above, whose first holder this has been.
        unsafe { release::<COMPONENT>(raw) };
        result
    }

    /// The instance of the pointer to one of its interfaces, none where it is null.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to the interface that lies so many bytes behind an instance that
    /// someone holds.
    pub(crate) unsafe fn of<'a, const FACE: usize>(face: *mut c_void) -> Option<&'a Self> {
        if face.is_null() {
            return None;
        }
        // SAFETY: the caller's; the pointer came of one to the whole instance.
        let instance = unsafe { face.byte_sub(FACE) };
        // SAFETY: as above.
        unsafe { instance.cast::<Self>().as_ref() }
    }

    /// Notes what the host sees before it asks for anything, by which it is then told of changes.
    pub(crate) fn begin(&self) {
        let shape = self.plugin.shape();
        if let Some(mut main) = open(&self.main) {
            main.told = shape;
        }
    }

    /// Takes the rate at which it is to render.
    pub(crate) fn set_rate(&self, rate: f64) -> Tresult {
        let Some(mut main) = open(&self.main) else {
            return abi::INTERNAL_ERROR;
        };
        main.rate = rate;
        abi::OK
    }

    /// The samples by which the output comes late: the engine's, and one more, as it runs one sample
    /// behind the host.
    pub(crate) fn latency(&self) -> u32 {
        let rate = open(&self.main).map_or(0.0, |main| main.rate);
        let latency = self.plugin.latency_at(rate).unwrap_or(0).saturating_add(1);
        u32::try_from(latency).unwrap_or(u32::MAX)
    }

    /// How many parts it has.
    pub(crate) fn parts(&self) -> u16 {
        self.plugin.shape().map_or(0, |shape| shape.parts)
    }

    /// Prepares the engine at the host's rate, and what the host's curves go on from.
    pub(crate) fn activate(&self) -> Tresult {
        let Some(rate) = open(&self.main).map(|main| main.rate) else {
            return abi::INTERNAL_ERROR;
        };
        match self.plugin.activate(rate) {
            Ok(()) => {}
            // As it is already.
            Err(Error::Active) => return abi::OK,
            Err(_) => return abi::INTERNAL_ERROR,
        }
        let parts = self.parts();
        let rows = (0..Target::count(parts))
            .filter_map(|place| Target::at(place, parts))
            .map(|target| Row::new(target, self.value(target)))
            .collect();
        let Some(mut renders) = open(&self.renders) else {
            return abi::INTERNAL_ERROR;
        };
        renders.changes.prepare(rows);
        abi::OK
    }

    /// Takes the engine down. What there is to tell of it the host hears with its next word: it may
    /// be activating the plugin anew here, as it was asked to.
    pub(crate) fn deactivate(&self) -> Tresult {
        if self.plugin.deactivate().is_err() {
            return abi::INTERNAL_ERROR;
        }
        self.waits.store(true, Ordering::Release);
        abi::OK
    }

    /// The normalized value of a parameter.
    pub(crate) fn value(&self, target: Target) -> f64 {
        if let Target::Own(parameter) = target {
            // One that a patch without a supplement does not have is the least of its values.
            let value = self.plugin.value(parameter);
            return value.map_or(0.0, |value| parameter.normalized(value));
        }
        let set = open(&self.main).and_then(|main| main.set.get(&target.id()).copied());
        set.unwrap_or_else(|| target.initial())
    }

    /// Takes the host's word for a parameter's normalized value, which is not for what sounds, but
    /// for what the plugin says of itself: what sounds changes with a block.
    pub(crate) fn show(&self, target: Target, value: f64) -> Tresult {
        let shown = match target {
            Target::Own(parameter) => {
                let message = Message::Normalized {
                    parameter,
                    value,
                    over: None,
                };
                self.plugin.show(&[(0, message)].as_slice())
            }
            Target::Attention => Some(()),
            _ => open(&self.main).map(|mut main| {
                main.set.insert(target.id(), value.clamp(0.0, 1.0));
            }),
        };
        self.attend();
        if shown.is_some() { abi::OK } else { abi::FALSE }
    }

    /// Takes a state from its text.
    pub(crate) fn load(&self, text: &[u8]) -> Tresult {
        if self.plugin.load(text).is_err() {
            return abi::FALSE;
        }
        self.waits.store(true, Ordering::Release);
        self.attend();
        abi::OK
    }

    /// Does what waits for the main thread, if anything does, and tells the host what it is to be
    /// told.
    fn attend(&self) {
        if !self.waits.swap(false, Ordering::AcqRel) {
            return;
        }
        let Some(attention) = self.plugin.attend() else {
            // Another thread is in the half, and what waits goes on waiting.
            self.waits.store(true, Ordering::Release);
            return;
        };
        let mut flags = 0;
        if self.missed.swap(false, Ordering::AcqRel) {
            flags |= abi::PARAM_VALUES_CHANGED;
        }
        for ask in attention.asks {
            match ask {
                Ask::Values => flags |= abi::PARAM_VALUES_CHANGED,
                Ask::Programs => (0..CHANNELS).for_each(|list| self.host.renamed(i32::from(list))),
                Ask::Changed => self.host.mark_dirty(),
                Ask::Restart => {
                    flags |= abi::LATENCY_CHANGED;
                    let channels = |shape: Option<Shape>| shape.map(|shape| shape.channels);
                    if channels(self.plugin.coming_shape()) != channels(self.plugin.shape()) {
                        flags |= abi::IO_CHANGED;
                    }
                }
                // VST3 has no word for it: a host calls the processor for as long as it is to sound.
                Ask::Process => {}
            }
        }
        flags |= self.reshaped();
        if flags != 0 {
            self.host.restart(flags);
        }
        // There is no log in which to write the reports.
    }

    /// What the host has to ask for again since it was told of it last: which parameters there are
    /// and which of them are hidden, and the channels of the output.
    fn reshaped(&self) -> i32 {
        let (Some(shape), Some(mut main)) = (self.plugin.shape(), open(&self.main)) else {
            return 0;
        };
        let Some(before) = main.told.replace(shape.clone()) else {
            return 0;
        };
        let mut flags = 0;
        if (before.parts, &before.supplements) != (shape.parts, &shape.supplements) {
            flags |= abi::PARAM_TITLES_CHANGED;
        }
        if before.channels != shape.channels {
            flags |= abi::IO_CHANGED;
        }
        flags
    }
}

/// The three functions of the interface that lies so many bytes behind an instance.
pub(crate) const fn unknown<const FACE: usize>() -> FUnknownVtbl {
    FUnknownVtbl {
        query_interface: Some(query_interface::<FACE>),
        add_ref: Some(add_ref::<FACE>),
        release: Some(release::<FACE>),
    }
}

/// Any thread: another interface, whose holder the caller then is.
unsafe extern "system" fn query_interface<const FACE: usize>(
    face: *mut c_void,
    asked: *const c_char,
    object: *mut *mut c_void,
) -> Tresult {
    if face.is_null() || object.is_null() {
        return abi::INVALID_ARGUMENT;
    }
    // SAFETY: null, or an identifier of the host's.
    let asked = unsafe { asked.cast::<Tuid>().as_ref() };
    let found = FACES.iter().find(|(id, _)| Some(id) == asked);
    let Some(&(_, other)) = found else {
        // SAFETY: the host's room for a pointer.
        unsafe { object.write(core::ptr::null_mut()) };
        return abi::NO_INTERFACE;
    };
    // SAFETY: the host gives back what it was given.
    unsafe { add_ref::<FACE>(face) };
    // SAFETY: as above, a pointer that came of one to the whole instance.
    let instance = unsafe { face.byte_sub(FACE) };
    // SAFETY: the interface lies in the instance.
    let other = unsafe { instance.byte_add(other) };
    // SAFETY: the host's room for a pointer.
    unsafe { object.write(other) };
    abi::OK
}

/// Any thread: one holder more.
unsafe extern "system" fn add_ref<const FACE: usize>(face: *mut c_void) -> u32 {
    // SAFETY: the host gives back what it was given.
    let instance = unsafe { Instance::of::<FACE>(face) };
    instance.map_or(0, |instance| instance.holders.fetch_add(1, Ordering::Relaxed) + 1)
}

/// Any thread: one less, with the last of whom the instance goes.
unsafe extern "system" fn release<const FACE: usize>(face: *mut c_void) -> u32 {
    // SAFETY: the host gives back what it was given.
    let Some(instance) = (unsafe { Instance::of::<FACE>(face) }) else {
        return 0;
    };
    let left = instance.holders.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: as above.
        let raw = unsafe { face.byte_sub(FACE) };
        // SAFETY: the pointer of the box that `make` made, which nobody holds any longer.
        drop(unsafe { Box::from_raw(raw.cast::<Instance>()) });
    }
    left
}
