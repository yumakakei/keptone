// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The engine (docs/MATH.md §0.3, §13, §14; DESIGN §5, §6): its parts, each
//! with slots of its own that hold its voices, the stream of timed events that
//! is its input, and its output.
//!
//! Its voices' sound is a function of time that their laws and the events define (§0.3), and an
//! output is that sound's integral times the output's kernel about the output's instant (§11.1).
//! The engine takes the time in quanta of 16 samples at a rate of its own, the host's over a power of 2, counted from its
//! first sample on, whatever blocks the host asks for: the events of a quantum act each at its sample, up to which the
//! voices that it reaches are taken on first, and once the quantum's last sample has come every
//! voice is taken to its end and the outputs up to a latency before it are whole.
//!
//! A part takes the notes of the channels it receives within its keys and its
//! key filter (§13.5), each into one of its slots as §13.2 allocates them,
//! under `voice.steal` and `voice.retrigger`, within its note limit and the
//! pool of `voice.count` voices that sound; its controllers, its bend and its
//! sustain pedal act on its voices (§2.4, §7.1, §4.5), and its LFO, under
//! `lfo.scope = part`, restarts at each key-on (§6.5). A poly part's notes
//! glide as its portamento says, retaining or following, while its foot switch
//! is on, and a mono part plays its keys in one slot, legato as §7.3
//! says, fingered or full time. A part's new compiled patch comes with a block
//! and takes the part's place at its event's sample, the part's own going back
//! in its place: the part's voices go on under it as §4.7 and §8.3 say.
//!
//! What does not sound costs nothing (§13.4): a slot whose voice's note has
//! ended rests until an event changes it, and a stretch in which no slot is
//! awake and the output has given all that it held is passed over at once.

use keptone_math::kernel::Kernel;
use keptone_math::panel::Eight;
use keptone_math::{MinMax, room};
use keptone_model::dx7ii::Index;
use keptone_model::part;
use keptone_model::settings::Settings;

use crate::binary64::{count_f64, finite, floor_count, same};
use crate::compile::{CompiledFunction, CompiledPart, CompiledPatch};
use crate::configuration::{Channels, Configuration, LfoScope, Modulation, Refusal, Retrigger, Steal};
use crate::control;
use crate::graph::evaluation::copied;
use crate::graph::evaluation::flow::abreast::{SIDE, Steps};
use crate::graph::evaluation::panels::Panel;
use crate::lfo::{Clock, Lfo};
use crate::numbers::{self, Paths};
use crate::pitch::transposed_key;
use crate::portamento::{self, Glide, Glissando, Portamento, Unit};
use crate::positions::{Depths, Pace, Way, Ways, resting};
use crate::random::Streams;
use crate::time::{Instant, Quantum};
use crate::tuning::{Place, Tuning};
use crate::voice::{Context, Desk, Gains, Note, Voice, Working};

mod grid;
mod slots;
use grid::Grid;
use slots::Slots;

/// One of MIDI's 128 keys.
pub type Key = Index<127>;

/// A controller of MATH §7.1, in the order in which their depths add.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Controller {
    /// The modulation wheel.
    Wheel,
    /// The foot controller.
    Foot,
    /// The breath controller.
    Breath,
    /// Aftertouch, the channel's pressure.
    Aftertouch,
}

impl Controller {
    /// Its index in the function data's order.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Wheel => 0,
            Self::Foot => 1,
            Self::Breath => 2,
            Self::Aftertouch => 3,
        }
    }
}

/// The parts that an event of a controller reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    /// Those that receive a channel, as MIDI's messages do (MATH §13.5).
    Channel(u8),
    /// The part of an index, whatever it receives, as a host's parameters do (DESIGN §7.4).
    Part(usize),
}

impl To {
    /// Whether it reaches a part of an index.
    fn reaches(self, part: usize, compiled: &CompiledPart) -> bool {
        match self {
            Self::Channel(channel) => compiled.receives(channel),
            Self::Part(index) => index == part,
        }
    }
}

/// What an event of the engine's input does (MATH §0.3). A channel is numbered
/// across MIDI 2.0's groups, sixteen for each group before its own and then
/// its channel within its group, 0 to 255; a note is known by its channel and
/// its key before the note shift, or by its identifier where the host gives
/// one (§13.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// A note's start, at a velocity on the scale of 0 to 127.
    NoteOn {
        /// Its channel.
        channel: u8,
        /// Its key.
        key: Key,
        /// Its velocity.
        velocity: f64,
        /// Its identifier, where the host gives one.
        id: Option<u64>,
    },
    /// The release of notes, which goes to the voices that their note-ons started.
    NoteOff {
        /// The notes.
        notes: Notes,
    },
    /// The choke of notes, which stops them at once, each of their voices fading out
    /// (§13.3).
    Choke {
        /// The notes.
        notes: Notes,
    },
    /// A controller's position, from 0 at rest to 1 at its far end (§7.1).
    Controller {
        /// The parts whose controller it is.
        to: To,
        /// The controller.
        controller: Controller,
        /// Its position.
        position: f64,
    },
    /// The bend's position, from −1 to 1, 0 at its centre (§2.4).
    Bend {
        /// The parts whose bend it is.
        to: To,
        /// Its position.
        position: f64,
    },
    /// The volume of parts, from 0 to 1, MIDI's controller 7, whose square scales their
    /// output (§14).
    PartVolume {
        /// The parts.
        to: To,
        /// Its position.
        position: f64,
    },
    /// The expression of parts, from 0 to 1, MIDI's controller 11, whose square scales
    /// their output beside the volume's (§14).
    Expression {
        /// The parts.
        to: To,
        /// Its position.
        position: f64,
    },
    /// The portamento's foot switch pressed or released, MIDI's controller 65
    /// (§7.3), which acts at the key events that come after it.
    Portamento {
        /// The parts whose switch it is.
        to: To,
        /// Whether it is pressed.
        on: bool,
    },
    /// The sustain pedal pressed or released (§4.5).
    Sustain {
        /// The parts whose pedal it is.
        to: To,
        /// Whether it is pressed.
        on: bool,
    },
    /// The per-note pitch kₙₒₜₑ of notes in keys (DESIGN §7.3).
    PerNote {
        /// The notes.
        notes: Notes,
        /// The pitch, in keys.
        keys: f64,
    },
    /// The pitch that notes have in the place of their keys' from here on (§2.1), and their
    /// per-note pitch beside it: their voices' kₙₒₜₑ is what takes them from where their keys
    /// lie to there, and so many keys more.
    Pitch {
        /// The notes.
        notes: Notes,
        /// The pitch, in octaves as the tuning gives a key's, log₂ of a frequency in hertz.
        pitch: f64,
        /// The per-note pitch, in keys.
        keys: f64,
    },
    /// The notes' own position of a controller, from 0 at rest to 1 at its far end, which
    /// adds to their part's (§7.1).
    NoteController {
        /// The notes.
        notes: Notes,
        /// The controller.
        controller: Controller,
        /// The position.
        position: f64,
    },
    /// The volume of notes, a factor of their voices' output (§14).
    Volume {
        /// The notes.
        notes: Notes,
        /// The factor.
        volume: f64,
    },
    /// A change of what modulates notes in a part (DESIGN §7.4): the part's voices that
    /// play them ask for their patches anew ([`Player::own`]).
    Modulation {
        /// The part.
        part: usize,
        /// The notes.
        notes: Notes,
    },
    /// `output.gain`, to which the output's gain moves in a line from where it is (§14).
    Gain {
        /// The gain.
        gain: f64,
    },
    /// `tuning.a4_hz`, the frequency of A4 in the tuning that the engine plays in, which every
    /// pitch that goes by it takes at once (§2.1). Nothing where it is not a finite number
    /// above 0.
    A4 {
        /// The frequency in hertz.
        hz: f64,
    },
    /// The master tune in cents (§2.4), the same for every part.
    MasterTune {
        /// The cents.
        cents: f64,
    },
    /// A new tuning (§2.1), the one that the engine's player has ([`Player::tuning`]),
    /// which the engine exchanges with its own, so that every part plays in the new one from
    /// the event's instant and the one that they played in goes back in its place. Nothing
    /// where the player has none.
    Tuning,
    /// A part's new compiled patch, with the part's own parameters (§0.3,
    /// §13.5; DESIGN §5): the compiled part at an index of those that come
    /// with the block, or, beyond them, of those that the engine's player has
    /// ([`Player::compiled`]), which the engine exchanges with the part's own,
    /// so that the part plays the new one from the event's instant and the one
    /// that it played goes back in its place, to be compiled over or dropped
    /// off the audio thread. Nothing where the part or the index lies beyond
    /// those there are.
    Patch {
        /// The part.
        part: usize,
        /// The compiled part's index.
        index: usize,
    },
    /// New values of a part's parameters (MATH §0.8): a compiled part, found and exchanged with
    /// the part's own as [`Kind::Patch`] has it, but each number in it that differs from the
    /// part's reaches the notes that sound in a straight line, or every note along a host's
    /// ([`Event::over`]), and the rest at the event's instant.
    Values {
        /// The part.
        part: usize,
        /// The compiled part's index.
        index: usize,
    },
}

impl Kind {
    /// Whether an event may change the voice in a part's slot: false where it is sure not
    /// to, as an event that names notes changes no voice that plays another and one of a
    /// channel none of a part that does not receive it.
    fn reaches(&self, part: usize, compiled: &CompiledPart, slot: &Slot) -> bool {
        match self {
            Self::PerNote { notes, .. }
            | Self::Pitch { notes, .. }
            | Self::NoteController { notes, .. }
            | Self::Volume { notes, .. } => slot.named(notes),
            Self::Modulation { part: of, notes } => *of == part && slot.named(notes),
            Self::Controller { to, .. }
            | Self::Bend { to, .. }
            | Self::PartVolume { to, .. }
            | Self::Expression { to, .. } => to.reaches(part, compiled),
            // The foot switch acts at the notes that come after it.
            Self::Portamento { .. } => false,
            Self::NoteOn { .. }
            | Self::NoteOff { .. }
            | Self::Choke { .. }
            | Self::Sustain { .. }
            | Self::A4 { .. }
            | Self::MasterTune { .. }
            | Self::Gain { .. }
            | Self::Tuning
            | Self::Patch { .. }
            | Self::Values { .. } => true,
        }
    }
}

/// An event of the engine's input (MATH §0.3), at a sample of the block that
/// it comes with, counted from the block's first, 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    /// Its sample within its block.
    pub offset: u32,
    /// What it does.
    pub kind: Kind,
    /// Over how many samples the numbers that it gives new values go to them, where a host draws
    /// the lines (§0.8); where it says nothing, over `control.glide_s`, and the output's gain over
    /// `param.level_glide_s`.
    pub over: Option<f64>,
}

impl Event {
    /// One at a sample, whose new values come at once from whoever gives them.
    #[must_use]
    pub const fn at(offset: u32, kind: Kind) -> Self {
        Self {
            offset,
            kind,
            over: None,
        }
    }
}

/// The notes that an event names (MATH §13.2): those of a channel, of a key and of an
/// identifier, each where it gives one, or the one of a place; every note where it gives
/// none; or of these those alone whose keys are down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Notes {
    /// Their channel.
    pub channel: Option<u8>,
    /// Their key, before the note shift.
    pub key: Option<Key>,
    /// Their identifier.
    pub id: Option<u64>,
    /// The place of the one that they are ([`Played::place`]).
    pub place: Option<u64>,
    /// Whether they are those alone whose keys are down, as a message of an MPE zone's
    /// member channel means them (DESIGN §7.5): not one that has been released, though the
    /// pedal holds it or its release sounds.
    pub down: bool,
}

impl Notes {
    /// Every note.
    pub const ALL: Self = Self {
        channel: None,
        key: None,
        id: None,
        place: None,
        down: false,
    };

    /// Those of a channel and a key, as MIDI names a note.
    #[must_use]
    pub const fn on(channel: u8, key: Key) -> Self {
        Self {
            channel: Some(channel),
            key: Some(key),
            ..Self::ALL
        }
    }
}

/// A note's end (MATH §13.3): once each voice that it started, one in each part that
/// took it, has ended or plays another note, and no mono part holds its key; at its start
/// where no part takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    /// The sample of the block at which it ends, in host samples from the block's start: as many
    /// as the block has where it ends at the block's end.
    pub offset: u32,
    /// The note.
    pub note: Played,
}

/// What a note has of its own beside what its part gives all of its notes (DESIGN §7.3,
/// §7.4).
#[derive(Debug, Clone, Copy)]
pub struct Own<'a> {
    /// Its per-note pitch kₙₒₜₑ, in keys.
    pub keys: f64,
    /// Its own positions of the four controllers, in the order of [`Controller`], each of
    /// which adds to its part's (MATH §7.1).
    pub positions: [f64; 4],
    /// Its volume, a factor of its voices' output (MATH §14).
    pub volume: f64,
    /// The compiled patch that it plays in the place of its part's, where something
    /// modulates the note: one of the engine's configuration, with the part's function
    /// data.
    pub patch: Option<&'a CompiledPatch>,
}

impl Own<'_> {
    /// Nothing: no per-note pitch, every controller at rest, a volume of 1, and the part's
    /// patch.
    pub const NONE: Self = Self {
        keys: 0.0,
        positions: [0.0; 4],
        volume: 1.0,
        patch: None,
    };

    /// What the note takes of its part, with its own patch where it has one.
    fn of<'c>(&'c self, part: &Context<'c>) -> Context<'c> {
        Context {
            patch: self.patch.unwrap_or(part.patch),
            ..*part
        }
    }
}

/// Whoever gives the engine its events, as the engine calls it while it renders
/// ([`Engine::render_notes`]). The engine keeps nothing of a note that no voice plays: it
/// asks for what a note has of its own as a voice begins to play it, so that what came to
/// the note at the sample of its start, or while a mono part held its key in silence, is
/// there from the voice's start (MATH §0.3).
pub trait Player {
    /// The next of the events that act at the first sample of the block, whatever their offsets,
    /// none once each has been given. The engine asks for the first as the block begins and for
    /// each of the others once the one before it has acted, so that whoever has them can make
    /// them as it goes, however many there are, and keeps no list of them.
    fn event(&mut self) -> Option<Event> {
        None
    }

    /// The compiled part that a [`Kind::Patch`] or a [`Kind::Values`] names by its index, beyond
    /// those that came with the block, which the player gives away; none where there is none.
    fn compiled(&mut self, index: usize) -> Option<CompiledPart> {
        let _ = index;
        None
    }

    /// Takes back, in the place of the one that it gave away, the compiled part that the
    /// part played until then, so that another can be compiled over it and nothing is freed
    /// on the audio thread.
    fn replaced(&mut self, index: usize, old: CompiledPart) {
        let _ = (index, old);
    }

    /// What a note has of its own in a part. The engine asks as a voice of the part
    /// begins to play the note, a mono part's that goes on to another of its keys
    /// among them, and takes all of it; and it asks, and takes the patch alone, where a
    /// [`Kind::Modulation`] names the note, and where the part takes a new patch while the
    /// note plays one of its own.
    fn own(&mut self, part: usize, note: &Played) -> Own<'_> {
        let _ = (part, note);
        Own::NONE
    }

    /// The pitch that a note has in the place of its key's (MATH §2.1), in octaves as the
    /// tuning gives a key's, log₂ of a frequency in hertz: the note then sounds as one of the
    /// key at which the tuning has it, whatever its own key says, which only names it; none
    /// where it sounds at its key. The engine asks as the note begins, and as a mono part goes
    /// back to it.
    fn pitch(&mut self, note: &Played) -> Option<f64> {
        let _ = note;
        None
    }

    /// The end of a note (MATH §13.3).
    fn ended(&mut self, ended: Ended) {
        let _ = ended;
    }

    /// The tuning that a [`Kind::Tuning`] puts in the place of the engine's, which it leaves
    /// there; none where there is none.
    fn tuning(&mut self) -> Option<&mut Tuning> {
        None
    }
}

/// One that takes the ends of notes, none of which has anything of its own.
impl<F: FnMut(Ended)> Player for F {
    fn ended(&mut self, ended: Ended) {
        self(ended);
    }
}

/// Whom the engine renders a block for ([`Engine::render_notes`]), and the sample of the
/// block that it has come to.
struct Caller<'a> {
    /// The sample.
    offset: u32,
    /// Whom.
    player: &'a mut dyn Player,
}

/// A note that the engine has been given (MATH §13.2): what it is known by, as it came
/// with it, and its place among the notes given, by which it is told from another of the
/// same address and the voices that it started in several parts are one note's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Played {
    /// Its channel.
    pub channel: u8,
    /// Its key, before the note shift.
    pub key: Key,
    /// Its identifier, where the host gave one.
    pub id: Option<u64>,
    /// Its place, from 0 for the engine's first note, or its first after a reset.
    pub place: u64,
}

/// The note that started last of those that sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Newest {
    /// The part that plays it.
    pub part: usize,
    /// The slot of its voice there.
    pub slot: usize,
    /// Its pitch at the instant of the next sample ([`Voice::pitch`]).
    pub pitch: f64,
    /// Its pitch envelope's level in octaves at that instant (MATH §5).
    pub pitch_envelope: f64,
    /// The host's sample at which it started, which the output has the latency later
    /// ([`Engine::latency`]).
    pub since: u64,
    /// The one at which it was let go, by its key or by the sustain pedal after that: none while
    /// it is held.
    pub until: Option<u64>,
}

impl Played {
    /// Whether an event names this note, its key down or not: whether it has all of what the
    /// event gives.
    #[must_use]
    pub fn named(&self, notes: &Notes) -> bool {
        notes.channel.is_none_or(|channel| channel == self.channel)
            && notes.key.is_none_or(|key| key == self.key)
            && (notes.id.is_none() || notes.id == self.id)
            && notes.place.is_none_or(|place| place == self.place)
    }

    /// Whether two notes are one key pressed again: those of one channel and one key,
    /// unless each has an identifier and the two differ.
    fn again(&self, other: &Self) -> bool {
        let layered = self.id.is_some() && other.id.is_some() && self.id != other.id;
        self.channel == other.channel && self.key == other.key && !layered
    }
}

/// What a slot keeps of what its voice's note has of its own ([`Own`]), but for the
/// volume, which the voice keeps, and the per-note pitch to which it goes, which the voice
/// has too.
#[derive(Clone)]
struct Kept {
    /// Room for the compiled patch that the note plays in the place of its part's, and the
    /// patch, where it plays one.
    patch: CompiledPatch,
    /// Whether it plays one.
    plays: bool,
    /// Its own positions of the controllers.
    positions: [Way; 4],
    /// Its per-note pitch in keys.
    per_note: Way,
    /// Where the last of these ways that do something comes to rest, none where each has.
    moving: Option<Instant>,
    /// What the positions give with the part's where they go, none where each of the note's
    /// goes to 0 and the part's own is what the voice takes.
    depths: Option<Depths>,
}

impl Kept {
    /// Nothing, with room for a patch.
    const fn new(patch: CompiledPatch) -> Self {
        Self {
            patch,
            plays: false,
            positions: [Way::still(0.0); 4],
            per_note: Way::still(0.0),
            moving: None,
            depths: None,
        }
    }

    /// Takes it back to [`Kept::new`]'s.
    const fn reset(&mut self) {
        self.plays = false;
        self.positions = [Way::still(0.0); 4];
        self.per_note = Way::still(0.0);
        self.moving = None;
        self.depths = None;
    }

    /// Takes the positions and the per-note pitch with which a note starts, or with which a
    /// mono part goes on to it: each is there at once.
    fn begin(&mut self, own: &Own<'_>) {
        self.positions = own.positions.map(Way::still);
        self.per_note = Way::still(own.keys);
        self.moving = None;
    }

    /// What the slot's voice takes from its part.
    fn context<'c>(&'c self, part: &Context<'c>) -> Context<'c> {
        let patch = if self.plays { &self.patch } else { part.patch };
        self.given(patch, self.depths, part)
    }

    /// What a voice takes from its part under a patch, and under depths of its note's own
    /// where it has them, its note's ways beside its part's.
    fn given<'c>(&'c self, patch: &'c CompiledPatch, own: Option<Depths>, part: &Context<'c>) -> Context<'c> {
        Context {
            patch,
            depths: own.unwrap_or(part.depths),
            ways: Ways {
                own: &self.positions,
                per_note: &self.per_note,
                moving: part.ways.moving || self.moving.is_some(),
                ..part.ways
            },
            ..*part
        }
    }

    /// Lets go of its ways where the last has come to rest by an instant.
    fn rest(&mut self, at: Instant) {
        self.moving = self.moving.filter(|&end| end > at);
    }

    /// Looks where the last of its ways comes to rest after an instant.
    fn look(&mut self, function: &CompiledFunction, at: Instant) {
        self.moving = resting(function, (&self.positions, Some(&self.per_note)), at);
    }

    /// Takes the patch that a note has of its own, or none, the part's then being the one
    /// that it plays, as where the room does not hold the patch, which every patch of the
    /// engine's configuration finds.
    fn take(&mut self, patch: Option<&CompiledPatch>) {
        self.plays = patch.is_some_and(|patch| self.patch.copy_from(patch));
    }

    /// What the note's positions give with its part's where they go.
    fn summed(&self, controls: &Controls) -> Option<Depths> {
        self.positions.iter().any(|way| way.target() != 0.0).then(|| {
            let function = &controls.compiled.patch.function;
            let [part, own] = [&controls.positions, &self.positions].map(|ways| ways.map(|way| way.target()));
            Depths::new(function, &part, &own)
        })
    }
}

/// The patch where the note plays it, and nothing of what the room held before.
impl core::fmt::Debug for Kept {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Kept")
            .field("patch", &self.plays.then_some(&self.patch))
            .field("positions", &self.positions)
            .field("per_note", &self.per_note)
            .field("moving", &self.moving)
            .field("depths", &self.depths)
            .finish()
    }
}

/// A part's slot (MATH §13.2): its voice, and what the part keeps of the note
/// that the voice plays.
#[derive(Debug, Clone)]
struct Slot {
    /// Its voice.
    voice: Voice,
    /// What its note has of its own.
    kept: Kept,
    /// The voice's note, until it has ended or the voice plays another.
    note: Option<Played>,
    /// Whether the note's key is down.
    down: bool,
    /// Whether the sustain pedal holds the note after its key's release.
    sustained: bool,
    /// When the note started, in the engine's order of events, and at which of the host's samples;
    /// and at which one its voice was let go.
    started: u64,
    since: u64,
    until: Option<u64>,
    /// When its key was released, in that order.
    released: u64,
    /// Where another part took its voice, from which the voice fades out.
    fading: Option<Instant>,
    /// The place in the quantum up to which its voice has been taken.
    now: f64,
    /// The panels that its voice may still take in the quantum.
    left: u64,
    /// Those that it took in the last, by which the voices go on that take the most first.
    asked: u64,
}

impl Slot {
    /// A slot whose voice has had no note, with room for its notes' patches, or
    /// [`Refusal::Memory`].
    const fn new(voice: Voice, patch: CompiledPatch) -> Self {
        Self {
            voice,
            kept: Kept::new(patch),
            note: None,
            down: false,
            sustained: false,
            started: 0,
            since: 0,
            until: None,
            released: 0,
            fading: None,
            now: 0.0,
            left: 0,
            asked: 0,
        }
    }

    /// Takes it back to [`Slot::new`]'s, from an instant on.
    fn reset(&mut self, at: Instant) {
        let Self {
            voice,
            kept,
            note,
            down,
            sustained,
            started,
            since,
            until,
            released,
            fading,
            now,
            left,
            asked,
        } = self;
        voice.reset(at);
        kept.reset();
        *note = None;
        *down = false;
        *sustained = false;
        *started = 0;
        *since = 0;
        *until = None;
        *released = 0;
        *fading = None;
        (*now, *left, *asked) = (0.0, 0, 0);
    }

    /// Its voice and what it takes from its part.
    fn voiced<'c>(&'c mut self, part: &Context<'c>) -> (&'c mut Voice, Context<'c>) {
        (&mut self.voice, self.kept.context(part))
    }

    /// Changes its voice's patch to its note's own, or to its part's with none, at an
    /// instant at which its part gives it `new` where it gave it `old` before: a whole patch
    /// ([`Voice::change`]) or new values of its parameters ([`Voice::turn`]).
    fn change(
        &mut self,
        at: Instant,
        (patch, pace): (Option<&CompiledPatch>, Option<Pace>),
        old: &Context<'_>,
        (new, controls): (&Context<'_>, &Controls),
    ) {
        let Self { voice, kept, .. } = self;
        let depths = kept.summed(controls);
        let given = kept.given(patch.unwrap_or(new.patch), depths, new);
        let before = kept.context(old);
        match pace {
            Some(pace) => voice.turn(at, &before, &given, pace),
            None => voice.change(at, &before, &given),
        }
        kept.take(patch);
        kept.depths = depths;
    }

    /// Changes what its part gives its voice at an instant, from `old` to `new`, its note's
    /// own patch staying where it plays one: a whole patch or new values, likewise.
    fn follow(
        &mut self,
        at: Instant,
        old: &Context<'_>,
        (new, pace): (&Context<'_>, Option<Pace>),
        controls: &Controls,
    ) {
        let Self { voice, kept, .. } = self;
        let depths = kept.summed(controls);
        let patch = if kept.plays { &kept.patch } else { new.patch };
        let (before, after) = (kept.context(old), kept.given(patch, depths, new));
        match pace {
            Some(pace) => voice.turn(at, &before, &after, pace),
            None => voice.change(at, &before, &after),
        }
        kept.depths = depths;
    }

    /// Takes what the controllers' positions give its voice, the sums of its part's and its
    /// note's own.
    fn settle(&mut self, controls: &Controls) {
        self.kept.depths = self.kept.summed(controls);
    }

    /// Takes its voice on to a place in a quantum, what it gives added to the output's grid.
    /// Whether it has come there, or waits for steps of its loops ([`Voice::go_on`]).
    fn go_on(
        &mut self,
        quantum: Quantum,
        until: f64,
        context: &Context<'_>,
        (desk, grid): (&mut Desk, &mut Grid),
    ) -> bool {
        let context = self.kept.context(context);
        let give = |panel: &Panel, values: &[Eight]| grid.add(panel, values);
        let (place, left) = (&mut self.now, &mut self.left);
        let there = self.voice.go_on(quantum, (place, until), &context, (desk, left), give);
        if there {
            self.now = until;
        }
        there
    }

    /// Lets go of what its note had where that has just ended: whether the note counted in the pool,
    /// which a voice that fades out does no more.
    fn is_over(&mut self) -> bool {
        self.sustained = false;
        self.fading.take().is_none()
    }

    /// Whether its voice plays a note, until it ends and no other part takes it, that an
    /// event names.
    fn named(&self, notes: &Notes) -> bool {
        self.playing() && (self.down || !notes.down) && self.note.is_some_and(|note| note.named(notes))
    }

    /// Whether its voice plays a note that has not ended and that no other
    /// part has taken: one that the pool counts.
    fn playing(&self) -> bool {
        self.voice.note().is_some() && self.voice.ending().is_none() && self.fading.is_none()
    }

    /// Whether it is free: its voice's last note has ended, or it has had none.
    fn free(&self) -> bool {
        self.voice.note().is_none() || self.voice.ending().is_some()
    }

    /// Whether its voice plays a note whose key is up: released, or held by
    /// the sustain pedal alone.
    fn up(&self) -> bool {
        self.playing() && !self.down
    }
}

/// What a part keeps beside its slots: its compiled part, its LFO and its
/// random streams, its controllers, its bend and its sustain pedal, the slot
/// that it gave last and how many notes it has started.
#[derive(Debug, Clone)]
struct Controls {
    /// The part as the engine takes it.
    compiled: CompiledPart,
    /// Its numbers that go along a host's lines, which every note follows (MATH §0.8).
    hosted: Paths,
    /// Its LFO (MATH §6.5).
    lfo: Lfo,
    /// Its random streams (MATH §6.3).
    streams: Streams,
    /// The controllers' positions, in the function data's order.
    positions: [Way; 4],
    /// What they give where they go (MATH §7.1).
    depths: Depths,
    /// The bend's position.
    position: Way,
    /// The bend in keys where it goes (MATH §2.4).
    bend: f64,
    /// Where the last of these ways that do something comes to rest, none where each has.
    moving: Option<Instant>,
    /// Its volume and its expression, whose product's square its output is times (MATH §14).
    volume: Way,
    expression: Way,
    /// Whether its sustain pedal is pressed.
    sustain: bool,
    /// The last that it gave of its first `voice.count` slots.
    last: Option<usize>,
    /// How many notes it has started, the m of MATH §6.3.
    notes: u64,
    /// Whether its portamento's foot switch is pressed (MATH §7.3).
    foot: bool,
    /// The key after transposition of its previous key-on, from which a note
    /// glides under retain, none before its first.
    previous: Option<f64>,
}

/// A part's LFO as its engine is prepared or reset, from the engine's first sample on.
fn part_lfo(compiled: &CompiledPart, streams: Streams, configuration: &Configuration) -> Lfo {
    let clock = Clock {
        sample_rate: configuration.sample_rate,
        steps: configuration.max_panels,
    };
    let lfo = &compiled.patch.lfo;
    Lfo::new(Instant::at(0), (lfo.speed, lfo.delay), clock, streams.part, 0)
}

impl Controls {
    /// Those of a part whose engine is prepared or reset, from the engine's first
    /// sample on: its LFO at phase 0, every controller, the bend and the pedals at
    /// rest, and no note played yet, or no memory for them.
    fn new(compiled: CompiledPart, streams: Streams, configuration: &Configuration) -> Option<Self> {
        let lfo = part_lfo(&compiled, streams, configuration);
        let mut controls = Self {
            lfo,
            hosted: Paths::new(compiled.patch.operators.len())?,
            compiled,
            streams,
            positions: [Way::still(0.0); 4],
            depths: Depths::NONE,
            position: Way::still(0.0),
            bend: 0.0,
            moving: None,
            volume: Way::still(1.0),
            expression: Way::still(1.0),
            sustain: false,
            last: None,
            notes: 0,
            foot: false,
            previous: None,
        };
        controls.settle();
        Some(controls)
    }

    /// Takes them back to [`Controls::new`]'s, the compiled part as it is.
    fn reset(&mut self, configuration: &Configuration) {
        let Self {
            compiled,
            hosted,
            lfo,
            streams,
            positions,
            position,
            moving,
            volume,
            expression,
            sustain,
            last,
            notes,
            foot,
            previous,
            // What the positions give, settled below.
            depths: _,
            bend: _,
        } = self;
        hosted.clear();
        *lfo = part_lfo(compiled, *streams, configuration);
        *positions = [Way::still(0.0); 4];
        *position = Way::still(0.0);
        *moving = None;
        *volume = Way::still(1.0);
        *expression = Way::still(1.0);
        *sustain = false;
        *last = None;
        *notes = 0;
        *foot = false;
        *previous = None;
        self.settle();
    }

    /// What its voices take from it.
    fn context<'a>(&'a self, configuration: &'a Configuration, shared: &'a Shared) -> Context<'a> {
        Context {
            patch: &self.compiled.patch,
            configuration,
            tuning: &shared.tuning,
            lfo: &self.lfo,
            note_shift: self.compiled.note_shift,
            depths: self.depths,
            bend: self.bend,
            ways: Ways {
                part: &self.positions,
                bend: &self.position,
                moving: self.moving.is_some(),
                ..Ways::STILL
            },
            master_tune: shared.master_tune,
            slopes: None,
            hosted: &self.hosted,
            streams: self.streams,
            gains: Gains {
                output: &shared.gain,
                volume: &self.volume,
                expression: &self.expression,
            },
        }
    }

    /// The controllers' depths and bias from the positions to which they go and the
    /// function data's ranges and assignments (MATH §7.1), and the bend from the
    /// position to which it goes (§2.4).
    fn settle(&mut self) {
        let function = &self.compiled.patch.function;
        self.depths = Depths::new(function, &self.positions.map(|way| way.target()), &[0.0; 4]);
        self.bend = control::bend(self.position.target(), function.bend_range, function.bend_step);
    }

    /// Moves a controller to a position from an instant on (MATH §7.1).
    fn move_to(&mut self, controller: Controller, position: f64, (at, pace): (Instant, Pace)) {
        if let Some(way) = self.positions.get_mut(controller.index()) {
            way.turn(at, position, pace);
            self.settle();
            self.look(at);
        }
    }

    /// Moves the bend to a position from an instant on.
    fn bend_to(&mut self, position: f64, (at, pace): (Instant, Pace)) {
        self.position.turn(at, position, pace);
        self.settle();
        self.look(at);
    }

    /// Looks where the last of its ways comes to rest after an instant.
    fn look(&mut self, at: Instant) {
        let function = &self.compiled.patch.function;
        let bends = function.bend_range != 0.0 || function.bend_step != 0.0;
        let bend = bends.then_some(&self.position);
        self.moving = resting(function, (&self.positions, bend), at);
    }

    /// Lets go of its ways where the last has come to rest by an instant, and of the host's lines
    /// that have.
    fn rest(&mut self, at: Instant) {
        self.moving = self.moving.filter(|&end| end > at);
        self.hosted.rest(at);
    }

    /// Whether a number of it is on its way at an instant: a position, its volume or its
    /// expression, a speed of its LFO's, or one that goes along a host's line.
    fn moves(&self, at: Instant) -> bool {
        let ways = [&self.position, &self.volume, &self.expression];
        ways.into_iter().chain(&self.positions).any(|way| way.moves(at)) || self.lfo.moves(at) || self.hosted.moves(at)
    }
}

/// A key that a mono part holds (MATH §7.3).
#[derive(Debug, Clone, Copy, PartialEq)]
struct HeldKey {
    /// Its note.
    note: Played,
    /// Its velocity.
    velocity: f64,
}

/// What a mono part keeps of the keys that it holds (MATH §7.3).
#[derive(Debug)]
struct Mono {
    /// The keys it holds, in the order in which they were pressed, each channel
    /// and key once, or once for each of the notes there that have identifiers of
    /// their own; its memory taken when the engine is prepared, a key beyond it not
    /// held.
    keys: Vec<HeldKey>,
    /// The legato's direction, up or down, once a second key has set it.
    up: Option<bool>,
    /// The key that sounds, while one does: its voice then plays in the
    /// slot below with its key down.
    sounding: Option<Played>,
    /// The slot of its voice: the part's first, or one to which it has gone since, as the
    /// voice in its own faded out.
    slot: usize,
}

impl Clone for Mono {
    fn clone(&self) -> Self {
        Self {
            keys: copied(&self.keys, self.keys.capacity()),
            up: self.up,
            sounding: self.sounding,
            slot: self.slot,
        }
    }
}

impl Mono {
    /// Whether a key goes before another by the legato's direction (MATH §7.3), as the
    /// firmware compares them: at or above it where the legato goes up, below it where it goes
    /// down, and always where no direction is set.
    fn prefers(&self, key: f64, other: f64) -> bool {
        self.up.is_none_or(|up| if up { key >= other } else { key < other })
    }
}

/// A part of the engine (MATH §13.5).
#[derive(Debug, Clone)]
struct PartState {
    /// What it keeps beside its slots.
    controls: Controls,
    /// Its slots, and those that are awake.
    slots: Slots,
    /// The keys that it holds while it plays mono.
    mono: Mono,
}

impl PartState {
    /// Takes it back to where its preparation left it, its compiled part as it
    /// is (MATH §0.3).
    fn reset(&mut self, configuration: &Configuration) {
        let Self { controls, slots, mono } = self;
        controls.reset(configuration);
        slots.reset(Instant::at(0));
        mono.keys.clear();
        mono.up = None;
        mono.sounding = None;
        mono.slot = 0;
    }

    /// Its slots in the order in which a note looks for one (MATH §13.2): the first
    /// `voice.count` from the one after the last of them that it gave, round to that, and
    /// then those behind them.
    fn round(&self) -> impl Iterator<Item = usize> + Clone + use<> {
        let own = self.slots.own();
        let first = self.controls.last.map_or(0, |last| last + 1);
        (0..own)
            .map(move |step| (first + step) % own)
            .chain(own..self.slots.len())
    }

    /// The first of them whose voice has ended.
    fn free(&self) -> Option<usize> {
        self.round().find(|&slot| self.slots[slot].free())
    }

    /// How many of its voices the pool counts.
    fn playing(&self) -> usize {
        self.slots.iter().filter(|slot| slot.playing()).count()
    }

    /// Whether a note of it sounds, one that fades out among them.
    fn plays(&self) -> bool {
        self.slots.iter().any(|slot| !slot.free())
    }
}

/// The whole key nearest to the one at which a note sounds, by which a part's range of keys and
/// its key filter take it (MATH §13.5).
fn nearest(key: f64) -> u8 {
    u8::try_from(floor_count((key + 0.5).clamp(0.0, 127.0))).unwrap_or(0)
}

/// Where a note's pitch goes, and how: what it takes of its numbers as they are at an instant,
/// where some may be on their way (MATH §0.8).
#[derive(Debug, Clone, Copy)]
struct Toward {
    /// Its TRANSPOSE.
    transpose: f64,
    /// Its part's note shift.
    note_shift: f64,
    /// The speed of its portamento, none at a TIME of 0 or below (§7.3).
    speed: Option<f64>,
    /// Whether that is a glissando.
    glissando: bool,
}

impl Toward {
    /// That of a voice, by what it takes of its part where it has come to ([`Voice::there`]).
    const fn of(context: &Context<'_>) -> Self {
        let CompiledPatch {
            transpose, function, ..
        } = context.patch;
        Self {
            transpose: *transpose,
            note_shift: context.note_shift,
            speed: function.portamento_speed,
            glissando: function.glissando,
        }
    }

    /// That of a note that starts at an instant, by what its part gives it, whose numbers that go
    /// along a host's lines it has as they are there.
    fn starting(context: &Context<'_>, at: Instant) -> Self {
        let there = |own, to| context.hosted.there((context.patch.operators.len(), own), to, at);
        Self {
            transpose: there(numbers::voice::TRANSPOSE, context.patch.transpose),
            note_shift: there(numbers::voice::NOTE_SHIFT, context.note_shift),
            speed: portamento::speed(there(
                numbers::voice::PORTAMENTO_TIME,
                context.patch.function.portamento_time,
            )),
            glissando: context.patch.function.glissando,
        }
    }

    /// A key after transposition, in the tuning (MATH §2.1).
    fn place<'t>(&self, key: f64, configuration: &Configuration, tuning: &'t Tuning) -> Place<'t> {
        let key = transposed_key(
            key,
            self.transpose,
            self.note_shift,
            configuration.transpose_octave,
            tuning.period(),
        );
        Place::new(key, tuning)
    }

    /// The glide of its portamento at an instant from so many keys from its key (MATH
    /// §7.3): with glissando of the tuning's keys; otherwise of 12-TET's scale, twelve to an
    /// octave (§2.6), in octaves, under `tuning.modulation = pitch`, and of the tuning's under
    /// `keys`; at the speed of its TIME, and none at TIME 0 or below.
    fn glide(&self, configuration: &Configuration, at: Instant, keys: f64) -> Portamento {
        let Some(speed) = self.speed else {
            return Portamento::Still;
        };
        let rate = configuration.sample_rate;
        if self.glissando {
            return Portamento::Glissando(Glissando::new(at, keys, speed, rate));
        }
        Portamento::Glide(match configuration.modulation {
            Modulation::Pitch => Glide::new(at, keys / 12.0, speed, Unit::Octaves, rate),
            Modulation::Keys => Glide::new(at, keys, speed, Unit::Keys, rate),
        })
    }

    /// How far such a glide has to go from one key to another, in the tuning's keys with
    /// glissando and under `tuning.modulation = keys`, and otherwise in those of 12-TET's scale at
    /// the two keys' pitches.
    fn apart(&self, configuration: &Configuration, from: Place<'_>, to: Place<'_>) -> f64 {
        finite(if self.glissando || configuration.modulation == Modulation::Keys {
            from.key() - to.key()
        } else {
            from.measured() - to.measured()
        })
    }

    /// The glide with which a voice's pitch goes on at an instant from where its
    /// portamento has left it toward another target, a key after transposition
    /// (MATH §7.3): a glissando keeps its progress, its glide and its key heard
    /// moved by the change of target; otherwise the glide starts from the pitch
    /// there, the key heard where a glissando was turned off, as [`Toward::glide`] gives it.
    /// None at TIME 0 or below, nor for a voice that has had no note.
    fn moved(
        &self,
        configuration: &Configuration,
        at: Instant,
        voice: &Voice,
        context: &Context<'_>,
        to: Place<'_>,
    ) -> Portamento {
        let place = Place::new(voice.transposed(), context.tuning);
        match voice.portamento(at, context) {
            Some(_) if self.speed.is_none() => Portamento::Still,
            None => Portamento::Still,
            Some(Portamento::Glissando(mut glissando)) if self.glissando => {
                glissando.retarget(at, finite(place.key() - to.key()), place);
                Portamento::Glissando(glissando)
            }
            Some(portamento) if self.glissando => {
                let from = finite(place.key() + portamento.reached(at, place));
                self.glide(configuration, at, finite(from - to.key()))
            }
            Some(_) => voice.heard(at, context).map_or(Portamento::Still, |from| {
                let to = match configuration.modulation {
                    Modulation::Pitch => to.measured(),
                    Modulation::Keys => to.key(),
                };
                self.glide(configuration, at, finite(from - to))
            }),
        }
    }
}

/// A vector of so many copies of a value, its memory taken now, or the refusal
/// where it cannot be had.
fn zeros<T: Clone>(count: usize, value: T) -> Result<Vec<T>, Refusal> {
    room::filled(count, value).ok_or(Refusal::Memory)
}

/// A part's slots, `voice.count` of them and as many more behind them (MATH §13.2), each with
/// a voice that has had no note (§13.1), and with room for a note's own patch:
/// [`Refusal::Memory`] where the memory cannot be had.
fn slots(configuration: &Configuration, patch: &CompiledPatch) -> Result<Slots, Refusal> {
    let count = configuration.voice_count.checked_mul(2).ok_or(Refusal::Memory)?;
    let slots = room::each(count, || {
        let voice = Voice::new(configuration.operators, Instant::at(0))?;
        Some(Slot::new(voice, patch.copied(configuration)?))
    });
    Slots::new(slots.ok_or(Refusal::Memory)?)
}

/// What every part's voices take from the engine but its configuration.
#[derive(Debug, Clone)]
struct Shared {
    /// The tuning, 12-TET until its player gives another (MATH §2.1).
    tuning: Tuning,
    /// The master tune in octaves (MATH §2.4).
    master_tune: f64,
    /// The output's gain (MATH §14).
    gain: Way,
}

/// The engine (MATH §0.3, §13, §14): the configuration that it was prepared
/// with, its parts, and the sample that it computes next.
#[derive(Debug, Clone)]
pub struct Engine {
    /// Its configuration, fixed when it is prepared.
    configuration: Configuration,
    /// What its voices take from it beside that.
    shared: Shared,
    /// Its parts, `part.count` of them.
    parts: Vec<PartState>,
    /// The sample that it comes to next, from 0.
    sample: u64,
    /// The outputs that are whole, one for each of the host's samples in a quantum, from the last sample of the one
    /// before on: those that the samples up to this one's last but one give.
    ready: Vec<f64>,
    /// What its voices' sound is spread onto.
    grid: Grid,
    /// Where its voices' laws are worked out, of as many as go on side by side.
    desks: Vec<Desk>,
    /// Where the steps of these voices' loops are worked out.
    steps: Steps,
    /// The voices that are still to go on, each how much it asked for last, its part and its slot, with
    /// room for all.
    queue: Vec<(u64, usize, usize)>,
    /// How many voices sound, as the pool of MATH §13.1 counts them.
    pool: usize,
    /// The order of the notes that have started and the keys that have been
    /// released, which the stealing policies compare.
    order: u64,
    /// How many notes it has been given ([`Played`]).
    given: u64,
}

impl Engine {
    /// An engine prepared in settings at a host rate, as
    /// [`Engine::prepared`] prepares it in their configuration.
    ///
    /// # Errors
    ///
    /// The configuration's refusal (`Configuration::new`), or
    /// [`Engine::prepared`]'s.
    pub fn new(settings: &Settings, host_rate: f64, parts: &[part::Part]) -> Result<Self, Refusal> {
        Self::prepared(Configuration::new(settings, host_rate)?, parts)
    }

    /// An engine prepared in a configuration as it is, its parts from those
    /// given in their order, those not given as they start (MATH §13.5), the
    /// first on and every other off, and those beyond `part.count` left out:
    /// every part's `voice.count` slots and their voices, and the output's
    /// kernel and its grid, taken now, as the engine is prepared and never on
    /// the audio thread (MATH §11.1, §13.1). It plays in 12-TET with
    /// A4 at `tuning.a4_hz` until a [`Kind::Tuning`] gives it another tuning, as that of
    /// Scala's files under `tuning.source = scala`, which its first sample can bring.
    ///
    /// # Errors
    ///
    /// [`Refusal::Memory`] where the memory cannot be had.
    pub fn prepared(configuration: Configuration, parts: &[part::Part]) -> Result<Self, Refusal> {
        let grid = Grid::new(configuration.kernel_half(), configuration.division).map_err(|_| Refusal::Memory)?;
        let mut index = 0;
        let built = room::each(configuration.part_count, || {
            let compiled = match parts.get(index) {
                Some(given) => CompiledPart::new(given, &configuration),
                None => CompiledPart::new(&part::Part::initial(index == 0), &configuration),
            };
            let streams = Streams::of(configuration.lfo_seed, u64::try_from(index).unwrap_or(u64::MAX));
            let slots = slots(&configuration, &compiled.patch).ok()?;
            let controls = Controls::new(compiled, streams, &configuration)?;
            let mono = Mono {
                keys: room::empty(256 * 128)?,
                up: None,
                sounding: None,
                slot: 0,
            };
            index += 1;
            Some(PartState { controls, slots, mono })
        });
        let parts = built.ok_or(Refusal::Memory)?;
        let slots: usize = parts.iter().map(|part| part.slots.len()).sum();
        let desks = room::each(slots.clamp(1, SIDE), || {
            Desk::new(
                configuration.operators,
                configuration.kernel_half(),
                count_f64(configuration.division),
            )
        });
        Ok(Self {
            shared: Shared {
                tuning: Tuning::equal(configuration.a4_hz),
                master_tune: 0.0,
                gain: Way::still(configuration.output_gain),
            },
            desks: desks.ok_or(Refusal::Memory)?,
            steps: Steps::new(configuration.operators).ok_or(Refusal::Memory)?,
            queue: room::empty(slots).ok_or(Refusal::Memory)?,
            ready: room::filled(grid.samples(), 0.0).ok_or(Refusal::Memory)?,
            grid,
            configuration,
            parts,
            sample: 0,
            pool: 0,
            order: 0,
            given: 0,
        })
    }

    /// Takes it back to where its preparation left it (MATH §0.3): its first
    /// sample to come, no voice sounding and nothing left to sound, every
    /// controller at rest, its LFOs and its random streams at their start, with
    /// the parts, the tuning, the master tune, the gain that the output goes to and
    /// the configuration as they are, so that it renders what an engine just
    /// prepared with them does. It allocates and frees nothing: a host may ask for
    /// it on the audio thread.
    pub fn reset(&mut self) {
        let Self {
            configuration,
            shared,
            parts,
            sample,
            ready,
            grid,
            // Working room, written before it is read.
            desks: _,
            steps: _,
            queue: _,
            pool,
            order,
            given,
        } = self;
        for part in parts.iter_mut() {
            part.reset(configuration);
        }
        shared.gain = Way::still(shared.gain.target());
        *sample = 0;
        ready.fill(0.0);
        grid.reset();
        *pool = 0;
        *order = 0;
        *given = 0;
    }

    /// Its configuration.
    #[must_use]
    pub const fn configuration(&self) -> &Configuration {
        &self.configuration
    }

    /// The host's sample that it comes to next, from 0.
    #[must_use]
    pub const fn sample(&self) -> u64 {
        self.sample
    }

    /// The instant of that sample.
    #[must_use]
    pub fn now(&self) -> Instant {
        Instant::of(self.sample, self.configuration.division)
    }

    /// The output's latency in samples (MATH §11.1), which the host is told: the output of that
    /// sample is the first that its input's first sample is the instant of.
    #[must_use]
    pub fn latency(&self) -> u64 {
        u64::try_from(self.grid.latency()).unwrap_or(u64::MAX)
    }

    /// The latency that an engine of a configuration has if it can be prepared, for a host that asks
    /// before there is one: the output's kernel is not made for it. The largest there is where no count
    /// holds it.
    #[must_use]
    pub fn latency_of(configuration: &Configuration) -> u64 {
        let reach = Kernel::reach_at(configuration.kernel_half());
        let latency = reach
            .and_then(|reach| Grid::latency_of(reach, configuration.division))
            .and_then(|latency| u64::try_from(latency).ok());
        latency.unwrap_or(u64::MAX)
    }

    /// The output's kernel (MATH §12.9).
    #[must_use]
    pub const fn kernel(&self) -> &Kernel {
        self.grid.kernel()
    }

    /// Whether nothing of it moves but the count of its samples, and its output gives 0,
    /// until an event comes: it is silent, and every line on which a number goes to a new value
    /// has ended (MATH §0.8, §7.1), so that a note that comes to it later finds none on its way.
    #[must_use]
    pub fn quiet(&self) -> bool {
        let at = self.now();
        self.silent() && !self.shared.gain.moves(at) && !self.parts.iter().any(|part| part.controls.moves(at))
    }

    /// Lets so many samples go by of which nobody asks for the output, where that gives 0 (MATH
    /// §13.4), as a render of them without an event would; where it does not, none go by.
    pub fn pass(&mut self, samples: u64) {
        if self.silent() {
            self.sample = self.sample.saturating_add(samples);
        }
    }

    /// Whether its output gives 0 until an event comes (MATH §13.4): every slot of every part
    /// rests, and nothing of what the voices have given is left for the output.
    fn silent(&self) -> bool {
        self.parts.iter().all(|part| part.slots.rest())
            && self.grid.is_silent()
            && self.ready.iter().all(|output| *output == 0.0)
    }

    /// How many of a part's slots are awake (MATH §13.4), as MATH §16's suites
    /// read it: those whose voices sound, and those that the last sample's events
    /// changed; 0 beyond the parts.
    #[must_use]
    pub fn awake(&self, part: usize) -> usize {
        self.parts.get(part).map_or(0, |part| part.slots.awake())
    }

    /// How many voices sound, as the pool of MATH §13.1 counts them: those
    /// whose notes have not ended and that no other part has taken.
    #[must_use]
    pub const fn sounding(&self) -> usize {
        self.pool
    }

    /// The note that started last of those that sound; none where none sounds.
    #[must_use]
    pub fn newest(&self) -> Option<Newest> {
        let slots = self
            .parts
            .iter()
            .enumerate()
            .flat_map(|(part, held)| held.slots.awakes().map(move |(slot, held)| (part, slot, held)));
        let (part, slot, held) = slots
            .filter(|(.., held)| held.playing())
            .max_by_key(|(.., held)| held.started)?;
        let (now, context) = (self.now(), self.context_of(part, slot)?);
        Some(Newest {
            part,
            slot,
            pitch: held.voice.pitch(now, &context)?,
            pitch_envelope: held.voice.pitch_envelope(now, &context),
            since: held.since,
            until: held.until,
        })
    }

    /// Writes what each operator of the voice in a part's slot does at the instant of the next sample,
    /// as far as there are places, in which one that the voice does not have is silent.
    pub fn work(&self, part: usize, slot: usize, operators: &mut [Working]) {
        operators.fill(Working::SILENT);
        let voice = self.voice(part, slot).zip(self.context_of(part, slot));
        if let Some((voice, context)) = voice {
            voice.working(self.now(), &context, |k, working| {
                if let Some(own) = operators.get_mut(k) {
                    *own = working;
                }
            });
        }
    }

    /// Raises the gain of each of these operators to the greatest that it has among the notes that
    /// sound in a part, at the instant of the next sample.
    pub fn raise_gains(&self, part: usize, operators: &mut [Working]) {
        let slots = self.parts.get(part).into_iter().flat_map(|held| held.slots.awakes());
        for (slot, held) in slots.filter(|(_, held)| held.playing()) {
            if let Some(context) = self.context_of(part, slot) {
                held.voice.working(self.now(), &context, |k, working| {
                    if let Some(most) = operators.get_mut(k) {
                        most.gain = most.gain.at_least(working.gain);
                    }
                });
            }
        }
    }

    /// The voice in a part's slot, none beyond them.
    #[must_use]
    pub fn voice(&self, part: usize, slot: usize) -> Option<&Voice> {
        self.parts.get(part)?.slots.get(slot).map(|slot| &slot.voice)
    }

    /// The voice in a part's slot as it is at an instant of the quantum of the next sample, with
    /// the events up to that sample, as MATH §16's suites read its probes: a copy, taken on from
    /// where the voice has come to. None beyond the slots, and where it has passed the instant or
    /// the instant lies beyond the quantum.
    #[must_use]
    pub fn voice_at(&self, part: usize, slot: usize, at: Instant) -> Option<Voice> {
        let held = self.parts.get(part)?.slots.get(slot)?;
        let quantum = Quantum::of(self.now().sample());
        let since = at.samples_since(Instant::at(quantum.start()));
        if !(held.now..=Quantum::END).contains(&since) {
            return None;
        }
        let (mut voice, mut desk, mut left) = (held.voice.clone(), self.desks.first()?.clone(), held.left);
        let span = (held.now, quantum.place(at));
        voice.sound(
            quantum,
            span,
            &self.context_of(part, slot)?,
            (&mut desk, &mut left),
            |_, _| {},
        );
        Some(voice)
    }

    /// Whether the voice in a part's slot fades out, taken by another part
    /// (MATH §13.2).
    #[must_use]
    pub fn fading(&self, part: usize, slot: usize) -> bool {
        self.parts
            .get(part)
            .and_then(|part| part.slots.get(slot))
            .is_some_and(|slot| slot.fading.is_some())
    }

    /// What a part's voices take from it now, as its voices' probes read
    /// them; none beyond the parts.
    #[must_use]
    pub fn context(&self, part: usize) -> Option<Context<'_>> {
        let part = self.parts.get(part)?;
        Some(part.controls.context(&self.configuration, &self.shared))
    }

    /// What the voice in a part's slot takes from the part now, its note's own patch in
    /// the place of the part's where it plays one; none beyond them.
    #[must_use]
    pub fn context_of(&self, part: usize, slot: usize) -> Option<Context<'_>> {
        let slot = self.parts.get(part)?.slots.get(slot)?;
        Some(slot.kept.context(&self.context(part)?))
    }

    /// Renders a block of host samples into the output's channels, the events
    /// that come with it acting each at its sample, in their order (MATH
    /// §0.3): under `output.channels = stereo` each part's sum at the centre
    /// goes to both of the first two channels given, and under `mono` to the
    /// first (§14). The block runs as long as the shortest channel given. An
    /// event whose sample is not one of the block's acts at the block's end,
    /// the instant at which the next block begins, as does every event of a
    /// block of no samples; and one that comes after an event of a later sample
    /// acts at that later sample. The compiled parts that come with the block
    /// are those that its [`Kind::Patch`] events name, each of which leaves the
    /// part's previous one in its place.
    ///
    /// The outputs come a latency after the instants that they are of ([`Engine::latency`]).
    /// Samples up to the next event in which nothing sounds and the output holds nothing are 0,
    /// and are passed over together (§13.4).
    pub fn render(&mut self, events: &[Event], patches: &mut [CompiledPart], outputs: &mut [&mut [f64]]) {
        self.render_notes(events, patches, outputs, &mut |_: Ended| {});
    }

    /// Renders a block as [`Engine::render`] does, asking whoever gives it its events for
    /// those that act at the block's first sample, after the ones given here that act there
    /// ([`Player::event`]), and for what each note has of its own ([`Player::own`]), and
    /// telling it the end of each note at the host sample where it ends (MATH §13.3), in the
    /// order in which they end.
    pub fn render_notes(
        &mut self,
        events: &[Event],
        patches: &mut [CompiledPart],
        outputs: &mut [&mut [f64]],
        player: &mut dyn Player,
    ) {
        let mut caller = Caller { offset: 0, player };
        let length = outputs.iter().map(|channel| channel.len()).min().unwrap_or(0);
        let channels = match self.configuration.channels {
            Channels::Stereo => 2,
            Channels::Mono => 1,
        };
        let place = |event: &Event| usize::try_from(event.offset).map_or(length, |offset| offset.min(length));
        let (mut next, mut index) = (0, 0);
        // The player's next event, at the block's first sample.
        let mut waiting = caller.player.event();
        loop {
            caller.offset = u32::try_from(index).unwrap_or(u32::MAX);
            let at = self.now();
            while let Some(event) = events.get(next)
                && place(event) <= index
            {
                self.happen((&event.kind, event.over), at, patches, &mut caller);
                next += 1;
            }
            while let Some(event) = waiting {
                self.happen((&event.kind, event.over), at, patches, &mut caller);
                waiting = caller.player.event();
            }
            if index == length {
                return;
            }
            // The samples up to the next event, and no further than the quantum goes where
            // something sounds.
            let until = events.get(next).map_or(length, place);
            let mut run = until - index;
            if self.silent() {
                for channel in outputs.iter_mut().take(channels) {
                    if let Some(silence) = channel.get_mut(index..until) {
                        silence.fill(0.0);
                    }
                }
            } else {
                let samples = self.ready.len();
                let place = u64::try_from(samples).map_or(0, |samples| self.sample % samples);
                let place = usize::try_from(place).unwrap_or(0);
                run = run.min(samples - place);
                for step in 0..run {
                    // An output of this quantum's last sample is whole once that has come.
                    let place = (place + step + 1) % samples;
                    if place == 0 {
                        caller.offset = u32::try_from(index + step).unwrap_or(u32::MAX);
                        self.finish(&mut caller);
                    }
                    for channel in outputs.iter_mut().take(channels) {
                        if let Some(slot) = channel.get_mut(index + step) {
                            *slot = self.ready[place];
                        }
                    }
                }
            }
            self.sample = self.sample.saturating_add(u64::try_from(run).unwrap_or(u64::MAX));
            index += run;
        }
    }

    /// Takes the voices that it is told to on to a place in the quantum of its next sample:
    /// whether a note has ended on the way. As many go on side by side as there are desks, one on each,
    /// so that the steps of their loops can be taken together.
    fn sound(&mut self, until: f64, reaches: impl Fn(usize, &CompiledPart, &Slot) -> bool) -> bool {
        let quantum = Quantum::of(self.now().sample());
        let Self {
            configuration,
            shared,
            parts,
            desks,
            steps,
            queue,
            grid,
            pool,
            ..
        } = self;
        queue.clear();
        for (index, part) in parts.iter_mut().enumerate() {
            let PartState { controls, slots, .. } = part;
            slots.each(|place, slot| {
                if !slot.free() && slot.now < until && reaches(index, &controls.compiled, slot) {
                    queue.push((slot.asked, index, place));
                }
            });
        }
        // Those that ask for the most go first, so that others fill the places beside them.
        queue.sort_unstable();
        let mut next = || queue.pop().map(|(_, part, slot)| (part, slot));
        let mut under = [None; SIDE];
        let mut ended = false;
        loop {
            for (under, desk) in under.iter_mut().zip(desks.iter_mut()) {
                if desk.waiting().is_some() {
                    continue;
                }
                // One voice after another, up to one that waits.
                while let Some((part, place)) = under.take().or_else(&mut next) {
                    let PartState { controls, slots, .. } = &mut parts[part];
                    let context = controls.context(configuration, shared);
                    let Some(slot) = slots.at(place) else {
                        continue;
                    };
                    if !slot.go_on(quantum, until, &context, (desk, grid)) {
                        *under = Some((part, place));
                        break;
                    }
                    if slot.free() {
                        *pool = pool.saturating_sub(usize::from(slot.is_over()));
                        ended = true;
                    }
                }
            }
            if !steps.take(desks.iter_mut().filter_map(Desk::waiting)) {
                return ended;
            }
        }
    }

    /// Ends the quantum of its next sample: takes every voice to its end, and the outputs that
    /// are whole then from the grid.
    fn finish(&mut self, caller: &mut Caller<'_>) {
        if self.sound(Quantum::END, |_, _, _| true) {
            self.leave(caller);
        }
        self.grid.give(&mut self.ready);
        let quantum = Quantum::of(self.now().sample());
        let at = Instant::at(quantum.start().saturating_add(Quantum::LENGTH));
        let panels = self.configuration.max_panels;
        for part in &mut self.parts {
            part.controls.rest(at);
            part.controls.lfo.settle(at);
            part.slots.settle(|slot| {
                slot.kept.rest(at);
                slot.asked = panels.saturating_sub(slot.left);
                (slot.now, slot.left) = (0.0, panels);
                slot.free()
            });
        }
    }

    /// An event at an instant, the voices that it changes taken up to there first.
    fn happen(
        &mut self,
        (kind, over): (&Kind, Option<f64>),
        at: Instant,
        patches: &mut [CompiledPart],
        caller: &mut Caller<'_>,
    ) {
        let place = Quantum::of(at.sample()).place(at);
        if self.sound(place, |part, compiled, slot| kind.reaches(part, compiled, slot)) {
            self.leave(caller);
        }
        self.act((kind, over), at, patches, caller);
    }

    /// Has an event act at an instant.
    fn act(
        &mut self,
        (kind, over): (&Kind, Option<f64>),
        at: Instant,
        patches: &mut [CompiledPart],
        caller: &mut Caller<'_>,
    ) {
        // In the engine's samples.
        let over = over.map(|over| over / count_f64(self.configuration.division));
        let pace = over.map_or_else(|| Pace::own(&self.configuration), Pace::hosted);
        let from = (at, pace);
        match *kind {
            Kind::NoteOn {
                channel,
                key,
                velocity,
                id,
            } => {
                let note = Played {
                    channel,
                    key,
                    id,
                    place: self.given,
                };
                self.given = self.given.saturating_add(1);
                self.start_note(note, velocity, at, caller);
            }
            Kind::NoteOff { ref notes } => self.release_notes(notes, at, caller),
            Kind::Choke { ref notes } => self.choke_notes(notes, at, caller),
            Kind::Controller {
                to,
                controller,
                position,
            } => {
                for part in self.reached(to) {
                    let PartState { controls, slots, .. } = part;
                    controls.move_to(controller, position, from);
                    slots.each(|_, slot| slot.settle(controls));
                }
            }
            Kind::Bend { to, position } => {
                for part in self.reached(to) {
                    part.controls.bend_to(position, from);
                }
            }
            Kind::PartVolume { to, position } => {
                for part in self.reached(to) {
                    part.controls.volume.turn(at, position, pace);
                }
            }
            Kind::Expression { to, position } => {
                for part in self.reached(to) {
                    part.controls.expression.turn(at, position, pace);
                }
            }
            Kind::Portamento { to, on } => {
                for part in self.reached(to) {
                    part.controls.foot = on;
                }
            }
            Kind::Sustain { to, on } => {
                for part in 0..self.parts.len() {
                    if to.reaches(part, &self.parts[part].controls.compiled) {
                        self.sustain(part, on, at);
                    }
                }
            }
            Kind::PerNote { ref notes, keys } => self.pitch_notes(notes, None, keys, from),
            Kind::Pitch { ref notes, pitch, keys } => self.pitch_notes(notes, Some(pitch), keys, from),
            Kind::NoteController {
                ref notes,
                controller,
                position,
            } => self.touch_notes(notes, controller, position, from),
            Kind::Volume { ref notes, volume } => {
                for part in &mut self.parts {
                    // A slot that plays is awake.
                    part.slots.each(|_, slot| {
                        if slot.named(notes) {
                            slot.voice.move_volume(at, volume, pace);
                        }
                    });
                }
            }
            Kind::Modulation { part, ref notes } => self.modulate(part, notes, from, caller),
            Kind::Gain { gain } => {
                // In a line of its own where a note sounds (MATH §14).
                let own = if self.parts.iter().any(PartState::plays) {
                    Pace::over(self.configuration.level_glide_s, &self.configuration)
                } else {
                    Pace::AT_ONCE
                };
                self.shared.gain.turn(at, gain, over.map_or(own, Pace::hosted));
            }
            Kind::A4 { hz } => self.set_a4(hz, from),
            Kind::MasterTune { cents } => self.tune(cents, from),
            Kind::Tuning => self.retune(from, caller),
            Kind::Patch { part, index } | Kind::Values { part, index } => {
                let pace = matches!(kind, Kind::Values { .. }).then_some(pace);
                if let Some(given) = patches.get_mut(index) {
                    self.exchange(part, given, (at, pace), caller);
                } else if let Some(mut given) = caller.player.compiled(index) {
                    self.exchange(part, &mut given, (at, pace), caller);
                    caller.player.replaced(index, given);
                }
            }
        }
    }

    /// The parts that an event of a controller reaches.
    fn reached(&mut self, to: To) -> impl Iterator<Item = &mut PartState> {
        self.parts
            .iter_mut()
            .enumerate()
            .filter(move |(index, part)| to.reaches(*index, &part.controls.compiled))
            .map(|(_, part)| part)
    }

    /// A note's start at an instant in each part that takes it (MATH §13.2, §13.5) and in
    /// which its key has a pitch (§2.1), in the order of the parts; one that none has taken
    /// ends there.
    fn start_note(&mut self, note: Played, velocity: f64, at: Instant, caller: &mut Caller<'_>) {
        let key = self.key(&note, caller);
        for part in 0..self.parts.len() {
            let takes = self.parts[part].controls.compiled.takes(note.channel, nearest(key));
            if takes && self.sounds(part, &note, at, caller) {
                self.note_on(part, (note, key), velocity, at, caller);
            }
        }
        self.over(note, caller);
    }

    /// The key at which a note sounds, before a part's transposition (MATH §2.1): its own, or
    /// the one at which the tuning has the pitch that it has in the place of its key's
    /// ([`Player::pitch`]).
    fn key(&self, note: &Played, caller: &mut Caller<'_>) -> f64 {
        let own = || f64::from(note.key.get());
        let pitch = caller.player.pitch(note);
        pitch.map_or_else(own, |pitch| self.shared.tuning.key(pitch))
    }

    /// The release of the notes that an event names (MATH §4.5, §7.3), those of them whose
    /// keys are down.
    fn release_notes(&mut self, notes: &Notes, at: Instant, caller: &mut Caller<'_>) {
        for part in 0..self.parts.len() {
            if self.parts[part].controls.compiled.patch.function.mono {
                self.mono_off(part, notes, false, at, caller);
                continue;
            }
            for slot in 0..self.parts[part].slots.len() {
                let held = &self.parts[part].slots[slot];
                if held.down && held.named(notes) {
                    self.release(part, slot, at);
                }
            }
        }
    }

    /// The choke of the notes that an event names (MATH §13.3): each of their voices fades
    /// out, but for a mono part's that goes on to another key that the part holds.
    fn choke_notes(&mut self, notes: &Notes, at: Instant, caller: &mut Caller<'_>) {
        for part in 0..self.parts.len() {
            if self.parts[part].controls.compiled.patch.function.mono {
                self.mono_off(part, notes, true, at, caller);
            }
            for slot in 0..self.parts[part].slots.len() {
                if self.parts[part].slots[slot].named(notes) {
                    self.fade(part, slot, at);
                }
            }
        }
    }

    /// The per-note pitch, in keys, of the notes that an event at an instant names (MATH
    /// §2.4), of the voices that play them, from their own keys or from a pitch in the place
    /// of those (§2.1), to which it moves from there on (§7.1).
    fn pitch_notes(&mut self, notes: &Notes, pitch: Option<f64>, keys: f64, (at, pace): (Instant, Pace)) {
        let Self {
            configuration,
            shared,
            parts,
            ..
        } = self;
        for part in parts.iter_mut() {
            let PartState { controls, slots, .. } = part;
            let context = controls.context(configuration, shared);
            // A slot that plays is awake.
            slots.each(|_, slot| {
                if slot.named(notes) {
                    let (voice, context) = slot.voiced(&context);
                    let from = |pitch: f64| {
                        let key = voice.note().map_or(0.0, |note| note.key);
                        match configuration.modulation {
                            Modulation::Pitch => 12.0 * finite(pitch - context.tuning.pitch(key)),
                            Modulation::Keys => context.tuning.key(pitch) - key,
                        }
                    };
                    let to = finite(pitch.map_or(0.0, from) + keys);
                    voice.set_per_note(to, &context);
                    slot.kept.per_note.turn(at, to, pace);
                    slot.kept.look(&controls.compiled.patch.function, at);
                }
            });
        }
    }

    /// The position of a controller of their own of the notes that an event at an instant
    /// names, of the voices that play them, to which it moves from there on (MATH §7.1).
    fn touch_notes(&mut self, notes: &Notes, controller: Controller, position: f64, (at, pace): (Instant, Pace)) {
        for PartState { controls, slots, .. } in &mut self.parts {
            slots.each(|_, slot| {
                if slot.named(notes)
                    && let Some(way) = slot.kept.positions.get_mut(controller.index())
                {
                    way.turn(at, position, pace);
                    slot.kept.look(&controls.compiled.patch.function, at);
                    slot.settle(controls);
                }
            });
        }
    }

    /// The patches of the notes that an event names in a part, at an instant from which
    /// their voices play them ([`Voice::change`]).
    fn modulate(&mut self, part: usize, notes: &Notes, (at, pace): (Instant, Pace), caller: &mut Caller<'_>) {
        let Self {
            configuration,
            shared,
            parts,
            ..
        } = self;
        let Some(PartState { controls, slots, .. }) = parts.get_mut(part) else {
            return;
        };
        let context = controls.context(configuration, shared);
        slots.each(|_, slot| {
            if slot.named(notes)
                && let Some(note) = slot.note
            {
                let patch = caller.player.own(part, &note).patch;
                slot.change(at, (patch, Some(pace)), &context, (&context, controls));
            }
        });
    }

    /// The master tune, in cents, from an instant on, which every part gives its voices.
    fn tune(&mut self, cents: f64, (at, pace): (Instant, Pace)) {
        let master_tune = core::mem::replace(&mut self.shared.master_tune, finite(cents / 1200.0));
        for PartState { controls, slots, .. } in &mut self.parts {
            let mut hosted = core::mem::replace(&mut controls.hosted, Paths::NONE);
            let new = controls.context(&self.configuration, &self.shared);
            hosted.follow((at, pace), (&Context { master_tune, ..new }, &new));
            controls.hosted = hosted;
            let new = controls.context(&self.configuration, &self.shared);
            let previous = Context { master_tune, ..new };
            // A slot that plays is awake, and no other takes anything of it.
            slots.each(|_, slot| slot.follow(at, &previous, (&new, Some(pace)), controls));
        }
    }

    /// The player's tuning in the place of the one in use at an instant (MATH §2.1): every
    /// voice's pitch takes it there, its phases going on, and with it what goes by the pitch,
    /// the rates' key and the scaling key of `scaling.key = pitch` ([`Voice::change`]).
    fn retune(&mut self, from: (Instant, Pace), caller: &mut Caller<'_>) {
        let Some(given) = caller.player.tuning() else {
            return;
        };
        core::mem::swap(&mut self.shared.tuning, given);
        self.take_tuning(given, from);
    }

    /// `tuning.a4_hz` at an instant (MATH §2.1), which moves what goes by it as a new tuning
    /// does.
    fn set_a4(&mut self, hz: f64, from: (Instant, Pace)) {
        if !(hz > 0.0 && hz.is_finite()) {
            return;
        }
        // A tuning has no memory of its own ([`Tuning`]).
        let old = self.shared.tuning.clone();
        self.shared.tuning.set_a4(hz);
        self.take_tuning(&old, from);
    }

    /// Takes every voice from an old tuning to the one in use at an instant.
    fn take_tuning(&mut self, old: &Tuning, (at, pace): (Instant, Pace)) {
        for PartState { controls, slots, .. } in &mut self.parts {
            let mut hosted = core::mem::replace(&mut controls.hosted, Paths::NONE);
            let new = controls.context(&self.configuration, &self.shared);
            hosted.follow((at, pace), (&Context { tuning: old, ..new }, &new));
            controls.hosted = hosted;
            let new = controls.context(&self.configuration, &self.shared);
            let previous = Context { tuning: old, ..new };
            for index in 0..slots.len() {
                if slots[index].voice.note().is_some()
                    && let Some(slot) = slots.wake(index)
                {
                    slot.follow(at, &previous, (&new, Some(pace)), controls);
                }
            }
        }
    }

    /// Whether a note sounds in a part (MATH §2.1): where the tuning gives its key after
    /// transposition a pitch, or that key lies between two, or the note has a pitch of its
    /// own.
    fn sounds(&self, part: usize, note: &Played, at: Instant, caller: &mut Caller<'_>) -> bool {
        let tuning = &self.shared.tuning;
        tuning.full() || caller.player.pitch(note).is_some() || {
            let own = caller.player.own(part, note);
            let context = self.parts[part].controls.context(&self.configuration, &self.shared);
            let toward = Toward::starting(&own.of(&context), at);
            let place = toward.place(f64::from(note.key.get()), &self.configuration, tuning);
            tuning.sounds(place.key())
        }
    }

    /// A part's new compiled patch at an instant, the compiled part given
    /// exchanged with the part's own (MATH §0.3, §4.7,
    /// §6.5, §7.3, §8.3, §13.5): the controllers' depths and the bend from the
    /// new function data, the part's LFO at a new speed or DELAY, each of its
    /// voices changed as [`Voice::change`] says, or as [`Voice::turn`] where it brings new
    /// values and no whole patch, and, at a change between poly
    /// and mono, its voices released as their keys' releases would release
    /// them and its held keys and legato's direction forgotten. Nothing where
    /// the part lies beyond those there are.
    fn exchange(
        &mut self,
        part: usize,
        given: &mut CompiledPart,
        (at, pace): (Instant, Option<Pace>),
        caller: &mut Caller<'_>,
    ) {
        let Some(state) = self.parts.get_mut(part) else {
            return;
        };
        let sounds = state.plays();
        let PartState { controls, slots, .. } = state;
        let (before, bend) = (controls.depths, controls.bend);
        core::mem::swap(&mut controls.compiled, given);
        controls.settle();
        controls.look(at);
        let old: &CompiledPart = given;
        // The part's LFO takes new values along a host's lines, or in its own where a note sounds.
        let (was, is) = (&old.patch.lfo, &controls.compiled.patch.lfo);
        if let Some(pace) = pace {
            let line = if pace.hosted || sounds { pace } else { Pace::AT_ONCE };
            if !same(was.speed, is.speed) {
                controls.lfo.set_speed(at, is.speed, line);
            }
            if !same(was.delay, is.delay) {
                controls.lfo.set_delay(at, is.delay, line);
            }
        } else {
            controls.lfo.take(at, None, (is.speed, is.delay));
        }
        let mut hosted = core::mem::replace(&mut controls.hosted, Paths::NONE);
        if let Some(pace) = pace {
            let new = controls.context(&self.configuration, &self.shared);
            let previous = Context {
                patch: &old.patch,
                note_shift: old.note_shift,
                ..new
            };
            hosted.follow((at, pace), (&previous, &new));
        } else {
            hosted.leave(controls.compiled.patch.operators.len());
        }
        controls.hosted = hosted;
        let switched = old.patch.function.mono != controls.compiled.patch.function.mono;
        let new = controls.context(&self.configuration, &self.shared);
        let previous = Context {
            patch: &old.patch,
            note_shift: old.note_shift,
            depths: before,
            bend,
            ..new
        };
        // A voice that has had no note takes nothing of it, and one that plays a patch of
        // its note's own takes that anew.
        for index in 0..slots.len() {
            if slots[index].voice.note().is_some()
                && let Some(slot) = slots.wake(index)
            {
                slot.kept.look(&controls.compiled.patch.function, at);
                let asked = slot.note.filter(|_| slot.kept.plays && slot.playing());
                if let Some(note) = asked {
                    let patch = caller.player.own(part, &note).patch;
                    slot.change(at, (patch, pace), &previous, (&new, controls));
                } else {
                    slot.follow(at, &previous, (&new, pace), controls);
                }
            }
        }
        if switched {
            for slot in 0..self.parts[part].slots.len() {
                let held = &self.parts[part].slots[slot];
                if held.playing() && held.down {
                    self.release(part, slot, at);
                }
            }
            self.parts[part].mono.sounding = None;
            self.parts[part].mono.slot = 0;
            while let Some(held) = self.parts[part].mono.keys.pop() {
                self.over(held.note, caller);
            }
        }
    }

    /// A note's start in a part at an instant (MATH §13.2): a key pressed
    /// again while its voice sounds ([`Played::again`]) restarts that voice
    /// under `voice.retrigger = same-voice`, the one that started last where
    /// there are several, and under `new-voice` releases it if its key was still
    /// down and takes a voice as any note does.
    fn note_on(
        &mut self,
        part: usize,
        (note, key): (Played, f64),
        velocity: f64,
        at: Instant,
        caller: &mut Caller<'_>,
    ) {
        if self.parts[part].controls.compiled.patch.function.mono {
            self.mono_on(part, (note, key), velocity, at, caller);
            return;
        }
        let again = {
            let slots = &self.parts[part].slots;
            (0..slots.len())
                .filter(|&k| slots[k].playing() && slots[k].note.is_some_and(|played| played.again(&note)))
                .max_by_key(|&k| slots[k].started)
        };
        let slot = match again {
            Some(slot) if self.configuration.retrigger == Retrigger::SameVoice => Some(slot),
            Some(slot) => {
                if self.parts[part].slots[slot].down {
                    self.release(part, slot, at);
                }
                self.take(part, at)
            }
            None => self.take(part, at),
        };
        if let Some(slot) = slot {
            let own = caller.player.own(part, &note);
            let portamento = self.poly_glide(part, slot, key, &own, at);
            let before = self.start(part, slot, (note, key), velocity, at, portamento, &own);
            if let Some(before) = before {
                self.over(before, caller);
            }
        }
    }

    /// The glide with which a poly part's note starts in a slot at an instant
    /// (MATH §7.3), where its foot switch is on and its TIME is not 0: under
    /// retain from the key of the part's previous key-on, the voices that the
    /// sustain pedal holds keeping their pitches; under follow from where the
    /// slot's glide has left it, every other voice of the part whose key is up,
    /// whether the pedal holds it, it releases or it is silent, gliding from
    /// where it is to the note's pitch. None otherwise, nor from a part or a
    /// slot that has had no note.
    fn poly_glide(&mut self, part: usize, slot: usize, key: f64, own: &Own<'_>, at: Instant) -> Portamento {
        let Self {
            configuration,
            shared,
            parts,
            ..
        } = self;
        let PartState { controls, slots, .. } = &mut parts[part];
        let context = controls.context(configuration, shared);
        let toward = Toward::starting(&own.of(&context), at);
        if !controls.foot || toward.speed.is_none() {
            return Portamento::Still;
        }
        let tuning = &shared.tuning;
        let target = toward.place(key, configuration, tuning);
        if !controls.compiled.patch.function.follow {
            return controls.previous.map_or(Portamento::Still, |from| {
                let keys = toward.apart(configuration, Place::new(from, tuning), target);
                toward.glide(configuration, at, keys)
            });
        }
        for other in (0..slots.len()).filter(|&other| other != slot) {
            let held = &slots[other];
            let up = held.voice.note().is_some() && held.fading.is_none() && !(held.playing() && held.down);
            if up && let Some(held) = slots.wake(other) {
                let (voice, context) = held.voiced(&context);
                let toward = Toward::of(&voice.there(&context));
                let target = toward.place(key, configuration, tuning);
                let portamento = toward.moved(configuration, at, voice, &context, target);
                voice.retarget(at, key, None, portamento, &context);
            }
        }
        let slot = &slots[slot];
        let context = slot.kept.context(&context);
        toward.moved(configuration, at, &slot.voice, &context, target)
    }

    /// A key pressed in a mono part at an instant (MATH §7.3): held, a key
    /// pressed again leaving its place first; with none held before it sounds
    /// with a key event in the slot of its voice, gliding under full time from
    /// the voice's last pitch while the foot switch is on; a second key sets
    /// the legato's direction, up where it lies at or above the first, and
    /// sounds; a further key sounds where it lies at or above the sounding one
    /// while the legato goes up, and below it while it goes down, and where it
    /// is the sounding one pressed again, so that the voice always plays a note
    /// whose key is held; each change of the sounding key while keys are held a
    /// legato, without a key event.
    fn mono_on(
        &mut self,
        part: usize,
        (note, key): (Played, f64),
        velocity: f64,
        at: Instant,
        caller: &mut Caller<'_>,
    ) {
        self.mono_let_go(part, |held| held.again(&note), caller);
        let mono = &mut self.parts[part].mono;
        if mono.keys.len() < mono.keys.capacity() {
            mono.keys.push(HeldKey { note, velocity });
        }
        let (count, sounding) = (mono.keys.len(), mono.sounding);
        let sounds = if count < 3 {
            // The first has no direction, and the second sets it.
            let first = mono.keys.first().map(|held| held.note).filter(|_| count == 2);
            let up = first.map(|first| key >= self.key(&first, caller));
            self.parts[part].mono.up = up;
            true
        } else {
            sounding.is_none_or(|sounding| {
                sounding.again(&note) || {
                    let sounding = self.key(&sounding, caller);
                    self.parts[part].mono.prefers(key, sounding)
                }
            })
        };
        if sounds {
            self.mono_sound(part, note, at, caller);
        }
    }

    /// The key that sounds after a release while a mono part holds keys (MATH §7.3): the
    /// highest of them where the legato goes up, the last pressed of equal keys, and the lowest
    /// where it goes down, the first pressed of equal keys; the last pressed where no direction
    /// is set ([`Mono::prefers`]).
    fn mono_next(&self, part: usize, caller: &mut Caller<'_>) -> Option<Played> {
        let mono = &self.parts[part].mono;
        let mut next: Option<(Played, f64)> = None;
        for held in &mono.keys {
            let key = self.key(&held.note, caller);
            if next.is_none_or(|(_, before)| mono.prefers(key, before)) {
                next = Some((held.note, key));
            }
        }
        next.map(|(note, _)| note)
    }

    /// Lets go of the keys of a mono part whose notes `goes` picks; whether there were
    /// any. The voice that plays one of them keeps its note until it plays another or
    /// ends.
    fn mono_let_go(&mut self, part: usize, goes: impl Fn(&Played) -> bool, caller: &mut Caller<'_>) -> bool {
        let mut gone = false;
        let mut place = 0;
        while let Some(held) = self.parts[part].mono.keys.get(place) {
            if goes(&held.note) {
                let held = self.parts[part].mono.keys.remove(place);
                self.over(held.note, caller);
                gone = true;
            } else {
                place += 1;
            }
        }
        gone
    }

    /// Notes released, or choked, in a mono part at an instant (MATH §7.3, §13.3): the
    /// keys that the event names leave; with others held the highest of them sounds where
    /// the legato goes up and the lowest where it goes down, in the voice that then plays
    /// it, one to which the tuning has come to give no pitch leaving with them (§2.1);
    /// with none held the voice is released, or held by the sustain pedal, but for a
    /// choke, which leaves it to [`Engine::choke_notes`].
    fn mono_off(&mut self, part: usize, notes: &Notes, choked: bool, at: Instant, caller: &mut Caller<'_>) {
        let gone = self.mono_let_go(part, |held| held.named(notes), caller);
        while gone
            && let Some(next) = self.mono_next(part, caller)
            && self.parts[part].mono.sounding != Some(next)
            && !self.sounds(part, &next, at, caller)
        {
            self.mono_let_go(part, |held| *held == next, caller);
        }
        let mono = &mut self.parts[part].mono;
        if mono.keys.is_empty() {
            let slot = mono.slot;
            if !choked && gone && mono.sounding.take().is_some() {
                self.release(part, slot, at);
            }
            return;
        }
        if gone
            && let Some(next) = self.mono_next(part, caller)
            && self.parts[part].mono.sounding != Some(next)
        {
            self.mono_sound(part, next, at, caller);
        }
    }

    /// A held key of a mono part made the sounding one at an instant (MATH
    /// §7.3): where its voice sounds, a legato, without a key event, gliding
    /// under fingered whatever the foot switch and under full time while it is
    /// on; where it does not, a key-on in the slot of [`Engine::mono_slot`], gliding
    /// under full time from the voice's last pitch while the foot switch is on.
    fn mono_sound(&mut self, part: usize, note: Played, at: Instant, caller: &mut Caller<'_>) {
        let Some(held) = self.parts[part]
            .mono
            .keys
            .iter()
            .find(|held| held.note == note)
            .copied()
        else {
            return;
        };
        let key = self.key(&note, caller);
        let slot = self.parts[part].mono.slot;
        let sounding = &self.parts[part].slots[slot];
        if !sounding.playing() || !sounding.down {
            let Some(next) = self.mono_slot(part, at) else {
                return;
            };
            let own = caller.player.own(part, &note);
            // From where its voice is, though that fades out.
            let portamento = self.mono_glide(part, key, &own, true, at);
            self.parts[part].mono.slot = next;
            let before = self.start(part, next, (note, key), held.velocity, at, portamento, &own);
            if let Some(before) = before {
                self.over(before, caller);
            }
        } else {
            let own = caller.player.own(part, &note);
            let portamento = self.mono_glide(part, key, &own, false, at);
            let Self {
                configuration,
                shared,
                parts,
                ..
            } = self;
            let PartState { controls, slots, .. } = &mut parts[part];
            let context = controls.context(configuration, shared);
            let mut before = None;
            if let Some(first) = slots.wake(slot) {
                first.kept.begin(&own);
                if first.kept.plays || own.patch.is_some() {
                    first.change(at, (own.patch, None), &context, (&context, controls));
                }
                first.settle(controls);
                first.voice.set_volume(own.volume);
                let (voice, context) = first.voiced(&context);
                voice.retarget(at, key, Some(own.keys), portamento, &context);
                before = first.note.replace(note);
            }
            if let Some(before) = before {
                self.over(before, caller);
            }
        }
        self.parts[part].mono.sounding = Some(note);
    }

    /// The glide with which a mono part's key sounds at an instant (MATH §7.3):
    /// a key with none sounding glides under full time alone, from the voice's
    /// last pitch, while the foot switch is on; a legato glides under fingered
    /// whatever the foot switch, and under full time while it is on. None at
    /// TIME 0 or below, nor from a voice that has had no note.
    fn mono_glide(&self, part: usize, key: f64, own: &Own<'_>, first: bool, at: Instant) -> Portamento {
        let state = &self.parts[part];
        let controls = &state.controls;
        let function = &controls.compiled.patch.function;
        let glides = if function.follow { controls.foot } else { !first };
        if !glides {
            return Portamento::Still;
        }
        let slot = &state.slots[state.mono.slot];
        let context = controls.context(&self.configuration, &self.shared);
        // A legato without another patch leaves the voice's numbers on their ways.
        let toward = if first || slot.kept.plays || own.patch.is_some() {
            Toward::starting(&own.of(&context), at)
        } else {
            Toward::of(&slot.voice.there(&slot.kept.context(&context)))
        };
        let context = slot.kept.context(&context);
        let target = toward.place(key, &self.configuration, &self.shared.tuning);
        toward.moved(&self.configuration, at, &slot.voice, &context, target)
    }

    /// The slot in which a mono part's key sounds with a key event at an
    /// instant: that of its voice, which goes on from where it is while it
    /// sounds; where that fades out, the next that is free; and where the pool has no
    /// voice to spare, taking another part's voice by the part's policy, which fades out.
    /// None where no slot is free or nothing can be taken.
    fn mono_slot(&mut self, part: usize, at: Instant) -> Option<usize> {
        let state = &self.parts[part];
        let (own, count) = (state.mono.slot, state.slots.len());
        if state.slots.get(own)?.playing() {
            return Some(own);
        }
        let mut round = (0..count).map(|step| (own + step) % count);
        let free = round.find(|&slot| state.slots[slot].free())?;
        if self.pool >= self.configuration.voice_count {
            let (other, taken) = self.others(part, at)?;
            self.fade(other, taken, at);
        }
        Some(free)
    }

    /// Starts a note in a part's slot at an instant (MATH §4.5, §6.5): the
    /// part's LFO restarted under `lfo.scope = part`, and the voice keyed on as
    /// the part's next note with what the note has of its own, a voice taken
    /// while it sounds going on from where it is. Gives the note that the voice
    /// played before.
    #[expect(clippy::too_many_arguments, reason = "a note's start takes all that it depends on")]
    fn start(
        &mut self,
        part: usize,
        slot: usize,
        (played, key): (Played, f64),
        velocity: f64,
        at: Instant,
        portamento: Portamento,
        own: &Own<'_>,
    ) -> Option<Played> {
        let fresh = !self.parts[part].slots[slot].playing();
        let Self {
            configuration,
            shared,
            parts,
            sample,
            order,
            pool,
            ..
        } = self;
        let PartState { controls, slots, .. } = &mut parts[part];
        if configuration.lfo_scope == LfoScope::Part {
            controls.lfo.key_on(at, controls.compiled.patch.lfo.sync);
        }
        let nth = controls.notes;
        let context = controls.context(configuration, shared);
        let first = slots.own();
        let held = slots.wake(slot)?;
        // A voice that sounds goes on under the patch that it plays from here on, and under
        // the positions of the note that it now plays.
        held.kept.begin(own);
        if !fresh && (held.kept.plays || own.patch.is_some()) {
            held.change(at, (own.patch, None), &context, (&context, controls));
        } else {
            held.kept.take(own.patch);
        }
        held.settle(controls);
        held.voice.set_volume(own.volume);
        let note = Note {
            key,
            velocity,
            per_note: own.keys,
        };
        let (voice, context) = held.voiced(&context);
        voice.key_on(at, note, portamento, nth, &context);
        let before = held.note.replace(played);
        held.down = true;
        held.sustained = false;
        (held.started, held.since, held.until) = (*order, *sample, None);
        held.fading = None;
        held.now = Quantum::of(at.sample()).place(at);
        held.left = held.left.max(configuration.max_panels);
        *order = order.saturating_add(1);
        controls.notes = nth.saturating_add(1);
        if slot < first {
            controls.last = Some(slot);
        }
        controls.previous = Some(held.voice.transposed());
        if fresh {
            *pool = pool.saturating_add(1);
        }
        before
    }

    /// The slot that a part's note takes at an instant (MATH §13.2, §13.5):
    /// beyond its note limit, the voice of its own that `voice.steal` picks;
    /// while the pool has a voice to spare, its first free slot after the one
    /// that it gave last; otherwise the voice of its own that `voice.steal`
    /// picks, or a free slot of its own where it picks one of another part's,
    /// which then fades out. None where nothing can be taken.
    fn take(&mut self, part: usize, at: Instant) -> Option<usize> {
        let state = &self.parts[part];
        let limited = state
            .controls
            .compiled
            .note_limit
            .is_some_and(|limit| state.playing() >= usize::try_from(limit.get()).unwrap_or(usize::MAX));
        if limited {
            return self.own(part, at);
        }
        if self.pool < self.configuration.voice_count
            && let Some(slot) = state.free()
        {
            return Some(slot);
        }
        if let Some(slot) = self.own(part, at) {
            return Some(slot);
        }
        let free = self.parts[part].free()?;
        let (other, taken) = self.others(part, at)?;
        self.fade(other, taken, at);
        Some(free)
    }

    /// The voice in a part's slot that another part's note takes at an instant
    /// (MATH §13.2), or that a choke stops (§13.3): it fades out, counted by the pool no
    /// longer, and no event of its part reaches it, so that a mono part whose voice it is
    /// has then no key that sounds.
    fn fade(&mut self, part: usize, slot: usize, at: Instant) {
        let state = &mut self.parts[part];
        if let Some(held) = state.slots.wake(slot) {
            held.fading = Some(at);
            held.voice.fade(at);
        }
        if slot == state.mono.slot {
            state.mono.sounding = None;
        }
        self.pool = self.pool.saturating_sub(1);
    }

    /// The loudest carrier's level of the voice in a part's slot at an instant,
    /// as `voice.steal = quietest` compares them.
    fn loudest(&self, part: usize, slot: usize, at: Instant) -> f64 {
        let state = &self.parts[part];
        let context = state.controls.context(&self.configuration, &self.shared);
        let slot = &state.slots[slot];
        slot.voice.loudest(at, &slot.kept.context(&context))
    }

    /// The candidate of a set of slots that a stealing policy picks at an
    /// instant, the slots given as pairs of part and slot in the order in
    /// which `dx7` takes them (MATH §13.2): under `dx7` the first whose key is
    /// up; under `oldest` the one whose note started first; under `quietest`
    /// the one whose loudest carrier is the quietest, the oldest breaking a
    /// tie; under `released-first`, of those whose key is up, the one released
    /// first, and the oldest where every key is held.
    fn pick(&self, candidates: &(impl Iterator<Item = (usize, usize)> + Clone), at: Instant) -> Option<(usize, usize)> {
        let slot = |(part, slot): (usize, usize)| &self.parts[part].slots[slot];
        let oldest = || candidates.clone().min_by_key(|&pair| slot(pair).started);
        match self.configuration.steal {
            Steal::Dx7 => candidates.clone().find(|&pair| slot(pair).up()),
            Steal::Oldest => oldest(),
            Steal::Quietest => candidates.clone().reduce(|best, pair| {
                let (level, least) = (self.loudest(pair.0, pair.1, at), self.loudest(best.0, best.1, at));
                let order = level
                    .total_cmp(&least)
                    .then(slot(pair).started.cmp(&slot(best).started));
                if order == core::cmp::Ordering::Less { pair } else { best }
            }),
            Steal::ReleasedFirst => candidates
                .clone()
                .filter(|&pair| slot(pair).up())
                .min_by_key(|&pair| slot(pair).released)
                .or_else(oldest),
        }
    }

    /// The slots of a part that the pool counts, in the order in which `dx7`
    /// takes them ([`PartState::round`]).
    fn candidates(&self, part: usize) -> impl Iterator<Item = (usize, usize)> + Clone + '_ {
        let state = &self.parts[part];
        state
            .round()
            .filter(|&slot| state.slots[slot].playing())
            .map(move |slot| (part, slot))
    }

    /// The voice of a part's own that its policy picks at an instant.
    fn own(&self, part: usize, at: Instant) -> Option<usize> {
        self.pick(&self.candidates(part), at).map(|(_, slot)| slot)
    }

    /// The voice of another part that a part's policy picks at an instant, the
    /// parts taken in the order of their indices.
    fn others(&self, part: usize, at: Instant) -> Option<(usize, usize)> {
        let others = (0..self.parts.len())
            .filter(move |&other| other != part)
            .flat_map(move |other| self.candidates(other));
        self.pick(&others, at)
    }

    /// A key's release in a part's slot at an instant (MATH §4.5): the voice's
    /// key-off, or where the sustain pedal is pressed its hold by the pedal.
    fn release(&mut self, part: usize, slot: usize, at: Instant) {
        let Self {
            configuration,
            shared,
            parts,
            order,
            sample,
            ..
        } = self;
        let PartState { controls, slots, .. } = &mut parts[part];
        let Some(held) = slots.wake(slot) else {
            return;
        };
        held.down = false;
        held.released = *order;
        *order = order.saturating_add(1);
        if controls.sustain {
            held.sustained = true;
        } else {
            held.until = Some(*sample);
            let context = controls.context(configuration, shared);
            let (voice, context) = held.voiced(&context);
            voice.key_off(at, &context);
        }
    }

    /// The sustain pedal pressed or released in a part at an instant (MATH
    /// §4.5): released, the notes that it held are keyed off.
    fn sustain(&mut self, part: usize, on: bool, at: Instant) {
        let Self {
            configuration,
            shared,
            parts,
            sample,
            ..
        } = self;
        let PartState { controls, slots, .. } = &mut parts[part];
        controls.sustain = on;
        if on {
            return;
        }
        let context = controls.context(configuration, shared);
        // A slot that the pedal holds is awake.
        slots.each(|_, held| {
            if held.sustained {
                (held.sustained, held.until) = (false, Some(*sample));
                let (voice, context) = held.voiced(&context);
                voice.key_off(at, &context);
            }
        });
    }

    /// Lets go of the notes whose voices have ended, and reports those that are over.
    fn leave(&mut self, caller: &mut Caller<'_>) {
        for part in 0..self.parts.len() {
            while let Some(note) = self.parts[part].slots.let_go() {
                self.over(note, caller);
            }
        }
    }

    /// Reports the end of a note that a voice or a mono part's keys have let go of, or
    /// that no part has taken, where no voice plays it, one that fades out among them, and
    /// no mono part holds its key (MATH §13.3).
    fn over(&self, note: Played, caller: &mut Caller<'_>) {
        let holds = |part: &PartState| {
            (0..part.slots.len()).any(|slot| part.slots[slot].note == Some(note))
                || part.mono.keys.iter().any(|held| held.note == note)
        };
        if !self.parts.iter().any(holds) {
            caller.player.ended(Ended {
                offset: caller.offset,
                note,
            });
        }
    }
}
