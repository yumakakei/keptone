// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The jumps of an operator's gain inside an engine sample that a voice
//! records under a kernel (docs/MATH.md §10.9): none for a patch whose
//! amplitude modulation and envelopes do not jump inside a sample, the
//! budget's equal parts among them; each edge of the LFO's square, saws and
//! sample and hold where the amplitude modulation moves an operator's gain, at
//! the instant where the LFO's phase reaches it, its θ the voice's there, the
//! phase's increment to it taking θ there from the sample's start, and its
//! gain on either side the gain law's at the wave's value on that side, and
//! none for an operator whose sensitivity is 0; the level that an edge
//! takes where the envelope falls, its rates' key holding or moving; a rise
//! of an envelope that jumps to 1716 inside a sample; the jumps of a sample in
//! their order where both come together; and past `osc.max_pieces` the
//! boundaries of that many equal parts, the gain the same on their two sides,
//! the increment to each not reduced where the phase moves more than a turn.

use keptone_engine::compile::CompiledPatch;
use keptone_engine::configuration::Configuration;
use keptone_engine::control::{Limited, kept, lowering, modulation};
use keptone_engine::eg::JUMP;
use keptone_engine::eg::envelope::Stage;
use keptone_engine::graph::alignment::Kernel;
use keptone_engine::graph::evaluation::Jump;
use keptone_engine::level::gain;
use keptone_engine::lfo::Lfo;
use keptone_engine::pieces::Portamento;
use keptone_engine::pitch::TwelveTet;
use keptone_engine::random::Streams;
use keptone_engine::time::Instant;
use keptone_engine::voice::{Context, Note, Voice};
use keptone_model::function::Function;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::{Value as Parameter, Wave};

/// The engine's rate.
const RATE: f64 = 48_000.0;

/// u = 2⁻⁵³.
const U: f64 = f64::EPSILON / 2.0;

/// No controller.
const NONE: Limited = Limited {
    value: 0.0,
    on_scale: 0.0,
};

/// The kernel under which the voice records the jumps.
const KERNEL: Kernel = Kernel {
    order: 2,
    modulators: true,
};

/// A parameter of a scale.
fn value<const MAX: u8>(value: f64) -> Parameter<MAX> {
    Parameter::new(value).expect("a finite value")
}

/// A part of a patch under the kernel, at the host's rate without the series and
/// the discontinuities' residuals, in settings changed as given, its LFO from
/// sample 0 on.
struct Rig {
    configuration: Configuration,
    tuning: TwelveTet,
    lfo: Lfo,
    patch: CompiledPatch,
    streams: Streams,
}

impl Rig {
    fn new(changes: &[(&str, Value)], patch: &Patch) -> Self {
        let mut settings = Settings::new();
        let plain = [
            ("engine.oversampling", Value::Integer(1)),
            ("adaa.order", Value::Choice(0)),
            ("output.discontinuity_reach", Value::Integer(0)),
            ("feedback.series_beta_max", Value::Number(0.0)),
        ];
        for &(name, value) in plain.iter().chain(changes) {
            assert!(
                settings.set(settings::number_of(name).expect("a setting"), value),
                "{name}"
            );
        }
        let mut configuration = Configuration::new(&settings, RATE).expect("a configuration");
        configuration.kernel = KERNEL;
        let streams = Streams::of(configuration.lfo_seed, 0);
        let patch = CompiledPatch::new(patch, &Function::initial(), &configuration);
        let lfo = Lfo::new(Instant::at(0), patch.lfo.speed, RATE, streams.part, 0);
        Self {
            tuning: TwelveTet::new(configuration.a4_hz),
            configuration,
            lfo,
            patch,
            streams,
        }
    }

    const fn context(&self) -> Context<'_> {
        Context {
            patch: &self.patch,
            configuration: &self.configuration,
            tuning: &self.tuning,
            series: None,
            lfo: &self.lfo,
            note_shift: 0.0,
            pitch_controllers: NONE,
            amplitude_controllers: NONE,
            bias: NONE,
            bend: 0.0,
            master_tune: 0.0,
            streams: self.streams,
        }
    }

    fn voice(&self) -> Voice {
        Voice::new(
            6,
            self.configuration.max_pieces,
            0,
            self.configuration.feedback.steps(),
            2,
            Instant::at(0),
        )
        .expect("memory")
    }

    /// A voice keyed at sample 0 and run to `samples`, `each` given it after
    /// each sample's record, with the sample's start and end.
    fn run(&self, samples: u64, mut each: impl FnMut(&mut Voice, Instant, Instant)) {
        let context = self.context();
        let mut voice = self.voice();
        for n in 0..samples {
            let at = Instant::at(n);
            if n == 0 {
                voice.key_on(
                    at,
                    Note {
                        key: 64.0,
                        velocity: 100.0,
                        per_note: 0.0,
                    },
                    Portamento::Still,
                    0,
                    &context,
                );
            } else {
                voice.advance(Instant::at(n - 1), &context);
            }
            voice.record(at, &context);
            if n > 0 {
                each(&mut voice, Instant::at(n - 1), at);
            }
        }
    }
}

/// VOICE INIT, OP1 holding its level 99 once its attack is over, and OP2
/// sounding beside it, both on their own.
fn holding() -> Patch {
    let mut patch = Patch::init();
    patch.voice.algorithm = keptone_model::voice::Algorithm::new(32).expect("an algorithm");
    patch.voice.operators[1].output_level = value(80.0);
    patch
}

/// Asserts that a jump's increment Δ of operator k's phase from the start of
/// the sample from `from` to `at` takes θ from there to the jump: the phase's
/// two parts there and at the jump each within u/2 of what they hold (MATH
/// §2.5), the test's sum and difference within u(1 + |Δ|) each, so that θ at
/// the start plus Δ less θ at the jump lies within u(3 + 2|Δ|) of a whole
/// number of turns; and, where the operator's pitch holds still over the
/// sample, that Δ is not reduced, the jump's share of the sample's increment
/// to a whole turn: the two differ by the walk's roundings alone, a few u of
/// them, and their difference rounds to 0.
fn assert_step(voice: &Voice, k: usize, (from, at): (Instant, Instant), jump: &Jump, still: bool) {
    let start = voice.recorded(k, from).expect("a record").after.0;
    let reached = start + jump.step - jump.turns;
    let slack = (reached - reached.round_ties_even()).abs();
    assert!(
        slack <= U * 2.0_f64.mul_add(jump.step.abs(), 3.0),
        "operator {k}, {at:?}: {jump:?} from {start}, {} u off",
        slack / U
    );
    if still {
        let whole = voice.recorded(k, at).expect("a record").step;
        assert_eq!(
            jump.at.mul_add(-whole, jump.step).round_ties_even(),
            0.0,
            "operator {k}, {at:?}: {jump:?} of {whole}"
        );
    }
}

#[test]
fn a_patch_that_does_not_jump_inside_a_sample_records_no_jump() {
    // VOICE INIT, a patch whose LFO moves the amplitude of no operator, AMD 99
    // at sensitivity 0, and one whose square LFO far beyond its scale has more
    // edges a sample than `osc.max_pieces`, 4, at sensitivity 3 and AMD 0,
    // where the budget's equal parts would split a sample that does not jump:
    // the attack jumps at the key-on's instant, not inside a sample.
    let mut quiet = holding();
    quiet.voice.lfo.amplitude_depth = value(99.0);
    quiet.voice.lfo.speed = value(99.0);
    quiet.voice.lfo.wave = Wave::Square;
    let mut still = holding();
    still.voice.lfo.speed = value(5000.0);
    still.voice.lfo.wave = Wave::Square;
    still.voice.operators[0].amplitude_sensitivity = value(3.0);
    let budget = [("osc.max_pieces", Value::Integer(4))];
    for (patch, changes) in [(Patch::init(), &[][..]), (quiet, &[][..]), (still, &budget[..])] {
        let rig = Rig::new(changes, &patch);
        rig.run(4000, |voice, _, at| {
            for k in 0..6 {
                assert_eq!(voice.jumps(k, at), Some(&[][..]), "operator {k}, {at:?}");
            }
        });
    }
}

#[test]
fn the_amplitude_modulation_s_edges_are_jumps() {
    // OP1's sensitivity 3 and AMD 99, OP2's sensitivity 0: each edge of the
    // wave inside a sample is a jump of OP1's gain, at the instant where the
    // LFO's phase reaches it, (k·w − φ)/s, w half a turn for the square and a
    // turn for the others; θ there the voice's; and its gain on either side the
    // gain law's at OP1's level, which holds, and the wave on that side: the
    // square's and the sample and hold's on the samples' instants either side,
    // a saw's ends, the saws' own rounding there moving it by an ulp of ℓ at
    // most. OP2 records none.
    for wave in [Wave::Square, Wave::SawDown, Wave::SawUp, Wave::SampleAndHold] {
        let mut patch = holding();
        patch.voice.lfo.amplitude_depth = value(99.0);
        patch.voice.lfo.speed = value(99.0);
        patch.voice.lfo.wave = wave;
        patch.voice.lfo.sync = false;
        patch.voice.operators[0].amplitude_sensitivity = value(3.0);
        let rig = Rig::new(&[], &patch);
        let context = rig.context();
        let compiled = &rig.patch;
        let depth = modulation(compiled.lfo.amplitude_depth, 1.0, NONE);
        let sensitivity = compiled.operators[0].amplitude_sensitivity;
        let law = |level: f64, wave: f64| {
            gain(level - lowering(rig.configuration.am_max_steps, sensitivity, kept(NONE, depth, wave)))
        };
        let width = if wave == Wave::Square { 0.5 } else { 1.0 };
        let step = rig.lfo.step();
        let mut seen = 0;
        rig.run(6000, |voice, from, at| {
            assert_eq!(voice.jumps(1, at), Some(&[][..]), "OP2, {at:?}");
            let jumps = voice.jumps(0, at).expect("a record").to_vec();
            if at.sample() < 10 {
                // The attack.
                return;
            }
            let turns = rig.lfo.turns(from);
            let mut cell = (turns / width).floor() + 1.0;
            let mut edges = Vec::new();
            loop {
                let samples = (cell * width - turns) / step;
                if samples >= 1.0 {
                    break;
                }
                edges.push(samples);
                cell += 1.0;
            }
            assert_eq!(jumps.len(), edges.len(), "{wave:?}, {at:?}: {jumps:?}");
            let level = voice.probe(0, from, &context).expect("a probe").level.expect("a level");
            for (jump, &samples) in jumps.iter().zip(&edges) {
                assert_eq!(jump.at.to_bits(), samples.to_bits(), "{wave:?}, {at:?}");
                let mut within = [(0.0, 0.0); 6];
                voice.within(samples, &mut within, &context);
                assert_eq!(jump.turns.to_bits(), within[0].0.to_bits(), "{wave:?}, {at:?}");
                assert_step(voice, 0, (from, at), jump, true);
                let (before, after) = match wave {
                    Wave::SawDown => (-1.0, 1.0),
                    Wave::SawUp => (1.0, -1.0),
                    _ => (rig.lfo.wave(from, wave), rig.lfo.wave(at, wave)),
                };
                for (got, wanted) in [(jump.before, law(level, before)), (jump.after, law(level, after))] {
                    let exact = !matches!(wave, Wave::SawDown | Wave::SawUp);
                    let close = (got - wanted).abs() <= 1e-12 * wanted.abs();
                    assert!(
                        if exact {
                            got.to_bits() == wanted.to_bits()
                        } else {
                            close
                        },
                        "{wave:?}, {at:?}: {got} against {wanted}"
                    );
                }
                assert_ne!(jump.before.to_bits(), jump.after.to_bits());
                seen += 1;
            }
        });
        assert!(seen >= 4, "{wave:?}: {seen} edges");
    }
}

#[test]
fn a_bias_that_leaves_the_tremolo_no_room_jumps_with_the_wave() {
    // AMD 0 and no controller of the amplitude, and an EG bias above 255/256, as a
    // controller below its rest makes it: the square's edges move the gain (§7.2).
    let mut patch = holding();
    patch.voice.operators[0].amplitude_sensitivity = value(3.0);
    patch.voice.lfo.speed = value(400.0);
    patch.voice.lfo.wave = Wave::Square;
    let edges = |tilt: f64| {
        let rig = Rig::new(&[], &patch);
        let mut context = rig.context();
        context.bias = Limited {
            value: tilt,
            on_scale: tilt,
        };
        let mut voice = rig.voice();
        let note = Note {
            key: 64.0,
            velocity: 100.0,
            per_note: 0.0,
        };
        voice.key_on(Instant::at(0), note, Portamento::Still, 0, &context);
        voice.record(Instant::at(0), &context);
        let mut jumps = 0;
        for n in 1..2000 {
            let at = Instant::at(n);
            voice.advance(Instant::at(n - 1), &context);
            voice.record(at, &context);
            jumps += voice
                .jumps(0, at)
                .map_or(0, |jumps| jumps.iter().filter(|jump| jump.at > 0.0).count());
        }
        jumps
    };
    assert_eq!(edges(0.5), 0);
    assert!(edges(1.2) > 4, "{} edges", edges(1.2));
}

#[test]
fn an_envelope_s_rise_inside_a_sample_jumps() {
    // OP1 falls to L2 = 20, below 1716, and rises again toward L3 = 99: where
    // segment 1 ends inside a sample, its gain jumps from the level at L2's to
    // 1716's (MATH §4.3), the gain law's there, no amplitude modulation and
    // no switch moving it; at R2 70 and R3 60, and at R3 150, beyond its
    // scale, where segment 2 rises and ends into the hold, its wait over, in
    // the sample where it starts, after the jump.
    for (rates, held) in [([99.0, 70.0, 60.0, 50.0], false), ([99.0, 70.0, 150.0, 50.0], true)] {
        rises(rates, held);
    }
}

/// [`an_envelope_s_rise_inside_a_sample_jumps`] at its rates, `held` where
/// segment 2 ends into the hold in the sample of the jump.
fn rises(rates: [f64; 4], held: bool) {
    let mut patch = holding();
    let operator = &mut patch.voice.operators[0];
    operator.envelope.rates = rates.map(value);
    operator.envelope.levels = [value(99.0), value(20.0), value(99.0), value(0.0)];
    let rig = Rig::new(&[], &patch);
    let context = rig.context();
    let mut found = 0;
    let mut stage = None;
    rig.run(20_000, |voice, from, at| {
        let now = voice.stage(0);
        let jumps = voice.jumps(0, at).expect("a record").to_vec();
        if stage == Some(Stage::Segment(1)) && now != stage {
            let after = if held { Stage::Held } else { Stage::Segment(2) };
            assert_eq!(now, Some(after), "{rates:?}, {at:?}");
            assert_eq!(jumps.len(), 1, "{at:?}: {jumps:?}");
            let jump = jumps[0];
            assert!(jump.at > 0.0 && jump.at < 1.0, "{jump:?}");
            let mut within = [(0.0, 0.0); 6];
            voice.within(jump.at, &mut within, &context);
            assert_eq!(jump.turns.to_bits(), within[0].0.to_bits());
            assert_step(voice, 0, (from, at), &jump, true);
            assert_eq!(jump.after.to_bits(), gain(JUMP).to_bits());
            assert!(jump.before < jump.after, "{jump:?}");
            found += 1;
        } else {
            assert_eq!(jumps, [], "{at:?}");
        }
        stage = now;
    });
    assert_eq!(found, 1, "{rates:?}: the rise");
}

#[test]
fn an_edge_takes_the_level_where_it_lies() {
    // OP1 falls from 99 to L2 = 50 at R2 25, under a square LFO at AMD 99 and
    // its sensitivity 3: an edge inside a sample where it falls takes the level
    // at the edge into the gain law on either side of it, the voice's own gain
    // at the edge's instant being the one on one side or the other, as the
    // phase there rounds; where its rates' key holds, the level linear in
    // time, the line between the levels at the sample's ends, within 10⁻⁹ of
    // the gain relatively; and where the pitch envelope moves the key at RS 7,
    // so that its envelope is driven over each sample (MATH §4.7).
    for moving in [false, true] {
        let mut patch = holding();
        patch.voice.lfo.amplitude_depth = value(99.0);
        patch.voice.lfo.speed = value(99.0);
        patch.voice.lfo.wave = Wave::Square;
        patch.voice.lfo.sync = false;
        if moving {
            patch.voice.pitch_envelope.rates = [value(30.0); 4];
            patch.voice.pitch_envelope.levels = [value(60.0), value(40.0), value(60.0), value(50.0)];
        }
        let operator = &mut patch.voice.operators[0];
        operator.amplitude_sensitivity = value(3.0);
        operator.rate_scaling = value(7.0);
        operator.envelope.rates = [value(99.0), value(25.0), value(99.0), value(50.0)];
        operator.envelope.levels = [value(99.0), value(50.0), value(50.0), value(0.0)];
        falls(&patch, moving);
    }
}

/// [`an_edge_takes_the_level_where_it_lies`] for a patch, its rates' key
/// moving or not.
fn falls(patch: &Patch, moving: bool) {
    let rig = Rig::new(&[], patch);
    let context = rig.context();
    let compiled = &rig.patch;
    let depth = modulation(compiled.lfo.amplitude_depth, 1.0, NONE);
    let sensitivity = compiled.operators[0].amplitude_sensitivity;
    let law = |level: f64, wave: f64| {
        gain(level - lowering(rig.configuration.am_max_steps, sensitivity, kept(NONE, depth, wave)))
    };
    let mut falling = 0;
    rig.run(40_000, |voice, from, at| {
        let jumps = voice.jumps(0, at).expect("a record").to_vec();
        let level = |instant| {
            voice
                .probe(0, instant, &context)
                .expect("a probe")
                .level
                .expect("a level")
        };
        // The levels at the sample's ends, from the closed form where the key
        // holds; a driven sample leaves its envelope's law from its end on.
        let (start, end) = (level(from), level(at));
        if voice.stage(0) != Some(Stage::Segment(1)) || (!moving && start <= end) || at.sample() < 10 {
            return;
        }
        for jump in &jumps {
            let mut within = [(0.0, 0.0); 6];
            voice.within(jump.at, &mut within, &context);
            let sides = [jump.before.to_bits(), jump.after.to_bits()];
            assert!(
                sides.contains(&within[0].1.to_bits()),
                "{at:?}: {} against {jump:?}",
                within[0].1
            );
            assert_step(voice, 0, (from, at), jump, !moving);
            if !moving {
                let there = (end - start).mul_add(jump.at, start);
                let waves = [rig.lfo.wave(from, Wave::Square), rig.lfo.wave(at, Wave::Square)];
                for (got, wanted) in [(jump.before, law(there, waves[0])), (jump.after, law(there, waves[1]))] {
                    assert!(
                        (got - wanted).abs() <= 1e-9 * wanted.abs(),
                        "{at:?}: {got} against {wanted}"
                    );
                }
            }
            falling += 1;
        }
    });
    println!("{falling} edges where the level falls, the key moving: {moving}");
    assert!(falling >= 4, "{falling} edges where the level falls");
}

#[test]
fn past_the_budget_a_sample_takes_equal_parts() {
    // osc.max_pieces 4 and a square LFO far beyond its scale, many edges a
    // sample: every operator's sample takes the boundaries of four equal
    // parts, θ and the gain there the voice's, the gain the same on the two
    // sides (MATH §10.9), and the phase's increment to each the share of the
    // sample's, OP3's not reduced, which moves 1.37 turns a sample.
    let mut patch = holding();
    patch.voice.lfo.amplitude_depth = value(99.0);
    patch.voice.lfo.speed = value(5000.0);
    patch.voice.lfo.wave = Wave::Square;
    patch.voice.operators[0].amplitude_sensitivity = value(3.0);
    // OP3 beyond its scale, more than a turn a sample.
    patch.voice.operators[2].coarse = value(200.0);
    let rig = Rig::new(&[("osc.max_pieces", Value::Integer(4))], &patch);
    assert!(rig.lfo.step() / 0.5 >= 4.0, "edges a sample: {}", rig.lfo.step() / 0.5);
    let context = rig.context();
    rig.run(200, |voice, from, at| {
        for k in 0..6 {
            let jumps = voice.jumps(k, at).expect("a record").to_vec();
            assert_eq!(jumps.len(), 3, "operator {k}, {at:?}");
            for (index, jump) in jumps.iter().enumerate() {
                let samples = f64::from(u32::try_from(index + 1).expect("a few")) / 4.0;
                assert_eq!(jump.at.to_bits(), samples.to_bits());
                let mut within = [(0.0, 0.0); 6];
                voice.within(samples, &mut within, &context);
                assert_eq!(jump.turns.to_bits(), within[k].0.to_bits(), "operator {k}");
                assert_step(voice, k, (from, at), jump, true);
                assert_eq!(jump.before.to_bits(), within[k].1.to_bits(), "operator {k}");
                assert_eq!(jump.after.to_bits(), jump.before.to_bits());
            }
        }
    });
}

#[test]
fn a_sample_s_jumps_come_in_their_order() {
    // A square LFO near an edge a sample, at a few speeds, and an envelope's
    // rise inside a sample: each sample's jumps ascending, those at the LFO's
    // edges among them, and where the rise comes in a sample with edges, its
    // jump the one at none of them, in its place among theirs, before one of
    // them at one speed at least.
    let mut ahead = 0;
    for speed in [2000.0, 2200.0, 2400.0, 2600.0, 2800.0] {
        let mut patch = holding();
        patch.voice.lfo.amplitude_depth = value(99.0);
        patch.voice.lfo.speed = value(speed);
        patch.voice.lfo.wave = Wave::Square;
        patch.voice.lfo.sync = false;
        let operator = &mut patch.voice.operators[0];
        operator.amplitude_sensitivity = value(3.0);
        operator.envelope.rates = [value(99.0), value(70.0), value(60.0), value(50.0)];
        operator.envelope.levels = [value(99.0), value(20.0), value(99.0), value(0.0)];
        let rig = Rig::new(&[], &patch);
        let step = rig.lfo.step();
        assert!((1.0..8.0).contains(&(step / 0.5)), "edges a sample: {}", step / 0.5);
        let (mut stage, mut rises) = (None, 0);
        rig.run(20_000, |voice, from, at| {
            let jumps = voice.jumps(0, at).expect("a record");
            assert!(
                jumps.windows(2).all(|pair| pair[0].at < pair[1].at),
                "{at:?}: {jumps:?}"
            );
            let turns = rig.lfo.turns(from);
            let mut cell = (turns / 0.5).floor() + 1.0;
            let mut edges = Vec::new();
            while (cell * 0.5 - turns) / step < 1.0 {
                edges.push((cell * 0.5 - turns) / step);
                cell += 1.0;
            }
            let at_edge = |at: f64| edges.iter().any(|edge: &f64| edge.to_bits() == at.to_bits());
            let others: Vec<usize> = (0..jumps.len()).filter(|&index| !at_edge(jumps[index].at)).collect();
            let now = voice.stage(0);
            if stage == Some(Stage::Segment(1)) && now == Some(Stage::Segment(2)) {
                assert_eq!(others.len(), 1, "{at:?}: {jumps:?}");
                rises += 1;
                ahead += usize::from(others[0] + 1 < jumps.len());
            } else {
                assert_eq!(others, [], "{at:?}: {jumps:?}");
            }
            assert_eq!(jumps.len(), edges.len() + others.len(), "{at:?}: {jumps:?}");
            stage = now;
        });
        assert_eq!(rises, 1, "speed {speed}: the rise");
    }
    println!("the rise before an edge of its sample at {ahead} of the speeds");
    assert!(ahead >= 1, "the rise never before an edge");
}
