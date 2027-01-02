// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What an editor sees of a plugin and does to it (docs/DESIGN.md §5): the values, which the main
//! thread leaves for it whenever they have become others, with the edits that the user has made
//! since upon them; and the output, whose samples the audio thread sends it with their places in the
//! signal.
//!
//! A [`View`] is the editor's, on whatever thread draws it. The audio thread copies what it has
//! rendered into a ring that is there already, and does nothing at all while there is no editor;
//! what finds no room, as the editor has not taken the samples before it, is not sent. The main
//! thread waits for the editor no longer than a copy of the values takes.

use core::num::NonZeroUsize;
use core::sync::atomic::{AtomicBool, Ordering, fence};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use keptone_engine::configuration::Refusal;
use keptone_engine::voice::Working;
use keptone_model::graph::UserGraph;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::system::System;
use keptone_model::voice::Name;
use keptone_rt::{Reader, Receiver, Sender, Writer, mailbox, ring};

use crate::edits::{Desk, Edit};
use crate::parameters::Parameter;
use crate::steps::{Change, Kept, Origin, Step};
use crate::values::{put, value};

/// The most samples of each channel that one piece of the output holds.
pub const SAMPLES: usize = 64;

/// For how long an editor may take nothing before the audio thread finds no room, in seconds.
const ROOM: f64 = 0.25;

/// The values that an editor shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// The number of the state from which they went on, of those that the plugin was given: another
    /// one where it has been given another since.
    pub state: u64,
    /// `output.gain` (docs/MATH.md §14).
    pub gain: f64,
    /// `tuning.a4_hz` (MATH §2.1).
    pub a4_hz: f64,
    /// The parts that play by the settings in force, each with its patch called what it is called now.
    pub parts: Vec<Part>,
    /// How many patches messages have given each part since the state.
    pub patches: Vec<u64>,
    /// The system set-up.
    pub system: System,
    /// The settings by which the plugin plays: those with which it was activated, or while it is not active
    /// the next ones.
    pub settings: Settings,
    /// Those by which it plays from its next activation on: the state's, with what a user has changed of them.
    pub next: Settings,
    /// How many operators of each part there are to see: those that play by the settings in force, as far as they have
    /// parameters.
    pub operators: usize,
    /// Why the host's last activation was refused, if it was.
    pub refused: Option<Refusal>,
}

impl Seen {
    /// Where the value of a parameter belongs.
    #[must_use]
    pub fn origin(&self, parameter: Parameter) -> Origin {
        match parameter {
            Parameter::Part(part, _) => self.origin_of(usize::from(part)),
            _ => Origin {
                state: self.state,
                patch: 0,
            },
        }
    }

    /// Where a part's patch belongs.
    #[must_use]
    pub fn origin_of(&self, part: usize) -> Origin {
        Origin {
            state: self.state,
            patch: self.patches.get(part).copied().unwrap_or(0),
        }
    }

    /// Whether there are settings for which the plugin has to be activated again.
    #[must_use]
    pub fn waits(&self) -> bool {
        differ(&self.settings, &self.next)
    }

    /// The value of a parameter, none where nothing has it.
    #[must_use]
    pub fn value(&self, parameter: Parameter) -> Option<f64> {
        value([self.gain, self.a4_hz], &self.system, &self.parts, parameter)
    }

    /// Gives a parameter another one.
    fn edit(&mut self, parameter: Parameter, value: f64) {
        if parameter.is_taken(value) {
            let numbers = [&mut self.gain, &mut self.a4_hz];
            put(numbers, &mut self.system, &mut self.parts, parameter, value);
        }
    }

    /// Has a part's patch be called by a name.
    fn call(&mut self, part: usize, name: Option<&Name>) {
        if let Some((part, name)) = self.parts.get_mut(part).zip(name) {
            part.patch.voice.name.clone_from(name);
        }
    }

    /// Has it have a graph that a user has drawn.
    fn draw(&mut self, part: usize, graph: Option<&UserGraph>) {
        if let Some((part, graph)) = self.parts.get_mut(part).zip(graph) {
            part.patch.user_graph.redraw(graph);
        }
    }

    /// The first part that is on, or the first of all where none is.
    #[must_use]
    pub fn first(&self) -> usize {
        self.parts.iter().position(|part| part.on).unwrap_or(0)
    }
}

/// Whether two settings differ in one that an activation fixes: in any but the two that have
/// parameters of the host's (docs/DESIGN.md §7.4).
pub(crate) fn differ(one: &Settings, other: &Settings) -> bool {
    let live = [settings::OUTPUT_GAIN, settings::A4_HZ];
    (0..settings::SPECS.len())
        .filter_map(|number| u16::try_from(number).ok())
        .any(|number| !live.contains(&number) && one.get(number) != other.get(number))
}

/// A setting that a user has given a value in an editor, of the state of a number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Given {
    pub state: u64,
    pub number: u16,
    pub value: Value,
}

/// The values as the main thread leaves them.
#[derive(Debug, Clone)]
pub(crate) struct Left {
    pub seen: Seen,
    /// What the user has done to them, and the number of the last edit that they have.
    pub desk: Arc<Desk>,
    pub heard: u64,
}

/// The note that started last of those that sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Newest {
    /// Its frequency in hertz.
    pub frequency: f64,
    /// The place in the signal from which the output has it.
    pub from: u64,
}

/// What that note does, beside what its operators do ([`View::hear_operators`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Doing {
    /// The part that plays it.
    pub part: usize,
    /// The place in the signal from which the output has it let go, none while it is held.
    pub until: Option<u64>,
    /// Its pitch envelope's level in octaves.
    pub pitch: f64,
}

/// A piece of the output.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    /// The place in the signal of its first sample, in samples since the plugin was activated,
    /// those for which the host let it sleep among them.
    pub from: u64,
    /// How many samples it has.
    pub count: usize,
    /// Those of both channels, the same of the only one where there is one.
    pub samples: [[f64; SAMPLES]; 2],
    /// The note that started last of those that sound, as its block ended.
    pub newest: Option<Newest>,
    /// What it did by then.
    pub doing: Option<Doing>,
    /// How many voices sounded by then, in all of the parts.
    pub voices: usize,
    /// Whether the output gives 0 after it, up to the next piece.
    pub last: bool,
}

impl Heard {
    const EMPTY: Self = Self {
        from: 0,
        count: 0,
        samples: [[0.0; SAMPLES]; 2],
        newest: None,
        doing: None,
        voices: 0,
        last: false,
    };

    /// The place in the signal after its last sample.
    #[must_use]
    pub fn end(&self) -> u64 {
        self.from.saturating_add(u64::try_from(self.count).unwrap_or(u64::MAX))
    }
}

/// What has an editor look at what there is.
struct Wake(Box<dyn Fn() + Send>);

impl core::fmt::Debug for Wake {
    fn fmt(&self, to: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        to.write_str("Wake")
    }
}

/// Where an editor hears the output.
#[derive(Debug)]
struct Ear {
    pieces: Receiver<Heard>,
    /// What each operator of the newest note did as the last block ended.
    operators: Reader<Vec<Working>>,
    /// The output's samples a second.
    rate: f64,
}

/// What the two threads and the editor share.
#[derive(Debug)]
pub(crate) struct Shared {
    /// The values, and how many times they have been left.
    left: Mutex<(u64, Left)>,
    /// How the editor is woken, once it has said so.
    wake: Mutex<Option<Wake>>,
    /// Where the output comes, while the plugin is active.
    output: Mutex<Option<Ear>>,
    /// The settings that the user has given values, for the main thread, the last one last.
    given: Mutex<Vec<Given>>,
    /// Whether the editor asks for the loudest of the notes, beside the newest.
    asks_for_the_loudest: AtomicBool,
    /// Whether the editor looks at nothing until it is told that there is something new.
    asleep: AtomicBool,
    /// Whether the editor has gone.
    gone: AtomicBool,
}

impl Shared {
    /// Whether the editor has gone, and has left nothing that has not been taken yet.
    pub(crate) fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed) && locked(&self.given).is_empty()
    }

    /// The settings that the user has given values since the last call.
    pub(crate) fn given(&self) -> Vec<Given> {
        core::mem::take(&mut *locked(&self.given))
    }

    /// Leaves the values as they are, and wakes the editor where they have become others: on the main
    /// thread.
    pub(crate) fn leave(&self, left: &Left) {
        let mut held = locked(&self.left);
        let (count, before) = &mut *held;
        // Where they are the same the editor needs nothing, as it has the edits that the values have; but what is done to
        // them goes by the cells that there are now.
        if before.seen == left.seen && Arc::ptr_eq(&before.desk, &left.desk) {
            return;
        }
        before.clone_from(left);
        *count = count.wrapping_add(1);
        drop(held);
        self.wake();
    }

    /// Has the editor look at the values once more, though they are as they were, since it has others: on the main thread.
    pub(crate) fn leave_again(&self) {
        let mut held = locked(&self.left);
        held.0 = held.0.wrapping_add(1);
        drop(held);
        self.wake();
    }

    /// Wakes an editor that sleeps while there is something to hear: on the main thread.
    pub(crate) fn call(&self) {
        let is_asleep = self.asleep.load(Ordering::Relaxed);
        if is_asleep && locked(&self.output).as_ref().is_some_and(|ear| !ear.pieces.is_empty()) {
            self.wake();
        }
    }

    fn wake(&self) {
        if let Some(Wake(wake)) = &*locked(&self.wake) {
            wake();
        }
    }

    /// Gives the editor the output of another activation, at so many samples a second and of notes of so many operators, or
    /// none: on the main thread. What the audio thread is to have of it, unless there is no memory for it.
    pub(crate) fn connect(self: &Arc<Self>, output: Option<(f64, usize)>) -> Option<Speaker> {
        let made = output.and_then(|(rate, operators)| {
            let pieces = usize::try_from(whole(rate * ROOM)).ok()?.div_ceil(SAMPLES);
            let (sends, pieces) = ring(NonZeroUsize::new(pieces)?)?;
            let (tells, operators) = mailbox([(); 3].map(|()| vec![Working::SILENT; operators]));
            let speaker = Speaker {
                shared: Arc::clone(self),
                sends,
                tells,
                piece: Heard::EMPTY,
                silent: false,
            };
            let ear = Ear {
                pieces,
                operators,
                rate,
            };
            Some((ear, speaker))
        });
        let (ear, speaker) = made.unzip();
        *locked(&self.output) = ear;
        speaker
    }
}

/// The audio thread's side.
#[derive(Debug)]
pub(crate) struct Speaker {
    shared: Arc<Shared>,
    sends: Sender<Heard>,
    tells: Writer<Vec<Working>>,
    /// The piece that is being filled, which goes once it is full or the output ends.
    piece: Heard,
    /// Whether the last piece said that the output gives 0 after it.
    silent: bool,
}

impl Speaker {
    /// Tells the editor what each operator of the newest note does as a block ends, before it is sent that: by a function that
    /// writes it, which is told whether the gains are to be those of the loudest of the notes.
    pub(crate) fn tell(&mut self, write: impl FnOnce(&mut [Working], bool)) {
        let is_loudest = self.shared.asks_for_the_loudest.load(Ordering::Relaxed);
        self.tells.write(|operators| write(operators, is_loudest));
    }

    /// Sends the editor a block of the output, whose first sample has a place in the signal, and
    /// after which the output gives 0 where it says so. Of a block that has more samples than there
    /// is room for the last ones. Whether the editor is to be told that there is something to hear.
    pub(crate) fn send(
        &mut self,
        from: u64,
        channels: &[&mut [f64]],
        (newest, voices): (Option<(Newest, Doing)>, usize),
        last: bool,
    ) -> bool {
        let count = channels.iter().map(|channel| channel.len()).min().unwrap_or(0);
        if count == 0 || last && self.silent {
            return false;
        }
        let place = |at: usize| from.saturating_add(u64::try_from(at).unwrap_or(u64::MAX));
        let mut sent = false;
        // Samples for which the plugin slept lie between.
        if self.piece.end() != from {
            sent |= self.give();
        }
        let mut at = count.saturating_sub(self.sends.room().saturating_mul(SAMPLES));
        if at > 0 {
            self.piece.count = 0;
        }
        (self.piece.newest, self.piece.doing) = newest.unzip();
        self.piece.voices = voices;
        let mut ended = false;
        while at < count {
            let there = self.piece.count;
            if there == 0 {
                self.piece.from = place(at);
            }
            let more = (SAMPLES - there).min(count - at);
            for (n, samples) in self.piece.samples.iter_mut().enumerate() {
                if let Some(channel) = channels.get(n).or_else(|| channels.first()) {
                    samples[there..there + more].copy_from_slice(&channel[at..at + more]);
                }
            }
            (self.piece.count, at) = (there + more, at + more);
            self.piece.last = last && at == count;
            if self.piece.last || self.piece.count == SAMPLES {
                let given = self.give();
                ended = given && self.piece.last;
                sent |= given;
            }
        }
        self.silent = ended;
        // Either this sees that the editor sleeps, or the editor, as it falls asleep, that there is something.
        fence(Ordering::SeqCst);
        sent && self.shared.asleep.load(Ordering::Relaxed)
    }

    /// Sends the piece that has been filled, if there is anything in it and room for it, and begins another.
    fn give(&mut self) -> bool {
        let sent = self.piece.count > 0 && self.sends.send(self.piece).is_ok();
        self.piece.count = 0;
        sent
    }
}

/// What has the plugin's threads look for what the user has done.
struct Call(Box<dyn Fn() + Send>);

impl core::fmt::Debug for Call {
    fn fmt(&self, to: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        to.write_str("Call")
    }
}

/// How large the editor of an instance was as it was closed last, across and down in logical pixels, for the next one of that
/// instance: nothing before the first.
#[derive(Debug, Clone, Default)]
pub struct Last(Arc<Mutex<Option<[f64; 2]>>>);

impl Last {
    /// What has been noted last.
    #[must_use]
    pub fn size(&self) -> Option<[f64; 2]> {
        *locked(&self.0)
    }

    /// Notes it, from any thread but the audio one.
    pub fn note(&self, size: [f64; 2]) {
        *locked(&self.0) = Some(size);
    }
}

/// An editor's view of a plugin.
#[derive(Debug)]
pub struct View {
    shared: Arc<Shared>,
    /// What it has looked at last, with the edits since, and how many times the main thread had left the
    /// values then.
    left: Left,
    count: u64,
    call: Option<Call>,
    attend: Option<Call>,
}

impl View {
    /// One of what the main thread leaves.
    pub(crate) fn new(left: Left) -> (Self, Arc<Shared>) {
        let shared = Arc::new(Shared {
            left: Mutex::new((0, left.clone())),
            wake: Mutex::new(None),
            output: Mutex::new(None),
            given: Mutex::default(),
            asks_for_the_loudest: AtomicBool::new(false),
            asleep: AtomicBool::new(false),
            gone: AtomicBool::new(false),
        });
        let view = Self {
            shared: Arc::clone(&shared),
            left,
            count: 0,
            call: None,
            attend: None,
        };
        (view, shared)
    }

    /// Takes what the main thread is to call whenever there are other values to see, or something to
    /// hear for an editor that sleeps.
    pub fn wake_by(&self, wake: impl Fn() + Send + 'static) {
        *locked(&self.shared.wake) = Some(Wake(Box::new(wake)));
    }

    /// Takes what the editor's thread is to call once the user has done something, so that the threads
    /// that take the edits come for them though the host has nothing else for them ([`View::call`]).
    pub fn call_by(&mut self, call: impl Fn() + Send + 'static) {
        self.call = Some(Call(Box::new(call)));
    }

    /// Takes what it is to call for the main thread, which alone takes the settings that a user gives others
    /// ([`View::set`]): the same as for the edits where there is nothing else.
    pub fn attend_by(&mut self, call: impl Fn() + Send + 'static) {
        self.attend = Some(Call(Box::new(call)));
    }

    /// Looks at the values as the main thread has left them last, and puts the edits upon them that they
    /// do not have yet. Whether there was anything to look at.
    pub fn look(&mut self) -> bool {
        let held = locked(&self.shared.left);
        let (count, left) = &*held;
        if *count == self.count {
            return false;
        }
        self.count = *count;
        self.left.clone_from(left);
        drop(held);
        let Left { seen, desk, heard } = &mut self.left;
        let latest = desk.latest();
        desk.values(*heard, latest, |parameter, value| seen.edit(parameter, value));
        desk.names(*heard, latest, |part, name| seen.call(part, desk.name(name)));
        desk.graphs(*heard, latest, |part, graph| seen.draw(part, desk.graph(graph)));
        true
    }

    /// The values that it has looked at last, with the edits since.
    #[must_use]
    pub const fn seen(&self) -> &Seen {
        &self.left.seen
    }

    /// Does to a parameter what the user does: the values that it sees have it at once, and whoever
    /// else has values finds it as it looks for it. An edit of the values of a state that another has
    /// replaced meanwhile goes with them.
    pub fn edit(&mut self, edit: Edit) {
        if let Edit::Value(parameter, value) = edit {
            if !parameter.is_taken(value) {
                return;
            }
            self.left.seen.edit(parameter, value);
        }
        self.left.desk.note(edit);
    }

    /// Gives a parameter a value as a part of a step of what the user does.
    pub fn change(&mut self, step: &mut Step, parameter: Parameter, value: f64) {
        let before = self.seen().value(parameter);
        self.edit(Edit::Value(parameter, value));
        if let Some((before, after)) = before.zip(self.seen().value(parameter)) {
            step.note(Change {
                parameter,
                origin: self.seen().origin(parameter),
                values: [before, after],
            });
        }
    }

    /// Has a part's patch be called by another name, as a part of a step of what the user does.
    pub fn rename(&mut self, step: &mut Step, part: usize, name: Name) {
        let Some(before) = self.seen().parts.get(part).map(|part| part.patch.voice.name.clone()) else {
            return;
        };
        if name != before {
            let names = [before, name].map(|name| self.left.desk.keep_name(name));
            step.rename(Kept {
                part,
                origin: self.seen().origin_of(part),
                numbers: names,
            });
            self.call_by_number(part, names[1]);
        }
    }

    /// Has a part's patch have a graph that the user has drawn, or its operators drawn elsewhere, as a part of a step of
    /// what the user does; whether the patch plays it is its algorithm's to say ([`View::change`]), after this.
    pub fn draw(&mut self, step: &mut Step, part: usize, graph: &UserGraph) {
        let Some(before) = self.seen().parts.get(part).map(|part| part.patch.user_graph.clone()) else {
            return;
        };
        if (before.graph(), before.places()) != (graph.graph(), graph.places()) {
            let graphs = [before, graph.clone()].map(|graph| self.left.desk.keep_graph(graph));
            step.redraw(Kept {
                part,
                origin: self.seen().origin_of(part),
                numbers: graphs,
            });
            self.draw_by_number(part, graphs[1]);
        }
    }

    /// Has it have a graph that the desk has, as [`View::call_by_number`] has it be called by a name.
    fn draw_by_number(&mut self, part: usize, graph: u64) {
        let Left { seen, desk, .. } = &mut self.left;
        seen.draw(part, desk.graph(graph));
        desk.draw(part, graph);
        self.attend();
    }

    /// Has a part's patch be called by a name that the desk has, which the main thread takes as well as the audio thread, as
    /// the host hears of it from that one alone.
    fn call_by_number(&mut self, part: usize, name: u64) {
        let Left { seen, desk, .. } = &mut self.left;
        seen.call(part, desk.name(name));
        desk.call(part, name);
        self.attend();
    }

    /// Gives the setting of a number a value, by which the plugin plays once the host has activated it again, for which it is
    /// asked. The two that have parameters are changed as those are ([`View::change`]).
    pub fn set(&mut self, number: u16, value: Value) {
        let seen = &mut self.left.seen;
        if seen.next.get(number) != Some(value) && seen.next.set(number, value) {
            // While the plugin is not active it holds as soon as the main thread has taken it.
            if locked(&self.shared.output).is_none() {
                seen.settings.set(number, value);
            }
            let state = seen.state;
            locked(&self.shared.given).push(Given { state, number, value });
            self.attend();
        }
    }

    /// Has the main thread look for what it alone takes.
    fn attend(&self) {
        if let Some(Call(call)) = self.attend.as_ref().or(self.call.as_ref()) {
            call();
        }
    }

    /// Keeps what the user has done as one step: what it has done to the values that there are now, and not to those that
    /// another state or another patch of a part has taken the place of.
    pub fn keep(&self, mut step: Step) {
        step.leave(self.seen().state);
        self.left.desk.steps().keep(step);
    }

    /// Takes the last step back, or does the one again that was taken back last: each value that it has moved goes in a
    /// movement of its own. Which one it was, none where there is none. What was done to a part that is not there is passed
    /// over, and can be taken back once it is there again.
    pub fn go_back(&mut self, is_forth: bool) -> Option<Step> {
        let (mut steps, parts) = (self.left.desk.steps(), self.seen().parts.len());
        let step = if is_forth {
            steps.forth(parts)
        } else {
            steps.back(parts)
        }?;
        drop(steps);
        // A graph before the word to play it.
        if let Some(own) = step.redrawing() {
            self.draw_by_number(own.part, own.numbers[usize::from(is_forth)]);
        }
        for change in step.changes() {
            let (own, value) = (change.parameter, change.values[usize::from(is_forth)]);
            for edit in [Edit::Begin(own), Edit::Value(own, value), Edit::End(own)] {
                self.edit(edit);
            }
        }
        if let Some(own) = step.renaming() {
            self.call_by_number(own.part, own.numbers[usize::from(is_forth)]);
        }
        self.call();
        Some(step)
    }

    /// How many steps there are to take back, and to do again.
    #[must_use]
    pub fn steps(&self) -> [usize; 2] {
        self.left.desk.steps().count(self.seen().parts.len())
    }

    /// Has the others look for the edits: once, after all of those that belong together.
    pub fn call(&self) {
        if let Some(Call(call)) = &self.call {
            call();
        }
    }

    /// Has the gains that it is told of be the greatest that each operator has among all the notes of the newest one's part
    /// ([`View::hear_operators`]), from the next block on, or no more.
    pub fn ask_for_the_loudest(&self, asks: bool) {
        self.shared.asks_for_the_loudest.store(asks, Ordering::Relaxed);
    }

    /// Takes each piece of the output that has come since the last call, the first before the
    /// others, and gives the output's samples a second; none while the plugin is not active.
    pub fn hear(&self, mut take: impl FnMut(&Heard)) -> Option<f64> {
        self.shared.asleep.store(false, Ordering::Relaxed);
        let mut output = locked(&self.shared.output);
        let Ear { pieces, rate, .. } = output.as_mut()?;
        while let Some(piece) = pieces.receive() {
            take(&piece);
        }
        Some(*rate)
    }

    /// Takes what each operator of the newest note did as the last block ended, or a later one than the last piece's, unless
    /// that has been taken already.
    pub fn hear_operators(&self, take: impl FnOnce(&[Working])) {
        if let Some(ear) = &mut *locked(&self.shared.output) {
            ear.operators.read(|operators| take(operators));
        }
    }

    /// Says that it hears nothing more until it is woken as there is something to hear, for which the
    /// audio thread asks for the main one ([`crate::plugin::Status::attend`]); false where there is
    /// something already.
    #[must_use]
    pub fn sleep(&self) -> bool {
        self.shared.asleep.store(true, Ordering::Relaxed);
        fence(Ordering::SeqCst);
        let output = locked(&self.shared.output);
        output.as_ref().is_none_or(|ear| ear.pieces.is_empty())
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.shared.gone.store(true, Ordering::Relaxed);
        *locked(&self.shared.wake) = None;
    }
}

/// What a `Mutex` holds, for whichever of the main thread and the editor's comes, as neither has it
/// for longer than a copy takes.
fn locked<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A count of samples as a number of them, 0 below 1.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the nearest count that a u64 holds"
)]
fn whole(samples: f64) -> u64 {
    samples as u64
}

#[cfg(test)]
mod tests {
    use super::{Doing, Heard, Left, Newest, SAMPLES, Seen, Speaker, View};
    use crate::edits::Desk;
    use crate::parameters::Extent;
    use keptone_engine::voice::Working;
    use keptone_model::settings::Settings;
    use keptone_model::system::System;

    /// An editor's view and the audio thread's side of it, with room for so many pieces.
    fn sides(pieces: u8) -> (View, Speaker) {
        let seen = Seen {
            state: 0,
            gain: 1.0,
            a4_hz: 440.0,
            parts: Vec::new(),
            patches: Vec::new(),
            system: System::initial(),
            settings: Settings::default(),
            next: Settings::default(),
            operators: 6,
            refused: None,
        };
        let (view, shared) = View::new(Left {
            seen,
            desk: Desk::new(Extent::new(0, 2)),
            heard: 0,
        });
        let output = (256.0 * f64::from(pieces), 2);
        let speaker = shared.connect(Some(output)).expect("some memory");
        (view, speaker)
    }

    #[test]
    fn an_end_that_finds_no_room_comes_with_the_next_silence() {
        let (view, mut speaker) = sides(1);
        speaker.send(0, &[&mut [1.0; 40]], (None, 0), false);
        speaker.send(40, &[&mut [1.0; 50]], (None, 0), true);
        let heard = |view: &View| {
            let mut pieces = Vec::new();
            view.hear(|piece| pieces.push((piece.from, piece.count, piece.last)));
            pieces
        };
        assert_eq!(heard(&view), [(0, 64, false)]);
        speaker.send(90, &[&mut [0.0; 10]], (None, 0), true);
        assert_eq!(heard(&view), [(90, 10, true)]);
        speaker.send(100, &[&mut [0.0; 100]], (None, 0), true);
        assert_eq!(heard(&view), []);
    }

    #[test]
    fn each_channel_comes_as_its_own() {
        let (view, mut speaker) = sides(1);
        let mut left: [f64; SAMPLES] = core::array::from_fn(|n| f64::from(u32::try_from(n).expect("a few")));
        let mut right = left.map(|sample| -sample);
        let newest = Newest {
            frequency: 3.0,
            from: 5,
        };
        let doing = Doing {
            part: 1,
            until: Some(90),
            pitch: 0.5,
        };
        speaker.send(7, &[&mut left, &mut right], (Some((newest, doing)), 3), true);
        let mut pieces: Vec<Heard> = Vec::new();
        view.hear(|piece| pieces.push(*piece));
        let expected = Heard {
            from: 7,
            count: SAMPLES,
            samples: [left, right],
            newest: Some(newest),
            doing: Some(doing),
            voices: 3,
            last: true,
        };
        assert_eq!(pieces, [expected]);
    }

    #[test]
    fn what_the_operators_do_comes_once_as_it_was_told_last() {
        let (view, mut speaker) = sides(1);
        let heard = |view: &View| {
            let mut operators = Vec::new();
            view.hear_operators(|own| operators = own.to_vec());
            operators
        };
        assert_eq!(heard(&view), []);
        let own = |gain: f64| Working { gain, level: -gain };
        let (mut asked, mut count) = (Vec::new(), 0.0);
        for asks in [false, true, false] {
            view.ask_for_the_loudest(asks);
            speaker.tell(|operators, is_loudest| {
                asked.push(is_loudest);
                count += 1.0;
                operators.copy_from_slice(&[own(count), own(10.0 * count)]);
            });
        }
        assert_eq!(asked, [false, true, false]);
        assert_eq!(heard(&view), [own(3.0), own(30.0)]);
        assert_eq!(heard(&view), []);
    }
}
