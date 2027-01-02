// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An instance as the functions that a host calls share it (docs/DESIGN.md §5, §7.2).
//!
//! A host calls an Audio Unit from any thread, and only the one that renders must not be kept waiting.
//! So what that has lies in a half of its own, which it takes by `try_lock`; the main thread, where it
//! takes the engine down or up, waits for a render to end by looking again and again, so that no one
//! who has the lock ever has to wake another. What the host says to the next render, on whatever
//! thread, goes by the parameters' cells and by a queue; everything else is behind a lock that every
//! caller but the render waits for, and that nobody has while a function of the host's is called.
//!
//! An Audio Unit has no word by which it could ask for the main thread. A timer there looks some times
//! a second whether anything waits for it, which is a flag.

use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU32, Ordering};
use core::time::Duration;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError};
use std::thread;

use keptone_host::edits::Edit;
use keptone_host::io::Message;
use keptone_host::parameters::Parameter;
use keptone_host::plugin::{Ask, Attention, Plugin, Shape};
use keptone_host::values::Values;
use keptone_math::room;
use keptone_model::settings::Value;
use keptone_rt::{Entrance, Writer, mailbox, many, open};
use keptone_sys::memory;

use crate::abi::{
    self, AudioUnit, AudioUnitParameterEvent, ComponentInstanceRecord, OsStatus, PropertyListener, RenderCallback,
    error, property, scope,
};
use crate::calls::{About, Calls, Listener};
use crate::cells::Cells;
use crate::render::Renders;
use crate::told;
use crate::words::{self, Word};

/// The rate, the most frames of a render and the name of the preset until the host says others.
const RATE: f64 = 44_100.0;
const MOST: u32 = 1156;
pub(crate) const UNTITLED: &str = "Untitled";

/// For how long the main thread lets the render go on before it looks again whether it has ended.
const PATIENCE: Duration = Duration::from_micros(100);

/// An instance.
#[derive(Debug)]
pub(crate) struct Unit {
    /// Keptone, for the threads that call it.
    pub(crate) plugin: Plugin,
    /// The instance as the system knows it, null before it is opened and once it is closed.
    pub(crate) own: AtomicPtr<ComponentInstanceRecord>,
    main: Mutex<Main>,
    ways: RwLock<Ways>,
    /// What the thread that renders has, while the instance is initialized.
    pub(crate) renders: Mutex<Option<Renders>>,
    /// Whether something waits for the main thread; whether the host has yet to be told that values are
    /// others; whether something that it said found no room; and whether a render has failed, how, of
    /// which its listeners have yet to be told.
    pub(crate) waits: AtomicBool,
    pub(crate) stale: AtomicBool,
    pub(crate) lost: AtomicBool,
    fails: AtomicBool,
    failed: AtomicI32,
    /// The identifier of the note that the host has started last.
    notes: AtomicU32,
}

/// What everything but the render has.
#[derive(Debug)]
pub(crate) struct Main {
    /// The rate, whether samples are of 64 bits, and the most frames of a render.
    pub(crate) rate: f64,
    pub(crate) wide: bool,
    pub(crate) most: u32,
    /// The name of the preset.
    pub(crate) preset: String,
    /// The functions that the render calls, and where it finds others.
    calls: Calls,
    others: Option<Writer<Calls>>,
    listeners: Vec<Listener>,
    /// What the host has been told of.
    seen: Option<Seen>,
    /// Whether the host has initialized the instance, which is not that where the engine does not take the settings that
    /// have come since.
    is_wanted: bool,
}

/// What a host sees of the instance beside its values, and is told of where it changes.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    shape: Shape,
    /// In seconds.
    latency: f64,
}

/// By what the host's word goes to the next render.
#[derive(Debug)]
struct Ways {
    cells: Arc<Cells>,
    /// While the instance is initialized.
    words: Option<Entrance<Word>>,
}

/// Every thread of a host's has the instance.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<Unit>();
};

/// What a `RwLock` holds, for whoever reads it, none where it is being replaced.
fn read<T>(held: &RwLock<T>) -> Option<RwLockReadGuard<'_, T>> {
    match held.try_read() {
        Ok(content) => Some(content),
        Err(TryLockError::Poisoned(content)) => Some(content.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// The same for the main thread, which replaces it once nobody reads it.
fn write<T>(held: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    loop {
        match held.try_write() {
            Ok(content) => return content,
            Err(TryLockError::Poisoned(content)) => return content.into_inner(),
            Err(TryLockError::WouldBlock) => thread::sleep(PATIENCE),
        }
    }
}

/// What a `Mutex` holds that the render takes, once that has ended.
fn patiently<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    loop {
        if let Some(content) = open(held) {
            return content;
        }
        thread::sleep(PATIENCE);
    }
}

/// Whether a parameter can be at a scope and an element: there is one of each.
const fn global(scope: u32, element: u32) -> Result<(), OsStatus> {
    if scope != scope::GLOBAL {
        Err(error::INVALID_SCOPE)
    } else if element != 0 {
        Err(error::INVALID_ELEMENT)
    } else {
        Ok(())
    }
}

impl Unit {
    /// One in the state in which Keptone starts; none where there is no memory for it.
    pub(crate) fn new() -> Option<Self> {
        let plugin = Plugin::new();
        let extent = plugin.shape()?.extent;
        let cells = plugin.read(|values, state| Cells::of(values, state, extent))??;
        let unit = Self {
            plugin,
            own: AtomicPtr::new(ptr::null_mut()),
            main: Mutex::new(Main {
                rate: RATE,
                wide: false,
                most: MOST,
                preset: UNTITLED.to_owned(),
                calls: Calls::default(),
                others: None,
                listeners: Vec::new(),
                seen: None,
                is_wanted: false,
            }),
            ways: RwLock::new(Ways {
                cells: Arc::new(cells),
                words: None,
            }),
            renders: Mutex::new(None),
            waits: AtomicBool::new(false),
            stale: AtomicBool::new(false),
            lost: AtomicBool::new(false),
            fails: AtomicBool::new(false),
            failed: AtomicI32::new(abi::OK),
            notes: AtomicU32::new(0),
        };
        // A system's locks may take what they need at their first use, which is here.
        drop(open(&unit.renders));
        drop(read(&unit.ways));
        let mut main = unit.main();
        main.seen = unit.see(&main);
        drop(main);
        Some(unit)
    }

    /// The instance as the system knows it.
    pub(crate) fn own(&self) -> AudioUnit {
        self.own.load(Ordering::Acquire)
    }

    /// What everything but the render has: never on the thread that renders, and never while a function
    /// of the host's is called.
    pub(crate) fn main(&self) -> MutexGuard<'_, Main> {
        self.main.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the host sees now.
    fn see(&self, main: &Main) -> Option<Seen> {
        Some(Seen {
            shape: self.plugin.shape()?,
            latency: self.latency(main),
        })
    }

    /// The latency in seconds, at the host's rate.
    pub(crate) fn latency(&self, main: &Main) -> f64 {
        let samples = self.plugin.latency_at(main.rate).unwrap_or(0);
        f64::from(u32::try_from(samples).unwrap_or(u32::MAX)) / main.rate
    }

    /// The properties that have changed since the host was told of them last, each with its scope.
    pub(crate) fn changes(&self, main: &mut Main) -> Vec<(u32, u32)> {
        let now = self.see(main);
        let before = core::mem::replace(&mut main.seen, now.clone());
        let (Some(before), Some(now)) = (before, now) else {
            return Vec::new();
        };
        let mut changes = Vec::new();
        let (was, is) = (&before.shape, &now.shape);
        if (was.extent, &was.supplements) != (is.extent, &is.supplements) {
            changes.push((property::PARAMETER_LIST, scope::GLOBAL));
            changes.push((property::PARAMETER_INFO, scope::GLOBAL));
        }
        if was.channels != is.channels {
            changes.push((property::STREAM_FORMAT, scope::OUTPUT));
            changes.push((property::SUPPORTED_NUM_CHANNELS, scope::GLOBAL));
        }
        if before.latency.to_bits() != now.latency.to_bits() {
            changes.push((property::LATENCY, scope::GLOBAL));
        }
        changes
    }

    /// Tells the host's listeners that properties have changed, each with its scope.
    pub(crate) fn tell(&self, changes: &[(u32, u32)]) {
        if changes.is_empty() {
            return;
        }
        let listeners = self.main().listeners.clone();
        for &(property, scope) in changes {
            for listener in listeners.iter().filter(|listener| listener.property == property) {
                // One may have closed the instance.
                let own = self.own();
                if !own.is_null() {
                    listener.tell(own, scope);
                }
            }
        }
    }

    /// Prepares the engine for renders at the host's rate, if it is not prepared.
    pub(crate) fn initialize(&self) -> OsStatus {
        let mut renders = patiently(&self.renders);
        if renders.is_some() {
            return abi::OK;
        }
        let mut main = self.main();
        *renders = self.prepare(&mut main);
        main.is_wanted = renders.is_some();
        let result = if main.is_wanted {
            abi::OK
        } else {
            error::FAILED_INITIALIZATION
        };
        let changes = self.changes(&mut main);
        drop((main, renders));
        self.tell(&changes);
        result
    }

    /// Takes it down.
    pub(crate) fn uninitialize(&self) {
        let mut renders = patiently(&self.renders);
        let mut main = self.main();
        main.is_wanted = false;
        if renders.take().is_none() {
            return;
        }
        self.take_down(&mut main);
        let changes = self.changes(&mut main);
        drop((main, renders));
        self.tell(&changes);
    }

    /// Takes it down and up again, as it is to be with other settings.
    fn restart(&self) {
        let mut renders = patiently(&self.renders);
        let mut main = self.main();
        if !main.is_wanted {
            return;
        }
        *renders = None;
        self.take_down(&mut main);
        // Where the engine does not take the settings, the instance is one that is not initialized, until others come.
        *renders = self.prepare(&mut main);
        let changes = self.changes(&mut main);
        drop((main, renders));
        self.tell(&changes);
    }

    /// Takes the engine down, while nobody renders.
    fn take_down(&self, main: &mut Main) {
        let _ = self.plugin.deactivate();
        main.others = None;
        self.lead(None);
    }

    /// Prepares the engine and what the render has, while nobody renders; none where the engine does not
    /// take the settings, or where there is no memory for it.
    fn prepare(&self, main: &mut Main) -> Option<Renders> {
        self.plugin.activate(main.rate).ok()?;
        let renders = self.furnish(main);
        if renders.is_none() {
            self.take_down(main);
        }
        renders
    }

    /// What the render of an engine that has been prepared has.
    fn furnish(&self, main: &mut Main) -> Option<Renders> {
        // In the memory that the system says is there: it may grant more, and end the host as that is
        // written.
        room::within(memory::available(), || self.gather(main))
    }

    fn gather(&self, main: &mut Main) -> Option<Renders> {
        let bytes = match self.plugin.setting("syx.report_bytes") {
            Some(Value::Integer(bytes)) => usize::try_from(bytes).ok()?,
            _ => 0,
        };
        let places = words::room_for(bytes);
        let (entrance, exit) = many(NonZeroUsize::new(places)?)?;
        let (writer, reader) = mailbox([(); 3].map(|()| Calls::default()));
        let cells = self.lead(Some(entrance))?;
        let (functions, how) = ((main.calls.clone(), reader), (main.most, main.wide));
        let renders = Renders::new(cells, (exit, places), functions, how)?;
        main.others = Some(writer);
        Some(renders)
    }

    /// Has the host's word go to a render by a queue, or to none, and by cells for the parameters that
    /// there are now, which it gives.
    fn lead(&self, words: Option<Entrance<Word>>) -> Option<Arc<Cells>> {
        let extent = self.plugin.shape()?.extent;
        let cells = Arc::new(self.plugin.read(|values, state| Cells::of(values, state, extent))??);
        let mut ways = write(&self.ways);
        // What the host has set and no render has taken.
        cells.inherit(&ways.cells);
        *ways = Ways {
            cells: Arc::clone(&cells),
            words,
        };
        Some(cells)
    }

    /// The cells of the parameters that there are now.
    pub(crate) fn cells(&self) -> Option<Arc<Cells>> {
        Some(Arc::clone(&read(&self.ways)?.cells))
    }

    /// The state as it is now, in the text of docs/STATE-FORMAT.md, with what the host has set and no
    /// render has taken yet.
    pub(crate) fn save(&self) -> Option<String> {
        let _main = self.main();
        let cells = self.cells()?;
        let set = cells.marks().map(|(parameter, held)| {
            let message = Message::Narrowed {
                parameter,
                value: f64::from(held.value()),
                over: None,
            };
            (0, message)
        });
        let messages: Vec<(u32, Message<'_>)> = set.collect();
        self.plugin.show(&messages.as_slice())?;
        self.plugin.save()
    }

    /// Takes a state from its text, and the name of the preset that it is, and says whether that is
    /// another than before.
    pub(crate) fn load(&self, text: &[u8], preset: Option<String>) -> Result<bool, OsStatus> {
        let mut main = self.main();
        let cells = self.cells().ok_or(error::CANNOT_DO_IN_CURRENT_CONTEXT)?;
        let renew = |values: &Values, state| cells.renew((values, state));
        self.plugin
            .load_before(text, renew)
            .map_err(|_| error::INVALID_PROPERTY_VALUE)?;
        let renamed = preset.is_some_and(|preset| main.rename(preset));
        if !main.is_initialized() {
            // Nobody renders, and the parts are those of the state.
            self.lead(None);
        }
        self.waits.store(true, Ordering::Release);
        Ok(renamed)
    }

    /// Does what waits for the main thread, if anything does, and tells the host of it.
    pub(crate) fn attend(&self) {
        if !self.waits.swap(false, Ordering::AcqRel) {
            return;
        }
        let mut main = self.main();
        let (values, mut restart) = (self.stale.swap(false, Ordering::AcqRel), false);
        let mut changes = Vec::new();
        if self.fails.swap(false, Ordering::AcqRel) {
            changes.push((property::LAST_RENDER_ERROR, scope::GLOBAL));
        }
        // There is no log in which to write the reports.
        let Attention { asks, edits, .. } = self.plugin.attend().unwrap_or_default();
        // Other parts and operators that a user has asked for are there at once where nobody renders.
        let extent = self.plugin.shape().map(|shape| shape.extent);
        if !main.is_initialized() && self.cells().map(|cells| cells.extent()) != extent {
            self.lead(None);
        }
        for ask in asks {
            match ask {
                Ask::Changed => changes.push((property::CLASS_INFO, scope::GLOBAL)),
                Ask::Restart => restart = true,
                // Whoever sets a state knows that it has other values, and what a message has changed the
                // render says, once the host reads it. An Audio Unit has no names for programs, and a host
                // renders as it likes.
                Ask::Values | Ask::Programs | Ask::Process => {}
            }
        }
        changes.extend(self.changes(&mut main));
        drop(main);
        for edit in edits {
            self.edit(edit);
        }
        if values {
            told::values(self.own());
        }
        self.tell(&changes);
        if restart {
            self.restart();
        }
    }

    /// Tells the host's listeners what a user does to a parameter in the editor. They read its value from
    /// its cell, which has it as if the host had set it: the render knows it for what it is.
    fn edit(&self, edit: Edit) {
        let (own, id) = (self.own(), edit.parameter().id().bits());
        match edit {
            Edit::Begin(_) => told::gesture(own, id, true),
            Edit::Value(parameter, value) => {
                if let Some(ways) = read(&self.ways) {
                    ways.cells.set(parameter, parameter.narrowed(value), 0, |_, _| ());
                }
                told::value(own, id);
            }
            Edit::End(_) => told::gesture(own, id, false),
        }
    }

    /// Notes that a render has failed.
    pub(crate) fn fail(&self, how: OsStatus) {
        let first = self
            .failed
            .compare_exchange(abi::OK, how, Ordering::AcqRel, Ordering::Acquire);
        if first.is_ok() {
            self.fails.store(true, Ordering::Release);
            self.waits.store(true, Ordering::Release);
        }
    }

    /// How the first render failed that has failed since this was asked last.
    pub(crate) fn last_failure(&self) -> OsStatus {
        self.failed.swap(abi::OK, Ordering::AcqRel)
    }

    /// Has the next render take a word of the host's.
    pub(crate) fn say(&self, word: Word) -> OsStatus {
        self.say_all(1, |_| word)
    }

    /// Has it take so many, one after another, each as a function gives it by its place among them.
    pub(crate) fn say_all(&self, count: usize, word: impl FnMut(usize) -> Word) -> OsStatus {
        let Some(ways) = read(&self.ways) else {
            return error::CANNOT_DO_IN_CURRENT_CONTEXT;
        };
        let Some(words) = &ways.words else {
            return error::UNINITIALIZED;
        };
        if words.put_all(count, word) {
            return abi::OK;
        }
        self.lost.store(true, Ordering::Release);
        error::CANNOT_DO_IN_CURRENT_CONTEXT
    }

    /// The value of a parameter.
    pub(crate) fn value(&self, id: u32, scope: u32, element: u32) -> Result<f32, OsStatus> {
        global(scope, element)?;
        let ways = read(&self.ways).ok_or(error::CANNOT_DO_IN_CURRENT_CONTEXT)?;
        let parameter = ways.cells.parameter(id).ok_or(error::INVALID_PARAMETER)?;
        ways.cells.get(parameter).ok_or(error::INVALID_PARAMETER)
    }

    /// Sets it, at a frame of the next render.
    pub(crate) fn set(&self, id: u32, scope: u32, element: u32, value: f32, at: u32) -> Result<(), OsStatus> {
        global(scope, element)?;
        let ways = read(&self.ways).ok_or(error::CANNOT_DO_IN_CURRENT_CONTEXT)?;
        let parameter = ways.cells.parameter(id).ok_or(error::INVALID_PARAMETER)?;
        if !value.is_finite() {
            return Err(error::PARAMETER);
        }
        ways.cells.set(parameter, value, at, |value, at| {
            if let Some(words) = &ways.words {
                // Where there is no room for it, the one that takes its place alone acts.
                let _ = words.put(Word::Value { at, parameter, value });
            }
        });
        Ok(())
    }

    /// Has a parameter change in the next render, by a new value or along a line.
    pub(crate) fn schedule(&self, event: &AudioUnitParameterEvent) -> Result<(), OsStatus> {
        let &AudioUnitParameterEvent {
            scope,
            element,
            parameter,
            kind,
            values,
        } = event;
        match kind {
            abi::IMMEDIATE_EVENT => {
                // SAFETY: what an event of this kind has; any bits are such a value.
                let step = unsafe { values.immediate };
                self.set(parameter, scope, element, step.value, step.buffer_offset)
            }
            abi::RAMPED_EVENT => {
                // SAFETY: as above.
                let line = unsafe { values.ramp };
                global(scope, element)?;
                let ways = read(&self.ways).ok_or(error::CANNOT_DO_IN_CURRENT_CONTEXT)?;
                let parameter = ways.cells.parameter(parameter).ok_or(error::INVALID_PARAMETER)?;
                let words = ways.words.as_ref().ok_or(error::UNINITIALIZED)?;
                let put = words.put(Word::Line { parameter, line });
                put.map_err(|_| error::CANNOT_DO_IN_CURRENT_CONTEXT)
            }
            _ => Err(error::PARAMETER),
        }
    }

    /// An identifier for a note, which is neither 0 nor the last that there could be, two numbers that
    /// mean none.
    pub(crate) fn number_note(&self) -> u32 {
        let next = |last: u32| Some(last.wrapping_add(1) % u32::MAX).map(|next| next.max(1));
        let last = self.notes.try_update(Ordering::Relaxed, Ordering::Relaxed, next);
        last.ok().and_then(next).unwrap_or(1)
    }

    /// Has a function called where a property changes.
    pub(crate) fn listen(&self, property: u32, call: PropertyListener, about: About) {
        self.main().listeners.push(Listener { property, call, about });
    }

    /// Has one called no more, whatever it is given where that is not said.
    pub(crate) fn unlisten(&self, property: u32, call: PropertyListener, about: Option<About>) {
        self.main()
            .listeners
            .retain(|listener| !listener.is(property, call, about));
    }

    /// Has a function called before and after each render, or no more.
    pub(crate) fn notify(&self, call: RenderCallback, about: About, on: bool) {
        self.call(|calls| {
            if on {
                calls.notified.push((call, about));
            } else {
                calls.remove(call, about);
            }
        });
    }

    /// Changes the functions that the render calls, which it finds with the next.
    pub(crate) fn call(&self, change: impl FnOnce(&mut Calls)) {
        let mut main = self.main();
        change(&mut main.calls);
        let Main { calls, others, .. } = &mut *main;
        if let Some(others) = others {
            others.write(|left| left.clone_from(calls));
        }
    }

    /// The parameter of an identifier.
    pub(crate) fn parameter(&self, id: u32) -> Option<Parameter> {
        read(&self.ways)?.cells.parameter(id)
    }
}

impl Main {
    /// Gives the preset a name, and says whether that is another than it had.
    pub(crate) fn rename(&mut self, name: String) -> bool {
        let before = core::mem::replace(&mut self.preset, name);
        before != self.preset
    }

    /// Whether the instance is initialized.
    pub(crate) const fn is_initialized(&self) -> bool {
        self.others.is_some()
    }
}

#[cfg(test)]
mod tests {
    use keptone_model::id::PartParameter;
    use keptone_model::settings;

    use super::*;

    #[test]
    fn what_a_user_sets_of_the_project_holds_at_once() {
        let unit = Unit::new().expect("memory");
        let mut view = unit.plugin.view().expect("a view");
        let level = |part| {
            let own = PartParameter::of_name("voice.op1.output_level").expect("a parameter");
            Parameter::Part(part, own).id().bits()
        };
        let mut set = |number, value| {
            view.set(number, Value::Integer(value));
            unit.waits.store(true, Ordering::Release);
            unit.attend();
        };
        let voices = settings::number_of("voice.count").expect("a setting");
        // Whether renders are to come or not, of which the one takes the instance down and up again.
        for (is_wanted, value) in [(false, 40.0), (true, 50.0)] {
            if is_wanted {
                assert_eq!(unit.initialize(), abi::OK);
            }
            for parts in [3, 1, 2, 4] {
                set(settings::PART_COUNT, u64::from(parts));
                assert_eq!(patiently(&unit.renders).is_some(), is_wanted);
                for part in 0..5 {
                    let value = unit.value(level(part), scope::GLOBAL, 0);
                    assert_eq!(value.is_ok(), part < parts, "{part} of {parts}");
                }
                assert_eq!(unit.set(level(parts - 1), scope::GLOBAL, 0, value, 0), Ok(()));
                assert_eq!(unit.value(level(parts - 1), scope::GLOBAL, 0), Ok(value));
            }
            // One that the engine does not take leaves it unready, until another comes.
            for (count, is_ready) in [(1 << 50, false), (1 << 51, false), (8, true), (16, true)] {
                set(voices, count);
                assert_eq!(patiently(&unit.renders).is_some(), is_wanted && is_ready, "{count}");
            }
        }
        // It is not made ready where the host has taken it down meanwhile.
        set(voices, 1 << 50);
        unit.uninitialize();
        set(voices, 16);
        assert!(patiently(&unit.renders).is_none());
        assert_eq!(unit.initialize(), abi::OK);
    }
}
