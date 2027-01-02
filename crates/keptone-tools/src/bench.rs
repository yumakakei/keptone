// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What voices of a patch cost, `keptone-tools bench` (docs/DESIGN.md §11.8): the share of real time that the
//! engine takes for them on the processor at hand, on one thread. What its inner loops take is [`crate::loops`]'.
//!
//! The notes start together at the first sample and are held. Each block is timed by itself in several rounds, of
//! which the least counts, so that what else the machine does in one of them is not taken for the engine's; the load
//! is the sum of these over the time that the blocks last, and the heaviest block's share is told beside it, since a
//! host has to have each block in time.

use std::ffi::OsString;
use std::time::Instant;

use keptone_engine::engine::{Engine, Event, Key, Kind};
use keptone_math::MinMax;
use keptone_model::graph::Graph;
use keptone_model::part::Part;
use keptone_model::settings::{Settings, Value};
use keptone_model::voice::{Algorithm, Value as Parameter};

use crate::render::{self, Error, Given, Source, Tuned};

/// What is to be timed, as `keptone-tools bench`'s arguments give it.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// The patch, the first note's key, the velocity, the rate, the settings and the blocks, as
    /// [`render::parse_options`] reads them; none where a table is asked for.
    pub patch: render::Options,
    /// Whether the table of the 32 algorithms is asked for (`--table`), and not a patch of a file.
    pub table: bool,
    /// Whether that of the inner loops is (`--loops`).
    pub loops: bool,
    /// How many notes are held (`--voices`).
    pub voices: usize,
    /// The seconds of them that are timed (`--seconds`).
    pub seconds: f64,
    /// How often each block is timed (`--rounds`).
    pub rounds: usize,
}

/// The command's usage, which an error in its arguments prints.
pub const USAGE: &str = "\
usage: keptone-tools bench (<voice.syx> | --state <state.json> | --table | --loops) [options]

  --voices N           the notes held, each two keys above the one before (16)
  --seconds S          the seconds of them that are timed (1)
  --rounds N           how often each block is timed, the least counting (5)
  --note K             the first note's key, 0 to 127 (40)
  --dump, --voice, --channel, --velocity, --rate, --set, --blocks
                       as keptone-tools render takes them

--table times VOICE INIT by each algorithm with every operator at one level, and by two
of them with the modulators at higher ratios. --loops times the engine's inner loops
at each level of instructions that the processor has.";

/// The options that `keptone-tools bench`'s arguments give, those after the command's name.
///
/// # Errors
///
/// A message naming what the arguments lack or what of theirs does not read, as [`render::parse`] gives it, and
/// where they give what only a render to a file has.
pub fn parse(arguments: &[OsString]) -> Result<Options, String> {
    let (mut table, mut loops, mut file) = (false, false, false);
    let (mut voices, mut seconds, mut rounds) = (16, 1.0, 5);
    // The rest are the renderer's.
    let mut patch: Vec<OsString> = vec!["--note".into(), "40".into()];
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let mut value = |name: &str| rest.next().ok_or_else(|| format!("{name} wants a value"));
        match argument.to_str() {
            Some("--table") => table = true,
            Some("--loops") => loops = true,
            Some(name @ "--voices") => voices = render::number(name, render::text(value(name)?)?, 1..=usize::MAX)?,
            Some(name @ "--rounds") => rounds = render::number(name, render::text(value(name)?)?, 1..=usize::MAX)?,
            Some(name @ "--seconds") => seconds = render::real(name, render::text(value(name)?)?, |s| s > 0.0)?,
            Some(name @ ("-o" | "--format" | "--hold" | "--max-seconds")) => {
                return Err(format!("{name} is of a render to a file"));
            }
            Some(name) if name.starts_with('-') => {
                file |= name == "--state";
                patch.extend([argument.clone(), value(name)?.clone()]);
            }
            _ => {
                file = true;
                patch.push(argument.clone());
            }
        }
    }
    if table || loops {
        if file || table == loops {
            return Err("a file, --table or --loops, one of them alone".to_owned());
        }
        // In the place of a file, which it does not read.
        patch.push(OsString::new());
    }
    Ok(Options {
        patch: render::parse_options(&patch)?,
        table,
        loops,
        voices,
        seconds,
        rounds,
    })
}

/// What was timed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Load {
    /// How many voices sounded at its end.
    pub sounding: usize,
    /// The share of real time that all of it took.
    pub mean: f64,
    /// The largest share that a block took.
    pub heaviest: f64,
}

/// The keys of so many notes from one on, each two keys above the one before, and from the first again
/// after the highest.
fn keys(first: Key, count: usize) -> impl Iterator<Item = Key> {
    let round: Vec<Key> = (first.get()..=127).step_by(2).filter_map(Key::new).collect();
    (0..count).map(move |n| round[n % round.len()])
}

/// Times what a file's patch costs.
///
/// # Errors
///
/// Where the patch does not read, a setting does not take its value or the engine refuses them, as
/// [`render::render`] says, and where the memory for the blocks cannot be had.
pub fn measure(source: Source<'_>, options: &Options) -> Result<Load, Error> {
    timed(render::given(source, &options.patch)?, options)
}

/// The same of a patch given by its parts.
fn timed(given: Given, options: &Options) -> Result<Load, Error> {
    let Given {
        mut settings,
        parts,
        files,
        ..
    } = given;
    let rate = options.patch.rate;
    room_for(&mut settings, options.voices)?;
    let mut engine = Engine::new(&settings, rate, &parts).map_err(Error::Refused)?;
    let mut player = Tuned::of(&settings, &files, engine.configuration().a4_hz);
    let total = render::sample_at(options.seconds, rate).max(1);
    let lengths: Vec<usize> = (0..)
        .scan(0, |done, block| {
            let length = options.patch.blocks.length(block).min(total - *done);
            *done += length;
            (length > 0).then_some(length)
        })
        .map(|length| usize::try_from(length).map_err(|_| Error::Memory))
        .collect::<Result<_, _>>()?;
    let longest = lengths.iter().copied().max().unwrap_or(0);
    let mut outputs = [vec![0.0; longest], vec![0.0; longest]];
    let mut notes = vec![Event::at(0, Kind::Tuning)];
    notes.extend(keys(options.patch.note, options.voices).zip(0..).map(|(key, id)| {
        let (channel, velocity) = (options.patch.channel, options.patch.velocity);
        Event::at(
            0,
            Kind::NoteOn {
                channel,
                key,
                velocity,
                id: Some(id),
            },
        )
    }));
    let (mut least, mut sounding) = (vec![f64::INFINITY; lengths.len()], 0);
    for _ in 0..options.rounds {
        engine.reset();
        let mut events = notes.as_slice();
        for (length, least) in lengths.iter().zip(&mut least) {
            let [left, right] = &mut outputs;
            let start = Instant::now();
            engine.render_notes(
                events,
                &mut [],
                &mut [&mut left[..*length], &mut right[..*length]],
                &mut player,
            );
            *least = least.at_most(start.elapsed().as_secs_f64());
            events = &[];
        }
        sounding = engine.sounding();
    }
    let lasts = |length: usize| render::real_of(length) / rate;
    let heaviest = least.iter().zip(&lengths).map(|(took, length)| took / lasts(*length));
    Ok(Load {
        sounding,
        mean: least.iter().sum::<f64>() / lasts(lengths.iter().sum()),
        heaviest: heaviest.fold(0.0, f64::at_least),
    })
}

/// Gives the settings voices for so many notes at the least.
fn room_for(settings: &mut Settings, voices: usize) -> Result<(), Error> {
    let name = "voice.count";
    let number = keptone_model::settings::number_of(name).ok_or(Error::Setting(name))?;
    let voices = u64::try_from(voices).map_err(|_| Error::Memory)?;
    let enough = matches!(settings.get(number), Some(Value::Integer(count)) if count >= voices);
    if enough || settings.set(number, Value::Integer(voices)) {
        Ok(())
    } else {
        Err(Error::Setting(name))
    }
}

/// The columns of the table: every operator's OUTPUT LEVEL, and the FEEDBACK.
pub const COLUMNS: [(f64, f64); 6] = [
    (60.0, 4.0),
    (70.0, 4.0),
    (80.0, 4.0),
    (90.0, 5.0),
    (99.0, 0.0),
    (99.0, 7.0),
];

/// The lines of the table: an algorithm, 1 to 32, and the COARSE of the operators that modulate others in it. Each
/// algorithm at 1, and then a stack of four beside one of two, and three pairs, at higher ones.
pub fn lines() -> impl Iterator<Item = (u8, f64)> {
    let higher = [1, 5]
        .into_iter()
        .flat_map(|algorithm| [3.0, 7.0, 14.0, 31.0].map(|coarse| (algorithm, coarse)));
    (1..=32).map(|algorithm| (algorithm, 1.0)).chain(higher)
}

/// Times VOICE INIT as a line and a column of the table have it.
///
/// # Errors
///
/// As [`measure`]'s, and none that a patch gives.
pub fn cell((algorithm, coarse): (u8, f64), (level, feedback): (f64, f64), options: &Options) -> Result<Load, Error> {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    voice.algorithm = Algorithm::new(algorithm).unwrap_or(voice.algorithm);
    voice.feedback = Parameter::new(feedback).unwrap_or(voice.feedback);
    let graph = Graph::of_algorithm(voice.algorithm, true);
    for (k, operator) in voice.operators.iter_mut().enumerate() {
        operator.output_level = Parameter::new(level).unwrap_or(operator.output_level);
        if !graph.carriers().contains(&k) {
            operator.coarse = Parameter::new(coarse).unwrap_or(operator.coarse);
        }
    }
    timed(Given::of(part, &options.patch)?, options)
}

/// A line of the table as docs/LOAD.md has it: the algorithm, the modulators' COARSE, and what each column takes, in
/// whole per cent of real time.
///
/// # Errors
///
/// As [`cell`]'s.
pub fn row(line: (u8, f64), options: &Options) -> Result<String, Error> {
    let cells = COLUMNS
        .iter()
        .map(|column| cell(line, *column, options).map(|load| format!(" {:.0} |", 100.0 * load.mean)));
    Ok(format!(
        "| {} | {} |{}",
        line.0,
        line.1,
        cells.collect::<Result<String, _>>()?
    ))
}

/// The head of the table.
#[must_use]
pub fn head() -> String {
    let names = COLUMNS.map(|(level, feedback)| format!(" OL {level}, FB {feedback} |"));
    format!(
        "| Algorithm | COARSE |{}\n|{}",
        names.concat(),
        " ---: |".repeat(COLUMNS.len() + 2)
    )
}
