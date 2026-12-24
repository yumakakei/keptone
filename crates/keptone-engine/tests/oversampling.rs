// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The engine at M = 2ᵐ (docs/MATH.md §10.5, §11, §13.4, §14): its output
//! the one that the engine at M = 1 gives at the engine's rate, delayed by
//! sₒᵤₜ and taken through the decimators; the output's latency
//! at the defaults; under `fir` its output aligned with the input by it, as
//! the engine at the host's rate gives it, within the decimators' passband
//! ripple; its design's response the one by which a cosine reaches the
//! output's frames; its renders the same whatever the blocks; its parts'
//! filters set to 0 once they have been silent long enough, under `iir` at
//! their count of idle samples exactly; the engine not quiet while a voice's
//! record that its evaluation has yet to take sounds; and its drawn renders
//! finite.

mod common;

use common::roundings::{assert_renders, between_renders, between_voices, differ};
use common::{Random, drawn_events, drawn_part, drawn_settings};
use keptone_engine::compile::CompiledPart;
use keptone_engine::configuration::Configuration;
use keptone_engine::engine::{Engine, Event, Key, Kind, Notes};
use keptone_engine::graph::alignment::Kernel;
use keptone_engine::resample::Design;
use keptone_engine::voice::Voice;
use keptone_math::{MinMax, cos2pi, halfband, kaiser, sin2pi, sinc};
use keptone_model::part::Part;
use keptone_model::settings::{self, Settings, Value};
use keptone_model::voice::Parameter;

/// Settings that the engine takes, at M = 1 and the decimators' defaults,
/// changed as given.
fn settings(changes: &[(&str, Value)]) -> Settings {
    let mut settings = Settings::new();
    for &(name, value) in [
        ("adaa.order", Value::Choice(0)),
        ("output.discontinuity_reach", Value::Integer(0)),
        ("feedback.series_beta_max", Value::Number(0.0)),
        ("engine.oversampling", Value::Integer(1)),
    ]
    .iter()
    .chain(changes)
    {
        assert!(
            settings.set(settings::number_of(name).expect("a setting"), value),
            "{name}"
        );
    }
    settings
}

/// A note's start or its release on channel 0.
fn note(key: u8, on: bool) -> Kind {
    let key = Key::new(key).expect("a key");
    if on {
        Kind::NoteOn {
            channel: 0,
            key,
            velocity: 100.0,
            id: None,
        }
    } else {
        Kind::NoteOff {
            notes: Notes::on(0, key),
        }
    }
}

/// The first channel of an engine's render of events at host samples, in
/// blocks of the lengths given in turn, the last repeated.
fn render(engine: &mut Engine, events: &[(u64, Kind)], samples: u64, blocks: &[u64]) -> Vec<f64> {
    let (mut out, mut done, mut block) = (Vec::new(), 0, 0);
    while done < samples {
        let length = blocks[block.min(blocks.len() - 1)].min(samples - done);
        block += 1;
        let within: Vec<Event> = events
            .iter()
            .filter(|(at, _)| (done..done + length).contains(at))
            .map(|&(at, kind)| Event {
                offset: u32::try_from(at - done).expect("a short block"),
                kind,
            })
            .collect();
        let size = usize::try_from(length).expect("a short block");
        let (mut left, mut right) = (vec![0.0; size], vec![0.0; size]);
        engine.render(&within, &mut [], &mut [&mut left, &mut right]);
        assert_eq!(left, right);
        out.extend(left);
        done += length;
    }
    out
}

/// The configuration of settings at a host rate under ADAA-2, its kernel set
/// after `Configuration::new`, which refuses it until the engine computes it
/// (DESIGN §16).
fn tented(changes: &[(&str, Value)], host: f64) -> Configuration {
    let mut configuration = Configuration::new(&settings(changes), host).expect("a configuration");
    configuration.kernel = Kernel {
        order: 2,
        modulators: true,
    };
    configuration
}

/// A part playing VOICE INIT with every operator heard through algorithm 5,
/// feedback on OP6 and the LFO moving the pitch, so that the voice's output
/// holds more than one partial and moves.
fn played() -> Part {
    let mut part = Part::initial(true);
    let voice = &mut part.patch.voice;
    let mut set =
        |number: u8, value: f64| assert!(voice.set_value(Parameter::new(number).expect("a parameter"), value));
    set(134, 4.0);
    set(135, 6.0);
    for operator in 0..6 {
        set(operator * 21 + 16, 80.0);
    }
    set(137, 70.0);
    set(139, 30.0);
    part
}

/// The engine at M under a filter, at a host rate, against the engine at M = 1
/// at the engine's rate: the latter's output, delayed by sₒᵤₜ and taken
/// through a part's decimators of the former's design, is the former's.
#[test]
fn the_engine_at_m_runs_as_at_its_rate_through_its_decimators() {
    for (host, factor, filter) in [
        (48_000.0, 2_u64, 0_u8),
        (48_000.0, 2, 1),
        (44_100.0, 4, 0),
        (44_100.0, 4, 1),
        (96_000.0, 2, 1),
        (8_000.0, 8, 0),
    ] {
        let label = format!("{host} Hz, M = {factor}, filter {filter}");
        let changes = [("output.gain", Value::Number(1.0))];
        let oversampled = [
            ("engine.oversampling", Value::Integer(factor)),
            ("resample.filter", Value::Choice(filter)),
            ("output.gain", Value::Number(1.0)),
        ];
        let parts = [played()];
        let mut engine = Engine::new(&settings(&oversampled), host, &parts).expect("an engine");
        let rate = host * f64::from(u32::try_from(factor).expect("a factor"));
        let mut plain = Engine::new(&settings(&changes), rate, &parts).expect("an engine");
        let design = Design::new(engine.configuration()).expect("a design");
        let events = [
            (0, note(60, true)),
            (37, note(67, true)),
            (900, note(60, false)),
            (1500, note(67, false)),
        ];
        let scaled: Vec<(u64, Kind)> = events.iter().map(|&(at, kind)| (at * factor, kind)).collect();
        let samples = 4000;
        let given = render(&mut engine, &events, samples, &[samples]);
        let fast = render(&mut plain, &scaled, samples * factor, &[samples * factor]);
        let mut decimators = design.decimators().expect("decimators");
        let delay = usize::try_from(design.delay()).expect("a delay");
        let delayed = core::iter::repeat_n(0.0, delay).chain(fast.iter().copied());
        let expected: Vec<f64> = delayed.filter_map(|x| decimators.push(x)).take(given.len()).collect();
        assert_eq!(expected.len(), given.len(), "{label}");
        // Two notes at once.
        let bound = 2.0 * between_renders(&parts, engine.configuration(), samples);
        assert_renders(&given, &expected, bound, &label);
        assert!(given.iter().any(|&x| x.abs() > 0.01), "{label}: heard");
    }
}

/// The engine under ADAA-2 with its equaliser on, against the engine at M = 1
/// at the engine's rate under ADAA-2 with none: the latter's output, delayed
/// by the difference of their sₒᵤₜ and taken through a part's equaliser and
/// decimators of the former's design, is the former's (MATH
/// §10.7, §14), at M = 1 too, where the equaliser alone takes the sum.
#[test]
fn the_engine_takes_each_part_s_sum_through_its_equaliser_before_its_decimators() {
    for (host, factor, filter) in [
        (48_000.0, 1_u64, 0_u8),
        (44_100.0, 1, 0),
        (48_000.0, 2, 0),
        (48_000.0, 2, 1),
        (44_100.0, 4, 0),
        (96_000.0, 2, 1),
    ] {
        let label = format!("{host} Hz, M = {factor}, filter {filter}");
        let parts = [played()];
        let changes = [
            ("engine.oversampling", Value::Integer(factor)),
            ("resample.filter", Value::Choice(filter)),
            ("output.gain", Value::Number(1.0)),
            ("adaa.droop_eq", Value::Choice(1)),
        ];
        let mut engine = Engine::prepared(tented(&changes, host), &parts).expect("an engine");
        let rate = host * f64::from(u32::try_from(factor).expect("a factor"));
        let plain_changes = [("output.gain", Value::Number(1.0)), ("adaa.droop_eq", Value::Choice(2))];
        let mut plain = Engine::prepared(tented(&plain_changes, rate), &parts).expect("an engine");
        let design = engine.design().clone();
        assert!(design.equalisation().is_some(), "{label}");
        assert!(plain.design().equalisation().is_none(), "{label}");
        let events = [
            (0, note(60, true)),
            (37, note(67, true)),
            (900, note(60, false)),
            (1500, note(67, false)),
        ];
        let scaled: Vec<(u64, Kind)> = events.iter().map(|&(at, kind)| (at * factor, kind)).collect();
        let samples = 4000;
        let given = render(&mut engine, &events, samples, &[samples]);
        let fast = render(&mut plain, &scaled, samples * factor, &[samples * factor]);
        let mut equaliser = design.equaliser().expect("an equaliser");
        let mut decimators = design.decimators().expect("decimators");
        let delay = usize::try_from(design.delay() - plain.design().delay()).expect("a delay");
        let delayed = core::iter::repeat_n(0.0, delay).chain(fast.iter().copied());
        let expected: Vec<f64> = delayed
            .filter_map(|x| decimators.push(equaliser.push(x)))
            .take(given.len())
            .collect();
        assert_eq!(expected.len(), given.len(), "{label}");
        // Two notes at once.
        let bound = 2.0 * between_renders(&parts, engine.configuration(), samples);
        assert_renders(&given, &expected, bound, &label);
        assert!(given.iter().any(|&x| x.abs() > 0.01), "{label}: heard");
    }
}

/// Nₗₐₜ at the defaults: under `iir` the decimators' group delay at 0 Hz
/// rounded to a whole host sample, 3, 3, 2 and 1 at M = 2 from 44.1, 48, 96
/// and 192 kHz; under `fir` the whole number above their delay, 51, 31, 10
/// and 8; at M = 4 as their designs give it; and 0 at M = 1.
#[test]
fn the_decimators_flush_below_engine_flush_below() {
    // At `engine.flush_below` binary64's largest every state of the decimators
    // is set to 0 after each of their samples, so that the render is another
    // than the default's; at the default the same render as at 2⁻⁵⁰⁰ given
    // (MATH §13.4).
    for filter in [0_u8, 1] {
        let render_at = |below: Option<f64>| {
            let mut changes = vec![
                ("engine.oversampling", Value::Integer(2)),
                ("resample.filter", Value::Choice(filter)),
            ];
            if let Some(below) = below {
                changes.push(("engine.flush_below", Value::Number(below)));
            }
            let mut engine = Engine::new(&settings(&changes), 48_000.0, &[played()]).expect("an engine");
            render(
                &mut engine,
                &[(0, note(60, true)), (2000, note(60, false))],
                4000,
                &[4000],
            )
        };
        let default = render_at(None);
        let given = render_at(Some(f64::from_bits((1023 - 500) << 52)));
        let largest = render_at(Some(f64::MAX));
        let configuration = Configuration::new(&settings(&[]), 48_000.0).expect("a configuration");
        let bound = between_renders(&[played()], &configuration, 4000);
        assert_renders(&given, &default, bound, &format!("filter {filter}"));
        assert!(largest.iter().all(|value| value.is_finite()), "filter {filter}");
        assert!(differ(&default, &largest, 1000.0 * bound), "filter {filter}");
    }
}

#[test]
fn the_latency_is_the_decimators_delay_and_the_reach() {
    let rates = [44_100.0, 48_000.0, 96_000.0, 192_000.0];
    // At the defaults, whose reach of 16 engine samples is 8 host samples: added to
    // the elliptic stages' whole delay, and taken with the windowed stages' before
    // both are rounded up.
    for (host, latencies) in rates.into_iter().zip([[11, 59], [11, 39], [10, 18], [9, 16]]) {
        for (filter, latency) in (0..).zip(latencies) {
            let mut defaults = Settings::new();
            let number = settings::number_of("resample.filter").expect("a setting");
            assert!(defaults.set(number, Value::Choice(filter)));
            let engine = Engine::new(&defaults, host, &[]).expect("an engine");
            assert_eq!(engine.latency(), latency, "{host} Hz, filter {filter}, R = 16");
        }
    }
    for (host, (elliptic, windowed)) in rates.into_iter().zip([(3, 51), (3, 31), (2, 10), (1, 8)]) {
        for (filter, expected) in [(0, elliptic), (1, windowed)] {
            let changes = [
                ("engine.oversampling", Value::Integer(2)),
                ("resample.filter", Value::Choice(filter)),
            ];
            let engine = Engine::new(&settings(&changes), host, &[]).expect("an engine");
            assert_eq!(engine.latency(), expected, "{host} Hz, filter {filter}");
        }
        let passband = 20_000.0_f64.at_most(0.45 * host);
        let elliptic = halfband::cascade(host, 2, passband, 150.0).expect("a design");
        let windowed = kaiser::cascade(host, 2, passband, 150.0).expect("a design");
        for (filter, delay) in [(0, elliptic.whole_delay()), (1, windowed.delay.ceil())] {
            let changes = [
                ("engine.oversampling", Value::Integer(4)),
                ("resample.filter", Value::Choice(filter)),
            ];
            let engine = Engine::new(&settings(&changes), host, &[]).expect("an engine");
            let latency = u32::try_from(engine.latency()).expect("a latency");
            assert_eq!(
                f64::from(latency).to_bits(),
                delay.to_bits(),
                "{host} Hz, M = 4, filter {filter}"
            );
        }
        let engine = Engine::new(&settings(&[]), host, &[]).expect("an engine");
        assert_eq!(engine.latency(), 0);
        let reaching = settings(&[("output.discontinuity_reach", Value::Integer(16))]);
        let engine = Engine::new(&reaching, host, &[]).expect("an engine");
        assert_eq!(engine.latency(), 16, "{host} Hz, M = 1");
    }
}

/// Under `fir`, at M = 2 from 48 kHz, the output delayed by Nₗₐₜ is the input
/// that the engine at the host's rate gives: VOICE INIT's note at 440 Hz,
/// once its attack is over, within the decimator's passband ripple there, the
/// same as its stopband's, at most 10⁻⁷·⁵ relatively at 152 dB, and the
/// voice's own rounding at the two rates, near 10⁻¹⁴: 10⁻⁷ is far below the
/// 0.029 by which a host sample's misalignment would move a sine of 440 Hz
/// at an amplitude of 0.5.
#[test]
fn the_windowed_output_is_aligned_by_the_latency() {
    let host = 48_000.0;
    let changes = [
        ("engine.oversampling", Value::Integer(2)),
        ("resample.filter", Value::Choice(1)),
    ];
    let parts = [Part::initial(true)];
    let mut engine = Engine::new(&settings(&changes), host, &parts).expect("an engine");
    let mut plain = Engine::new(&settings(&[]), host, &parts).expect("an engine");
    let events = [(0, note(69, true))];
    let given = render(&mut engine, &events, 9600, &[512]);
    let expected = render(&mut plain, &events, 9600, &[512]);
    let latency = usize::try_from(engine.latency()).expect("a latency");
    assert_eq!(latency, 31);
    let mut worst = 0.0_f64;
    for k in 2400..9000 {
        worst = worst.at_least((given[k + latency] - expected[k]).abs());
    }
    assert!(worst < 1e-7, "{worst:e}");
    assert!(expected[2400..9000].iter().any(|&x| x.abs() > 0.4));
    println!("the output delayed by its latency within {worst:.2e} of the input's");
}

/// A whole number below 2³² as binary64.
fn real(n: u64) -> f64 {
    f64::from(u32::try_from(n).expect("below 2³²"))
}

/// A design's response is the one by which a part's equaliser and decimators
/// take a cosine to the output's frames, the output's latency left out and
/// the kernels' droop sincʳ(t/M) divided out (MATH §16.1): a cosine of t
/// cycles a host sample at the engine's rate, delayed by sₒᵤₜ and taken
/// through the equaliser and the decimators of the design, gives at host
/// sample Nₗₐₜ + k, from k = 4096 on, where the elliptic stages' transients
/// have fallen below 10⁻⁷⁰ of the input and the equaliser's taps are long
/// past, Re(H e^(2πitk)), H the design's response over sincʳ(t/M), under
/// `iir` and `fir`, with no kernel and under ADAA-2, whose equaliser `auto`
/// takes, in the passband and beyond it. The tolerance, 10⁻⁹, lies far above
/// the rounding of the running stages, of the phases and of the responses,
/// below 10⁻¹² here, and far below what the response would change with its
/// delay left out, taken unrounded under `iir` or turned the other way, 10⁻³
/// and more at 1 kHz and at 0.8 of the passband, or with the equaliser's left
/// out, 10⁻² and more at 0.8 of the passband.
#[test]
fn the_response_of_a_design_is_the_one_its_frames_take() {
    for (host, factor, filter, order) in [
        (48_000.0, 2_u64, 0_u8, 0_u8),
        (48_000.0, 2, 1, 0),
        (44_100.0, 4, 0, 0),
        (44_100.0, 4, 1, 0),
        (96_000.0, 2, 1, 0),
        (8_000.0, 8, 0, 0),
        (48_000.0, 2, 0, 2),
        (48_000.0, 2, 1, 2),
        (44_100.0, 4, 0, 2),
        (96_000.0, 2, 1, 2),
        (44_100.0, 1, 0, 2),
    ] {
        let changes = [
            ("engine.oversampling", Value::Integer(factor)),
            ("resample.filter", Value::Choice(filter)),
        ];
        let configuration = if order == 0 {
            Configuration::new(&settings(&changes), host).expect("a configuration")
        } else {
            tented(&changes, host)
        };
        let design = Design::new(&configuration).expect("a design");
        assert_eq!(design.equalisation().is_some(), order > 0);
        let (latency, delay) = (design.latency(), design.delay());
        let passband = configuration.passband_hz;
        for frequency in [1000.0, 0.8 * passband, 0.75 * host] {
            let turns = frequency / host;
            let step = turns / real(factor);
            let droop = (0..order).fold(1.0, |product, _| product * sinc(step));
            let response = design.response(turns);
            let response = (response.0 / droop, response.1 / droop);
            let mut equaliser = design.equaliser().expect("an equaliser");
            let mut decimators = design.decimators().expect("decimators");
            let (mut worst, mut outputs) = (0.0_f64, 0);
            for n in 0..(6144 * factor + delay) {
                let x = if n < delay { 0.0 } else { cos2pi(step * real(n - delay)) };
                let Some(y) = decimators.push(equaliser.push(x)) else {
                    continue;
                };
                if outputs >= latency + 4096 {
                    let at = turns * real(outputs - latency);
                    let expected = response.0.mul_add(cos2pi(at), -(response.1 * sin2pi(at)));
                    worst = worst.at_least((y - expected).abs());
                }
                outputs += 1;
            }
            assert!(
                worst < 1e-9,
                "{host} Hz, M = {factor}, filter {filter}, order {order}, {frequency} Hz: {worst:e}"
            );
        }
    }
}

/// A design's response bound (MATH §11.2): at the kernels' order 0, the
/// cascade's bound at t through the rotation by the delay, as the test forms it
/// from the cascade that keptone-math designs for the configuration, within 8u
/// of itself; 0 with no stage, where the response is 1 exactly; and +∞ under a
/// kernel, whose droop and equaliser no bound here takes.
#[test]
fn a_design_s_response_bound_is_its_cascade_s_through_the_delay() {
    let u = f64::EPSILON / 2.0;
    let (rotation, product, margin) = (4.61 * u, 2.01 * u, f64::from_bits((1023 - 40) << 52));
    for (host, factor, filter) in [
        (48_000.0, 2_u64, 0_u8),
        (48_000.0, 2, 1),
        (44_100.0, 4, 0),
        (44_100.0, 4, 1),
        (96_000.0, 8, 1),
        (192_000.0, 2, 0),
    ] {
        let changes = [
            ("engine.oversampling", Value::Integer(factor)),
            ("resample.filter", Value::Choice(filter)),
        ];
        let configuration = Configuration::new(&settings(&changes), host).expect("a configuration");
        let design = Design::new(&configuration).expect("a design");
        let (stages, passband, stopband) = (
            configuration.stages,
            configuration.passband_hz,
            configuration.stopband_db,
        );
        for frequency in [0.0, 1000.0, 0.8 * passband, 0.75 * host] {
            let turns = frequency / host;
            let (h, bound) = if filter == 0 {
                let cascade = halfband::cascade(host, stages, passband, stopband).expect("a cascade");
                (cascade.response(turns), cascade.bound(turns))
            } else {
                let cascade = kaiser::cascade(host, stages, passband, stopband).expect("a cascade");
                (cascade.response(turns), cascade.bound(turns))
            };
            let size = h.0.abs() + h.1.abs();
            let total = bound * (1.0 + rotation) + (size + bound) * rotation + product * size * (1.0 + rotation);
            let expected = total * (1.0 + margin);
            let got = design.response_bound(turns);
            assert!(
                bound > 0.0 && (got - expected).abs() <= 8.0 * u * expected,
                "{host} Hz, M = {factor}, filter {filter}, {frequency} Hz: {got:e} against {expected:e}"
            );
        }
    }
    let alone = Configuration::new(&settings(&[("engine.oversampling", Value::Integer(1))]), 48_000.0)
        .expect("a configuration");
    assert_eq!(
        Design::new(&alone).expect("a design").response_bound(0.1).to_bits(),
        0.0_f64.to_bits()
    );
    let kernel = tented(&[("engine.oversampling", Value::Integer(2))], 48_000.0);
    assert_eq!(
        Design::new(&kernel).expect("a design").response_bound(0.1),
        f64::INFINITY
    );
}

/// A design's response slope (MATH §11.2): at the kernels' order 0, the
/// cascade's slope and 2π|δ| times its peak, δ the delay that the latency
/// takes, raised by 2⁻⁴⁰, as the test forms it from the cascade that
/// keptone-math designs for the configuration, within 8u of itself; at least
/// the response's differences over 2⁻²⁰ of a turn, from dyadic frequencies so
/// that t + h is exact, less both responses' bounds; 0 with no stage, and +∞
/// under a kernel.
#[test]
fn a_design_s_response_slope_is_its_cascade_s_with_the_delay() {
    let u = f64::EPSILON / 2.0;
    let (margin, step) = (f64::from_bits((1023 - 40) << 52), f64::from_bits((1023 - 20) << 52));
    let mut closest = 0.0_f64;
    for (host, factor, filter) in [
        (48_000.0, 2_u64, 0_u8),
        (48_000.0, 2, 1),
        (44_100.0, 4, 0),
        (44_100.0, 4, 1),
        (96_000.0, 8, 1),
        (192_000.0, 2, 0),
    ] {
        let changes = [
            ("engine.oversampling", Value::Integer(factor)),
            ("resample.filter", Value::Choice(filter)),
        ];
        let configuration = Configuration::new(&settings(&changes), host).expect("a configuration");
        let design = Design::new(&configuration).expect("a design");
        let (stages, passband, stopband) = (
            configuration.stages,
            configuration.passband_hz,
            configuration.stopband_db,
        );
        let (slope, peak, delay) = if filter == 0 {
            let cascade = halfband::cascade(host, stages, passband, stopband).expect("a cascade");
            (cascade.slope(), 1.0, cascade.whole_delay())
        } else {
            let cascade = kaiser::cascade(host, stages, passband, stopband).expect("a cascade");
            (cascade.slope(), cascade.peak(), cascade.delay)
        };
        let expected = (slope + core::f64::consts::TAU * delay.abs() * peak) * (1.0 + margin);
        let got = design.response_slope();
        assert!(
            (got - expected).abs() <= 8.0 * u * expected,
            "{host} Hz, M = {factor}, filter {filter}: {got:e} against {expected:e}"
        );
        for i in 0..512_u32 {
            let turns = f64::from(i) / 1024.0;
            let (a, b) = (design.response(turns), design.response(turns + step));
            let (re, im) = (b.0 - a.0, b.1 - a.1);
            let moved = re.mul_add(re, im * im).sqrt();
            let allowed = step.mul_add(got, design.response_bound(turns) + design.response_bound(turns + step));
            assert!(
                moved <= allowed,
                "{host} Hz, M = {factor}, filter {filter}, at {turns}: {moved:e} beyond {allowed:e}"
            );
            closest = closest.at_least(moved / (step * got));
        }
    }
    println!("the responses' differences reach {closest:.3} of the slopes");
    let alone = Configuration::new(&settings(&[("engine.oversampling", Value::Integer(1))]), 48_000.0)
        .expect("a configuration");
    assert_eq!(
        Design::new(&alone).expect("a design").response_slope().to_bits(),
        0.0_f64.to_bits()
    );
    let kernel = tented(&[("engine.oversampling", Value::Integer(2))], 48_000.0);
    assert_eq!(Design::new(&kernel).expect("a design").response_slope(), f64::INFINITY);
}

#[test]
fn renders_at_m_do_not_depend_on_their_blocks() {
    let mut random = Random(0x626c_6f63_6b73);
    for (factor, filter) in [(2, 0), (2, 1), (4, 0), (4, 1)] {
        let changes = [
            ("engine.oversampling", Value::Integer(factor)),
            ("resample.filter", Value::Choice(filter)),
        ];
        let parts = [played()];
        let events = [(0, note(60, true)), (333, note(64, true)), (2000, note(60, false))];
        let mut whole = Engine::new(&settings(&changes), 44_100.0, &parts).expect("an engine");
        let expected = render(&mut whole, &events, 3000, &[3000]);
        let blocks: Vec<u64> = (0..64).map(|_| 1 + random.below(300)).collect();
        let mut split = Engine::new(&settings(&changes), 44_100.0, &parts).expect("an engine");
        let given = render(&mut split, &events, 3000, &blocks);
        // Two notes at once.
        let bound = 2.0 * between_renders(&parts, whole.configuration(), 3000);
        assert_renders(&given, &expected, bound, &format!("M = {factor}, filter {filter}"));
    }
}

/// A part's filters are set to 0 once it has been silent at the output's
/// instant for ⌈`engine.idle_s`·fₑ⌉ engine samples, at least one (MATH
/// §13.4): after the last voice ends, the output is quiet within sₒᵤₜ and that
/// many engine samples and a host sample more, while the elliptic decimators'
/// tail would have rung on, and then it stays exactly 0.
#[test]
fn silent_parts_set_their_filters_to_zero() {
    for (filter, idle) in [(0, 0.004), (1, 0.004), (0, 0.0)] {
        let changes = [
            ("engine.oversampling", Value::Integer(2)),
            ("resample.filter", Value::Choice(filter)),
            ("engine.idle_s", Value::Number(idle)),
        ];
        let mut engine = Engine::new(&settings(&changes), 48_000.0, &[Part::initial(true)]).expect("an engine");
        render(&mut engine, &[(0, note(60, true)), (100, note(60, false))], 200, &[200]);
        assert!(!engine.quiet());
        // sₒᵤₜ is 0 under `iir` and 1 under `fir`; ⌈0.004·96 000⌉ = 384 engine
        // samples, 192 host samples.
        let within = if idle > 0.0 { 194 } else { 2 };
        let (mut ended, mut host) = (None, 200_u64);
        loop {
            render(&mut engine, &[], 1, &[1]);
            host += 1;
            if ended.is_none() && engine.sounding() == 0 {
                ended = Some(host);
            }
            if let Some(end) = ended
                && engine.quiet()
            {
                assert!(
                    host - end <= within,
                    "filter {filter}: quiet {} host samples after the end",
                    host - end
                );
                break;
            }
            assert!(host < 40_000, "filter {filter}: never quiet");
        }
        let silence = render(&mut engine, &[], 300, &[300]);
        assert!(silence.iter().all(|&x| x == 0.0) && engine.quiet());
    }
}

/// A part's equaliser is set to 0 with its decimators once the part has been
/// silent at the output's instant long enough, and the engine is not quiet
/// while its equaliser keeps an input that is not 0 (MATH §13.4, §14): under
/// ADAA-2 with its equaliser on, at M = 1, where the equaliser alone takes a
/// part's sum, and at M = 2; with `engine.idle_s` 0 the output is quiet within
/// ⌈sₒᵤₜ/M⌉ + 2 host samples of the last voice's end, while the equaliser's
/// taps would ring on for J samples more, and with 0.5 s it is quiet only once
/// the equaliser has taken zeros for its J + 1 taps at M = 1; and once quiet,
/// the output stays exactly 0.
#[test]
fn a_part_s_equaliser_is_set_to_zero_with_its_decimators() {
    for (factor, idle) in [(1_u64, 0.0), (1, 0.5), (2, 0.0), (2, 0.5)] {
        let changes = [
            ("engine.oversampling", Value::Integer(factor)),
            ("engine.idle_s", Value::Number(idle)),
            ("adaa.droop_eq", Value::Choice(1)),
        ];
        let label = format!("M = {factor}, engine.idle_s {idle}");
        let mut engine = Engine::prepared(tented(&changes, 48_000.0), &[Part::initial(true)]).expect("an engine");
        let taps = engine.design().equalisation().expect("an equaliser").taps.values.len();
        let within = engine.design().delay().div_ceil(factor) + 2;
        render(&mut engine, &[(0, note(60, true)), (100, note(60, false))], 200, &[200]);
        assert!(!engine.quiet(), "{label}");
        let (mut ended, mut host, mut heard) = (None, 200_u64, 0);
        loop {
            let out = render(&mut engine, &[], 1, &[1]);
            host += 1;
            if out[0] != 0.0 {
                heard = host;
            }
            if ended.is_none() && engine.sounding() == 0 {
                ended = Some(host);
            }
            if let Some(end) = ended
                && engine.quiet()
            {
                if idle == 0.0 {
                    assert!(
                        host - end <= within,
                        "{label}: quiet {} host samples after the end",
                        host - end
                    );
                }
                break;
            }
            assert!(host < 60_000, "{label}: never quiet");
        }
        assert!(taps > 1 && heard > 0, "{label}");
        let silence = render(&mut engine, &[], 300, &[300]);
        assert!(silence.iter().all(|&x| x == 0.0) && engine.quiet(), "{label}");
    }
}

/// Under `iir` sₒᵤₜ is 0, so that a part whose one voice ends at engine sample
/// E is silent from E on, and its decimators are set to 0 at E + n − 1, n =
/// ⌈`engine.idle_s`·fₑ⌉ (MATH §13.4): the engine is quiet first once the host
/// sample that holds that engine sample has been rendered, ⌈(E + n − 1)/2⌉,
/// as the decimators give host sample h at engine sample 2h, their state
/// decaying far above 2⁻⁵⁰⁰ until then; for counts of either parity.
#[test]
fn a_part_s_filters_are_set_to_zero_after_their_count_of_idle_samples() {
    for count in [384_u32, 385] {
        let idle = (f64::from(count) - 0.5) / 96_000.0;
        let changes = [
            ("engine.oversampling", Value::Integer(2)),
            ("resample.filter", Value::Choice(0)),
            ("engine.idle_s", Value::Number(idle)),
        ];
        let mut engine = Engine::new(&settings(&changes), 48_000.0, &[Part::initial(true)]).expect("an engine");
        assert_eq!(engine.design().delay(), 0);
        assert_eq!((idle * 96_000.0).ceil(), f64::from(count));
        render(&mut engine, &[(0, note(60, true)), (100, note(60, false))], 200, &[200]);
        let mut rendered = 200_u64;
        while !engine.quiet() {
            render(&mut engine, &[], 1, &[1]);
            rendered += 1;
            assert!(rendered < 40_000, "count {count}: never quiet");
        }
        let end = engine.voice(0, 0).and_then(Voice::ending).expect("an end").sample();
        assert_eq!(rendered - 1, u64::midpoint(end, u64::from(count)), "count {count}");
    }
}

/// A part is not silent while a residual of its last discontinuity is to come (MATH §10.10,
/// §13.4): the engine whose sample rate is the host's, whose output so ends with that residual,
/// tells the engine sample L that takes it, and at M = 2 the filters are set to 0 n samples after
/// it, n the count of idle samples, so that the engine is quiet first once the host sample
/// ⌈(L + n)/2⌉ has been rendered, for counts of either parity.
#[test]
fn a_part_is_silent_after_its_last_residual() {
    let quiet = |changes: &[(&str, Value)], rate: f64, factor: u64| {
        let mut engine = Engine::new(&settings(changes), rate, &[Part::initial(true)]).expect("an engine");
        assert_eq!(engine.design().delay(), 16);
        let mut output = render(
            &mut engine,
            &[(0, note(60, true)), (100 * factor, note(60, false))],
            200 * factor,
            &[200 * factor],
        );
        while !engine.quiet() {
            output.extend(render(&mut engine, &[], 1, &[1]));
            assert!(output.len() < 80_000, "never quiet");
        }
        output
    };
    let ends = ("eg.end_db", Value::Number(-40.0));
    let reach = ("output.discontinuity_reach", Value::Integer(16));
    let plain = quiet(&[ends, reach, ("engine.oversampling", Value::Integer(1))], 96_000.0, 2);
    let last = plain.iter().rposition(|&x| x != 0.0).expect("a signal");
    // The residual itself, far below the end level of a voice and far above its rounding.
    assert!((1e-12..1e-3).contains(&plain[last].abs()), "{}", plain[last]);
    for count in [1, 384, 385] {
        let idle = (f64::from(count) - 0.5) / 96_000.0;
        let changes = [
            ends,
            reach,
            ("engine.oversampling", Value::Integer(2)),
            ("resample.filter", Value::Choice(0)),
            ("engine.idle_s", Value::Number(idle)),
        ];
        let rendered = quiet(&changes, 48_000.0, 1).len();
        let count = usize::try_from(count).expect("a small count");
        assert_eq!(rendered - 1, (last + count).div_ceil(2), "count {count}");
    }
}

/// A note sounds alike whenever it starts, at the engine's first sample as later (MATH
/// §10.10): what band-limits its start lies on both sides of it, and the output's first sₒᵤₜ
/// samples take the side that lies before the engine's first. OSC KEY SYNC off starts its
/// operators' phases elsewhere than at 0, so that its output jumps.
#[test]
fn a_note_sounds_alike_whenever_it_starts() {
    let mut part = played();
    let sync = Parameter::new(136).expect("a parameter");
    assert!(part.patch.voice.set_value(sync, 0.0));
    let mut told = 0;
    for (factor, filter, reach) in [(1, 0, 16), (2, 0, 16), (2, 1, 16), (1, 0, 1), (4, 0, 7), (2, 0, 0)] {
        let changes = [
            ("engine.oversampling", Value::Integer(factor)),
            ("resample.filter", Value::Choice(filter)),
            ("output.discontinuity_reach", Value::Integer(reach)),
        ];
        let label = format!("M = {factor}, filter {filter}, R = {reach}");
        let started = |at: u64| {
            let mut engine =
                Engine::new(&settings(&changes), 48_000.0, std::slice::from_ref(&part)).expect("an engine");
            let output = render(&mut engine, &[(at, note(60, true))], at + 600, &[250]);
            (output, between_renders([&part], engine.configuration(), at + 600))
        };
        let (later, bound) = started(300);
        for at in [0_u64, 1, 5] {
            let (output, _) = started(at);
            let from = usize::try_from(at).expect("a short render");
            assert_renders(&output[from..], &later[300..], bound, &format!("{label}, at {at}"));
        }
        // The jump's residuals before the note are heard, some hundred times the bound.
        let before = later[300..].iter().take(8).any(|x| x.abs() > 100.0 * bound);
        told += u32::from(before);
    }
    assert!(told > 0);
}

/// A voice whose envelopes have fallen to silence while its key is down is silent, though it
/// plays on: its part's decimators are set to 0 once it has been so for their count (MATH
/// §13.4), and the output is exactly 0 from then on, where they would ring for thousands of
/// samples more with a count that the render does not reach.
#[test]
fn a_held_voice_that_falls_silent_sets_its_part_s_filters_to_zero() {
    let mut part = Part::initial(true);
    // L3 of OP1, which alone is heard, and which then falls at once.
    let third = Parameter::new(111).expect("a parameter");
    assert!(part.patch.voice.set_value(third, 0.0));
    let [soon, never] = [0.004, 10.0].map(|idle| {
        let changes = [
            ("engine.oversampling", Value::Integer(2)),
            ("resample.filter", Value::Choice(0)),
            ("engine.idle_s", Value::Number(idle)),
        ];
        let mut engine = Engine::new(&settings(&changes), 48_000.0, std::slice::from_ref(&part)).expect("an engine");
        let output = render(&mut engine, &[(0, note(60, true))], 12_000, &[12_000]);
        assert_eq!(engine.sounding(), 1);
        output.iter().rposition(|&x| x != 0.0).expect("a sample that is heard")
    });
    assert!(soon + 192 < never && never < 23_000, "{soon} {never}");
}

/// Under `fir` at 48 kHz and M = 2, sₒᵤₜ is one engine sample: once a note's
/// first host sample has been rendered, which the decimators give at the
/// engine's first sample, they have taken only 0, the output's instant lying
/// before the engine's first sample, while the voice's sum at its key-on, where it
/// sounds, is yet to be taken, so that the engine is not quiet.
#[test]
fn a_sum_in_flight_keeps_the_engine_from_quiet() {
    let changes = [
        ("engine.oversampling", Value::Integer(2)),
        ("resample.filter", Value::Choice(1)),
    ];
    let mut engine = Engine::new(&settings(&changes), 48_000.0, &[Part::initial(true)]).expect("an engine");
    assert_eq!(engine.design().delay(), 1);
    assert_eq!(render(&mut engine, &[(0, note(60, true))], 1, &[1]), [0.0]);
    assert!(!engine.quiet());
}

/// Under no kernel a voice's operators all lie at one instant (MATH §10.5), and
/// it is evaluated at each engine sample as it comes, whatever the output's delay:
/// at M of 2 and 4 under both filters and at a reach of 0 and of 16 engine samples,
/// for which the output waits, its operators' outputs after a block are
/// those at the same engine sample of the engine at M = 1 at the engine's rate,
/// whose output does not wait.
#[test]
fn voices_are_evaluated_as_their_samples_come() {
    let events = [(0, note(60, true)), (40, note(67, true)), (300, note(60, false))];
    // Those within a run of samples, from its start.
    let block = |events: &[(u64, Kind)], start: u64, count: u64| -> Vec<(u64, Kind)> {
        let within = events.iter().filter(|(at, _)| (start..start + count).contains(at));
        within.map(|&(at, kind)| (at - start, kind)).collect()
    };
    for (factor, filter, reach) in [(2_u32, 0, 0), (2, 1, 0), (2, 0, 16), (4, 1, 16)] {
        let changes = [
            ("engine.oversampling", Value::Integer(u64::from(factor))),
            ("resample.filter", Value::Choice(filter)),
        ];
        let part = &[played()];
        let mut configuration = Configuration::new(&settings(&changes), 48_000.0).expect("a configuration");
        configuration.reach = reach;
        let mut engine = Engine::prepared(configuration, part).expect("an engine");
        let one = settings(&[("engine.oversampling", Value::Integer(1))]);
        let mut plain = Engine::new(&one, 48_000.0 * f64::from(factor), part).expect("the engine at its rate");
        let waits = engine.design().delay();
        assert_eq!(waits > 0, filter == 1 || reach > 0, "{waits} samples");
        let factor = u64::from(factor);
        let fast = events.map(|(at, kind)| (at * factor, kind));
        let (mut done, mut sounded) = (0, 0);
        for length in [1, 7, 64, 200, 128] {
            // The engine's samples after the last block's last host sample's own up
            // to this one's.
            let (start, count) = if done == 0 {
                (0, factor * (length - 1) + 1)
            } else {
                (factor * (done - 1) + 1, factor * length)
            };
            render(&mut engine, &block(&events, done, length), length, &[length]);
            render(&mut plain, &block(&fast, start, count), count, &[count]);
            done += length;
            let bound = between_voices([&part[0].patch.voice], engine.configuration(), done);
            for slot in 0..2 {
                let [own, other] = [&engine, &plain].map(|engine| engine.voice(0, slot).expect("a voice").outputs());
                let label = format!("slot {slot} after {done} host samples at M {factor}");
                assert_renders(own, other, bound, &label);
                sounded += usize::from(own.iter().any(|output| output.abs() > 1e-3));
            }
        }
        assert!(sounded > 5, "{sounded} voices that sound");
    }
}

/// Drawn renders as tests/finiteness.rs draws them, at M of 2, 4 and 8 under
/// both filters, the passband automatic: every host sample finite.
#[test]
fn drawn_renders_at_m_are_finite() {
    for seed in 1..=12_u64 {
        let mut random = Random(seed);
        let mut choices = Random(seed ^ 0x6f76_6572);
        let mut settings = drawn_settings(&mut random);
        let factor = 2_u64 << choices.below(3);
        let filter = u8::try_from(choices.below(2)).expect("a choice");
        for (name, value) in [
            ("engine.oversampling", Value::Integer(factor)),
            ("resample.filter", Value::Choice(filter)),
            ("output.passband_hz", Value::Automatic),
            ("resample.stopband_db", Value::Number(20.0 + 280.0 * choices.unit())),
        ] {
            assert!(settings.set(settings::number_of(name).expect("a setting"), value));
        }
        let rate = [8000.0, 22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0][random.index(6)];
        let parts: Vec<Part> = (0..2).map(|_| drawn_part(&mut random)).collect();
        let Ok(mut engine) = Engine::new(&settings, rate, &parts) else {
            continue;
        };
        let mut patches: Vec<CompiledPart> = (0..3)
            .map(|_| CompiledPart::new(&drawn_part(&mut random), engine.configuration()))
            .collect();
        let events = drawn_events(&mut random, 1500, patches.len(), parts.len());
        let mut done = 0;
        while done < 1500 {
            let length = (1 + random.below(300)).min(1500 - done);
            let within: Vec<Event> = events
                .iter()
                .filter(|(at, _)| (done..done + length).contains(at))
                .map(|&(at, kind)| Event {
                    offset: u32::try_from(at - done).expect("a short block"),
                    kind,
                })
                .collect();
            let size = usize::try_from(length).expect("a short block");
            let (mut left, mut right) = (vec![0.0; size], vec![0.0; size]);
            engine.render(&within, &mut patches, &mut [&mut left, &mut right]);
            assert!(
                left.iter().chain(&right).all(|x| x.is_finite()),
                "seed {seed} at {rate} Hz, M = {factor}, filter {filter}"
            );
            done += length;
        }
    }
}
