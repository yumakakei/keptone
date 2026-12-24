// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The engine's configuration: the settings of docs/MATH.md §17 that the
//! engine takes, typed, from those of the native state
//! (`keptone_model::settings`), with the host's rate and the engine's, fixed
//! when the engine is prepared (DESIGN §5); and the settings whose values the
//! engine does not compute yet, which it refuses by name, so that no render
//! differs silently from MATH (DESIGN §16).

use core::f64::consts::LOG2_10;
use core::fmt;

use keptone_math::{MinMax, exp2};
use keptone_model::settings::{self, Settings, Value};

use crate::binary64::{finite, scaled};

use crate::eg::RateLaw;
use crate::eg::envelope;
use crate::feedback::Band;
use crate::graph::alignment::Kernel;
use crate::pitch::{FixedDetune, TransposeOctave};

/// What a setting is: on or off, a choice's index, a number or an integer.
fn value(settings: &Settings, name: &'static str) -> Value {
    settings
        .get(settings::number_of(name).unwrap_or(u16::MAX))
        .unwrap_or(Value::Automatic)
}

/// A switch's value, or its default where the settings give it no switch.
fn switch(settings: &Settings, name: &'static str, default: bool) -> bool {
    match value(settings, name) {
        Value::Switch(on) => on,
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

/// The kernel of MATH §10 that `adaa.order` and `adaa.modulators` give.
fn kernel(settings: &Settings) -> Kernel {
    Kernel {
        order: choice(settings, "adaa.order"),
        modulators: switch(settings, "adaa.modulators", true),
    }
}

/// A choice's index.
fn choice(settings: &Settings, name: &'static str) -> u8 {
    match value(settings, name) {
        Value::Choice(index) => index,
        _ => 0,
    }
}

/// A number's value, or its default where the settings give it no number.
fn number(settings: &Settings, name: &'static str, default: f64) -> f64 {
    match value(settings, name) {
        Value::Number(number) => number,
        _ => default,
    }
}

/// An integer's value, or its default where the settings give it no integer.
fn integer(settings: &Settings, name: &'static str, default: u64) -> u64 {
    match value(settings, name) {
        Value::Integer(integer) => integer,
        _ => default,
    }
}

/// A count of a setting that the engine holds in memory, at most the largest
/// that `usize` holds.
fn count(settings: &Settings, name: &'static str, default: u64) -> usize {
    usize::try_from(integer(settings, name, default)).unwrap_or(usize::MAX)
}

/// Why the engine refuses a configuration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refusal {
    /// A setting whose value the engine does not compute yet (DESIGN §16), or
    /// that it cannot take, as a passband at or above half the host's rate
    /// where there are decimators (MATH §11.2), by its name, with the value it
    /// has.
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
    /// The decimators that the settings ask for (MATH §11.2), which cannot be
    /// made: their memory cannot be had, or a windowed stage's length would
    /// pass 2⁶⁴ − 1 or the 7.5·10¹⁴ taps a half beyond which binary64 bounds
    /// no stopband.
    Decimators,
    /// The table of the Kapteyn coefficients that the settings ask for (MATH
    /// §9.5), which cannot be made: its memory cannot be had, or its sizes
    /// pass the largest u64, as `feedback.series_beta_max` near 1 with a small
    /// `feedback.series_epsilon` asks.
    Series,
    /// The equaliser that the settings ask for (MATH §10.7), which cannot be
    /// designed: its memory cannot be had.
    Equaliser,
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Setting { name, value } => write!(formatter, "the engine does not take {name} at {value:?}"),
            Self::HostRate(rate) => write!(formatter, "the engine does not take the rate {rate}"),
            Self::Memory => write!(formatter, "the memory for the voices cannot be had"),
            Self::Decimators => write!(formatter, "the decimators cannot be made"),
            Self::Equaliser => write!(formatter, "the equaliser cannot be designed"),
            Self::Series => write!(formatter, "the table of the feedback's Kapteyn series cannot be made"),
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

/// What an operator's feedback does where its loop gain reaches 1 (MATH §9.6):
/// `feedback.model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackModel {
    /// The lag of the fed-back signal.
    Relaxation,
    /// The DX7's recurrence at the engine rate.
    Dx7Discrete,
    /// The point solution with the loop gain held below 1.
    Clamp,
}

/// The settings of the feedback (MATH §9).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Feedback {
    /// `feedback.model`.
    pub model: FeedbackModel,
    /// `feedback.tau_s`.
    pub tau_s: f64,
    /// `feedback.beta_clamp`.
    pub beta_clamp: f64,
    /// `feedback.max_iterations`.
    pub max_iterations: u64,
    /// `feedback.relaxation_onset`.
    pub relaxation_onset: f64,
    /// `feedback.max_substeps`.
    pub max_substeps: u64,
    /// `feedback.substep_factor`.
    pub substep_factor: u64,
    /// `feedback.series_epsilon`, the tail of the Kapteyn coefficients that
    /// the table leaves out (MATH §9.5).
    pub series_epsilon: f64,
    /// The band-limited form's settings: `feedback.series_beta_max`,
    /// `feedback.series_taper`, `feedback.series_blend` and `alias.epsilon`'s
    /// amplitude.
    pub band: Band,
}

impl Feedback {
    /// The most substeps that the relaxation takes over an engine sample
    /// (MATH §9.6): `feedback.max_substeps`, 1 at least, times
    /// `feedback.substep_factor`, 1 at least, as
    /// [`crate::graph::evaluation::Plan::lags`] counts them, at most the
    /// largest u64, beyond the room that a voice's record of them could have
    /// in any address space.
    #[must_use]
    pub const fn steps(&self) -> u64 {
        let most = if self.max_substeps > 1 { self.max_substeps } else { 1 };
        let factor = if self.substep_factor > 1 {
            self.substep_factor
        } else {
            1
        };
        most.saturating_mul(factor)
    }

    /// The feedback's settings of a set of settings.
    fn new(settings: &Settings) -> Self {
        Self {
            model: match choice(settings, "feedback.model") {
                0 => FeedbackModel::Relaxation,
                1 => FeedbackModel::Dx7Discrete,
                _ => FeedbackModel::Clamp,
            },
            tau_s: number(settings, "feedback.tau_s", 1.5 / 49096.0),
            beta_clamp: number(settings, "feedback.beta_clamp", 0.999),
            max_iterations: integer(settings, "feedback.max_iterations", 16),
            relaxation_onset: number(settings, "feedback.relaxation_onset", 0.9),
            max_substeps: integer(settings, "feedback.max_substeps", 64),
            substep_factor: integer(settings, "feedback.substep_factor", 2),
            series_epsilon: number(settings, "feedback.series_epsilon", f64::EPSILON / 2.0),
            band: Band {
                beta_max: number(settings, "feedback.series_beta_max", 0.8),
                taper: number(settings, "feedback.series_taper", 0.1),
                blend: number(settings, "feedback.series_blend", 0.05),
                // 10^(ε/20) = 2^x, x = ε·log₂10/20, within (1.39|x| + 2)u of
                // itself where it is normal: the constant's and the product's
                // roundings move x by 2u|x|, which moves 2^x by ln 2 times
                // that, and exp2 errs by 0.93 ulp. From ε about 6165 dB on,
                // binary64's largest finite number (MATH §0.5).
                alias: finite(exp2(number(settings, "alias.epsilon", -180.0) * (LOG2_10 / 20.0))),
            },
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

/// The first setting, in MATH §17's order, whose value the engine does not
/// compute yet (DESIGN §16): each of these five must have one of the values that
/// it computes, `tuning.modulation` `pitch` under a tuning of Scala's files alone, since
/// under 12-TET its two values are the same, and `control.glide_s` 0 until the engine
/// moves the controllers' positions in lines (MATH §7.1).
fn refused(settings: &Settings) -> Option<Refusal> {
    let sources = [Value::Choice(0), Value::Choice(1)];
    let scala = value(settings, "tuning.source") == sources[1];
    let modulations = [Value::Choice(0), Value::Choice(1)];
    let computed: [(&'static str, &[Value]); 5] = [
        ("tuning.source", &sources),
        ("tuning.modulation", &modulations[..if scala { 1 } else { 2 }]),
        ("graph.operators", &[Value::Integer(6)]),
        ("adaa.order", &[Value::Choice(0)]),
        ("control.glide_s", &[Value::Number(0.0)]),
    ];
    computed.into_iter().find_map(|(name, computed)| {
        let value = value(settings, name);
        (!computed.contains(&value)).then_some(Refusal::Setting { name, value })
    })
}

/// Whether each part's equaliser undoes the kernels' droop (MATH §10.7):
/// `adaa.droop_eq`. Where `adaa.order` is 0 there is no droop, and none runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DroopEq {
    /// Where the droop at the passband's edge exceeds the tolerance.
    Auto,
    /// Wherever there is a kernel.
    On,
    /// Never.
    Off,
}

/// The decimators' filter (MATH §11.2): `resample.filter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// Elliptic halfbands, two-path polyphase allpasses: `iir`.
    Elliptic,
    /// Kaiser-windowed halfbands, linear-phase: `fir`.
    Windowed,
}

/// fₚ, `output.passband_hz`: its value, or min(20 000, 0.45 fₛ) where it is
/// automatic; refused where there are decimators, m stages above 0, and it
/// lies at or above half the host's rate, which leaves the last stage no
/// transition (MATH §11.2).
fn passband(settings: &Settings, host_rate: f64, stages: u32) -> Result<f64, Refusal> {
    let given = value(settings, "output.passband_hz");
    let hz = match given {
        Value::Number(hz) => hz,
        _ => 20000.0_f64.at_most(0.45 * host_rate),
    };
    if stages > 0 && hz >= 0.5 * host_rate {
        return Err(Refusal::Setting {
            name: "output.passband_hz",
            value: given,
        });
    }
    Ok(hz)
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
    /// The host's rate fₛ.
    pub host_rate: f64,
    /// The engine's rate fₑ = M·fₛ, M being `engine.oversampling`.
    pub sample_rate: f64,
    /// m, M = 2ᵐ: the decimators' stages (MATH §11).
    pub stages: u32,
    /// `resample.filter`.
    pub filter: Filter,
    /// `resample.stopband_db`, A.
    pub stopband_db: f64,
    /// `output.passband_hz`, fₚ: its value, or min(20 000, 0.45 fₛ) where it is
    /// automatic.
    pub passband_hz: f64,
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
    /// `osc.max_pieces`.
    pub max_pieces: u64,
    /// The settings that an envelope takes, `eg.clock_hz`, `eg.rate_law`,
    /// `eg.attack_jump` and `eg.static_segments`, with the engine's rate.
    pub envelope: envelope::Settings,
    /// `eg.end_db`.
    pub end_db: f64,
    /// `param.level_glide_s`.
    pub level_glide_s: f64,
    /// `control.glide_s`, 0 until the engine moves every controller's position in lines
    /// ([`Configuration::new`]).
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
    /// The kernel of MATH §10 that `adaa.order` and `adaa.modulators` give,
    /// of order 0 while the engine refuses the orders above it.
    pub kernel: Kernel,
    /// `adaa.droop_eq`.
    pub droop_eq: DroopEq,
    /// `adaa.droop_eq_max_db`, the equaliser's cap C in decibels.
    pub droop_eq_max_db: f64,
    /// `adaa.droop_eq_tolerance_db`, the equaliser's tolerance τ in decibels.
    pub droop_eq_tolerance_db: f64,
    /// The feedback's settings.
    pub feedback: Feedback,
    /// `voice.count`.
    pub voice_count: usize,
    /// `voice.steal`.
    pub steal: Steal,
    /// `voice.retrigger`.
    pub retrigger: Retrigger,
    /// `engine.idle_s`.
    pub idle_s: f64,
    /// `engine.flush_below`: the magnitude below which the feedback's and the
    /// decimators' states are set to 0 at every sample (MATH §13.4).
    pub flush_below: f64,
    /// `part.count`.
    pub part_count: usize,
    /// `part.function_source`.
    pub function_source: FunctionSource,
    /// `output.gain`.
    pub output_gain: f64,
    /// `output.carrier_normalization`.
    pub normalization: Normalization,
    /// `output.discontinuity_reach`, R, the engine samples on either side of a
    /// discontinuity over which a part band-limits it (MATH §10.10), none where
    /// it is 0.
    pub reach: usize,
    /// `output.discontinuity_band`, B, the cycles an engine sample by which a side of
    /// a discontinuity is taken to move at the most (MATH §10.10).
    pub discontinuity_band: f64,
    /// `output.channels`.
    pub channels: Channels,
}

impl Configuration {
    /// The configuration of a host rate and a set of settings, or the reason it
    /// is refused: a host rate that is not finite and above 0; the first in
    /// MATH §17's order of `tuning.source = mts-esp`, `tuning.modulation = keys` under
    /// `tuning.source = scala`, `graph.operators` other than 6, `adaa.order` above 0 and
    /// `control.glide_s` above 0, whose values the engine does not compute yet
    /// (DESIGN §16); and, where `engine.oversampling` is above 1,
    /// `output.passband_hz` at or above half the host's rate, which leaves the
    /// last decimator no transition (MATH §11.2).
    ///
    /// # Errors
    ///
    /// The [`Refusal`] that names the setting refused, or the host rate.
    pub fn new(settings: &Settings, host_rate: f64) -> Result<Self, Refusal> {
        if !(host_rate.is_finite() && host_rate > 0.0) {
            return Err(Refusal::HostRate(host_rate));
        }
        if let Some(refusal) = refused(settings) {
            return Err(refusal);
        }
        let stages = integer(settings, "engine.oversampling", 2).trailing_zeros();
        // fₑ = 2ᵐfₛ, exact, and no further than binary64's largest number.
        let sample_rate = scaled(host_rate, f64::from(stages));
        let passband_hz = passband(settings, host_rate, stages)?;
        Ok(Self {
            host_rate,
            sample_rate,
            stages,
            filter: match choice(settings, "resample.filter") {
                0 => Filter::Elliptic,
                _ => Filter::Windowed,
            },
            stopband_db: number(settings, "resample.stopband_db", 150.0),
            passband_hz,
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
            max_pieces: integer(settings, "osc.max_pieces", 256),
            envelope: envelope(settings, sample_rate),
            end_db: number(settings, "eg.end_db", -200.0),
            level_glide_s: number(settings, "param.level_glide_s", 0.002),
            control_glide_s: number(settings, "control.glide_s", 0.0),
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
            operators: count(settings, "graph.operators", 6),
            kernel: kernel(settings),
            droop_eq: match choice(settings, "adaa.droop_eq") {
                0 => DroopEq::Auto,
                1 => DroopEq::On,
                _ => DroopEq::Off,
            },
            droop_eq_max_db: number(settings, "adaa.droop_eq_max_db", 6.0),
            droop_eq_tolerance_db: number(settings, "adaa.droop_eq_tolerance_db", 0.01),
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
            idle_s: number(settings, "engine.idle_s", 0.5),
            flush_below: number(settings, "engine.flush_below", f64::from_bits(0x20b0_0000_0000_0000)),
            part_count: count(settings, "part.count", 2),
            function_source: match choice(settings, "part.function_source") {
                0 => FunctionSource::Patch,
                _ => FunctionSource::Part,
            },
            output_gain: number(settings, "output.gain", 0.5),
            normalization: normalization(settings),
            reach: count(settings, "output.discontinuity_reach", 16),
            discontinuity_band: number(settings, "output.discontinuity_band", 0.5),
            channels: match choice(settings, "output.channels") {
                0 => Channels::Stereo,
                _ => Channels::Mono,
            },
        })
    }
}
