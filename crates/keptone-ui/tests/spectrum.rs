// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The spectrum (docs/UI.md §4.6): the levels that it has for partials of known heights, at any rate and for any note, and
//! how it is drawn.

mod drawn;

use drawn::{Drawn, Unheard, codes, is_like};
use keptone_engine::engine::{Key, Notes};
use keptone_engine::random;
use keptone_host::io::Message;
use keptone_host::plugin::Plugin;
use keptone_math::{MinMax, sin2pi};
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::state::{self, State};
use keptone_platform::{Modifiers, Pointer};
use keptone_render::scene::Shape;
use keptone_ui::meaning::Unit;
use keptone_ui::overview::SIZE;
use keptone_ui::spectrum::{Extent, Floor, Spectrum};
use keptone_ui::text::Face;
use keptone_ui::thread::Next;

/// Numbers from 0 to 1, drawn anew for each test by its seed.
fn draws(seed: u64) -> impl FnMut() -> f64 {
    let mut n = 0u64;
    move || {
        n += 1;
        f64::from(u32::try_from(random::value(seed, n) >> 32).unwrap()) / 4_294_967_296.0
    }
}

/// A number between two, whose logarithm is drawn evenly.
fn between(draw: &mut impl FnMut() -> f64, [least, most]: [f64; 2]) -> f64 {
    least * ((most / least).ln() * draw()).exp()
}

/// The place of a sample, and how many there are.
fn real(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap())
}

fn count(number: f64) -> usize {
    usize::try_from(drawn::pixels(number)).unwrap()
}

/// So many samples of partials, each of a frequency, an amplitude and a phase.
fn signal(rate: f64, length: usize, partials: &[[f64; 3]]) -> Vec<f64> {
    let value = |n: usize| {
        let of = |[hertz, height, phase]: &[f64; 3]| height * sin2pi((hertz / rate).mul_add(real(n), *phase));
        partials.iter().map(of).sum()
    };
    (0..length).map(value).collect()
}

/// The decibels of an amplitude.
fn decibels(height: f64) -> f64 {
    20.0 * height.log10()
}

/// A rate, a note at that, and how far on either side of a partial its main lobe reaches there, in hertz.
fn drawn_note(draw: &mut impl FnMut() -> f64) -> (f64, f64, f64) {
    let rate = between(draw, [8e3, 7.68e5]);
    let note = between(draw, [8.0, 0.4 * rate]);
    let seconds = (16.0 / note).at_least(0.03).at_most(1.0);
    (rate, note, 4.351 / seconds)
}

#[test]
fn a_partial_has_its_own_height_and_nothing_else_is_there() {
    let mut draw = draws(1);
    let mut below = 0;
    for _ in 0..60 {
        let (rate, note, lobe) = drawn_note(&mut draw);
        let length = count(Spectrum::asks_for(Extent::default(), rate, note));
        let mut own = Spectrum::default();
        own.take(&[1.0], 0.0, rate, note);
        let [most, _] = own.ends();
        assert!(most <= 0.5 * rate + 1e-6 && most <= 48.5 * note.at_least(16.0) + 1e-6);
        below += usize::from(most < 0.4 * rate);
        // Far enough from both ends for all of its lobe, and from its own image below 0.
        let hertz = (most - 4.0 * lobe).mul_add(draw(), 2.0 * lobe);
        if most < 6.0 * lobe {
            continue;
        }
        let height = between(&mut draw, [1e-4, 1.0]);
        let samples = signal(rate, length, &[[hertz, height, draw()]]);
        own.take(&samples, real(length), rate, note);
        let level = own.level([hertz - 0.2 * lobe, hertz + 0.2 * lobe]);
        let off = level - decibels(height);
        assert!((-0.20..0.01).contains(&off), "{rate} {note} {hertz}: {off}");
        // Beyond its lobe, and as far as the next frequency for which there is a level.
        for [from, to] in [[0.0, hertz - 1.12 * lobe], [hertz + 1.12 * lobe, most]] {
            let rest = own.level([from, to]) - decibels(height);
            assert!(rest < -99.0, "{rate} {note} {hertz}: {rest}");
        }
    }
    assert!(below > 20, "{below}");
}

#[test]
fn partials_above_what_is_shown_leave_nothing_in_it() {
    let mut draw = draws(2);
    let mut found = 0;
    // By a floor further down it takes a longer filter, and by a higher one a shorter one.
    for n in 0..120u8 {
        let (floor, lobe) = [(-100.0, 4.351), (-200.0, 8.3), (-50.0, 2.6)][usize::from(n % 3)];
        let extent = Extent {
            floor: Floor(floor),
            ..Extent::default()
        };
        let rate = between(&mut draw, [4.4e4, 7.68e5]);
        let note = between(&mut draw, [16.0, rate / 400.0]);
        let length = count(Spectrum::asks_for(extent, rate, note));
        let mut own = Spectrum::default();
        own.show(extent);
        own.take(&[1.0], 0.0, rate, note);
        let [most, _] = own.ends();
        let lobe = lobe / (16.0 / note).at_least(0.03);
        // Anywhere up to half of the rate, but for what lies so near that its lobe reaches in.
        let hertz = (0.499 * rate - most - 1.12 * lobe).mul_add(draw(), most + 1.12 * lobe);
        own.take(&signal(rate, length, &[[hertz, 1.0, draw()]]), real(length), rate, note);
        let rest = own.level([0.0, most]);
        assert!(rest < floor + 1.0, "{floor} {rate} {note} {hertz}: {rest}");
        found += usize::from(hertz > 2.0 * most);
    }
    assert!(found > 40, "{found}");
}

#[test]
fn harmonics_side_by_side_have_each_their_own_height() {
    let mut draw = draws(3);
    for _ in 0..20 {
        let rate = between(&mut draw, [4.4e4, 7.68e5]);
        let note = between(&mut draw, [16.0, 440.0]);
        let length = count(Spectrum::asks_for(Extent::default(), rate, note));
        // From full height to 90 dB below it, beside one another; those above half of the rate are left out.
        let every = (1..=48u8).map(f64::from).filter(|n| n * note < 0.49 * rate);
        let partials: Vec<[f64; 3]> = every
            .map(|n| [n * note, between(&mut draw, [3e-5, 0.3]), draw()])
            .collect();
        let mut own = Spectrum::default();
        own.take(&signal(rate, length, &partials), real(length), rate, note);
        for [hertz, height, _] in &partials {
            let off = own.level([hertz - 0.05 * note, hertz + 0.05 * note]) - decibels(*height);
            // Another one that is 80 dB higher leaves a tenth of it there at the most.
            assert!((-1.3..1.1).contains(&off), "{rate} {note} {hertz} {height}: {off}");
        }
        let gap = own.level([1.45 * note, 1.55 * note]);
        assert!(gap < -100.0, "{gap}");
    }
}

#[test]
fn what_lies_before_the_first_sample_and_after_the_last_is_silence() {
    let (rate, note) = (48_000.0, 220.0);
    let asked = Spectrum::asks_for(Extent::default(), rate, note);
    let samples = signal(rate, 6_000, &[[440.0, 0.5, 0.0]]);
    let mut own = Spectrum::default();
    let mut level = |present: f64, samples: &[f64]| {
        own.take(samples, present, rate, note);
        own.level([400.0, 480.0])
    };
    let whole = level(6_000.0, &samples);
    assert!((whole - decibels(0.5)).abs() < 0.2);
    // Of any other present among them the same, and as little as there is of it once it comes or has gone.
    assert!((level(5_000.0, &samples) - whole).abs() < 0.2);
    let mut before = f64::NEG_INFINITY;
    for share in [0.1, 0.3, 0.5, 0.7, 0.95] {
        let [comes, goes] = [
            level(share * asked, &samples),
            level((1.0 - share).mul_add(asked, 6_000.0), &samples),
        ];
        assert!(comes > before && (comes - goes).abs() < 0.5, "{share}: {comes} {goes}");
        before = comes;
    }
    assert!((level(0.5 * asked, &samples) - whole + 6.02).abs() < 0.3);
    assert!(level(asked + 6_001.0, &samples) < -250.0);
    // Of one after another, the first lies nearer to the window's middle as they come, and the last as they go.
    let quarter = asked / 4.0;
    let mut two = signal(rate, count(quarter), &[[440.0, 0.5, 0.0]]);
    two.extend(signal(rate, count(quarter), &[[2_200.0, 0.5, 0.0]]));
    let mut levels = |present: f64| {
        own.take(&two, present, rate, note);
        [440.0, 2_200.0].map(|hertz| own.level([hertz - 50.0, hertz + 50.0]))
    };
    let [comes, goes] = [levels(real(two.len())), levels(real(two.len()) + 0.5 * asked)];
    assert!(
        comes[0] > comes[1] + 6.0 && goes[1] > goes[0] + 6.0,
        "{comes:?} {goes:?}"
    );
    // And of nothing nothing, whatever there was before.
    own.take(&samples, 5_000.0, rate, note);
    assert!(own.level([400.0, 480.0]) > -7.0);
    own.take(&[], 10.0, rate, note);
    assert!(own.level([0.0, 1e4]) < -250.0);
}

#[test]
fn whatever_the_note_and_the_rate_are_it_asks_for_a_second_at_the_most() {
    let wild = [
        0.0,
        1e-300,
        1e-9,
        0.5,
        15.9,
        16.0,
        440.0,
        2e4,
        1e9,
        1e300,
        f64::INFINITY,
        f64::NAN,
    ];
    for rate in [1.0, 100.0, 8_000.0, 44_100.0, 96_000.0, 768_000.0] {
        for note in wild {
            let asked = Spectrum::asks_for(Extent::default(), rate, note);
            assert!(asked >= 1.0 && asked < 1.1 * rate + 200.0, "{rate} {note}: {asked}");
            let mut own = Spectrum::default();
            own.take(&vec![0.5; count(asked)], asked, rate, note);
            let [most, note] = own.ends();
            assert!(most > 0.0 && most <= 0.5 * rate && note > 0.0, "{rate}: {most} {note}");
            assert!(own.level([0.0, most]).is_finite());
        }
    }
}

#[test]
fn it_shows_as_much_as_it_is_asked_for() {
    let mut draw = draws(5);
    let mut spectrum = Spectrum::default();
    let mut nearest = f64::NEG_INFINITY;
    for n in 0..80u8 {
        let rate = between(&mut draw, [4.4e4, 1.92e5]);
        let note = between(&mut draw, [30.0, 2_000.0]);
        let extent = Extent {
            periods: between(&mut draw, [1.0, 60.0]),
            harmonics: between(&mut draw, [0.7, 200.0]),
            floor: Floor(-between(&mut draw, [14.0, 280.0])),
        };
        assert!(spectrum.show(extent) && !spectrum.show(extent));
        assert_eq!(spectrum.floor(), extent.floor.0);
        let length = count(Spectrum::asks_for(extent, rate, note));
        spectrum.take(&[1.0], 0.0, rate, note);
        let [most, lowest] = spectrum.ends();
        // A second has as many periods of it as it takes, at the least.
        assert_eq!(lowest.to_bits(), note.at_least(extent.periods).to_bits());
        assert!((most - ((extent.harmonics + 0.5) * lowest).at_most(0.5 * rate)).abs() < 1e-6);
        // As far away from a partial as its lobe reaches, by the window that leaves nothing above the floor.
        let seconds = (extent.periods / note).at_least(0.03).at_most(1.0);
        let lobe = 1.0f64.mul_add(-extent.floor.0 / 27.0, 1.2) / seconds;
        if most < 2.5 * lobe {
            continue;
        }
        let hertz = (most - 2.2 * lobe).mul_add(draw(), 1.1 * lobe);
        spectrum.take(&signal(rate, length, &[[hertz, 1.0, draw()]]), real(length), rate, note);
        let level = spectrum.level([hertz - 0.1 * lobe, hertz + 0.1 * lobe]);
        // Its image below 0 leaves as much as itself.
        let more = 20.0 * (1.0 + 10f64.powf(extent.floor.0 / 20.0)).log10();
        assert!((-1.0 - more..0.01 + more).contains(&level), "{n} {extent:?}: {level}");
        for [from, to] in [[0.0, hertz - 1.1 * lobe], [hertz + 1.1 * lobe, most]] {
            let rest = spectrum.level([from, to]);
            assert!(rest < extent.floor.0 + 6.1, "{n} {extent:?}: {rest}");
            nearest = nearest.at_least(rest - extent.floor.0);
        }
    }
    // It has no wider lobe than that takes.
    assert!(nearest > -6.0, "{nearest}");
}

#[test]
fn whatever_it_is_asked_for_it_takes_a_second_at_the_most() {
    let wild = [f64::from_bits(1), 1e-300, 1e-9, 1e-3, 1.0, 1e3, 1e9, 1e300, f64::MAX];
    let part = Part::initial(true);
    let mut own = Spectrum::default();
    let mut count_of = 0;
    for (n, periods) in wild.into_iter().enumerate() {
        for (m, harmonics) in wild.into_iter().enumerate() {
            let floor = Floor(-wild[(n + 2 * m) % wild.len()]);
            let extent = Extent {
                periods,
                harmonics,
                floor,
            };
            own.show(extent);
            for (rate, note) in [(8_000.0, 1e-9), (48_000.0, 440.0), (44_100.0, 1e6)] {
                let asked = Spectrum::asks_for(extent, rate, note);
                assert!(
                    asked >= 1.0 && asked < 1.2 * rate + 300.0,
                    "{extent:?} {rate} {note}: {asked}"
                );
                own.take(&vec![0.5; count(asked)], asked, rate, note);
                let [most, note] = own.ends();
                assert!(
                    most > 0.0 && most <= 0.5 * rate && note > 0.0,
                    "{extent:?}: {most} {note}"
                );
                assert!(own.level([0.0, most]).is_finite(), "{extent:?}");
                // As many marks as find room, however many harmonics there are.
                let shapes = drawn::Alone::new(&part, 1.0, |fields| own.draw(fields.paint, [10.0, 10.0, 600.0, 120.0]));
                let is_mark = |shape: &&Shape| {
                    let own = shape.bounds();
                    own.top == 113 && own.right - own.left == 1 && matches!(own.bottom - own.top, 3 | 5)
                };
                count_of = count_of.max(shapes.shapes.iter().filter(is_mark).count());
            }
        }
    }
    assert!((100..=140).contains(&count_of), "{count_of}");
}

#[test]
fn each_harmonic_that_it_goes_to_has_a_mark() {
    let part = Part::initial(true);
    for (harmonics, marks) in [(48.0, 48), (12.7, 12), (3.0, 3), (0.5, 0)] {
        let mut own = Spectrum::default();
        own.show(Extent {
            harmonics,
            ..Extent::default()
        });
        own.take(&[0.0], 0.0, 48_000.0, 220.0);
        let shapes = drawn::Alone::new(&part, 1.0, |fields| own.draw(fields.paint, [10.0, 10.0, 600.0, 120.0]));
        let is_mark = |shape: &&Shape| {
            let own = shape.bounds();
            own.top == 113 && own.right - own.left == 1 && matches!(own.bottom - own.top, 3 | 5)
        };
        assert_eq!(shapes.shapes.iter().filter(is_mark).count(), marks, "{harmonics}");
    }
}

#[test]
fn a_partial_is_drawn_where_it_is_and_as_high() {
    let (rate, note) = (48_000.0, 220.0);
    let length = count(Spectrum::asks_for(Extent::default(), rate, note));
    let part = Part::initial(true);
    // From the levels' numbers on to near the right edge, and from full height at the top to −100 dB.
    let place = [10.0, 10.0, 600.0, 120.0];
    let [left, top, wide, high] = [42.0, 15.0, 560.0, 98.0];
    for (harmonic, level) in [(1.0, -10.0), (7.5, -35.0), (30.0, -60.0), (48.0, -85.0), (12.0, 6.0)] {
        let height = 10f64.powf(level / 20.0);
        let mut own = Spectrum::default();
        own.take(
            &signal(rate, length, &[[harmonic * note, height, 0.1]]),
            real(length),
            rate,
            note,
        );
        for scale in [1.0, 1.5, 2.0] {
            let shapes = drawn::Alone::new(&part, scale, |fields| own.draw(fields.paint, place));
            let picture = shapes.picture([640.0, 150.0]);
            let x = (harmonic / 48.5).mul_add(wide, left);
            let y = (level / -100.0f64).at_least(0.0).mul_add(high, top);
            // The curve's own colour at its highest point, nothing above it, and a fainter one below.
            let is_line = |x: f64, y: f64| is_like(picture.at([x, y]), codes(|theme| [theme.accent])[0]);
            assert!(
                (-2..=2).any(|n| is_line(x, y + 0.5 * f64::from(n))),
                "{harmonic} at {scale}"
            );
            let above = (0..200u8)
                .map(|n| y - 3.0 - 0.5 * f64::from(n))
                .take_while(|y| *y > top - 3.0);
            assert!(above.into_iter().all(|y| !is_line(x, y)), "{harmonic} at {scale}");
            // Along the lower edge where nothing is.
            let beside = if harmonic > 24.0 {
                left + 0.2 * wide
            } else {
                left + 0.8 * wide
            };
            assert!((-2..=2).any(|n| is_line(beside, top + high + 0.5 * f64::from(n))));
            assert!(!is_line(beside, top + 0.5 * high));
        }
    }
}

#[test]
fn the_pointer_reads_the_partial_that_is_near_it() {
    let mut draw = draws(4);
    let place = [100.0, 50.0, 900.0, 120.0];
    let [left, wide] = [132.0, 860.0];
    for _ in 0..200 {
        let (rate, note) = (between(&mut draw, [4.4e4, 7.68e5]), between(&mut draw, [16.0, 440.0]));
        let length = count(Spectrum::asks_for(Extent::default(), rate, note));
        let mut own = Spectrum::default();
        own.take(&[1.0], 0.0, rate, note);
        let [most, _] = own.ends();
        let hertz = (0.9 * most).mul_add(draw(), 0.05 * most);
        let height = between(&mut draw, [1e-4, 1.0]);
        own.take(
            &signal(rate, length, &[[hertz, height, draw()]]),
            real(length),
            rate,
            note,
        );
        let x = (hertz / most).mul_add(wide, left);
        // Anywhere within four pixels of it, but for what a frequency's step may take of them.
        let [found, level] = own.read(x + 7.0 * (draw() - 0.5), place);
        let lobe = 4.351 / (16.0 / note).at_least(0.03);
        assert!((found - hertz).abs() < 2e-3 * lobe, "{rate} {note} {hertz}: {found}");
        assert!((level - decibels(height)).abs() < 0.01, "{height}: {level}");
        // Further away what the curve has there: nothing, beyond the lobe.
        let aside = x + if hertz > 0.5 * most { -1.0 } else { 1.0 } * (wide / most).mul_add(1.2 * lobe, 5.0);
        let [there, level] = own.read(aside, place);
        assert!(((there / most).mul_add(wide, left) - aside).abs() < 1e-6 && level < decibels(height) - 99.0);
    }
    // Of silence, before anything has been heard, there is none.
    let mut own = Spectrum::default();
    own.take(&[], 0.0, 48_000.0, 220.0);
    let [there, level] = own.read(562.0, place);
    assert!(
        (there - 0.5 * 48.5 * 220.0).abs() < 1e-6 && level < -250.0,
        "{there} {level}"
    );
    // At the ends of its axis, and beyond them.
    own.take(&vec![0.5; 3_000], 3_000.0, 48_000.0, 220.0);
    assert_eq!(own.read(-50.0, place)[0].to_bits(), 0f64.to_bits());
    let [last, _] = own.read(5_000.0, place);
    assert!((last - own.ends()[0]).abs() < 1e-9);
}

/// What a plugin plays of a key with VOICE INIT's patch at half of its level, and what the editor has heard of it.
fn played(drawn: &mut Drawn, plugin: &Plugin, blocks: u64) -> Vec<f64> {
    let on = Message::NoteOn {
        channel: 0,
        key: Key::new(57).unwrap(),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
    };
    let mut every = Vec::new();
    for n in 0..blocks {
        let messages: Vec<(u32, Message<'_>)> = (n == 0).then_some((0, on)).into_iter().collect();
        let (mut left, mut right) = ([0.0; 480], [0.0; 480]);
        plugin
            .process(&messages.as_slice(), &mut Unheard, &mut [&mut left, &mut right])
            .unwrap();
        plugin.attend();
        every.extend(left);
        drawn.show(10 * n);
    }
    every
}

#[test]
fn the_editor_says_what_the_partial_under_the_pointer_is() {
    let mut state = State::new();
    let mut patch = Patch::init();
    patch.voice.operators[0].output_level = keptone_model::voice::Value::new(80.0).unwrap();
    assert!(state.set_patch(0, patch));
    let plugin = Plugin::new();
    plugin.load(state::write(&state).as_bytes()).unwrap();
    plugin.activate(48_000.0).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    let samples = played(&mut drawn, &plugin, 40);
    // The mean of the square of a sine is half of its height's.
    let last = &samples[samples.len() - 2_400..];
    let height = (last.iter().map(|y| y * y).sum::<f64>() / 1_200.0).sqrt();
    // A third of the strip has the scope, and the spectrum the rest; its axis goes to 48.5 times the note's frequency.
    let place = [417.0, 652.0, 767.0, 100.0];
    let x = |times: f64| (times / 48.5).mul_add(727.0, 449.0);
    let says = |drawn: &mut Drawn, words: &str| {
        drawn.has(|paint| {
            let style = paint.beside(Face::Mono, 11.0);
            paint.cut_before(style, [1_184.0, 638.5, 700.0], words);
        })
    };
    assert!(says(&mut drawn, "1 = 220.0 Hz"));
    // It stays with the wave where the host calls no more.
    for at in [1_000, 1_500, 2_000] {
        drawn.show(at);
    }
    let moved = |at: [f64; 2]| Pointer::Moved(at, Modifiers::default());
    assert!(drawn.point(moved([x(1.0) + 2.0, 690.0])));
    let level = Unit::Decibel.text(decibels(height));
    assert!(
        says(&mut drawn, &format!("\u{d7}1.00 \u{b7} 220.0 Hz \u{b7} {level}")),
        "{level}"
    );
    // It goes along with the pointer, though nothing else has changed, and no further than its place.
    assert!(drawn.point(moved([x(24.25), 690.0])));
    assert!(says(
        &mut drawn,
        "\u{d7}24.25 \u{b7} 5335.0 Hz \u{b7} below \u{2212}100 dB"
    ));
    // By the floor that there is.
    drawn.look.settings.spectrum.floor = Floor(-62.5);
    drawn.show(2_000);
    assert!(says(
        &mut drawn,
        "\u{d7}24.25 \u{b7} 5335.0 Hz \u{b7} below \u{2212}62.5 dB"
    ));
    // Below which a partial is none either.
    drawn.look.settings.spectrum.floor = Floor(-13.0);
    drawn.point(moved([x(1.0), 690.0]));
    assert!(says(
        &mut drawn,
        "\u{d7}1.00 \u{b7} 220.0 Hz \u{b7} below \u{2212}13 dB"
    ));
    drawn.look.settings.spectrum.floor = Floor(-100.0);
    assert!(drawn.point(moved([x(24.25), 700.0])));
    assert!(drawn.point(moved([600.0, 640.0])) && !drawn.point(moved([601.0, 640.0])));
    assert!(says(&mut drawn, "1 = 220.0 Hz"));
    // Its mark stands at the partial, not at the pointer.
    drawn.point(moved([x(1.0) - 2.0, 700.0]));
    let y = (decibels(height) / -100.0).mul_add(78.0, 657.0);
    let picture = drawn.picture();
    assert!(
        is_like(picture.at([x(1.0), y]), codes(|theme| [theme.text])[0]),
        "{y} in {place:?}"
    );
}

#[test]
fn the_spectrum_empties_after_the_last_note() {
    let plugin = Plugin::new();
    plugin.activate(48_000.0).unwrap();
    let mut drawn = Drawn::new(&plugin, SIZE, 1.0);
    drop(played(&mut drawn, &plugin, 20));
    let off = Message::NoteOff(Notes::on(0, Key::new(57).unwrap()));
    // Its release takes some milliseconds, and the window's length more until nothing of it is left; and then no frame is
    // asked for.
    let (mut n, mut next) = (20, Next::Frame);
    while next != Next::Change {
        let messages: Vec<(u32, Message<'_>)> = (n == 20).then_some((0, off)).into_iter().collect();
        let (mut left, mut right) = ([0.0; 480], [0.0; 480]);
        plugin
            .process(&messages.as_slice(), &mut Unheard, &mut [&mut left, &mut right])
            .unwrap();
        next = drawn.show(10 * n).1;
        n += 1;
        assert!(n < 80);
    }
    // Sixteen periods of 220 Hz are 73 ms.
    assert!(n > 27, "{n}");
    let picture = drawn.picture();
    let line = |y: f64| {
        (0..700u16)
            .filter(|x| is_like(picture.at([460.0 + f64::from(*x), y]), codes(|theme| [theme.accent])[0]))
            .count()
    };
    // All of the curve lies along the lower edge.
    assert!((0..4u8).any(|n| line(733.0 + f64::from(n)) == 700));
    assert!((0..70u8).all(|n| line(660.0 + f64::from(n)) == 0));
}
