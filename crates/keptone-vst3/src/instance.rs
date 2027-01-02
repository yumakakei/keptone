// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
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
use std::sync::{Arc, Mutex};

use keptone_host::io::Message;
use keptone_host::parameters::Extent;
use keptone_host::plugin::{Ask, Error, Plugin, Shape};
use keptone_rt::open;

use crate::abi::{self, FUnknownVtbl, Tresult, Tuid};
use crate::changes::Row;
use crate::host::Host;
use crate::object::{self, Face, Object, let_go, query_interface};
use crate::parameters::{CHANNELS, Target};
use crate::processor::Renders;
use crate::{component, controller, mapping, processor};

/// An instance of the plugin.
#[repr(C)]
#[derive(Debug)]
pub(crate) struct Instance {
    /// Its interfaces: a host knows it by pointers to these, from each of which it lies as many bytes
    /// back as [`Object::FACES`] says.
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
    pub(crate) waits: Arc<AtomicBool>,
    pub(crate) missed: AtomicBool,
    /// Since when the host is to activate the plugin again.
    pub(crate) patience: Patience,
    main: Mutex<Main>,
}

/// For how long a host goes on as it was once it has been asked to activate the plugin again, by the samples that it has
/// rendered.
#[derive(Debug, Default)]
pub(crate) struct Patience {
    /// How many it may render more before it is asked by another word, 0 where nothing of the kind waits.
    left: AtomicU32,
    /// Whether they have gone by.
    is_over: AtomicBool,
}

impl Patience {
    /// Begins to wait for so many samples, or for none any more: on the main thread.
    fn wait(&self, samples: u32) {
        self.is_over.store(false, Ordering::Relaxed);
        self.left.store(samples, Ordering::Relaxed);
    }

    /// Has so many samples go by, and says whether they were the last ones: on the audio thread.
    pub(crate) fn pass(&self, samples: u32) -> bool {
        let before = self.left.load(Ordering::Relaxed);
        if before == 0 {
            return false;
        }
        let after = before.saturating_sub(samples);
        // Where the main thread has begun to wait anew meanwhile, that holds.
        let order = Ordering::Relaxed;
        let is_over = self.left.compare_exchange(before, after, order, order).is_ok() && after == 0;
        if is_over {
            self.is_over.store(true, Ordering::Relaxed);
        }
        is_over
    }

    /// Whether they have gone by, once: on the main thread.
    fn take(&self) -> bool {
        self.is_over.swap(false, Ordering::Relaxed)
    }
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

// SAFETY: these are the places of its interfaces, and `make` makes it in a box.
unsafe impl Object for Instance {
    const FACES: &'static [(Tuid, usize)] = &[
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

    fn holders(&self) -> &AtomicU32 {
        &self.holders
    }
}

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
            waits: Arc::default(),
            missed: AtomicBool::new(false),
            patience: Patience::default(),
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
        let result = unsafe { query_interface::<Self, COMPONENT>(raw, interface, object) };
        // SAFETY: as above, whose first holder this has been.
        unsafe { let_go(raw.cast::<Self>()) };
        result
    }

    /// The instance of the pointer to one of its interfaces, none where it is null.
    ///
    /// # Safety
    ///
    /// The pointer is null, or one to the interface that lies so many bytes behind an instance that
    /// someone holds.
    pub(crate) unsafe fn of<'a, const FACE: usize>(face: *mut c_void) -> Option<&'a Self> {
        // SAFETY: the caller's.
        unsafe { object::of::<Self, FACE>(face) }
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

    /// Which parameters of its own a host sees.
    pub(crate) fn extent(&self) -> Extent {
        let none = Extent::new(0, 0);
        self.plugin.shape().map_or(none, |shape| shape.extent)
    }

    /// Prepares the engine at the host's rate, and what the host's curves go on from.
    pub(crate) fn activate(&self) -> Tresult {
        let Some(rate) = open(&self.main).map(|main| main.rate) else {
            return abi::INTERNAL_ERROR;
        };
        match self.plugin.activate(rate) {
            Ok(()) => self.patience.wait(0),
            // As it is already.
            Err(Error::Active) => return abi::OK,
            Err(_) => return abi::INTERNAL_ERROR,
        }
        let targets = Target::all(self.extent());
        let rows = targets.map(|target| Row::new(target, self.value(target))).collect();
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

    /// What says from any thread that something waits for the main one, which looks for it as it is
    /// called.
    pub(crate) fn asks(&self) -> impl Fn() + Send + 'static {
        let waits = Arc::clone(&self.waits);
        move || waits.store(true, Ordering::Release)
    }

    /// Does what waits for the main thread, and tells the host of what a user has done in the editor.
    pub(crate) fn attend_editor(&self) {
        self.waits.store(true, Ordering::Release);
        self.attend();
    }

    /// Does what waits for the main thread, if anything does, and tells the host what it is to be
    /// told.
    pub(crate) fn attend(&self) {
        if !self.waits.swap(false, Ordering::AcqRel) {
            return;
        }
        let Some(attention) = self.plugin.attend() else {
            // Another thread is in the half, and what waits goes on waiting.
            self.waits.store(true, Ordering::Release);
            return;
        };
        // The processor has heard of what goes to the host here, which sends it there.
        attention.edits.iter().for_each(|&edit| self.host.edit(edit));
        let mut flags = 0;
        if self.missed.swap(false, Ordering::AcqRel) {
            flags |= abi::PARAM_VALUES_CHANGED;
        }
        // The word that hosts take for it which pass over the other one (docs/DESIGN.md §7.2).
        if self.patience.take() && self.plugin.waits() {
            flags |= abi::RELOAD_COMPONENT;
        }
        for ask in attention.asks {
            match ask {
                Ask::Values => flags |= abi::PARAM_VALUES_CHANGED,
                Ask::Programs => (0..CHANNELS).for_each(|list| self.host.renamed(i32::from(list))),
                Ask::Changed => self.host.mark_dirty(),
                Ask::Restart => {
                    flags |= abi::LATENCY_CHANGED;
                    let rate = open(&self.main).map_or(0.0, |main| main.rate);
                    self.patience.wait(whole(rate * PATIENCE));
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
        if (before.extent, &before.supplements) != (shape.extent, &shape.supplements) {
            flags |= abi::PARAM_TITLES_CHANGED;
        }
        if before.channels != shape.channels {
            flags |= abi::IO_CHANGED;
        }
        flags
    }
}

/// For how many seconds of its blocks a host may go on once it has been asked to activate the plugin again.
const PATIENCE: f64 = 1.0;

/// A count of samples as a number of them.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the nearest count that a u32 holds"
)]
fn whole(samples: f64) -> u32 {
    samples as u32
}

/// The three functions of the interface that lies so many bytes behind an instance.
pub(crate) const fn unknown<const FACE: usize>() -> FUnknownVtbl {
    object::unknown::<Instance, FACE>()
}
