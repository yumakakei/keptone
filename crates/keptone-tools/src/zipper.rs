// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Zipper noise (docs/MATH.md §16.2): what a controller's steps add to the sound of the
//! movement that they stand for.
//!
//! A note is held while one position, or one of its part's parameters, goes from rest toward its
//! far end in MIDI 1.0's steps of 1/127, one every T seconds, the engine moving it over
//! G = `control.glide_s` at each (MATH §0.8, §7.1), and is rendered again as the same movement in
//! one line: a single event that gives the position its far end, `control.glide_s` 127 times T.
//! Where G is at most T the line starts (T − G)/2 before the first step, so that the position
//! crosses it in the middle of each step's line and of the rest after it; where G is above T the
//! first event gives the position G/T steps at once, as a movement under way has it, so that it
//! goes along the line from the first, which then goes on as far as the last event has it go. The
//! two renders are compared from the first step to the 127th: ρ = Σ|Y − Ŷ|²/Σ|Ŷ|² over the bins
//! of the passband of their transforms, each zero-padded to the least power of two at least twice
//! as long as they are (§16.1), and the measure is 10 log₁₀ ρ dB, −200 dB at the least, below
//! which the renders' roundings would tell.

use keptone_engine::compile::CompiledPart;
use keptone_engine::configuration::{Configuration, Refusal};
use keptone_engine::engine::{Controller, Engine, Event, Key, Kind, To};
use keptone_math::fft;
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Algorithm, Value as Parameter, Wave};

use crate::rates::{bin, decibels, norm, passband};

/// MIDI 1.0's steps from a controller's rest to its far end.
const STEPS: u32 = 127;

/// The least measure in decibels, far above what the renders' roundings give.
pub const LEAST: f64 = -200.0;

/// The seconds for which the note is held before the movement's first step.
const HELD: f64 = 0.25;

/// What a controller moves (MATH §16.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    /// The depth of the amplitude modulation of a carrier, from none to all of a range of 99.
    CarrierAmplitude,
    /// That of a modulator.
    ModulatorAmplitude,
    /// The EG bias of a carrier, from all of a range of 99 to none.
    CarrierBias,
    /// That of a modulator.
    ModulatorBias,
    /// The depth of the LFO's pitch, from none to all of a range of 99.
    Vibrato,
    /// The bend, from its centre to 2 semitones above it.
    Bend,
    /// OL of a carrier, from 99 to 0.
    CarrierLevel,
    /// That of a modulator, from 0 to 99.
    ModulatorLevel,
    /// FINE of a carrier, from 0 to 99.
    Ratio,
    /// FB of an operator that feeds back into itself, from 0 to 7.
    Feedback,
}

impl Destination {
    /// Whether it is a parameter of the part's, which new values of the part move (MATH §0.8),
    /// where a controller's position moves the others.
    const fn is_a_parameter(self) -> bool {
        matches!(
            self,
            Self::CarrierLevel | Self::ModulatorLevel | Self::Ratio | Self::Feedback
        )
    }
}

/// Every destination, by the name that bench/baselines.toml gives it.
pub const DESTINATIONS: [(&str, Destination); 10] = [
    ("carrier-amplitude", Destination::CarrierAmplitude),
    ("modulator-amplitude", Destination::ModulatorAmplitude),
    ("carrier-bias", Destination::CarrierBias),
    ("modulator-bias", Destination::ModulatorBias),
    ("vibrato", Destination::Vibrato),
    ("bend", Destination::Bend),
    ("carrier-level", Destination::CarrierLevel),
    ("modulator-level", Destination::ModulatorLevel),
    ("ratio", Destination::Ratio),
    ("feedback", Destination::Feedback),
];

/// A measure with the renders that gave it, the output's left channel from the first step to the
/// 127th.
#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    /// The measure in decibels.
    pub decibels: f64,
    /// The render of the movement in steps.
    pub steps: Vec<f64>,
    /// That of the movement in one line.
    pub line: Vec<f64>,
}

/// Why a measure was not made.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The engine refuses the settings.
    Refused(Refusal),
    /// The steps, the note's hold before them or the line's start does not lie at a host
    /// sample's instant, where alone an event acts.
    Apart,
    /// The memory for the renders or the transforms cannot be had.
    Memory,
    /// The line's render holds nothing in the passband.
    Silent,
}

impl core::fmt::Display for Error {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Refused(refusal) => write!(formatter, "{refusal}"),
            Self::Apart => write!(formatter, "a step or the line's start lies between two host samples"),
            Self::Memory => write!(formatter, "the memory cannot be had"),
            Self::Silent => write!(formatter, "the line's render holds nothing in the passband"),
        }
    }
}

impl std::error::Error for Error {}

/// Sets a parameter to a number, which is finite.
fn set<const MAX: u8>(parameter: &mut Parameter<MAX>, number: f64) {
    if let Some(value) = Parameter::new(number) {
        *parameter = value;
    }
}

/// The part whose note a destination's movement is heard in, at a share of the way to its far
/// end where it moves by the part's patch: an operator at its full level, held there, and
/// where a modulator is moved it above the operator, both at the note's pitch.
fn part(destination: Destination, share: f64) -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    let (alone, modulated) = (
        destination == Destination::Feedback,
        matches!(
            destination,
            Destination::ModulatorAmplitude | Destination::ModulatorBias | Destination::ModulatorLevel
        ),
    );
    // Algorithm 32's operators are all carriers, its last feeding back into itself, and
    // algorithm 1's second modulates its first.
    if let Some(algorithm) = Algorithm::new(if alone { 32 } else { 1 }) {
        voice.algorithm = algorithm;
    }
    let (sounding, moved) = if alone { (5, 5) } else { (0, usize::from(modulated)) };
    for (k, operator) in voice.operators.iter_mut().enumerate() {
        let level = if k == sounding {
            99.0
        } else if k == 1 && modulated {
            80.0
        } else {
            0.0
        };
        set(&mut operator.output_level, level);
        if k == moved {
            set(&mut operator.amplitude_sensitivity, 3.0);
        }
    }
    let operator = &mut voice.operators[moved];
    match destination {
        Destination::CarrierLevel => set(&mut operator.output_level, 99.0 * (1.0 - share)),
        Destination::ModulatorLevel => set(&mut operator.output_level, 99.0 * share),
        Destination::Ratio => set(&mut operator.fine, 99.0 * share),
        Destination::Feedback => set(&mut voice.feedback, 7.0 * share),
        _ => {}
    }
    // A square wave that stays at its first half, where the amplitude modulation takes the
    // whole of its depth, over the movement; and a sine that vibrates.
    voice.lfo.sync = true;
    set(&mut voice.lfo.delay, 0.0);
    voice.lfo.wave = Wave::Square;
    set(&mut voice.lfo.speed, 0.0);
    if destination == Destination::Vibrato {
        voice.lfo.wave = Wave::Sine;
        set(&mut voice.lfo.speed, 35.0);
        set(&mut voice.pitch_sensitivity, 4.0);
    }
    let function = &mut part.function;
    set(&mut function.pitch_bend_range, 2.0);
    set(&mut function.pitch_bend_step, 0.0);
    let wheel = &mut function.modulation_wheel;
    set(&mut wheel.range, 99.0);
    wheel.assign.pitch = destination == Destination::Vibrato;
    wheel.assign.amplitude = matches!(
        destination,
        Destination::CarrierAmplitude | Destination::ModulatorAmplitude
    );
    wheel.assign.eg_bias = matches!(destination, Destination::CarrierBias | Destination::ModulatorBias);
    part
}

/// A host sample of a time in seconds, none where it lies between two, apart from its rounding.
fn sample(seconds: f64, rate: f64) -> Result<u64, Error> {
    let samples = seconds * rate;
    let whole = samples.round_ties_even();
    if !(0.0..9_007_199_254_740_992.0).contains(&whole) || (samples - whole).abs() > 1e-6 {
        return Err(Error::Apart);
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number from 0 up to 2⁵³"
    )]
    Ok(whole as u64)
}

/// The left channel of the note's render under settings, the position given so much of its way at
/// each of these host samples: what the output gives of the input from one host sample to another.
fn rendered(
    destination: Destination,
    (settings, rate): (&Settings, f64),
    moves: &[(u64, f64)],
    (from, to): (u64, u64),
) -> Result<(Vec<f64>, Configuration), Error> {
    let mut engine = Engine::new(settings, rate, &[part(destination, 0.0)]).map_err(Error::Refused)?;
    let configuration = *engine.configuration();
    let mut patches = Vec::new();
    if destination.is_a_parameter() {
        for &(_, share) in moves {
            patches.push(CompiledPart::new(&part(destination, share), &configuration));
        }
    }
    let mut events = vec![(
        0,
        Kind::NoteOn {
            channel: 0,
            key: Key::new(57).unwrap_or_default(),
            velocity: 100.0,
            id: None,
        },
    )];
    for (index, &(at, share)) in moves.iter().enumerate() {
        let kind = match destination {
            _ if destination.is_a_parameter() => Kind::Values { part: 0, index },
            Destination::Bend => Kind::Bend {
                to: To::Part(0),
                position: share,
            },
            _ => Kind::Controller {
                to: To::Part(0),
                controller: Controller::Wheel,
                position: share,
            },
        };
        events.push((at, kind));
    }
    let latency = engine.latency();
    let end = to.checked_add(latency).ok_or(Error::Memory)?;
    let kept = usize::try_from(to.saturating_sub(from)).map_err(|_| Error::Memory)?;
    let mut samples = Vec::new();
    samples.try_reserve_exact(kept).map_err(|_| Error::Memory)?;
    let (mut left, mut right) = ([0.0; 512], [0.0; 512]);
    let (mut done, mut events) = (0, events.into_iter().peekable());
    while done < end {
        let length = (end - done).min(512);
        let mut now = Vec::new();
        while let Some((at, kind)) = events.next_if(|(at, _)| *at < done + length) {
            now.push(Event {
                offset: u32::try_from(at - done).unwrap_or(u32::MAX),
                kind,
            });
        }
        let count = usize::try_from(length).unwrap_or(512);
        engine.render(&now, &mut patches, &mut [&mut left[..count], &mut right[..count]]);
        for (sample, &output) in (done..).zip(&left[..count]) {
            if sample >= from + latency {
                samples.push(output);
            }
        }
        done += length;
    }
    Ok((samples, configuration))
}

/// The zipper noise of a controller's movement (MATH §16.2) at a host rate, its steps so many
/// seconds apart, under settings whose `control.glide_s` is the one that is measured.
///
/// # Errors
///
/// Where the engine refuses the settings, where a step or the line's start would lie between two
/// host samples, where the memory cannot be had, and where the line's render holds nothing in the
/// passband.
pub fn measured(destination: Destination, settings: &Settings, rate: f64, apart: f64) -> Result<Measured, Error> {
    let number = settings::number_of("control.glide_s").unwrap_or_default();
    let glide = match settings.get(number) {
        Some(Value::Number(glide)) => glide,
        _ => 0.0,
    };
    let under_way = glide > apart;
    let (of, ahead) = (f64::from(STEPS), if under_way { glide / apart } else { 1.0 });
    let first = sample(HELD, rate)?;
    let mut moves = Vec::new();
    for step in 0..STEPS {
        let at = first + sample(apart * f64::from(step), rate)?;
        moves.push((at, (f64::from(step) + ahead) / of));
    }
    let start = if under_way {
        first
    } else {
        sample(HELD - (apart - glide) / 2.0, rate)?
    };
    // The line goes as far as the steps do, and as fast.
    let (end, lasting) = if under_way {
        ((of - 1.0 + ahead) / of, (of - 1.0).mul_add(apart, glide))
    } else {
        (1.0, of * apart)
    };
    let mut whole = settings.clone();
    if !whole.set(number, Value::Number(lasting)) {
        return Err(Error::Apart);
    }
    let last = first + sample(apart * f64::from(STEPS - 1), rate)?;
    let (steps, configuration) = rendered(destination, (settings, rate), &moves, (first, last))?;
    let (line, _) = rendered(destination, (&whole, rate), &[(start, end)], (first, last))?;
    let decibels = compared(&steps, &line, &configuration)?;
    Ok(Measured {
        decibels: if decibels > LEAST { decibels } else { LEAST },
        steps,
        line,
    })
}

/// 10 log₁₀ ρ of two renders of one length (MATH §16.2): the energy of their difference over that
/// of the second, over the bins of the passband.
fn compared(render: &[f64], reference: &[f64], configuration: &Configuration) -> Result<f64, Error> {
    let length = render.len().max(reference.len()).max(1);
    let length = length
        .checked_mul(2)
        .and_then(usize::checked_next_power_of_two)
        .ok_or(Error::Memory)?;
    let spectrum = |samples: &[f64]| {
        let mut padded = Vec::new();
        padded.try_reserve_exact(length).ok()?;
        padded.extend_from_slice(samples);
        padded.resize(length, 0.0);
        fft::real(&padded)
    };
    let (ours, theirs) = (
        spectrum(render).ok_or(Error::Memory)?,
        spectrum(reference).ok_or(Error::Memory)?,
    );
    let passband = passband(configuration);
    let (mut residual, mut total) = (0.0_f64, 0.0_f64);
    for (index, (a, b)) in ours.iter().zip(&theirs).enumerate() {
        if bin(index) / bin(length) * configuration.sample_rate > passband {
            break;
        }
        residual += norm((a.0 - b.0, a.1 - b.1));
        total += norm(*b);
    }
    if total > 0.0 {
        Ok(decibels(residual / total))
    } else {
        Err(Error::Silent)
    }
}
