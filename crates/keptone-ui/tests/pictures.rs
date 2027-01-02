// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The pictures of what an operator's sensitivities do, and the plot of the LFO, against the engine's own laws (docs/UI.md
//! §4.2, §4.3).

mod drawn;

use drawn::{Alone, Drawn, Picture, codes, is_like, moved};
use keptone_engine::eg::{self, RateLaw};
use keptone_engine::lfo::{self, Clock, Lfo};
use keptone_engine::time::Instant;
use keptone_engine::{control, level};
use keptone_host::parameters::Parameter;
use keptone_host::plugin::Plugin;
use keptone_math::{MinMax, log2};
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::state::{self, State};
use keptone_model::voice::Algorithm;
use keptone_platform::Modifiers;
use keptone_render::scene::{Rect, Shape};
use keptone_ui::fields::Fields;
use keptone_ui::overview::SIZE;
use keptone_ui::pictures::{self, Picture as Shown};
use keptone_ui::plot::{self, Whose};
use keptone_ui::text::Face;

/// The decibels of a step of an operator's level.
const STEP: f64 = 20.0 * core::f64::consts::LOG10_2 / 256.0;

/// Operator 3's own colour, that of the pitch's and the LFO's plots, which is the same here, what a crowded wave fills, and
/// the lines behind the curves.
fn colours() -> [u32; 3] {
    codes(|theme| [theme.accent, theme.plot_fill, theme.raised])
}

/// Where a picture lies by itself, and within it its curve.
const PLACE: [f64; 4] = [20.0, 30.0, 160.0, 82.0];
const WITHIN: [f64; 4] = [20.0, 31.0, 160.0, 80.0];

fn named(name: &str) -> PartParameter {
    PartParameter::of_name(name).unwrap()
}

/// A part with these values.
fn part<const N: usize>(values: [(&str, f64); N]) -> Part {
    let mut part = Part::initial(true);
    assert!(
        values
            .into_iter()
            .all(|(name, value)| part.set_value(named(name), value))
    );
    part
}

/// One of operator 3's pictures.
fn picture(part: &Part, shown: Shown) -> Picture {
    Alone::new(part, 1.0, |fields| pictures::draw(fields, PLACE, 2, shown)).picture([200.0, 140.0])
}

/// Where something lies in a place whose edges are these, at one of them where it is beyond it.
fn at(
    [left, top, wide, high]: [f64; 4],
    [first, last]: [f64; 2],
    [low, high_level]: [f64; 2],
    [x, y]: [f64; 2],
) -> [f64; 2] {
    let down = ((high_level - y) / (high_level - low)).at_least(0.0).at_most(1.0);
    [
        ((x - first) / (last - first)).mul_add(wide, left),
        down.mul_add(high, top),
    ]
}

/// Whether a curve goes through a place, where an edge may lie between two rows.
fn is_through(picture: &Picture, [x, y]: [f64; 2]) -> bool {
    let (every, [hue, ..]) = ([[0.0, 0.0], [0.0, -1.0], [-1.0, 0.0], [-1.0, -1.0]], colours());
    every
        .into_iter()
        .any(|[across, down]| is_like(picture.at([x + across, y + down]), hue))
}

#[test]
fn the_velocity_s_picture_is_the_level_at_each() {
    for sensitivity in (0..=7u8).map(f64::from) {
        let picture = picture(
            &part([("voice.op3.velocity_sensitivity", sensitivity)]),
            Shown::Velocity,
        );
        for velocity in (0..=126u8).map(f64::from) {
            let level = STEP * level::velocity_offset(sensitivity, velocity);
            let there = at(WITHIN, [0.0, 127.0], [-40.0, 8.0], [velocity, level]);
            assert!(is_through(&picture, there), "{sensitivity} {velocity}: {there:?}");
        }
    }
    // Where no velocity changes it there is a faint line.
    let picture = picture(&part([("voice.op3.velocity_sensitivity", 7.0)]), Shown::Velocity);
    let [x, y] = at(WITHIN, [0.0, 127.0], [-40.0, 8.0], [20.0, 0.0]);
    let rows = [-3.0, 0.0, 3.0].map(|down| picture.at([x, y + down]));
    let raised = colours()[2];
    assert_eq!(rows.map(|row| row == raised), [false, true, false], "{rows:x?}");
}

#[test]
fn the_rates_picture_is_how_much_faster_each_key_is() {
    for scaling in (0..=7u8).map(f64::from) {
        let picture = picture(&part([("voice.op3.rate_scaling", scaling)]), Shown::Rates);
        for key in (21..=119u8).map(f64::from) {
            let speed = |scaling| eg::speed(eg::rate(0.0, scaling, key), 49_096.0, RateLaw::Dx7);
            let octaves = log2(speed(scaling) / speed(0.0));
            let there = at(WITHIN, [21.0, 120.0], [0.0, 7.0], [key, octaves]);
            assert!(is_through(&picture, there), "{scaling} {key}: {there:?}");
        }
    }
}

/// An LFO of the engine's at 48 kHz from the press of a key on.
fn engine(part: &Part) -> Lfo {
    let own = &part.patch.voice.lfo;
    let clock = Clock {
        sample_rate: 48_000.0,
        steps: 1,
    };
    let mut lfo = Lfo::new(Instant::at(0), (own.speed.get(), own.delay.get()), clock, 0, 0);
    lfo.key_on(Instant::at(0), true);
    lfo
}

fn instant(time: f64) -> Instant {
    Instant::at(0).after(48_000.0 * time).unwrap()
}

#[test]
fn the_tremolo_s_picture_is_the_level_through_three_periods() {
    for wave in 0..6u8 {
        for (sensitivity, depth) in [
            (0.0, 99.0),
            (1.0, 60.0),
            (2.0, 99.0),
            (3.0, 0.0),
            (3.0, 40.0),
            (3.0, 99.0),
        ] {
            let part = part([
                ("voice.op3.amplitude_sensitivity", sensitivity),
                ("voice.lfo.amplitude_depth", depth),
                ("voice.lfo.wave", f64::from(wave)),
                // The delay is no part of it.
                ("voice.lfo.delay", 50.0),
            ]);
            let (picture, lfo) = (picture(&part, Shown::Tremolo), engine(&part));
            let period = 1.0 / lfo::frequency(35.0);
            let depth = control::modulation(depth, 1.0, control::controllers(&[]));
            for n in 0..60u8 {
                // Between the corners and the jumps, which lie at halves.
                let periods = (f64::from(n) + 0.5) / 20.0;
                let ell = lfo.wave(instant(periods * period), part.patch.voice.lfo.wave);
                let kept = control::kept(control::bias(&[]), depth, ell);
                let level = -STEP * control::attenuation(2_048.0, sensitivity, kept);
                let there = at(WITHIN, [0.0, 3.0], [-2_048.0 * STEP, 0.0], [periods, level]);
                assert!(is_through(&picture, there), "{wave} {sensitivity} {periods}: {there:?}");
            }
        }
    }
}

#[test]
fn a_tremolo_that_comes_near_to_silence_goes_all_the_way_down() {
    // The triangle's lowest, where the level falls the more steeply the nearer it is.
    let part = part([
        ("voice.op3.amplitude_sensitivity", 3.0),
        ("voice.lfo.amplitude_depth", 99.0),
        ("voice.lfo.wave", 0.0),
    ]);
    let (picture, lfo) = (picture(&part, Shown::Tremolo), engine(&part));
    let period = 1.0 / lfo::frequency(35.0);
    let is_lowest = |halves: u8| lfo.wave(instant(0.5 * f64::from(halves) * period), part.patch.voice.lfo.wave) < 0.0;
    let mut lowest = 0;
    for halves in (1..6u8).filter(|halves| is_lowest(*halves)) {
        let there = at(
            WITHIN,
            [0.0, 3.0],
            [-2_048.0 * STEP, 0.0],
            [0.5 * f64::from(halves), -2_047.0 * STEP],
        );
        assert!(is_through(&picture, [there[0], there[1] - 2.0]), "{halves}: {there:?}");
        lowest += 1;
    }
    assert!(lowest > 1);
}

/// The LFO's plot by itself, and where its curve lies in it.
fn plotted(part: &Part) -> Alone {
    Alone::new(part, 1.0, |fields| {
        plot::draw(fields, [20.0, 30.0, 312.0, 84.0], Whose::Wave);
    })
}
const CURVE: [f64; 4] = [28.0, 38.0, 296.0, 59.0];

/// The last second of a plot: the least of 1, 2 and 5 and of their tens and tenths at which the depth is whole and two
/// periods are over.
fn end_of(part: &Part) -> f64 {
    let own = &part.patch.voice.lfo;
    let (wait, rise) = lfo::stages(own.delay.get()).unwrap_or_default();
    let last = wait + rise + 2.0 / lfo::frequency(own.speed.get());
    let round = [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0];
    round.into_iter().find(|end| *end >= last).unwrap()
}

#[test]
fn the_lfo_s_plot_is_its_wave_as_deep_as_it_is() {
    let mut crowded = 0;
    for wave in 0..6u8 {
        for (speed, delay) in [
            (0.0, 0.0),
            (35.0, 0.0),
            (35.0, 33.0),
            (99.0, 0.0),
            (60.0, 70.0),
            (99.0, 99.0),
            (20.0, 99.0),
        ] {
            let part = part([
                ("voice.lfo.wave", f64::from(wave)),
                ("voice.lfo.speed", speed),
                ("voice.lfo.delay", delay),
            ]);
            let (plot, lfo, end) = (plotted(&part), engine(&part), end_of(&part));
            let picture = plot.picture([340.0, 130.0]);
            let period = 1.0 / lfo::frequency(speed);
            let is_crowded = 296.0 * period / end < 3.0;
            for n in 1..148u8 {
                let time = end * f64::from(n) / 148.0;
                let depth = lfo.fade(instant(time));
                let place = |level| at(CURVE, [0.0, end], [-1.0, 1.0], [time, level]);
                if is_crowded {
                    // Both of what it swings between, and what it fills.
                    assert!(
                        [depth, -depth]
                            .into_iter()
                            .all(|level| is_through(&picture, place(level)))
                    );
                    let filled = [0.5, -0.5].map(|share| is_like(picture.at(place(share * depth)), colours()[1]));
                    assert!(filled == [true; 2] || depth < 0.2, "{time}");
                    continue;
                }
                // Not beside its corners and its jumps.
                let halves = 2.0 * time / period;
                if (halves - halves.round()).abs() * period / 2.0 * 296.0 / end > 1.5 {
                    let there = place(depth * lfo.wave(instant(time), part.patch.voice.lfo.wave));
                    assert!(is_through(&picture, there), "{wave} {speed} {delay} {time}: {there:?}");
                }
            }
            crowded += usize::from(is_crowded);
        }
    }
    assert_eq!(crowded, 6);
}

#[test]
fn a_jump_goes_straight_up_and_down() {
    // A square wave of a period of 100 pixels has its two levels up to the pixel beside its jumps.
    let part = part([("voice.lfo.wave", 3.0), ("voice.lfo.speed", 35.0)]);
    let (plot, end) = (plotted(&part), end_of(&part));
    let picture = plot.picture([340.0, 130.0]);
    let half = 0.5 / lfo::frequency(35.0);
    for n in 1..5u8 {
        let x = at(CURVE, [0.0, end], [-1.0, 1.0], [half * f64::from(n), 0.0])[0];
        let [before, after] = if n % 2 == 1 { [97.0, 38.0] } else { [38.0, 97.0] };
        let is_there = |x: f64, y: f64| is_through(&picture, [x, y]);
        assert!(is_there(x - 2.0, before) && is_there(x + 2.0, after), "{n}");
        assert!(!is_there(x - 2.5, after) && !is_there(x + 3.5, before), "{n}");
        // And between them a line that is no wider than the others.
        let row = |across: f64| is_like(picture.at([x + across, 60.0]), colours()[0]);
        assert!(row(-0.5) || row(0.5));
        assert!(!row(-2.5) && !row(2.5));
    }
}

#[test]
fn its_axis_says_round_times() {
    let every = [
        (35.0, 33.0, vec![(0.2, "200 ms"), (0.5, "500 ms"), (1.0, "1 s")]),
        // A wave that never comes round has as long as its depth takes, and a second.
        (-1e300, 0.0, vec![(1.0, "1 s")]),
    ];
    for ((speed, delay), (time, words)) in every
        .iter()
        .flat_map(|(speed, delay, words)| words.iter().map(move |words| ((*speed, *delay), *words)))
    {
        let part = part([("voice.lfo.speed", speed), ("voice.lfo.delay", delay)]);
        let plot = plotted(&part);
        let words = Alone::new(&part, 1.0, |fields| {
            let paint = &mut *fields.paint;
            let style = paint.beside(Face::Mono, 11.0);
            let half = 0.5 * paint.width(style, words);
            let middle = 296.0f64.mul_add(time, 28.0).at_most(28.0 + 296.0 - half);
            paint.centred(style, [middle, 109.0, 2.0 * half], words);
        });
        assert!(words.shapes.len() > 1);
        // The letters' masks lie elsewhere in the store that both begin with, so that their places alone can be the same.
        let places: Vec<_> = plot.shapes.iter().map(Shape::bounds).collect();
        assert!(
            words.shapes.iter().all(|shape| places.contains(&shape.bounds())),
            "{time}"
        );
    }
}

#[test]
fn a_picture_lies_between_its_value_and_the_name() {
    let part = part([("voice.op3.velocity_sensitivity", 7.0)]);
    let field = |fields: &mut Fields<'_, '_>| {
        let own = named("voice.op3.velocity_sensitivity");
        fields.pictured([20.0, 30.0, 100.0, 102.0], "VELOCITY", own, (2, Shown::Velocity));
    };
    let field = Alone::new(&part, 1.0, field);
    let own = Alone::new(&part, 1.0, |fields| {
        pictures::draw(fields, [29.0, 56.0, 82.0, 43.0], 2, Shown::Velocity);
    });
    // Nothing else lies there, but for the field's own ground.
    let place = Rect::new(29, 56, 111, 99);
    let is_there = |shape: &&Shape| shape.bounds().within(place) == shape.bounds();
    let there: Vec<Shape> = field.shapes.iter().filter(is_there).copied().collect();
    assert_eq!(there, own.shapes);
}

#[test]
fn whatever_the_values_are_a_picture_lies_within_its_place() {
    let wild = [-1e300, -40.0, -1.0, 0.0, 2.5, 60.0, 120.0, 1e300];
    for n in 0..512usize {
        let of = |place: usize| wild[(n >> (3 * place)) & 7];
        let part = part([
            ("voice.op3.velocity_sensitivity", of(0)),
            ("voice.op3.amplitude_sensitivity", of(0)),
            ("voice.op3.rate_scaling", of(0)),
            ("voice.lfo.amplitude_depth", of(1)),
            ("voice.lfo.speed", of(2)),
            ("voice.lfo.wave", f64::from(u8::try_from(n % 6).unwrap())),
        ]);
        for shown in [Shown::Velocity, Shown::Tremolo, Shown::Rates] {
            let picture = Alone::new(&part, 1.0, |fields| pictures::draw(fields, PLACE, 2, shown));
            let place = Rect::new(20, 30, 180, 112);
            assert!(
                picture
                    .shapes
                    .iter()
                    .all(|shape| shape.bounds().within(place) == shape.bounds())
            );
        }
    }
}

#[test]
fn a_picture_is_a_part_of_its_value_s_field() {
    let plugin = Plugin::new();
    let mut state = State::new();
    let names = ["velocity_sensitivity", "amplitude_sensitivity", "rate_scaling"];
    let part = &mut state.parts_mut()[0];
    part.patch.voice.algorithm = Algorithm::new(18).unwrap();
    for (name, value) in names.into_iter().zip([5.0, 2.0, 3.0]) {
        assert!(part.set_value(named(&format!("voice.op3.{name}")), value));
    }
    assert!(part.set_value(named("voice.lfo.amplitude_depth"), 70.0));
    let part = part.clone();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drawn.show(0);
    drawn.click(drawn::OPERATOR);
    let ground = [866.0, 100.0];
    drawn.go(ground);
    drawn.turn(ground, -100.0);
    plugin.attend();
    drawn.go([1.0, 1.0]);
    // The three fields side by side, and a drag that begins on a picture moves the value.
    let every = [
        ("VELOCITY", Shown::Velocity),
        ("LFO", Shown::Tremolo),
        ("RATES", Shown::Rates),
    ];
    let top = (450..560u16).map(f64::from).find(|top| {
        let field = [874.0, *top, 100.0, 102.0];
        let own = named("voice.op3.velocity_sensitivity");
        drawn.has_of(&part, |fields| {
            fields.pictured(field, "VELOCITY", own, (2, Shown::Velocity));
        })
    });
    let top = top.expect("the first of them");
    for ((left, name), (label, shown)) in [874.0, 980.0, 1_086.0].into_iter().zip(names).zip(every) {
        let own = named(&format!("voice.op3.{name}"));
        let field = [left, top, 100.0, 102.0];
        assert!(
            drawn.has_of(&part, |fields| fields.pictured(field, label, own, (2, shown))),
            "{name}"
        );
        let (own, at) = (Parameter::Part(0, own), [left + 50.0, top + 50.0]);
        let before = plugin.value(own);
        drawn.press(at, Modifiers::default());
        drawn.go([at[0], at[1] - 60.0]);
        drawn.release([1.0, 1.0]);
        assert!(plugin.value(own) > before, "{name}");
        assert_eq!(moved(&plugin), [own]);
        // As it was, for the others.
        plugin.load(state::write(&state).as_bytes()).unwrap();
        drawn.go([1.0, 1.0]);
        plugin.attend();
    }
}
