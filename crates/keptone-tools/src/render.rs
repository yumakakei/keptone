// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The offline renderer, `keptone-tools render` (docs/DESIGN.md §11.5): one
//! note of a patch rendered to a WAV file, offline, through the engine that the
//! plugin runs.
//!
//! [`parse`] reads the command's arguments into [`Options`], and [`render`]
//! renders a `.syx` file's voice or a native state's parts as they say into a
//! WAV file's bytes ([`crate::wav`]). The note sounds on the channel that
//! `--channel` gives, 0 by default, from the render's first sample, and is
//! released at the first sample at or after
//! `--hold` seconds; the render goes on in the blocks that `--blocks` gives
//! until no voice sounds once the key has been released, or `--max-seconds` at
//! most, and the frames at its end that are 0 in every channel are left out.

use std::ffi::OsString;
use std::fmt;

use keptone_engine::configuration::{Channels, Configuration, Refusal};
use keptone_engine::engine::{Engine, Event, Key, Kind, Notes, Player};
use keptone_engine::random;
use keptone_engine::tuning::Tuning;
use keptone_model::part::Part;
use keptone_model::settings::{self, Kind as Takes, SPECS, Settings, Value};
use keptone_model::state;
use keptone_model::syx::{self, Content, OutOfRange, Sysex};

use crate::wav::{self, Format};

/// The file that holds the patch, and what kind of file it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// A `.syx` file, whose dump of a voice or of a bank that `--dump` names
    /// it plays, the first by default.
    Syx(OsString),
    /// A native state, whose settings and parts it plays (`--state`).
    State(OsString),
}

/// The blocks into which a render is split (`--blocks`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocks {
    /// Blocks of so many samples, 1 or more.
    Fixed(u64),
    /// Blocks of 1 to `longest` samples that `SplitMix64` draws from a seed, its
    /// i-th output from 1 on giving the i-th block 1 more than its remainder by
    /// `longest` (docs/MATH.md §6.3).
    Random {
        /// The seed.
        seed: u64,
        /// The longest block, 1 or more: [`LONGEST`] unless `--blocks
        /// random:SEED:LONGEST` gives another.
        longest: u64,
    },
}

/// The longest block of `--blocks random:SEED`, where it gives none.
pub const LONGEST: u64 = 4096;

impl Blocks {
    /// The length of the i-th block, from 0.
    #[must_use]
    pub fn length(self, block: u64) -> u64 {
        match self {
            Self::Fixed(length) => length,
            Self::Random { seed, longest } => 1 + random::value(seed, block.saturating_add(1)) % longest,
        }
    }

    /// The longest block that it gives.
    #[must_use]
    pub const fn longest(self) -> u64 {
        match self {
            Self::Fixed(length) => length,
            Self::Random { longest, .. } => longest,
        }
    }
}

/// What a render is to be, as `keptone-tools render`'s arguments give it
/// (docs/DESIGN.md §11.5).
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// The file that holds the patch.
    pub input: Input,
    /// Which of a `.syx` file's dumps of a voice or of a bank plays, from 1
    /// (`--dump`).
    pub dump: usize,
    /// The voice of a bank that plays, 1 to 32 (`--voice`).
    pub voice: usize,
    /// The note's key (`--note`).
    pub note: Key,
    /// The note's channel, 0 to 255, as the engine numbers them across MIDI
    /// 2.0's groups: sixteen for each group before its own, then its channel
    /// within its group (`--channel`).
    pub channel: u8,
    /// Its velocity, on the scale of 0 to 127 (`--velocity`).
    pub velocity: f64,
    /// The seconds from its start to its release, 0 or more (`--hold`).
    pub hold: f64,
    /// The host's rate in samples a second, above 0 (`--rate`); a WAV file
    /// takes a whole number of them from 1 to 2³² − 1.
    pub rate: f64,
    /// The longest render in seconds, above 0 (`--max-seconds`).
    pub max_seconds: f64,
    /// The settings that `--set` gives, by their numbers, in their order.
    pub settings: Vec<(u16, Value)>,
    /// The blocks into which it is split.
    pub blocks: Blocks,
    /// The width of the WAV file's samples (`--format`).
    pub format: Format,
    /// The WAV file to write (`-o`).
    pub output: OsString,
}

/// The value that a text gives a setting: a switch's `true` or `false`, a
/// choice's name, a number's binary64, `auto` for a number that MATH gives as
/// a formula, and an integer's decimal digits; none where the text gives none
/// that the setting takes.
#[must_use]
pub fn setting_value(spec: &settings::Spec, text: &str) -> Option<Value> {
    let value = match spec.kind {
        Takes::Switch => match text {
            "true" => Value::Switch(true),
            "false" => Value::Switch(false),
            _ => return None,
        },
        Takes::Choice(names) => Value::Choice(u8::try_from(names.iter().position(|name| *name == text)?).ok()?),
        Takes::Number(_) => Value::Number(text.parse().ok()?),
        Takes::Count(_) | Takes::Seed => Value::Integer(decimal(text)?),
    };
    spec.takes(value).then_some(value)
}

/// An integer of decimal digits alone, within 64 bits.
fn decimal(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// The command's usage, which an error in its arguments prints.
pub const USAGE: &str = "\
usage: keptone-tools render (<voice.syx> | --state <state.json>) -o <out.wav> [options]

  --dump N             the dump of a voice or of a bank in a .syx file (1)
  --voice N            the voice of a bank of 32, 1 to 32 (1)
  --note K             the key, 0 to 127 (60)
  --channel C          the note's channel, 0 to 255, 16 to a group (0)
  --velocity V         the velocity, on the scale of 0 to 127 (100)
  --hold S             the seconds before the key's release (1)
  --rate HZ            the rate in samples a second, whole for a WAV (48000)
  --max-seconds S      the longest render, in seconds (60)
  --set NAME=VALUE     a setting of docs/MATH.md §17, again for each
  --blocks N | random:SEED[:LONGEST]
                       blocks of N samples (512), or of random lengths up to
                       LONGEST (4096)
  --format f64 | f32   the WAV file's samples (f64)";

/// The options that `keptone-tools render`'s arguments give, those after the
/// command's name (docs/DESIGN.md §11.5).
///
/// # Errors
///
/// A message naming what the arguments lack or what of theirs does not read:
/// an option that is not one, a value that is missing or out of its range, a
/// setting that has no such name or does not take the value, and an input
/// given twice or not at all, or no output.
pub fn parse(arguments: &[OsString]) -> Result<Options, String> {
    let options = parse_options(arguments)?;
    if options.output.is_empty() {
        return Err("no output: -o with a WAV file".to_owned());
    }
    Ok(options)
}

/// The options that the arguments give, as [`parse`] reads them, the output
/// not required: that of `-o`, or empty where it is not given.
///
/// # Errors
///
/// As [`parse`]'s, but for the output.
pub fn parse_options(arguments: &[OsString]) -> Result<Options, String> {
    let mut input = None;
    let mut output = None;
    let mut options = Options {
        input: Input::Syx(OsString::new()),
        dump: 1,
        voice: 1,
        note: Key::new(60).ok_or("no key 60")?,
        channel: 0,
        velocity: 100.0,
        hold: 1.0,
        rate: 48_000.0,
        max_seconds: 60.0,
        settings: Vec::new(),
        blocks: Blocks::Fixed(512),
        format: Format::F64,
        output: OsString::new(),
    };
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let mut value = |name: &str| rest.next().ok_or_else(|| format!("{name} wants a value"));
        match argument.to_str() {
            Some("--state") => {
                once(input.as_ref())?;
                input = Some(Input::State(value("--state")?.clone()));
            }
            Some("-o") => {
                once(output.as_ref())?;
                output = Some(value("-o")?.clone());
            }
            Some(name @ "--dump") => options.dump = number(name, text(value(name)?)?, 1..=usize::MAX)?,
            Some(name @ "--voice") => options.voice = number(name, text(value(name)?)?, 1..=32)?,
            Some(name @ "--channel") => {
                let channel = number(name, text(value(name)?)?, 0..=255)?;
                options.channel = u8::try_from(channel).map_err(|_| "--channel is out of range".to_owned())?;
            }
            Some(name @ "--note") => {
                let key = number(name, text(value(name)?)?, 0..=127)?;
                options.note = u8::try_from(key)
                    .ok()
                    .and_then(Key::new)
                    .ok_or("--note is out of range")?;
            }
            Some(name @ "--velocity") => options.velocity = real(name, text(value(name)?)?, |_| true)?,
            Some(name @ "--hold") => options.hold = real(name, text(value(name)?)?, |hold| hold >= 0.0)?,
            Some(name @ "--rate") => options.rate = real(name, text(value(name)?)?, |rate| rate > 0.0)?,
            Some(name @ "--max-seconds") => {
                options.max_seconds = real(name, text(value(name)?)?, |seconds| seconds > 0.0)?;
            }
            Some("--set") => options.settings.push(set(text(value("--set")?)?)?),
            Some("--blocks") => options.blocks = blocks(text(value("--blocks")?)?)?,
            Some("--format") => {
                options.format = match text(value("--format")?)? {
                    "f64" => Format::F64,
                    "f32" => Format::F32,
                    other => return Err(format!("--format takes f64 or f32, not {other}")),
                };
            }
            Some(other) if other.starts_with('-') => return Err(format!("no option {other}")),
            _ => {
                once(input.as_ref())?;
                input = Some(Input::Syx(argument.clone()));
            }
        }
    }
    options.input = input.ok_or("no input: a .syx file, or --state with a state")?;
    options.output = output.unwrap_or_default();
    Ok(options)
}

/// An error where the input or the output was given before.
fn once<T>(before: Option<&T>) -> Result<(), String> {
    match before {
        Some(_) => Err("the input or the output is given twice".to_owned()),
        None => Ok(()),
    }
}

/// An argument as text, which every option's value but a file's is.
pub(crate) fn text(argument: &OsString) -> Result<&str, String> {
    argument
        .to_str()
        .ok_or_else(|| format!("{} is not text", argument.to_string_lossy()))
}

/// An option's whole number within a range.
pub(crate) fn number(name: &str, text: &str, range: core::ops::RangeInclusive<usize>) -> Result<usize, String> {
    decimal(text)
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| range.contains(value))
        .ok_or_else(|| format!("{name} takes a whole number from {} to {}", range.start(), range.end()))
}

/// An option's finite binary64 that a test takes.
pub(crate) fn real(name: &str, text: &str, takes: impl Fn(f64) -> bool) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && takes(*value))
        .ok_or_else(|| format!("{name} does not take {text}"))
}

/// A setting's number and value from `NAME=VALUE`.
fn set(text: &str) -> Result<(u16, Value), String> {
    let (name, value) = text.split_once('=').ok_or("--set takes NAME=VALUE")?;
    let number = settings::number_of(name).ok_or_else(|| format!("no setting {name}"))?;
    let spec = SPECS
        .get(usize::from(number))
        .ok_or_else(|| format!("no setting {name}"))?;
    let value = setting_value(spec, value).ok_or_else(|| format!("{name} does not take {value}"))?;
    Ok((number, value))
}

/// The blocks of `N`, `random:SEED` or `random:SEED:LONGEST`.
fn blocks(text: &str) -> Result<Blocks, String> {
    let refused = || format!("--blocks does not take {text}");
    if let Some(rest) = text.strip_prefix("random:") {
        let (seed, longest) = match rest.split_once(':') {
            Some((seed, longest)) => (seed, decimal(longest).filter(|&longest| longest >= 1)),
            None => (rest, Some(LONGEST)),
        };
        return match (decimal(seed), longest) {
            (Some(seed), Some(longest)) => Ok(Blocks::Random { seed, longest }),
            _ => Err(refused()),
        };
    }
    decimal(text)
        .filter(|&length| length >= 1)
        .map(Blocks::Fixed)
        .ok_or_else(refused)
}

/// The bytes of the file that holds the patch, by its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source<'a> {
    /// A `.syx` file's.
    Syx(&'a [u8]),
    /// A native state's.
    State(&'a [u8]),
}

/// A render's frames, before they are written: its samples, the channels of
/// each frame interleaved, from the output's first sample, as many of its first
/// frames as its latency standing before the input's first sample, and without the
/// frames at its end that are 0 in every channel; its engine's configuration; and
/// what reading the patch found that it read all the same.
#[derive(Debug, Clone)]
pub struct Frames {
    /// The samples, the channels of each frame interleaved.
    pub samples: Vec<f64>,
    /// The channels of each frame: 2 under `output.channels = stereo`, 1
    /// under `mono`.
    pub channels: u16,
    /// The engine's configuration.
    pub configuration: Configuration,
    /// The frames before the input's first sample, the output's latency: the
    /// output's kernel responds there already, before the instant that the
    /// latency marks (MATH §11.1, §16.1).
    pub latency: usize,
    /// Whether it ran to its own end, every voice ended and the engine quiet
    /// once the key had been released, and not to `--max-seconds`.
    pub ended: bool,
    /// What reading the patch found, each as text.
    pub findings: Vec<String>,
}

/// A render: the WAV file's bytes, and what reading the patch found that it
/// read all the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Render {
    /// The WAV file's bytes.
    pub wav: Vec<u8>,
    /// What reading the patch found, each as text.
    pub findings: Vec<String>,
}

/// Why a render was not made.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The `.syx` file holds fewer dumps of a voice or of a bank than the one
    /// that `--dump` names, which it gives.
    NoVoice(usize),
    /// `--voice` asks a single voice's dump for another than its one.
    Single(usize),
    /// The state does not read.
    State(state::Error),
    /// A setting does not take its value.
    Setting(&'static str),
    /// The engine refuses the settings or the rate.
    Refused(Refusal),
    /// The render does not make a WAV file.
    Wav(wav::Error),
    /// The memory for the render's blocks or its samples cannot be had.
    Memory,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoVoice(1) => write!(formatter, "the .syx file holds no dump of a voice or of a bank of 32"),
            Self::NoVoice(dump) => write!(
                formatter,
                "--dump {dump}: the .syx file holds fewer dumps of a voice or of a bank of 32"
            ),
            Self::Single(voice) => write!(formatter, "--voice {voice}: the dump holds one voice"),
            Self::State(error) => write!(formatter, "the state does not read: {error}"),
            Self::Setting(name) => write!(formatter, "{name} does not take its value"),
            Self::Refused(refusal) => write!(formatter, "{refusal}"),
            Self::Wav(wav::Error::Channels) => write!(formatter, "the samples make no whole frames"),
            Self::Wav(wav::Error::Size) => write!(formatter, "the render does not fit a WAV file's 32-bit sizes"),
            Self::Wav(wav::Error::Rate) => write!(
                formatter,
                "a WAV file's rate is a whole number of samples a second from 1 to 2³² − 1"
            ),
            Self::Memory => write!(formatter, "the memory for the render cannot be had"),
        }
    }
}

impl std::error::Error for Error {}

/// Settings with the changes that `--set` gives, in their order.
fn configured(mut settings: Settings, changes: &[(u16, Value)]) -> Result<Settings, Error> {
    for &(number, value) in changes {
        if !settings.set(number, value) {
            let name = SPECS.get(usize::from(number)).map_or("a setting", |spec| spec.name);
            return Err(Error::Setting(name));
        }
    }
    Ok(settings)
}

/// A setting's value by its name, if there is one.
fn value_of(settings: &Settings, name: &str) -> Option<Value> {
    settings.get(settings::number_of(name)?)
}

/// The options with which a `.syx` file is read: `syx.accept_bad_checksum` and
/// `syx.out_of_range`.
fn syx_options(settings: &Settings) -> syx::Options {
    syx::Options {
        accept_bad_checksum: value_of(settings, "syx.accept_bad_checksum") != Some(Value::Switch(false)),
        out_of_range: match value_of(settings, "syx.out_of_range") {
            Some(Value::Choice(1)) => OutOfRange::Reject,
            Some(Value::Choice(2)) => OutOfRange::Keep,
            _ => OutOfRange::Clamp,
        },
    }
}

/// The parts that play the `dump`-th of a `.syx` file's dumps of a voice or
/// of a bank, from 1, the messages that are not such dumps or that do not read
/// passed over, its voice as the first part, and what reading it found.
fn syx_parts(
    bytes: &[u8],
    (dump, voice): (usize, usize),
    options: syx::Options,
) -> Result<(Vec<Part>, Vec<String>), Error> {
    let dumps = syx::read(bytes, options).filter_map(|message| match message.result {
        Ok(Sysex::Dump(dump)) if matches!(dump.content, Content::Voice(_) | Content::Bank(_)) => Some(dump),
        _ => None,
    });
    if let Some(dump) = dumps.into_iter().nth(dump - 1) {
        let played = match dump.content {
            Content::Voice(single) if voice == 1 => *single,
            Content::Bank(bank) => bank.get(voice - 1).cloned().ok_or(Error::Single(voice))?,
            _ => return Err(Error::Single(voice)),
        };
        let mut part = Part::initial(true);
        part.patch.voice = played;
        let findings = dump.findings.iter().map(ToString::to_string).collect();
        return Ok((vec![part], findings));
    }
    Err(Error::NoVoice(dump))
}

/// A whole count of samples as a u64: binary64's 2⁶⁴ and beyond taken at
/// u64's largest, and what lies below 0 at 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a whole binary64 of [0, 2⁶⁴) converts exactly; Rust's conversion saturates at both ends, a NaN at 0"
)]
pub(crate) fn whole(count: f64) -> u64 {
    count as u64
}

/// A count of samples as binary64.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count that memory holds is far below 2⁵³"
)]
pub(crate) const fn real_of(count: usize) -> f64 {
    count as f64
}

/// The first sample at or after so many seconds at a rate.
pub(crate) fn sample_at(seconds: f64, rate: f64) -> u64 {
    whole((seconds * rate).ceil())
}

/// One note of a patch rendered as options say into a WAV file's bytes
/// (docs/DESIGN.md §11.5).
///
/// # Errors
///
/// Where the `.syx` file holds no dump that `--dump` names or no voice that
/// `--voice` names or the state does not read, where a setting does not take its value, where the engine refuses
/// the settings or the rate, and where the render does not fit a WAV file, its
/// rate not a whole number from 1 to 2³² − 1 or its chunks beyond RIFF's
/// 32-bit sizes.
pub fn render(source: Source<'_>, options: &Options) -> Result<Render, Error> {
    let rate = wav::rate(options.rate).map_err(Error::Wav)?;
    let frames = rendered(source, options, true)?;
    // The frames from the output's sample of the latency on, the first that the
    // input's first sample reaches.
    let from = frames.latency.saturating_mul(usize::from(frames.channels));
    let samples = frames.samples.get(from..).unwrap_or_default();
    let wav = wav::write(samples, frames.channels, rate, options.format).map_err(Error::Wav)?;
    Ok(Render {
        wav,
        findings: frames.findings,
    })
}

/// One note of a patch rendered as options say into its frames, which
/// [`render`] writes from the latency's end (docs/DESIGN.md §11.5).
///
/// # Errors
///
/// As [`render`]'s, but for the WAV file, which it does not write: its frames
/// are as many as their memory holds.
pub fn frames(source: Source<'_>, options: &Options) -> Result<Frames, Error> {
    rendered(source, options, false)
}

/// The tuning that settings give (docs/MATH.md §2.1), a state's Scala files with them: that
/// of the files under `tuning.source = scala`, 12-TET without either, and else 12-TET, A4
/// at `a4_hz` hertz.
fn tuning_of(settings: &Settings, files: &state::Tuning, a4_hz: f64) -> Tuning {
    if value_of(settings, "tuning.source") == Some(Value::Choice(1)) {
        let scale = files.scale.as_ref().map(state::ScalaFile::value);
        Tuning::scala(
            scale,
            files.keyboard_mapping.as_ref().map(state::ScalaFile::value),
            a4_hz,
        )
    } else {
        Tuning::equal(a4_hz)
    }
}

/// What gives the engine the tuning in which a note plays (docs/MATH.md §2.1).
pub(crate) struct Tuned(Tuning);

impl Tuned {
    /// That of settings, a state's Scala files with them, A4 at `a4_hz` hertz.
    pub(crate) fn of(settings: &Settings, files: &state::Tuning, a4_hz: f64) -> Self {
        Self(tuning_of(settings, files, a4_hz))
    }
}

impl Player for Tuned {
    fn tuning(&mut self) -> Option<&mut Tuning> {
        Some(&mut self.0)
    }
}

/// What a patch's file and the options give the engine.
#[derive(Debug, Clone)]
pub(crate) struct Given {
    /// The settings.
    pub(crate) settings: Settings,
    /// The parts.
    pub(crate) parts: Vec<Part>,
    /// A state's Scala files.
    pub(crate) files: state::Tuning,
    /// What reading the patch found, each as text.
    pub(crate) findings: Vec<String>,
}

impl Given {
    /// A part by itself under the settings of the options.
    pub(crate) fn of(part: Part, options: &Options) -> Result<Self, Error> {
        Ok(Self {
            settings: configured(Settings::new(), &options.settings)?,
            parts: vec![part],
            files: state::Tuning::default(),
            findings: Vec::new(),
        })
    }
}

/// What a patch's file gives the engine, as the options have it read.
pub(crate) fn given(source: Source<'_>, options: &Options) -> Result<Given, Error> {
    let defaults = configured(Settings::new(), &options.settings)?;
    let (settings, parts, files, findings) = match source {
        Source::Syx(bytes) => {
            let (parts, findings) = syx_parts(bytes, (options.dump, options.voice), syx_options(&defaults))?;
            (defaults, parts, state::Tuning::default(), findings)
        }
        Source::State(bytes) => {
            let depth = match value_of(&defaults, "json.max_depth") {
                Some(Value::Integer(depth)) => usize::try_from(depth).unwrap_or(usize::MAX),
                _ => 64,
            };
            let (state, findings) = state::read(bytes, depth).map_err(Error::State)?;
            let settings = configured(state.settings().clone(), &options.settings)?;
            let findings = findings.iter().map(|finding| format!("{finding:?}")).collect();
            (settings, state.parts().to_vec(), state.tuning, findings)
        }
    };
    Ok(Given {
        settings,
        parts,
        files,
        findings,
    })
}

/// The frames of [`frames`], as many as a WAV file holds where `wav`.
fn rendered(source: Source<'_>, options: &Options, wav: bool) -> Result<Frames, Error> {
    let Given {
        settings,
        parts,
        files,
        findings,
    } = given(source, options)?;
    let mut engine = Engine::new(&settings, options.rate, &parts).map_err(Error::Refused)?;
    let mut player = Tuned::of(&settings, &files, engine.configuration().a4_hz);
    let stereo = engine.configuration().channels == Channels::Stereo;
    let channels: u16 = if stereo { 2 } else { 1 };
    // The output's frames from its sample of the latency, the first that the
    // input's first sample reaches (MATH §11.1), as many as `--max-seconds`
    // gives at most.
    let latency = engine.latency();
    let total = sample_at(options.max_seconds, options.rate).max(1);
    let end = latency.saturating_add(total);
    let release = sample_at(options.hold, options.rate);
    // The most frames that the chunks of a WAV file hold within RIFF's
    // 32-bit sizes: its headers' 50 bytes, then the frames; without a WAV
    // file, every frame that memory holds.
    let width = u64::from(channels) * if options.format == Format::F64 { 8 } else { 4 };
    let room = if wav {
        (u64::from(u32::MAX) - 50) / width
    } else {
        u64::MAX
    };
    let longest = usize::try_from(options.blocks.longest().min(end).min(room.saturating_add(latency)))
        .map_err(|_| Error::Memory)?;
    let (mut left, mut right) = (Vec::new(), Vec::new());
    left.try_reserve_exact(longest).map_err(|_| Error::Memory)?;
    right.try_reserve_exact(longest).map_err(|_| Error::Memory)?;
    left.resize(longest, 0.0);
    right.resize(longest, 0.0);
    let mut samples: Vec<f64> = Vec::new();
    let (mut done, mut block) = (0, 0);
    while done < end && !(done > release && engine.sounding() == 0 && engine.quiet()) {
        let length = options.blocks.length(block).min(end - done);
        block += 1;
        if (done + length).saturating_sub(latency) > room {
            return Err(Error::Wav(wav::Error::Size));
        }
        let mut events = Vec::with_capacity(3);
        let at = |sample: u64| u32::try_from(sample - done).unwrap_or(u32::MAX);
        if done == 0 {
            events.push(Event::at(0, Kind::Tuning));
            events.push(Event::at(
                0,
                Kind::NoteOn {
                    channel: options.channel,
                    key: options.note,
                    velocity: options.velocity,
                    id: None,
                },
            ));
        }
        if (done..done + length).contains(&release) {
            events.push(Event::at(
                at(release),
                Kind::NoteOff {
                    notes: Notes::on(options.channel, options.note),
                },
            ));
        }
        let span = usize::try_from(length).map_err(|_| Error::Memory)?;
        samples
            .try_reserve(span * usize::from(channels))
            .map_err(|_| Error::Memory)?;
        let (first, second) = (&mut left[..span], &mut right[..span]);
        engine.render_notes(&events, &mut [], &mut [first, second], &mut player);
        // Every frame, those before the output's sample of the latency among them.
        for index in 0..span {
            samples.push(left[index]);
            if stereo {
                samples.push(right[index]);
            }
        }
        done += length;
    }
    let width = usize::from(channels);
    while samples.len() >= width && samples[samples.len() - width..].iter().all(|&sample| sample == 0.0) {
        samples.truncate(samples.len() - width);
    }
    Ok(Frames {
        samples,
        channels,
        configuration: *engine.configuration(),
        latency: usize::try_from(latency).map_err(|_| Error::Memory)?,
        ended: done > release && engine.sounding() == 0 && engine.quiet(),
        findings,
    })
}
