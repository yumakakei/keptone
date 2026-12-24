// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The engine (docs/MATH.md §0.3, §13, §14; DESIGN §5, §6): its parts, each
//! with slots of its own that hold its voices, the stream of timed events that
//! is its input, and its output, rendered an engine sample at a time.
//!
//! Each engine sample n is taken in the order of MATH §0.3. Every voice that
//! sounds integrates the sample from n − 1 by the laws that held over it, and
//! each records what its evaluation takes of the sample; each voice's end is
//! tested (§13.3); the events of sample n act, in their order, where n is a
//! host sample's, M·i for host sample i (§11.1), and each voice records the
//! instant after them; then every voice is evaluated at the output's instant,
//! sₒᵤₜ engine samples before (§10.5), from its record there, every part sums
//! its voices in the order of its slots, and its sum goes through its
//! equaliser where one runs (§10.7) and its decimators to the host's rate
//! (§11.2), where the output adds the parts in the order of their indices
//! (§14); then the tiny states of the voices' feedback are set to 0 (§13.4),
//! as the equaliser and the decimators set theirs at each of their own
//! samples. Under no kernel, where `output.discontinuity_reach` R is above 0,
//! each part band-limits its voices' discontinuities (§10.10): an event that
//! changes a voice adds the residuals of its jumps, the voice's jets just after
//! it less those just before, to the part's ring of the samples that its output
//! has yet to take, and the output takes each sample's with its voices' sum.
//! Nothing happens at a block's boundary, so that a render does not depend on
//! how the host splits its samples into blocks.
//!
//! A part takes the notes of the channels it receives within its keys and its
//! key filter (§13.5), each into one of its slots as §13.2 allocates them,
//! under `voice.steal` and `voice.retrigger`, within its note limit and the
//! pool of `voice.count` voices that sound; its controllers, its bend and its
//! sustain pedal act on its voices (§2.4, §7.1, §4.5), and its LFO, under
//! `lfo.scope = part`, restarts at each key-on (§6.5). A poly part's notes
//! glide as its portamento says, retaining or following, while its foot switch
//! is on, and a mono part plays its keys in its first slot, legato as §7.3
//! says, fingered or full time. A part's new compiled patch comes with a block
//! and takes the part's place at its event's sample, the part's own going back
//! in its place: the part's voices go on under it as §4.7 and §8.3 say.
//!
//! What does not sound costs nothing (§13.4): a slot whose voice's note has
//! ended rests until an event changes it, and a stretch in which no slot is
//! awake and the output has given all that it held is passed over at once.

use std::sync::Arc;

use keptone_math::MinMax;
use keptone_math::bandlimited::corrections;
use keptone_math::kapteyn::Table;
use keptone_math::room;
use keptone_model::dx7ii::Index;
use keptone_model::part;
use keptone_model::settings::Settings;

use crate::binary64::{finite, floor_count, same};
use crate::compile::{CompiledFunction, CompiledPart, CompiledPatch};
use crate::configuration::{Channels, Configuration, FeedbackModel, LfoScope, Modulation, Refusal, Retrigger, Steal};
use crate::control;
use crate::equaliser::Equaliser;
use crate::jet::Jet;
use crate::lfo::Lfo;
use crate::pieces::{Portamento, copied};
use crate::pitch::transposed_key;
use crate::portamento::{Glide, Glissando, Unit};
use crate::positions::{Depths, Way, Ways, movement, resting};
use crate::random::Streams;
use crate::resample::{Decimators, Design};
use crate::time::Instant;
use crate::tuning::{Place, Tuning};
use crate::voice::{Bench, Context, Note, RUN, Voice, faded};

mod gain;
mod slots;
mod tables;
use gain::{Level, Lines};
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
            Self::Controller { to, .. } | Self::Bend { to, .. } => to.reaches(part, compiled),
            // The gains act after the filters, where no residual reaches.
            Self::Portamento { .. } | Self::Gain { .. } | Self::PartVolume { .. } | Self::Expression { .. } => false,
            Self::NoteOn { .. }
            | Self::NoteOff { .. }
            | Self::Choke { .. }
            | Self::Sustain { .. }
            | Self::A4 { .. }
            | Self::MasterTune { .. }
            | Self::Tuning
            | Self::Patch { .. } => true,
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
    /// The sample of the block at which it ends, in host samples from the block's start.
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
}

/// Whoever gives the engine its events, as the engine calls it while it renders
/// ([`Engine::render_notes`]). The engine keeps nothing of a note that no voice plays: it
/// asks for what a note has of its own as a voice begins to play it, so that what came to
/// the note at the sample of its start, or while a mono part held its key in silence, is
/// there from the voice's start (MATH §0.3).
pub trait Player {
    /// The next of the events that act at the first sample of the block, none once each has
    /// been given. The engine asks for the first as the block begins and for each of the
    /// others once the one before it has acted, so that whoever has them can make them as it
    /// goes, however many there are, and keeps no list of them.
    fn event(&mut self) -> Option<Kind> {
        None
    }

    /// The compiled part that a [`Kind::Patch`] names by its index, beyond those that came
    /// with the block, which the player gives away; none where there is none.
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

/// What a slot's voice gives at samples to which it has been taken ahead of the engine
/// ([`Voice::run`]).
#[derive(Debug, Clone)]
struct Ahead {
    /// The first of the samples.
    first: u64,
    /// How many they are, 0 where the voice is at the engine's sample.
    count: usize,
    /// Its outputs there, with room for a run's.
    outputs: Vec<f64>,
    /// Whether it is silent at each of them (MATH §13.4).
    silences: Vec<bool>,
}

impl Ahead {
    /// Room for a run's samples, none taken, or [`Refusal::Memory`].
    fn new() -> Result<Self, Refusal> {
        Ok(Self {
            first: 0,
            count: 0,
            outputs: zeros(RUN, 0.0)?,
            silences: zeros(RUN, false)?,
        })
    }

    /// The voice's output at a sample and whether it is silent there, none where the
    /// voice has not been taken to it.
    fn at(&self, sample: u64) -> Option<(f64, bool)> {
        let index = usize::try_from(sample.checked_sub(self.first)?).ok()?;
        (index < self.count).then(|| (self.outputs[index], self.silences[index]))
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
    fn look(&mut self, function: &CompiledFunction, length: f64, at: Instant) {
        self.moving = resting(function, (&self.positions, Some(&self.per_note)), length, at);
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
    /// When the note started, in the engine's order of events.
    started: u64,
    /// When its key was released, in that order.
    released: u64,
    /// Where another part took its voice, from which the voice fades out.
    fading: Option<Instant>,
    /// What its voice gives ahead of the engine's sample.
    ahead: Ahead,
}

impl Slot {
    /// A slot whose voice has had no note, with room for its notes' patches, or
    /// [`Refusal::Memory`].
    fn new(voice: Voice, patch: CompiledPatch) -> Result<Self, Refusal> {
        Ok(Self {
            voice,
            kept: Kept::new(patch),
            note: None,
            down: false,
            sustained: false,
            started: 0,
            released: 0,
            fading: None,
            ahead: Ahead::new()?,
        })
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
            released,
            fading,
            ahead,
        } = self;
        voice.reset(at);
        kept.reset();
        *note = None;
        *down = false;
        *sustained = false;
        *started = 0;
        *released = 0;
        *fading = None;
        ahead.first = 0;
        ahead.count = 0;
    }

    /// Its voice and what it takes from its part.
    fn voiced<'c>(&'c mut self, part: &Context<'c>) -> (&'c mut Voice, Context<'c>) {
        (&mut self.voice, self.kept.context(part))
    }

    /// Changes its voice's patch to its note's own, or to its part's with none, at an
    /// instant at which its part gives it `new` where it gave it `old` before
    /// ([`Voice::change`]).
    fn change(
        &mut self,
        at: Instant,
        patch: Option<&CompiledPatch>,
        old: &Context<'_>,
        (new, controls): (&Context<'_>, &Controls),
    ) {
        let depths = self.kept.summed(controls);
        let given = self.kept.given(patch.unwrap_or(new.patch), depths, new);
        self.voice.change(at, &self.kept.context(old), &given);
        self.kept.take(patch);
        self.kept.depths = depths;
    }

    /// Changes what its part gives its voice at an instant, from `old` to `new`, its note's
    /// own patch staying where it plays one.
    fn follow(&mut self, at: Instant, old: &Context<'_>, (new, controls): (&Context<'_>, &Controls)) {
        let Self { voice, kept, .. } = self;
        let depths = kept.summed(controls);
        let patch = if kept.plays { &kept.patch } else { new.patch };
        voice.change(at, &kept.context(old), &kept.given(patch, depths, new));
        kept.depths = depths;
    }

    /// Takes the depths that its note's own positions give with its part's, a change of
    /// which ends what its voice has kept from one sample to the next, as a way of the note's
    /// does.
    fn settle(&mut self, controls: &Controls) {
        let depths = self.kept.summed(controls);
        let [before, after] = [self.kept.depths, depths].map(|own| own.unwrap_or(controls.depths));
        self.kept.depths = depths;
        if after != before || self.kept.moving.is_some() {
            self.voice.unsettle();
        }
    }

    /// Its voice's part of its part's sum at a sample, taken from what it gives ahead
    /// of the engine, to which it is taken now where it can be, up to a sample at most;
    /// none where its voice has to take the sample by itself.
    fn ahead(&mut self, at: Instant, last: u64, bench: &mut Bench, context: &Context<'_>) -> Option<Sum> {
        let sample = at.sample();
        if self.ahead.at(sample).is_none() {
            let Ahead {
                first,
                count,
                outputs,
                silences,
            } = &mut self.ahead;
            let room = usize::try_from(last.checked_sub(sample)?.saturating_add(1)).unwrap_or(usize::MAX);
            let room = room.min(outputs.len());
            let from = Instant::at(sample.checked_sub(1)?);
            let context = self.kept.context(context);
            *first = sample;
            *count = self
                .voice
                .run(from, bench, &context, (&mut outputs[..room], &mut silences[..room]));
        }
        let (value, silent) = self.ahead.at(sample)?;
        Some(Sum {
            value,
            silent,
            sounds: true,
        })
    }

    /// Its voice integrates the sample that runs one engine sample from an instant, and
    /// the residuals of the jumps that it finds inside it are added to its part's
    /// (MATH §10.10), in their order.
    fn advance(&mut self, from: Instant, residuals: &mut Residuals, entries: &mut [[f64; 3]], context: &Context<'_>) {
        let (voice, context) = self.voiced(context);
        voice.advance(from, &context);
        for &(at, jumps) in voice.found() {
            residuals.add(at, jumps, entries);
        }
    }

    /// Ends its voice at an engine sample where the voice's note has ended there or
    /// its fade has reached 0 (MATH §13.3); whether the pool counted it, none where the
    /// voice goes on.
    fn end(&mut self, at: Instant, glide: f64, context: &Context<'_>) -> Option<bool> {
        let taken = self.fading;
        let over = taken.is_some_and(|start| faded(start, at, glide) <= 0.0);
        let ended = || self.voice.ended(at, &self.kept.context(context));
        if !(taken.is_some() || self.playing()) || !(over || ended()) {
            return None;
        }
        self.voice.end(at);
        self.fading = None;
        self.sustained = false;
        Some(taken.is_none())
    }

    /// Whether its voice plays a note, until it ends and no other part takes it, that an
    /// event names.
    fn named(&self, notes: &Notes) -> bool {
        self.playing() && (self.down || !notes.down) && self.note.is_some_and(|note| note.named(notes))
    }

    /// Its voice's feedback states below a threshold set to 0 after a sample's output
    /// (MATH §13.4); whether it rests from here on, its voice having nothing left to do
    /// ([`Voice::rests`]).
    fn rest(&mut self, below: f64) -> bool {
        self.voice.flush(below);
        self.voice.rests()
    }

    /// Its voice's part of its part's sum at a sample after its events, recorded there
    /// and evaluated at the instant given, where one is.
    fn give(&mut self, at: Instant, evaluated: Option<Instant>, context: &Context<'_>) -> Sum {
        let (voice, context) = self.voiced(context);
        voice.record(at, &context);
        let value = evaluated.map_or(0.0, |evaluated| voice.evaluate(evaluated, &context));
        Sum {
            value,
            silent: voice.silent(),
            sounds: voice.sounded(),
        }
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

/// What a part gives its voices that an event can change, its patch and the
/// engine's master tune beside: its LFO, its controllers' depths and bias and its
/// bend.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Given {
    /// Its LFO (MATH §6.5).
    lfo: Lfo,
    /// What its controllers give where they go (MATH §7.1).
    depths: Depths,
    /// The bend in keys where it goes (MATH §2.4).
    bend: f64,
    /// The ways of its controllers and of its bend, where one that does something moves.
    ways: Option<([Way; 4], Way)>,
}

/// What a part keeps beside its slots: its compiled part, its LFO and its
/// random streams, its controllers, its bend and its sustain pedal, the slot
/// that it gave last and how many notes it has started.
#[derive(Debug, Clone)]
struct Controls {
    /// How many times an event has changed what it gives its voices
    /// ([`Context::changes`]).
    changes: u64,
    /// What it gave them after the last event.
    given: Given,
    /// The part as the engine takes it.
    compiled: CompiledPart,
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
    /// Whether its sustain pedal is pressed.
    sustain: bool,
    /// The slot that it gave last.
    last: Option<usize>,
    /// How many notes it has started, the m of MATH §6.3.
    notes: u64,
    /// Whether its portamento's foot switch is pressed (MATH §7.3).
    foot: bool,
    /// The key after transposition of its previous key-on, from which a note
    /// glides under retain, none before its first.
    previous: Option<f64>,
}

impl Controls {
    /// Those of a part whose engine is prepared or reset, from the engine's first
    /// sample on: its LFO at phase 0, every controller, the bend and the pedals at
    /// rest, and no note played yet.
    fn new(compiled: CompiledPart, streams: Streams, configuration: &Configuration) -> Self {
        let lfo = Lfo::new(
            Instant::at(0),
            compiled.patch.lfo.speed,
            configuration.sample_rate,
            streams.part,
            0,
        );
        let mut controls = Self {
            changes: 0,
            given: Given {
                lfo,
                depths: Depths::NONE,
                bend: 0.0,
                ways: None,
            },
            lfo,
            compiled,
            streams,
            positions: [Way::still(0.0); 4],
            depths: Depths::NONE,
            position: Way::still(0.0),
            bend: 0.0,
            moving: None,
            sustain: false,
            last: None,
            notes: 0,
            foot: false,
            previous: None,
        };
        controls.settle();
        controls.given = controls.gives();
        controls
    }

    /// Takes them back to [`Controls::new`]'s, the compiled part as it is.
    fn reset(&mut self, configuration: &Configuration) {
        let Self {
            changes,
            // What they give, taken below.
            given: _,
            compiled,
            lfo,
            streams,
            positions,
            position,
            moving,
            sustain,
            last,
            notes,
            foot,
            previous,
            // What the positions give, settled below.
            depths: _,
            bend: _,
        } = self;
        *lfo = Lfo::new(
            Instant::at(0),
            compiled.patch.lfo.speed,
            configuration.sample_rate,
            streams.part,
            0,
        );
        *changes = 0;
        *positions = [Way::still(0.0); 4];
        *position = Way::still(0.0);
        *moving = None;
        *sustain = false;
        *last = None;
        *notes = 0;
        *foot = false;
        *previous = None;
        self.settle();
        self.given = self.gives();
    }

    /// What its voices take from it that an event can change, its patch and the
    /// master tune beside.
    fn gives(&self) -> Given {
        Given {
            lfo: self.lfo,
            depths: self.depths,
            bend: self.bend,
            ways: self.moving.map(|_| (self.positions, self.position)),
        }
    }

    /// Counts a change of what its voices take from it ([`Context::changes`]).
    const fn count(&mut self) {
        self.changes = self.changes.wrapping_add(1);
    }

    /// Counts the change that an event has made to what it gives its voices, where it
    /// has made one.
    fn compare(&mut self) {
        let gives = self.gives();
        if gives != self.given {
            self.given = gives;
            self.count();
        }
    }

    /// A key after a patch's transposition and the part's note shift, in the tuning (MATH
    /// §2.1), as its voices take it.
    fn place<'t>(&self, key: f64, transpose: f64, configuration: &Configuration, tuning: &'t Tuning) -> Place<'t> {
        let key = transposed_key(
            key,
            transpose,
            self.compiled.note_shift,
            configuration.transpose_octave,
            tuning.period(),
        );
        Place::new(key, tuning)
    }

    /// What its voices take from it.
    fn context<'a>(&'a self, configuration: &'a Configuration, shared: &'a Shared, master_tune: f64) -> Context<'a> {
        Context {
            changes: self.changes,
            patch: &self.compiled.patch,
            configuration,
            tuning: &shared.tuning,
            series: shared.series.as_deref(),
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
            master_tune,
            streams: self.streams,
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
    fn move_to(&mut self, controller: Controller, position: f64, at: Instant, length: f64) {
        if let Some(way) = self.positions.get_mut(controller.index()) {
            way.turn(at, position, length);
            self.settle();
            self.look(length, at);
        }
    }

    /// Moves the bend to a position from an instant on.
    fn bend_to(&mut self, position: f64, at: Instant, length: f64) {
        self.position.turn(at, position, length);
        self.settle();
        self.look(length, at);
    }

    /// Looks where the last of its ways comes to rest after an instant.
    fn look(&mut self, length: f64, at: Instant) {
        let function = &self.compiled.patch.function;
        let bends = function.bend_range != 0.0 || function.bend_step != 0.0;
        let bend = bends.then_some(&self.position);
        self.moving = resting(function, (&self.positions, bend), length, at);
    }

    /// Lets go of its ways where the last has come to rest by an instant.
    fn rest(&mut self, at: Instant) {
        self.moving = self.moving.filter(|&end| end > at);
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
    /// part's first slot with its key down.
    sounding: Option<Played>,
}

impl Clone for Mono {
    fn clone(&self) -> Self {
        Self {
            keys: copied(&self.keys, self.keys.capacity()),
            up: self.up,
            sounding: self.sounding,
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

/// What a part keeps of its output (MATH §10.7, §11.2, §14): its equaliser,
/// its decimators, and how many engine samples it has been silent at the
/// output's instant.
#[derive(Debug, Clone)]
struct Output {
    /// Its equaliser, which gives each sample as it is where none runs.
    equaliser: Equaliser,
    /// Its decimators.
    decimators: Decimators,
    /// How many samples it has been silent, each of its voices silent or
    /// ended (MATH §13.4), counted as a voice counts its own.
    silent: f64,
}

/// A part's voices at an engine sample's instant, evaluated there and held until
/// the output's instant reaches it (MATH §10.5).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sum {
    /// Their sum.
    value: f64,
    /// Whether each of them is silent or has ended there (MATH §13.4).
    silent: bool,
    /// Whether one of them sounds there, silent or not.
    sounds: bool,
}

impl Sum {
    /// That of voices that do not sound.
    const NONE: Self = Self {
        value: 0.0,
        silent: true,
        sounds: false,
    };

    /// Adds a voice to the sum.
    fn add(&mut self, voice: Self) {
        self.value = finite(self.value + voice.value);
        self.silent &= voice.silent;
        self.sounds |= voice.sounds;
    }
}

/// The residuals of a part's discontinuities that its output has yet to take
/// (MATH §10.10): a ring of sₒᵤₜ + R engine samples, from the instant that the
/// output evaluates to R − 1 after the last instant walked, none where R is 0,
/// and the last sample that a residual has reached. Each instant is known by the
/// engine sample at which the output takes it, sₒᵤₜ later, so that those before the
/// engine's first, which the output takes in its first sₒᵤₜ samples, have places too.
#[derive(Debug, Clone)]
struct Residuals {
    /// The ring, each instant's residuals at the index of the engine sample that takes
    /// them modulo the ring's length.
    values: Vec<f64>,
    /// The last engine sample that takes one, none before the first residual.
    until: Option<u64>,
    /// sₒᵤₜ, at least R.
    delay: u64,
}

impl Residuals {
    /// The residuals of a discontinuity at an instant t₀ = (m + φ)h whose jumps
    /// of value, slope and curvature, J₀, J₁ and J₂, are a jet's, added to the
    /// samples within R of it, from m + 1 − R to m + R, or to m + R − 1 where
    /// φ = 0, Hann's window being 0 at R: J₀E₀ + J₁E₁ + J₂E₂ of each sample's
    /// windowed residuals, which `entries`, room for the 2R of them, takes from
    /// [`corrections`], time counting engine samples. Nothing where R is 0.
    fn add(&mut self, at: Instant, jumps: Jet, entries: &mut [[f64; 3]]) {
        let reach = u64::try_from(entries.len() / 2).unwrap_or(u64::MAX);
        let length = u64::try_from(self.values.len()).unwrap_or(u64::MAX);
        if reach == 0 || length == 0 {
            return;
        }
        corrections(at.fraction(), entries);
        // At φ = 0 the last entry lies at R, where the window is 0.
        let within = if at.fraction() > 0.0 { reach } else { reach - 1 };
        // The engine sample that takes the first of them, sₒᵤₜ being at least R.
        let taken = at.sample().saturating_add(self.delay);
        let first = taken.saturating_add(1).saturating_sub(reach);
        for (j, entry) in (0_u64..).zip(entries.iter()).take_while(|&(j, _)| j < reach + within) {
            let index = usize::try_from(first.saturating_add(j) % length).unwrap_or(0);
            let residual = jumps
                .value
                .mul_add(entry[0], jumps.slope.mul_add(entry[1], jumps.curvature * entry[2]));
            self.values[index] = finite(self.values[index] + finite(residual));
        }
        let last = taken.saturating_add(within);
        self.until = Some(self.until.map_or(last, |until| until.max(last)));
    }

    /// The residuals that an engine sample takes, those of the output's instant there: their
    /// place in the ring is set to 0 for what it holds next. 0 where R is 0.
    fn take(&mut self, sample: u64) -> f64 {
        let length = u64::try_from(self.values.len()).unwrap_or(u64::MAX);
        if length == 0 {
            return 0.0;
        }
        let index = usize::try_from(sample % length).unwrap_or(0);
        core::mem::replace(&mut self.values[index], 0.0)
    }

    /// Whether an engine sample from this one on takes a residual.
    fn pending(&self, sample: u64) -> bool {
        self.until.is_some_and(|until| until >= sample)
    }
}

/// The output with a part's host sample added at `output.gain` and at the part's own level
/// (MATH §14).
fn mixed(output: Option<f64>, (gain, level): (f64, f64), part: f64) -> f64 {
    finite(output.unwrap_or(0.0) + finite(finite(gain * part) * level))
}

/// The place of a sample in a ring of so many, none in one of none.
fn place(length: usize, sample: u64) -> Option<usize> {
    let length = u64::try_from(length).ok().filter(|&length| length > 0)?;
    usize::try_from(sample % length).ok()
}

/// The length of a part's ring of residuals (MATH §10.10): sₒᵤₜ + R engine
/// samples, sₒᵤₜ the design's delay; none where R is 0.
fn ring(design: &Design, reach: usize) -> Result<usize, Refusal> {
    if reach == 0 {
        return Ok(0);
    }
    usize::try_from(design.delay())
        .ok()
        .and_then(|delay| delay.checked_add(reach))
        .ok_or(Refusal::Memory)
}

/// A part of the engine (MATH §13.5).
#[derive(Debug, Clone)]
struct PartState {
    /// What it keeps beside its slots.
    controls: Controls,
    /// Its slots, `voice.count` of them, and those that are awake.
    slots: Slots,
    /// The keys that it holds while it plays mono.
    mono: Mono,
    /// Its output's filters.
    output: Output,
    /// Its volume and its expression, which scale what they give.
    level: Level,
    /// Its voices' sums at the last sₒᵤₜ + 1 instants, each at its sample modulo
    /// their count, under no kernel, whose voices are evaluated at each sample's
    /// instant; none under one, whose voices are evaluated at the output's.
    sums: Vec<Sum>,
    /// The residuals of its discontinuities that its output has yet to take.
    residuals: Residuals,
    /// Its voices' jets just before the event that acts now, by their slots,
    /// none where the engine does not compute them (MATH §10.10).
    jets: Vec<Option<Jet>>,
}

impl PartState {
    /// Takes it back to where its preparation left it, its compiled part as it
    /// is (MATH §0.3).
    fn reset(&mut self, configuration: &Configuration) {
        let Self {
            controls,
            slots,
            mono,
            output,
            level,
            sums,
            residuals,
            jets,
        } = self;
        controls.reset(configuration);
        slots.reset(Instant::at(0));
        mono.keys.clear();
        mono.up = None;
        mono.sounding = None;
        output.equaliser.zero();
        output.decimators.reset();
        output.silent = 0.0;
        level.reset();
        sums.fill(Sum::NONE);
        residuals.values.fill(0.0);
        residuals.until = None;
        jets.fill(None);
    }

    /// The instant at which its voices are evaluated at a sample, under a delay sₒᵤₜ of
    /// the output: the sample's own where it holds their sums until the output's instant
    /// comes to them, and the output's, sₒᵤₜ before, where they wait for the records of
    /// a kernel, none before the engine's first sample (MATH §10.5).
    fn evaluated(&self, at: Instant, delay: u64) -> Option<Instant> {
        if self.sums.is_empty() {
            at.sample().checked_sub(delay).map(Instant::at)
        } else {
            Some(at)
        }
    }

    /// What it gives at an engine sample, where its decimators give a host sample there
    /// (MATH §11.2, §14): its voices' sum at the output's instant, taken from those that
    /// it holds, where it does, after the sample's own is put among them; with the
    /// residuals that reach that instant (§10.10), through its equaliser and its
    /// decimators, which are set to 0 once it has been silent there for ⌈`engine.idle_s`·fₑ⌉
    /// samples, `idle`, at least one (§13.4).
    fn give(&mut self, now: Sum, at: Instant, delay: u64, idle: f64) -> Option<f64> {
        let mut now = now;
        if self.hold(at.sample(), now) {
            let evaluated = at.sample().checked_sub(delay);
            now = evaluated
                .and_then(|sample| self.sum(sample))
                .copied()
                .unwrap_or(Sum::NONE);
        }
        let Self { output, residuals, .. } = self;
        let sum = finite(now.value + residuals.take(at.sample()));
        let silent = now.silent && !residuals.pending(at.sample());
        output.silent = if silent { output.silent + 1.0 } else { 0.0 };
        let given = output.decimators.push(output.equaliser.push(sum));
        if output.silent >= idle.at_least(1.0) {
            output.equaliser.zero();
            output.decimators.zero();
        }
        given
    }

    /// Puts its voices' sum at an engine sample among those that it holds, in the place
    /// of the oldest; whether it holds any.
    fn hold(&mut self, sample: u64, sum: Sum) -> bool {
        let held = place(self.sums.len(), sample).and_then(|index| self.sums.get_mut(index));
        held.map(|held| *held = sum).is_some()
    }

    /// Its voices' sum at one of the last instants that it holds, none where it
    /// holds none.
    fn sum(&self, sample: u64) -> Option<&Sum> {
        self.sums.get(place(self.sums.len(), sample)?)
    }

    /// The first of its slots after the one that it gave last, in their order
    /// from there round to it, that meets a test.
    fn after_last(&self, test: impl Fn(&Slot) -> bool) -> Option<usize> {
        let count = self.slots.len();
        let first = self.controls.last.map_or(0, |last| last + 1);
        (0..count)
            .map(|step| (first + step) % count.max(1))
            .find(|&k| self.slots.get(k).is_some_and(&test))
    }

    /// How many of its voices the pool counts.
    fn playing(&self) -> usize {
        self.slots.iter().filter(|slot| slot.playing()).count()
    }
}

/// The whole key nearest to the one at which a note sounds, by which a part's range of keys and
/// its key filter take it (MATH §13.5).
fn nearest(key: f64) -> u8 {
    u8::try_from(floor_count((key + 0.5).clamp(0.0, 127.0))).unwrap_or(0)
}

/// The glide of a part's portamento at an instant from so many keys from a note's key (MATH
/// §7.3): with glissando of the tuning's keys; otherwise of 12-TET's scale, twelve to an
/// octave (§2.6), in octaves, under `tuning.modulation = pitch`, and of the tuning's under
/// `keys`; at
/// the speed of the function data's TIME, and none at TIME 0 or below.
fn glide(function: &CompiledFunction, configuration: &Configuration, at: Instant, keys: f64) -> Portamento {
    let Some(speed) = function.portamento_speed else {
        return Portamento::Still;
    };
    let rate = configuration.sample_rate;
    if function.glissando {
        return Portamento::Glissando(Glissando::new(at, keys, speed, rate));
    }
    Portamento::Glide(match configuration.modulation {
        Modulation::Pitch => Glide::new(at, keys / 12.0, speed, Unit::Octaves, rate),
        Modulation::Keys => Glide::new(at, keys, speed, Unit::Keys, rate),
    })
}

/// How far a glide of a part's portamento ([`glide`]) has to go from one key to another, in
/// the tuning's keys with glissando and under `tuning.modulation = keys`, and otherwise in
/// those of 12-TET's scale at the two keys' pitches.
fn apart(function: &CompiledFunction, configuration: &Configuration, from: Place<'_>, to: Place<'_>) -> f64 {
    finite(if function.glissando || configuration.modulation == Modulation::Keys {
        from.key() - to.key()
    } else {
        from.measured() - to.measured()
    })
}

/// The glide with which a voice's pitch goes on at an instant from where its
/// portamento has left it toward another target, a key after transposition
/// (MATH §7.3): a glissando keeps its progress, its glide and its key heard
/// moved by the change of target; otherwise the glide starts from the pitch
/// there, the key heard where a glissando was turned off, as `glide` gives it.
/// None at TIME 0 or below, nor for a voice that has had no note.
fn moved(
    function: &CompiledFunction,
    configuration: &Configuration,
    at: Instant,
    voice: &Voice,
    context: &Context<'_>,
    to: Place<'_>,
) -> Portamento {
    let place = Place::new(voice.transposed(), context.tuning);
    match voice.portamento(at, context) {
        Some(_) if function.portamento_speed.is_none() => Portamento::Still,
        None => Portamento::Still,
        Some(Portamento::Glissando(mut glissando)) if function.glissando => {
            glissando.retarget(at, finite(place.key() - to.key()), place);
            Portamento::Glissando(glissando)
        }
        Some(portamento) if function.glissando => {
            let from = finite(place.key() + portamento.reached(at, place));
            glide(function, configuration, at, finite(from - to.key()))
        }
        Some(_) => voice.heard(at, context).map_or(Portamento::Still, |from| {
            let to = match configuration.modulation {
                Modulation::Pitch => to.measured(),
                Modulation::Keys => to.key(),
            };
            glide(function, configuration, at, finite(from - to))
        }),
    }
}

/// The samples whose records each voice holds, and those whose sums of its voices
/// each part does (MATH §10.5): under a kernel sₒᵤₜ + 1 records, the
/// evaluation's and those after it, and no sum; and under none, whose evaluations
/// wait for no record after their own, one record and sₒᵤₜ + 1 sums.
fn rings(design: &Design, configuration: &Configuration) -> Result<(usize, usize), Refusal> {
    let held = usize::try_from(design.delay())
        .ok()
        .and_then(|delay| delay.checked_add(1))
        .ok_or(Refusal::Memory)?;
    Ok(if configuration.kernel.order == 0 {
        (1, held)
    } else {
        (held, 0)
    })
}

/// A vector of so many copies of a value, its memory taken now, or the refusal
/// where it cannot be had.
fn zeros<T: Clone>(count: usize, value: T) -> Result<Vec<T>, Refusal> {
    room::filled(count, value).ok_or(Refusal::Memory)
}

/// A part's slots, `voice.count` of them, each with a voice that has had no
/// note and its room for so many Kapteyn coefficients and substeps and the
/// records of so many samples (MATH §10.5, §13.1), and with room for a note's own
/// patch: [`Refusal::Memory`] where the memory cannot be had.
fn slots(
    configuration: &Configuration,
    patch: &CompiledPatch,
    (terms, steps, depth): (usize, u64, usize),
) -> Result<Slots, Refusal> {
    let slots = room::each(configuration.voice_count, || {
        let voice = Voice::new(
            configuration.operators,
            configuration.max_pieces,
            terms,
            steps,
            depth,
            Instant::at(0),
        )?;
        Slot::new(voice, patch.copied(configuration)?).ok()
    });
    Slots::new(slots.ok_or(Refusal::Memory)?)
}

/// The table of the Kapteyn coefficients up to `feedback.series_beta_max`
/// that a configuration asks for (MATH §9.5), which every engine of the process that
/// asks for it has: none where that setting is 0 or `feedback.model` is
/// `dx7-discrete`, under which the band-limited form never applies, and
/// [`Refusal::Series`] where it cannot be made.
fn series(configuration: &Configuration) -> Result<Option<Arc<Table>>, Refusal> {
    let feedback = &configuration.feedback;
    if feedback.band.beta_max > 0.0 && feedback.model != FeedbackModel::Dx7Discrete {
        tables::shared(feedback.band.beta_max, feedback.series_epsilon)
            .map(Some)
            .ok_or(Refusal::Series)
    } else {
        Ok(None)
    }
}

/// What every part's voices take from the engine but its configuration: the
/// tuning and the table of the Kapteyn coefficients.
#[derive(Debug, Clone)]
struct Shared {
    /// The tuning, 12-TET until its player gives another (MATH §2.1).
    tuning: Tuning,
    /// The table of the Kapteyn coefficients up to `feedback.series_beta_max`
    /// (MATH §9.5), where the band-limited form can apply: none where that
    /// setting is 0 or `feedback.model` is `dx7-discrete`.
    series: Option<Arc<Table>>,
}

/// The engine (MATH §0.3, §13, §14): the configuration that it was prepared
/// with, its parts, and the sample that it computes next.
#[derive(Debug, Clone)]
pub struct Engine {
    /// Its configuration, fixed when it is prepared.
    configuration: Configuration,
    /// Its tuning and its table of the Kapteyn coefficients.
    shared: Shared,
    /// Its parts, `part.count` of them.
    parts: Vec<PartState>,
    /// The engine sample that it computes next, from 0.
    sample: u64,
    /// The host sample that it gives next, from 0.
    host: u64,
    /// Nₗₐₜ, the output's latency in host samples (MATH §10.5).
    latency: u64,
    /// sₒᵤₜ, the engine samples by which the output's instant lies before the
    /// sample's, at which the voices are evaluated (MATH §10.5).
    delay: u64,
    /// ⌈`engine.idle_s`·fₑ⌉ (MATH §13.4).
    idle: f64,
    /// The design of the output's filters, which every part's take.
    design: Design,
    /// The master tune in octaves (MATH §2.4).
    master_tune: f64,
    /// The output's gain (MATH §14).
    gain: Lines,
    /// How many voices sound, as the pool of MATH §13.1 counts them.
    pool: usize,
    /// The order of the notes that have started and the keys that have been
    /// released, which the stealing policies compare.
    order: u64,
    /// How many notes it has been given ([`Played`]).
    given: u64,
    /// Room for the 2R windowed residuals of a discontinuity (MATH §10.10),
    /// none where R is 0 or a kernel takes the jumps.
    entries: Vec<[f64; 3]>,
    /// What its voices' runs of samples are worked on.
    bench: Bench,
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
    /// every part's `voice.count` slots and their voices, its equaliser and
    /// its decimators, and the table of the Kapteyn coefficients where the
    /// band-limited form can apply, taken now, as the engine is prepared and
    /// never on the audio thread (MATH §9.5, §10.7, §11.2, §13.1). It plays in 12-TET with
    /// A4 at `tuning.a4_hz` until a [`Kind::Tuning`] gives it another tuning, as that of
    /// Scala's files under `tuning.source = scala`, which its first sample can bring.
    ///
    /// # Errors
    ///
    /// [`Refusal::Decimators`] where the decimators cannot be made,
    /// [`Refusal::Equaliser`] where the equaliser cannot be designed,
    /// [`Refusal::Series`] where the table cannot be made, and
    /// [`Refusal::Memory`] where the memory cannot be had.
    pub fn prepared(configuration: Configuration, parts: &[part::Part]) -> Result<Self, Refusal> {
        let design = Design::new(&configuration)?;
        let series = series(&configuration)?;
        let (terms, steps) = (series.as_deref().map_or(0, Table::len), configuration.feedback.steps());
        let (depth, held) = rings(&design, &configuration)?;
        // The residuals' ring of sₒᵤₜ + R samples and the room for a
        // discontinuity's 2R, under no kernel (MATH §10.10).
        let reach = if configuration.kernel.order == 0 {
            configuration.reach
        } else {
            0
        };
        let length = ring(&design, reach)?;
        let movement = finite(configuration.control_glide_s * configuration.host_rate);
        let entries = zeros(reach.checked_mul(2).ok_or(Refusal::Memory)?, [0.0; 3])?;
        let mut index = 0;
        let built = room::each(configuration.part_count, || {
            let compiled = match parts.get(index) {
                Some(given) => CompiledPart::new(given, &configuration),
                None => CompiledPart::new(&part::Part::initial(index == 0), &configuration),
            };
            let streams = Streams::of(configuration.lfo_seed, u64::try_from(index).unwrap_or(u64::MAX));
            let slots = slots(&configuration, &compiled.patch, (terms, steps, depth)).ok()?;
            let controls = Controls::new(compiled, streams, &configuration);
            let mono = Mono {
                keys: room::empty(256 * 128)?,
                up: None,
                sounding: None,
            };
            let output = Output {
                equaliser: design.equaliser()?,
                decimators: design.decimators()?,
                silent: 0.0,
            };
            index += 1;
            Some(PartState {
                controls,
                slots,
                mono,
                output,
                level: Level::new(movement, design.latency())?,
                sums: room::filled(held, Sum::NONE)?,
                residuals: Residuals {
                    values: room::filled(length, 0.0)?,
                    until: None,
                    delay: design.delay(),
                },
                jets: room::filled(configuration.voice_count, None)?,
            })
        });
        let built = built.ok_or(Refusal::Memory)?;
        let bench = Bench::new(configuration.operators).ok_or(Refusal::Memory)?;
        let glide = finite(configuration.level_glide_s * configuration.host_rate);
        let gain = Lines::new(configuration.output_gain, glide, design.latency()).ok_or(Refusal::Memory)?;
        Ok(Self {
            shared: Shared {
                tuning: Tuning::equal(configuration.a4_hz),
                series,
            },
            idle: (configuration.idle_s * configuration.sample_rate).ceil(),
            delay: design.delay(),
            latency: design.latency(),
            design,
            configuration,
            parts: built,
            sample: 0,
            host: 0,
            master_tune: 0.0,
            gain,
            pool: 0,
            order: 0,
            given: 0,
            entries,
            bench,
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
            parts,
            sample,
            host,
            pool,
            order,
            given,
            shared: _,
            latency: _,
            delay: _,
            idle: _,
            design: _,
            master_tune: _,
            gain,
            entries: _,
            bench: _,
        } = self;
        for part in parts.iter_mut() {
            part.reset(configuration);
        }
        gain.reset();
        *sample = 0;
        *host = 0;
        *pool = 0;
        *order = 0;
        *given = 0;
    }

    /// Its configuration.
    #[must_use]
    pub const fn configuration(&self) -> &Configuration {
        &self.configuration
    }

    /// The engine sample that it computes next, from 0.
    #[must_use]
    pub const fn sample(&self) -> u64 {
        self.sample
    }

    /// Nₗₐₜ, the output's latency in host samples (MATH §10.5), which the host
    /// is told: the output's host sample Nₗₐₜ is the first that its input's
    /// first sample reaches.
    #[must_use]
    pub const fn latency(&self) -> u64 {
        self.latency
    }

    /// The design of its output's filters (MATH §10.7, §11.2), whose response
    /// the alias metric takes (§16.1).
    #[must_use]
    pub const fn design(&self) -> &Design {
        &self.design
    }

    /// Whether its output gives 0 until a voice sounds: no voice's record that
    /// its evaluation has yet to take sounds, nor does one of the voices whose sum
    /// its output has yet to take, every part's equaliser and
    /// decimators hold 0, and no residual of a discontinuity reaches an
    /// instant that the output has yet to take (MATH §10.10, §13.4, §14).
    #[must_use]
    pub fn quiet(&self) -> bool {
        let next = self.sample.checked_sub(self.delay);
        self.parts.iter().all(|part| {
            part.output.equaliser.holds_zero()
                && part.output.decimators.holds_zero()
                && (part.slots.rest() || part.slots.iter().all(|slot| slot.voice.quiet()))
                && (next.unwrap_or(0)..self.sample).all(|sample| !part.sum(sample).is_some_and(|sum| sum.sounds))
                && !part.residuals.pending(self.sample)
        })
    }

    /// How many of a part's slots are awake (MATH §13.4), as MATH §16's suites
    /// read it: those whose voices sound or have yet to be evaluated where they
    /// did, and those that the last sample's events changed; 0 beyond the parts.
    #[must_use]
    pub fn awake(&self, part: usize) -> usize {
        self.parts.get(part).map_or(0, |part| part.slots.awake())
    }

    /// How many samples the voice of a part's slot was last taken over at once, its
    /// outputs held until the engine came to them, 0 where it never was, as MATH §16's
    /// suites read it.
    #[must_use]
    pub fn ahead(&self, part: usize, slot: usize) -> usize {
        self.parts
            .get(part)
            .and_then(|part| part.slots.get(slot))
            .map_or(0, |slot| slot.ahead.count)
    }

    /// Lets go of what it keeps from one sample to the next only so as not to
    /// compute it again, the signal that it gives the same: every slot is
    /// awake until its next sample. MATH §16's suites hold an engine beside
    /// one that forgets before its samples.
    pub fn forget(&mut self) {
        let at = Instant::at(self.sample);
        for part in &mut self.parts {
            part.slots.rouse(at);
        }
    }

    /// Makes its voices walk every sample from here on (docs/DESIGN.md §6.2), the signal
    /// that it gives the same: MATH §16's suites hold an engine beside one that walks.
    pub fn walk(&mut self) {
        // Every slot, those at rest among them.
        self.forget();
        for part in &mut self.parts {
            part.slots.each(|_, slot| slot.voice.walk_always());
        }
    }

    /// How many voices sound, as the pool of MATH §13.1 counts them: those
    /// whose notes have not ended and that no other part has taken.
    #[must_use]
    pub const fn sounding(&self) -> usize {
        self.pool
    }

    /// The voice in a part's slot, none beyond them.
    #[must_use]
    pub fn voice(&self, part: usize, slot: usize) -> Option<&Voice> {
        self.parts.get(part)?.slots.get(slot).map(|slot| &slot.voice)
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
        Some(
            part.controls
                .context(&self.configuration, &self.shared, self.master_tune),
        )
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
    /// first (§14). The block runs as long as the shortest channel given; an
    /// event whose sample lies beyond the block acts at its last sample, and
    /// one that comes after an event of a later sample acts at that later
    /// sample. A block of no samples does nothing. The compiled parts that
    /// come with the block are those that its [`Kind::Patch`] events name, each
    /// of which leaves the part's previous one in its place.
    ///
    /// Host sample i is engine sample M·i (§11.1): its events act there, and
    /// the decimators give it from the engine samples up to there. At each
    /// engine sample the voices integrate the sample that ends there, those
    /// whose notes have ended there end (MATH §13.3), the events act, the
    /// output is taken, and the tiny states are flushed (§13.4): a voice that
    /// ends between two samples is free for the notes of the first sample
    /// after it, at every rate. Host samples up to the next event in which
    /// nothing sounds and the output holds nothing are 0, which computing each
    /// of them would give (§13.4), and are passed over together.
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
        let factor = 1_u64.checked_shl(self.configuration.stages).unwrap_or(u64::MAX);
        let channels = match self.configuration.channels {
            Channels::Stereo => 2,
            Channels::Mono => 1,
        };
        let mut next = 0;
        let mut index = 0;
        // The player's next event, at the block's first sample.
        let mut waiting = if length > 0 { caller.player.event() } else { None };
        while index < length {
            caller.offset = u32::try_from(index).unwrap_or(u32::MAX);
            let last = index + 1 == length;
            // The host sample at which the next event acts, the block's last
            // where it lies beyond the block, and the block's end where none
            // is left.
            let until = match events.get(next) {
                _ if waiting.is_some() => index,
                Some(event) => usize::try_from(event.offset).map_or(length - 1, |offset| offset.min(length - 1)),
                None => length,
            };
            if until > index && self.rests() {
                for channel in outputs.iter_mut().take(channels) {
                    if let Some(silence) = channel.get_mut(index..until) {
                        silence.fill(0.0);
                    }
                }
                self.pass(until - index);
                index = until;
                continue;
            }
            let target = self.host.saturating_mul(factor);
            // The last sample to which the voices may be taken ahead of the engine: the
            // one before the next event's, or the block's last.
            let left = u64::try_from(until.min(length - 1) - index).unwrap_or(0);
            let end = self.host.saturating_add(left).saturating_mul(factor);
            let end = if until < length { end.saturating_sub(1) } else { end };
            let value = loop {
                let at = Instant::at(self.sample);
                if self.sample > 0 && self.sample <= end {
                    let given = self.quietly(at, end, &mut caller);
                    self.sample = self.sample.saturating_add(1);
                    if let Some(value) = given {
                        break value;
                    }
                    continue;
                }
                if let Some(from) = self.sample.checked_sub(1) {
                    self.advance(Instant::at(from));
                }
                self.end(at, &mut caller);
                if self.sample == target {
                    while let Some(event) = events.get(next)
                        && (last || usize::try_from(event.offset).is_ok_and(|offset| offset <= index))
                    {
                        self.happen(&event.kind, at, patches, &mut caller);
                        next += 1;
                    }
                    while let Some(kind) = waiting {
                        self.happen(&kind, at, patches, &mut caller);
                        waiting = caller.player.event();
                    }
                }
                let given = self.output(at);
                self.flush();
                self.sample = self.sample.saturating_add(1);
                if let Some(value) = given {
                    break value;
                }
            };
            for channel in outputs.iter_mut().take(channels) {
                if let Some(slot) = channel.get_mut(index) {
                    *slot = value;
                }
            }
            self.host = self.host.saturating_add(1);
            index += 1;
        }
    }

    /// An event at an instant, the jumps that it makes in the voices that it changes
    /// band-limited (MATH §10.10).
    fn happen(&mut self, kind: &Kind, at: Instant, patches: &mut [CompiledPart], caller: &mut Caller<'_>) {
        let correcting = !self.entries.is_empty();
        if correcting {
            self.jets_before(kind, at);
        }
        self.act(kind, at, patches, caller);
        for part in &mut self.parts {
            part.controls.compare();
        }
        if correcting {
            self.jumps_after(kind, at);
        }
    }

    /// Whether nothing of it moves but the count of its samples, and its
    /// output gives 0, until an event comes (MATH §13.4): every slot of every
    /// part rests and its output gives nothing more ([`Engine::quiet`]).
    fn rests(&self) -> bool {
        self.parts.iter().all(|part| part.slots.rest()) && self.quiet()
    }

    /// Passes over so many host samples in which nothing of it moves but the
    /// count of its samples ([`Engine::rests`]): M engine samples for each, after
    /// which its decimators' next input is the one that it was. Its parts' counts
    /// of silent samples stay where they are: what they would set to 0 holds 0
    /// already. Of the sums that its parts hold, only the oldest may be of voices that
    /// sounded, whose place the first of these samples takes, as the output has come to
    /// it.
    fn pass(&mut self, samples: usize) {
        for part in &mut self.parts {
            part.hold(self.sample, Sum::NONE);
        }
        let samples = u64::try_from(samples).unwrap_or(u64::MAX);
        let factor = 1_u64.checked_shl(self.configuration.stages).unwrap_or(u64::MAX);
        self.host = self.host.saturating_add(samples);
        self.sample = self.sample.saturating_add(samples.saturating_mul(factor));
    }

    /// Every voice that sounds, its fading ones included, integrates the
    /// sample that runs one engine sample from an instant, and its part adds
    /// the residuals of the jumps that the voice finds inside it (MATH
    /// §10.10), slot by slot, each voice's in their order.
    fn advance(&mut self, from: Instant) {
        let Self {
            configuration,
            shared,
            parts,
            master_tune,
            entries,
            ..
        } = self;
        for part in parts.iter_mut() {
            let PartState {
                controls,
                slots,
                residuals,
                ..
            } = part;
            controls.rest(from);
            let context = controls.context(configuration, shared, *master_tune);
            slots.each(|_, slot| {
                slot.kept.rest(from);
                slot.advance(from, residuals, entries, &context);
            });
        }
    }

    /// The jets just before an event at an instant of each voice that the event may
    /// change, into its part's (MATH §10.10).
    fn jets_before(&mut self, kind: &Kind, at: Instant) {
        let Self {
            configuration,
            shared,
            parts,
            master_tune,
            ..
        } = self;
        for (part, state) in parts.iter_mut().enumerate() {
            let PartState {
                controls, slots, jets, ..
            } = state;
            let context = controls.context(configuration, shared, *master_tune);
            jets.fill(Some(Jet::ZERO));
            slots.each(|index, slot| {
                if kind.reaches(part, &controls.compiled, slot)
                    && let Some(jet) = jets.get_mut(index)
                {
                    let (voice, context) = slot.voiced(&context);
                    *jet = voice.jets(at, &context);
                }
            });
        }
    }

    /// The jumps that an event at an instant made, each voice's jets just after
    /// it less those just before it, added to its part's residuals, voice by
    /// voice in the parts' order and their slots' (MATH §10.10): nothing for a
    /// voice whose jets the engine does not compute on either side, or that
    /// the event left as it was.
    fn jumps_after(&mut self, kind: &Kind, at: Instant) {
        let Self {
            configuration,
            shared,
            parts,
            master_tune,
            entries,
            ..
        } = self;
        for (part, state) in parts.iter_mut().enumerate() {
            let PartState {
                controls,
                slots,
                residuals,
                jets,
                ..
            } = state;
            let context = controls.context(configuration, shared, *master_tune);
            slots.each(|index, slot| {
                if !kind.reaches(part, &controls.compiled, slot) {
                    return;
                }
                let before = jets.get(index).copied().flatten();
                let (voice, context) = slot.voiced(&context);
                if let (Some(before), Some(after)) = (before, voice.jets(at, &context)) {
                    let jumps = after - before;
                    if jumps != Jet::ZERO {
                        residuals.add(at, jumps, entries);
                    }
                }
            });
        }
    }

    /// An event acting at an instant, the compiled parts that come with its
    /// block given.
    fn act(&mut self, kind: &Kind, at: Instant, patches: &mut [CompiledPart], caller: &mut Caller<'_>) {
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
                let length = movement(&self.configuration);
                for part in self.reached(to) {
                    let PartState { controls, slots, .. } = part;
                    controls.move_to(controller, position, at, length);
                    slots.each(|_, slot| slot.settle(controls));
                }
            }
            Kind::Bend { to, position } => {
                let length = movement(&self.configuration);
                for part in self.reached(to) {
                    part.controls.bend_to(position, at, length);
                }
            }
            Kind::PartVolume { to, position } => {
                let host = self.host;
                for part in self.reached(to) {
                    part.level.volume.set(host, position);
                }
            }
            Kind::Expression { to, position } => {
                let host = self.host;
                for part in self.reached(to) {
                    part.level.expression.set(host, position);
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
            Kind::PerNote { ref notes, keys } => self.pitch_notes(notes, None, keys, at),
            Kind::Pitch { ref notes, pitch, keys } => self.pitch_notes(notes, Some(pitch), keys, at),
            Kind::NoteController {
                ref notes,
                controller,
                position,
            } => self.touch_notes(notes, controller, position, at),
            Kind::Volume { ref notes, volume } => {
                let length = movement(&self.configuration);
                for part in &mut self.parts {
                    // A slot that plays is awake.
                    part.slots.each(|_, slot| {
                        if slot.named(notes) {
                            slot.voice.move_volume(at, volume, length);
                        }
                    });
                }
            }
            Kind::Modulation { part, ref notes } => self.modulate(part, notes, at, caller),
            Kind::Gain { gain } => self.gain.set(self.host, gain),
            Kind::A4 { hz } => self.set_a4(hz, at),
            Kind::MasterTune { cents } => self.tune(cents),
            Kind::Tuning => self.retune(at, caller),
            Kind::Patch { part, index } => {
                if let Some(given) = patches.get_mut(index) {
                    self.exchange(part, given, at, caller);
                } else if let Some(mut given) = caller.player.compiled(index) {
                    self.exchange(part, &mut given, at, caller);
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
            if takes && self.sounds(part, &note, caller) {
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
    fn pitch_notes(&mut self, notes: &Notes, pitch: Option<f64>, keys: f64, at: Instant) {
        let Self {
            configuration,
            shared,
            parts,
            master_tune,
            ..
        } = self;
        for part in parts.iter_mut() {
            let PartState { controls, slots, .. } = part;
            let context = controls.context(configuration, shared, *master_tune);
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
                    let (kept, length) = (&mut slot.kept, movement(configuration));
                    kept.per_note.turn(at, to, length);
                    kept.look(&controls.compiled.patch.function, length, at);
                }
            });
        }
    }

    /// The position of a controller of their own of the notes that an event at an instant
    /// names, of the voices that play them, to which it moves from there on (MATH §7.1).
    fn touch_notes(&mut self, notes: &Notes, controller: Controller, position: f64, at: Instant) {
        let length = movement(&self.configuration);
        for PartState { controls, slots, .. } in &mut self.parts {
            slots.each(|_, slot| {
                if slot.named(notes)
                    && let Some(way) = slot.kept.positions.get_mut(controller.index())
                {
                    way.turn(at, position, length);
                    slot.kept.look(&controls.compiled.patch.function, length, at);
                    slot.settle(controls);
                }
            });
        }
    }

    /// The patches of the notes that an event names in a part, at an instant from which
    /// their voices play them ([`Voice::change`]).
    fn modulate(&mut self, part: usize, notes: &Notes, at: Instant, caller: &mut Caller<'_>) {
        let Self {
            configuration,
            shared,
            parts,
            master_tune,
            ..
        } = self;
        let Some(PartState { controls, slots, .. }) = parts.get_mut(part) else {
            return;
        };
        let context = controls.context(configuration, shared, *master_tune);
        slots.each(|_, slot| {
            if slot.named(notes)
                && let Some(note) = slot.note
            {
                slot.change(at, caller.player.own(part, &note).patch, &context, (&context, controls));
            }
        });
    }

    /// The master tune, in cents, from here on, which every part gives its voices.
    fn tune(&mut self, cents: f64) {
        self.master_tune = finite(cents / 1200.0);
        for part in &mut self.parts {
            part.controls.count();
        }
    }

    /// The player's tuning in the place of the one in use at an instant (MATH §2.1): every
    /// voice's pitch takes it there, its phases going on, and with it what goes by the pitch,
    /// the rates' key and the scaling key of `scaling.key = pitch` ([`Voice::change`]).
    fn retune(&mut self, at: Instant, caller: &mut Caller<'_>) {
        let Some(given) = caller.player.tuning() else {
            return;
        };
        core::mem::swap(&mut self.shared.tuning, given);
        self.take_tuning(given, at);
    }

    /// `tuning.a4_hz` at an instant (MATH §2.1), which moves what goes by it as a new tuning
    /// does.
    fn set_a4(&mut self, hz: f64, at: Instant) {
        if !(hz > 0.0 && hz.is_finite()) {
            return;
        }
        // A tuning has no memory of its own ([`Tuning`]).
        let old = self.shared.tuning.clone();
        self.shared.tuning.set_a4(hz);
        self.take_tuning(&old, at);
    }

    /// Takes every voice from an old tuning to the one in use at an instant.
    fn take_tuning(&mut self, old: &Tuning, at: Instant) {
        for PartState { controls, slots, .. } in &mut self.parts {
            controls.count();
            let new = controls.context(&self.configuration, &self.shared, self.master_tune);
            let previous = Context { tuning: old, ..new };
            for index in 0..slots.len() {
                if slots[index].voice.note().is_some()
                    && let Some(slot) = slots.wake(index, at)
                {
                    slot.follow(at, &previous, (&new, controls));
                }
            }
        }
    }

    /// Whether a note sounds in a part (MATH §2.1): where the tuning gives its key after
    /// transposition a pitch, or that key lies between two, or the note has a pitch of its
    /// own.
    fn sounds(&self, part: usize, note: &Played, caller: &mut Caller<'_>) -> bool {
        let tuning = &self.shared.tuning;
        tuning.full() || caller.player.pitch(note).is_some() || {
            let transpose = self.transpose(part, &caller.player.own(part, note));
            let controls = &self.parts[part].controls;
            let key = f64::from(note.key.get());
            let place = controls.place(key, transpose, &self.configuration, tuning);
            tuning.sounds(place.key())
        }
    }

    /// A part's new compiled patch at an instant, the compiled part given
    /// exchanged with the part's own (MATH §0.3, §4.7,
    /// §6.5, §7.3, §8.3, §13.5): the controllers' depths and the bend from the
    /// new function data, the part's LFO at a new speed or DELAY, each of its
    /// voices changed as [`Voice::change`] says, and, at a change between poly
    /// and mono, its voices released as their keys' releases would release
    /// them and its held keys and legato's direction forgotten. Nothing where
    /// the part lies beyond those there are.
    fn exchange(&mut self, part: usize, given: &mut CompiledPart, at: Instant, caller: &mut Caller<'_>) {
        let Some(state) = self.parts.get_mut(part) else {
            return;
        };
        let PartState { controls, slots, .. } = state;
        let (before, bend) = (controls.depths, controls.bend);
        core::mem::swap(&mut controls.compiled, given);
        controls.count();
        controls.settle();
        let length = movement(&self.configuration);
        controls.look(length, at);
        let old: &CompiledPart = given;
        let rate = self.configuration.sample_rate;
        let (was, is) = (&old.patch.lfo, &controls.compiled.patch.lfo);
        if !same(was.speed, is.speed) {
            controls.lfo.set_speed(at, is.speed, rate);
        }
        if !same(was.delay, is.delay) {
            controls.lfo.set_delay(at, is.delay, rate);
        }
        let switched = old.patch.function.mono != controls.compiled.patch.function.mono;
        let new = controls.context(&self.configuration, &self.shared, self.master_tune);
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
                && let Some(slot) = slots.wake(index, at)
            {
                slot.kept.look(&controls.compiled.patch.function, length, at);
                let asked = slot.note.filter(|_| slot.kept.plays && slot.playing());
                if let Some(note) = asked {
                    slot.change(at, caller.player.own(part, &note).patch, &previous, (&new, controls));
                } else {
                    slot.follow(at, &previous, (&new, controls));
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
            let portamento = self.poly_glide(part, slot, key, self.transpose(part, &own), at);
            let before = self.start(part, slot, (note, key), velocity, at, portamento, &own);
            if let Some(before) = before {
                self.over(before, caller);
            }
        }
    }

    /// The TRANSPOSE that a note plays in a part: its own patch's, or the part's.
    fn transpose(&self, part: usize, own: &Own<'_>) -> f64 {
        own.patch.unwrap_or(&self.parts[part].controls.compiled.patch).transpose
    }

    /// The glide with which a poly part's note starts in a slot at an instant
    /// (MATH §7.3), where its foot switch is on and its TIME is not 0: under
    /// retain from the key of the part's previous key-on, the voices that the
    /// sustain pedal holds keeping their pitches; under follow from where the
    /// slot's glide has left it, every other voice of the part whose key is up,
    /// whether the pedal holds it, it releases or it is silent, gliding from
    /// where it is to the note's pitch. None otherwise, nor from a part or a
    /// slot that has had no note.
    fn poly_glide(&mut self, part: usize, slot: usize, key: f64, transpose: f64, at: Instant) -> Portamento {
        let Self {
            configuration,
            shared,
            parts,
            master_tune,
            ..
        } = self;
        let PartState { controls, slots, .. } = &mut parts[part];
        let function = &controls.compiled.patch.function;
        if !controls.foot || function.portamento_speed.is_none() {
            return Portamento::Still;
        }
        let tuning = &shared.tuning;
        let target = controls.place(key, transpose, configuration, tuning);
        if !function.follow {
            return controls.previous.map_or(Portamento::Still, |from| {
                glide(
                    function,
                    configuration,
                    at,
                    apart(function, configuration, Place::new(from, tuning), target),
                )
            });
        }
        let context = controls.context(configuration, shared, *master_tune);
        for other in (0..slots.len()).filter(|&other| other != slot) {
            let held = &slots[other];
            let up = held.voice.note().is_some() && held.fading.is_none() && !(held.playing() && held.down);
            if up && let Some(held) = slots.wake(other, at) {
                let (voice, context) = held.voiced(&context);
                let target = controls.place(key, context.patch.transpose, configuration, tuning);
                let portamento = moved(function, configuration, at, voice, &context, target);
                voice.retarget(at, key, None, portamento, &context);
            }
        }
        let slot = &slots[slot];
        let context = slot.kept.context(&context);
        moved(function, configuration, at, &slot.voice, &context, target)
    }

    /// A key pressed in a mono part at an instant (MATH §7.3): held, a key
    /// pressed again leaving its place first; with none held before it sounds
    /// with a key event in the part's first slot, gliding under full time from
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
            && !self.sounds(part, &next, caller)
        {
            self.mono_let_go(part, |held| *held == next, caller);
        }
        let mono = &mut self.parts[part].mono;
        if mono.keys.is_empty() {
            if !choked && gone && mono.sounding.take().is_some() {
                self.release(part, 0, at);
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
    /// on; where it does not, a key-on in the part's first slot, gliding under
    /// full time from the voice's last pitch while the foot switch is on.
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
        if !self.parts[part].slots[0].playing() || !self.parts[part].slots[0].down {
            let Some(slot) = self.mono_slot(part, at) else {
                return;
            };
            let own = caller.player.own(part, &note);
            let portamento = self.mono_glide(part, key, self.transpose(part, &own), true, at);
            let before = self.start(part, slot, (note, key), held.velocity, at, portamento, &own);
            if let Some(before) = before {
                self.over(before, caller);
            }
        } else {
            let own = caller.player.own(part, &note);
            let portamento = self.mono_glide(part, key, self.transpose(part, &own), false, at);
            let Self {
                configuration,
                shared,
                parts,
                master_tune,
                ..
            } = self;
            let PartState { controls, slots, .. } = &mut parts[part];
            let context = controls.context(configuration, shared, *master_tune);
            let mut before = None;
            if let Some(first) = slots.wake(0, at) {
                first.kept.begin(&own);
                if first.kept.plays || own.patch.is_some() {
                    first.change(at, own.patch, &context, (&context, controls));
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
    fn mono_glide(&self, part: usize, key: f64, transpose: f64, first: bool, at: Instant) -> Portamento {
        let state = &self.parts[part];
        let controls = &state.controls;
        let function = &controls.compiled.patch.function;
        let glides = if function.follow { controls.foot } else { !first };
        if !glides {
            return Portamento::Still;
        }
        let slot = &state.slots[0];
        let context = controls.context(&self.configuration, &self.shared, self.master_tune);
        let context = slot.kept.context(&context);
        let target = controls.place(key, transpose, &self.configuration, &self.shared.tuning);
        moved(function, &self.configuration, at, &slot.voice, &context, target)
    }

    /// The slot in which a mono part's key sounds with a key event at an
    /// instant: its first, whose voice goes on from where it is while it
    /// sounds; where it does not, while the pool has a voice to spare, or else
    /// taking another part's voice by the part's policy, which fades out. None
    /// where its first slot fades out itself or nothing can be taken.
    fn mono_slot(&mut self, part: usize, at: Instant) -> Option<usize> {
        let first = self.parts[part].slots.first()?;
        if first.playing() {
            return Some(0);
        }
        if !first.free() {
            return None;
        }
        if self.pool < self.configuration.voice_count {
            return Some(0);
        }
        let (other, taken) = self.others(part, at)?;
        self.fade(other, taken, at);
        Some(0)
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
            master_tune,
            order,
            pool,
            ..
        } = self;
        let PartState { controls, slots, .. } = &mut parts[part];
        if configuration.lfo_scope == LfoScope::Part {
            let lfo = &controls.compiled.patch.lfo;
            let (sync, delay) = (lfo.sync, lfo.delay);
            controls.lfo.key_on(at, sync, delay, configuration.sample_rate);
        }
        let nth = controls.notes;
        let context = controls.context(configuration, shared, *master_tune);
        let held = slots.wake(slot, at)?;
        // A voice that sounds goes on under the patch that it plays from here on, and under
        // the positions of the note that it now plays.
        held.kept.begin(own);
        if !fresh && (held.kept.plays || own.patch.is_some()) {
            held.change(at, own.patch, &context, (&context, controls));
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
        held.started = *order;
        held.fading = None;
        *order = order.saturating_add(1);
        controls.notes = nth.saturating_add(1);
        controls.last = Some(slot);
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
            && let Some(slot) = state.after_last(Slot::free)
        {
            return Some(slot);
        }
        if let Some(slot) = self.own(part, at) {
            return Some(slot);
        }
        let free = self.parts[part].after_last(Slot::free)?;
        let (other, taken) = self.others(part, at)?;
        self.fade(other, taken, at);
        Some(free)
    }

    /// The voice in a part's slot that another part's note takes at an instant
    /// (MATH §13.2), or that a choke stops (§13.3): it fades out, counted by the pool no
    /// longer, and no event of its part reaches it, so that a mono part, which plays in
    /// its first slot, has then no key that sounds.
    fn fade(&mut self, part: usize, slot: usize, at: Instant) {
        let state = &mut self.parts[part];
        if let Some(held) = state.slots.wake(slot, at) {
            held.fading = Some(at);
            held.voice.fade(at);
        }
        if slot == 0 {
            state.mono.sounding = None;
        }
        self.pool = self.pool.saturating_sub(1);
    }

    /// The loudest carrier's level of the voice in a part's slot at an instant,
    /// as `voice.steal = quietest` compares them.
    fn loudest(&self, part: usize, slot: usize, at: Instant) -> f64 {
        let state = &self.parts[part];
        let context = state
            .controls
            .context(&self.configuration, &self.shared, self.master_tune);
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
    /// takes them: from the one after the slot that it gave last, round to it.
    fn candidates(&self, part: usize) -> impl Iterator<Item = (usize, usize)> + Clone + '_ {
        let state = &self.parts[part];
        let count = state.slots.len();
        let first = state.controls.last.map_or(0, |last| last + 1);
        (0..count)
            .map(move |step| (part, (first + step) % count.max(1)))
            .filter(|&(part, slot)| self.parts[part].slots[slot].playing())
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
            master_tune,
            order,
            ..
        } = self;
        let PartState { controls, slots, .. } = &mut parts[part];
        let Some(held) = slots.wake(slot, at) else {
            return;
        };
        held.down = false;
        held.released = *order;
        *order = order.saturating_add(1);
        if controls.sustain {
            held.sustained = true;
        } else {
            let context = controls.context(configuration, shared, *master_tune);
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
            master_tune,
            ..
        } = self;
        let PartState { controls, slots, .. } = &mut parts[part];
        controls.sustain = on;
        if on {
            return;
        }
        let context = controls.context(configuration, shared, *master_tune);
        // A slot that the pedal holds is awake.
        slots.each(|_, held| {
            if held.sustained {
                held.sustained = false;
                let (voice, context) = held.voiced(&context);
                voice.key_off(at, &context);
            }
        });
    }

    /// The output at an engine sample's instant after its events (MATH §10.5,
    /// §11.2, §14): each voice records the instant, and is evaluated at the
    /// output's instant, sₒᵤₜ engine samples before, from its record there, or
    /// under no kernel, whose voices' operators all lie at one instant, at once,
    /// its part holding the voices' sum until the output's instant comes to it, a
    /// fading voice's output scaled by its fade there; each part sums its voices
    /// in the order of its slots, adds its discontinuities' residuals there
    /// (§10.10), and takes the sum through its equaliser and its decimators; and
    /// where they give a host sample, the output is `output.gain` times each
    /// part's, added in the order of the parts' indices, each product and sum
    /// no further than binary64's largest finite number. Before the output's
    /// instant reaches the engine's first sample, the voices give nothing. A
    /// part's equaliser and decimators are set to 0 once it has been silent at the output's
    /// instant for ⌈`engine.idle_s`·fₑ⌉ engine samples, at least one, each of
    /// its voices silent or ended and no residual reaching the output's instant
    /// or one after it (§13.4).
    fn output(&mut self, at: Instant) -> Option<f64> {
        let Self {
            configuration,
            shared,
            parts,
            master_tune,
            gain,
            host,
            latency,
            delay,
            idle,
            ..
        } = self;
        let mut output = None;
        for part in parts.iter_mut() {
            let evaluated = part.evaluated(at, *delay);
            let PartState { controls, slots, .. } = part;
            let context = controls.context(configuration, shared, *master_tune);
            let mut now = Sum::NONE;
            slots.each(|_, slot| now.add(slot.give(at, evaluated, &context)));
            if let Some(given) = part.give(now, at, *delay, *idle) {
                let instant = host.saturating_sub(*latency);
                output = Some(mixed(output, (gain.at(instant), part.level.at(instant)), given));
            }
        }
        output
    }

    /// A whole engine sample at which no event acts, as [`Engine::advance`],
    /// [`Engine::end`], [`Engine::output`] and [`Engine::flush`] take it, slot by slot,
    /// which nothing but an event relates to one another: a voice in a stretch in which
    /// nothing of its laws changes is taken as many samples ahead at once as it can be,
    /// up to `last` ([`Slot::ahead`]), the last sample before the next event's or the
    /// last that the engine is asked for.
    fn quietly(&mut self, at: Instant, last: u64, caller: &mut Caller<'_>) -> Option<f64> {
        let Self {
            configuration,
            shared,
            parts,
            master_tune,
            gain,
            host,
            latency,
            delay,
            idle,
            pool,
            entries,
            bench,
            ..
        } = self;
        let from = Instant::at(at.sample().saturating_sub(1));
        let glide = finite(configuration.level_glide_s * configuration.sample_rate);
        let (mut output, mut ended) = (None, false);
        for part in parts.iter_mut() {
            let evaluated = part.evaluated(at, *delay);
            let PartState {
                controls,
                slots,
                residuals,
                ..
            } = part;
            controls.rest(from);
            let context = controls.context(configuration, shared, *master_tune);
            let mut now = Sum::NONE;
            slots.settle(|slot| {
                slot.kept.rest(from);
                if let Some(ahead) = slot.ahead(at, last, bench, &context) {
                    now.add(ahead);
                    return false;
                }
                slot.advance(from, residuals, entries, &context);
                if let Some(counted) = slot.end(at, glide, &context) {
                    *pool = pool.saturating_sub(usize::from(counted));
                    ended = true;
                }
                now.add(slot.give(at, evaluated, &context));
                slot.rest(configuration.flush_below)
            });
            if let Some(given) = part.give(now, at, *delay, *idle) {
                let instant = host.saturating_sub(*latency);
                output = Some(mixed(output, (gain.at(instant), part.level.at(instant)), given));
            }
        }
        if ended {
            self.leave(caller);
        }
        output
    }

    /// The end of each voice whose note has ended at an engine sample, or
    /// whose fade has reached 0 there (MATH §13.3), tested before the sample's
    /// events act, so that a note at an instant that several rates share finds
    /// the same voices free at each.
    fn end(&mut self, at: Instant, caller: &mut Caller<'_>) {
        let Self {
            configuration,
            shared,
            parts,
            master_tune,
            pool,
            ..
        } = self;
        let glide = finite(configuration.level_glide_s * configuration.sample_rate);
        let mut ended = false;
        for part in parts.iter_mut() {
            let PartState { controls, slots, .. } = part;
            let context = controls.context(configuration, shared, *master_tune);
            slots.each(|_, slot| {
                if let Some(counted) = slot.end(at, glide, &context) {
                    *pool = pool.saturating_sub(usize::from(counted));
                    ended = true;
                }
            });
        }
        if ended {
            self.leave(caller);
        }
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

    /// At every sample, after its output, the voices' feedback states below
    /// `engine.flush_below`, 2⁻⁵⁰⁰ by default, are set to 0 (MATH §13.4), so
    /// that none keeps a subnormal from one sample to the next, however fast it
    /// decays; and the slots whose voices have nothing left to do rest from
    /// here on, their states flushed.
    fn flush(&mut self) {
        let below = self.configuration.flush_below;
        for part in &mut self.parts {
            part.slots.settle(|slot| slot.rest(below));
        }
    }
}
