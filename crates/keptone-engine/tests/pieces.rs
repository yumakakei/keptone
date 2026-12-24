// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The pieces of a sample (docs/MATH.md §2.5): each kind of piece's increment,
//! in closed form or by the n-point rule on the parts that its truncation
//! needs, the rule's order chosen for the fewest evaluations, against its
//! exact value at binary64 inputs, which
//! `scripts/pieces_references.py` computed with mpmath's quadrature
//! (`tests/data/pieces.txt`), within the bound that the parts document; and
//! the walk over samples of voices whose pitch envelopes, glides,
//! glissandos and LFOs move within them, its parts against those signals' own
//! laws at the parts' instants, the parts tiling each sample, and a sample past
//! `osc.max_pieces` on the rule's equal parts; and the level's key under
//! `scaling.key = pitch` over those samples, which the rates' key then takes,
//! against the same laws; and λ with its slope on the side after an instant,
//! the walk's first piece from there, against those laws too, and on either
//! side of each discontinuity of λ inside a sample, its value jumping at an
//! edge of the LFO's wave and at a glissando's step alone, one at a sample's
//! end found with that sample (MATH §10.10).

mod common;

use common::hand::Hand;
use common::tunings::drawn_tuning;
use common::{levels_near, near};
use keptone_engine::configuration::Modulation;
use keptone_engine::control::{Limited, Source, controllers, modulation, pitch_sensitivity, swell};
use keptone_engine::keyed::Through;
use keptone_engine::lfo::Lfo;
use keptone_engine::peg::{self, PitchEnvelope};
use keptone_engine::pieces::{
    Discontinuity, Keys, Moving, Part, Parts, Periods, Piece, Portamento, Shape, Signals, Sizing, advance,
    discontinuities, first, sample, span,
};
use keptone_engine::pitch::phase::gauss_instants;
use keptone_engine::portamento::{self, Glide, Glissando, Unit};
use keptone_engine::positions::{Depths, Lines, Way};
use keptone_engine::time::Instant;
use keptone_engine::tuning::{Place, Tuning};
use keptone_math::eft::two_sum;
use keptone_math::quadrature::Rule;
use keptone_math::{MinMax, cos2pi, exp2, log2, sin2pi};
use keptone_model::voice::Wave;

/// u = 2⁻⁵³, the unit roundoff of binary64.
const U: f64 = f64::EPSILON / 2.0;

/// The references: each line's kind and its numbers.
fn references() -> Vec<(String, Vec<f64>)> {
    let number = |word: &str| f64::from_bits(u64::from_str_radix(word, 16).expect("hexadecimal bits"));
    include_str!("data/pieces.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut words = line.split(' ');
            let kind = words.next().expect("a kind").to_owned();
            (kind, words.map(number).collect())
        })
        .collect()
}

/// A count of parts as a binary64.
fn real(count: usize) -> f64 {
    f64::from(u32::try_from(count).expect("a count of parts"))
}

/// A count of parts as a u32.
fn whole(count: f64) -> u64 {
    let mut whole = 0_u32;
    while f64::from(whole) < count {
        whole += 1;
    }
    u64::from(whole)
}

/// The increment of an operator over a piece, its parts' increments summed
/// by two-sums, so that the sum adds no rounding of the first order.
fn increment(piece: &Piece, ratio: f64, constant: f64, fixed: bool) -> (f64, f64) {
    let sizing = piece.sizing();
    let count = whole(sizing.parts);
    let (mut high, mut low) = (0.0, 0.0);
    for index in 0..count {
        let (sum, error) = two_sum(
            high,
            piece.part(sizing.rule, count, index).increment(ratio, constant, fixed),
        );
        high = sum;
        low += error;
    }
    two_sum(high, low)
}

#[test]
fn pieces_within_their_bound() {
    let (mut checked, mut worst) = (0, 0.0_f64);
    let mut orders = [0_usize; 14];
    for (kind, x) in references() {
        let [
            length,
            pitch,
            slope,
            glide,
            rate,
            depth,
            depth_slope,
            first,
            second,
            ratio,
            constant,
            fixed,
            hi,
            lo,
            bound,
        ] = x[..15]
        else {
            panic!("fifteen numbers first")
        };
        let (fewest, whole) = x[15..].split_at(14);
        let [count, step] = whole[..] else {
            panic!("the fewest parts of each rule, then the periods")
        };
        let periods = (count >= 2.0).then_some(Periods { count, step });
        let shape = match kind.as_str() {
            "constant" => Shape::Constant(first),
            "linear" => Shape::Linear {
                value: first,
                slope: second,
            },
            "sine" => Shape::Sine {
                turns: first,
                step: second,
            },
            _ => panic!("a kind of wave"),
        };
        let piece = Piece {
            length,
            pitch,
            slope,
            glide,
            beyond: 0.25,
            rate,
            depth,
            depth_slope,
            depth_rate: depth_slope,
            fade: 1.0,
            fade_slope: 0.0,
            lines: Lines::still(Depths::NONE),
            past: false,
            shape,
            periods,
        };
        // The parts: for the rule that the sizing takes, the fewest on which
        // MATH's condition holds, or a few more, 0.3 % at most: the share
        // 0.999 of the part's length that the sizing takes, and its share r of
        // h₀, within 0.01 % of the longest; and of the rules the one whose
        // parts take the fewest evaluations, n a part, within the excess that
        // each order's count may have.
        let sizing = piece.sizing();
        let n = sizing.rule.order();
        for (rule, fewest) in Rule::all().zip(fewest) {
            let parts = piece.parts(rule);
            assert!(
                *fewest <= parts && parts <= (1.003 * fewest).ceil(),
                "{kind} {x:?}: {parts} parts of the {}-point rule, the fewest {fewest}",
                rule.order()
            );
        }
        // Of the rules, the one whose parts take the fewest evaluations, the
        // lower order where two take as many.
        let least = Rule::all()
            .map(|rule| (real(rule.order()) * piece.parts(rule), rule))
            .fold(
                (f64::INFINITY, Rule::THREE),
                |best, next| if next.0 < best.0 { next } else { best },
            );
        assert_eq!((sizing.evaluations(), sizing.rule), least, "{kind} {x:?}");
        assert_eq!(sizing.parts, piece.parts(sizing.rule));
        let (high, low) = increment(&piece, ratio, constant, fixed != 0.0);
        let error = ((high - hi) + (low - lo)).abs();
        // The rule's own rounding, (⌈n/2⌉ + 6.25)u of each part's increment
        // (`keptone_engine::pitch::phase`), beside the reference's bound,
        // where the piece takes the rule.
        let own = if is_ruled(&piece) {
            orders[n - 3] += 1;
            (real(n.div_ceil(2)) + 6.25) * U * hi.abs() * (1.0 + 1e-6)
        } else {
            0.0
        };
        let bound = bound + own;
        assert!(
            error <= bound,
            "{kind} {x:?}: {high:e}, exactly {hi:e}, error {error:e} > {bound:e}"
        );
        worst = worst.at_least(error / bound);
        checked += 1;
    }
    let ruled: usize = orders.iter().sum();
    let higher = ruled - orders[0];
    assert!(
        checked > 2000 && ruled > 1000 && higher > 500,
        "{checked} pieces, {ruled} by the rule, {higher} of them by an order above 3"
    );
    println!(
        "pieces: {checked}, {ruled} by the rule, by order from 3 {orders:?}, the worst error {worst:.3} of its bound"
    );
}

/// Whether a piece takes the rule rather than the closed form.
fn is_ruled(piece: &Piece) -> bool {
    matches!(piece.part(piece.sizing().rule, 1, 0), Part::Rule { .. })
}

#[test]
fn a_sine_takes_the_parts_that_math_gives() {
    // MATH §2.5: at the LFO's top speed on its scale and a depth of an
    // octave, the 3-point rule would take two parts at 44.1 kHz, three at
    // 22.05 kHz and eight at 8 kHz, where one part of the 4-point rule suffices
    // at 44.1 kHz and 22.05 kHz and one of the 5-point rule at 8 kHz.
    for (rate, three, order) in [
        (44_100.0, 2.0, 4),
        (22_050.0, 3.0, 4),
        (8_000.0, 8.0, 5),
        (96_000.0, 1.0, 3),
    ] {
        let piece = Piece {
            length: 1.0,
            pitch: 0.0,
            slope: 0.0,
            glide: 0.0,
            beyond: 0.25,
            rate: 0.0,
            depth: 1.0,
            depth_slope: 0.0,
            depth_rate: 0.0,
            fade: 1.0,
            fade_slope: 0.0,
            lines: Lines::still(Depths::NONE),
            past: false,
            shape: Shape::Sine {
                turns: 0.0,
                step: 49.25 / rate,
            },
            periods: None,
        };
        assert_eq!(piece.parts(Rule::THREE), three, "{rate} Hz");
        assert_eq!(
            piece.sizing(),
            Sizing {
                rule: Rule::new(order).expect("a rule"),
                parts: 1.0
            },
            "{rate} Hz"
        );
    }
    // A line takes one part, a glide that does not move adds its offset.
    let line = Piece {
        length: 1.0,
        pitch: 1.0,
        slope: 1e-3,
        glide: 2.0,
        beyond: 0.25,
        rate: 0.0,
        depth: 0.5,
        depth_slope: 1e-3,
        depth_rate: 1e-3,
        fade: 1.0,
        fade_slope: 0.0,
        lines: Lines::still(Depths::NONE),
        past: false,
        shape: Shape::Constant(-1.0),
        periods: None,
    };
    assert_eq!(line.sizing(), Sizing::ONE);
    let Part::Linear {
        pitch,
        slope,
        fixed_pitch,
        fixed_slope,
        ..
    } = line.part(Rule::THREE, 1, 0)
    else {
        panic!("a line in closed form")
    };
    assert_eq!((pitch, slope, fixed_pitch, fixed_slope), (2.5, 0.0, -0.5, -1e-3));
}

/// `SplitMix64`, as the references' scripts have it.
struct Random(u64);

impl Random {
    /// The next output.
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A real of [low, high).
    fn uniform(&mut self, low: f64, high: f64) -> f64 {
        let unit = f64::from_bits(0x3ff0_0000_0000_0000 | (self.next() >> 12)) - 1.0;
        (high - low).mul_add(unit, low)
    }

    /// One of a few.
    fn pick<T: Copy>(&mut self, choices: &[T]) -> T {
        let index = usize::try_from(self.next() % u64::try_from(choices.len()).expect("a few")).expect("a few");
        choices[index]
    }
}

/// What moves a voice's pitch in a scenario: its states, as a voice keeps
/// them between samples.
#[derive(Clone)]
struct Voice {
    /// Its pitch envelope.
    envelope: PitchEnvelope,
    /// Its parameters.
    parameters: peg::Parameters,
    /// Its portamento.
    portamento: Portamento,
    /// Its LFO.
    lfo: Lfo,
    /// The LFO's wave.
    wave: Wave,
    /// σ(PMS).
    sensitivity: f64,
    /// PMD.
    depth: f64,
    /// The controllers' depth of the pitch, where they go.
    controllers: Limited,
    /// What moves its controllers, none where they hold still.
    moving: Option<Hand>,
    /// AMD, where the LFO modulates its amplitude.
    tremolo: Option<f64>,
    /// Through whose keys the note goes, none where the bend, the per-note pitch and the
    /// portamento move its pitch.
    tuned: Option<Box<Tuned>>,
    /// The engine's rate.
    sample_rate: f64,
}

/// A tuning through whose keys a note goes (MATH §2.1): its key after transposition, and the
/// keys that its bend and its per-note pitch add where they go.
#[derive(Clone)]
struct Tuned {
    tuning: Tuning,
    key: f64,
    rest: f64,
}

/// What the slide, the bend and the per-note pitch beside where they go, and the portamento
/// make of a pitch at an instant, each by the law of the side on which another instant lies.
#[derive(Clone, Copy, Default)]
struct Shifted {
    /// What the portamento adds in the ratio mode in octaves, its slope and its curvature.
    porta: [f64; 3],
    /// The slide in octaves and its slope.
    slide: [f64; 2],
    /// The magnitudes of the pitches whose differences they are, beside their own.
    magnitude: f64,
    /// Those of what their slopes sum.
    speed: f64,
    /// What the errors of the octaves of a key, the differences of two pitches within 16u of
    /// their magnitudes, make of the slopes' and of the curvature's, in u.
    steepness: [f64; 2],
    /// The samples from the instant to the nearest at which a key passes a whole one.
    margin: f64,
}

impl Tuned {
    /// The octaves from the pitch where the bend and the per-note pitch go to that of a key, by
    /// the line of the tuning on which another key lies, and the octaves of a key there.
    fn octaves(&self, key: f64, side: f64) -> [f64; 2] {
        let whole = side.floor();
        let [low, high] = [whole, whole + 1.0].map(|key| self.tuning.pitch(key));
        let from = low - self.tuning.pitch(self.key + self.rest);
        [(high - low).mul_add(key - whole, from), high - low]
    }

    /// What it makes of a slide in twelfths of a key, with its slope, and of a portamento in
    /// keys, with its slope and its curvature, the two at the instant and at the other one.
    fn shifted(&self, [slide, slide_there]: [[f64; 2]; 2], [porta, porta_there]: [[f64; 3]; 2]) -> Shifted {
        let rest = self.key + self.rest;
        let bent = [slide, slide_there].map(|slide| 12.0_f64.mul_add(slide[0], rest));
        let gliding = [bent[0] + porta[0], bent[1] + porta_there[0]];
        let (fixed, ratio) = (self.octaves(bent[0], bent[1]), self.octaves(gliding[0], gliding[1]));
        let speeds = [12.0 * slide[1], 12.0_f64.mul_add(slide[1], porta[1])];
        let to_whole = |key: f64, speed: f64| {
            if speed == 0.0 {
                f64::INFINITY
            } else {
                (key - key.round()).abs() / speed.abs()
            }
        };
        Shifted {
            porta: [
                ratio[0] - fixed[0],
                ratio[1].mul_add(speeds[1], -(fixed[1] * speeds[0])),
                ratio[1] * porta[2],
            ],
            slide: [fixed[0], fixed[1] * speeds[0]],
            magnitude: 3.0 * self.tuning.pitch(rest).abs()
                + fixed[0].abs()
                + ratio[0].abs()
                + (fixed[1].abs() + ratio[1].abs()) * (rest.abs() + 12.0 * slide[0].abs() + porta[0].abs() + 3.0),
            speed: (fixed[1].abs() + ratio[1].abs()) * (12.0 * slide[1].abs() + porta[1].abs()),
            steepness: [speeds[0].abs() + speeds[1].abs(), porta[2].abs()]
                .map(|by| 16.0 * by * (self.tuning.pitch(rest).abs() + fixed[0].abs() + ratio[0].abs())),
            margin: to_whole(bent[0], speeds[0]).at_most(to_whole(gliding[0], speeds[1])),
        }
    }
}

/// 255/256, where a depth saturates (MATH §0.7).
const SATURATION: f64 = 255.0 / 256.0;

/// The depth of the LFO's pitch and what the controllers give at an instant, on the side of it
/// where another lies.
struct Swung {
    /// A and its slope a sample.
    depth: [f64; 2],
    /// What the controllers give.
    lines: Lines,
    /// How far, in samples, the second evaluation of D lies from its limit at the other instant,
    /// infinitely where it does not move.
    margin: f64,
    /// Whether the depth of the amplitude modulation lies past its room there, none where it
    /// lies within a rounding of it.
    past: Option<bool>,
}

impl Voice {
    /// An event at a sample that moves its controllers, in one sample of six
    /// ([`Hand::touch`]).
    fn touch(&mut self, random: &mut Random, at: Instant) {
        if let Some(hand) = &mut self.moving
            && random.next().is_multiple_of(6)
        {
            hand.touch(&mut common::Random(random.next()), at);
            self.controllers = hand.depths().pitch;
        }
    }

    /// What the controllers give at an instant, by the law of their stretch from another on.
    fn given(&self, at: Instant, side: Instant) -> Lines {
        let still = Depths {
            pitch: self.controllers,
            ..Depths::NONE
        };
        self.moving.as_ref().map_or(Lines::still(still), |hand| {
            let stretch = hand.hands().course(side).stretch(0.0, f64::INFINITY);
            stretch.lines.on(at.samples_since(side))
        })
    }

    /// The LFO's depths at an instant by the laws at another, on its side of the instant, the
    /// fade's slope there given.
    fn swung(&self, at: Instant, side: Instant, fade_slope: f64) -> Swung {
        let lines = self.given(at, side);
        let (there, fade) = (self.given(side, side), self.lfo.fade(side));
        let value = modulation(self.depth, self.lfo.fade(at), lines.depths.pitch).value;
        // Each evaluation is a line before the limit, whose slope past it is what the two differ by.
        let second = swell(self.depth, fade, there.depths.pitch).on_scale;
        let slopes = swell(self.depth, fade_slope, there.slopes.pitch);
        let slope = if second > SATURATION {
            slopes.value - slopes.on_scale
        } else {
            slopes.value
        };
        let past = self.tremolo.map_or(Some(false), |tremolo| {
            let depths = &there.depths;
            let beyond = swell(tremolo, fade, depths.amplitude).on_scale + depths.bias.on_scale - SATURATION;
            (beyond.abs() > 1e-12).then_some(beyond > 0.0)
        });
        Swung {
            depth: [self.sensitivity * value, self.sensitivity * slope],
            lines,
            margin: ((SATURATION - second) / slopes.on_scale).abs(),
            past,
        }
    }
}

/// A portamento at an instant by its law on the side where another instant lies, taken there:
/// its offset in its own unit, its slope and its curvature, and its rate; `place` its note's.
fn law_of(portamento: &Portamento, at: Instant, side: Instant, place: Place<'_>) -> ([f64; 3], f64) {
    match portamento {
        Portamento::Still => ([0.0; 3], 0.0),
        Portamento::Glide(glide) => {
            let offset = glide.offset(at);
            let there = glide.offset(side);
            let rate = glide.rate();
            let beyond = if glide.unit() == Unit::Keys { 3.0 } else { 0.25 };
            let distance = offset.abs() + beyond;
            if there == 0.0 {
                ([offset, 0.0, 0.0], rate)
            } else {
                let slope = -(rate * distance).copysign(there);
                ([offset, slope, -(rate * slope)], rate)
            }
        }
        Portamento::Glissando(glissando) => ([glissando.sounding(place), 0.0, 0.0], 0.0),
    }
}

impl Voice {
    /// What the slide, with its slope, and the portamento, taken to the side's instant, make
    /// of its pitch at an instant on the side of it where another lies.
    fn shifted(&self, portamento: &Portamento, slides: [[f64; 2]; 2], at: Instant, side: Instant) -> Shifted {
        let ([offset, slope, curvature], _) = law_of(portamento, at, side, self.place());
        let ([there, ..], _) = law_of(portamento, side, side, self.place());
        let keys = match portamento {
            Portamento::Glide(glide) => glide.unit() == Unit::Keys,
            _ => true,
        };
        if let Some(tuned) = &self.tuned {
            assert!(keys, "a glide through keys");
            return tuned.shifted(slides, [[offset, slope, curvature], [there, 0.0, 0.0]]);
        }
        let unit = if keys { 12.0 } else { 1.0 };
        Shifted {
            porta: [offset / unit, slope / unit, curvature / unit],
            slide: slides[0],
            magnitude: 0.0,
            speed: (slope / unit).abs() + slides[0][1].abs(),
            steepness: [0.0; 2],
            margin: f64::INFINITY,
        }
    }
}

impl Voice {
    /// A copy of it whose states are taken to an instant, as the walk takes
    /// them within a sample.
    fn clone_at(&self, at: Instant) -> Self {
        let mut copy = self.clone();
        advance(
            &mut copy.envelope,
            &copy.parameters,
            &mut copy.portamento,
            at,
            copy.sample_rate,
        );
        copy
    }

    /// Its note's key after transposition in its tuning.
    fn place(&self) -> Place<'_> {
        self.tuned
            .as_ref()
            .map_or_else(|| Place::from(60.0), |tuned| Place::new(tuned.key, &tuned.tuning))
    }

    /// The signals of its states.
    fn signals(&self) -> Signals<'_> {
        Signals {
            pitch_envelope: self.envelope,
            pitch_parameters: &self.parameters,
            portamento: self.portamento,
            place: self.place(),
            through: self
                .tuned
                .as_ref()
                .and_then(|tuned| Through::new(self.place(), tuned.rest, Modulation::Keys)),
            lfo: &self.lfo,
            wave: self.wave,
            sensitivity: self.sensitivity,
            depth: self.depth,
            tremolo: self.tremolo,
            controllers: self.moving.as_ref().map_or(
                Depths {
                    pitch: self.controllers,
                    ..Depths::NONE
                },
                Hand::depths,
            ),
            hands: self.moving.as_ref().map(Hand::hands),
            sample_rate: self.sample_rate,
            highest: 14.0,
        }
    }

    /// λ at an instant by the signals' own laws, the pitch envelope taken
    /// through its ends to it as the walk takes it, in the ratio mode and in
    /// the fixed mode, with the bound of the difference between it and a
    /// part's: each part is the same signals' laws evaluated from the
    /// piece's start, and the two evaluations' errors, those that the pitch
    /// envelope's, the glide's, the LFO's and the depth's laws document and
    /// those of the parts' forms (`keptone_engine::pieces`), each a few u of
    /// a magnitude, sum to less than 64u times the magnitudes below; the LFO's
    /// phase, within 3u turns in each, moves its wave by its slope of 4 a turn
    /// at most, or 2π. Besides, a law evaluated at an instant between samples
    /// counts the samples since its anchor within u(Δ + 1/2) of themselves,
    /// where the walk counts them from the sample's start, exactly: that moves
    /// the pitch envelope by its speed, the glide by its rate times its
    /// distance and the LFO's phase by its step, each a sample, times that
    /// count's error, Δ being at most the instant's samples since the
    /// scenario's start.
    fn at(&self, at: Instant) -> (f64, f64, f64) {
        let mut envelope = self.envelope;
        let mut portamento = self.portamento;
        advance(&mut envelope, &self.parameters, &mut portamento, at, self.sample_rate);
        let level = envelope.level(at);
        let (depths, slide) = self.moving.as_ref().map_or(
            (
                Depths {
                    pitch: self.controllers,
                    ..Depths::NONE
                },
                0.0,
            ),
            |hand| hand.hands().at(at),
        );
        let depth = self.sensitivity * modulation(self.depth, self.lfo.fade(at), depths.pitch).value;
        let Lines {
            slopes, slide_slope, ..
        } = self.given(at, at);
        let shifted = self.shifted(&portamento, [[slide, slide_slope]; 2], at, at);
        let ([porta, ..], [slide, _]) = (shifted.porta, shifted.slide);
        let fixed = depth * self.lfo.wave(at, self.wave) + slide;
        let magnitude = level.abs() + 2.0 * porta.abs() + 0.25 + depth.abs() * 8.0 + slide.abs() + shifted.magnitude;
        // The terms of the ways' lines, of either evaluation's three at most.
        let magnitude = magnitude
            + if self.moving.is_some() {
                8.0 * self.sensitivity + 2.0
            } else {
                0.0
            };
        let speeds = envelope.slope().abs()
            + shifted.speed
            + core::f64::consts::TAU * depth.abs() * self.lfo.step()
            + self.sensitivity * slopes.pitch.value.abs();
        let tolerance = 64.0 * U * magnitude + 8.0 * U * (elapsed(at) + 1.0) * speeds;
        (level + porta + fixed, fixed, tolerance)
    }
}

impl Voice {
    /// λ's slope a sample on the side after an instant by the signals' own
    /// laws (MATH §10.10), in the ratio mode and in the fixed mode, the pitch
    /// envelope taken through its ends to it as the walk takes it, with the
    /// bound of the difference between it and a piece's, and whether a corner
    /// of a signal lies so near that the side that each takes is a matter of
    /// roundings: b, the pitch envelope's slope while it moves toward its
    /// corner; G′ = −ρ(|G| + 1/4)·sgn G, a glide's offset G at the instant
    /// moving at its rate ρ as dG/dτ gives it (MATH §7.3); and A′ℓ + Aℓ′, A =
    /// σ·D(w) the LFO's depth, A′ = σ·D′(w)·w′, D′ the depth of PMD below the
    /// fade at which D saturates and the part of it beyond PMD's scale above,
    /// w′ the fade's slope while it rises, and ℓ′ the wave's, ∓4s on the
    /// triangle's two halves, ∓2s for the saws, −2πs·cos 2πφ for the sine and
    /// 0 for the square and the sample and hold. Each side's terms round
    /// within a few u of themselves, and the instant's samples since each law's
    /// anchor within u(Δ + 1/2) of themselves, which moves the slope by λ″
    /// times that: the bound is 64u of the terms' magnitudes and 8u(Δ + 1) of
    /// λ″'s, ρ²(|G| + 1/4) + |A|(2πs)² + 2|A′ℓ′| at most, and the sine's
    /// phase's 6u turns more.
    fn slope_at(&self, at: Instant) -> (f64, f64, f64, bool) {
        let mut envelope = self.envelope;
        let mut portamento = self.portamento;
        advance(&mut envelope, &self.parameters, &mut portamento, at, self.sample_rate);
        let corner = envelope.corner().filter(|corner| *corner > at);
        let pitch = if corner.is_some() { envelope.slope() } else { 0.0 };
        let mut near = corner.is_some_and(|corner| corner.samples_since(at) < 1e-6);
        if let Portamento::Glide(glide) = &portamento {
            near |= glide.end().is_some_and(|end| end.samples_since(at).abs() < 1e-6);
        }
        let fading = self.lfo.fading(at);
        let rising = fading.rise.is_none() && fading.full.is_some();
        near |= [fading.rise, fading.full]
            .into_iter()
            .flatten()
            .any(|samples| samples.abs() < 1e-6);
        let fade_slope = if rising { 1.0 / fading.length } else { 0.0 };
        let Swung {
            depth: [amplitude, amplitude_slope],
            lines,
            margin,
            ..
        } = self.swung(at, at, fade_slope);
        let shifted = self.shifted(&portamento, [[lines.slide, lines.slide_slope]; 2], at, at);
        let ([_, glide, glide_bend], [_, slide_slope]) = (shifted.porta, shifted.slide);
        near |= margin < 1e-6 || shifted.margin < 1e-6;
        if let Some(hand) = &self.moving {
            // A corner of a line about there.
            let before = match (at.sample(), at.fraction() - 1e-6) {
                (sample, fraction) if fraction >= 0.0 => Instant::new(sample, fraction),
                (0, _) => None,
                (sample, fraction) => Instant::new(sample - 1, 1.0 + fraction),
            };
            let before = before.unwrap_or(at);
            near |= hand.hands().course(before).stretch(0.0, f64::INFINITY).end < 2e-6;
        }
        let step = self.lfo.step();
        let turns = self.lfo.turns(at);
        let still = step <= 0.0 || step >= 9_007_199_254_740_992.0;
        let wave = self.lfo.wave(at, self.wave);
        let width = match self.wave {
            Wave::Triangle | Wave::Square => 0.5,
            Wave::SawDown | Wave::SawUp | Wave::SampleAndHold => 1.0,
            Wave::Sine => 0.0,
        };
        if width > 0.0 && !still {
            let within = turns % width;
            near |= within.at_most(width - within) / step < 1e-6;
        }
        let wave_slope = match self.wave {
            _ if still => 0.0,
            Wave::Triangle if turns < 0.5 => -4.0 * step,
            Wave::Triangle => 4.0 * step,
            Wave::SawDown => -2.0 * step,
            Wave::SawUp => 2.0 * step,
            Wave::Square | Wave::SampleAndHold => 0.0,
            Wave::Sine => -core::f64::consts::TAU * step * cos2pi(turns),
        };
        let lfo_terms = [amplitude_slope * wave, amplitude * wave_slope];
        let lfo = lfo_terms[0] + lfo_terms[1] + slide_slope;
        let slopes = self.sensitivity * lines.slopes.pitch.value.abs() + shifted.speed;
        let terms = pitch.abs() + lfo_terms[0].abs() + lfo_terms[1].abs() + 4.0 * slopes;
        let omega = core::f64::consts::TAU * step;
        let sine = if self.wave == Wave::Sine && !still {
            amplitude.abs() * omega * omega
        } else {
            0.0
        };
        let bend = glide_bend.abs() + sine + 2.0 * (amplitude_slope * wave_slope).abs();
        let tolerance = U * (64.0 * terms + shifted.steepness[0])
            + 8.0 * U * (elapsed(at) + 1.0) * bend
            + sine * 6.0 * U / step.at_least(U);
        (pitch + glide + lfo, lfo, tolerance, near)
    }
}

/// The samples since the scenario's start at an instant, within u of them.
fn elapsed(at: Instant) -> f64 {
    f64::from(u32::try_from(at.sample()).expect("a short scenario")) + at.fraction()
}

/// A voice drawn at random, at a rate: its pitch envelope keyed on at sample
/// 0, a glide in octaves or keys, a glissando or none, and its LFO's speed,
/// delay and wave, on the scales and beyond them.
fn voice(random: &mut Random, sample_rate: f64) -> Voice {
    let level = |random: &mut Random| random.pick(&[0.0, 50.0, 99.0, 25.5, 75.25, 120.0, -10.0]);
    let speed = |random: &mut Random| random.pick(&[99.0, 99.0, 99.0, 60.0, 80.5, 150.0, 400.0, 1e7, 1e7]);
    let parameters = peg::Parameters {
        rates: [speed(random), speed(random), speed(random), speed(random)],
        levels: [level(random), level(random), level(random), level(random)],
    };
    let start = Instant::at(0);
    let mut envelope = PitchEnvelope::new(&parameters, start);
    envelope.key_on(start, &parameters, sample_rate);
    let time = random.pick(&[30.0, 70.0, 90.0, 99.0, 0.5, 0.01]);
    let kappa = portamento::speed(time).expect("a glide");
    let offset = random.uniform(-3.0, 3.0);
    let portamento = match random.next() % 4 {
        0 => Portamento::Still,
        1 => Portamento::Glide(Glide::new(start, offset, kappa, Unit::Octaves, sample_rate)),
        2 => Portamento::Glide(Glide::new(start, 12.0 * offset, kappa, Unit::Keys, sample_rate)),
        _ => Portamento::Glissando(Glissando::new(start, 12.0 * offset, kappa, sample_rate)),
    };
    let wave = random.pick(&[
        Wave::Triangle,
        Wave::SawDown,
        Wave::SawUp,
        Wave::Square,
        Wave::Sine,
        Wave::SampleAndHold,
    ]);
    let lfo_speed = random.pick(&[35.0, 99.0, 99.0, 70.5, 300.0, 700.0, 1500.0, 2e6, 1e18]);
    let mut lfo = Lfo::new(start, lfo_speed, sample_rate, random.next(), 0);
    let delay = random.pick(&[0.0, 0.0, 0.01, 0.05, 0.3, 1.0, 5.0]);
    lfo.key_on(start, random.next().is_multiple_of(2), delay, sample_rate);
    let wheel = Source {
        position: random.uniform(0.0, 1.0),
        range: random.pick(&[0.0, 50.0, 99.0]),
    };
    let sensitivity = pitch_sensitivity(random.pick(&[3.0, 7.0, 7.0, 12.0]));
    let depth = random.pick(&[0.0, 99.0, 99.0, 60.0, 200.0]);
    // Half of them with controllers on their way.
    let moving = random.next().is_multiple_of(2).then(|| {
        let ranges = [0; 4].map(|_| random.pick(&[99.0, 99.0, 60.0, 0.0, 150.0]));
        let length = random.pick(&[0.3, 1.7, 13.0, 60.25, 200.0]);
        Hand::drawn(&mut common::Random(random.next()), ranges, length)
    });
    Voice {
        envelope,
        parameters,
        portamento,
        lfo,
        wave,
        sensitivity,
        depth,
        controllers: moving
            .as_ref()
            .map_or_else(|| controllers(&[wheel]), |hand| hand.depths().pitch),
        moving,
        tremolo: random.pick(&[None, Some(99.0), Some(50.0)]),
        tuned: None,
        sample_rate,
    }
}

/// [`voice`], or in one of three draws such a voice whose note goes through the keys of a
/// drawn tuning.
fn maybe_tuned(random: &mut Random, sample_rate: f64) -> Voice {
    let mut voice = voice(random, sample_rate);
    if !random.next().is_multiple_of(3) {
        return voice;
    }
    if let Portamento::Glide(glide) = &voice.portamento
        && glide.unit() == Unit::Octaves
    {
        let kappa = glide.rate() * sample_rate / 4.0;
        let start = Instant::at(0);
        voice.portamento = Portamento::Glide(Glide::new(
            start,
            12.0 * glide.offset(start),
            kappa,
            Unit::Keys,
            sample_rate,
        ));
    }
    voice.tuned = Some(Box::new(Tuned {
        tuning: drawn_tuning(&mut common::Random(random.next()), false),
        key: random.pick(&[60.0, 48.0, 75.5, 3.0, 125.0]),
        rest: random.pick(&[0.0, 0.0, 2.0, -1.75, 13.3]),
    }));
    voice
}

/// Checks a sample's parts against the voice's signals (see [`checked_over`]).
fn checked(parts: &Parts, from: Instant, voice: &Voice) -> usize {
    checked_over(parts, from, 1.0, voice)
}

/// Checks the parts of a span of so many samples against the voice's signals:
/// their lengths, each times the whole periods that it stands for, tile the
/// span, within the rounding of the pieces' lengths, u a piece, the walk going
/// on from a block of whole periods at its start plus N/s, as it does; and at
/// interior instants of each part that
/// stands for itself, the rule's or a linear part's quarters, λ agrees with the
/// signals' laws within their bound, but within the uncertainty of a jump of
/// the LFO's wave, its phase's 6u turns over its step, and that of the instant,
/// which the sum of the lengths before it carries; returns the parts' count. A
/// part of whole periods takes λ with their shift, which
/// `whole_periods_integrate_as_their_spans` checks.
fn checked_over(parts: &Parts, from: Instant, span: f64, voice: &Voice) -> usize {
    let (mut start, mut sum_low) = (0.0, 0.0);
    let jumps = matches!(
        voice.wave,
        Wave::SawDown | Wave::SawUp | Wave::Square | Wave::SampleAndHold
    );
    let step = voice.lfo.step();
    let count = parts.len();
    // A block of whole periods while the parts are within its first period:
    // its start, its N and how much of the period its parts have covered.
    let mut block: Option<(f64, f64, f64)> = None;
    for part in parts.iter() {
        let length = part.length();
        assert!(length > 0.0, "a part of no length");
        if part.periods() > 1.0 {
            let (begin, count, covered) = block.unwrap_or((start + sum_low, part.periods(), 0.0));
            assert_eq!(count, part.periods(), "a block of whole periods");
            let covered = covered + length;
            if covered >= (1.0 - 1e-9) / step {
                // The block's end: on from its start plus N/s.
                (start, sum_low) = (begin + count / step, 0.0);
                block = None;
            } else {
                block = Some((begin, count, covered));
            }
            continue;
        }
        let instants: Vec<(f64, f64, f64)> = match part {
            Part::Linear {
                pitch,
                slope,
                fixed_pitch,
                fixed_slope,
                ..
            } => [0.25, 0.5, 0.75]
                .into_iter()
                .map(|share| {
                    let x = share * length;
                    (x, slope.mul_add(x, pitch), fixed_slope.mul_add(x, fixed_pitch))
                })
                .collect(),
            Part::Rule {
                rule, pitches, fixed, ..
            } => gauss_instants(rule, length)
                .into_iter()
                .zip(pitches.into_iter().zip(fixed))
                .take(rule.order())
                .map(|(x, (pitch, fixed))| (x, pitch, fixed))
                .collect(),
        };
        for (x, pitch, fixed) in instants {
            let position = start + x;
            let at = from.after(position).expect("an instant within the sample");
            let (expected, expected_fixed, tolerance) = voice.at(at);
            // A jump of the wave lies within the uncertainty of the LFO's
            // phase, 6u turns over its step and the count of samples' u(Δ + 1)
            // in each evaluation, of where the walk puts it.
            let edge = if step > 0.0 { 8.0 * U / step } else { 0.0 } + 8.0 * U * (elapsed(at) + 1.0);
            let near = jumps && x.at_most(length - x) <= 32.0 * U * real(count) + edge;
            // A step of the bend lies as near where its line meets one, by its roundings.
            let near = near || (voice.moving.is_some() && x.at_most(length - x) < 1e-10);
            let error = (pitch - expected).abs().at_least((fixed - expected_fixed).abs());
            assert!(
                error <= tolerance || near,
                "at {position} of the sample from {from:?}: {pitch} and {fixed}, the signals {expected} and \
                 {expected_fixed}, error {error:e} > {tolerance:e}"
            );
        }
        let (sum, error) = two_sum(start, length);
        start = sum;
        sum_low += error;
    }
    assert!(block.is_none(), "a block of whole periods left open");
    let total = start + sum_low;
    assert!(
        (total - span).abs() <= 2.0 * U * real(count),
        "the parts cover {total} of the span of {span}"
    );
    count
}

#[test]
fn walks_follow_their_signals() {
    let mut random = Random(0x7761_6c6b);
    let (mut samples, mut most, mut fallbacks, mut held) = (0, 0, 0, 0);
    for scenario in 0..150 {
        let rate = random.pick(&[8_000.0, 44_100.0, 48_000.0, 192_000.0]);
        let mut voice = maybe_tuned(&mut random, rate);
        if scenario % 5 == 1 {
            // A pitch envelope far faster than its scale, which holds within a
            // sample of its key-on.
            voice.parameters.rates = [1e7; 4];
            let start = Instant::at(0);
            voice.envelope.key_on(start, &voice.parameters, rate);
        }
        let mut parts = Parts::new(256).expect("memory");
        let length = if scenario % 10 == 0 { 2000 } else { 120 };
        for n in 1..=length {
            let from = Instant::at(n - 1);
            sample(&mut parts, from, &voice.signals());
            let count = checked(&parts, from, &voice);
            most = most.max(count);
            if count == 256 {
                fallbacks += 1;
            }
            let to = Instant::at(n);
            advance(
                &mut voice.envelope,
                &voice.parameters,
                &mut voice.portamento,
                to,
                voice.sample_rate,
            );
            voice.touch(&mut random, to);
            if n == length / 4 {
                // A change of the levels re-anchors the envelope where it is,
                // a hold among the places, which moves toward its new level
                // with no segment's end: its corner is where it gets there.
                voice.parameters.levels = [voice.parameters.levels[3], 30.0, 70.0, 45.5];
                voice.envelope.change(to, &voice.parameters, voice.sample_rate);
                held += usize::from(voice.envelope.end().is_none() && voice.envelope.corner().is_some());
            }
            if n == length / 2 {
                voice.envelope.key_off(to, &voice.parameters, voice.sample_rate);
            }
            samples += 1;
        }
    }
    println!("walks: {samples} samples, at most {most} parts in one, {fallbacks} past the budget, {held} holds moving");
    assert!(fallbacks > 0 && most == 256, "some samples past the budget");
    assert!(held > 5, "holds moved by a change");
}

/// 2⁻⁶⁰, the rule's truncation relative to a part's integral (MATH §2.5).
const TRUNCATION: f64 = f64::from_bits((1023 - 60) << 52);

/// A span's increment at the ratio mode's unit ratio and no constant, ∫2^λ
/// over the span, its parts' increments summed, with the bound of its error:
/// each part's within 12u of its exact value in closed form and within 8u and
/// the rule's truncation, 2⁻⁶⁰ of it, by the rule, and λ's rounding moves it by
/// ln 2·u/2·|λ| relatively (`keptone_engine::pieces`); the sum adds u of each
/// partial sum.
fn increment_of(parts: &Parts) -> (f64, f64) {
    let (mut sum, mut bound) = (0.0, 0.0);
    for part in parts.iter() {
        let value = part.increment(1.0, 0.0, false);
        let (largest, own) = match part {
            Part::Linear {
                length, pitch, slope, ..
            } => (pitch.abs().at_least(slope.mul_add(length, pitch).abs()), 12.0),
            Part::Rule { rule, pitches, .. } => (
                pitches[..rule.order()]
                    .iter()
                    .fold(0.0_f64, |most, pitch| most.at_least(pitch.abs())),
                real(rule.order().div_ceil(2)) + 6.0,
            ),
        };
        sum += value;
        bound += value.abs() * (own * U + TRUNCATION + 0.35 * U * largest) + U * sum.abs();
    }
    (sum, bound)
}

#[test]
fn spans_follow_their_signals() {
    // A span of a sample, up to an instant within it, is walked as the sample
    // is: its parts follow the signals' laws and tile it. A sample walked in
    // two spans, up to an instant and on from there, the signals taken there,
    // integrates as the sample walked whole, within the three walks' bounds,
    // where none of them is past the budget and the LFO's wave has no jumps,
    // whose instants each walk finds within its phase's error over its step,
    // which its jump would then carry.
    let mut random = Random(0x7370_616e);
    let (mut spans, mut compared, mut worst) = (0, 0, 0.0_f64);
    for _ in 0..120 {
        let rate = random.pick(&[8_000.0, 44_100.0, 48_000.0, 192_000.0]);
        let mut voice = maybe_tuned(&mut random, rate);
        let smooth = matches!(voice.wave, Wave::Triangle | Wave::Sine);
        let (mut whole, mut first, mut second) = (
            Parts::new(256).expect("memory"),
            Parts::new(256).expect("memory"),
            Parts::new(256).expect("memory"),
        );
        for n in 1..=60 {
            let from = Instant::at(n - 1);
            let length = random.pick(&[0.5, 0.25, 1e-9, 1.0 - 1e-12, 0.0]) + random.uniform(0.0, 0.1);
            let length = length.clamp(1e-12, 1.0 - 1e-12);
            sample(&mut whole, from, &voice.signals());
            span(&mut first, from, length, &voice.signals());
            checked_over(&first, from, length, &voice);
            let at = from.after(length).expect("within the sample");
            let rest = voice.clone_at(at);
            span(&mut second, at, 1.0 - length, &rest.signals());
            let limits = [&whole, &first, &second].map(|parts| parts.len() >= 256);
            let periodic = [&whole, &first, &second]
                .iter()
                .any(|parts| parts.iter().any(|part| part.periods() > 1.0));
            if smooth && !limits.contains(&true) && !periodic {
                let ((a, a_bound), (b, b_bound), (c, c_bound)) =
                    (increment_of(&first), increment_of(&second), increment_of(&whole));
                // Each walk's λ lies within the voice's tolerance of the
                // signals' laws, which moves an increment by ln 2 times it
                // relatively; a glissando's steps, at instants that each walk
                // finds within u of a sample, carry a twelfth of an octave
                // over that; and τ and 1 − τ round within u each, moving the
                // two spans' sum by the integrand's largest value times 2u.
                let tolerance = [0.0, 0.5, 1.0 - 1e-9]
                    .map(|x| voice.at(from.after(x).expect("within the sample")).2)
                    .into_iter()
                    .fold(0.0, f64::at_least);
                let largest = [&whole, &first, &second]
                    .iter()
                    .flat_map(|parts| parts.iter().map(|part| part.increment(1.0, 0.0, false) / part.length()))
                    .fold(0.0, f64::at_least);
                let bound = a_bound
                    + b_bound
                    + c_bound
                    + U * (a + b).abs()
                    + 2.0 * core::f64::consts::LN_2 * tolerance * (a.abs() + b.abs() + c.abs())
                    + 8.0 * U * largest;
                let error = ((a + b) - c).abs();
                assert!(
                    error <= bound,
                    "sample {n}, span {length}: {a} + {b} against {c}, error {error:e} > {bound:e}"
                );
                worst = worst.at_least(error / bound);
                compared += 1;
            }
            spans += 1;
            advance(
                &mut voice.envelope,
                &voice.parameters,
                &mut voice.portamento,
                Instant::at(n),
                voice.sample_rate,
            );
            voice.touch(&mut random, Instant::at(n));
        }
    }
    println!("spans: {spans} spans, {compared} compared with their samples, the worst {worst:.3} of its bound");
    assert!(compared > 1500, "{compared} samples compared");
}

#[test]
fn a_swinging_key_never_holds_still() {
    // A pitch envelope at rest, no portamento and a sine LFO: the level's key
    // under `scaling.key = pitch` is one piece over the sample, with neither a
    // slope nor a glide, which the LFO swings; it does not hold still, so that
    // an envelope driven at it never takes its closed form. Without the LFO's
    // depth it holds still at the base and the bend.
    let rate = 48_000.0;
    let start = Instant::at(0);
    let parameters = peg::Parameters {
        rates: [99.0; 4],
        levels: [50.0; 4],
    };
    let envelope = PitchEnvelope::new(&parameters, start);
    let mut lfo = Lfo::new(start, 60.0, rate, 7, 0);
    lfo.key_on(start, true, 0.0, rate);
    let signals = |depth: f64| Signals {
        pitch_envelope: envelope,
        pitch_parameters: &parameters,
        portamento: Portamento::Still,
        place: Place::from(60.0),
        through: None,
        lfo: &lfo,
        wave: Wave::Sine,
        sensitivity: pitch_sensitivity(7.0),
        depth,
        tremolo: None,
        controllers: Depths::NONE,
        hands: None,
        sample_rate: rate,
        highest: 14.0,
    };
    let mut keys = Keys::new(64).expect("memory");
    keys.pitch_walk(Instant::at(100), 52.75, -1.5, &signals(99.0));
    let pieces = keys.pieces().expect("the walk's pieces");
    assert!(
        pieces.len() == 1 && pieces[0].key.swing.is_some() && pieces[0].key.slope == 0.0,
        "{pieces:?}"
    );
    assert_eq!(keys.still(), None);
    keys.pitch_walk(Instant::at(100), 52.75, -1.5, &signals(0.0));
    assert_eq!(keys.still(), Some(51.25));
}

#[test]
fn a_pitch_envelope_that_never_arrives_moves_the_pitch_and_the_rates_key() {
    // Toward a level so far beyond the scale that no instant counts the samples to it: over
    // each sample its pitch is a line at its slope, as are the keys that follow it.
    let (from, rate) = (Instant::at(1000), 48_000.0);
    for target in [1e300, -1e300] {
        let parameters = peg::Parameters {
            rates: [70.0, 99.0, 99.0, 99.0],
            levels: [target, 50.0, 50.0, 50.0],
        };
        let mut voice = Voice {
            envelope: PitchEnvelope::new(&parameters, Instant::at(0)),
            parameters,
            portamento: Portamento::Still,
            lfo: Lfo::new(Instant::at(0), 0.0, rate, 7, 0),
            wave: Wave::Sine,
            sensitivity: 0.0,
            depth: 0.0,
            controllers: controllers(&[]),
            moving: None,
            tremolo: None,
            tuned: None,
            sample_rate: rate,
        };
        voice.envelope.key_on(Instant::at(0), &parameters, rate);
        let (slope, start) = (voice.envelope.slope(), voice.envelope.level(from));
        assert!(slope.abs() > 1e-6 && voice.envelope.corner().is_none());
        let mut parts = Parts::new(256).expect("memory");
        sample(&mut parts, from, &voice.signals());
        assert_eq!(parts.len(), 1);
        assert_eq!(checked(&parts, from, &voice), 1);
        assert!(!parts.still());
        let Some(Part::Linear { pitch, slope: line, .. }) = parts.get(0) else {
            panic!("a line")
        };
        assert!(near(pitch, start, 8.0) && near(line, slope, 8.0));
        let mut keys = Keys::new(8).expect("memory");
        keys.walk(from, 60.0, voice.envelope, &parameters, Portamento::Still, rate);
        assert_eq!(keys.still(), None);
        let pieces = keys.pieces().expect("the walk's pieces");
        assert_eq!(pieces.len(), 1);
        assert!(near(pieces[0].key.slope, 12.0 * slope, 8.0));
        keys.pitch_walk(from, 60.0, 0.0, &voice.signals());
        assert_eq!(keys.still(), None);
    }
}

#[test]
fn pitch_keys_follow_their_signals() {
    // The level's key under `scaling.key = pitch` over samples of random
    // voices (MATH §2.6): a base plus twelve keys an octave of the pitch that
    // the pitch envelope, the portamento and the LFO move, plus the bend,
    // against the signals' own laws at interior instants of its pieces, which
    // tile the sample, with a swing where a sine moves it or a fade moves a
    // triangle's or a saw's depth; past the budget, the key at the rule's
    // instants of its equal parts.
    let mut random = Random(0x7069_7463);
    let (base, bend) = (52.75, -1.5);
    let (mut pieces, mut swings, mut rules, mut leaps, mut worst) = (0, 0, 0, 0, 0.0_f64);
    for _ in 0..150 {
        let rate = random.pick(&[8_000.0, 44_100.0, 48_000.0, 192_000.0]);
        let mut voice = maybe_tuned(&mut random, rate);
        let mut keys = Keys::new(64).expect("memory");
        for n in 1..=120 {
            let from = Instant::at(n - 1);
            keys.pitch_walk(from, base, bend, &voice.signals());
            // The key takes λ from the same signals' laws as the walk's parts,
            // in keys: twelve times their tolerance (Voice::at), and the
            // products by 12 and the sums with the base and the bend within 4u
            // of the key on either side.
            let check = |at: Instant, got: f64| {
                let (pitch, _, tolerance) = voice.at(at);
                let expected = 12.0_f64.mul_add(pitch, base) + bend;
                let bound = 12.0 * tolerance + 8.0 * U * expected.abs().at_least(64.0);
                assert!((got - expected).abs() <= bound, "sample {n}: {got} against {expected}");
                (got - expected).abs() / bound
            };
            if let Some(walked) = keys.pieces() {
                // It jumps where the pitch does, at an edge, a glissando's step or the bend's.
                let mut splits = Vec::new();
                discontinuities(from, &voice.signals(), 64, |discontinuity| {
                    splits.push((discontinuity.samples, discontinuity.split));
                });
                for piece in walked {
                    let split = splits.iter().find(|(samples, _)| (samples - piece.start).abs() <= 1e-9);
                    let expected = split.is_some_and(|(_, split)| split.jumps());
                    assert_eq!(piece.jumps, expected, "sample {n} at {}", piece.start);
                    leaps += usize::from(piece.jumps);
                }
                // A key that the LFO swings never holds still.
                if walked.iter().any(|piece| piece.key.swing.is_some()) {
                    assert_eq!(keys.still(), None, "sample {n}");
                }
                let mut covered = 0.0;
                for piece in walked {
                    swings += usize::from(piece.key.swing.is_some());
                    covered += piece.length;
                    // A sliver between two corners as near as their roundings, one of which
                    // may be a step of the bend.
                    if voice.moving.is_some() && piece.length < 1e-10 {
                        continue;
                    }
                    for share in [0.25, 0.5, 0.75] {
                        let x = share * piece.length;
                        let at = from.after(piece.start + x).expect("within the sample");
                        worst = worst.at_least(check(at, piece.key.at(x)));
                    }
                }
                let count = f64::from(u32::try_from(walked.len()).expect("few"));
                assert!((covered - 1.0).abs() <= 8.0 * U * count, "{covered}");
                pieces += walked.len();
            } else {
                let nodes = keys.nodes();
                assert_eq!(nodes.len(), 64, "the rule's parts");
                for (index, nodes) in (0_u32..).zip(nodes) {
                    let boundary = |index: u32| if index >= 64 { 1.0 } else { f64::from(index) / 64.0 };
                    let part = boundary(index + 1) - boundary(index);
                    for (node, instant) in nodes.iter().zip(gauss_instants(Rule::THREE, part)) {
                        let at = from.after(boundary(index) + instant).expect("within the sample");
                        worst = worst.at_least(check(at, *node));
                    }
                }
                rules += 1;
            }
            advance(
                &mut voice.envelope,
                &voice.parameters,
                &mut voice.portamento,
                Instant::at(n),
                voice.sample_rate,
            );
            voice.touch(&mut random, Instant::at(n));
        }
    }
    println!(
        "pitch keys: {pieces} pieces, {swings} of them swung, {rules} samples of the rule, the worst {worst:.3} of its bound"
    );
    assert!(
        swings > 500 && rules > 100 && leaps > 100,
        "{swings} swung, {rules} samples of the rule, {leaps} that start at a jump"
    );
}

/// The rates' key under `scaling.rate_key = frequency` at an instant by the signals' own laws
/// (MATH §2.6): the key of 12-TET's scale at the pitch of k′ with twelve keys an octave of the
/// pitch envelope's level and of the interval from there to where the portamento has the
/// note, a glide's in its tuning; with the bound of a piece's difference from it, twelve
/// times that of [`Voice::at`]'s terms, and the products by 12 and the sums within 8u of it.
fn rates_key_at(voice: &Voice, at: Instant) -> (f64, f64) {
    let taken = voice.clone_at(at);
    // The bend and the per-note pitch where they go to, and those at rest: neither is in it.
    let resting = Voice {
        tuned: voice.tuned.clone().map(|tuned| Box::new(Tuned { rest: 0.0, ..*tuned })),
        ..taken.clone()
    };
    let shifted = resting.shifted(&taken.portamento, [[0.0; 2]; 2], at, at);
    let (level, measured) = (taken.envelope.level(at), voice.place().measured());
    let key = 12.0_f64.mul_add(level + shifted.porta[0], measured);
    let magnitude = level.abs() + 2.0 * shifted.porta[0].abs() + 0.25 + shifted.magnitude;
    let speeds = taken.envelope.slope().abs() + shifted.speed;
    let octaves = 64.0 * U * magnitude + 8.0 * U * (elapsed(at) + 1.0) * speeds;
    (key, 12.0 * octaves + 8.0 * U * key.abs().at_least(64.0))
}

#[test]
fn rates_keys_follow_their_signals() {
    // The rates' key over samples of random voices whose glides take them through octaves,
    // or through the keys of a drawn tuning, against the signals' own laws at interior
    // instants of its pieces, which tile the sample; past the budget, the key at the rule's
    // instants of its equal parts.
    let mut random = Random(0x7261_7465_736B);
    let (mut pieces, mut tuned, mut rules, mut worst) = (0, 0, 0, 0.0_f64);
    for scenario in 0..400 {
        let rate = random.pick(&[8_000.0, 44_100.0, 48_000.0, 192_000.0]);
        let mut voice = maybe_tuned(&mut random, rate);
        // One in four within a budget that a key passed uses up.
        let budget = if scenario % 4 == 0 { 1 } else { 64 };
        let mut keys = Keys::new(budget).expect("memory");
        for n in 1..=300 {
            let from = Instant::at(n - 1);
            keys.walk(
                from,
                voice.place(),
                voice.envelope,
                &voice.parameters,
                voice.portamento,
                rate,
            );
            let check = |at: Instant, got: f64| {
                let (expected, bound) = rates_key_at(&voice, at);
                let error = (got - expected).abs();
                assert!(
                    error <= bound,
                    "{scenario}, sample {n}, {at:?}: {got} against {expected}: {error:e} > {bound:e}"
                );
                error / bound
            };
            if let Some(walked) = keys.pieces() {
                let mut covered = 0.0;
                for piece in walked {
                    covered += piece.length;
                    for share in [0.25, 0.5, 0.75] {
                        let x = share * piece.length;
                        let at = from.after(piece.start + x).expect("within the sample");
                        worst = worst.at_least(check(at, piece.key.at(x)));
                    }
                }
                let count = f64::from(u32::try_from(walked.len()).expect("few"));
                assert!((covered - 1.0).abs() <= 8.0 * U * count, "{covered}");
                pieces += walked.len();
                tuned += if voice.tuned.is_some() { walked.len() - 1 } else { 0 };
            } else {
                let nodes = keys.nodes();
                let count = u32::try_from(budget).expect("few");
                assert_eq!(nodes.len(), usize::try_from(budget).expect("few"));
                for (index, nodes) in (0..count).zip(nodes) {
                    let boundary = |index: u32| f64::from(index) / f64::from(count);
                    let part = boundary(index + 1) - boundary(index);
                    for (node, instant) in nodes.iter().zip(gauss_instants(Rule::THREE, part)) {
                        let at = from.after(boundary(index) + instant).expect("within the sample");
                        worst = worst.at_least(check(at, *node));
                    }
                }
                rules += 1;
            }
            advance(
                &mut voice.envelope,
                &voice.parameters,
                &mut voice.portamento,
                Instant::at(n),
                voice.sample_rate,
            );
        }
    }
    println!(
        "rates' keys: {pieces} pieces, {tuned} of them split in a tuning, {rules} samples of the rule, the worst \
         {worst:.3} of its bound"
    );
    assert!(
        tuned > 300 && rules > 50,
        "{tuned} split in a tuning, {rules} samples of the rule"
    );
}

#[test]
fn a_span_walks_the_lfo_cells_within_it() {
    // A sample and hold whose sample holds some 300 values, past a budget of
    // 256, and a span of half the sample, which holds some 150: the sample
    // takes the rule on equal parts, and the span is walked, each of its
    // values a part. The sample and hold, whose every period has a value of
    // its own, is the one wave whose whole periods are not taken together.
    let rate = 48_000.0;
    let start = Instant::at(0);
    let parameters = peg::Parameters {
        rates: [99.0; 4],
        levels: [50.0; 4],
    };
    let at_speed = |speed: f64| {
        let mut lfo = Lfo::new(start, speed, rate, 7, 0);
        lfo.key_on(start, true, 0.0, rate);
        lfo
    };
    // The speed at which a sample holds 300 values, 300 turns, found by
    // bisection, the step rising with the speed.
    let (mut low, mut high) = (0.0, 1e30);
    for _ in 0..200 {
        let middle = f64::midpoint(low, high);
        if at_speed(middle).step() < 300.0 {
            low = middle;
        } else {
            high = middle;
        }
    }
    let voice = Voice {
        envelope: PitchEnvelope::new(&parameters, start),
        parameters,
        portamento: Portamento::Still,
        lfo: at_speed(high),
        wave: Wave::SampleAndHold,
        sensitivity: pitch_sensitivity(7.0),
        depth: 99.0,
        controllers: controllers(&[]),
        moving: None,
        tremolo: None,
        tuned: None,
        sample_rate: rate,
    };
    let mut parts = Parts::new(256).expect("memory");
    sample(&mut parts, start, &voice.signals());
    assert_eq!(parts.len(), 256, "the sample past the budget");
    span(&mut parts, start, 0.5, &voice.signals());
    let count = checked_over(&parts, start, 0.5, &voice);
    assert!((140..256).contains(&count), "{count} parts in the span");
}

#[test]
fn a_pitch_holds_still_over_a_span_of_one_piece_without_a_slope() {
    // A span's pitch holds still where its walk takes one piece on which it is a
    // line without a slope: at rest, between two edges of a square, and where the
    // LFO has no depth; not where the pitch envelope moves over the whole span,
    // which is one piece too, where an edge splits it, where a sine moves it, nor
    // past the budget.
    let rate = 48_000.0;
    let start = Instant::at(0);
    let rest = peg::Parameters {
        rates: [99.0; 4],
        levels: [50.0; 4],
    };
    let rising = peg::Parameters {
        rates: [40.0; 4],
        levels: [80.0, 80.0, 80.0, 50.0],
    };
    let voice = |parameters: peg::Parameters, wave: Wave, depth: f64, speed: f64| {
        let mut envelope = PitchEnvelope::new(&parameters, start);
        envelope.key_on(start, &parameters, rate);
        let mut lfo = Lfo::new(start, speed, rate, 7, 0);
        lfo.key_on(start, true, 0.0, rate);
        Voice {
            envelope,
            parameters,
            portamento: Portamento::Still,
            lfo,
            wave,
            sensitivity: pitch_sensitivity(7.0),
            depth,
            controllers: controllers(&[]),
            moving: None,
            tremolo: None,
            tuned: None,
            sample_rate: rate,
        }
    };
    // The sample in which the square's half turn lies, at SPEED 60.
    let square = voice(rest, Wave::Square, 99.0, 60.0);
    let edge = whole((0.5 / square.lfo.step()).floor());
    let mut parts = Parts::new(16).expect("memory");
    for (name, voice, from, pieces, still) in [
        ("at rest", voice(rest, Wave::Sine, 0.0, 60.0), 100, 1, true),
        ("a square's level", square.clone_at(start), edge - 1, 1, true),
        ("a square's edge", square, edge, 2, false),
        (
            "a pitch envelope's slope",
            voice(rising, Wave::Sine, 0.0, 60.0),
            100,
            1,
            false,
        ),
        ("a sine", voice(rest, Wave::Sine, 99.0, 60.0), 100, 1, false),
    ] {
        sample(&mut parts, Instant::at(from), &voice.signals());
        assert!(parts.walked(), "{name}: walked");
        assert_eq!(parts.len(), pieces, "{name}: its pieces");
        assert_eq!(parts.still(), still, "{name}");
    }
    // Past the budget of 16 pieces: a sample and hold of some 28 values a sample.
    let fast = voice(rest, Wave::SampleAndHold, 0.0, 12_000.0);
    assert!(fast.lfo.step() > 16.0, "{} turns a sample", fast.lfo.step());
    sample(&mut parts, start, &fast.signals());
    assert!(!parts.walked() && !parts.still(), "past the budget");
}

#[test]
fn walks_meet_every_edge() {
    // The LFO's waves of corners and edges at audio rates and their scales'
    // full depth, from none in a sample to a few, below two turns of the LFO a
    // sample, where no whole periods are taken together: each sample's
    // pieces meet them all, each its own part.
    let mut random = Random(0x6564_6765);
    let mut edges = 0;
    for scenario in 0..48 {
        let rate = [8_000.0, 22_050.0, 48_000.0][scenario % 3];
        let wave = [Wave::Triangle, Wave::SawDown, Wave::SawUp, Wave::Square][scenario / 3 % 4];
        let speed = random.pick(&[300.0, 700.0, 1000.0, 1100.0]);
        let start = Instant::at(0);
        let parameters = peg::Parameters {
            rates: [99.0; 4],
            levels: [50.0; 4],
        };
        let mut lfo = Lfo::new(start, speed, rate, random.next(), 0);
        lfo.key_on(start, true, 0.0, rate);
        let voice = Voice {
            envelope: PitchEnvelope::new(&parameters, start),
            parameters,
            portamento: Portamento::Still,
            lfo,
            wave,
            sensitivity: pitch_sensitivity(7.0),
            depth: 99.0,
            controllers: controllers(&[]),
            moving: None,
            tremolo: None,
            tuned: None,
            sample_rate: rate,
        };
        let mut parts = Parts::new(256).expect("memory");
        for n in 1..=400 {
            let from = Instant::at(n - 1);
            sample(&mut parts, from, &voice.signals());
            edges += checked(&parts, from, &voice) - 1;
        }
    }
    println!("edges: {edges}");
    assert!(edges > 10_000, "{edges} corners and edges");
}

#[test]
fn walks_follow_the_delay() {
    // The LFO's delay through its stages, at a depth that its sum leaves
    // below 255/256 and one beyond the scale, whose part beyond it passes the
    // saturation, the delay restarted by a key-on during its rise and changed
    // during it, a rise within a sample, and the depth's corner reached within
    // a rise: the walk's pieces end where the stages and the corner do.
    let mut random = Random(0x0064_656c_6179);
    let (mut rising, mut cornered) = (0, 0);
    for scenario in 0..36 {
        let rate = [8_000.0, 48_000.0, 192_000.0][scenario % 3];
        let wave = [Wave::Triangle, Wave::Sine, Wave::SawUp, Wave::Square][scenario / 3 % 4];
        let delay = random.pick(&[1e-4, 0.01, 0.05, 0.3]);
        let start = Instant::at(0);
        let parameters = peg::Parameters {
            rates: [99.0; 4],
            levels: [50.0; 4],
        };
        let mut lfo = Lfo::new(start, random.pick(&[35.0, 99.0, 300.0]), rate, random.next(), 0);
        lfo.key_on(start, true, delay, rate);
        let wheel = Source {
            position: random.uniform(0.2, 0.9),
            range: 99.0,
        };
        let mut voice = Voice {
            envelope: PitchEnvelope::new(&parameters, start),
            parameters,
            portamento: Portamento::Still,
            lfo,
            wave,
            sensitivity: pitch_sensitivity(7.0),
            depth: random.pick(&[60.0, 200.0]),
            controllers: controllers(&[wheel]),
            moving: None,
            tremolo: None,
            tuned: None,
            sample_rate: rate,
        };
        let mut parts = Parts::new(256).expect("memory");
        let length = if rate > 100_000.0 { 3000 } else { 900 };
        let mut changed = false;
        for n in 1..=length {
            let from = Instant::at(n - 1);
            sample(&mut parts, from, &voice.signals());
            checked(&parts, from, &voice);
            let fading = voice.lfo.fading(from);
            if fading.rise.is_none() && fading.full.is_some_and(|full| full < 1.0) {
                rising += 1;
            }
            if parts.len() > 1 && fading.full.is_some() && voice.depth < 100.0 {
                cornered += 1;
            }
            if n == length / 3 {
                // A key-on during the rise restarts the delay from 0.
                voice.lfo.key_on(Instant::at(n), false, delay, rate);
            }
            if !changed && n > length / 3 && fading.rise.is_none() && fading.full.is_some() {
                // A change of DELAY during the rise carries over the share of
                // it that has passed (MATH §6.5).
                voice
                    .lfo
                    .set_delay(Instant::at(n), random.pick(&[0.02, 0.1, 0.3]), rate);
                changed = true;
            }
        }
    }
    println!("delays: {rising} samples in which a rise ends, {cornered} split during a rise");
    assert!(
        rising > 30 && cornered > 30,
        "{rising} rises ending, {cornered} samples split"
    );
}

#[test]
fn a_sample_past_the_budget_takes_the_rule_on_equal_parts() {
    // A sample and hold that draws thousands of values in a sample.
    let rate = 48_000.0;
    let start = Instant::at(0);
    let parameters = peg::Parameters {
        rates: [99.0; 4],
        levels: [50.0; 4],
    };
    let mut lfo = Lfo::new(start, 2_000_000.0, rate, 7, 0);
    lfo.key_on(start, true, 0.0, rate);
    let voice = Voice {
        envelope: PitchEnvelope::new(&parameters, start),
        parameters,
        portamento: Portamento::Still,
        lfo,
        wave: Wave::SampleAndHold,
        sensitivity: pitch_sensitivity(7.0),
        depth: 99.0,
        controllers: controllers(&[]),
        moving: None,
        tremolo: None,
        tuned: None,
        sample_rate: rate,
    };
    assert!(voice.lfo.step() > 1000.0);
    let mut parts = Parts::new(16).expect("memory");
    sample(&mut parts, start, &voice.signals());
    assert_eq!(parts.len(), 16);
    assert!(!parts.walked() && !parts.summed(), "the fallback's parts");
    let mut covered = 0.0;
    for part in parts.iter() {
        let Part::Rule { length, rule, .. } = part else {
            panic!("the rule's parts")
        };
        assert_eq!(rule, Rule::THREE, "the fallback's rule");
        assert!((length - 1.0 / 16.0).abs() <= U, "{length}");
        covered += length;
    }
    assert_eq!(covered, 1.0);
    checked(&parts, start, &voice);
    // Just below the step at which the phase stands still, 2⁵³ turns a
    // sample, the sample and hold's values lie closer than binary64 tells its
    // phases apart: the walk takes the rule's equal parts at once.
    let mut fast = Lfo::new(start, 1.9e11, rate, 7, 0);
    fast.key_on(start, true, 0.0, rate);
    assert!((1_125_899_906_842_624.0..9_007_199_254_740_992.0).contains(&fast.step()));
    let mut near = Voice {
        envelope: PitchEnvelope::new(&voice.parameters, start),
        parameters: voice.parameters,
        portamento: Portamento::Still,
        lfo: fast,
        wave: Wave::SampleAndHold,
        sensitivity: voice.sensitivity,
        depth: 99.0,
        controllers: controllers(&[]),
        moving: None,
        tremolo: None,
        tuned: None,
        sample_rate: rate,
    };
    sample(&mut parts, start, &near.signals());
    assert!(
        parts.len() == 16 && parts.iter().all(|part| matches!(part, Part::Rule { .. })),
        "{:?}",
        parts.get(0)
    );
    assert!(!parts.walked(), "the fallback at once");
    // A triangle and a square there take their whole periods together, some
    // 7·10¹⁵ of them, on a few parts: ∫2^(Aℓ) over the sample is the mean
    // over a period, (2^A − 2^(−A))/(2A ln 2) for the triangle, whose ℓ runs
    // evenly over [−1, 1], and (2^A + 2^(−A))/2 for the square, but for what
    // is left past the whole periods, less than a period, 2T·2^A at most. The
    // periods' shift log₂ N, some 52.6, rounds within u of it and its sum with
    // λ within u of that, which moves the increment by ln 2·u·2·53, beside the
    // closed form's 12u and the shift's own bound, u(9 + 2·52.6), times ln 2.
    let depth = near.sensitivity * modulation(near.depth, 1.0, near.controllers).value;
    let period = 1.0 / near.lfo.step();
    for (wave, mean) in [
        (
            Wave::Triangle,
            (exp2(depth) - exp2(-depth)) / (2.0 * depth * core::f64::consts::LN_2),
        ),
        (Wave::Square, f64::midpoint(exp2(depth), exp2(-depth))),
    ] {
        near.wave = wave;
        sample(&mut parts, start, &near.signals());
        assert!(parts.len() <= 6, "{} parts", parts.len());
        assert!(parts.iter().any(|part| part.periods() > 1e15));
        assert!(parts.walked() && parts.summed(), "whole periods walked");
        let increment = parts.increment(1.0, 0.0, false);
        let bound = core::f64::consts::LN_2 * U * (2.0 * 53.0 + 9.0 + 2.0 * 52.6) * mean + 12.0 * U * mean;
        assert!(
            (increment - mean).abs() <= bound + 2.0 * period * exp2(depth),
            "{wave:?}: {increment} against {mean}"
        );
    }
    // The same LFO at its speed on the scale walks the sample exactly.
    let mut slow = voice;
    slow.lfo = Lfo::new(start, 99.0, rate, 7, 0);
    sample(&mut parts, start, &slow.signals());
    assert_eq!(parts.len(), 1);
    assert!(parts.walked() && !parts.summed(), "a piece walked alone");
}

/// A voice of `whole_periods_integrate_as_their_spans`, and the turns that its
/// LFO makes a sample: each wave of a corner, an edge or none at 8, 48 and
/// 192 kHz, a fade's rise over its first samples or none, the pitch envelope
/// moving or still.
fn periodic_voice(random: &mut Random, scenario: usize) -> (Voice, f64) {
    let rate = [8_000.0, 48_000.0, 192_000.0][scenario % 3];
    let wave = [Wave::Triangle, Wave::SawDown, Wave::SawUp, Wave::Square, Wave::Sine][scenario / 3 % 5];
    let fading = scenario / 15 % 2 == 1;
    let moving = scenario / 30 % 2 == 1;
    let start = Instant::at(0);
    let parameters = peg::Parameters {
        rates: if moving { [60.0, 99.0, 99.0, 99.0] } else { [99.0; 4] },
        levels: if moving { [70.0, 50.0, 50.0, 50.0] } else { [50.0; 4] },
    };
    let mut envelope = PitchEnvelope::new(&parameters, start);
    if moving {
        envelope.key_on(start, &parameters, rate);
    }
    // The speed at which a sample holds so many turns, by bisection.
    let turns = random.uniform(2.0, 800.0);
    let seed = random.next();
    let at_speed = |speed: f64| Lfo::new(start, speed, rate, seed, 0);
    let (mut low, mut high) = (0.0, 1e30);
    for _ in 0..200 {
        let middle = f64::midpoint(low, high);
        if at_speed(middle).step() < turns {
            low = middle;
        } else {
            high = middle;
        }
    }
    let mut lfo = at_speed(high);
    // A delay whose rise runs over the first samples: 0.001 waits some 38 μs
    // and rises over as long.
    lfo.key_on(start, true, if fading { 0.001 } else { 0.0 }, rate);
    let voice = Voice {
        envelope,
        parameters,
        portamento: Portamento::Still,
        lfo,
        wave,
        sensitivity: pitch_sensitivity(random.pick(&[3.0, 7.0])),
        depth: random.pick(&[40.0, 99.0]),
        controllers: controllers(&[]),
        moving: None,
        tremolo: None,
        tuned: None,
        sample_rate: rate,
    };
    (voice, turns)
}

#[test]
fn whole_periods_integrate_as_their_spans() {
    // An LFO of each wave that turns from 2 to 800 times a sample, at a depth
    // that holds and at one that a fade moves, with the pitch envelope still
    // and moving: the sample's parts, its whole periods taken together, are
    // few, and their increment is that of the sample walked in spans of 3/4
    // of a period each, none of which holds two periods, within the walks'
    // bounds and that of the periods' shift.
    let mut random = Random(0x7065_7269_6f64);
    let mut compared = 0;
    let mut worst = 0.0_f64;
    for scenario in 0..120 {
        let (mut voice, turns) = periodic_voice(&mut random, scenario);
        let wave = voice.wave;
        let (mut whole, mut parts) = (Parts::new(256).expect("memory"), Parts::new(256).expect("memory"));
        for n in 1..=12_u64 {
            let from = Instant::at(n - 1);
            sample(&mut whole, from, &voice.signals());
            let periodic = whole.iter().any(|part| part.periods() > 1.0);
            assert!(whole.len() <= 64, "{} parts", whole.len());
            if periodic {
                // The spans, each 3/4 of a period, from the signals at their
                // starts.
                let period = 1.0 / voice.lfo.step();
                let piece = 0.75 * period;
                // The spans' increments summed by two-sums, so that the sum
                // adds no rounding of the first order.
                // Their boundaries are k times 3/4 of a period, rounded, and their
                // lengths the differences, which are exact, so that they tile
                // the sample exactly.
                let (mut total, mut low, mut bound, mut largest) = (0.0, 0.0, 0.0, 0.0_f64);
                let boundary = |k: u32| (f64::from(k) * piece).at_most(1.0);
                let mut k = 0;
                while boundary(k) < 1.0 {
                    let at = boundary(k);
                    let length = boundary(k + 1) - at;
                    k += 1;
                    let instant = from.after(at).expect("within the sample");
                    let rest = voice.clone_at(instant);
                    span(&mut parts, instant, length, &rest.signals());
                    assert!(parts.iter().all(|part| part.periods() < 2.0));
                    let (value, value_bound) = increment_of(&parts);
                    let (sum, error) = two_sum(total, value);
                    total = sum;
                    low += error;
                    bound += value_bound;
                    largest = largest.at_least(value / length);
                }
                total += low;
                let (value, value_bound) = increment_of(&whole);
                // The periods' shift: log₂ S within u(9 + 2|log₂ S| +
                // |Nz|), z's roundings 3u(|Nz| + 1.45) more, the wave's error,
                // 21u for a sine, times (N − 1)|A′|/s; |Nz| at most (|b| +
                // |A′|) over the sample's whole periods, A′ at most σ·D over
                // the rise's length, and |log₂ S| at most log₂ N + |Nz| + 1.
                let slope = voice.envelope.slope().abs();
                let fading_at = voice.lfo.fading(from);
                let full = voice.sensitivity * modulation(voice.depth, 1.0, voice.controllers).value;
                let depth_slope = if fading_at.full.is_some() || fading_at.rise.is_some() {
                    full.abs() / fading_at.length.at_least(1e-300)
                } else {
                    0.0
                };
                let nz = slope + depth_slope;
                let log = log2(voice.lfo.step()) + nz + 1.0;
                let shift = U * (9.0 + 2.0 * log + nz + 3.0 * (nz + 1.45) + 2.0 * log) + 21.0 * U * depth_slope;
                // As in `spans_follow_their_signals`: λ's laws evaluated from
                // other anchors, and the spans' bounds rounding apart.
                let tolerance = [0.0, 0.5, 1.0 - 1e-9]
                    .map(|x| voice.at(from.after(x).expect("within the sample")).2)
                    .into_iter()
                    .fold(0.0, f64::at_least);
                let bound = value_bound
                    + bound
                    + U * total.abs()
                    + core::f64::consts::LN_2 * shift * value.abs()
                    + 2.0 * core::f64::consts::LN_2 * tolerance * (value.abs() + total.abs())
                    + 8.0 * U * largest;
                let error = (value - total).abs();
                assert!(
                    error <= bound,
                    "scenario {scenario} ({wave:?}, {turns} turns), sample {n}: {value} against {total}, error {error:e} > {bound:e}"
                );
                worst = worst.at_least(error / bound);
                compared += 1;
            }
            let to = Instant::at(n);
            advance(
                &mut voice.envelope,
                &voice.parameters,
                &mut voice.portamento,
                to,
                voice.sample_rate,
            );
            voice.touch(&mut random, to);
        }
    }
    println!("whole periods: {compared} samples against their spans, the worst {worst:.3} of the bound");
    assert!(compared > 600, "{compared} samples compared");
}

#[test]
fn whole_periods_stay_below_the_highest_pitch() {
    // A triangle of 100.5 turns a sample, its third sample: the walk takes N
    // whole periods together only where the voice's highest constant c, with
    // λ's largest magnitude M and log₂ N, stays below 1023 octaves, so that no
    // operator's pitch reaches it on them, M being the pitch P, the pitch
    // envelope's level with a glide that holds still, the envelope's slope b
    // over the sample and the depth A at its end, the larger: at rest at 0 and
    // at L4 = 99, rising some 0.95 octave a sample, with a glide an octave
    // away at a speed of 0, with A rising as the delay's fade does over
    // the sample, and with a bend on its way, whose slide is a part of M. All 100 periods
    // where c lies 10⁻⁹ octave below 1023 −
    // log₂ 100 − M, fewer 10⁻⁹ above it, or above it by half of P, b, A,
    // the rise of A over the sample or the slide; none where a glide moves.
    let rate = 48_000.0;
    let start = Instant::at(0);
    let from = Instant::at(2);
    let (mut low, mut high) = (0.0, 1e30);
    for _ in 0..200 {
        let middle = f64::midpoint(low, high);
        if Lfo::new(start, middle, rate, 0, 0).step() < 100.5 {
            low = middle;
        } else {
            high = middle;
        }
    }
    let mut parts = Parts::new(256).expect("memory");
    let largest = |parts: &Parts| parts.iter().map(|part| part.periods()).fold(0.0, f64::at_least);
    for (rates, levels, keyed, held, delay, bent) in [
        ([99.0; 4], [50.0; 4], false, 0.0, 0.0, false),
        ([99.0; 4], [99.0; 4], false, 0.0, 0.0, false),
        ([1e6, 99.0, 99.0, 99.0], [99.0, 99.0, 99.0, 50.0], true, 0.0, 0.0, false),
        ([99.0; 4], [50.0; 4], false, -1.0, 0.0, false),
        // A delay that waits some 1.8 samples and rises over as many.
        ([99.0; 4], [50.0; 4], false, 0.0, 0.001, false),
        ([99.0; 4], [50.0; 4], false, 0.0, 0.0, true),
    ] {
        let parameters = peg::Parameters { rates, levels };
        let mut envelope = PitchEnvelope::new(&parameters, start);
        if keyed {
            envelope.key_on(start, &parameters, rate);
        }
        let mut lfo = Lfo::new(start, high, rate, 0, 0);
        if delay > 0.0 {
            lfo.key_on(start, true, delay, rate);
        }
        // From two octaves below where it goes, over so many samples that it all but holds.
        let hand = bent.then(|| {
            let length = 1e14;
            let mut hand = Hand::drawn(&mut common::Random(1), [0.0; 4], length);
            (hand.function.bend_range, hand.function.bend_step) = (12.0, 0.0);
            (hand.bend, hand.per_note) = (Way::still(-1.0), Way::still(0.0));
            hand.bend.turn(start, 1.0, length);
            hand
        });
        let voice = Voice {
            envelope,
            parameters,
            portamento: if held == 0.0 {
                Portamento::Still
            } else {
                Portamento::Glide(Glide::new(start, held, 0.0, Unit::Octaves, rate))
            },
            lfo,
            wave: Wave::Triangle,
            sensitivity: pitch_sensitivity(7.0),
            depth: 99.0,
            controllers: controllers(&[]),
            moving: hand,
            tremolo: None,
            tuned: None,
            sample_rate: rate,
        };
        let slide = voice.given(from, from).slide.abs();
        assert_eq!(slide > 1.9, bent, "{slide}");
        let level = (envelope.level(from) + held).abs();
        let slope = if envelope.corner().is_some_and(|corner| corner > from) {
            envelope.slope().abs()
        } else {
            0.0
        };
        assert_eq!(slope > 0.9, keyed, "{slope}");
        let depth_at = |n: u64| {
            let fade = voice.lfo.fade(Instant::at(n));
            (voice.sensitivity * modulation(voice.depth, fade, voice.controllers).value).abs()
        };
        let (depth, rise) = (depth_at(3), depth_at(3) - depth_at(2));
        assert!(depth > 0.1, "{depth}");
        assert_eq!(rise > 0.1, delay > 0.0, "{rise}");
        // M bounds |λ| over the sample, and is the walk's own at its start,
        // which the walk's sums and the fade's own law round within 10⁻¹² of
        // the test's.
        let magnitude = (level + slope) + (depth + slide);
        let limit = 1023.0 - log2(100.0) - magnitude;
        let beyond = [2e-9, level, slope, depth, rise, slide]
            .into_iter()
            .filter(|term| *term > 0.0)
            .map(|term| (limit + term / 2.0, false));
        for (highest, all) in [(14.0, true), (limit - 1e-9, true)].into_iter().chain(beyond) {
            let mut signals = voice.signals();
            signals.highest = highest;
            sample(&mut parts, from, &signals);
            for part in parts.iter().filter(|part| part.periods() > 1.0) {
                assert!(
                    (highest + magnitude) + log2(part.periods()) <= 1023.0 + 1e-12,
                    "the highest constant {highest}: {} periods",
                    part.periods()
                );
            }
            assert_eq!(largest(&parts) >= 100.0, all, "the highest constant {highest}");
        }
        if !keyed && held == 0.0 && delay == 0.0 && !bent {
            let mut gliding = voice.clone();
            let kappa = portamento::speed(99.0).expect("a glide");
            gliding.portamento = Portamento::Glide(Glide::new(start, 1.0, kappa, Unit::Octaves, rate));
            sample(&mut parts, from, &gliding.signals());
            assert_eq!(largest(&parts), 1.0, "a glide");
        }
    }
}

#[test]
fn the_side_after_an_instant_follows_the_signals() {
    // The first piece of the walk from an instant gives λ there and its slope
    // on the side after it, as the signals' own laws give them (MATH §10.10).
    let mut random = Random(0x0061_6674_6572);
    let (mut checked, mut near, mut none, mut worst) = (0, 0, 0, 0.0_f64);
    for _ in 0..120 {
        let rate = random.pick(&[8_000.0, 44_100.0, 48_000.0, 192_000.0]);
        let voice = maybe_tuned(&mut random, rate);
        let signals = voice.signals();
        for n in 0..400_u64 {
            for fraction in [0.0, random.uniform(0.0, 1.0)] {
                let at = Instant::new(n * 5, fraction).expect("a fraction below 1");
                let Some(piece) = first(at, &signals, 256) else {
                    none += 1;
                    continue;
                };
                let moving = piece.jet(0.0);
                let (pitch, fixed, tolerance) = voice.at(at);
                let (slope, fixed_slope, bound, close) = voice.slope_at(at);
                if close {
                    near += 1;
                    continue;
                }
                for (name, got, expected, limit) in [
                    ("λ", moving.pitch, pitch, tolerance),
                    ("the fixed mode's λ", moving.fixed, fixed, tolerance),
                    ("the moved part", moving.motion, pitch - fixed, 2.0 * tolerance),
                    ("λ's slope", moving.slope, slope, bound),
                    ("the fixed mode's slope", moving.fixed_slope, fixed_slope, bound),
                    ("the moved part's slope", moving.moved, slope - fixed_slope, bound),
                ] {
                    let error = (got - expected).abs();
                    assert!(
                        error <= limit,
                        "{name} at {at:?}: {got:e} against {expected:e}: {error:e} > {limit:e}"
                    );
                    if limit > 0.0 {
                        worst = worst.at_least(error / limit);
                    }
                }
                checked += 1;
            }
        }
    }
    println!("{checked} instants, {near} near a corner, {none} past the budget, the worst {worst:.3} of the bound");
    assert!(
        checked > 50_000 && none > 0,
        "{checked} instants, {none} past the budget"
    );
}

/// λ and its slope at an instant on one side of it, by the signals' own laws
/// (MATH §10.10), with the bounds of a piece's differences from them, and what
/// marks the side.
struct Sided {
    /// λ in the ratio mode.
    pitch: f64,
    /// λ in the fixed mode, the LFO's pitch.
    fixed: f64,
    /// λ's slope a sample.
    slope: f64,
    /// The fixed mode's.
    fixed_slope: f64,
    /// The bound of the difference between a piece's λ there and these.
    value_bound: f64,
    /// The bound of the difference between a piece's slope there and these.
    slope_bound: f64,
    /// λ's curvature a sample squared: a glide's ρ²(|G| + 1/4) with the sign of
    /// its offset, and 2A′ℓ′ + Aℓ″.
    curvature: f64,
    /// The bound of the difference between a piece's curvature there and this.
    curvature_bound: f64,
    /// The LFO's cell on the side, counted on from its start: its half turns
    /// for the triangle and the square, its turns for the saws and the sample
    /// and hold, 0 for the sine or a phase that stands still.
    cell: u64,
    /// The glissando's key heard on the side, in keys from its target, 0
    /// without one.
    heard: f64,
    /// ℓ, ℓ′ and ℓ″ by the law of the LFO's cell on the side, the sine's ℓ″
    /// (2πs)²·sin 2π(φ + sΔ) and the lines' 0.
    wave: [f64; 3],
    /// The bounds of the differences between a piece's ℓ, ℓ′ and ℓ″ there and
    /// these: 2π, 2π·2πs and 2π·(2πs)² times the bound of the phase, and 8u
    /// of each besides.
    wave_bounds: [f64; 3],
    /// The fade w at the instant and its slope on the side, 1 over the rise's
    /// length while it rises there.
    fade: [f64; 2],
    /// What the controllers give at the instant, on the side.
    lines: Lines,
    /// Whether the depth of the amplitude modulation lies past its room on the side, none
    /// where it lies within a rounding of it.
    past: Option<bool>,
    /// The bounds of the differences between a piece's depths and slide and these, and of
    /// their slopes': 64u of their terms, of magnitudes within 8 and over a way's length.
    line_bounds: [f64; 2],
}

impl Voice {
    /// λ and its slope at an instant on the side of it where another instant
    /// lies, near it with no corner or edge of a signal between the two: each
    /// signal's state taken to that instant, as the walk takes it, and its law
    /// there carried to the instant (MATH §10.10). The pitch envelope's level
    /// at the instant by that state's segment, and its slope while the segment
    /// moves there; a glide's offset G at the instant by its law, and its slope
    /// −ρ(|G| + 1/4) with the sign of its offset on that side, where it moves
    /// there; a glissando's key heard there; the LFO's depth A at the instant,
    /// which is continuous, and its slope from the stages of the fade and the
    /// saturation on that side, as [`Voice::slope_at`] takes them; and ℓ by
    /// the law of the wave's cell on that side at the phase there carried to
    /// the instant, φ + sΔ, Δ the samples from the one instant to the other,
    /// with its slope, ∓4s on the triangle's two halves, ∓2s for the saws, 0
    /// for the square and the sample and hold, and the sine's.
    ///
    /// The bounds are those of [`Voice::at`] and [`Voice::slope_at`] at the
    /// instant, the side's stages in place of the instant's, and the
    /// carrying's: φ + sΔ rounds within u(φ + s|Δ|), which moves ℓ by its
    /// slope of 4 a turn at most, or 2π, and the sine's slope by (2π)²s times
    /// that; the curvature's 64u of its terms, what the bounds of ℓ′ and ℓ″ make
    /// of them, and 8u(Δ + 1) of its own slope, ρ³(|G| + 1/4) + |A|(2πs)³ +
    /// 3|A′|(2πs)² at most.
    fn sided(&self, at: Instant, side: Instant) -> Sided {
        let mut envelope = self.envelope;
        let mut portamento = self.portamento;
        advance(&mut envelope, &self.parameters, &mut portamento, side, self.sample_rate);
        let level = envelope.level(at);
        let pitch_slope = if envelope.corner().is_some_and(|corner| corner > side) {
            envelope.slope()
        } else {
            0.0
        };
        let heard = match &portamento {
            Portamento::Glissando(glissando) => glissando.offset_at(side),
            _ => 0.0,
        };
        let fading = self.lfo.fading(side);
        let rising = fading.rise.is_none() && fading.full.is_some();
        let fade_slope = if rising { 1.0 / fading.length } else { 0.0 };
        let Swung {
            depth: [amplitude, amplitude_slope],
            lines,
            past,
            ..
        } = self.swung(at, side, fade_slope);
        let slides = [lines, self.given(side, side)].map(|lines| [lines.slide, lines.slide_slope]);
        let shifted = self.shifted(&portamento, slides, at, side);
        let [porta, glide_slope, glide_bend] = shifted.porta;
        let lines = Lines {
            slide: shifted.slide[0],
            slide_slope: shifted.slide[1],
            ..lines
        };
        let (cell, [wave, wave_slope, wave_curvature], moving) = self.wave_sided(at, side);
        let between = at.samples_since(side);
        let lfo = amplitude * wave + lines.slide;
        let lfo_terms = [amplitude_slope * wave, amplitude * wave_slope];
        let fixed_slope = lfo_terms[0] + lfo_terms[1] + lines.slide_slope;
        let carrying = 8.0 * U * amplitude.abs() * (1.0 + (moving * between).abs());
        let given = if self.moving.is_some() {
            8.0 * self.sensitivity + 2.0
        } else {
            0.0
        };
        let magnitude =
            level.abs() + porta.abs() + 0.25 + amplitude.abs() * 8.0 + lines.slide.abs() + given + shifted.magnitude;
        let turns = self.sensitivity * lines.slopes.pitch.value.abs() + shifted.speed;
        let speeds = pitch_slope.abs() + core::f64::consts::TAU * amplitude.abs() * moving + turns;
        let value_bound = 64.0 * U * magnitude + 8.0 * U * (elapsed(at) + 1.0) * speeds + carrying;
        let omega = core::f64::consts::TAU * moving;
        let bending = if self.wave == Wave::Sine {
            amplitude.abs() * omega * omega
        } else {
            0.0
        };
        let terms = pitch_slope.abs() + lfo_terms[0].abs() + lfo_terms[1].abs() + 4.0 * turns;
        let bend = glide_bend.abs() + bending + 2.0 * (amplitude_slope * wave_slope).abs();
        let slope_bound = U * (64.0 * terms + shifted.steepness[0])
            + 8.0 * U * (elapsed(at) + 1.0) * bend
            + bending * (6.0 * U / moving.at_least(U) + 8.0 * U * (1.0 + (moving * between).abs()));
        let phase = 8.0 * U * (1.0 + moving * (between.abs() + 1.0)) + 4.0 * U * elapsed(at) * moving;
        let tau = core::f64::consts::TAU;
        let wave_bounds = [
            tau * phase + 8.0 * U,
            tau * omega * phase + 8.0 * U * wave_slope.abs(),
            tau * omega * omega * phase + 8.0 * U * wave_curvature.abs(),
        ];
        let turning = [2.0 * amplitude_slope * wave_slope, amplitude * wave_curvature];
        let third = if self.wave == Wave::Sine {
            omega * omega * (amplitude.abs() * omega + 3.0 * amplitude_slope.abs())
        } else {
            0.0
        };
        let rate = match &portamento {
            Portamento::Glide(glide) => glide.rate(),
            _ => 0.0,
        };
        let curvature_bound = U
            * (64.0 * (glide_bend.abs() + turning[0].abs() + turning[1].abs()) + shifted.steepness[1])
            + 2.0 * amplitude_slope.abs() * wave_bounds[1]
            + amplitude.abs() * wave_bounds[2]
            + 8.0 * U * (elapsed(at) + 1.0) * (rate * glide_bend.abs() + third);
        Sided {
            pitch: level + porta + lfo,
            fixed: lfo,
            slope: pitch_slope + glide_slope + fixed_slope,
            fixed_slope,
            value_bound,
            slope_bound,
            curvature: glide_bend + turning[0] + turning[1],
            curvature_bound,
            cell,
            heard,
            wave: [wave, wave_slope, wave_curvature],
            wave_bounds,
            fade: [self.lfo.fade(at), fade_slope],
            lines,
            past,
            line_bounds: self.line_bounds(&shifted),
        }
    }

    /// [`Sided::line_bounds`], those of the slide in a tuning with its pitches' magnitudes.
    fn line_bounds(&self, shifted: &Shifted) -> [f64; 2] {
        self.moving
            .as_ref()
            .map_or([512.0 * U * shifted.magnitude, 0.0], |hand| {
                [1.0, 1.0 / hand.length].map(|by| 512.0 * U * by * (1.0 + shifted.magnitude))
            })
    }

    /// The LFO's cell on the side of an instant where another instant lies,
    /// and ℓ, ℓ′ and ℓ″ by the law of that cell at the phase there carried to
    /// the instant, with the step that moves the phase, 0 where it stands
    /// still (see [`Voice::sided`]).
    fn wave_sided(&self, at: Instant, side: Instant) -> (u64, [f64; 3], f64) {
        let step = self.lfo.step();
        let still = step <= 0.0 || step >= 9_007_199_254_740_992.0;
        let turns = self.lfo.turns(side);
        let half = u64::from(turns >= 0.5);
        let cell = match self.wave {
            _ if still => 0,
            Wave::Triangle | Wave::Square => self.lfo.draws(side).wrapping_mul(2).wrapping_add(half),
            Wave::SawDown | Wave::SawUp | Wave::SampleAndHold => self.lfo.draws(side),
            Wave::Sine => 0,
        };
        let between = at.samples_since(side);
        let carried = step.mul_add(between, turns);
        let (wave, wave_slope) = match self.wave {
            _ if still => (self.lfo.wave(side, self.wave), 0.0),
            Wave::Triangle if half == 0 => (1.0 - 4.0 * carried, -4.0 * step),
            Wave::Triangle => (4.0 * carried - 3.0, 4.0 * step),
            Wave::SawDown => (1.0 - 2.0 * carried, -2.0 * step),
            Wave::SawUp => (2.0 * carried - 1.0, 2.0 * step),
            Wave::Square => (if half == 0 { -1.0 } else { 1.0 }, 0.0),
            Wave::SampleAndHold => (self.lfo.held(self.lfo.draws(side)), 0.0),
            Wave::Sine => (-sin2pi(carried), -core::f64::consts::TAU * step * cos2pi(carried)),
        };
        let turning = core::f64::consts::TAU * step;
        let wave_curvature = if self.wave == Wave::Sine && !still {
            turning * turning * sin2pi(carried)
        } else {
            0.0
        };
        let moving = if still { 0.0 } else { step };
        (cell, [wave, wave_slope, wave_curvature], moving)
    }
}

/// What [`checked_discontinuities`] counts of a sample's discontinuities.
#[derive(Default)]
struct Counted {
    /// Those checked on either side.
    checked: usize,
    /// Those of them at which λ jumps, and those where the bend steps.
    jumps: usize,
    slides: usize,
    /// Those at which the amplitude modulation's depth meets its room.
    rooms: usize,
    /// Those beside a piece too short to tell its side apart, 10⁻⁶ samples.
    short: usize,
    /// The worst difference over its bound.
    worst: f64,
}

/// The first piece of the walk from so many samples after an instant that is
/// no sliver, with the samples from the instant to its start: the walk from
/// an instant at an LFO's cell's start, or at a stage of its fade, may begin
/// with a piece of the cell or the stage before, as long as the rounding of
/// the phase or of the stage there, which the next walk from its end passes.
fn piece_past(from: Instant, offset: f64, signals: &Signals<'_>, sliver: f64) -> Option<(f64, Piece)> {
    let mut start = offset;
    for _ in 0..4 {
        let piece = first(from.after(start)?, signals, 256)?;
        if piece.length > sliver {
            return Some((start, piece));
        }
        start += piece.length;
    }
    None
}

/// Asserts what the controllers give on one side of a discontinuity, with its slopes, and
/// whether the amplitude's depth has met its room, against the signals' laws there; the worst
/// difference over its bound.
fn compared_lines(moving: &Moving, side: &Sided, what: &str) -> f64 {
    let past = side.past.is_none_or(|past| past == moving.past);
    assert!(past, "the room of the amplitude's depth {what}");
    let numbers = |lines: &Lines| {
        [(lines.depths, lines.slide), (lines.slopes, lines.slide_slope)].map(|(depths, slide)| {
            let Depths { pitch, amplitude, bias } = depths;
            let [pitch, amplitude, bias] = [pitch, amplitude, bias].map(|limited| [limited.value, limited.on_scale]);
            [pitch, amplitude, bias, [slide; 2]].concat()
        })
    };
    let mut worst = 0.0_f64;
    let both = numbers(&moving.lines).into_iter().zip(numbers(&side.lines));
    for ((got, expected), bound) in both.zip(side.line_bounds) {
        for (got, expected) in got.iter().zip(expected) {
            let error = (got - expected).abs();
            assert!(
                error <= bound,
                "what the controllers give {what}: {got:e} against {expected:e}"
            );
            if bound > 0.0 {
                worst = worst.at_least(error / bound);
            }
        }
    }
    worst
}

/// Asserts a discontinuity's λ and slopes on either side against the signals'
/// laws on each side, each within its bound; the worst difference over its
/// bound.
fn compared(discontinuity: &Discontinuity, [left, right]: [&Sided; 2], at: Instant) -> f64 {
    let values = left.value_bound + right.value_bound;
    let (into, out) = (left.slope_bound, right.slope_bound);
    let (ending, starting) = (discontinuity.before, discontinuity.after);
    let mut worst = 0.0_f64;
    for (name, got, expected, bound) in [
        ("λ before", ending.pitch, left.pitch, values),
        ("λ after", starting.pitch, right.pitch, values),
        ("the fixed mode's λ before", ending.fixed, left.fixed, values),
        ("the fixed mode's λ after", starting.fixed, right.fixed, values),
        (
            "the moved part before",
            ending.motion,
            left.pitch - left.fixed,
            2.0 * values,
        ),
        (
            "the moved part after",
            starting.motion,
            right.pitch - right.fixed,
            2.0 * values,
        ),
        ("λ's slope before", ending.slope, left.slope, into),
        ("λ's slope after", starting.slope, right.slope, out),
        (
            "λ's curvature before",
            ending.curvature,
            left.curvature,
            left.curvature_bound,
        ),
        (
            "λ's curvature after",
            starting.curvature,
            right.curvature,
            right.curvature_bound,
        ),
        (
            "the fixed mode's slope before",
            ending.fixed_slope,
            left.fixed_slope,
            into,
        ),
        (
            "the fixed mode's slope after",
            starting.fixed_slope,
            right.fixed_slope,
            out,
        ),
        (
            "the moved part's slope before",
            ending.moved,
            left.slope - left.fixed_slope,
            into,
        ),
        (
            "the moved part's slope after",
            starting.moved,
            right.slope - right.fixed_slope,
            out,
        ),
        ("ℓ before", ending.wave, left.wave[0], left.wave_bounds[0]),
        ("ℓ after", starting.wave, right.wave[0], right.wave_bounds[0]),
        ("ℓ′ before", ending.wave_slope, left.wave[1], left.wave_bounds[1]),
        ("ℓ′ after", starting.wave_slope, right.wave[1], right.wave_bounds[1]),
        ("ℓ″ before", ending.wave_curvature, left.wave[2], left.wave_bounds[2]),
        ("ℓ″ after", starting.wave_curvature, right.wave[2], right.wave_bounds[2]),
        ("w before", ending.fade, left.fade[0], 16.0 * U),
        ("w after", starting.fade, right.fade[0], 16.0 * U),
        ("w′ before", ending.fade_slope, left.fade[1], 4.0 * U * left.fade[1]),
        ("w′ after", starting.fade_slope, right.fade[1], 4.0 * U * right.fade[1]),
    ] {
        let error = (got - expected).abs();
        assert!(
            error <= bound,
            "{name} at {at:?}: {got:e} against {expected:e}: {error:e} > {bound:e}, {discontinuity:?}"
        );
        if bound > 0.0 {
            worst = worst.at_least(error / bound);
        }
    }
    for (name, moving, side) in [("before", ending, left), ("after", starting, right)] {
        let what = format!("{name} {at:?}, {discontinuity:?}");
        worst = worst.at_least(compared_lines(&moving, side, &what));
    }
    worst
}

/// Checks the discontinuities of λ that the walk finds inside the sample from
/// an instant against the voice's signals, which are as they are at that
/// instant (see `a_sample_s_discontinuities_take_the_signals_on_either_side`).
fn checked_discontinuities(voice: &Voice, from: Instant, found: &[Discontinuity], counted: &mut Counted) {
    let signals = voice.signals();
    let jumping = matches!(
        voice.wave,
        Wave::Square | Wave::SawDown | Wave::SawUp | Wave::SampleAndHold
    );
    let gliding = matches!(voice.portamento, Portamento::Glissando(_));
    let step = voice.lfo.step();
    // Where the walk from an instant inside the sample puts a split, against
    // the walk from its start: an LFO's cell's start from the phase at each,
    // each within 3u turns and the count's u(Δ + 1) of its law, over the
    // step, the fade's stages within u of their lengths, and a corner of what the
    // controllers give within some u of its terms over their slopes.
    let fading = voice.lfo.fading(from);
    let ways = voice.moving.as_ref().map_or(0.0, |hand| 256.0 * U * hand.length);
    let apart = |at: Instant| {
        let cells = if step > 0.0 && step < 9_007_199_254_740_992.0 {
            8.0 * U / step
        } else {
            0.0
        };
        cells + 4.0 * U * (elapsed(at) + 2.0) + 4.0 * U * fading.length + ways
    };
    let mut previous = 0.0;
    for (place, discontinuity) in found.iter().enumerate() {
        let samples = discontinuity.samples;
        assert!(
            samples > previous && samples <= 1.0,
            "a discontinuity at {samples} of the sample from {from:?}, after one at {previous}"
        );
        let at = from.after(samples).expect("an instant within the sample");
        // The LFO's wave the same on both sides but at an edge, and its fade
        // the same always, each within some u of 1.
        let (ending, starting) = (discontinuity.before, discontinuity.after);
        if !discontinuity.split.edge {
            assert!((ending.wave - starting.wave).abs() <= 1e-13, "ℓ at {at:?}");
        }
        assert!((ending.fade - starting.fade).abs() <= 1e-13, "w at {at:?}");
        let length = samples - previous;
        let sliver = apart(at);
        // Its other side may be such a sliver before the next, as where the bend comes to rest
        // at a key of its tuning.
        let next = found.get(place + 1).map_or(f64::INFINITY, |next| next.samples);
        let pieces = (length > sliver && next - samples > sliver)
            .then(|| piece_past(from, previous, &signals, sliver).zip(piece_past(at, 0.0, &signals, sliver)))
            .flatten();
        previous = samples;
        let Some(((begun, before), (offset, after))) = pieces else {
            counted.short += 1;
            continue;
        };
        let reached = begun + before.length;
        assert!(
            (reached - samples).abs() <= sliver,
            "the walk from {begun} of the sample from {from:?} splits at {reached}, the discontinuity at {samples}"
        );
        if length < 1e-6 || after.length < 1e-6 {
            counted.short += 1;
            continue;
        }
        let left = voice.sided(at, from.after(samples - length / 2.0).expect("an instant within it"));
        let right = voice.sided(at, at.after(offset + after.length / 2.0).expect("an instant after it"));
        let changed = (left.heard - right.heard).abs() > 1e-9;
        assert_eq!(
            discontinuity.split.edge,
            jumping && left.cell != right.cell,
            "the LFO's cells {} and {} at {at:?}",
            left.cell,
            right.cell
        );
        assert!(
            !changed || discontinuity.split.step,
            "a glissando's step at {at:?} not marked"
        );
        assert!(
            !discontinuity.split.step || gliding,
            "a step without a glissando at {at:?}"
        );
        assert_eq!(
            discontinuity.split.slide,
            (left.lines.slide - right.lines.slide).abs() > 1e-9,
            "the slides {} and {} at {at:?}",
            left.lines.slide,
            right.lines.slide
        );
        counted.worst = counted.worst.at_least(compared(discontinuity, [&left, &right], at));
        counted.checked += 1;
        counted.jumps += usize::from(discontinuity.split.jumps());
        counted.slides += usize::from(discontinuity.split.slide);
        counted.rooms += usize::from(ending.past != starting.past);
    }
    // Nothing splits the rest of the sample.
    let rest = from.after(previous).expect("an instant within the sample");
    if previous < 1.0
        && let Some((begun, last)) = piece_past(from, previous, &signals, apart(rest))
    {
        assert!(
            begun + last.length >= 1.0 - apart(rest),
            "the walk from {rest:?} splits at {}, which no discontinuity marks",
            begun + last.length
        );
    }
}

#[test]
fn a_step_of_the_bend_at_another_corner_s_instant_is_found() {
    // Ways that start together meet corners at instants of one share of their length, which
    // round to one instant or to either order: a bend of STEP 12 steps two thirds of its way,
    // where the wheel's position and the note's own sum to 1. The slide jumps once, by the
    // step, wherever the corner rounds.
    let mut random = Random(0x0073_7465_7070_6564);
    let mut checked = 0;
    for _ in 0..4000 {
        let length = random.uniform(1.2, 40.0);
        let mut hand = Hand::drawn(&mut common::Random(1), [99.0, 0.0, 0.0, 0.0], length);
        (hand.function.bend_step, hand.function.bend_range) = (12.0, 2.0);
        let way = |from: f64, to: f64| {
            let mut way = Way::still(from);
            way.turn(Instant::at(0), to, length);
            way
        };
        hand.part = [way(0.0, 1.0), way(0.0, 0.0), way(0.0, 0.0), way(0.0, 0.0)];
        hand.own = [way(0.0, 0.5), way(0.0, 0.0), way(0.0, 0.0), way(0.0, 0.0)];
        (hand.bend, hand.per_note) = (way(0.0, 1.0), way(0.0, 0.0));
        let mut voice = voice(&mut random, 48_000.0);
        (voice.wave, voice.controllers) = (Wave::Triangle, hand.depths().pitch);
        voice.lfo = Lfo::new(Instant::at(0), 35.0, 48_000.0, 7, 0);
        voice.moving = Some(hand);
        let corner = length * 2.0 / 3.0;
        let from = Instant::at(whole(corner.floor()));
        let mut found = Vec::new();
        let walked = discontinuities(from, &voice.signals(), 256, |discontinuity| found.push(discontinuity));
        assert!(walked, "past the budget");
        let near = |discontinuity: &&Discontinuity| (elapsed(from) + discontinuity.samples - corner).abs() < 1e-9;
        let steps: Vec<_> = found.iter().filter(near).collect();
        if corner.fract() < 1e-9 || corner.fract() > 1.0 - 1e-9 {
            continue;
        }
        let jumps: Vec<f64> = steps
            .iter()
            .filter(|discontinuity| discontinuity.split.slide)
            .map(|discontinuity| discontinuity.after.lines.slide - discontinuity.before.lines.slide)
            .collect();
        assert!(
            matches!(jumps[..], [jump] if (jump - 1.0).abs() < 1e-9),
            "a way of {length}: {steps:?}"
        );
        let moved: f64 = steps.iter().map(|at| at.after.fixed - at.before.fixed).sum();
        assert!((moved - 1.0).abs() < 1e-9, "a way of {length}: {moved}");
        checked += 1;
    }
    assert!(checked > 3900, "{checked}");
}

#[test]
fn a_sample_s_discontinuities_take_the_signals_on_either_side() {
    // The discontinuities of λ inside the samples of the walk's voices (MATH
    // §10.10): each after its sample's start and at most at its end, the walk
    // from each meeting the next, and from the last the sample's end; λ and
    // its slope on either side as the signals' own laws give them there, each
    // signal's state taken from the middle of the piece on that side; its
    // value the same on both sides but at an edge of the LFO's wave, where the
    // LFO's cell changes, at a glissando's step, where its key heard does, and at a step
    // of the bend on its way; with what the controllers give on either side, and on which
    // side of its room the amplitude modulation's depth lies.
    let mut random = Random(0x0064_6973_636f);
    let mut counted = Counted::default();
    let (mut samples, mut fallbacks) = (0, 0);
    for scenario in 0..150 {
        let rate = random.pick(&[8_000.0, 44_100.0, 48_000.0, 192_000.0]);
        let mut voice = maybe_tuned(&mut random, rate);
        if scenario % 5 == 1 {
            voice.parameters.rates = [1e7; 4];
            let start = Instant::at(0);
            voice.envelope.key_on(start, &voice.parameters, rate);
        }
        let length = if scenario % 10 == 0 { 2000 } else { 120 };
        for n in 1..=length {
            let from = Instant::at(n - 1);
            let mut found = Vec::new();
            if discontinuities(from, &voice.signals(), 256, |discontinuity| found.push(discontinuity)) {
                checked_discontinuities(&voice, from, &found, &mut counted);
            } else {
                fallbacks += 1;
            }
            let to = Instant::at(n);
            advance(
                &mut voice.envelope,
                &voice.parameters,
                &mut voice.portamento,
                to,
                voice.sample_rate,
            );
            voice.touch(&mut random, to);
            if n == length / 4 {
                // A change of the levels re-anchors the envelope where it is,
                // a hold among the places, which moves toward its new level
                // with no segment's end: its corner is where it gets there.
                voice.parameters.levels = [voice.parameters.levels[3], 30.0, 70.0, 45.5];
                voice.envelope.change(to, &voice.parameters, voice.sample_rate);
            }
            if n == length / 2 {
                voice.envelope.key_off(to, &voice.parameters, voice.sample_rate);
            }
            samples += 1;
        }
    }
    println!(
        "{samples} samples, {} discontinuities on either side, {} of them jumps, {} of the bend, {} at the room of \
         the amplitude's depth, {} beside a short piece, {fallbacks} past the budget, the worst {:.3} of the bound",
        counted.checked, counted.jumps, counted.slides, counted.rooms, counted.short, counted.worst
    );
    assert!(
        counted.slides > 50 && counted.rooms > 20,
        "{}, {}",
        counted.slides,
        counted.rooms
    );
    assert!(
        counted.checked > 2000 && counted.jumps > 500 && fallbacks > 0,
        "{} discontinuities, {} jumps, {fallbacks} past the budget",
        counted.checked,
        counted.jumps
    );
}

/// A voice of a wave of an LFO alone at full depth, the PEG still: the LFO at
/// a speed, its phase started by a key-on at an instant, at a rate at which it
/// makes a given share of a turn a sample, exactly, the rate a power of two
/// times its frequency.
fn turning(wave: Wave, share: f64, key_on: Instant) -> Voice {
    let speed = 70.0;
    let rate = keptone_engine::lfo::frequency(speed) / share;
    let start = Instant::at(0);
    let parameters = peg::Parameters {
        rates: [99.0; 4],
        levels: [50.0; 4],
    };
    let mut lfo = Lfo::new(start, speed, rate, 11, 0);
    lfo.key_on(key_on, true, 0.0, rate);
    assert_eq!(lfo.step(), share, "an exact share of a turn a sample");
    Voice {
        envelope: PitchEnvelope::new(&parameters, start),
        parameters,
        portamento: Portamento::Still,
        lfo,
        wave,
        sensitivity: pitch_sensitivity(7.0),
        depth: 99.0,
        controllers: controllers(&[]),
        moving: None,
        tremolo: None,
        tuned: None,
        sample_rate: rate,
    }
}

#[test]
fn a_discontinuity_at_a_sample_s_end_is_its_sample_s() {
    // An LFO an eighth of a turn a sample, its phase 0 at sample 0: the
    // square's edges and the triangle's corners lie at every fourth sample's
    // instant, the saws' and the sample and hold's at every eighth, each
    // found once, with the sample that ends there, at its end (MATH §10.10).
    for (wave, every) in [
        (Wave::Square, 4),
        (Wave::Triangle, 4),
        (Wave::SawDown, 8),
        (Wave::SampleAndHold, 8),
    ] {
        let voice = turning(wave, 0.125, Instant::at(0));
        for n in 1..=40_u64 {
            let from = Instant::at(n - 1);
            let mut found = Vec::new();
            assert!(discontinuities(from, &voice.signals(), 256, |discontinuity| found.push(discontinuity)));
            let ends: Vec<f64> = found.iter().map(|discontinuity| discontinuity.samples).collect();
            let expected: &[f64] = if n.is_multiple_of(every) { &[1.0] } else { &[] };
            let there = ends
                .iter()
                .zip(expected)
                .all(|(end, expected)| (end - expected).abs() <= 1e-9);
            assert!(
                there && ends.len() == expected.len(),
                "{wave:?}, the sample ending at {n}: {ends:?}"
            );
            checked_discontinuities(&voice, from, &found, &mut Counted::default());
        }
    }
    // Half a turn a sample from 1/2000 of a sample on: a corner of the
    // triangle within each sample, 1/2000 of a sample after its start, and
    // the next 1/2000 of a sample past its end, which the sample's walk passes
    // without finding it, as it is the next sample's.
    let voice = turning(Wave::Triangle, 0.5, Instant::new(0, 0.0005).expect("a fraction"));
    for n in 2..=40_u64 {
        let from = Instant::at(n - 1);
        let mut found = Vec::new();
        assert!(
            discontinuities(from, &voice.signals(), 256, |discontinuity| found.push(discontinuity)),
            "the sample ending at {n} walked"
        );
        assert_eq!(found.len(), 1, "the sample ending at {n}: {found:?}");
        assert!((found[0].samples - 0.0005).abs() < 1e-12, "{:?}", found[0]);
        checked_discontinuities(&voice, from, &found, &mut Counted::default());
    }
}

#[test]
fn a_depth_beyond_binary64_past_a_sample_s_end_leaves_its_discontinuities() {
    // A pitch envelope whose corners lie within the first sample, and a sine
    // LFO of DELAY 99, whose wait lasts 1 + 1/2048 samples at this rate and
    // its rise a quarter of that, to a depth some 10³⁰⁸ octaves deep: past the
    // sample's end, within the walk that finds the sample's discontinuities,
    // the depth's line leaves binary64, which stops a walk from there; the
    // sample's own walk and the walk of its discontinuities, which takes no
    // line, go on, and the corners within it are found (MATH §10.10).
    let (wait, _) = keptone_engine::lfo::stages(99.0).expect("a delay");
    let rate = (1.0 + 1.0 / 2048.0) / wait;
    let start = Instant::at(0);
    let parameters = peg::Parameters {
        rates: [99.0; 4],
        levels: [70.0, 35.0, 55.0, 50.0],
    };
    let mut envelope = PitchEnvelope::new(&parameters, start);
    envelope.key_on(start, &parameters, rate);
    let mut lfo = Lfo::new(start, 0.0, rate, 3, 0);
    lfo.key_on(start, true, 99.0, rate);
    let voice = Voice {
        envelope,
        parameters,
        portamento: Portamento::Still,
        lfo,
        wave: Wave::Sine,
        sensitivity: 1e308,
        depth: 99.0,
        controllers: controllers(&[]),
        moving: None,
        tremolo: None,
        tuned: None,
        sample_rate: rate,
    };
    let signals = voice.signals();
    let rise = voice.lfo.fading(start).rise.expect("a wait");
    assert!(rise > 1.0 && rise < 1.0 + 1.0 / 1024.0, "the rise from {rise}");
    let past = start.after(rise).expect("an instant");
    assert!(first(past, &signals, 256).is_none(), "a walk from the rise gives way");
    let mut parts = Parts::new(256).expect("memory");
    sample(&mut parts, start, &signals);
    assert!(parts.walked() && !parts.summed(), "the sample walked");
    let mut found = Vec::new();
    assert!(discontinuities(start, &signals, 256, |discontinuity| found.push(discontinuity)));
    assert!(
        found.len() >= 3 && found.iter().all(|discontinuity| discontinuity.samples < 1.0),
        "{found:?}"
    );
    checked_discontinuities(&voice, start, &found, &mut Counted::default());
    // The rise within the sample, from half a sample on: the sample's walk
    // gives way, which a voice takes none of; the walk of its discontinuities
    // finds the fade's corners among them, the line held at binary64's
    // largest, each side finite.
    let mut inside = voice;
    inside.sample_rate = 0.5 / wait;
    inside.envelope = PitchEnvelope::new(&parameters, start);
    inside.envelope.key_on(start, &parameters, inside.sample_rate);
    inside.lfo = Lfo::new(start, 0.0, inside.sample_rate, 3, 0);
    inside.lfo.key_on(start, true, 99.0, inside.sample_rate);
    let signals = inside.signals();
    sample(&mut parts, start, &signals);
    assert!(!parts.walked(), "the sample's walk gives way");
    found.clear();
    assert!(discontinuities(start, &signals, 256, |discontinuity| found.push(discontinuity)));
    let rise = inside.lfo.fading(start).rise.expect("a wait");
    assert!(
        found
            .iter()
            .any(|discontinuity| (discontinuity.samples - rise).abs() < 1e-12),
        "the rise's start among {found:?}"
    );
    for side in found
        .iter()
        .flat_map(|discontinuity| [discontinuity.before, discontinuity.after])
    {
        assert!(
            [
                side.pitch,
                side.slope,
                side.curvature,
                side.fixed,
                side.fixed_slope,
                side.motion,
                side.moved
            ]
            .iter()
            .all(|value| value.is_finite()),
            "{side:?}"
        );
    }
}

#[test]
fn a_glissando_advances_as_its_steps_do() {
    // A glissando over thousands of keys within a few samples: its closed
    // form at each instant is the state that its steps one by one leave.
    let rate = 48_000.0;
    let kappa = portamento::speed(0.0001).expect("a glide");
    let mut stepped = Glissando::new(Instant::at(0), -3000.5, kappa, rate);
    let mut jumped = stepped;
    for n in 1..=40_u64 {
        let to = Instant::at(n);
        let mut steps = 0;
        while stepped.end().is_some_and(|end| end <= to) {
            stepped.next();
            steps += 1;
        }
        jumped.advance(to);
        // Whole keys taken from where it began, and the next at one instant.
        let offsets = [stepped.offset(), jumped.offset(), stepped.offset_at(to)];
        let apart = (offsets[0] - offsets[1])
            .abs()
            .at_least((offsets[0] - offsets[2]).abs());
        assert!(apart <= 1e-9, "at sample {n}, after {steps} steps: {offsets:?}");
        let ends = [stepped.end(), jumped.end()].map(|end| end.map(|end| end.samples_since(to)));
        assert!(levels_near(ends[0], ends[1], 1e-9), "at sample {n}: {ends:?}");
    }
    assert_eq!(stepped.offset(), 0.0);
}

#[test]
fn a_depth_whose_slope_binary64_does_not_hold_takes_the_rule_on_equal_parts() {
    // A DELAY of 10⁻¹², whose two stages last some 2·10⁻⁹ samples each, so that
    // the LFO's depth rises within the first sample: at σ = 10²⁹⁰ the walk
    // takes the rise as a line of the square's pitch, its slope some 5·10²⁹⁸
    // octaves a sample, and at σ = 10³⁰⁰ the slope passes binary64's largest
    // number, so that the sample takes the fallback's equal parts, at whose
    // instants each signal is taken by its own law.
    let rate = 48_000.0;
    let start = Instant::at(0);
    let parameters = peg::Parameters {
        rates: [99.0; 4],
        levels: [50.0; 4],
    };
    for (sensitivity, walked) in [(1e290, true), (1e300, false)] {
        let mut lfo = Lfo::new(start, 30.0, rate, 7, 0);
        lfo.key_on(start, true, 1e-12, rate);
        let voice = Voice {
            envelope: PitchEnvelope::new(&parameters, start),
            parameters,
            portamento: Portamento::Still,
            lfo,
            wave: Wave::Square,
            sensitivity,
            depth: 99.0,
            controllers: controllers(&[]),
            moving: None,
            tremolo: None,
            tuned: None,
            sample_rate: rate,
        };
        let mut parts = Parts::new(16).expect("memory");
        sample(&mut parts, start, &voice.signals());
        if walked {
            assert!(
                parts.len() == 3 && parts.iter().all(|part| matches!(part, Part::Linear { .. })),
                "σ {sensitivity:e}: {} parts",
                parts.len()
            );
        } else {
            assert_eq!(parts.len(), 16, "σ {sensitivity:e}");
            for part in parts.iter() {
                let Part::Rule { length, rule, .. } = part else {
                    panic!("the rule's parts")
                };
                assert_eq!(rule, Rule::THREE, "the fallback's rule");
                assert!((length - 1.0 / 16.0).abs() <= U, "{length}");
            }
        }
        assert!(parts.increment(1.0, 0.0, false).is_finite(), "σ {sensitivity:e}");
    }
}

#[test]
fn a_part_holds_its_pitch_within_binary64() {
    // c + λ beyond binary64's largest number on either side, on a line and at
    // the rule's instants: the sum is held there (MATH §0.5), so that the
    // increment is 0 below and the pitch's 1023 octaves above, where an
    // infinite pitch would give a NaN; the closed form within 12u and the
    // 3-point rule within 8.25u.
    for (lambda, expected) in [(-f64::MAX, 0.0), (f64::MAX, exp2(1023.0))] {
        let line = Part::Linear {
            length: 1.0,
            pitch: lambda,
            slope: 0.0,
            fixed_pitch: lambda,
            fixed_slope: 0.0,
            periods: 1.0,
        };
        let rule = Part::Rule {
            length: 1.0,
            rule: Rule::THREE,
            pitches: [lambda; 16],
            fixed: [lambda; 16],
            periods: 1.0,
        };
        for (part, bound) in [(line, 12.0 * U), (rule, 8.25 * U)] {
            for fixed in [false, true] {
                let increment = part.increment(1.0, lambda, fixed);
                assert!(
                    (increment - expected).abs() <= bound * expected,
                    "{part:?}, fixed {fixed}: {increment:e}"
                );
            }
        }
    }
}

#[test]
fn a_span_up_to_a_piece_s_start_takes_the_sample_s_parts_before_it() {
    // Where a piece of a sample's walk starts, at each discontinuity of λ
    // inside the sample, and where the sample ends, a span of the sample up
    // to there takes the sample's parts before it, the same parts (MATH
    // §2.5), whose count `Parts::prefix` gives: an operator's increment over
    // them, a sum carried on from one such instant to the next
    // (`Parts::increment_over`), is the span's in the ratio and
    // the fixed mode. Within a piece no count is given, nor where the walk
    // fell back.
    let mut random = Random(0x0070_7265_6669);
    let mut whole = Parts::new(256).expect("room");
    let mut part = Parts::new(256).expect("room");
    let (mut instants, mut within, mut fallbacks) = (0, 0, 0);
    for scenario in 0..150 {
        let rate = random.pick(&[8_000.0, 44_100.0, 48_000.0, 192_000.0]);
        let mut voice = maybe_tuned(&mut random, rate);
        if scenario % 5 == 1 {
            voice.parameters.rates = [1e7; 4];
            let start = Instant::at(0);
            voice.envelope.key_on(start, &voice.parameters, rate);
        }
        let ratio = random.uniform(1e-3, 0.4);
        let constant = random.uniform(-3.0, 3.0);
        for n in 1..=120 {
            let from = Instant::at(n - 1);
            let signals = voice.signals();
            sample(&mut whole, from, &signals);
            let mut stops = Vec::new();
            if whole.walked() && !whole.summed() && discontinuities(from, &signals, 256, |d| stops.push(d.samples)) {
                stops.push(1.0);
                let (mut sums, mut reached, mut last) = ([0.0; 2], 0, 0.0);
                for samples in stops {
                    let middle = f64::midpoint(last, samples);
                    if middle > last && middle < samples {
                        assert_eq!(whole.prefix(middle), None, "within a piece at {middle} of {n}");
                        within += 1;
                    }
                    let end = whole.prefix(samples).expect("a piece's start or the sample's end");
                    span(&mut part, from, samples, &signals);
                    assert!(part.walked() && !part.summed(), "{n}: a span of the walk");
                    assert_eq!(
                        part.len(),
                        end,
                        "{n}: the span up to {samples} takes the sample's parts before it"
                    );
                    for (sum, fixed) in sums.iter_mut().zip([false, true]) {
                        *sum = whole.increment_over(reached..end, *sum, ratio, constant, fixed);
                        let spanned = part.increment(ratio, constant, fixed);
                        // Each part within 14.25u of its exact increment, and the sum of
                        // them within u a part.
                        assert!(near(*sum, spanned, 64.0), "{n}: the increment up to {samples}");
                    }
                    (reached, last) = (end, samples);
                    instants += 1;
                }
            } else if !whole.walked() {
                assert_eq!(
                    (whole.prefix(0.5), whole.prefix(1.0)),
                    (None, None),
                    "{n}: a fallback's parts"
                );
                fallbacks += 1;
            }
            let to = Instant::at(n);
            advance(
                &mut voice.envelope,
                &voice.parameters,
                &mut voice.portamento,
                to,
                voice.sample_rate,
            );
            voice.touch(&mut random, to);
            if n == 60 {
                voice.envelope.key_off(to, &voice.parameters, voice.sample_rate);
            }
        }
    }
    println!("{instants} instants, {within} within pieces, {fallbacks} fallbacks");
    assert!(
        instants > 5000 && within > 2000 && fallbacks > 0,
        "{instants}, {within}, {fallbacks}"
    );
}

#[test]
fn a_sum_over_parts_carried_on_is_the_sum_over_both() {
    // A sum over the parts before an index, carried on over those from it, is
    // the sum over both, as `Parts::increment` sums them all; a
    // run beyond the parts takes none.
    let mut random = Random(0x0063_6172_7279);
    let mut parts = Parts::new(256).expect("room");
    let mut runs = 0;
    for _ in 0..200 {
        let rate = random.pick(&[8_000.0, 48_000.0, 192_000.0]);
        let voice = maybe_tuned(&mut random, rate);
        sample(&mut parts, Instant::at(0), &voice.signals());
        let (ratio, constant) = (random.uniform(1e-3, 0.4), random.uniform(-3.0, 3.0));
        for fixed in [false, true] {
            let all = parts.increment(ratio, constant, fixed);
            for split in 0..=parts.len() {
                let before = parts.increment_over(0..split, 0.0, ratio, constant, fixed);
                let both = parts.increment_over(split..parts.len(), before, ratio, constant, fixed);
                assert!(near(both, all, 64.0), "carried on from {split}");
                runs += 1;
            }
            let beyond = parts.increment_over(parts.len()..parts.len() + 3, 0.25, ratio, constant, fixed);
            assert_eq!(beyond, 0.25, "a run beyond the parts");
        }
    }
    assert!(runs > 1000, "{runs} runs");
}
