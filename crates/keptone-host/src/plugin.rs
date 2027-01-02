// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Keptone as a format's plugin holds it (docs/DESIGN.md §5): the main thread's half, with the
//! state, its names and its texts, the audio thread's, with the engine and the values that sound,
//! and what goes between them.
//!
//! A [`Plugin`] is called from any thread. Each half lies in a `Mutex` of its own, which a call
//! takes by `try_lock` alone: a host that calls one half from two threads at once, which no
//! format allows, has the second call refused, and none waits. While the plugin is not active
//! there is no audio half, and the main one owns everything.
//!
//! A state that the main thread gives, the latest alone, acts at the first sample of the block in
//! which the audio thread finds it, before anything that comes with the block, or in the flush
//! that does; what it replaces stays in its place until the main thread writes over it. An answer
//! to a dump request goes to the host with the next block, and its memory back to be freed. The
//! values come back at the end of a block that changed them, the latest alone, in a place that
//! came with the state from which they went on, so that none is older than the state that the main
//! thread gave last; and the system-exclusive messages come as they came. Nothing on the audio
//! thread's way allocates, frees, waits or calls the system.
//!
//! What a user moves in an editor lies in the state's cells ([`crate::edits`]), in which both threads
//! look for it: the audio thread before anything else that comes with a block or a flush, and the
//! main one before it says what a value is.

use std::collections::VecDeque;
use std::fmt;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};

use keptone_engine::configuration::{Configuration, Refusal};
use keptone_engine::engine::{Engine, Played};
use keptone_engine::tuning::Tuning;
use keptone_math::{exp2, room};
use keptone_model::arrangement::{Arrangement, MOST};
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::state::{self, Finding, Performed, Place, ScalaFile, State, Stored};
use keptone_model::syx::{self, Request, Sysex};
use keptone_model::voice::Name;
use keptone_rt::{Reader, Receiver, Sender, Writer, mailbox, open, ring};

use crate::answers::answer;
use crate::edits::{Desk, Echo, Edit, KEPT, Taker, Teller};
use crate::io::{Input, Message, Output};
use crate::packets::Gather;
use crate::parameters::{Extent, Parameter};
use crate::processor::Processor;
use crate::sysex::{options, refused};
use crate::values::{Naming, Values, available};
use crate::view::{Doing, Given, Last, Left, Newest, Seen, Shared, Speaker, View, differ};

/// How many answers lie between the threads at most; those after them wait with the main one.
const BETWEEN: NonZeroUsize = NonZeroUsize::new(16).unwrap();

/// How many bytes of a system-exclusive message one slot of their ring holds.
const BYTES: usize = 60;

/// Why a call did nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Another thread is in the half that it calls.
    Busy,
    /// The plugin is active already.
    Active,
    /// The engine cannot be prepared.
    Refused(Refusal),
    /// The state does not read: where, and why.
    State(state::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => write!(formatter, "another thread is calling it"),
            Self::Active => write!(formatter, "it is active already"),
            Self::Refused(refusal) => write!(formatter, "{refusal}"),
            Self::State(error) => write!(formatter, "the state does not read: {error}"),
        }
    }
}

impl std::error::Error for Error {}

/// What the host is to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// To ask for the values of the parameters, which are others than it was told.
    Values,
    /// To ask for the names of the programs ([`Plugin::program_name`]), which may be others than it
    /// was told.
    Programs,
    /// To know that the state has changed where no parameter tells it.
    Changed,
    /// To deactivate the plugin and to activate it again, since its settings are others than
    /// those with which it is active.
    Restart,
    /// To call the audio thread's half, a block or a flush, for which something waits.
    Process,
}

/// Where a format has a host told of what a user moves in an editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Telling {
    /// On the main thread ([`Attention::edits`]).
    Main,
    /// With the blocks and the flushes ([`Output::edited`]).
    Blocks,
}

/// What the main thread is to tell the host.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Attention {
    /// What the user has moved in an editor since the last time, where the host is told of it here:
    /// before anything else.
    pub edits: Vec<Edit>,
    /// What it is to do, each once.
    pub asks: Vec<Ask>,
    /// What there is to report, a line each.
    pub reports: Vec<String>,
}

impl Attention {
    /// Has the host asked for something.
    fn ask(&mut self, ask: Ask) {
        if !self.asks.contains(&ask) {
            self.asks.push(ask);
        }
    }
}

/// What a host sees of a plugin that no block changes: while it is active it is that of its
/// activation, and else that of the state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    /// How many parts it has, and how many operators each of them, by which its parameters are counted.
    pub extent: Extent,
    /// The channels of its output, one or two.
    pub channels: u8,
    /// How many voices sound at once at most.
    pub voices: u64,
    /// Whether each voice has an LFO of its own, whose numbers its note then modulates
    /// ([`Parameter::is_modulated_by_notes`]).
    pub lfo_per_voice: bool,
    /// Which parts have patches with a supplement, whose parameters are hidden in the others.
    pub supplements: Vec<bool>,
}

/// How the audio thread's half is after a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    /// Its output gives 0 until a message comes, and nothing that came waits for the next sample.
    pub quiet: bool,
    /// The main thread has something to do ([`Plugin::attend`]).
    pub attend: bool,
}

/// A state's values, in the place of those that sound, and its tuning; and where the audio
/// thread leaves its values from then on, in slots with as much room as these have.
#[derive(Debug)]
struct Sounding {
    values: Values,
    tuning: Option<Tuning>,
    leaves: Writer<Shown>,
    /// What the audio thread knows of the edits of this state.
    edits: Taker,
    /// The state's number.
    number: u64,
}

/// A system-exclusive message for the host, which the main thread gives the audio thread, and the
/// audio thread gives back.
#[derive(Debug)]
struct Answer {
    group: u8,
    bytes: Vec<u8>,
}

/// What the audio thread leaves of its values at the end of a block, which went on from those of
/// the state that the mailbox came with.
#[derive(Debug, Clone)]
struct Shown {
    values: Values,
    /// How many times messages changed what no parameter names ([`Processor::renewals`]).
    renewals: u64,
    /// How many messages were not sent to the main thread, for want of room.
    lost: u64,
    /// The banks from which the channels' program changes select ([`Processor::bank`]).
    banks: Banks,
    /// The number of the last edit that the values have.
    edits: u64,
}

/// The bank of each channel, by its number across MIDI 2.0's groups.
type Banks = [u16; 256];

impl Shown {
    /// A mailbox for what is left of these values, in each of whose slots there is room for all
    /// that they may become.
    fn mailbox(values: &Values) -> (Writer<Self>, Reader<Self>) {
        mailbox([(); 3].map(|()| Self {
            values: values.clone(),
            renewals: 0,
            lost: 0,
            banks: [0; 256],
            edits: 0,
        }))
    }
}

/// A piece of a system-exclusive message, on its way to the main thread.
#[derive(Debug, Clone, Copy)]
struct Piece {
    group: u8,
    /// How many bytes it holds, and whether they are the message's last.
    length: usize,
    last: bool,
    bytes: [u8; BYTES],
}

/// Keptone, as a format's plugin holds it.
#[derive(Debug)]
pub struct Plugin {
    main: Mutex<Main>,
    audio: Mutex<Option<Audio>>,
    last: Last,
}

impl Default for Plugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin {
    /// One in the state in which Keptone starts, not active, whose host is told of what a user moves in
    /// an editor on the main thread.
    #[must_use]
    pub fn new() -> Self {
        Self::telling(Telling::Main)
    }

    /// The same, whose host is told of it as the format has that.
    #[must_use]
    pub fn telling(telling: Telling) -> Self {
        let state = State::new();
        let extent = extent(state.settings());
        let desk = Desk::new(extent);
        let plugin = Self {
            main: Mutex::new(Main {
                values: Values::of(&state),
                teller: Some(Teller::new(&desk, extent)),
                desk,
                heard: 0,
                named: 0,
                telling,
                owed: Vec::new(),
                next: state.settings().clone(),
                extent,
                aside: Vec::new(),
                refused: None,
                state,
                states: 0,
                active: None,
                told: Attention::default(),
                banks: [0; 256],
                views: Vec::new(),
            }),
            audio: Mutex::new(None),
            last: Last::default(),
        };
        // A system's `Mutex` may take what it needs at its first use, which is here.
        drop(open(&plugin.audio));
        plugin
    }

    /// Prepares the engine at a host's rate, for the audio thread's half, which there is from
    /// then on: on the main thread.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`], [`Error::Active`], and [`Error::Refused`] for settings that the engine
    /// does not take, which leaves the plugin as it was.
    pub fn activate(&self, host_rate: f64) -> Result<(), Error> {
        let (Some(mut main), Some(mut audio)) = (open(&self.main), open(&self.audio)) else {
            return Err(Error::Busy);
        };
        if audio.is_some() {
            return Err(Error::Active);
        }
        let made = main.activate(host_rate);
        main.refused = made.as_ref().err().copied();
        main.leave_seen();
        *audio = Some(made.map_err(Error::Refused)?);
        Ok(())
    }

    /// Takes the values back from the audio thread's half, which there is no longer: on the main
    /// thread, once no other call is in it.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`].
    pub fn deactivate(&self) -> Result<(), Error> {
        let (Some(mut main), Some(mut audio)) = (open(&self.main), open(&self.audio)) else {
            return Err(Error::Busy);
        };
        if let Some(audio) = audio.take() {
            main.deactivate(audio);
        }
        Ok(())
    }

    /// The state as it is now, in the text of docs/STATE-FORMAT.md: on the main thread. None
    /// where another thread is in its half.
    #[must_use]
    pub fn save(&self) -> Option<String> {
        let mut main = open(&self.main)?;
        main.look();
        Some(state::write(&main.saved()))
    }

    /// Takes a state from its text, whose values sound from the next block on, and whose
    /// settings hold once the plugin is activated again where they are others: on the main
    /// thread.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`], and [`Error::State`] for a text that is no state's, which leaves the
    /// plugin as it was.
    pub fn load(&self, text: &[u8]) -> Result<(), Error> {
        self.load_before(text, |_, _| ())
    }

    /// The same, calling a function with the state's values and its number, of the states that the plugin
    /// is given, once the text has read as one, and before the audio thread can find them.
    ///
    /// # Errors
    ///
    /// As [`Plugin::load`].
    pub fn load_before(&self, text: &[u8], found: impl FnOnce(&Values, u64)) -> Result<(), Error> {
        let mut main = open(&self.main).ok_or(Error::Busy)?;
        main.load(text, found).map_err(Error::State)
    }

    /// What a function says of the values as they are now, and of the number of the state from which they
    /// went on, of those that the plugin was given: on the main thread. None where another thread is in its
    /// half.
    #[must_use]
    pub fn read<T>(&self, says: impl FnOnce(&Values, u64) -> T) -> Option<T> {
        let mut main = open(&self.main)?;
        main.look();
        Some(says(&main.values, main.states))
    }

    /// The same of the values that sound, as the last call of the audio thread's half has left them: on that
    /// thread. None where there is no half of it, or where another thread is in it.
    #[must_use]
    pub fn sounding<T>(&self, says: impl FnOnce(&Values, u64) -> T) -> Option<T> {
        let audio = open(&self.audio)?;
        let audio = audio.as_ref()?;
        Some(says(audio.processor.values(), audio.number))
    }

    /// The value of a parameter, none where nothing has it: on the main thread.
    #[must_use]
    pub fn value(&self, parameter: Parameter) -> Option<f64> {
        self.read(|values, _| values.value(parameter))?
    }

    /// Has the main thread's half show the values that messages give parameters, as a format does that
    /// gives the audio thread's half its values apart: on the main thread, and never for what sounds
    /// while the plugin is active, whose values the host sends with a block. None where another thread
    /// is in its half.
    pub fn show(&self, input: &dyn Input) -> Option<()> {
        let mut main = open(&self.main)?;
        main.look();
        main.show(input);
        Some(())
    }

    /// The value of one of the state's settings by its name: on the main thread.
    #[must_use]
    pub fn setting(&self, name: &str) -> Option<Value> {
        let number = settings::number_of(name)?;
        let mut main = open(&self.main)?;
        main.look();
        let mut live = main.live().into_iter().filter(|own| own.0 == number);
        live.next()
            .map_or_else(|| main.next.get(number), |(_, value)| Some(Value::Number(value)))
    }

    /// What a host sees of it: on the main thread.
    #[must_use]
    pub fn shape(&self) -> Option<Shape> {
        let mut main = open(&self.main)?;
        main.look();
        let active = main.active.as_ref().map(|active| (&active.settings, active.extent));
        Some(main.shape(active.unwrap_or((&main.next, main.extent))))
    }

    /// What a host will see of it once it has been activated again: that of the state, while the
    /// settings with which it is active are others ([`Ask::Restart`]). On the main thread.
    #[must_use]
    pub fn coming_shape(&self) -> Option<Shape> {
        let main = open(&self.main)?;
        Some(main.shape((&main.next, main.extent)))
    }

    /// Whether it plays by other settings than it is to once the host has activated it again
    /// ([`Ask::Restart`]): on the main thread.
    #[must_use]
    pub fn waits(&self) -> bool {
        open(&self.main).is_some_and(|main| main.waits())
    }

    /// The samples by which the output comes late (docs/MATH.md §11.1), 0 while the plugin is not
    /// active: on the main thread.
    #[must_use]
    pub fn latency(&self) -> Option<u64> {
        open(&self.main).map(|main| main.active.as_ref().map_or(0, |active| active.latency))
    }

    /// The same at a host's rate, for a host that asks before it activates the plugin: as an
    /// activation has it that there is memory for, and 0 where the settings or the rate are refused.
    #[must_use]
    pub fn latency_at(&self, host_rate: f64) -> Option<u64> {
        let main = open(&self.main)?;
        if let Some(active) = &main.active {
            return Some(active.latency);
        }
        let configuration = Configuration::new(&main.next, host_rate);
        Some(configuration.map_or(0, |configuration| Engine::latency_of(&configuration)))
    }

    /// The name of what a program change on a channel selects, by its number across MIDI 2.0's
    /// groups, in the bank that the channel has: a voice of the memory, or a performance; none where
    /// it selects nothing. On the main thread.
    #[must_use]
    pub fn program_name(&self, channel: u8, program: u8) -> Option<String> {
        let mut main = open(&self.main)?;
        main.look();
        let place = usize::from(main.banks[usize::from(channel)]) * 128 + usize::from(program);
        let Main {
            state, values, desk, ..
        } = &*main;
        values.program_name(channel, place, |place| {
            let naming = values.memory.names().get(place);
            naming.map_or_else(Name::default, |naming| named(state, desk, naming))
        })
    }

    /// How large its editor was as it was closed last.
    #[must_use]
    pub const fn last(&self) -> &Last {
        &self.last
    }

    /// What an editor sees of it, for as long as that keeps it: on the main thread. None where
    /// another thread is in its half.
    #[must_use]
    pub fn view(&self) -> Option<View> {
        let mut main = open(&self.main)?;
        main.look();
        Some(main.view())
    }

    /// Does what waits for the main thread, and says what it is to tell the host: on the main
    /// thread, after a block whose status asks for it ([`Status::attend`]), and after a load.
    pub fn attend(&self) -> Option<Attention> {
        open(&self.main).map(|mut main| main.attend())
    }

    /// Renders a block ([`Processor::process`]): on the audio thread. None where the plugin is
    /// not active, or another thread is in its half; the channels are as they were then.
    pub fn process(&self, input: &dyn Input, output: &mut dyn Output, channels: &mut [&mut [f64]]) -> Option<Status> {
        Some(open(&self.audio)?.as_mut()?.process(input, output, channels))
    }

    /// Tells it at which sample of the host's steady count its next block begins, where the host
    /// has one: the samples since its last block's end, for which it slept, go by in the engine. On
    /// the audio thread. None where there is no half of it, or where another thread is in it.
    pub fn arrive(&self, time: Option<u64>) -> Option<()> {
        open(&self.audio)?.as_mut()?.arrive(time);
        Some(())
    }

    /// Takes messages where no sample is rendered, which act at the instant at which the next block
    /// begins: on the audio thread while the plugin is active, and else on the main one, which takes
    /// the values that they set. None where another thread is in the half that it calls.
    pub fn flush(&self, input: &dyn Input) -> Option<Status> {
        self.flush_to(input, &mut Unheard)
    }

    /// The same, telling the host of what a user has moved in an editor, and of nothing else: a host
    /// that gives parameters alone in such a call knows what it has set.
    pub fn flush_to(&self, input: &dyn Input, output: &mut dyn Output) -> Option<Status> {
        if let Some(audio) = open(&self.audio)?.as_mut() {
            return Some(audio.flush(input, output));
        }
        let mut main = open(&self.main)?;
        main.look();
        main.show(input);
        main.tell(output);
        Some(Status {
            quiet: true,
            attend: false,
        })
    }

    /// Takes the audio thread's half back to where the preparation left it, but for its values
    /// ([`Processor::reset`]): on the audio thread. None where there is none, or where another
    /// thread is in it.
    pub fn reset(&self) -> Option<()> {
        let mut audio = open(&self.audio)?;
        let audio = audio.as_mut()?;
        audio.processor.reset();
        audio.gather.reset();
        // The host may count from elsewhere now.
        audio.due = None;
        Some(())
    }
}

/// The main thread's half.
#[derive(Debug)]
struct Main {
    /// The state as it was given last, whose settings, texts and names hold, and whose values
    /// were the first of those below; and how many the plugin has been given, which is its number.
    state: State,
    states: u64,
    /// The settings of the next activation: the state's, but for what a user has changed since the last one; which parameters
    /// a host sees by them; the parts that a lower count of them has taken away, which are there again with a higher one, for
    /// as long as the state stays; and why the last activation was refused.
    next: Settings,
    extent: Extent,
    aside: Vec<Part>,
    refused: Option<Refusal>,
    /// The values as the main thread has heard of them last.
    values: Values,
    /// What a user has done to them in an editor, and the number of the last edit that they have.
    desk: Arc<Desk>,
    heard: u64,
    /// The number of the last edit up to which the host has heard that names are others.
    named: u64,
    /// Where the host is told of the edits, who tells it, which is none where the audio thread's half
    /// has it, and the ends of movements that it is still owed.
    telling: Telling,
    teller: Option<Teller>,
    owed: Vec<Edit>,
    /// What it shares with the audio thread's half, while there is one.
    active: Option<Active>,
    /// What it has yet to tell the host.
    told: Attention,
    /// The channels' banks as it has heard of them last.
    banks: Banks,
    /// What it shares with the editors.
    views: Vec<Arc<Shared>>,
}

/// What a patch of a state's, or of the values that came of it, is called, where a desk has the names that the user has
/// written.
fn named(state: &State, desk: &Desk, naming: &Naming) -> Name {
    let given = |place| match place {
        Place::Part(part) => state.parts().get(part).map(|part| &part.patch.voice.name),
        Place::Memory(place) => state.memory.get(place).map(|stored| &stored.value().voice.name),
    };
    naming.name(given, |number| desk.name(number).cloned())
}

/// What the main thread's half has while the plugin is active.
#[derive(Debug)]
struct Active {
    /// The settings with which the engine was prepared, which parameters a host sees by them, and the rate.
    settings: Settings,
    extent: Extent,
    rate: f64,
    latency: u64,
    /// The states that it gives, the latest alone.
    states: Writer<Option<Box<Sounding>>>,
    /// The answers that it gives, those that wait for room, and those that come back.
    answers: Sender<Answer>,
    waiting: VecDeque<Answer>,
    returned: Receiver<Answer>,
    shown: Reader<Shown>,
    pieces: Receiver<Piece>,
    /// What the host is told of the edits on this thread.
    echoes: Sender<Echo>,
    /// Where the audio thread takes its sides of the editors' views.
    speakers: Writer<Vec<Speaker>>,
    /// The message whose pieces are coming.
    message: Vec<u8>,
    /// The counts of the values seen last.
    renewals: u64,
    lost: u64,
}

impl Active {
    /// Sends what waits, as far as there is room.
    fn send(&mut self) {
        while let Some(answer) = self.waiting.pop_front() {
            if let Err(answer) = self.answers.send(answer) {
                self.waiting.push_front(answer);
                return;
            }
        }
    }
}

impl Main {
    /// Prepares the audio thread's half, in the memory that the system says is there: a state
    /// that asks for more is refused, where the system may grant it and end the host as it is
    /// written.
    fn activate(&mut self, host_rate: f64) -> Result<Audio, Refusal> {
        room::within(available(), || self.prepare(host_rate))
    }

    /// Prepares it.
    fn prepare(&mut self, host_rate: f64) -> Result<Audio, Refusal> {
        self.hear();
        self.take_settings();
        self.settle();
        let settings = self.state.settings().clone();
        let (values, tuning) = (self.values.clone(), self.tuning(&settings));
        let processor = Processor::with_room(&settings, host_rate, values, tuning, self.desk.operators())?;
        let bytes = usize::try_from(count(&settings, "syx.report_bytes")).unwrap_or(usize::MAX);
        let slots = NonZeroUsize::new(bytes.div_ceil(BYTES)).unwrap_or(NonZeroUsize::MIN);
        // Each slot of a ring is a `Mutex` about a piece.
        room::take::<Mutex<Option<Piece>>>(slots.get()).ok_or(Refusal::Memory)?;
        let (states, given) = mailbox([None, None, None]);
        let (answers, taken) = ring(BETWEEN).ok_or(Refusal::Memory)?;
        let (returns, returned) = ring(BETWEEN).ok_or(Refusal::Memory)?;
        let (sends, pieces) = ring(slots).ok_or(Refusal::Memory)?;
        let (leaves, shown) = Shown::mailbox(processor.values());
        let (speakers, spoken) = mailbox([(); 3].map(|()| Vec::new()));
        let (echoes, told) = ring(NonZeroUsize::new(KEPT).unwrap_or(NonZeroUsize::MIN)).ok_or(Refusal::Memory)?;
        let sent = room::empty(BETWEEN.get()).ok_or(Refusal::Memory)?;
        let gather = Gather::new(bytes).ok_or(Refusal::Memory)?;
        // Nothing is refused from here on, so that whoever tells the host of the edits stays with the plugin.
        let edits = self.taker(host_rate);
        self.active = Some(Active {
            settings,
            extent: self.extent,
            rate: host_rate,
            speakers,
            latency: processor.engine().latency(),
            states,
            answers,
            waiting: VecDeque::new(),
            returned,
            shown,
            pieces,
            echoes,
            message: Vec::new(),
            renewals: 0,
            lost: 0,
        });
        Ok(Audio {
            processor,
            states: given,
            answers: taken,
            returns,
            leaves,
            sent,
            pieces: sends,
            lost: 0,
            left: [0; 4],
            gather,
            due: None,
            number: self.states,
            spoken,
            speakers: self.connect(Some(host_rate)),
            heard: 0,
            edits,
            told,
        })
    }

    /// What the audio thread is to know of the edits, from those that the values have on: with who tells
    /// the host of them, where that is done with the blocks.
    fn taker(&mut self, rate: f64) -> Taker {
        let teller = match self.telling {
            Telling::Blocks => self.teller.take(),
            Telling::Main => None,
        };
        Taker::new(&self.desk, self.heard, teller, rate)
    }

    /// Puts the edits upon the values that these do not have yet.
    fn hear(&mut self) {
        let Self {
            desk,
            heard,
            values,
            named,
            told,
            active,
            extent,
            ..
        } = self;
        let latest = desk.latest();
        desk.values(*heard, latest, |parameter, value| {
            values.edit(parameter, value);
        });
        desk.names(*heard, latest, |part, name| {
            values.call(part, name);
        });
        desk.graphs(*heard, latest, |part, graph| {
            if let Some(graph) = desk.graph(graph) {
                values.draw(part, graph);
            }
        });
        *heard = latest;
        // Of a value of which it sees the parameter the host hears as it is told of that, and of any other, of a name and of
        // a graph by this alone.
        let seen = active.as_ref().map_or(*extent, |active| active.extent);
        desk.values(*named, latest, |parameter, _| {
            if parameter.place(seen).is_none() {
                told.ask(Ask::Changed);
            }
        });
        desk.names(*named, latest, |_, _| told.ask(Ask::Changed));
        desk.graphs(*named, latest, |_, _| told.ask(Ask::Changed));
        *named = latest;
    }

    /// Tells the host of the edits, where that is done with the blocks and there are none.
    fn tell(&mut self, output: &mut dyn Output) {
        if self.telling == Telling::Blocks
            && let Some(teller) = &mut self.teller
        {
            self.owed.drain(..).for_each(|edit| output.edited(0, edit));
            teller.tell(|edit, _| output.edited(0, edit));
        }
    }

    /// Notes the edits of which the host is to be told on this thread, and lets the audio thread know
    /// first, to which it may send them back.
    fn tell_main(&mut self) {
        let Self {
            telling,
            teller,
            owed,
            told,
            active,
            ..
        } = self;
        if *telling == Telling::Main
            && let Some(teller) = teller
        {
            told.edits.append(owed);
            teller.tell(|edit, number| {
                if let (Some(echo), Some(active)) = (Echo::of(edit, number), &mut *active) {
                    // One for which there is no room comes back as the host's own word, which is a rounding away.
                    let _ = active.echoes.send(echo);
                }
                told.edits.push(edit);
            });
        }
    }

    /// What a host sees of the values that it has, with settings, and by these of their parameters.
    fn shape(&self, (settings, extent): (&Settings, Extent)) -> Shape {
        let choice = |name| settings::number_of(name).and_then(|number| settings.get(number));
        let supplements = self.values.parts.iter().take(usize::from(extent.parts()));
        Shape {
            extent,
            channels: if choice("output.channels") == Some(Value::Choice(1)) {
                1
            } else {
                2
            },
            voices: count(settings, "voice.count"),
            lfo_per_voice: choice("lfo.scope") == Some(Value::Choice(1)),
            supplements: supplements.map(|part| part.patch.supplement.is_some()).collect(),
        }
    }

    /// Reads the messages and the values that the audio thread's half left last, as it is no
    /// more, and has the host told of the edits here again.
    fn deactivate(&mut self, audio: Audio) {
        self.attend_messages();
        self.active = None;
        if let Some(mut teller) = audio.edits.into_teller() {
            if !teller.is_of(&self.desk) {
                teller.close(|edit| self.owed.push(edit));
                teller = Teller::new(&self.desk, self.extent);
            }
            self.teller = Some(teller);
        }
        self.connect(None);
        // Those of an engine that no message has reached.
        if core::mem::replace(&mut self.banks, [0; 256]) != [0; 256] {
            self.told.ask(Ask::Programs);
        }
        // The settings are the state's again, and there is whatever they say that there is.
        self.settle();
        self.leave_seen();
    }

    /// What an editor sees.
    fn left(&self) -> Left {
        let Self {
            state,
            values,
            active,
            desk,
            ..
        } = self;
        let settings = active.as_ref().map_or(&self.next, |active| &active.settings);
        let [count, operators] = sides(settings);
        // Those of a state that came meanwhile with more of them are there from the next activation on, and the audio thread
        // has no place for what would be done to them before.
        let mut parts: Vec<Part> = values.parts.iter().take(count).cloned().collect();
        for (index, part) in parts.iter_mut().enumerate() {
            if let Some(naming) = values.name(index) {
                part.patch.voice.name = named(state, desk, naming);
            }
        }
        Left {
            seen: Seen {
                state: self.states,
                gain: values.gain,
                a4_hz: values.a4_hz,
                parts,
                patches: values.patches().to_vec(),
                system: values.system,
                settings: settings.clone(),
                next: self.next.clone(),
                operators: operators.min(desk.extent().operators()),
                refused: self.refused,
            },
            desk: Arc::clone(&self.desk),
            heard: self.heard,
        }
    }

    /// Leaves it for the editors.
    fn leave_seen(&self) {
        if !self.views.is_empty() {
            let left = self.left();
            self.views.iter().for_each(|view| view.leave(&left));
        }
    }

    /// What another editor sees.
    fn view(&mut self) -> View {
        let (view, shared) = View::new(self.left());
        self.views.push(shared);
        self.reconnect();
        view
    }

    /// Forgets the editors that have gone, and gives the others the output, at so many samples a
    /// second where there is any: what the audio thread is to have of them.
    fn connect(&mut self, rate: Option<f64>) -> Vec<Speaker> {
        self.views.retain(|view| !view.is_gone());
        // Of as many operators as play, whatever the next settings say.
        let extent = self.active.as_ref().map_or(self.extent, |active| active.extent);
        let output = rate.map(|rate| (rate, extent.operators()));
        self.views.iter().filter_map(|view| view.connect(output)).collect()
    }

    /// The same while the plugin is active, for the audio thread's next block.
    fn reconnect(&mut self) {
        let speakers = self.connect(self.active.as_ref().map(|active| active.rate));
        if let Some(active) = &mut self.active {
            active.speakers.write(|slot| *slot = speakers);
        }
    }

    /// The tuning of the state's files, none where the settings ask for 12-TET.
    fn tuning(&self, settings: &Settings) -> Option<Tuning> {
        let source = settings::number_of("tuning.source").and_then(|number| settings.get(number));
        let files = &self.state.tuning;
        (source == Some(Value::Choice(1))).then(|| {
            Tuning::scala(
                files.scale.as_ref().map(ScalaFile::value),
                files.keyboard_mapping.as_ref().map(ScalaFile::value),
                self.values.a4_hz,
            )
        })
    }

    /// Takes what the other threads have left: the values, and the settings that a user has given others.
    fn look(&mut self) {
        self.look_at_the_values();
        self.take_settings();
    }

    /// Takes the values that the audio thread left last since it took the state given last, and puts the
    /// edits upon them that it had not taken yet.
    fn look_at_the_values(&mut self) {
        let before = self.heard;
        let Self {
            active,
            values,
            banks,
            heard,
            desk,
            ..
        } = self;
        let (performed, programs) = (values.performed(), values.programs());
        let seen = active.as_mut().and_then(|active| {
            active.shown.read(|shown| {
                for ((part, own), next) in values.patches().iter().enumerate().zip(shown.values.patches()) {
                    if own != next {
                        desk.steps().renew(part, *next);
                    }
                }
                values.set_from(&shown.values);
                *heard = shown.edits;
                let banked = core::mem::replace(banks, shown.banks) != shown.banks;
                (shown.renewals, shown.lost, banked || values.programs() != programs)
            })
        });
        self.hear();
        let Some(active) = &mut self.active else {
            if self.heard != before {
                self.leave_seen();
            }
            return;
        };
        let Some((renewals, lost, renamed)) = seen else {
            if self.heard != before {
                self.leave_seen();
            }
            return;
        };
        if renewals != active.renewals {
            active.renewals = renewals;
            self.told.ask(Ask::Values);
            self.told.ask(Ask::Changed);
        }
        if renamed {
            self.told.ask(Ask::Programs);
        }
        if lost != active.lost {
            self.told.reports.push(format!(
                "{} system-exclusive messages passed by unread: more than `syx.report_bytes` came at once",
                lost.wrapping_sub(active.lost)
            ));
            active.lost = lost;
        }
        if self.values.performed() != performed {
            self.report_performance();
        }
        self.leave_seen();
    }

    /// Reports what the parts have not of the performance that they were given last
    /// (docs/DESIGN.md §11.7): the parts of it beyond theirs, and the voices that the memory did
    /// not hold.
    fn report_performance(&mut self) {
        let Self { values, told, .. } = self;
        let Some(&Performed { performance, place }) = values.performance() else {
            return;
        };
        let arrangement = Arrangement::new(performance, place, values.setup);
        let given = |parts| arrangement.given(parts);
        let sounding = |parts| given(parts).iter().flatten().filter(|given| given.on).count();
        let parts = values.parts.len();
        let beyond = sounding(MOST).saturating_sub(sounding(parts));
        if beyond > 0 {
            told.reports.push(format!(
                "a performance has more parts than `part.count` gives: {beyond} of them do not sound"
            ));
        }
        for (number, (part, given)) in values.parts.iter().zip(given(parts)).enumerate() {
            if let Some(given) = given.filter(|given| given.on && part.program.is_none()) {
                told.reports.push(format!(
                    "a performance has voice {} for part {}, which keeps its own, as the memory holds none there",
                    given.voice + 1,
                    number + 1
                ));
            }
        }
    }

    /// The state with the values, the names and the settings that it has now.
    fn saved(&self) -> State {
        let mut saved = self.now();
        // Those that a user has changed since the last activation, but for the two that have parameters.
        if differ(&self.next, saved.settings()) {
            let mut settings = self.next.clone();
            for (number, value) in self.live() {
                settings.set(number, Value::Number(value));
            }
            give(&mut saved, &settings, &mut self.aside.clone());
        }
        saved
    }

    /// The two settings that have parameters, by their numbers, with what those are now.
    const fn live(&self) -> [(u16, f64); 2] {
        [
            (settings::OUTPUT_GAIN, self.values.gain),
            (settings::A4_HZ, self.values.a4_hz),
        ]
    }

    /// The state with the values and the names that it has now, and the settings that it had.
    fn now(&self) -> State {
        let Self {
            state, values, desk, ..
        } = self;
        let mut saved = state.clone();
        for (number, value) in self.live() {
            saved.set_setting(number, Value::Number(value));
        }
        saved.system = values.system;
        for (index, part) in values.parts.iter().enumerate() {
            let (Some(naming), Some(held)) = (values.name(index), saved.parts_mut().get_mut(index)) else {
                continue;
            };
            held.set_from(part);
            held.patch.voice.name = named(state, desk, naming);
            if naming.from() != Some(Place::Part(index)) {
                // Another patch, to which nothing belongs that a later version read with the
                // one before it.
                let patch = held.patch.clone();
                saved.set_patch(index, patch);
            }
        }
        if values.memory.changes() > 0 {
            for (place, (patch, naming)) in values.memory.voices().iter().zip(values.memory.names()).enumerate() {
                let mut patch = patch.clone();
                patch.voice.name = named(state, desk, naming);
                match saved.memory.get_mut(place) {
                    Some(stored) if *stored.value() == patch => {}
                    Some(stored) => *stored = Stored::new(patch),
                    None => saved.memory.push(Stored::new(patch)),
                }
            }
        }
        for (place, &performance) in values.performances.held().iter().enumerate() {
            match saved.performances.get_mut(place) {
                Some(stored) if *stored.value() == performance => {}
                Some(stored) => *stored = Stored::new(performance),
                None => saved.performances.push(Stored::new(performance)),
            }
        }
        if saved.performance.as_ref().map(Stored::value) != values.performance() {
            saved.performance = values.performance().copied().map(Stored::new);
        }
        if saved.setup.as_ref().map(Stored::value) != values.setup.as_ref() {
            saved.setup = values.setup.map(Stored::new);
        }
        saved
    }

    /// Takes the values that messages give parameters, those that a user has given one last as they were
    /// before the host was told of them.
    fn show(&mut self, input: &dyn Input) {
        for place in 0..input.count() {
            let Some(message) = input.message(place).1 else {
                continue;
            };
            match (message.given(), self.desk.returned(&message)) {
                (Some(parameter), Some(value)) => self.values.edit(parameter, value),
                _ => self.values.take(&message),
            };
        }
        self.leave_seen();
    }

    /// Takes a state from its text, and calls a function with its values before the audio thread can
    /// find them.
    fn load(&mut self, text: &[u8], found: impl FnOnce(&Values, u64)) -> Result<(), state::Error> {
        let depth = usize::try_from(count(self.state.settings(), "json.max_depth")).unwrap_or(usize::MAX);
        let (state, findings) = state::read(text, depth)?;
        self.told
            .reports
            .extend(findings.iter().map(|Finding::Digest { place, .. }| {
                let whose = match place {
                    Place::Part(part) => format!("part {}", part + 1),
                    Place::Memory(place) => format!("voice {} of the memory", place + 1),
                };
                format!("the state gives the patch of {whose} a digest that is not that of its values")
            }));
        self.values = Values::of(&state);
        self.next = state.settings().clone();
        self.extent = extent(&self.next);
        self.aside.clear();
        self.state = state;
        self.states = self.states.wrapping_add(1);
        // What a user does from here on is done to this state, and what is under way has ended.
        self.desk = Desk::new(self.extent);
        (self.heard, self.named) = (0, 0);
        if let Some(mut teller) = self.teller.take() {
            teller.close(|edit| self.owed.push(edit));
        }
        let seen = self.active.as_ref().map_or(self.extent, |active| active.extent);
        self.teller = Some(Teller::new(&self.desk, seen));
        self.told.ask(Ask::Values);
        self.told.ask(Ask::Programs);
        self.leave_seen();
        found(&self.values, self.states);
        self.give_state();
        Ok(())
    }

    /// Gives the audio thread the state's values, where there is one, in the place of any that
    /// still wait.
    fn give_state(&mut self) {
        let Some(active) = &self.active else {
            self.ask_again();
            return;
        };
        let tuning = self.tuning(&active.settings);
        let [parts, operators] = sides(&active.settings);
        let mut values = self.values.clone();
        values.resize(parts);
        let Some(values) = room::within(available(), || values.confined(operators)) else {
            // The next activation says so.
            self.told.ask(Ask::Restart);
            return;
        };
        let Some(active) = &mut self.active else {
            return;
        };
        let (leaves, shown) = Shown::mailbox(&values);
        active.shown = shown;
        let rate = active.rate;
        let state = Box::new(Sounding {
            values,
            tuning,
            leaves,
            edits: self.taker(rate),
            number: self.states,
        });
        let Some(active) = &mut self.active else {
            return;
        };
        // What lay there, a state that none took or the values that one replaced, is freed here.
        active.states.write(|slot| *slot = Some(state));
        self.told.ask(Ask::Process);
        self.ask_again();
    }

    /// Has the host activate the plugin again where there are other settings for that, or where it could not before.
    fn ask_again(&mut self) {
        if self.waits() || self.refused.is_some() {
            self.told.ask(Ask::Restart);
        }
    }

    /// Whether it is active with other settings than the next activation has.
    fn waits(&self) -> bool {
        let active = self.active.as_ref();
        active.is_some_and(|active| differ(&active.settings, &self.next))
    }

    /// Takes the settings that a user has given values in the editors, but for those of a state that another has replaced
    /// meanwhile.
    fn take_settings(&mut self) {
        let given: Vec<Given> = self.views.iter().flat_map(|view| view.given()).collect();
        if given.is_empty() {
            return;
        }
        let before = self.next.clone();
        for Given { number, value, .. } in given.into_iter().filter(|own| own.state == self.states) {
            self.next.set(number, value);
        }
        if self.next == before {
            return;
        }
        let given = self.next.clone();
        self.extent = extent(&self.next);
        if self.active.is_none() {
            self.settle();
        }
        self.told.ask(Ask::Changed);
        self.ask_again();
        self.leave_seen();
        if self.next != given {
            self.views.iter().for_each(|view| view.leave_again());
        }
    }

    /// Has the state go by the settings of the next activation, while there is no audio thread's half: with as many parts as
    /// they say, of which those that were taken away before come back, and so many operators in each. As many as before where
    /// there is no memory for them.
    fn settle(&mut self) {
        let before = self.state.parts().len();
        // As they are by now, and not as the state came.
        let asked = sides(&self.next);
        let [left, operators] = asked;
        let going = (left < before).then(|| self.now().parts().iter().skip(left).cloned().collect::<Vec<Part>>());
        self.next = give(&mut self.state, &self.next, &mut self.aside);
        self.aside.splice(0..0, going.into_iter().flatten());
        self.extent = extent(&self.next);
        if sides(&self.next) != asked {
            let report = format!("there is no memory for {left} parts of {operators} operators each");
            self.told.reports.push(report);
        }
        let parts = self.state.parts();
        if parts.len() == before && self.desk.extent().has(self.extent) {
            // There is a cell for each already, of which the host may see others from now on.
            if let Some(teller) = &mut self.teller {
                teller.see(self.extent);
            }
            return;
        }
        let count = parts.len();
        self.values.resize(count);
        for (own, part) in self.values.parts.iter_mut().zip(parts).skip(before) {
            own.clone_from(part);
        }
        // What is under way ends, and what has been done stays.
        self.desk = self.desk.resized(self.extent);
        (self.heard, self.named) = (0, 0);
        if let Some(mut teller) = self.teller.take() {
            teller.close(|edit| self.owed.push(edit));
        }
        self.teller = Some(Teller::new(&self.desk, self.extent));
        self.told.ask(Ask::Values);
        self.told.ask(Ask::Programs);
    }

    /// Does what waits, and gives what is to be told.
    fn attend(&mut self) -> Attention {
        if let Some(active) = &mut self.active {
            // What comes back is freed here.
            while active.returned.receive().is_some() {}
            active.send();
        }
        if self.views.iter().any(|view| view.is_gone()) {
            self.reconnect();
        }
        self.views.iter().for_each(|view| view.call());
        self.attend_messages();
        self.look();
        self.tell_main();
        core::mem::take(&mut self.told)
    }

    /// Reads the messages that came: those that ask for something are answered, and what the
    /// reader finds in the others is reported.
    fn attend_messages(&mut self) {
        self.look();
        loop {
            let Some(active) = &mut self.active else {
                return;
            };
            let Some(piece) = active.pieces.receive() else {
                return;
            };
            active.message.extend(piece.bytes.iter().take(piece.length));
            if !piece.last {
                continue;
            }
            let message = core::mem::take(&mut active.message);
            let reports = &mut self.told.reports;
            match syx::decode(&message, options(&active.settings)) {
                Ok(Sysex::Request(request)) => self.answer(piece.group, &request),
                Ok(Sysex::Dump(dump)) => {
                    let findings = dump.findings.iter();
                    reports.extend(findings.map(|finding| format!("a dump that came: {finding}")));
                    let refused = refused(&message, options(&active.settings), &self.values);
                    reports.extend(refused.map(|why| format!("a dump that came was not taken: {why}")));
                }
                Ok(Sysex::Change(change)) => {
                    let finding = change.finding;
                    reports.extend(finding.map(|finding| format!("a parameter change that came: {finding}")));
                }
                Err(error @ (syx::Error::Length | syx::Error::Refused(_))) => {
                    reports.push(format!("a system-exclusive message that came: {error}"));
                }
                // Another maker's, or none that Keptone reads.
                Err(_) => {}
            }
        }
    }

    /// Gives the audio thread the answer to a dump request that came to a group, from the values
    /// that it had left when it sent the request, or later ones.
    fn answer(&mut self, group: u8, request: &Request) {
        self.look();
        let answer = answer(request, group, &self.saved(), &self.values);
        if let (Some((bytes, lost)), Some(active)) = (answer, &mut self.active) {
            self.told.reports.extend(lost);
            active.waiting.push_back(Answer { group, bytes });
            active.send();
            self.told.ask(Ask::Process);
        }
    }
}

/// A host that hears nothing of what the processor says.
struct Unheard;

impl Output for Unheard {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, _: Parameter, _: f64) {}

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, _: u32, _: u8, _: &[u8]) {}
}

/// The audio thread's half.
#[derive(Debug)]
struct Audio {
    processor: Processor,
    states: Reader<Option<Box<Sounding>>>,
    answers: Receiver<Answer>,
    returns: Sender<Answer>,
    /// The answers that the host was given with the last block, whose bytes it may read until the
    /// next.
    sent: Vec<Answer>,
    leaves: Writer<Shown>,
    pieces: Sender<Piece>,
    /// How many messages were lost.
    lost: u64,
    /// The processor's counts of changes, of renewals and of other banks, and the messages lost, at
    /// the values left last.
    left: [u64; 4],
    /// The system-exclusive messages that come in packets, whose pieces go to the main thread
    /// once the last has come.
    gather: Gather,
    /// The sample of the host's steady count at which its next block begins where it lets the plugin
    /// sleep for none, if it has such a count.
    due: Option<u64>,
    /// The number of the state from which its values went on.
    number: u64,
    /// Where it takes its sides of the editors' views, and those that it has.
    spoken: Reader<Vec<Speaker>>,
    speakers: Vec<Speaker>,
    /// The samples since the plugin was activated.
    heard: u64,
    /// What it knows of the edits, and what the main thread has told the host of them.
    edits: Taker,
    told: Receiver<Echo>,
}

impl Audio {
    /// Renders a block, whose first sample takes what the main thread gave.
    fn process(&mut self, input: &dyn Input, output: &mut dyn Output, channels: &mut [&mut [f64]]) -> Status {
        self.take(output);
        let returned = self.answer(output);
        self.hear(input, output);
        self.processor.process(&self.edits.with(input), output, channels);
        let samples = channels.iter().map(|channel| channel.len()).min().unwrap_or(0);
        let samples = u64::try_from(samples).unwrap_or(u64::MAX);
        let told = self.speak(channels, samples);
        self.due = self.due.map(|due| due.saturating_add(samples));
        self.heard = self.heard.saturating_add(samples);
        self.finish(input, returned || told)
    }

    /// Sends the editors the block of so many samples: whether one of them is to be told of it.
    fn speak(&mut self, channels: &[&mut [f64]], samples: u64) -> bool {
        let Self {
            processor,
            spoken,
            speakers,
            heard,
            ..
        } = self;
        spoken.read(|given| core::mem::swap(given, speakers));
        if speakers.is_empty() {
            return false;
        }
        let engine = processor.engine();
        let newest = engine.newest().map(|newest| {
            // The engine counts from its last reset on, and has rendered the block.
            let sounds = heard.saturating_add(samples).saturating_add(engine.latency());
            let place = |sample: u64| sounds.saturating_sub(engine.sample().saturating_sub(sample));
            for speaker in speakers.iter_mut() {
                speaker.tell(|operators, is_loudest| {
                    engine.work(newest.part, newest.slot, operators);
                    if is_loudest {
                        engine.raise_gains(newest.part, operators);
                    }
                });
            }
            let doing = Doing {
                part: newest.part,
                until: newest.until.map(place),
                pitch: newest.pitch_envelope,
            };
            let newest = Newest {
                frequency: exp2(newest.pitch),
                from: place(newest.since),
            };
            (newest, doing)
        });
        let (voices, last) = (engine.sounding(), processor.quiet());
        let mut told = false;
        for speaker in speakers {
            told |= speaker.send(*heard, channels, (newest, voices), last);
        }
        told
    }

    /// Takes the sample of the host's steady count at which the next block begins, where there is
    /// one, and lets the samples that it left out go by.
    fn arrive(&mut self, time: Option<u64>) {
        if let (Some(time), Some(due)) = (time, self.due) {
            let slept = time.saturating_sub(due);
            self.processor.pass(slept);
            self.heard = self.heard.saturating_add(slept);
        }
        self.due = time;
    }

    /// Takes messages where no sample is rendered, after a state that the main thread gave, and tells the
    /// host of the edits alone.
    fn flush(&mut self, input: &dyn Input, output: &mut dyn Output) -> Status {
        self.take(output);
        self.hear(input, output);
        self.processor.process(&self.edits.with(input), &mut Unheard, &mut []);
        self.finish(input, false)
    }

    /// Takes the state that the main thread gave last, whatever else waits, so that what comes
    /// with the same call changes its values and not those before them. The user's movements on the one
    /// before it have ended.
    fn take(&mut self, output: &mut dyn Output) {
        let Self {
            processor,
            states,
            leaves,
            edits,
            number,
            ..
        } = self;
        states.read(|state| {
            if let Some(state) = state
                && processor.exchange(&mut state.values, state.tuning.take())
            {
                core::mem::swap(leaves, &mut state.leaves);
                edits.close(|edit| output.edited(0, edit));
                core::mem::swap(edits, &mut state.edits);
                *number = state.number;
            }
        });
    }

    /// Takes the edits that act at the first sample of what comes, tells the host of them where that is
    /// done here, and finds those among the host's messages that come back.
    fn hear(&mut self, input: &dyn Input, output: &mut dyn Output) {
        while let Some(echo) = self.told.receive() {
            self.edits.keep(echo, self.heard);
        }
        self.edits.take(input, self.heard, |edit| output.edited(0, edit));
    }

    /// Gives back the answers that the host was given with the last block, and sends it those that wait,
    /// as far as there is room. Whether something goes back.
    fn answer(&mut self, output: &mut dyn Output) -> bool {
        let mut returned = false;
        while self.returns.room() > 0
            && let Some(answer) = self.sent.pop()
        {
            // There is room for it.
            returned = self.returns.send(answer).is_ok();
        }
        while self.sent.len() < self.sent.capacity()
            && let Some(answer) = self.answers.receive()
        {
            output.sysex(0, answer.group, &answer.bytes);
            self.sent.push(answer);
        }
        returned
    }

    /// Leaves the values, and then sends the block's system-exclusive messages, so that who
    /// reads one finds the values of its block.
    fn finish(&mut self, input: &dyn Input, returned: bool) -> Status {
        let mut attend = self.leave() || returned;
        // It is put back as it was, whose memory it holds.
        let mut gather = core::mem::take(&mut self.gather);
        for place in 0..input.count() {
            let whole = match input.message(place).1 {
                Some(Message::Sysex { group, bytes }) => gather.whole(group, bytes).map(|bytes| (group, bytes)),
                Some(Message::Packet(packet)) => gather.take(packet),
                _ => None,
            };
            if let Some((group, bytes)) = whole {
                self.send(group, bytes);
                attend = true;
            }
        }
        self.gather = gather;
        // Where one was lost, the values left say so.
        self.leave();
        Status {
            quiet: self.processor.quiet(),
            attend,
        }
    }

    /// Leaves the values for the main thread where they have changed since the last left, and
    /// says whether the main thread has to tell the host of it, or an editor.
    fn leave(&mut self) -> bool {
        let lost = self.lost.wrapping_add(self.gather.lost());
        let processor = &self.processor;
        let left = [processor.changes(), processor.renewals(), lost, processor.banked()];
        let before = core::mem::replace(&mut self.left, left);
        if left == before {
            return false;
        }
        let edits = self.edits.taken();
        self.leaves.write(|shown| {
            shown.values.set_from(processor.values());
            shown.edits = edits;
            [_, shown.renewals, shown.lost, _] = left;
            for (channel, held) in (0..=u8::MAX).zip(&mut shown.banks) {
                *held = u16::try_from(processor.bank(channel)).unwrap_or(u16::MAX);
            }
        });
        left[1..] != before[1..] || !self.speakers.is_empty()
    }

    /// Sends a system-exclusive message to the main thread, or counts it as lost where there is
    /// no room for the whole of it.
    fn send(&mut self, group: u8, message: &[u8]) {
        if message.len().div_ceil(BYTES) > self.pieces.room() {
            self.lost = self.lost.wrapping_add(1);
            return;
        }
        let mut chunks = message.chunks(BYTES).peekable();
        while let Some(chunk) = chunks.next() {
            let mut bytes = [0; BYTES];
            bytes[..chunk.len()].copy_from_slice(chunk);
            // There is room for it.
            let _ = self.pieces.send(Piece {
                group,
                length: chunk.len(),
                last: chunks.peek().is_none(),
                bytes,
            });
        }
    }
}

/// The value of a setting that is a count.
fn count(settings: &Settings, name: &str) -> u64 {
    match settings::number_of(name).and_then(|number| settings.get(number)) {
        Some(Value::Integer(count)) => count,
        _ => 0,
    }
}

/// How many parts settings have, and how many operators play each.
fn sides(settings: &Settings) -> [usize; 2] {
    [settings::PART_COUNT, settings::OPERATORS].map(|number| match settings.get(number) {
        Some(Value::Integer(count)) => usize::try_from(count).unwrap_or(usize::MAX),
        _ => 0,
    })
}

/// The bytes that so many parts of so many operators take while the plugin is active, none where they are more than there can
/// be.
fn bytes([parts, operators]: [usize; 2]) -> Option<usize> {
    /// How many copies of a part there are, of its values and of what the editors see.
    const COPIES: usize = 16;
    /// What the editors, the host and the formats have beside a parameter's value.
    const BESIDE: usize = 256;
    let part = size_of::<Part>()
        .checked_add(Patch::bytes(operators)?)?
        .checked_mul(COPIES)?;
    let parameters = Extent::new(parts, operators).of_a_part() * BESIDE;
    parts.checked_mul(part.checked_add(parameters)?)
}

/// Whether memory can be had for more: the system may grant more than there is, and end the host as it is written.
fn has_room(more: usize) -> bool {
    room::within(available(), || room::take::<u8>(more)).is_some()
}

/// The parameters that a host sees by settings: of a voice's six operators alone where no memory can be had for all that there
/// are, by which the plugin cannot be activated either.
fn extent(settings: &Settings) -> Extent {
    let [parts, operators] = sides(settings);
    let fits = bytes([parts, operators]).is_some_and(has_room);
    Extent::new(parts, if fits { operators } else { 0 })
}

/// Gives a state other settings, and what those come to: all of them, but for a count of more parts or of more operators than
/// memory can be had for. The first of the parts that it has not had before are those that lie aside.
fn give(state: &mut State, next: &Settings, aside: &mut Vec<Part>) -> Settings {
    let before = state.parts().len();
    let now = bytes(sides(state.settings())).unwrap_or(usize::MAX);
    let fits = bytes(sides(next)).is_some_and(|bytes| has_room(bytes.saturating_sub(now)));
    for number in (0..settings::SPECS.len()).filter_map(|number| u16::try_from(number).ok()) {
        if let Some(value) = next.get(number)
            && (fits || ![settings::PART_COUNT, settings::OPERATORS].contains(&number))
        {
            state.set_setting(number, value);
        }
    }
    let there = aside.len().min(state.parts().len().saturating_sub(before));
    let back = aside.drain(..there);
    for (part, own) in state.parts_mut().iter_mut().skip(before).zip(back) {
        *part = own;
    }
    state.settings().clone()
}
