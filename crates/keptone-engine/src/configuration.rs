// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The engine's configuration: the settings of docs/MATH.md §17 that the
//! engine takes, typed, from those of the native state
//! (`keptone_model::settings`), with the host's rate, fixed
//! when the engine is prepared (DESIGN §5); and the settings whose values the
//! engine does not compute yet, which it refuses by name, so that no render
//! differs silently from MATH (DESIGN §16).

use core::fmt;

use keptone_math::room;
use keptone_model::settings::{self, Settings, Value};

use crate::binary64::count_f64;
use crate::compile::CompiledOperator;
use crate::eg::RateLaw;
use crate::eg::envelope;
use crate::pitch::{FixedDetune, TransposeOctave};
use crate::time::Quantum;

/// A setting's value by its name, none where there is no such setting.
fn value(settings: &Settings, name: &str) -> Option<Value> {
    settings::number_of(name).and_then(|number| settings.get(number))
}

/// A switch's value, or its default where the settings give it no switch.
fn switch(settings: &Settings, name: &str, default: bool) -> bool {
    match value(settings, name) {
        Some(Value::Switch(on)) => on,
        _ => default,
    }
}

/// The settings that an envelope takes, `eg.clock_hz`, `eg.rate_law`,
/// `eg.attack_jump` and `eg.static_segments`, with the engine's rate.
fn envelope(settings: &Settings, sample_rate: f64) -> envelope::Settings {
    envelope::Settings {
        sample_rate,
        clock_hz: number(settings, "eg.clock_hz", 49096.0),
        rate_law: match choice(settings, "eg.rate_law") {
            0 => RateLaw::Dx7,
            _ => RateLaw::Exponential,
        },
        attack_jump: switch(settings, "eg.attack_jump", true),
        waits: choice(settings, "eg.static_segments") == 0,
    }
}

/// A choice's index.
fn choice(settings: &Settings, name: &str) -> u8 {
    match value(settings, name) {
        Some(Value::Choice(index)) => index,
        _ => 0,
    }
}

/// A number's value, or its default where the settings give it no number.
fn number(settings: &Settings, name: &str, default: f64) -> f64 {
    match value(settings, name) {
        Some(Value::Number(number)) => number,
        _ => default,
    }
}

/// An integer's value, or its default where the settings give it no integer.
fn integer(settings: &Settings, name: &str, default: u64) -> u64 {
    match value(settings, name) {
        Some(Value::Integer(integer)) => integer,
        _ => default,
    }
}

/// A count of a setting that the engine holds in memory, at most the largest
/// that `usize` holds.
fn count(settings: &Settings, name: &str, default: u64) -> usize {
    usize::try_from(integer(settings, name, default)).unwrap_or(usize::MAX)
}

/// Why the engine refuses a configuration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refusal {
    /// A setting whose value the engine does not compute yet (DESIGN §16), or
    /// that it cannot take, as a kernel too short for its transition at the
    /// host's rate (MATH §11.1), by its name, with the value it has.
    Setting {
        /// The setting's name, as MATH §17 gives it.
        name: &'static str,
        /// Its value.
        value: Value,
    },
    /// A host rate that is not a finite number above 0.
    HostRate(f64),
    /// The memory that the settings ask for, the voices of every part (MATH
    /// §13.1), which the engine takes when it is prepared and never on the
    /// audio thread, and which cannot be had.
    Memory,
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Setting { name, value } => write!(formatter, "the engine does not take {name} at {value:?}"),
            Self::HostRate(rate) => write!(formatter, "the engine does not take the rate {rate}"),
            Self::Memory => write!(formatter, "the memory for the voices cannot be had"),
        }
    }
}

impl core::error::Error for Refusal {}

/// Where a voice's oscillators start when OSC KEY SYNC is off (MATH §2.5):
/// `osc.free_phase_start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreePhaseStart {
    /// Each operator's phase goes on from the slot's last note.
    Continue,
    /// Each starts at 0.
    Zero,
    /// Each takes a phase from the part's stream of phases (MATH §6.3).
    Random,
}

/// Whose LFO a voice takes (MATH §6.5): `lfo.scope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfoScope {
    /// The part's, which its voices share.
    Part,
    /// Each voice's own.
    Voice,
}

/// Whose graph a sounding voice plays when its part's patch changes (MATH
/// §8.3): `graph.algorithm_scope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlgorithmScope {
    /// The new patch's.
    Patch,
    /// The graph that the voice started with.
    Voice,
}

/// The settings of the feedback (MATH §9).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Feedback {
    /// `feedback.tau_s`.
    pub tau_s: f64,
    /// `feedback.relaxation_onset`.
    pub relaxation_onset: f64,
}

impl Feedback {
    /// The feedback's settings of a set of settings.
    fn new(settings: &Settings) -> Self {
        Self {
            tau_s: number(settings, "feedback.tau_s", 1.5 / 49096.0),
            relaxation_onset: number(settings, "feedback.relaxation_onset", 0.9),
        }
    }
}

/// `output.carrier_normalization`.
fn normalization(settings: &Settings) -> Normalization {
    match choice(settings, "output.carrier_normalization") {
        0 => Normalization::None,
        1 => Normalization::Count,
        _ => Normalization::SqrtCount,
    }
}

/// The setting whose value the engine does not compute yet (DESIGN §16): the tunings' source, which must be one
/// of those that it computes.
fn refused(settings: &Settings) -> Option<Refusal> {
    let (name, computed) = ("tuning.source", [Value::Choice(0), Value::Choice(1)]);
    let value = value(settings, name)?;
    (!computed.contains(&value)).then_some(Refusal::Setting { name, value })
}

/// Whether there is memory for what a patch of so many operators is compiled to: these, and a factor for each ordered
/// pair of them.
fn has_room_for(operators: usize) -> bool {
    let factors = || operators.checked_mul(operators).and_then(room::empty::<f64>);
    room::empty::<CompiledOperator>(operators).is_some() && factors().is_some()
}

/// How a part takes a voice when it has none to spare (MATH §13.2):
/// `voice.steal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Steal {
    /// The DX7's: the first voice whose key is up after the one last given.
    Dx7,
    /// The voice whose note started first.
    Oldest,
    /// The voice whose loudest carrier is the quietest.
    Quietest,
    /// Of the voices whose key is up, the one released first.
    ReleasedFirst,
}

/// What a key pressed again while its voice sounds takes (MATH §13.2):
/// `voice.retrigger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retrigger {
    /// The voice already there, restarted.
    SameVoice,
    /// A voice of its own.
    NewVoice,
}

/// Whose function data a part plays (MATH §13.5): `part.function_source`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionSource {
    /// The supplement of the part's patch, where it has one.
    Patch,
    /// The part's own.
    Part,
}

/// How a voice's carriers are scaled (MATH §14): `output.carrier_normalization`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Normalization {
    /// Not at all.
    None,
    /// By the number of the graph's carriers.
    Count,
    /// By that number's square root.
    SqrtCount,
}

/// The output's channels (MATH §14): `output.channels`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channels {
    /// Two, each part placed by its pan.
    Stereo,
    /// One, every part without its pan.
    Mono,
}

/// The key that the keyboard scaling of the level takes (MATH §2.6):
/// `scaling.key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScalingKey {
    /// The key after transposition.
    Key,
    /// The pitch that the tuning gives the key at key-on.
    OnsetPitch,
    /// The voice's pitch at each sample.
    Pitch,
}

/// What bends, glides and the per-note pitch move (MATH §2.1):
/// `tuning.modulation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modulation {
    /// The pitch, beside the tuning.
    Pitch,
    /// The note value, through the tuning.
    Keys,
}

/// The key that the keyboard scaling of the rates takes (MATH §2.6):
/// `scaling.rate_key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateKey {
    /// The pitch of the key after transposition with its portamento and the
    /// pitch envelope, at each sample.
    Frequency,
    /// The level's key.
    Level,
}

/// The engine's configuration, fixed when it is prepared.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Configuration {
    /// The engine's rate fₑ, at which its laws count time: the host's over [`Configuration::division`] (MATH §0.1).
    pub sample_rate: f64,
    /// D, how many of the host's samples one of the engine's holds, a power of 2.
    pub division: u64,
    /// `tuning.a4_hz`.
    pub a4_hz: f64,
    /// `tuning.transpose_octave`.
    pub transpose_octave: TransposeOctave,
    /// `tuning.modulation`.
    pub modulation: Modulation,
    /// `osc.fixed_detune`.
    pub fixed_detune: FixedDetune,
    /// `osc.free_phase_start`.
    pub free_phase_start: FreePhaseStart,
    /// The settings that an envelope takes, `eg.clock_hz`, `eg.rate_law`,
    /// `eg.attack_jump` and `eg.static_segments`, with the engine's rate.
    pub envelope: envelope::Settings,
    /// `param.level_glide_s`.
    pub level_glide_s: f64,
    /// `control.glide_s`.
    pub control_glide_s: f64,
    /// `scaling.key`.
    pub scaling_key: ScalingKey,
    /// `scaling.rate_key`.
    pub rate_key: RateKey,
    /// `lfo.scope`.
    pub lfo_scope: LfoScope,
    /// `lfo.seed`.
    pub lfo_seed: u64,
    /// `am.max_steps`.
    pub am_max_steps: f64,
    /// `graph.algorithm_scope`.
    pub algorithm_scope: AlgorithmScope,
    /// `graph.operators`.
    pub operators: usize,
    /// The most panels that a voice takes in a quantum, a step of a loop's flow counting as one
    /// (MATH §11.2): `voice.max_panels`.
    pub max_panels: u64,
    /// Half the length of the output's kernel in seconds (MATH §11.1): `output.kernel_s`.
    pub kernel_s: f64,
    /// The feedback's settings.
    pub feedback: Feedback,
    /// `voice.count`.
    pub voice_count: usize,
    /// `voice.steal`.
    pub steal: Steal,
    /// `voice.retrigger`.
    pub retrigger: Retrigger,
    /// `part.count`.
    pub part_count: usize,
    /// `part.function_source`.
    pub function_source: FunctionSource,
    /// `output.gain`.
    pub output_gain: f64,
    /// `output.carrier_normalization`.
    pub normalization: Normalization,
    /// `output.channels`.
    pub channels: Channels,
}

/// The half length in samples at which the output's kernel passes no frequency whole any more,
/// 72/π (MATH §12.9).
const NO_BAND: f64 = 72.0 * core::f64::consts::FRAC_1_PI;

/// The least rate at which the engine counts time where the host's is no lower.
const LEAST_RATE: f64 = 40_000.0;

/// Half the length of the output's kernel in host samples (MATH §11.1), [`Configuration::kernel_half`]'s.
fn kernel_half(kernel_s: f64, host_rate: f64) -> f64 {
    let half = kernel_s * host_rate;
    if half > NO_BAND { half } else { 2.0 * NO_BAND }
}

/// How many of a host's samples one of the engine's holds: the largest power of 2 that leaves it [`LEAST_RATE`] and by
/// which a quantum is no longer than half the output's kernel, so that this alone says how much memory an output takes;
/// or 1.
fn division(host_rate: f64, kernel_half: f64) -> u64 {
    // No memory holds a kernel as long as a quantum of more.
    let powers = (0..57).map(|power| 1 << power);
    let longest = kernel_half / Quantum::END;
    let fits = |division: &u64| {
        let division = count_f64(*division);
        host_rate / division >= LEAST_RATE && division <= longest
    };
    powers.take_while(fits).last().unwrap_or(1)
}

impl Configuration {
    /// The host's sample rate fₛ.
    #[must_use]
    pub fn host_rate(&self) -> f64 {
        self.sample_rate * count_f64(self.division)
    }

    /// Half the length of the output's kernel in host samples (MATH §11.1): `output.kernel_s` at
    /// the host's rate, or 144/π, which leaves half of the band up to the Nyquist frequency, where
    /// so many would leave none, as at a rate below 4.6 kHz at the default.
    #[must_use]
    pub fn kernel_half(&self) -> f64 {
        kernel_half(self.kernel_s, self.host_rate())
    }

    /// The configuration of a host rate and a set of settings, or the reason it
    /// is refused: a host rate that is not finite and above 0, `tuning.source = mts-esp`, which the
    /// engine does not compute yet (DESIGN §16), and more operators than there is memory for.
    ///
    /// # Errors
    ///
    /// The [`Refusal`] that names the setting refused, the host rate, or the memory.
    pub fn new(settings: &Settings, host_rate: f64) -> Result<Self, Refusal> {
        if !(host_rate.is_finite() && host_rate > 0.0) {
            return Err(Refusal::HostRate(host_rate));
        }
        if let Some(refusal) = refused(settings) {
            return Err(refusal);
        }
        let operators = count(settings, "graph.operators", 6);
        if !has_room_for(operators) {
            return Err(Refusal::Memory);
        }
        let kernel_s = number(settings, "output.kernel_s", 0.005);
        let division = division(host_rate, kernel_half(kernel_s, host_rate));
        let sample_rate = host_rate / count_f64(division);
        Ok(Self {
            sample_rate,
            division,
            a4_hz: number(settings, "tuning.a4_hz", 440.0),
            transpose_octave: match choice(settings, "tuning.transpose_octave") {
                0 => TransposeOctave::Keys,
                _ => TransposeOctave::Period,
            },
            modulation: match choice(settings, "tuning.modulation") {
                0 => Modulation::Pitch,
                _ => Modulation::Keys,
            },
            fixed_detune: match choice(settings, "osc.fixed_detune") {
                0 => FixedDetune::Msfa,
                1 => FixedDetune::Symmetric,
                _ => FixedDetune::None,
            },
            free_phase_start: match choice(settings, "osc.free_phase_start") {
                0 => FreePhaseStart::Continue,
                1 => FreePhaseStart::Zero,
                _ => FreePhaseStart::Random,
            },
            envelope: envelope(settings, sample_rate),
            level_glide_s: number(settings, "param.level_glide_s", 0.002),
            control_glide_s: number(settings, "control.glide_s", 0.01),
            scaling_key: match choice(settings, "scaling.key") {
                0 => ScalingKey::Key,
                1 => ScalingKey::OnsetPitch,
                _ => ScalingKey::Pitch,
            },
            rate_key: match choice(settings, "scaling.rate_key") {
                0 => RateKey::Frequency,
                _ => RateKey::Level,
            },
            lfo_scope: match choice(settings, "lfo.scope") {
                0 => LfoScope::Part,
                _ => LfoScope::Voice,
            },
            lfo_seed: integer(settings, "lfo.seed", 0),
            am_max_steps: number(settings, "am.max_steps", 2048.0),
            algorithm_scope: match choice(settings, "graph.algorithm_scope") {
                0 => AlgorithmScope::Patch,
                _ => AlgorithmScope::Voice,
            },
            operators,
            max_panels: integer(settings, "voice.max_panels", 1_048_576),
            kernel_s,
            feedback: Feedback::new(settings),
            voice_count: count(settings, "voice.count", 16),
            steal: match choice(settings, "voice.steal") {
                0 => Steal::Dx7,
                1 => Steal::Oldest,
                2 => Steal::Quietest,
                _ => Steal::ReleasedFirst,
            },
            retrigger: match choice(settings, "voice.retrigger") {
                0 => Retrigger::SameVoice,
                _ => Retrigger::NewVoice,
            },
            part_count: count(settings, "part.count", 2),
            function_source: match choice(settings, "part.function_source") {
                0 => FunctionSource::Patch,
                _ => FunctionSource::Part,
            },
            output_gain: number(settings, "output.gain", 0.5),
            normalization: normalization(settings),
            channels: match choice(settings, "output.channels") {
                0 => Channels::Stereo,
                _ => Channels::Mono,
            },
        })
    }
}
