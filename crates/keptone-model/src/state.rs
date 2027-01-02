// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The native state (docs/STATE-FORMAT.md): what Keptone saves of itself and
//! reads back, a text in the subset of JSON that [`crate::json`] reads.
//!
//! A [`State`] holds every setting, the Scala files of the tuning, the system
//! set-up, the parts, as many as `part.count` says, each with its patch, the
//! memories of voices and of performances from which program changes select, and
//! the performance and the system set-up of an instrument that are kept
//! (docs/DESIGN.md §11.7). [`write`](fn@write) writes one as text, and [`read`] makes one of a text, or refuses the text whole
//! and says where in it and why (docs/DESIGN.md §11.1). A state holds each
//! value exactly, every number a binary64 written as the shortest text that
//! reads back as it, and a reader takes nothing it cannot hold so: a member
//! that the state's version has and the text lacks, a value of another kind
//! than its member's or one that its member does not take, as a number that
//! is not finite, is refused, the text's line and column given. A number is
//! taken beyond its instrument's scale as well (docs/MATH.md §0.5). What a
//! later version adds, which this one does not know, is kept as it was read and
//! written back after what it knows, at every level, so that a state passes
//! through an older Keptone whole.
//!
//! Each patch, a part's or the memory's, carries the SHA-256 of its members,
//! written in the canonical form of RFC 8785 \[RFC8785\]: those of the voice, the
//! supplement and the fractional scaling, a later version's among them. A digest
//! that is not theirs is reported as a [`Finding`], the state is read all the
//! same, and it is written with theirs.
//!
//! A patch by itself is a text of the same form, for a file of its own or for another program: what a voice of the
//! memory has, with a name of its format and the same version ([`write_patch`], [`read_patch`]).

use std::collections::HashSet;
use std::fmt;

use crate::dx7ii::{FractionalScaling, Offset};
use crate::graph::{self, Edge, Graph, UserGraph};
use crate::id::{Area, Kind, PartParameter, SWITCHED, SystemParameter};
use crate::json::{self, Number, Object, Value};
use crate::part::Part;
use crate::patch::Patch;
use crate::scala::{self, Mapping, Scale};
use crate::settings::{self, SPECS, Settings};
use crate::sha256;
use crate::supplement::Supplement;
use crate::system::System;
use crate::syx::{KeptPerformance, KeptSetup, PerformanceForm, SetupForm};
use crate::voice::{self, Name};

/// The format's name, which a state gives as its member `format`.
pub const FORMAT: &str = "keptone-state";

/// The name of a patch's format where it is by itself, which its text gives in the same place.
pub const PATCH_FORMAT: &str = "keptone-patch";

/// The version of both formats that this build writes, the first: what members
/// a state of it holds. A later version adds members and changes none.
pub const VERSION: u64 = 1;

/// The member of a part, and of a voice of the memory, that holds its patch's
/// digest.
const DIGEST: &str = "patch.sha256";

/// The member of a part, and of a voice of the memory, that holds the voice's
/// name.
const NAME: &str = "voice.name";

/// The member of a part that holds the place in the memory of voices that was
/// selected last for it.
const PROGRAM: &str = "part.program";

/// How the names of the members that belong to a patch begin, in this version
/// and in those to come: every such member is in the patch's digest,
/// but the digest itself.
const OF_PATCH: [&str; 5] = ["voice.", "supplement.", "fractional_scaling.", "graph.", "patch."];

/// The members of the graph that a user has drawn for a patch, in the order it writes them: the
/// modulations, the feedback edges, the carriers and where its operators are drawn.
const USER_GRAPH: [&str; 4] = ["graph.modulations", "graph.feedbacks", "graph.carriers", "graph.places"];

/// How many groups of keys a fractional scaling gives a level for.
const GROUPS: usize = 40;

/// The members of a state that this build knows, in the order it writes them.
const STATE_MEMBERS: [&str; 10] = [
    "format",
    "version",
    "settings",
    "tuning",
    "system",
    "parts",
    "memory",
    "performances",
    "performance",
    "setup",
];

/// The members of a performance and of an instrument's system set-up, in the
/// order it writes them; the last the performance's that the parts were given
/// last alone has.
const DATA_MEMBERS: [&str; 3] = ["format", "data", "place"];

/// The names of the forms in which a performance's data are.
const PERFORMANCE_FORMATS: [(&str, PerformanceForm); 5] = [
    ("dx1", PerformanceForm::Dx1),
    ("dx1-packed", PerformanceForm::Dx1Packed),
    ("dx7ii", PerformanceForm::Dx7ii),
    ("tx802", PerformanceForm::Tx802),
    ("tx802-packed", PerformanceForm::Tx802Packed),
];

/// The names of the forms in which a system set-up's data are.
const SETUP_FORMATS: [(&str, SetupForm); 3] = [
    ("dx7ii", SetupForm::Dx7ii),
    ("dx7s", SetupForm::Dx7s),
    ("tx802", SetupForm::Tx802),
];

/// U+FEFF in UTF-8, the byte order mark, which [`write`](fn@write) never writes
/// and [`read`] passes over at a text's start.
const BYTE_ORDER_MARK: &[u8] = b"\xef\xbb\xbf";

/// The members of the tuning that this build knows, in the order it writes
/// them.
const TUNING_MEMBERS: [&str; 2] = ["scale", "keyboard_mapping"];

/// A Scala file of the tuning, kept as its text beside what it says.
#[derive(Debug, Clone, PartialEq)]
pub struct ScalaFile<T> {
    /// The file's text, as it was given.
    text: String,
    /// What it says.
    value: T,
}

impl<T> ScalaFile<T> {
    /// The file's text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What it says.
    #[must_use]
    pub const fn value(&self) -> &T {
        &self.value
    }
}

impl ScalaFile<Scale> {
    /// The scale of a `.scl` file's text.
    ///
    /// # Errors
    ///
    /// Where the text is not a scale ([`scala::parse_scl`]).
    pub fn scale(text: String) -> Result<Self, scala::Error> {
        scala::parse_scl(text.as_bytes()).map(|value| Self { text, value })
    }
}

impl ScalaFile<Mapping> {
    /// The keyboard mapping of a `.kbm` file's text.
    ///
    /// # Errors
    ///
    /// Where the text is not a keyboard mapping ([`scala::parse_kbm`]).
    pub fn keyboard_mapping(text: String) -> Result<Self, scala::Error> {
        scala::parse_kbm(text.as_bytes()).map(|value| Self { text, value })
    }
}

/// The Scala files that the tuning takes where `tuning.source` is `scala`
/// (docs/MATH.md §2.1), each if there is one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tuning {
    /// The scale.
    pub scale: Option<ScalaFile<Scale>>,
    /// The keyboard mapping.
    pub keyboard_mapping: Option<ScalaFile<Mapping>>,
}

/// What a state holds beside its parts, a voice of the memory, a performance or
/// an instrument's system set-up, and the members of a later version's it was
/// read with, which go with it where another takes its place.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored<T> {
    /// What it is.
    value: T,
    /// The members it was read with that this build does not know.
    kept: Object,
}

impl<T> Stored<T> {
    /// Something, stored.
    #[must_use]
    pub fn new(value: T) -> Self {
        Self {
            value,
            kept: Object::new(),
        }
    }

    /// What it is.
    #[must_use]
    pub const fn value(&self) -> &T {
        &self.value
    }
}

/// The performance that the parts were given last (docs/DESIGN.md §11.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Performed {
    /// Its data, as they came.
    pub performance: KeptPerformance,
    /// The place in the memory of performances, from 0, from which a program
    /// change gave it, if one did.
    pub place: Option<usize>,
}

/// A state: every setting, the tuning's Scala files, the system set-up, the
/// parts, as many as `part.count` says, the memories of voices and of
/// performances, the performance and the system set-up of an instrument that are
/// kept, and the members of a later version's it was read with.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// Every setting.
    settings: Settings,
    /// The tuning's Scala files.
    pub tuning: Tuning,
    /// The system set-up.
    pub system: System,
    /// The parts.
    parts: Vec<Part>,
    /// The memory of voices, as many as the user has put there.
    pub memory: Vec<Stored<Patch>>,
    /// The memory of performances, as many as the user has put there.
    pub performances: Vec<Stored<KeptPerformance>>,
    /// The performance that the parts were given last, if they were given one.
    pub performance: Option<Stored<Performed>>,
    /// The system set-up that an instrument sent last, if one has.
    pub setup: Option<Stored<KeptSetup>>,
    /// The members it was read with that this build does not know.
    kept: Kept,
}

/// The members of a state's objects that this build does not know, each
/// object's in the order they were read, to be written after the members it
/// knows.
#[derive(Debug, Clone, PartialEq, Default)]
struct Kept {
    /// The state's own.
    state: Object,
    /// The settings'.
    settings: Object,
    /// The tuning's.
    tuning: Object,
    /// The system set-up's.
    system: Object,
    /// Each part's, one for each part.
    parts: Vec<Object>,
}

impl State {
    /// The state that Keptone starts in: every setting at its default, no
    /// Scala file, the system set-up as it starts, as many parts as `part.count`
    /// says, as they start, the first on and the others off (docs/MATH.md §13.5),
    /// memories of no voice and no performance, and nothing kept of an instrument.
    #[must_use]
    pub fn new() -> Self {
        let settings = Settings::new();
        let count = part_count(&settings);
        Self {
            settings,
            tuning: Tuning::default(),
            system: System::initial(),
            parts: (0..count).map(|index| Part::initial(index == 0)).collect(),
            memory: Vec::new(),
            performances: Vec::new(),
            performance: None,
            setup: None,
            kept: Kept {
                parts: vec![Object::new(); count],
                ..Kept::default()
            },
        }
    }

    /// The settings.
    #[must_use]
    pub const fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Sets the setting of a number to a value, as [`Settings::set`] does,
    /// and says whether it did. Setting `part.count` adds parts, off as they
    /// start, or takes the last away with what they were read with, so that
    /// there are as many as it says; a count of more parts than memory can be
    /// had for is not taken, and leaves the state as it was.
    pub fn set_setting(&mut self, number: u16, value: settings::Value) -> bool {
        let before = self.settings.clone();
        if !self.settings.set(number, value) {
            return false;
        }
        let count = part_count(&self.settings);
        let more = count.saturating_sub(self.parts.len());
        if self.parts.try_reserve_exact(more).is_err() || self.kept.parts.try_reserve_exact(more).is_err() {
            self.settings = before;
            return false;
        }
        self.parts.truncate(count);
        while self.parts.len() < count {
            self.parts.push(Part::initial(false));
        }
        self.kept.parts.resize_with(count, Object::new);
        true
    }

    /// The parts, the first first.
    #[must_use]
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The parts, to change; how many there are, `part.count` says.
    pub fn parts_mut(&mut self) -> &mut [Part] {
        &mut self.parts
    }

    /// Gives the part of an index another patch, if there is the part, and says whether
    /// there is: what a later version's the patch before it was read with goes with it.
    pub fn set_patch(&mut self, index: usize, patch: Patch) -> bool {
        let (Some(part), Some(kept)) = (self.parts.get_mut(index), self.kept.parts.get_mut(index)) else {
            return false;
        };
        part.patch = patch;
        *kept = kept_of(kept, of_patch);
        true
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

/// Whose patch a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// A part's, by its index, 0 for the first.
    Part(usize),
    /// The memory's, by its place there, 0 for the first.
    Memory(usize),
}

/// What reading a state found that it read all the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// A patch gave a digest that its members do not have. The state is written
    /// with the one they have.
    Digest {
        /// Whose patch it is.
        place: Place,
        /// What it gave.
        found: String,
        /// The digest its patch's members have.
        computed: String,
    },
}

/// Why a text is not a state, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The offset in the text of what is wrong: of the name of the member
    /// whose value is wrong, of the opening brace of the object that lacks a
    /// member, or where the text stopped being JSON.
    pub offset: usize,
    /// Its line, counted from 1, as [`json::Error`] counts it.
    pub line: usize,
    /// Its column, counted from 1 in characters.
    pub column: usize,
    /// The place in the state of what is wrong, as a JSON Pointer
    /// \[RFC6901\], as `/parts/0/voice.op6.eg.rate.1`; empty for the text
    /// itself, where it is not JSON.
    pub pointer: String,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.pointer.is_empty() {
            write!(
                formatter,
                "{} at line {}, column {}",
                self.message, self.line, self.column
            )
        } else {
            write!(
                formatter,
                "{} at {}, line {}, column {}",
                self.message, self.pointer, self.line, self.column
            )
        }
    }
}

impl std::error::Error for Error {}

/// The state of a text, and what was found in it that it was read with all
/// the same; the text's arrays and objects may nest `max_depth` deep at the
/// most (`json.max_depth`, docs/MATH.md §17), and a state nests four deep.
///
/// # Errors
///
/// Where the text is not JSON, or not a state that this build can hold
/// exactly: where it is not of this format or of a version; lacks a member
/// that its version has, a member of a supplement or a fractional scaling
/// among them where it has another; holds a value of another kind than its
/// member's or one that its member does not take, as a number that is not
/// finite, or a Scala file that does not read; or holds
/// another count of parts than `part.count` says.
///
/// A byte order mark at the text's start, U+FEFF, is passed over, as
/// \[RFC8259\] §8.1 lets a reader do, and the text's offsets, lines and
/// columns are counted from after it, as an editor that hides it shows them.
pub fn read(bytes: &[u8], max_depth: usize) -> Result<(State, Vec<Finding>), Error> {
    let (reader, value) = Reader::new(bytes, max_depth, "state")?;
    let state = reader.whole(&value, FORMAT)?;
    let (settings, kept_settings) = read_settings(&reader, &reader.member(state, "", "settings")?)?;
    let (tuning, kept_tuning) = read_tuning(&reader, &reader.member(state, "", "tuning")?)?;
    let (system, kept_system) = read_system(&reader, &reader.member(state, "", "system")?)?;
    let names = Names::new();
    let parts = read_parts(
        &reader,
        &reader.member(state, "", "parts")?,
        part_count(&settings),
        &names,
    )?;
    let mut findings = parts.findings;
    let memory = read_memory(&reader, &reader.member(state, "", "memory")?, &names, &mut findings)?;
    let performances = read_performances(&reader, &reader.member(state, "", "performances")?)?;
    let performance = read_performance(&reader, &reader.member(state, "", "performance")?)?;
    let setup = read_setup(&reader, &reader.member(state, "", "setup")?)?;
    let kept = Kept {
        state: kept_of(state, |name| STATE_MEMBERS.contains(&name)),
        settings: kept_settings,
        tuning: kept_tuning,
        system: kept_system,
        parts: parts.kept,
    };
    Ok((
        State {
            settings,
            tuning,
            system,
            parts: parts.parts,
            memory,
            performances,
            performance,
            setup,
            kept,
        },
        findings,
    ))
}

/// The patch of a text that has one by itself, with the members of a later version's that it was read with; and the digest
/// that the text gave and the one that its members have, where the two differ. A byte order mark is passed over, and the
/// text's nesting bounded, as [`read`] does.
///
/// # Errors
///
/// Where the text is not JSON, not of this format or of a version, or not a patch that this build can hold exactly, for the
/// same reasons as a state.
pub fn read_patch(bytes: &[u8], max_depth: usize) -> Result<(Stored<Patch>, Option<[String; 2]>), Error> {
    let (reader, value) = Reader::new(bytes, max_depth, "patch")?;
    let (object, names) = (reader.whole(&value, PATCH_FORMAT)?, Names::new());
    let held = Held {
        reader: &reader,
        object,
        at: "",
    };
    let mut part = Part::initial(false);
    let digests = fill_patch(held, &mut part, &names)?;
    let is_known = |name: &str| STATE_MEMBERS[..2].contains(&name) || names.of_a_patch(name);
    let patch = Stored {
        value: part.patch,
        kept: kept_of(object, is_known),
    };
    Ok((patch, digests))
}

/// A patch by itself as text (docs/STATE-FORMAT.md §12): an object of its format, its version and then what a voice of a
/// state's memory has, written as a state is.
#[must_use]
pub fn write_patch(patch: &Stored<Patch>) -> String {
    let mut object = Object::new();
    push_head(&mut object, PATCH_FORMAT);
    push_stored(&mut object, patch, &Names::new());
    json::write(&Value::Object(object))
}

/// A state as text (docs/STATE-FORMAT.md): an object of its format, its
/// version, its settings, its tuning, its system set-up, its parts, its memories
/// of voices and of performances, and the performance and the system set-up of an
/// instrument that are kept, each object's members as this build knows them and then those of a
/// later version's, a member to a line; every number as
/// [`json::Number::from_f64`] writes it, and each patch with the digest of its
/// members.
#[must_use]
pub fn write(state: &State) -> String {
    let names = Names::new();
    let mut settings = Object::new();
    for (number, spec) in (0_u16..).zip(SPECS.iter()) {
        if let Some(value) = state.settings.get(number) {
            settings.push(spec.name, spec.written(value));
        }
    }
    extend(&mut settings, &state.kept.settings);
    let mut tuning = Object::new();
    let text = |text: &str| Value::String(text.to_owned());
    tuning.push(
        TUNING_MEMBERS[0],
        state
            .tuning
            .scale
            .as_ref()
            .map_or(Value::Null, |file| text(file.text())),
    );
    tuning.push(
        TUNING_MEMBERS[1],
        state
            .tuning
            .keyboard_mapping
            .as_ref()
            .map_or(Value::Null, |file| text(file.text())),
    );
    extend(&mut tuning, &state.kept.tuning);
    let mut system = Object::new();
    for parameter in SystemParameter::all() {
        system.push(
            parameter.name(),
            parameter_value(parameter.kind(), state.system.value(parameter)),
        );
    }
    extend(&mut system, &state.kept.system);
    let parts = state
        .parts
        .iter()
        .zip(&state.kept.parts)
        .map(|(part, kept)| Value::Object(part_object(part, kept, &names)))
        .collect();
    let memory = state
        .memory
        .iter()
        .map(|stored| {
            let mut object = Object::new();
            push_stored(&mut object, stored, &names);
            Value::Object(object)
        })
        .collect();
    let performances = state.performances.iter().map(|stored| {
        let performance = &stored.value;
        data_object(
            &PERFORMANCE_FORMATS,
            performance.form(),
            performance.data(),
            None,
            &stored.kept,
        )
    });
    let performance = state.performance.as_ref().map_or(Value::Null, |stored| {
        let Performed { performance, place } = &stored.value;
        let place = Some(place_value(*place));
        data_object(
            &PERFORMANCE_FORMATS,
            performance.form(),
            performance.data(),
            place,
            &stored.kept,
        )
    });
    let setup = state.setup.as_ref().map_or(Value::Null, |stored| {
        data_object(
            &SETUP_FORMATS,
            stored.value.form(),
            stored.value.data(),
            None,
            &stored.kept,
        )
    });
    let mut object = Object::new();
    push_head(&mut object, FORMAT);
    object.push(STATE_MEMBERS[2], Value::Object(settings));
    object.push(STATE_MEMBERS[3], Value::Object(tuning));
    object.push(STATE_MEMBERS[4], Value::Object(system));
    object.push(STATE_MEMBERS[5], Value::Array(parts));
    object.push(STATE_MEMBERS[6], Value::Array(memory));
    object.push(STATE_MEMBERS[7], Value::Array(performances.collect()));
    object.push(STATE_MEMBERS[8], performance);
    object.push(STATE_MEMBERS[9], setup);
    extend(&mut object, &state.kept.state);
    json::write(&Value::Object(object))
}

/// The names of a part's members, a voice of the memory's among them, that this
/// build knows, but for those of operators after the sixth, of which there is no last.
struct Names {
    /// Each parameter's of six operators, in the order of their IDs.
    parameters: Vec<(PartParameter, String)>,
    /// The members of each operator's fractional scaling, its offset and its
    /// levels, OP1's first.
    scalings: [(String, String); 6],
    /// Every one of them, the voice's name and the patch's digest as well.
    known: HashSet<String>,
}

impl Names {
    /// The names.
    fn new() -> Self {
        let parameters: Vec<(PartParameter, String)> = PartParameter::all(OF_A_VOICE)
            .map(|parameter| (parameter, parameter.name()))
            .collect();
        let scalings: [(String, String); 6] = std::array::from_fn(|place| {
            let operator = format!("fractional_scaling.op{}", place + 1);
            (format!("{operator}.offset"), format!("{operator}.levels"))
        });
        let known = parameters
            .iter()
            .map(|(_, name)| name.clone())
            .chain(
                scalings
                    .iter()
                    .flat_map(|(offset, levels)| [offset.clone(), levels.clone()]),
            )
            .chain([PROGRAM, NAME, DIGEST].into_iter().chain(USER_GRAPH).map(str::to_owned))
            .collect();
        Self {
            parameters,
            scalings,
            known,
        }
    }

    /// The parameters of an area and their names, in the order of their IDs.
    fn of(&self, area: Area) -> impl Iterator<Item = &(PartParameter, String)> {
        self.parameters
            .iter()
            .filter(move |(parameter, _)| parameter.area() == area)
    }

    /// Whether this build knows a member of a part by its name.
    fn know(&self, name: &str) -> bool {
        self.known.contains(name) || PartParameter::of_name(name).is_some()
    }

    /// Whether it knows one of a voice of the memory.
    fn of_a_patch(&self, name: &str) -> bool {
        self.know(name) && (name == DIGEST || of_patch(name))
    }
}

/// How many operators a voice has.
const OF_A_VOICE: usize = 6;

/// The parameters of an operator and their names, in the order of their IDs.
fn of_an_operator(index: usize) -> impl Iterator<Item = (PartParameter, String)> {
    let every = (0..).map_while(move |field| PartParameter::of_an_operator(index, field));
    every.map(|parameter| (parameter, parameter.name()))
}

/// What is wrong with a number out of its parameter's kind.
const NOT_TAKEN: &str = "a number that the parameter does not take";

/// What is wrong with a value in the place of a place in a memory.
const NOT_A_PLACE: &str = "a value that is neither a place in the memory, an integer of at least 0, nor null";

/// What is wrong with a value in the place of an operator of a graph, and of where one is drawn.
const NOT_AN_OPERATOR: &str = "a number that none of the patch's operators has";
const NOT_A_PLACE_OF_ONE: &str = "a place that is not two finite numbers";

/// What is wrong with the factor of an edge to or from an operator of which the object says nothing.
const NO_SUCH_OPERATOR: &str = "the factor of an edge between operators of which the patch has not both";

/// What is wrong with a value in the place of an array.
const NOT_AN_ARRAY: &str = "a value that is not an array";

/// What reads the text of a state or of a patch: the text, for the lines and columns of what it
/// refuses, and which of the two it is.
struct Reader<'a> {
    /// The text, after a byte order mark at its start.
    bytes: &'a [u8],
    /// What it is to be.
    of: &'static str,
}

/// A member that a reader has found: its value, where its name is in the
/// text, and its place in the state as a JSON Pointer.
struct Member<'a> {
    /// Its value.
    value: &'a Value,
    /// The offset of its name.
    offset: usize,
    /// Its place in the state.
    pointer: String,
}

impl<'a> Reader<'a> {
    /// One of a text, and the value that the text has.
    fn new(bytes: &'a [u8], max_depth: usize, of: &'static str) -> Result<(Self, Value), Error> {
        let bytes = bytes.strip_prefix(BYTE_ORDER_MARK).unwrap_or(bytes);
        let value = json::parse(bytes, max_depth).map_err(|error| Error {
            offset: error.offset,
            line: error.line,
            column: error.column,
            pointer: String::new(),
            message: error.message.to_owned(),
        })?;
        Ok((Self { bytes, of }, value))
    }

    /// The object of a text of a format, by any of its versions.
    fn whole<'v>(&self, value: &'v Value, name: &str) -> Result<&'v Object, Error> {
        let Some(object) = value.as_object() else {
            let is_blank = |byte: &u8| b" \t\n\r".contains(byte);
            let start = self.bytes.iter().position(|byte| !is_blank(byte)).unwrap_or(0);
            return Err(self.error(start, String::new(), "a text that is not a JSON object"));
        };
        let format = self.member(object, "", STATE_MEMBERS[0])?;
        if format.value.as_str() != Some(name) {
            return Err(self.refuse(&format, format!("a format other than {name}")));
        }
        let version = self.member(object, "", STATE_MEMBERS[1])?;
        if version.value.as_u64().is_none_or(|version| version == 0) {
            return Err(self.refuse(&version, "a version that is not an integer above 0"));
        }
        Ok(object)
    }

    /// The error of what is wrong at an offset of the text and a place in the
    /// state.
    fn error(&self, offset: usize, pointer: String, message: impl Into<String>) -> Error {
        let (line, column) = json::line_and_column(self.bytes, offset);
        Error {
            offset,
            line,
            column,
            pointer,
            message: message.into(),
        }
    }

    /// The error of a member whose value is wrong.
    fn refuse(&self, member: &Member<'_>, message: impl Into<String>) -> Error {
        self.error(member.offset, member.pointer.clone(), message)
    }

    /// A member of an object at a place in the state, which it must have.
    fn member<'v>(&self, object: &'v Object, at: &str, name: &str) -> Result<Member<'v>, Error> {
        let pointer = pointer(at, name);
        match (object.get(name), object.offset(name)) {
            (Some(value), Some(offset)) => Ok(Member { value, offset, pointer }),
            _ => Err(self.error(object.start(), pointer, format!("a member that the {} lacks", self.of))),
        }
    }

    /// A member's value, which must be an object.
    fn object<'v>(&self, member: &Member<'v>) -> Result<&'v Object, Error> {
        member
            .value
            .as_object()
            .ok_or_else(|| self.refuse(member, "a value that is not an object"))
    }
}

/// The settings of their member, and what of the member's it does not know.
fn read_settings(reader: &Reader<'_>, member: &Member<'_>) -> Result<(Settings, Object), Error> {
    let object = reader.object(member)?;
    let mut settings = Settings::new();
    for (number, spec) in (0_u16..).zip(SPECS.iter()) {
        let setting = reader.member(object, &member.pointer, spec.name)?;
        let taken = spec
            .read(setting.value)
            .is_some_and(|value| settings.set(number, value));
        if !taken {
            return Err(reader.refuse(&setting, "a value that the setting does not take"));
        }
    }
    let kept = kept_of(object, |name| settings::number_of(name).is_some());
    Ok((settings, kept))
}

/// The tuning of its member, and what of the member's it does not know.
fn read_tuning(reader: &Reader<'_>, member: &Member<'_>) -> Result<(Tuning, Object), Error> {
    let object = reader.object(member)?;
    let scale = reader.member(object, &member.pointer, TUNING_MEMBERS[0])?;
    let keyboard_mapping = reader.member(object, &member.pointer, TUNING_MEMBERS[1])?;
    let tuning = Tuning {
        scale: scala_file(reader, &scale, ScalaFile::scale)?,
        keyboard_mapping: scala_file(reader, &keyboard_mapping, ScalaFile::keyboard_mapping)?,
    };
    Ok((tuning, kept_of(object, |name| TUNING_MEMBERS.contains(&name))))
}

/// The system set-up of its member, and what of the member's it does not know.
fn read_system(reader: &Reader<'_>, member: &Member<'_>) -> Result<(System, Object), Error> {
    let object = reader.object(member)?;
    let mut system = System::initial();
    for parameter in SystemParameter::all() {
        let value = reader.member(object, &member.pointer, &parameter.name())?;
        let number = parameter_of(parameter.kind(), value.value).map_err(|message| reader.refuse(&value, message))?;
        if !system.set_value(parameter, number) {
            return Err(reader.refuse(&value, NOT_TAKEN));
        }
    }
    let kept = kept_of(object, |name| SystemParameter::of_name(name).is_some());
    Ok((system, kept))
}

/// The Scala file of a member, its text read as `read` reads it, or none
/// where the member is null.
fn scala_file<T>(
    reader: &Reader<'_>,
    member: &Member<'_>,
    read: fn(String) -> Result<ScalaFile<T>, scala::Error>,
) -> Result<Option<ScalaFile<T>>, Error> {
    match member.value {
        Value::Null => Ok(None),
        Value::String(text) => read(text.clone()).map(Some).map_err(|error| {
            reader.refuse(
                member,
                format!("{}, at the Scala file's line {}", error.message, error.line),
            )
        }),
        _ => Err(reader.refuse(member, "a value that is neither a string nor null")),
    }
}

/// An object of the state whose members a reader reads, and its place there.
#[derive(Clone, Copy)]
struct Held<'a> {
    /// What reads the text.
    reader: &'a Reader<'a>,
    /// The object.
    object: &'a Object,
    /// Its place in the state, as a JSON Pointer.
    at: &'a str,
}

impl<'a> Held<'a> {
    /// The object of a member, or none where the member is null.
    fn or_null(reader: &'a Reader<'a>, member: &'a Member<'a>) -> Result<Option<Self>, Error> {
        if *member.value == Value::Null {
            return Ok(None);
        }
        let object = member
            .value
            .as_object()
            .ok_or_else(|| reader.refuse(member, "a value that is neither an object nor null"))?;
        Ok(Some(Self {
            reader,
            object,
            at: &member.pointer,
        }))
    }

    /// A member of the object, which it must have.
    fn member(&self, name: &str) -> Result<Member<'a>, Error> {
        self.reader.member(self.object, self.at, name)
    }

    /// Whether the object has a member of a name.
    fn has(&self, name: &str) -> bool {
        self.object.get(name).is_some()
    }

    /// Those of its members that are a part's parameters, each with the one that it is.
    fn parameters(&self) -> impl Iterator<Item = (PartParameter, Member<'a>)> {
        let at = self.at;
        self.object.iter_offsets().filter_map(move |(name, value, offset)| {
            let pointer = pointer(at, name);
            let own = PartParameter::of_name(name)?;
            Some((own, Member { value, offset, pointer }))
        })
    }
}

/// What the parts of a state read as: the parts, what of each part's members
/// this build does not know, and what was found.
struct PartsRead {
    /// The parts.
    parts: Vec<Part>,
    /// What of each part's members this build does not know.
    kept: Vec<Object>,
    /// What was found.
    findings: Vec<Finding>,
}

/// The parts of their member, as many as `count`.
fn read_parts(reader: &Reader<'_>, member: &Member<'_>, count: usize, names: &Names) -> Result<PartsRead, Error> {
    let values = member
        .value
        .as_array()
        .ok_or_else(|| reader.refuse(member, NOT_AN_ARRAY))?;
    if values.len() != count {
        return Err(reader.refuse(member, "a count of parts other than part.count"));
    }
    let mut read = PartsRead {
        parts: Vec::with_capacity(count),
        kept: Vec::with_capacity(count),
        findings: Vec::new(),
    };
    for (index, value) in values.iter().enumerate() {
        let at = format!("{}/{index}", member.pointer);
        let object = value
            .as_object()
            .ok_or_else(|| reader.error(member.offset, at.clone(), "a part that is not an object"))?;
        let held = Held {
            reader,
            object,
            at: &at,
        };
        let mut part = Part::initial(false);
        for area in [Area::Part, Area::Controller, Area::Function] {
            for (parameter, name) in names.of(area) {
                read_parameter(held, &mut part, *parameter, name)?;
            }
        }
        part.program = read_place(held, PROGRAM)?;
        let digest = fill_patch(held, &mut part, names)?;
        read.findings.extend(finding(Place::Part(index), digest));
        read.parts.push(part);
        read.kept.push(kept_of(object, |name| names.know(name)));
    }
    Ok(read)
}

/// The memory of voices of its member, what was found added to the findings.
fn read_memory(
    reader: &Reader<'_>,
    member: &Member<'_>,
    names: &Names,
    findings: &mut Vec<Finding>,
) -> Result<Vec<Stored<Patch>>, Error> {
    let values = member
        .value
        .as_array()
        .ok_or_else(|| reader.refuse(member, NOT_AN_ARRAY))?;
    let mut memory = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let at = format!("{}/{index}", member.pointer);
        let object = value
            .as_object()
            .ok_or_else(|| reader.error(member.offset, at.clone(), "a voice that is not an object"))?;
        let held = Held {
            reader,
            object,
            at: &at,
        };
        // Its members are a part's of the same names.
        let mut part = Part::initial(false);
        let digest = fill_patch(held, &mut part, names)?;
        findings.extend(finding(Place::Memory(index), digest));
        memory.push(Stored {
            value: part.patch,
            kept: kept_of(object, |name| names.of_a_patch(name)),
        });
    }
    Ok(memory)
}

/// The memory of performances of its member.
fn read_performances(reader: &Reader<'_>, member: &Member<'_>) -> Result<Vec<Stored<KeptPerformance>>, Error> {
    let values = member
        .value
        .as_array()
        .ok_or_else(|| reader.refuse(member, NOT_AN_ARRAY))?;
    let mut performances = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let at = format!("{}/{index}", member.pointer);
        let object = value
            .as_object()
            .ok_or_else(|| reader.error(member.offset, at.clone(), "a performance that is not an object"))?;
        let held = Held {
            reader,
            object,
            at: &at,
        };
        performances.push(Stored {
            value: read_data(held, &PERFORMANCE_FORMATS, KeptPerformance::new)?,
            kept: kept_of(object, |name| DATA_MEMBERS[..2].contains(&name)),
        });
    }
    Ok(performances)
}

/// The performance that the parts were given last of its member, or none where
/// the member is null.
fn read_performance(reader: &Reader<'_>, member: &Member<'_>) -> Result<Option<Stored<Performed>>, Error> {
    let Some(held) = Held::or_null(reader, member)? else {
        return Ok(None);
    };
    Ok(Some(Stored {
        value: Performed {
            performance: read_data(held, &PERFORMANCE_FORMATS, KeptPerformance::new)?,
            place: read_place(held, DATA_MEMBERS[2])?,
        },
        kept: kept_of(held.object, |name| DATA_MEMBERS.contains(&name)),
    }))
}

/// The system set-up of an instrument of its member, or none where the member is
/// null.
fn read_setup(reader: &Reader<'_>, member: &Member<'_>) -> Result<Option<Stored<KeptSetup>>, Error> {
    let Some(held) = Held::or_null(reader, member)? else {
        return Ok(None);
    };
    Ok(Some(Stored {
        value: read_data(held, &SETUP_FORMATS, KeptSetup::new)?,
        kept: kept_of(held.object, |name| DATA_MEMBERS[..2].contains(&name)),
    }))
}

/// What an object holds of an instrument's, by its format's name, one of
/// `formats`, and its bytes, which `of` takes.
fn read_data<F: Copy, T>(
    held: Held<'_>,
    formats: &[(&str, F)],
    of: impl Fn(F, &[u8]) -> Option<T>,
) -> Result<T, Error> {
    let format = held.member(DATA_MEMBERS[0])?;
    let named = |name: &str| formats.iter().find(|(known, _)| *known == name);
    let (_, form) = format
        .value
        .as_str()
        .and_then(named)
        .ok_or_else(|| held.reader.refuse(&format, "a format that this version does not know"))?;
    let data = held.member(DATA_MEMBERS[1])?;
    data.value
        .as_str()
        .and_then(bytes_of)
        .and_then(|bytes| of(*form, &bytes))
        .ok_or_else(|| {
            held.reader.refuse(
                &data,
                "data that are not the format's bytes, two hexadecimal digits each",
            )
        })
}

/// A place in a memory of an object's member, or none where the member is null.
fn read_place(held: Held<'_>, name: &str) -> Result<Option<usize>, Error> {
    let member = held.member(name)?;
    if *member.value == Value::Null {
        return Ok(None);
    }
    let place = member.value.as_u64().and_then(|place| usize::try_from(place).ok());
    place.map(Some).ok_or_else(|| held.reader.refuse(&member, NOT_A_PLACE))
}

/// The bytes that hexadecimal digits write, two each, small letters or capitals.
fn bytes_of(digits: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = digits.as_bytes().as_chunks::<2>();
    let digit = |byte: u8| char::from(byte).to_digit(16).and_then(|digit| u8::try_from(digit).ok());
    let bytes = pairs.iter().map(|&[high, low]| Some(digit(high)? << 4 | digit(low)?));
    rest.is_empty().then(|| bytes.collect()).flatten()
}

/// What there is to say of a patch's digest, of the one that it gave and the one that its
/// members have where the two differ.
fn finding(place: Place, digest: Option<[String; 2]>) -> Option<Finding> {
    digest.map(|[found, computed]| Finding::Digest { place, found, computed })
}

/// Reads the patch of an object into a part, and gives the digest that it gave and the one
/// that its members have, where the two differ.
fn fill_patch(held: Held<'_>, part: &mut Part, names: &Names) -> Result<Option<[String; 2]>, Error> {
    for (parameter, name) in names.of(Area::Voice) {
        read_parameter(held, part, *parameter, name)?;
    }
    let name = held.member(NAME)?;
    part.patch.voice.name = name
        .value
        .as_str()
        .map(|text| Name::new(text.to_owned()))
        .ok_or_else(|| held.reader.refuse(&name, "a name that is not a string"))?;
    // A supplement or a fractional scaling is there where any of its members
    // is, and then each of them must be.
    if names.of(Area::Supplement).any(|(_, name)| held.has(name)) {
        part.patch.supplement = Some(Supplement::zero());
        for (parameter, name) in names.of(Area::Supplement) {
            read_parameter(held, part, *parameter, name)?;
        }
    }
    let mut scalings = names.scalings.iter();
    if scalings.any(|(offset, levels)| held.has(offset) || held.has(levels)) {
        part.patch.fractional_scaling = Some(read_scaling(held, names)?);
    }
    let operators = read_further_operators(held, part)?;
    // An edge's factor is 1 where no member says another.
    let own = held.parameters().filter_map(|own| Some((own.0.edge()?, own)));
    let mut factors: Vec<((usize, usize), (PartParameter, Member<'_>))> = own.collect();
    factors.sort_unstable_by_key(|own| own.0);
    for ((from, to), (parameter, member)) in factors {
        if from.max(to) >= operators {
            return Err(held.reader.refuse(&member, NO_SUCH_OPERATOR));
        }
        read_value(held, part, parameter, &member)?;
    }
    read_user_graph(held, operators, &mut part.patch.user_graph)?;
    let digest = held.member(DIGEST)?;
    let found = digest
        .value
        .as_str()
        .ok_or_else(|| held.reader.refuse(&digest, "a digest that is not a string"))?;
    let computed = digest_of(held.object.iter());
    Ok((found != computed).then(|| [found.to_owned(), computed]))
}

/// Reads the operators after the sixth that an object has, as many as there are up to the last one of which it has any
/// member, each with all of its members; and gives how many operators its patch has, at least six. So a patch takes no more
/// memory than the members that there are say.
fn read_further_operators(held: Held<'_>, part: &mut Part) -> Result<usize, Error> {
    let own = held.parameters().filter_map(|own| Some((own.0.of_operator()?, own)));
    let mut own: Vec<((usize, u8), (PartParameter, Member<'_>))> =
        own.filter(|((operator, _), _)| *operator >= OF_A_VOICE).collect();
    own.sort_unstable_by_key(|own| own.0);
    // Which one is next, where none is left out.
    let (mut operator, mut field) = (OF_A_VOICE, 0);
    let is_there = |operator, field| match PartParameter::of_an_operator(operator, field) {
        Some(parameter) => held.member(&parameter.name()).map(|_| ()),
        None => Ok(()),
    };
    for (place, (parameter, member)) in own {
        if place != (operator, field) {
            is_there(operator, field)?;
        }
        read_value(held, part, parameter, &member)?;
        (operator, field) = match place {
            (own, SWITCHED) => (own + 1, 0),
            (own, field) => (own, field + 1),
        };
    }
    if field > 0 {
        is_there(operator, field)?;
    }
    Ok(operator)
}

/// Draws the graph that a user has drawn for a patch of so many operators as its members say, and puts its operators where
/// they do: where they say nothing it is the initial one, and its operators lie where the editor finds places for them.
fn read_user_graph(held: Held<'_>, operators: usize, graph: &mut UserGraph) -> Result<(), Error> {
    let operator_of = |number: f64| operator_of(number).filter(|operator| *operator < operators);
    let [modulations, feedbacks, carriers, places] = USER_GRAPH;
    if [modulations, feedbacks, carriers].iter().any(|name| held.has(name)) {
        let joined = |name: &str, kind: graph::Kind| {
            let edges = read_lists::<2>(held, name, "an edge that is not the numbers of two operators")?;
            let edge = |[from, to]: [f64; 2]| Some((operator_of(from)?, operator_of(to)?));
            edges
                .into_iter()
                .map(|(numbers, member)| {
                    let edge = edge(numbers).map(|(from, to)| Edge { from, to, kind });
                    edge.ok_or_else(|| held.reader.refuse(&member, NOT_AN_OPERATOR))
                })
                .collect::<Result<Vec<Edge>, Error>>()
        };
        let mut edges = joined(modulations, graph::Kind::Modulation)?;
        edges.extend(joined(feedbacks, graph::Kind::Feedback)?);
        let member = held.member(carriers)?;
        let numbers = array_of(held.reader, &member)?;
        let numbers = numbers.iter().zip(0_usize..).map(|(value, place)| {
            let operator = value.as_f64().and_then(operator_of);
            operator.ok_or_else(|| {
                let pointer = format!("{}/{place}", member.pointer);
                held.reader.error(member.offset, pointer, NOT_AN_OPERATOR)
            })
        });
        let drawn = Graph::new(operators, edges, numbers.collect::<Result<Vec<usize>, Error>>()?);
        // What makes none of them is an edge: of the modulations a loop, and of the feedback edges one that is a
        // modulation as well.
        let drawn = drawn.map_err(|refusal| {
            let name = if matches!(refusal, graph::Refusal::Loop(_)) {
                modulations
            } else {
                feedbacks
            };
            held.member(name)
                .map_or_else(|error| error, |member| held.reader.refuse(&member, refusal.to_string()))
        })?;
        graph.draw(&drawn);
    }
    if held.has(places) {
        let lists = read_lists::<2>(held, places, NOT_A_PLACE_OF_ONE)?;
        let all: Vec<[f64; 2]> = lists.into_iter().map(|(place, _)| place).collect();
        if all.len() > operators || !graph.put(&all) {
            let member = held.member(places)?;
            return Err(held
                .reader
                .refuse(&member, "places of more operators than the patch has"));
        }
    }
    Ok(())
}

/// The index of an operator by its number, a whole one from 1 on.
fn operator_of(number: f64) -> Option<usize> {
    let whole = Number::from_f64(number)?.as_u64()?;
    usize::try_from(whole).ok()?.checked_sub(1)
}

/// A member's value, which must be an array.
fn array_of<'a>(reader: &Reader<'_>, member: &Member<'a>) -> Result<&'a [Value], Error> {
    member
        .value
        .as_array()
        .ok_or_else(|| reader.refuse(member, NOT_AN_ARRAY))
}

/// The lists of so many finite numbers each of a member that is an array of them, each with its place in the state.
fn read_lists<'a, const N: usize>(
    held: Held<'a>,
    name: &str,
    message: &str,
) -> Result<Vec<([f64; N], Member<'a>)>, Error> {
    let member = held.member(name)?;
    let values = array_of(held.reader, &member)?;
    let of = |(value, place): (&'a Value, usize)| {
        let own = Member {
            value,
            offset: member.offset,
            pointer: format!("{}/{place}", member.pointer),
        };
        let number = |value: &Value| value.as_f64().filter(|number| number.is_finite());
        let numbers = value
            .as_array()
            .and_then(|numbers| numbers.iter().map(number).collect::<Option<Vec<f64>>>());
        match numbers.and_then(|numbers| numbers.try_into().ok()) {
            Some(numbers) => Ok((numbers, own)),
            None => Err(held.reader.refuse(&own, message)),
        }
    };
    values.iter().zip(0..).map(of).collect()
}

/// Sets a parameter of a part to its member's value.
fn read_parameter(held: Held<'_>, part: &mut Part, parameter: PartParameter, name: &str) -> Result<(), Error> {
    read_value(held, part, parameter, &held.member(name)?)
}

/// Sets it to the value of a member that has been found.
fn read_value(held: Held<'_>, part: &mut Part, parameter: PartParameter, member: &Member<'_>) -> Result<(), Error> {
    let value = parameter_of(parameter.kind(), member.value).map_err(|message| held.reader.refuse(member, message))?;
    if part.set_value(parameter, value) {
        Ok(())
    } else {
        Err(held.reader.refuse(member, NOT_TAKEN))
    }
}

/// The fractional scaling of a patch's members.
fn read_scaling(held: Held<'_>, names: &Names) -> Result<FractionalScaling, Error> {
    let mut scaling = FractionalScaling::zero();
    for (operator, (offset_name, levels_name)) in scaling.operators.iter_mut().zip(&names.scalings) {
        let offset = held.member(offset_name)?;
        operator.offset = offset
            .value
            .as_f64()
            .and_then(Offset::new)
            .ok_or_else(|| held.reader.refuse(&offset, "an offset that is not a finite number"))?;
        let levels = held.member(levels_name)?;
        let values = levels
            .value
            .as_array()
            .filter(|values| values.len() == GROUPS)
            .ok_or_else(|| held.reader.refuse(&levels, "a value that is not an array of 40 levels"))?;
        for ((level, value), group) in operator.levels.iter_mut().zip(values).zip(0_usize..) {
            *level = value.as_f64().and_then(voice::Value::new).ok_or_else(|| {
                held.reader.error(
                    levels.offset,
                    format!("{}/{group}", levels.pointer),
                    "a level that is not a finite number",
                )
            })?;
        }
    }
    Ok(scaling)
}

/// The members of an object whose names `known` does not know, in their
/// order.
fn kept_of(object: &Object, known: impl Fn(&str) -> bool) -> Object {
    let mut kept = Object::new();
    for (name, value) in object.iter().filter(|(name, _)| !known(name)) {
        kept.push(name, value.clone());
    }
    kept
}

/// Adds the members of `kept` after an object's.
fn extend(object: &mut Object, kept: &Object) {
    for (name, value) in kept.iter() {
        object.push(name, value.clone());
    }
}

/// A part as an object: what it has of its own, the place selected last for its
/// voice, where its controllers stand, its function data, its patch ([`push_patch`]), and then what of a later version's it
/// was read with.
fn part_object(part: &Part, kept: &Object, names: &Names) -> Object {
    let mut object = Object::new();
    push_parameters(&mut object, part, Area::Part, names);
    object.push(PROGRAM, place_value(part.program));
    for area in [Area::Controller, Area::Function] {
        push_parameters(&mut object, part, area, names);
    }
    push_patch(&mut object, part, kept, names);
    object
}

/// What an instrument's data are as an object: the name of their form, one of
/// `formats`, their bytes, two hexadecimal digits each, the place in the memory
/// that they came from where one is given, and then what of a later version's
/// they were read with.
fn data_object<F: Copy + PartialEq>(
    formats: &[(&str, F)],
    form: F,
    data: &[u8],
    place: Option<Value>,
    kept: &Object,
) -> Value {
    let mut object = Object::new();
    let name = formats.iter().find(|(_, known)| *known == form).map(|(name, _)| *name);
    object.push(DATA_MEMBERS[0], Value::String(name.unwrap_or_default().to_owned()));
    object.push(DATA_MEMBERS[1], Value::String(sha256::hex(data)));
    if let Some(place) = place {
        object.push(DATA_MEMBERS[2], place);
    }
    extend(&mut object, kept);
    Value::Object(object)
}

/// A place in a memory as JSON, or null for none.
fn place_value(place: Option<usize>) -> Value {
    let place = place.and_then(|place| u64::try_from(place).ok());
    place.map_or(Value::Null, |place| Value::Number(Number::from_u64(place)))
}

/// Adds a part's parameters of an area to an object, the supplement's where its
/// patch has one.
fn push_parameters(object: &mut Object, part: &Part, area: Area, names: &Names) {
    for (parameter, name) in names.of(area) {
        if let Some(value) = part.value(*parameter) {
            object.push(name.clone(), parameter_value(parameter.kind(), value));
        }
    }
}

/// Adds what a text begins with: the name of its format, and the version that this build writes.
fn push_head(object: &mut Object, format: &str) {
    object.push(STATE_MEMBERS[0], Value::String(format.to_owned()));
    object.push(STATE_MEMBERS[1], Value::Number(Number::from_u64(VERSION)));
}

/// Adds a patch that is not a part's, whose members are a part's of the same names.
fn push_stored(object: &mut Object, patch: &Stored<Patch>, names: &Names) {
    let part = Part {
        patch: patch.value.clone(),
        ..Part::initial(false)
    };
    push_patch(object, &part, &patch.kept, names);
}

/// Adds a part's patch to an object: its voice, the voice's name, its supplement and
/// its fractional scaling where it has them, its operators after the sixth up to the last of which it says anything, the
/// factors of its graph's edges that are not
/// 1, the graph that a user has drawn where it is not the initial one, its digest, and then
/// the members of a later version's that are kept.
fn push_patch(object: &mut Object, part: &Part, kept: &Object, names: &Names) {
    push_parameters(object, part, Area::Voice, names);
    object.push(NAME, Value::String(part.patch.voice.name.as_str().to_owned()));
    push_parameters(object, part, Area::Supplement, names);
    if let Some(scaling) = &part.patch.fractional_scaling {
        for (operator, (offset, levels)) in scaling.operators.iter().zip(&names.scalings) {
            object.push(offset.clone(), number(operator.offset.get()));
            let levels_value = operator.levels.iter().map(|level| number(level.get())).collect();
            object.push(levels.clone(), Value::Array(levels_value));
        }
    }
    let further = (OF_A_VOICE..part.patch.operators()).flat_map(of_an_operator);
    for (parameter, name) in further {
        if let Some(value) = part.value(parameter) {
            object.push(name, parameter_value(parameter.kind(), value));
        }
    }
    for ((from, to), factor) in part.patch.factors.others() {
        if let Some(parameter) = PartParameter::of_edge(from, to) {
            object.push(parameter.name(), number(factor));
        }
    }
    push_user_graph(object, &part.patch.user_graph);
    let digest = digest_of(object.iter().chain(kept.iter()));
    object.push(DIGEST, Value::String(digest));
    extend(object, kept);
}

/// Adds the graph that a user has drawn to an object where it is not the initial one, played by its patch or not: its
/// modulations and its feedback edges, each by the numbers of the operators from which and to which it goes, its
/// carriers, and where its operators are drawn where the user has put them.
fn push_user_graph(object: &mut Object, own: &UserGraph) {
    if *own == UserGraph::initial() {
        return;
    }
    let [modulations, feedbacks, carriers, places] = USER_GRAPH;
    let operator = |index: usize| Value::Number(Number::from_u64(u64::try_from(index + 1).unwrap_or(u64::MAX)));
    let graph = own.graph();
    for (name, kind) in [
        (modulations, graph::Kind::Modulation),
        (feedbacks, graph::Kind::Feedback),
    ] {
        let edges = graph.edges().iter().filter(|edge| edge.kind == kind);
        let edges = edges.map(|edge| Value::Array(vec![operator(edge.from), operator(edge.to)]));
        object.push(name, Value::Array(edges.collect()));
    }
    let own_carriers = graph.carriers().iter().map(|index| operator(*index));
    object.push(carriers, Value::Array(own_carriers.collect()));
    let places_of = own.places().iter();
    let places_of = places_of.map(|place| Value::Array(place.iter().map(|side| number(*side)).collect()));
    let places_of: Vec<Value> = places_of.collect();
    if !places_of.is_empty() {
        object.push(places, Value::Array(places_of));
    }
}

/// The digest of a patch of an object that has these members: the SHA-256, in
/// lowercase hexadecimal, of an object of the members that belong to the
/// patch, written in RFC 8785's canonical form ([`json::write_canonical`]).
fn digest_of<'a>(members: impl Iterator<Item = (&'a str, &'a Value)>) -> String {
    let mut patch = Object::new();
    for (name, value) in members.filter(|(name, _)| of_patch(name)) {
        patch.push(name, value.clone());
    }
    let canonical = json::write_canonical(&Value::Object(patch));
    sha256::hex(&sha256::digest(canonical.as_bytes()))
}

/// Whether a member belongs to its object's patch, and so to the patch's digest.
fn of_patch(name: &str) -> bool {
    name != DIGEST && OF_PATCH.iter().any(|beginning| name.starts_with(beginning))
}

/// A parameter's value as JSON: a choice's name, a switch's boolean, or a
/// number.
fn parameter_value(kind: Kind, value: f64) -> Value {
    match kind {
        Kind::Choice(names) => voice::step_of(value, u8::try_from(names.len()).unwrap_or(u8::MAX))
            .and_then(|step| names.get(usize::from(step)))
            .map_or(Value::Null, |name| Value::String((*name).to_owned())),
        Kind::Switch => Value::Bool(voice::switch_of(value).unwrap_or(false)),
        Kind::Numbered(last, name) if value > f64::from(last) => Value::String(name.to_owned()),
        Kind::Number(_) | Kind::Signed(_) | Kind::Integer(..) | Kind::Numbered(..) | Kind::Count => number(value),
    }
}

/// A parameter's value of JSON, as [`parameter_value`] writes it, or what is
/// wrong with it.
fn parameter_of(kind: Kind, value: &Value) -> Result<f64, &'static str> {
    match kind {
        Kind::Choice(names) => value
            .as_str()
            .and_then(|name| names.iter().position(|known| *known == name))
            .and_then(|index| u8::try_from(index).ok())
            .map(f64::from)
            .ok_or("a value that is none of the parameter's names"),
        Kind::Switch => value
            .as_bool()
            .map(|on| f64::from(u8::from(on)))
            .ok_or("a value that is neither true nor false"),
        Kind::Numbered(last, name) if value.as_str() == Some(name) => Ok(f64::from(last + 1)),
        // The one after them has its name alone.
        Kind::Numbered(last, _) => value
            .as_f64()
            .filter(|number| *number <= f64::from(last))
            .ok_or("a value that is neither one of the parameter's numbers nor its name"),
        Kind::Number(_) | Kind::Signed(_) | Kind::Integer(..) | Kind::Count => {
            value.as_f64().ok_or("a value that is not a number")
        }
    }
}

/// A finite binary64 as a JSON number, written as [`Number::from_f64`] writes
/// it.
fn number(value: f64) -> Value {
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

/// How many parts the settings say there are: `part.count`.
fn part_count(settings: &Settings) -> usize {
    match settings.get(settings::PART_COUNT) {
        Some(settings::Value::Integer(count)) => usize::try_from(count).unwrap_or(usize::MAX),
        _ => 1,
    }
}

/// The JSON Pointer of a member of the value at a pointer \[RFC6901\]. No
/// member that a reader looks for has a `~` or a `/` in its name, which the
/// pointer would write `~0` and `~1`.
fn pointer(at: &str, name: &str) -> String {
    format!("{at}/{name}")
}
