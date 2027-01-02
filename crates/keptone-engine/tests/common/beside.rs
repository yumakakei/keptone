// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! Two engines that play one input, one beside the other, each taking its samples in a
//! way of its own (docs/MATH.md §0.2, §16): what the voices of both take at an instant,
//! their phases, their gains, their pitches and the segments of their envelopes, lies
//! within the bounds of both ways' roundings, and so do the outputs where no loop can
//! make more of a rounding than it takes. A stretch of time that is taken as what it is not, a
//! corner passed over or an event that comes late lies far outside. Such a comparison
//! looks for faults over more input than exact values can be had for; what is right is
//! asked of `tests/signal.rs` and `tests/rate.rs`.

use core::ops::RangeInclusive;

use keptone_engine::compile::CompiledPart;
use keptone_engine::configuration::{Configuration, ScalingKey};
use keptone_engine::engine::{Engine, Kind};
use keptone_engine::time::Instant;
use keptone_engine::voice::Voice;
use keptone_math::MinMax;
use keptone_model::part::Part;
use keptone_model::voice::Voice as VoiceData;

use super::roundings::{ANY_KEY, GAIN, KERNEL, OCTAVES, between_voices_at, turns};
use super::scales::{KEYS, LOUDEST};
use super::{Change, Host, near, on_circle};

/// The bounds between two engines of one input after so many host samples, whichever of
/// some patches their voices play.
pub struct Beside {
    turns: Vec<f64>,
    output: Option<f64>,
}

impl Beside {
    /// The bounds after so many host samples of a part's patches, for so many voices that
    /// play the notes of [`super::scales`].
    pub fn new(patches: &[&VoiceData], configuration: &Configuration, samples: u64, voices: usize) -> Self {
        Self::at(&KEYS, patches, configuration, samples, voices)
    }

    /// The bounds as [`Beside::new`] has them, for notes whose keys a transposition or a
    /// part takes anywhere.
    pub fn anywhere(patches: &[&VoiceData], configuration: &Configuration, samples: u64, voices: usize) -> Self {
        Self::at(&ANY_KEY, patches, configuration, samples, voices)
    }

    /// The bounds for notes whose keys after their transposition lie in a range.
    fn at(
        notes: &RangeInclusive<i16>,
        patches: &[&VoiceData],
        configuration: &Configuration,
        samples: u64,
        voices: usize,
    ) -> Self {
        let mut widest = Vec::new();
        for patch in patches {
            let turns = turns(patch, configuration, samples);
            widest.resize(turns.len().max(widest.len()), 0.0_f64);
            for (widest, turns) in widest.iter_mut().zip(turns) {
                *widest = widest.at_least(2.0 * turns);
            }
        }
        // Each slot plays any of the patches, at a volume of its note's, through the output's
        // kernel, as `between_renders` has it.
        let keys = match configuration.scaling_key {
            ScalingKey::Key => notes.clone(),
            ScalingKey::OnsetPitch | ScalingKey::Pitch => ANY_KEY,
        };
        let one = patches
            .iter()
            .map(|patch| between_voices_at(patch, configuration, samples, &keys));
        let voices = f64::from(u32::try_from(voices).expect("a few voices"));
        let output = KERNEL * LOUDEST * voices * configuration.output_gain.abs() * one.fold(0.0, f64::at_least);
        Self {
            turns: widest,
            output: (output < 1e-3).then_some(output),
        }
    }

    /// The bound of the outputs, where it tells something.
    pub const fn output(&self) -> Option<f64> {
        self.output
    }

    /// Asserts that a sample of both outputs agrees, where its bound tells something.
    #[track_caller]
    pub fn assert_outputs(&self, given: [f64; 2], label: &str) {
        if let Some(bound) = self.output {
            assert!(
                (given[0] - given[1]).abs() <= bound,
                "{label}: {given:?}, more than {bound:e} apart"
            );
        }
    }

    /// Asserts that the states from which a part's voices go on, each operator's phase,
    /// gain, pitch and envelope's stage at the sample to come, agree.
    #[track_caller]
    pub fn assert_states(&self, part: usize, engines: [&Engine; 2], label: &str) {
        for slot in 0..engines[0].configuration().voice_count {
            self.assert_slot(part, slot, engines, label);
        }
    }

    /// Asserts what [`Beside::assert_states`] does of the voice of one slot.
    #[track_caller]
    pub fn assert_slot(&self, part: usize, slot: usize, engines: [&Engine; 2], label: &str) {
        let at = Instant::of(engines[0].sample(), engines[0].configuration().division);
        {
            let contexts = engines.map(|engine| engine.context_of(part, slot).expect("a slot"));
            self.each_operator((part, slot), engines, label, |voices, k, turns| {
                let states = [0, 1].map(|n| voices[n].probe(k, at, &contexts[n]));
                let agree = matches!(states, [Some(a), Some(b)] if on_circle(a.phase, b.phase) <= turns
                    && near(a.gain, b.gain, 2.0 * GAIN / f64::EPSILON)
                    && (a.pitch - b.pitch).abs() <= OCTAVES
                    && a.stage == b.stage);
                (!agree).then(|| format!("{states:?}, {turns:e} turns"))
            });
        }
    }

    /// Asks a check of each operator of the voice of a part's slot, which must sound in
    /// both engines or in neither, with the two voices, the operator's index and the
    /// bound of its phase, and panics with what it finds amiss.
    #[track_caller]
    fn each_operator(
        &self,
        (part, slot): (usize, usize),
        engines: [&Engine; 2],
        label: &str,
        check: impl Fn([&Voice; 2], usize, f64) -> Option<String>,
    ) {
        let at = Instant::of(engines[0].sample(), engines[0].configuration().division);
        let voices = engines.map(|engine| engine.voice_at(part, slot, at).expect("a slot"));
        let voices = [&voices[0], &voices[1]];
        let sounds = voices.map(|voice| voice.note().is_some() && voice.ending().is_none());
        assert_eq!(sounds[0], sounds[1], "{label}, slot {slot}");
        if sounds[0] {
            assert_eq!(engines[0].sample(), engines[1].sample(), "{label}");
            for (k, &turns) in self.turns.iter().enumerate() {
                if let Some(amiss) = check(voices, k, turns) {
                    panic!("{label}, slot {slot}, OP{}: {amiss}", k + 1);
                }
            }
        }
    }
}

/// What an engine is given: who answers for its notes, its events, what its notes have of
/// their own and the parts that its events bring in.
#[derive(Default)]
pub struct Input<'a> {
    pub host: Host,
    pub events: &'a [(u64, Kind)],
    pub changes: &'a [Change],
    pub parts: Vec<CompiledPart>,
}

impl Input<'_> {
    /// An engine's next three quanta of it.
    fn render(&mut self, engine: &mut Engine) -> Vec<f64> {
        let given = (self.events, self.changes);
        self.host.render(engine, given, &mut self.parts, 48)
    }
}

/// Renders so many samples of two engines' inputs that make one signal from a sample on,
/// and holds the two to their bounds as they go ([`Beside`]), given the patches that their
/// voices play and how many voices sound at once at most: the outputs, and after every
/// three quanta what the voices go on from. Gives whether the outputs' bound told
/// something, and their peak.
pub fn assert_one_signal(
    engines: [&mut Engine; 2],
    inputs: [&mut Input<'_>; 2],
    (from, samples): (u64, u64),
    (patches, voices): (&[&Part], usize),
    label: &str,
) -> (bool, f64) {
    let ([engine, other], [own, others]) = (engines, inputs);
    let played: Vec<_> = patches.iter().map(|part| &part.patch.voice).collect();
    let bounds = Beside::anywhere(&played, engine.configuration(), samples, voices);
    let mut peak = 0.0_f64;
    // The first output into which nothing goes that came before.
    let whole = if from > 0 { from + 2 * engine.latency() } else { 0 };
    for start in (0..samples).step_by(48) {
        let (given, expected) = (own.render(engine), others.render(other));
        if start < from {
            continue;
        }
        let label = format!("{label}, from sample {start}");
        for (&given, &expected) in given.iter().zip(&expected).filter(|_| start >= whole) {
            bounds.assert_outputs([given, expected], &label);
            peak = peak.at_least(expected.abs());
        }
        bounds.assert_states(0, [engine, other], &label);
    }
    (bounds.output().is_some(), peak)
}
