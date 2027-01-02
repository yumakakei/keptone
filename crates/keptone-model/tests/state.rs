// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The native state (docs/STATE-FORMAT.md), held to the document and to states
//! written apart from keptone-model: fuzz/seeds/state/ holds states that
//! `scripts/native_state.py` writes from the document's tables and MATH §17's
//! defaults alone, with digests of its own canonical form, which V8's
//! `JSON.stringify` gives the same. The state Keptone starts in is the first of
//! them byte for byte; each of them is read with nothing found and written
//! back byte for byte; states of random values come back as they were; what
//! the document says a reader refuses, it refuses, where the document says;
//! and what it does not know, it keeps.

mod common;

use std::path::Path;

use common::{SplitMix64, random_graph};
use keptone_model::dx7ii::Offset;
use keptone_model::graph::{self, Edge, Graph};
use keptone_model::id::{Area, Kind, PartParameter, SystemParameter};
use keptone_model::json::{self, DEFAULT_MAX_DEPTH};
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::settings::{self, Bounds, SPECS};
use keptone_model::state::{self, Finding, Performed, Place, ScalaFile, State, Stored, Tuning};
use keptone_model::system::Block;
use keptone_model::syx::{KeptPerformance, KeptSetup, PerformanceForm, SetupForm};
use keptone_model::voice::{Name, Operator, Value};

/// A seed of the state target, which `scripts/native_state.py` wrote.
fn seed(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/seeds/state")
        .join(name);
    std::fs::read(path).expect("a seed of fuzz/seeds/state/")
}

/// A state of a text in which nothing is found.
fn read(bytes: &[u8]) -> State {
    let (state, findings) = state::read(bytes, DEFAULT_MAX_DEPTH).expect("a state");
    assert_eq!(findings, []);
    state
}

/// The number of a setting.
fn setting(name: &str) -> u16 {
    settings::number_of(name).expect("a setting")
}

/// The initial state's text, changed by replacing the first of a text with
/// another.
fn initial_with(from: &str, to: &str) -> String {
    let text = String::from_utf8(seed("initial.json")).expect("UTF-8");
    assert!(text.contains(from), "{from}");
    text.replacen(from, to, 1)
}

/// The error of reading a text.
fn refusal(text: &str) -> state::Error {
    state::read(text.as_bytes(), DEFAULT_MAX_DEPTH).expect_err("refused")
}

#[test]
fn a_byte_order_mark_at_the_start_is_passed_over() {
    // RFC 8259 §8.1 lets a reader pass over U+FEFF at a text's start, its
    // offsets, lines and columns counted from after it; anywhere else, a
    // second one among them, it is a character that begins no value.
    let mark = "\u{feff}";
    let text = state::write(&State::new());
    assert_eq!(
        state::read(format!("{mark}{text}").as_bytes(), DEFAULT_MAX_DEPTH),
        state::read(text.as_bytes(), DEFAULT_MAX_DEPTH)
    );
    let error = refusal(&format!("{mark}{{\"format\": }}"));
    assert_eq!((error.line, error.column, error.offset), (1, 12, 11));
    let error = refusal(&format!("{mark}{mark}{text}"));
    assert_eq!((error.line, error.column, error.offset), (1, 1, 0));
    let error = refusal(&format!(" {mark}{text}"));
    assert_eq!((error.line, error.column, error.offset), (1, 2, 1));
}

#[test]
fn keptone_starts_in_the_state_of_the_document() {
    let initial = State::new();
    assert_eq!(state::write(&initial).as_bytes(), seed("initial.json"));
    assert_eq!(read(&seed("initial.json")), initial);
    assert_eq!(initial, State::default());
    assert_eq!(initial.parts().len(), 2);
    assert!(initial.parts()[0].on && !initial.parts()[1].on);
    assert_eq!(initial.tuning, Tuning::default());
}

#[test]
fn states_written_apart_come_back_byte_for_byte() {
    for name in ["further.json", "initial.json", "random.json", "single.json"] {
        let bytes = seed(name);
        assert_eq!(state::write(&read(&bytes)).as_bytes(), bytes, "{name}");
    }
    let random = read(&seed("random.json"));
    let patches: Vec<(bool, bool)> = random
        .parts()
        .iter()
        .map(|part| (part.patch.supplement.is_some(), part.patch.fractional_scaling.is_some()))
        .collect();
    assert_eq!(patches, [(true, false), (false, true), (true, true)]);
    let scale = random.tuning.scale.as_ref().expect("a scale");
    assert_eq!(scale.value().pitches.len(), 12);
    assert!(scale.text().starts_with("! equal.scl"));
    assert!(random.tuning.keyboard_mapping.is_some());
    assert_eq!(read(&seed("single.json")).parts().len(), 1);
    let further = read(&seed("further.json"));
    let patches = [&further.parts()[0].patch, further.memory[0].value()];
    assert_eq!(patches.map(Patch::operators), [9, 8]);
    assert_eq!(patches[1].operator(6), &Operator::INITIAL);
}

/// A binary64 of [0, 1).
fn unit(random: &mut SplitMix64) -> f64 {
    f64::from_bits(random.next_u64() >> 12 | 0x3ff0_0000_0000_0000) - 1.0
}

/// A random integer from `least` to `most`, as a binary64.
fn integer(random: &mut SplitMix64, least: u32, most: u32) -> f64 {
    let span = usize::try_from(most - least).expect("a span") + 1;
    f64::from(least + u32::try_from(random.below(span)).expect("below 2³²"))
}

/// A random count: 0, a small one, one below 2⁵³, or a binary64 from 2⁵³ to
/// below 2⁶⁴, every one of which is whole.
fn count(random: &mut SplitMix64) -> f64 {
    match random.below(4) {
        0 => 0.0,
        1 => integer(random, 1, 1000),
        2 => (unit(random) * 9_007_199_254_740_992.0).floor(),
        _ => {
            // 2^(53 + 11x) for x in [0, 1), below 2⁶⁴ but where it rounds there.
            let drawn = 2.0_f64.powf(53.0 + 11.0 * unit(random));
            if drawn < 18_446_744_073_709_551_616.0 {
                drawn
            } else {
                18_446_744_073_709_549_568.0
            }
        }
    }
}

/// A random value of a parameter's kind: an end, an integer or any binary64 of
/// its scale, or a number beyond the scale.
fn random_value(random: &mut SplitMix64, kind: Kind) -> f64 {
    let number = |random: &mut SplitMix64, least: f64, most: f64| match random.below(6) {
        0 => least,
        1 => most,
        2 => {
            // The lesser by comparison: clippy refuses f64::min (clippy.toml).
            let drawn = (least + unit(random) * (most - least + 1.0)).floor();
            if drawn < most { drawn } else { most }
        }
        3 => least + unit(random) * (most - least),
        // Beyond the scale's ends, as far as 10³⁰⁰ (docs/MATH.md §0.5).
        4 => most + 10.0_f64.powf(unit(random) * 300.0),
        _ => least - 10.0_f64.powf(unit(random) * 300.0),
    };
    match kind {
        Kind::Number(most) => number(random, 0.0, most),
        Kind::Signed(most) => number(random, -most, most),
        Kind::Integer(least, most) => integer(random, least, most),
        Kind::Numbered(last, _) => integer(random, 1, last + 1),
        Kind::Count => count(random),
        Kind::Choice(names) => integer(random, 0, u32::try_from(names.len()).expect("a few names") - 1),
        Kind::Switch => integer(random, 0, 1),
    }
}

/// A random value of a setting, one it takes.
fn random_setting(random: &mut SplitMix64, kind: settings::Kind) -> settings::Value {
    let magnitude = 10.0_f64.powf(unit(random) * 12.0 - 6.0);
    let number = |random: &mut SplitMix64, bounds: Bounds| match bounds {
        Bounds::Finite if random.below(2) == 0 => -magnitude,
        Bounds::NonNegative if random.below(2) == 0 => 0.0,
        Bounds::Finite | Bounds::Positive | Bounds::NonNegative => magnitude,
        Bounds::BelowOne => 1.0 - magnitude,
    };
    match kind {
        settings::Kind::Switch => settings::Value::Switch(random.below(2) == 1),
        settings::Kind::Choice(names) => {
            settings::Value::Choice(u8::try_from(random.below(names.len())).expect("a few names"))
        }
        settings::Kind::Number(bounds) => settings::Value::Number(number(random, bounds)),
        settings::Kind::Count(least) => settings::Value::Integer(least + random.next_u64() % 1000),
        settings::Kind::Seed => settings::Value::Integer(random.next_u64()),
    }
}

/// A character of a name: of seven bits, controls among them, of ISO 8859-1,
/// of the kana, or of the emoji beyond the Basic Multilingual Plane, which
/// UTF-16 writes as two code units.
fn random_character(random: &mut SplitMix64) -> char {
    let (start, count) = [(0, 0x80), (0xa0, 0x60), (0x3040, 0xc0), (0x1_f300, 0x300)][random.below(4)];
    let code = start + u32::try_from(random.below(count)).expect("a few characters");
    char::from_u32(code).expect("no surrogate")
}

/// A place in a memory, any or none.
fn random_place(random: &mut SplitMix64) -> Option<usize> {
    let place = random.next_u64() >> random.below(64);
    (random.below(3) > 0).then(|| usize::try_from(place).expect("a usize of 64 bits"))
}

/// A performance of random bytes, of a form at random.
fn random_performance(random: &mut SplitMix64) -> KeptPerformance {
    let form = PerformanceForm::ALL[random.below(5)];
    let data: Vec<u8> = (0..form.length()).map(|_| random.up_to(form.largest())).collect();
    KeptPerformance::new(form, &data).expect("data of the form")
}

/// A state of random values: every setting, the system set-up, one to four parts
/// and as many voices of the memory or none, patches with and without the
/// supplements and the fractional scalings of `template`'s, with and without a user's graph and operators after the
/// sixth, names of any
/// characters and of up to 29, and Scala files or none; and performances of the
/// memory, one that is kept, and an instrument's system set-up, or none.
fn random_state(random: &mut SplitMix64, template: &State) -> State {
    let mut state = State::new();
    for (number, spec) in (0_u16..).zip(SPECS.iter()) {
        let value = random_setting(random, spec.kind);
        assert!(state.set_setting(number, value), "{}", spec.name);
    }
    let count = 1 + random.next_u64() % 4;
    assert!(state.set_setting(setting("part.count"), settings::Value::Integer(count)));
    for (index, part) in state.parts_mut().iter_mut().enumerate() {
        let patch = &template.parts()[(index + random.below(3)) % 3].patch;
        part.patch.supplement.clone_from(&patch.supplement);
        part.patch.fractional_scaling.clone_from(&patch.fractional_scaling);
        let operators = [6, 6, 6, 7, 9][random.below(5)];
        for parameter in PartParameter::all(operators) {
            let value = random_value(random, parameter.kind());
            let has = parameter.area() != Area::Supplement || part.patch.supplement.is_some();
            assert_eq!(part.set_value(parameter, value), has, "{parameter} {value}");
        }
        if random.below(2) == 0 {
            let operators = 6 + random.below(4);
            assert!(part.patch.user_graph.draw(&random_graph(random, operators)));
        }
        if random.below(3) == 0 {
            let count = random.below(operators + 2);
            let places: Vec<[f64; 2]> = (0..count)
                .map(|_| [(); 2].map(|()| random_value(random, Kind::Signed(8.0))))
                .collect();
            assert!(part.patch.user_graph.put(&places));
        }
        part.program = random_place(random);
        let length = random.below(30);
        part.patch.voice.name = Name::new((0..length).map(|_| random_character(random)).collect());
        if let Some(scaling) = &mut part.patch.fractional_scaling {
            for operator in &mut scaling.operators {
                let offset = random_value(random, Kind::Number(255.0)) - 128.0;
                operator.offset = Offset::new(offset).expect("an offset");
                for level in &mut operator.levels {
                    *level = Value::new(random_value(random, Kind::Number(255.0))).expect("a level");
                }
            }
        }
    }
    for parameter in SystemParameter::all() {
        let value = random_value(random, parameter.kind());
        assert!(state.system.set_value(parameter, value), "{parameter} {value}");
    }
    if random.below(2) == 0 {
        let patches = state.parts().iter().map(|part| part.patch.clone());
        state.memory = patches.map(Stored::new).collect();
    }
    state.performances = (0..random.below(4))
        .map(|_| Stored::new(random_performance(random)))
        .collect();
    state.performance = (random.below(2) == 0).then(|| {
        let (performance, place) = (random_performance(random), random_place(random));
        Stored::new(Performed { performance, place })
    });
    state.setup = (random.below(2) == 0).then(|| {
        let form = SetupForm::ALL[random.below(3)];
        let data: Vec<u8> = (0..form.length()).map(|_| random.up_to(0x7f)).collect();
        Stored::new(KeptSetup::new(form, &data).expect("data of the form"))
    });
    state.tuning.scale =
        (random.below(2) == 0).then(|| ScalaFile::scale("! a scale\nOne step\n1\n2/1\n".to_owned()).expect("a scale"));
    state.tuning.keyboard_mapping = (random.below(2) == 0)
        .then(|| ScalaFile::keyboard_mapping("0\n0\n127\n60\n69\n440.0\n0\n".to_owned()).expect("a mapping"));
    state
}

#[test]
fn random_states_come_back_as_they_were() {
    let rounds = if cfg!(debug_assertions) { 100 } else { 1000 };
    let template = read(&seed("random.json"));
    let mut random = SplitMix64(23);
    for _ in 0..rounds {
        let state = random_state(&mut random, &template);
        let written = state::write(&state);
        let again = read(written.as_bytes());
        assert_eq!(again, state);
        assert_eq!(state::write(&again), written);
    }
}

/// Changes of the initial state's text that a reader refuses: the text
/// changed, what it becomes, and the place and the message of the refusal.
const REFUSED: [(&str, &str, &str, &str); 50] = [
    (
        "\"keptone-state\"",
        "\"keptone\"",
        "/format",
        "a format other than keptone-state",
    ),
    (
        "\"version\": 1",
        "\"version\": 0",
        "/version",
        "a version that is not an integer above 0",
    ),
    (
        "\"version\": 1",
        "\"version\": 1.0",
        "/version",
        "a version that is not an integer above 0",
    ),
    (
        "\"version\": 1",
        "\"version\": \"1\"",
        "/version",
        "a version that is not an integer above 0",
    ),
    (
        "\"version\": 1",
        "\"version\": 18446744073709551616",
        "/version",
        "a version that is not an integer above 0",
    ),
    (
        "\"settings\": {",
        "\"settings\": [], \"x\": {",
        "/settings",
        "a value that is not an object",
    ),
    (
        "\"tuning.a4_hz\": 440",
        "\"tuning.a4_hz\": -440",
        "/settings/tuning.a4_hz",
        "a value that the setting does not take",
    ),
    (
        "\"tuning.a4_hz\": 440",
        "\"tuning.a4_hz\": 1e400",
        "/settings/tuning.a4_hz",
        "a value that the setting does not take",
    ),
    (
        "\"voice.steal\": \"dx7\"",
        "\"voice.steal\": 0",
        "/settings/voice.steal",
        "a value that the setting does not take",
    ),
    (
        "\"lfo.seed\": 0",
        "\"lfo.seed\": 0.0",
        "/settings/lfo.seed",
        "a value that the setting does not take",
    ),
    (
        "\"voice.max_panels\": 1048576",
        "\"voice.max_panels\": 0",
        "/settings/voice.max_panels",
        "a value that the setting does not take",
    ),
    (
        "\"output.kernel_s\": 0.005",
        "\"output.kernel_s\": \"auto\"",
        "/settings/output.kernel_s",
        "a value that the setting does not take",
    ),
    (
        "\"part.count\": 2",
        "\"part.count\": 3",
        "/parts",
        "a count of parts other than part.count",
    ),
    (
        "\"part.count\": 2",
        "\"part.count\": 1",
        "/parts",
        "a count of parts other than part.count",
    ),
    (
        "\"scale\": null",
        "\"scale\": 5",
        "/tuning/scale",
        "a value that is neither a string nor null",
    ),
    (
        "\"scale\": null",
        "\"scale\": \"a scale\\n12\\n100.0\\n\"",
        "/tuning/scale",
        "fewer pitches than the count of notes, at the Scala file's line 4",
    ),
    (
        "\"keyboard_mapping\": null",
        "\"keyboard_mapping\": \"\"",
        "/tuning/keyboard_mapping",
        "a file without its size of map, at the Scala file's line 1",
    ),
    (
        "\"parts\": [",
        "\"parts\": {}, \"x\": [",
        "/parts",
        "a value that is not an array",
    ),
    ("\"system\": {", "\"x\": {", "/system", "a member that the state lacks"),
    (
        "\"system\": {",
        "\"system\": [], \"x\": {",
        "/system",
        "a value that is not an object",
    ),
    (
        "\"system.master_tune\": 0",
        "\"system.master_tune\": 1e400",
        "/system/system.master_tune",
        "a number that the parameter does not take",
    ),
    (
        "\"system.memory_protect\": false",
        "\"system.memory_protect\": 0",
        "/system/system.memory_protect",
        "a value that is neither true nor false",
    ),
    (
        "\"memory\": []",
        "\"x\": []",
        "/memory",
        "a member that the state lacks",
    ),
    (
        "\"memory\": []",
        "\"memory\": {}",
        "/memory",
        "a value that is not an array",
    ),
    (
        "\"memory\": []",
        "\"memory\": [1]",
        "/memory/0",
        "a voice that is not an object",
    ),
    (
        "\"memory\": []",
        "\"memory\": [{\"part.on\": true}]",
        "/memory/0/voice.op6.eg.rate.1",
        "a member that the state lacks",
    ),
    (
        "\"performances\": []",
        "\"x\": []",
        "/performances",
        "a member that the state lacks",
    ),
    (
        "\"performances\": []",
        "\"performances\": {}",
        "/performances",
        "a value that is not an array",
    ),
    (
        "\"performances\": []",
        "\"performances\": [1]",
        "/performances/0",
        "a performance that is not an object",
    ),
    (
        "\"performance\": null",
        "\"x\": null",
        "/performance",
        "a member that the state lacks",
    ),
    (
        "\"performance\": null",
        "\"performance\": []",
        "/performance",
        "a value that is neither an object nor null",
    ),
    (
        "\"setup\": null",
        "\"setup\": false",
        "/setup",
        "a value that is neither an object nor null",
    ),
    (
        "\"part.program\": null",
        "\"x\": null",
        "/parts/0/part.program",
        "a member that the state lacks",
    ),
    (
        "\"part.program\": null",
        "\"part.program\": -1",
        "/parts/0/part.program",
        "a value that is neither a place in the memory, an integer of at least 0, nor null",
    ),
    (
        "\"part.program\": null",
        "\"part.program\": 1.0",
        "/parts/0/part.program",
        "a value that is neither a place in the memory, an integer of at least 0, nor null",
    ),
    (
        "\"system.program_select\": \"voice\"",
        "\"system.program_select\": \"patch\"",
        "/system/system.program_select",
        "a value that is none of the parameter's names",
    ),
    (
        "\"system.performance_channel\": 0",
        "\"system.performance_channel\": 257",
        "/system/system.performance_channel",
        "a number that the parameter does not take",
    ),
    (
        "\"system.receive_block\": 0",
        "\"system.receive_block\": 0.5",
        "/system/system.receive_block",
        "a number that the parameter does not take",
    ),
    (
        "\"controller.bend\": 0",
        "\"controller.bend\": \"0\"",
        "/parts/0/controller.bend",
        "a value that is not a number",
    ),
    (
        "\"controller.sustain\": false",
        "\"controller.sustain\": \"up\"",
        "/parts/0/controller.sustain",
        "a value that is neither true nor false",
    ),
    (
        "\"voice.op6.eg.rate.1\": 99",
        "\"voice.op6.eg.rate.1\": 99.5e400",
        "/parts/0/voice.op6.eg.rate.1",
        "a number that the parameter does not take",
    ),
    (
        "\"voice.op6.eg.rate.1\": 99",
        "\"voice.op6.eg.rate.1\": \"99\"",
        "/parts/0/voice.op6.eg.rate.1",
        "a value that is not a number",
    ),
    (
        "\"voice.algorithm\": 1",
        "\"voice.algorithm\": 1.5",
        "/parts/0/voice.algorithm",
        "a number that the parameter does not take",
    ),
    (
        "\"voice.algorithm\": 1",
        "\"voice.algorithm\": 0",
        "/parts/0/voice.algorithm",
        "a number that the parameter does not take",
    ),
    (
        "\"voice.lfo.wave\": \"triangle\"",
        "\"voice.lfo.wave\": \"Triangle\"",
        "/parts/0/voice.lfo.wave",
        "a value that is none of the parameter's names",
    ),
    (
        "\"part.on\": true",
        "\"part.on\": 1",
        "/parts/0/part.on",
        "a value that is neither true nor false",
    ),
    (
        "\"part.note_shift\": 0",
        "\"part.note_shift\": -1e400",
        "/parts/0/part.note_shift",
        "a number that the parameter does not take",
    ),
    (
        "\"part.note_limit\": 0",
        "\"part.note_limit\": 18446744073709551616",
        "/parts/0/part.note_limit",
        "a number that the parameter does not take",
    ),
    (
        "\"voice.name\": \"INIT VOICE\"",
        "\"voice.name\": [\"INIT VOICE\"]",
        "/parts/0/voice.name",
        "a name that is not a string",
    ),
    (
        "\"patch.sha256\": \"",
        "\"patch.sha256\": 7, \"x\": \"",
        "/parts/0/patch.sha256",
        "a digest that is not a string",
    ),
];

#[test]
fn a_name_is_any_text() {
    for name in [
        "INIT",
        "",
        "INIT VOICé",
        "Électrique piano \\u00e0 cordes, \\ud83c\\udfb9 et \\u0007",
        "音色",
    ] {
        let text = initial_with("\"voice.name\": \"INIT VOICE\"", &format!("\"voice.name\": \"{name}\""));
        let (state, findings) = state::read(text.as_bytes(), DEFAULT_MAX_DEPTH).expect("a state");
        let taken = state.parts()[0].patch.voice.name.as_str();
        let expected = json::parse(format!("\"{name}\"").as_bytes(), DEFAULT_MAX_DEPTH).expect("a string");
        assert_eq!(Some(taken), expected.as_str());
        // The digest of the patch was the initial one's, and is no more.
        assert!(matches!(findings[..], [Finding::Digest { .. }]), "{findings:?}");
        let written = state::write(&state);
        assert_eq!(read(written.as_bytes()).parts()[0].patch.voice.name.as_str(), taken);
    }
}

#[test]
fn what_a_reader_refuses_and_what_it_says() {
    for (from, to, pointer, message) in REFUSED {
        let error = refusal(&initial_with(from, to));
        assert_eq!(
            (error.pointer.as_str(), error.message.as_str()),
            (pointer, message),
            "{to}"
        );
    }
}

#[test]
fn a_refusal_says_where() {
    // The member's name, where its value is refused.
    let error = refusal(&initial_with(
        "\"voice.op6.eg.rate.1\": 99",
        "\"voice.op6.eg.rate.1\": 1e400",
    ));
    assert_eq!((error.line, error.column), (106, 7));
    assert_eq!(
        error.to_string(),
        "a number that the parameter does not take at /parts/0/voice.op6.eg.rate.1, line 106, column 7"
    );
    // The opening brace of the object that lacks a member.
    let error = refusal(&initial_with("    \"lfo.seed\": 0,\n", ""));
    assert_eq!(
        (error.pointer.as_str(), error.line, error.column),
        ("/settings/lfo.seed", 4, 15)
    );
    assert_eq!(error.message, "a member that the state lacks");
    let error = refusal(&initial_with("      \"part.on\": false,\n", ""));
    assert_eq!(
        (error.pointer.as_str(), error.line, error.column),
        ("/parts/1/part.on", 260, 5)
    );
    // The text itself, where it is not JSON, or not an object.
    let error = refusal("{\"format\": }");
    assert_eq!((error.pointer.as_str(), error.line, error.column), ("", 1, 12));
    assert_eq!(
        error.to_string(),
        "a character that begins no value at line 1, column 12"
    );
    let error = refusal("\n  [1]");
    assert_eq!(
        (error.pointer.as_str(), error.message.as_str()),
        ("", "a text that is not a JSON object")
    );
    assert_eq!((error.line, error.column), (2, 3));
    let error = refusal("{}");
    assert_eq!((error.pointer.as_str(), error.offset), ("/format", 0));
    // A part that is not an object is placed at the parts' member.
    let text = initial_with("\"parts\": [\n    {", "\"parts\": [7, {\"x\": 1}],\n  \"y\": [{");
    let error = refusal(&text);
    assert_eq!(
        (error.pointer.as_str(), error.message.as_str()),
        ("/parts/0", "a part that is not an object")
    );
    // Nesting beyond the limit is JSON's to refuse.
    let initial = seed("initial.json");
    assert!(state::read(&initial, 3).is_ok());
    assert_eq!(state::read(&initial, 2).expect_err("too deep").pointer, "");
}

/// The text of a part's member, its name and its value.
fn member(name: &str, value: &str) -> String {
    format!("      \"{name}\": {value},\n")
}

#[test]
fn a_supplement_and_a_fractional_scaling_are_there_whole_or_not() {
    let digest = "      \"patch.sha256\"";
    // One member of the supplement asks for every other.
    let text = initial_with(digest, &format!("{}{digest}", member("supplement.unison", "true")));
    let error = refusal(&text);
    assert_eq!(error.pointer, "/parts/0/supplement.op1.scaling_mode");
    assert_eq!(error.message, "a member that the state lacks");
    // So does one of the fractional scaling.
    let levels = format!("[{}]", vec!["0"; 40].join(", "));
    let text = initial_with(
        digest,
        &format!("{}{digest}", member("fractional_scaling.op3.levels", &levels)),
    );
    assert_eq!(refusal(&text).pointer, "/parts/0/fractional_scaling.op1.offset");
    // A whole fractional scaling is read, its offsets any number from −128 to
    // +127, −0 taken as 0.
    let mut scaling = String::new();
    for (operator, offset) in (1..=6).zip(["-128", "-1.5", "0", "0.25", "127", "-0"]) {
        scaling += &member(&format!("fractional_scaling.op{operator}.offset"), offset);
        scaling += &member(&format!("fractional_scaling.op{operator}.levels"), &levels);
    }
    let (state, findings) = state::read(
        initial_with(digest, &format!("{scaling}{digest}")).as_bytes(),
        DEFAULT_MAX_DEPTH,
    )
    .expect("a state");
    assert!(matches!(
        findings.as_slice(),
        [Finding::Digest {
            place: Place::Part(0),
            ..
        }]
    ));
    let offsets: Vec<u64> = state.parts()[0]
        .patch
        .fractional_scaling
        .as_ref()
        .expect("a fractional scaling")
        .operators
        .iter()
        .map(|operator| operator.offset.get().to_bits())
        .collect();
    assert_eq!(offsets, [-128.0, -1.5, 0.0, 0.25, 127.0, 0.0].map(f64::to_bits));
}

/// A state has the factors that are not 1 alone: one without a member is 1, one that is given is what it says, and
/// a 1 that is given is not written again.
#[test]
fn the_factors_of_edges_are_written_where_they_are_not_1() {
    let digest = "      \"patch.sha256\": \"";
    let text = initial_with(
        digest,
        &format!(
            "{}{}{digest}",
            member("graph.op6.to.op5", "-0.25"),
            member("graph.op1.to.op1", "1")
        ),
    );
    let (state, findings) = state::read(text.as_bytes(), 64).expect("a state");
    assert_eq!(findings.len(), 1, "a digest of a patch without them: {findings:?}");
    let factors = &state.parts()[0].patch.factors;
    for (from, to) in (0..6).flat_map(|from| (0..6).map(move |to| (from, to))) {
        let expected = if (from, to) == (5, 4) { -0.25 } else { 1.0 };
        assert_eq!(factors.get(from, to).to_bits(), f64::to_bits(expected), "{from}, {to}");
    }
    let written = state::write(&state);
    assert!(written.contains("\"graph.op6.to.op5\": -0.25,") && !written.contains("\"graph.op1.to.op1\""));
    assert_eq!(written.matches(".to.op").count(), 1);
    assert_eq!(read(written.as_bytes()), state);
    // One that is no number, and one of an operator of which the patch says nothing else.
    let text = initial_with(digest, &format!("{}{digest}", member("graph.op6.to.op5", "true")));
    assert_eq!(refusal(&text).pointer, "/parts/0/graph.op6.to.op5");
    for name in ["graph.op7.to.op5", "graph.op5.to.op7"] {
        let error = refusal(&initial_with(digest, &format!("{}{digest}", member(name, "0.5"))));
        let message = "the factor of an edge between operators of which the patch has not both";
        assert_eq!(
            (error.pointer, error.message),
            (format!("/parts/0/{name}"), message.to_owned())
        );
    }
    // One beyond those that have any is a later version's.
    let text = initial_with(digest, &format!("{}{digest}", member("graph.op513.to.op5", "0.5")));
    let (state, _) = state::read(text.as_bytes(), 64).expect("a state");
    assert!(state::write(&state).contains("\"graph.op513.to.op5\": 0.5"));
}

/// The members of an operator by its number as a state has them, with a value of its output level: the others are as it
/// starts.
fn operator_members(number: usize, level: &str) -> String {
    let every = (0..22).map(|field| PartParameter::of_an_operator(number - 1, field).expect("a parameter"));
    let start = Part::initial(true);
    let of = |parameter: PartParameter| {
        let value = match (parameter.kind(), start.value(parameter).expect("a value")) {
            _ if parameter.name().ends_with(".output_level") => level.to_owned(),
            (Kind::Switch, value) => (value > 0.0).to_string(),
            (Kind::Choice(names), value) => format!("\"{}\"", names[usize::from(value > 0.0)]),
            (_, value) => value.to_string(),
        };
        member(&parameter.name(), &value)
    };
    every.map(of).collect()
}

/// A state has the operators after the sixth up to the last of which a patch says anything, each whole.
#[test]
fn operators_after_the_sixth_are_written_where_there_are_any() {
    let digest = "      \"patch.sha256\": \"";
    let initial = String::from_utf8(seed("initial.json")).expect("UTF-8");
    assert!(!initial.contains("op7"));
    let eight = operator_members(8, "50.5");
    let text = initial_with(digest, &format!("{eight}{}{digest}", operator_members(7, "0")));
    let (state, findings) = state::read(text.as_bytes(), 64).expect("a state");
    assert_eq!(findings.len(), 1, "a digest of a patch without them: {findings:?}");
    let patch = &state.parts()[0].patch;
    assert_eq!((patch.operators(), patch.operator(7).output_level.get()), (8, 50.5));
    assert_eq!(patch.operator(6), &Operator::INITIAL);
    let written = state::write(&state);
    // In the order of their numbers, before the digest, in which they are.
    let places = [
        "voice.op7.eg.rate.1",
        "voice.op7.on",
        "voice.op8.eg.rate.1",
        "voice.op8.on",
        "patch.sha256",
    ];
    let places = places.map(|name| written.find(&format!("\"{name}\"")).expect("a member"));
    assert!(places.is_sorted(), "{places:?}");
    assert_eq!(
        written.matches("\"voice.op").count() - initial.matches("\"voice.op").count(),
        44
    );
    assert_eq!(read(written.as_bytes()), state);
    // Those that are as they start are there where the graph, a place or a factor is of them, and not by themselves.
    let (mut state, _) = state::read(initial.as_bytes(), 64).expect("a state");
    let has = |state: &State, number: usize| state::write(state).contains(&format!("\"voice.op{number}.on\""));
    assert!(state.parts_mut()[0].patch.factors.set((8, 1), 0.5));
    assert!(has(&state, 7) && has(&state, 9) && !has(&state, 10));
    assert_eq!(read(state::write(&state).as_bytes()), state);
    assert!(state.parts_mut()[0].patch.factors.set((8, 1), 1.0));
    assert!(
        state.parts_mut()[0]
            .patch
            .user_graph
            .draw(&Graph::new(7, [], [6]).expect("a graph"))
    );
    assert!(has(&state, 7) && !has(&state, 8));
    assert_eq!(read(state::write(&state).as_bytes()), state);
    assert!(state.parts_mut()[0].patch.user_graph.put(&[[0.5, 1.0]; 8]));
    assert!(has(&state, 8) && !has(&state, 9));
    assert_eq!(read(state::write(&state).as_bytes()), state);
}

#[test]
fn operators_that_are_not_whole_are_refused() {
    let digest = "      \"patch.sha256\"";
    let refused = |members: &str| {
        let error = refusal(&initial_with(digest, &format!("{members}{digest}")));
        (error.pointer, error.message)
    };
    let lacks = |name: &str| (format!("/parts/0/{name}"), "a member that the state lacks".to_owned());
    let (seven, eight) = (operator_members(7, "1"), operator_members(8, "2"));
    let without = |members: &str, name: &str| {
        let lines = members.lines().filter(|line| !line.contains(&format!("\"{name}\"")));
        lines.flat_map(|line| [line, "\n"]).collect::<String>()
    };
    // One member alone; one that is missing, the first, one in the middle and the last; and an operator left out.
    assert_eq!(
        refused(&member("voice.op7.mode", "\"ratio\"")),
        lacks("voice.op7.eg.rate.1")
    );
    for name in ["voice.op7.eg.rate.1", "voice.op7.break_point", "voice.op7.on"] {
        assert_eq!(refused(&without(&seven, name)), lacks(name));
        assert_eq!(refused(&format!("{eight}{}", without(&seven, name))), lacks(name));
    }
    assert_eq!(
        refused(&format!("{seven}{}", without(&eight, "voice.op8.on"))),
        lacks("voice.op8.on")
    );
    assert_eq!(refused(&eight), lacks("voice.op7.eg.rate.1"));
    assert_eq!(refused(&operator_members(8166, "1")), lacks("voice.op7.eg.rate.1"));
    // A value that it does not take.
    let (pointer, message) = refused(&operator_members(7, "\"loud\""));
    assert_eq!(
        (&*pointer, &*message),
        ("/parts/0/voice.op7.output_level", "a value that is not a number")
    );
    // What is of an operator beyond those that have numbers is a later version's, and is kept.
    let text = initial_with(digest, &format!("{}{digest}", member("voice.op8167.on", "true")));
    let (state, _) = state::read(text.as_bytes(), 64).expect("a state");
    assert_eq!(state.parts()[0].patch.operators(), 6);
    assert!(state::write(&state).contains("\"voice.op8167.on\": true"));
}

/// The members of a user's graph, as the document names them (docs/STATE-FORMAT.md §5.8).
const USER_GRAPH: [&str; 4] = ["graph.modulations", "graph.feedbacks", "graph.carriers", "graph.places"];

/// A state has the graph that a user has drawn where it is not the initial one, or is played, whole or not at all.
#[test]
fn a_user_s_graph_is_written_where_there_is_one() {
    let named: Vec<String> = tables()
        .into_iter()
        .filter(|(at, _)| at == "5.8 The graph that a user has drawn")
        .map(|(_, cells)| cells[0].trim_matches('`').to_owned())
        .collect();
    assert_eq!(named, USER_GRAPH);
    let [modulations, feedbacks, carriers, places] = USER_GRAPH;
    let digest = "      \"patch.sha256\": \"";
    let initial = String::from_utf8(seed("initial.json")).expect("UTF-8");
    assert!(USER_GRAPH.iter().all(|name| !initial.contains(name)));
    // One that is not played, its edges in any order and some of them twice.
    let graph = [
        member(modulations, "[[6, 5], [2, 1], [2, 1]]"),
        member(feedbacks, "[[1, 2]]"),
        member(carriers, "[5, 1]"),
    ]
    .concat();
    let text = initial_with(digest, &format!("{graph}{digest}"));
    let (state, findings) = state::read(text.as_bytes(), 64).expect("a state");
    assert_eq!(findings.len(), 1, "a digest of a patch without it: {findings:?}");
    let own = &state.parts()[0].patch.user_graph;
    let edge = |from, to, kind| Edge { from, to, kind };
    let expected = [
        edge(1, 0, graph::Kind::Modulation),
        edge(5, 4, graph::Kind::Modulation),
        edge(0, 1, graph::Kind::Feedback),
    ];
    assert_eq!(*own.graph(), Graph::new(6, expected, [0, 4]).expect("a graph"));
    assert!(!own.is_played() && own.places().is_empty());
    let written = state::write(&state);
    assert!(written.contains("\"voice.algorithm\": 1,") && !written.contains(places));
    assert_eq!(read(written.as_bytes()), state);
    // The initial one, played; and not played, but with places.
    let text = initial_with("\"voice.algorithm\": 1", "\"voice.algorithm\": \"user\"");
    let (state, _) = state::read(text.as_bytes(), 64).expect("a state");
    assert!(state.parts()[0].patch.user_graph.is_played());
    let written = state::write(&state);
    assert!(written.contains("\"voice.algorithm\": \"user\",") && written.contains(modulations));
    assert_eq!(read(written.as_bytes()), state);
    let of_places = member(places, "[[0, 1], [1, 1], [2, 0.5], [0, 0], [-1, 0], [1e3, -0]]");
    let text = initial_with(digest, &format!("{of_places}{digest}"));
    let (state, _) = state::read(text.as_bytes(), 64).expect("a state");
    let own = &state.parts()[0].patch.user_graph;
    assert_eq!(
        (own.places().len(), own.places()[0], own.places()[5]),
        (6, [0.0, 1.0], [1e3, 0.0])
    );
    let written = state::write(&state);
    assert!(written.contains(modulations) && read(written.as_bytes()) == state);
    // Places of some of them, and of none, which are as if there were not the member.
    for (of_places, count) in [("[[0, 1], [1, 1]]", 2), ("[]", 0)] {
        let text = initial_with(digest, &format!("{}{digest}", member(places, of_places)));
        let (state, _) = state::read(text.as_bytes(), 64).expect("a state");
        assert_eq!(state.parts()[0].patch.user_graph.places().len(), count);
        let written = state::write(&state);
        assert_eq!(written.contains(places), count > 0);
        assert_eq!(read(written.as_bytes()), state);
    }
    // Lines and places of an operator after the sixth, which the patch has.
    let graph = [
        member(modulations, "[[7, 1]]"),
        member(feedbacks, "[[7, 7]]"),
        member(carriers, "[1]"),
        member(places, "[[0, 0], [1, 0], [2, 0], [3, 0], [4, 0], [5, 0], [0, 1]]"),
    ]
    .concat();
    let text = initial_with(digest, &format!("{graph}{}{digest}", operator_members(7, "9")));
    let (state, _) = state::read(text.as_bytes(), 64).expect("a state");
    let own = &state.parts()[0].patch.user_graph;
    assert_eq!(
        (own.graph().operators(), own.graph().edges().len(), own.places().len()),
        (7, 2, 7)
    );
    assert_eq!(read(state::write(&state).as_bytes()), state);
}

#[test]
fn a_user_s_graph_that_is_none_is_refused() {
    let digest = "      \"patch.sha256\"";
    let refused = |values: [&str; 4]| {
        let members = USER_GRAPH.iter().zip(values).filter(|(_, value)| !value.is_empty());
        let members: String = members.map(|(name, value)| member(name, value)).collect();
        let error = refusal(&initial_with(digest, &format!("{members}{digest}")));
        (error.pointer, error.message)
    };
    let not_numbers = "an edge that is not the numbers of two operators";
    let no_operator = "a number that none of the patch's operators has";
    let no_place = "a place that is not two finite numbers";
    let too_many = "places of more operators than the patch has";
    let not_an_array = "a value that is not an array";
    for (values, name, message) in [
        (["[]", "", "", ""], "graph.feedbacks", "a member that the state lacks"),
        (["[]", "[]", "", ""], "graph.carriers", "a member that the state lacks"),
        (
            ["", "", "[1]", ""],
            "graph.modulations",
            "a member that the state lacks",
        ),
        (["{}", "[]", "[1]", ""], "graph.modulations", not_an_array),
        (["[]", "[]", "1", ""], "graph.carriers", not_an_array),
        (["[[2, 1], [3]]", "[]", "[1]", ""], "graph.modulations/1", not_numbers),
        (
            ["[[2, 1], [3, 2, 1]]", "[]", "[1]", ""],
            "graph.modulations/1",
            not_numbers,
        ),
        (["[[2, \"1\"]]", "[]", "[1]", ""], "graph.modulations/0", not_numbers),
        (["[2, 1]", "[]", "[1]", ""], "graph.modulations/0", not_numbers),
        (["[]", "[[0, 1]]", "[1]", ""], "graph.feedbacks/0", no_operator),
        (["[[1, 7]]", "[]", "[1]", ""], "graph.modulations/0", no_operator),
        (["[[1.5, 1]]", "[]", "[1]", ""], "graph.modulations/0", no_operator),
        (["[]", "[]", "[1, 7]", ""], "graph.carriers/1", no_operator),
        (["[]", "[]", "[true]", ""], "graph.carriers/0", no_operator),
        (
            ["[[2, 1]]", "[[2, 1]]", "[1]", ""],
            "graph.feedbacks",
            "two edges from operator 2 to operator 1",
        ),
        (
            ["[[1, 1]]", "[]", "[1]", ""],
            "graph.modulations",
            "a loop without a feedback edge: 1 \u{2192} 1",
        ),
        (
            ["", "", "", "[[0, 0], [0, 0], [0, 0], [0, 0], [0, 0], [0, 0], [0, 0]]"],
            "graph.places",
            too_many,
        ),
        (
            ["", "", "", "[[0], [0, 0], [0, 0], [0, 0], [0, 0], [0, 0]]"],
            "graph.places/0",
            no_place,
        ),
        (
            ["", "", "", "[[0, 0], [0, 0], [0, 0], [0, 0], [0, 0], [0, 1e400]]"],
            "graph.places/5",
            no_place,
        ),
        (["", "", "", "null"], "graph.places", not_an_array),
    ] {
        let expected = (format!("/parts/0/{name}"), message.to_owned());
        assert_eq!(refused(values), expected, "{values:?}");
    }
    // The name of what comes after the algorithms is the one way to write it.
    for wrong in ["33", "\"User\"", "0", "true"] {
        let text = initial_with("\"voice.algorithm\": 1", &format!("\"voice.algorithm\": {wrong}"));
        assert_eq!(refusal(&text).pointer, "/parts/0/voice.algorithm", "{wrong}");
    }
}

#[test]
fn a_fractional_scaling_s_members_are_refused_where_wrong() {
    let digest = "      \"patch.sha256\"";
    let levels = format!("[{}]", vec!["0"; 40].join(", "));
    let refused = |offset: &str, first_levels: &str| {
        let mut text = String::new();
        for operator in 1..=6 {
            let (offset, operator_levels) = if operator == 1 {
                (offset, first_levels)
            } else {
                ("0", levels.as_str())
            };
            text += &member(&format!("fractional_scaling.op{operator}.offset"), offset);
            text += &member(&format!("fractional_scaling.op{operator}.levels"), operator_levels);
        }
        refusal(&initial_with(digest, &format!("{text}{digest}")))
    };
    let mut beyond = vec!["0"; 40];
    beyond[3] = "-1e400";
    let beyond = format!("[{}]", beyond.join(", "));
    let forty_one = format!("[{}]", vec!["0"; 41].join(", "));
    let offset = "an offset that is not a finite number";
    for (offset_text, first_levels, pointer, message) in [
        (
            "1e400",
            levels.as_str(),
            "/parts/0/fractional_scaling.op1.offset",
            offset,
        ),
        (
            "\"0\"",
            levels.as_str(),
            "/parts/0/fractional_scaling.op1.offset",
            offset,
        ),
        (
            "0",
            "[1]",
            "/parts/0/fractional_scaling.op1.levels",
            "a value that is not an array of 40 levels",
        ),
        (
            "0",
            "{}",
            "/parts/0/fractional_scaling.op1.levels",
            "a value that is not an array of 40 levels",
        ),
        (
            "0",
            forty_one.as_str(),
            "/parts/0/fractional_scaling.op1.levels",
            "a value that is not an array of 40 levels",
        ),
        (
            "0",
            beyond.as_str(),
            "/parts/0/fractional_scaling.op1.levels/3",
            "a level that is not a finite number",
        ),
    ] {
        let error = refused(offset_text, first_levels);
        assert_eq!(
            (error.pointer.as_str(), error.message.as_str()),
            (pointer, message),
            "{offset_text}"
        );
    }
}

#[test]
fn a_digest_identifies_the_patch_whatever_its_text() {
    let initial = String::from_utf8(seed("initial.json")).expect("UTF-8");
    // STATE-FORMAT.md §9 gives the VOICE INIT's digest.
    let document = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/STATE-FORMAT.md"))
        .expect("docs/STATE-FORMAT.md");
    let start = document.find("the patch a part starts with, is `").expect("the digest") + 34;
    let digest = &document[start..start + 64];
    assert!(initial.contains(&format!("\"patch.sha256\": \"{digest}\"")));
    // Its members in another order and their numbers written otherwise have
    // the same digest.
    let moved = initial
        .replacen("      \"voice.op6.eg.rate.1\": 99,\n", "", 1)
        .replacen(
            "      \"voice.name\"",
            "      \"voice.op6.eg.rate.1\": 9.90e1,\n      \"voice.name\"",
            1,
        )
        .replacen(
            "\"voice.op1.output_level\": 99",
            "\"voice.op1.output_level\": 99.000",
            1,
        );
    assert_ne!(moved, initial);
    assert_eq!(state::write(&read(moved.as_bytes())), initial);
    // A digest that is not the patch's is reported, and written right.
    let wrong = initial.replacen(digest, "not a digest", 1);
    let (state, findings) = state::read(wrong.as_bytes(), DEFAULT_MAX_DEPTH).expect("a state");
    assert_eq!(
        findings,
        [Finding::Digest {
            place: Place::Part(0),
            found: "not a digest".to_owned(),
            computed: digest.to_owned(),
        }]
    );
    assert_eq!(state::write(&state), initial);
    // A patch changed has another digest.
    let changed = initial.replacen("\"voice.feedback\": 0", "\"voice.feedback\": 7", 1);
    let (_, findings) = state::read(changed.as_bytes(), DEFAULT_MAX_DEPTH).expect("a state");
    assert!(matches!(
        findings.as_slice(),
        [Finding::Digest {
            place: Place::Part(0),
            ..
        }]
    ));
    // What a part has of its own, where its controllers stand and its function data are
    // not the patch's.
    let own = initial.replacen("\"part.omni\": true", "\"part.omni\": false", 1);
    let own = own.replacen("\"function.glissando\": false", "\"function.glissando\": true", 1);
    let own = own.replacen("\"controller.volume\": 1", "\"controller.volume\": 0.5", 1);
    assert_eq!(state::read(own.as_bytes(), DEFAULT_MAX_DEPTH).expect("a state").1, []);
}

#[test]
fn the_memory_holds_patches_as_the_parts_do() {
    let mut state = State::new();
    let mut second = Patch::init();
    second.voice.name = Name::new("Second".to_owned());
    second.voice.feedback = Value::new(5.5).expect("a number");
    state.memory = vec![Stored::new(Patch::init()), Stored::new(second.clone())];
    let written = state::write(&state);
    // A voice's members are a part's of the same patch, from its first on.
    let (_, part) = written
        .split_once("      \"voice.op6.eg.rate.1\"")
        .expect("a part's patch");
    let (patch, _) = part.split_once("\n    }").expect("the part's end");
    let (_, memory) = written.split_once("  \"memory\": [\n    {\n").expect("the memory");
    assert!(memory.starts_with(&format!("      \"voice.op6.eg.rate.1\"{patch}\n    }},\n    {{\n")));
    let again = read(written.as_bytes());
    assert_eq!(again, state);
    assert_eq!(again.memory[1].value(), &second);
    // A digest that is not a voice's own is reported with its place.
    let wrong = written.replacen("\"voice.feedback\": 5.5", "\"voice.feedback\": 6", 1);
    let (read, findings) = state::read(wrong.as_bytes(), DEFAULT_MAX_DEPTH).expect("a state");
    assert_eq!(read.memory[1].value().voice.feedback.get(), 6.0);
    assert!(matches!(
        findings.as_slice(),
        [Finding::Digest {
            place: Place::Memory(1),
            ..
        }]
    ));
}

/// The patch of a text by itself, without a word on its digest.
fn patch_of(bytes: &[u8]) -> Stored<Patch> {
    let (patch, digests) = state::read_patch(bytes, DEFAULT_MAX_DEPTH).expect("a patch");
    assert_eq!(digests, None);
    patch
}

#[test]
fn patches_by_themselves_come_back_byte_for_byte() {
    for name in ["patch-further.json", "patch-initial.json", "patch-random.json"] {
        let bytes = seed(name);
        assert_eq!(state::write_patch(&patch_of(&bytes)).as_bytes(), bytes, "{name}");
    }
    assert_eq!(patch_of(&seed("patch-initial.json")), Stored::new(Patch::init()));
    // As the memories of the states have them, but for what is beside the patch.
    let further = read(&seed("further.json"));
    assert_eq!(patch_of(&seed("patch-further.json")), further.memory[0]);
    let random = read(&seed("random.json"));
    assert_eq!(patch_of(&seed("patch-random.json")).value(), random.memory[2].value());
}

/// The digests that a text gives, one for each of its patches.
fn digests_of(text: &str) -> Vec<String> {
    let every = text.split("\"patch.sha256\": \"").skip(1);
    every.map(|rest| rest[..64].to_owned()).collect()
}

#[test]
fn any_patch_by_itself_comes_back_as_it_was() {
    let mut random = SplitMix64(41);
    let template = read(&seed("random.json"));
    for _ in 0..20 {
        let state = random_state(&mut random, &template);
        // A state's text has its parts' digests first, each the same as where the patch is by itself.
        let in_the_state = digests_of(&state::write(&state));
        for (part, digest) in state.parts().iter().zip(in_the_state) {
            let alone = Stored::new(part.patch.clone());
            let written = state::write_patch(&alone);
            assert_eq!(patch_of(written.as_bytes()), alone);
            assert_eq!(digests_of(&written), [digest]);
        }
    }
}

#[test]
fn a_text_that_is_no_patch_is_refused() {
    let initial = String::from_utf8(seed("patch-initial.json")).expect("UTF-8");
    for (from, to, pointer, message) in [
        (
            "keptone-patch",
            "keptone-state",
            "/format",
            "a format other than keptone-patch",
        ),
        (
            "\"version\": 1",
            "\"version\": 0",
            "/version",
            "a version that is not an integer above 0",
        ),
        (
            "  \"voice.op6.eg.rate.1\": 99,\n",
            "",
            "/voice.op6.eg.rate.1",
            "a member that the patch lacks",
        ),
        (
            "\"voice.op6.eg.rate.1\": 99",
            "\"voice.op6.eg.rate.1\": 1e400",
            "/voice.op6.eg.rate.1",
            "a number that the parameter does not take",
        ),
        (
            "\"patch.sha256\"",
            "\"patch.sha\"",
            "/patch.sha256",
            "a member that the patch lacks",
        ),
    ] {
        assert_eq!(initial.matches(from).count(), 1, "{from}");
        let error = state::read_patch(initial.replace(from, to).as_bytes(), DEFAULT_MAX_DEPTH).expect_err(to);
        assert_eq!((error.pointer.as_str(), error.message.as_str()), (pointer, message));
    }
    // Neither is taken for the other one.
    assert!(state::read_patch(&seed("initial.json"), DEFAULT_MAX_DEPTH).is_err());
    let error = refusal(&initial);
    assert_eq!(
        (error.pointer.as_str(), error.message.as_str()),
        ("/format", "a format other than keptone-state")
    );
    // A digest that is not its own is told of, and written right.
    let wrong = initial.replacen("\"voice.feedback\": 0", "\"voice.feedback\": 7", 1);
    let (patch, digests) = state::read_patch(wrong.as_bytes(), DEFAULT_MAX_DEPTH).expect("a patch");
    let [found, computed] = digests.expect("two digests");
    assert!(initial.contains(&found) && found != computed);
    assert!(state::write_patch(&patch).contains(&computed));
}

#[test]
fn a_patch_by_itself_keeps_what_a_later_version_has() {
    let initial = String::from_utf8(seed("patch-initial.json")).expect("UTF-8");
    let later = initial.replacen(
        "\"patch.sha256\"",
        "\"later\": {\"a\": [1E2]},\n  \"part.on\": true,\n  \"voice.later\": 5,\n  \"patch.sha256\"",
        1,
    );
    let (patch, digests) = state::read_patch(later.as_bytes(), DEFAULT_MAX_DEPTH).expect("a patch");
    assert_eq!(patch.value(), &Patch::init());
    // The one that belongs to the patch is in its digest, and what a part has beside its patch is none of it.
    let [_, computed] = digests.expect("two digests");
    let written = state::write_patch(&patch);
    assert!(written.ends_with(&format!(
        "  \"patch.sha256\": \"{computed}\",\n  \"later\": {{\n    \"a\": [1E2]\n  }},\n  \"part.on\": true,\n  \"voice.later\": 5\n}}\n"
    )));
    assert_eq!(patch_of(written.as_bytes()), patch);
}

/// The digits of a performance or a system set-up of so many bytes, all alike.
fn digits(byte: &str, count: usize) -> String {
    byte.repeat(count)
}

#[test]
fn what_is_kept_of_an_instrument_is_in_the_formats_of_the_document() {
    let rows = |heading: &str| -> Vec<(String, usize)> {
        let of = |(_, cells): (String, Vec<String>)| (cells[0].trim_matches(['`', '"']).to_owned(), cells[1].clone());
        let rows = tables().into_iter().filter(|(section, _)| section == heading).map(of);
        rows.map(|(name, count)| (name, count.parse().expect("a count of bytes")))
            .collect()
    };
    // Each performance in the memory's place and in that of the one that is kept, with its largest bytes.
    let formats = rows("7.2 Performances");
    let lengths: Vec<usize> = formats.iter().map(|&(_, count)| count).collect();
    assert_eq!(lengths, PerformanceForm::ALL.map(PerformanceForm::length));
    for ((name, count), form) in formats.iter().zip(PerformanceForm::ALL) {
        let largest = if name.starts_with("tx802") { "ff" } else { "7f" };
        let data = digits(largest, *count);
        let memory = format!(
            "\"performances\": [{{\"format\": \"{name}\", \"data\": \"{}\"}}]",
            data.to_uppercase()
        );
        let kept = format!("\"performance\": {{\"place\": 7, \"data\": \"{data}\", \"format\": \"{name}\"}}");
        let text = initial_with("\"performances\": []", &memory).replacen("\"performance\": null", &kept, 1);
        let state = read(text.as_bytes());
        let performance = KeptPerformance::new(form, &vec![form.largest(); *count]).expect("data of the form");
        assert_eq!(state.performances, [Stored::new(performance)], "{name}");
        let performed = Performed {
            performance,
            place: Some(7),
        };
        assert_eq!(
            state.performance.as_ref().map(Stored::value),
            Some(&performed),
            "{name}"
        );
        // Written in small letters, the members in the document's order, the digits on one line.
        let written = state::write(&state);
        let expected = format!("\"format\": \"{name}\",\n      \"data\": \"{data}\"\n    }}\n  ],");
        assert!(written.contains(&expected), "{name}");
        let expected = format!("\"format\": \"{name}\",\n    \"data\": \"{data}\",\n    \"place\": 7\n  }},");
        assert!(written.contains(&expected), "{name}");
    }
    let formats = rows("7.3 What is kept");
    let lengths: Vec<usize> = formats.iter().map(|&(_, count)| count).collect();
    assert_eq!(lengths, SetupForm::ALL.map(SetupForm::length));
    for ((name, count), form) in formats.iter().zip(SetupForm::ALL) {
        let data = digits("7f", *count);
        let kept = format!("\"setup\": {{\"format\": \"{name}\", \"data\": \"{data}\"}}");
        let state = read(initial_with("\"setup\": null", &kept).as_bytes());
        let setup = KeptSetup::new(form, &vec![0x7f; *count]).expect("data of the form");
        assert_eq!(state.setup, Some(Stored::new(setup)), "{name}");
        assert_eq!(read(state::write(&state).as_bytes()), state, "{name}");
    }
}

#[test]
fn what_is_kept_of_an_instrument_is_refused_where_it_is_not_its_format_s() {
    let performance = |members: &str| {
        refusal(&initial_with(
            "\"performances\": []",
            &format!("\"performances\": [{{{members}}}]"),
        ))
    };
    let cases = [
        (
            "\"format\": \"dx7s\", \"data\": \"\"".to_owned(),
            "format",
            "a format that this version does not know",
        ),
        (
            "\"format\": 1, \"data\": \"\"".to_owned(),
            "format",
            "a format that this version does not know",
        ),
        ("\"data\": \"\"".to_owned(), "format", "a member that the state lacks"),
        (
            "\"format\": \"dx7ii\"".to_owned(),
            "data",
            "a member that the state lacks",
        ),
    ];
    let wrong = "data that are not the format's bytes, two hexadecimal digits each";
    let data = |data: String| format!("\"format\": \"dx7ii\", \"data\": {data}");
    let of_digits = [
        digits("00", 50),
        digits("00", 52),
        digits("00", 50) + "0",
        digits("00", 51) + "0",
        digits("00", 50) + "0g",
        digits("00", 50) + "+1",
        digits("00", 50) + "80",
        digits("00", 49) + "é00",
    ];
    let texts = of_digits
        .map(|digits| format!("\"{digits}\""))
        .into_iter()
        .chain(["null".to_owned(), "51".to_owned()]);
    let cases = cases.into_iter().chain(texts.map(|text| (data(text), "data", wrong)));
    for (members, name, message) in cases {
        let error = performance(&members);
        assert_eq!(
            (error.pointer, error.message.as_str()),
            (format!("/performances/0/{name}"), message),
            "{members}"
        );
    }
    // The one that is kept has its place besides, and a system set-up no performance's format.
    let whole = digits("00", 51);
    for (place, message) in [
        ("", "a member that the state lacks"),
        (
            ", \"place\": -1",
            "a value that is neither a place in the memory, an integer of at least 0, nor null",
        ),
    ] {
        let kept = format!("\"performance\": {{\"format\": \"dx7ii\", \"data\": \"{whole}\"{place}}}");
        let error = refusal(&initial_with("\"performance\": null", &kept));
        assert_eq!(
            (error.pointer.as_str(), error.message.as_str()),
            ("/performance/place", message)
        );
    }
    let kept = format!("\"setup\": {{\"format\": \"dx1\", \"data\": \"{}\"}}", digits("00", 94));
    let error = refusal(&initial_with("\"setup\": null", &kept));
    assert_eq!(error.pointer, "/setup/format");
}

#[test]
fn a_performance_goes_with_what_it_was_read_with() {
    let mut state = read(&seed("random.json"));
    let written = state::write(&state);
    for later in ["\"later.data\": 1E2", "\"later.place\": {}", "\"later.setup\": [-0]"] {
        assert_eq!(written.matches(later).count(), 1, "{later}");
    }
    assert_eq!(state.performances.len(), 5);
    let performance = *state.performances[4].value();
    state.performances[4] = Stored::new(performance);
    state.performance = Some(Stored::new(Performed {
        performance,
        place: None,
    }));
    state.setup = state.setup.map(|setup| Stored::new(*setup.value()));
    let written = state::write(&state);
    assert!(!written.contains("later.data") && !written.contains("later.place") && !written.contains("later.setup"));
    assert_eq!(read(written.as_bytes()), state);
    // One of the memory's has no place, which is a member that this version does not know there.
    let one = format!(
        "{{\"format\": \"dx7ii\", \"data\": \"{}\", \"place\": 7}}",
        digits("00", 51)
    );
    let text = initial_with("\"performances\": []", &format!("\"performances\": [{one}]"));
    let written = state::write(&read(text.as_bytes()));
    assert_eq!(written.matches("\"place\": 7").count(), 1);
}

#[test]
fn a_block_is_32_places_of_the_memory() {
    assert_eq!(Block::default(), Block::FIRST);
    for (number, place) in [
        (0.0, 0),
        (1.0, 32),
        (7.0, 224),
        (18_446_744_073_709_549_568.0, usize::MAX),
    ] {
        let block = Block::new(number).expect("a block");
        assert_eq!((block.number(), block.first_place()), (number, place));
    }
    for number in [-1.0, 0.5, 18_446_744_073_709_551_616.0, f64::INFINITY, f64::NAN] {
        assert_eq!(Block::new(number), None, "{number}");
    }
}

#[test]
fn what_a_reader_does_not_know_it_keeps() {
    let text = initial_with("\"version\": 1", "\"version\": 7")
        .replacen("\"format\"", "\"later\": {\"b\": [1E2, -0]},\n  \"format\"", 1)
        .replacen(
            "    \"tuning.a4_hz\"",
            "    \"settings.later\": \"x\",\n    \"tuning.a4_hz\"",
            1,
        )
        .replacen("    \"scale\"", "    \"tuning.later\": null,\n    \"scale\"", 1)
        .replacen(
            "      \"part.on\": false",
            "      \"part.later\": {},\n      \"part.on\": false",
            1,
        )
        .replacen(
            "    \"system.master_tune\"",
            "    \"system.later\": 1E2,\n    \"system.master_tune\"",
            1,
        );
    let state = read(text.as_bytes());
    let written = state::write(&state);
    // Each object's are written after what the reader knows, as they were
    // read, and the version is the writer's.
    assert!(written.starts_with("{\n  \"format\": \"keptone-state\",\n  \"version\": 1,\n"));
    assert!(written.ends_with("  \"setup\": null,\n  \"later\": {\n    \"b\": [1E2, -0]\n  }\n}\n"));
    // The settings' after the last setting, whichever it is.
    let last = format!("    \"{}\": ", SPECS.last().expect("a setting").name);
    let (_, after) = written.split_once(&last).expect("the last setting");
    assert!(
        after
            .split_once('\n')
            .is_some_and(|(_, next)| next.starts_with("    \"settings.later\": \"x\"\n  },"))
    );
    assert!(written.contains("    \"keyboard_mapping\": null,\n    \"tuning.later\": null\n  },"));
    assert!(written.contains("\"system.transmit_block\": 0,\n    \"system.later\": 1E2\n  },"));
    assert!(written.contains("\",\n      \"part.later\": {}\n    }\n  ],"));
    assert_eq!(read(written.as_bytes()), state);
    // A member of a patch that the reader does not know is in its digest.
    let later = initial_with(
        "      \"patch.sha256\"",
        "      \"voice.later\": 1,\n      \"patch.sha256\"",
    );
    let (_, findings) = state::read(later.as_bytes(), DEFAULT_MAX_DEPTH).expect("a state");
    assert!(matches!(
        findings.as_slice(),
        [Finding::Digest {
            place: Place::Part(0),
            ..
        }]
    ));
    // A part taken away goes with what it kept; one added has nothing kept.
    let mut fewer = state.clone();
    assert!(fewer.set_setting(setting("part.count"), settings::Value::Integer(1)));
    assert!(!state::write(&fewer).contains("part.later"));
    assert!(fewer.set_setting(setting("part.count"), settings::Value::Integer(2)));
    assert_eq!(fewer.parts(), State::new().parts());
    assert!(!state::write(&fewer).contains("part.later"));
}

#[test]
fn a_patch_goes_with_what_it_was_read_with() {
    // A part and a voice of the memory with members of a later version's, the patch's and
    // others.
    let digest = "      \"patch.sha256\"";
    let mut text = initial_with(
        digest,
        &format!("      \"part.later\": 1,\n      \"voice.later\": 2,\n{digest}"),
    );
    let start = text.find("      \"voice.op6.eg.rate.1\"").expect("a patch");
    let end = start + text[start..].find("\n    }").expect("the part's end");
    let voice = format!("\"memory\": [{{\"part.on\": true, {}}}]", text[start..end].trim());
    text = text.replacen("\"memory\": []", &voice, 1);
    let (mut state, _) = state::read(text.as_bytes(), DEFAULT_MAX_DEPTH).expect("a state");
    // What a voice has that is not a patch's, this build does not know there, and keeps.
    let written = state::write(&state);
    assert_eq!(written.matches("\"voice.later\": 2").count(), 2);
    let (parts, memory) = written.split_once("  \"memory\": [").expect("the memory");
    assert_eq!(parts.matches("\"part.on\"").count(), 2);
    assert!(memory.contains("\"part.on\": true,\n") && memory.contains("\"part.later\": 1"));
    // Another patch takes the place of the part's, and what it was read with goes; what the
    // part was read with stays.
    assert!(state.set_patch(0, Patch::init()));
    state.memory[0] = Stored::new(Patch::init());
    assert!(!state.set_patch(2, Patch::init()));
    let written = state::write(&state);
    assert!(!written.contains("voice.later"));
    assert_eq!(written.matches("part.later").count(), 1);
    assert_eq!(read(written.as_bytes()), state);
}

#[test]
fn the_count_of_parts_follows_part_count() {
    let mut state = State::new();
    let count = setting("part.count");
    assert!(state.set_setting(count, settings::Value::Integer(5)));
    assert_eq!(state.parts().len(), 5);
    assert!(state.parts()[1..].iter().all(|part| !part.on));
    assert!(state.set_setting(count, settings::Value::Integer(1)));
    assert_eq!(state.parts(), &State::new().parts()[..1]);
    // What the setting does not take, and more parts than memory can be had
    // for, leave the state as it was.
    let before = state.clone();
    assert!(!state.set_setting(count, settings::Value::Integer(0)));
    assert!(!state.set_setting(count, settings::Value::Number(2.0)));
    assert!(!state.set_setting(count, settings::Value::Integer(u64::MAX)));
    assert!(!state.set_setting(u16::MAX, settings::Value::Integer(2)));
    assert_eq!(state, before);
    state.parts_mut()[0].on = false;
    assert_ne!(state, before);
}

/// The rows of each table of STATE-FORMAT.md, by the heading of its section,
/// its header rows left out.
fn tables() -> Vec<(String, Vec<String>)> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/STATE-FORMAT.md");
    let document = std::fs::read_to_string(path).expect("docs/STATE-FORMAT.md");
    let mut heading = String::new();
    let mut rows = Vec::new();
    for line in document.lines() {
        if line.starts_with('#') {
            line.trim_start_matches('#').trim().clone_into(&mut heading);
        } else if line.starts_with("| ") && !line.starts_with("| ---") {
            let cells: Vec<String> = line
                .trim_matches('|')
                .split(" | ")
                .map(|cell| cell.trim().to_owned())
                .collect();
            if !["Number", "Place", "Name", "Member", "Format"].contains(&cells[0].as_str()) {
                rows.push((heading.clone(), cells));
            }
        }
    }
    rows
}

/// What a table's Values say of a parameter's kind.
fn values_of(kind: Kind) -> String {
    let number = |value: f64| json::Number::from_f64(value).expect("a number").as_text().to_owned();
    match kind {
        Kind::Number(most) => format!("0 to {}", number(most)),
        Kind::Signed(most) => format!("\u{2212}{} to {}", number(most), number(most)),
        Kind::Integer(least, most) => format!("integers {least} to {most}"),
        Kind::Numbered(last, name) => format!("integers 1 to {last}, `\"{name}\"`"),
        Kind::Count => "integers 0 to 18446744073709549568 that binary64 holds".to_owned(),
        Kind::Choice(names) => names
            .iter()
            .map(|name| format!("`\"{name}\"`"))
            .collect::<Vec<_>>()
            .join(", "),
        Kind::Switch => "`true`, `false`".to_owned(),
    }
}

#[test]
fn the_document_lists_every_member_by_its_name_and_number() {
    let rows = tables();
    let of = |heading: &str| -> Vec<&Vec<String>> {
        rows.iter()
            .filter(|(at, _)| at == heading)
            .map(|(_, cells)| cells)
            .collect()
    };
    // The parameters, an operator's by the rule of their numbers.
    let mut listed = Vec::new();
    let voice = of("5.1 The voice");
    for operator in 1..=6_u32 {
        for cells in &voice[..21] {
            let place: u32 = cells[0].parse().expect("a place");
            let name = format!("voice.op{operator}.{}", cells[1].trim_matches('`'));
            listed.push((Area::Voice, 21 * (6 - operator) + place, name, cells[2].clone()));
        }
    }
    let supplement = of("5.3 The supplement");
    for operator in 1..=6_u32 {
        for cells in &supplement[..2] {
            let place: u32 = cells[0].parse().expect("a place");
            let name = format!("supplement.op{operator}.{}", cells[1].trim_matches('`'));
            listed.push((Area::Supplement, 2 * (operator - 1) + place, name, cells[2].clone()));
        }
    }
    for (area, cells) in [(Area::Voice, &voice[21..]), (Area::Supplement, &supplement[2..])]
        .into_iter()
        .chain([
            (Area::Function, &of("5.2 The function data")[..]),
            (Area::Part, &of("5.5 What a part has of its own")[..]),
            (Area::Controller, &of("5.6 Where a part's controllers stand")[..]),
        ])
    {
        for cells in cells {
            let number = cells[0].parse().expect("a number");
            listed.push((area, number, cells[1].trim_matches('`').to_owned(), cells[2].clone()));
        }
    }
    // The edges' by the rule of theirs.
    let [edge] = of("5.7 The factors of a graph's edges")[..] else {
        panic!("one rule")
    };
    for (from, to) in (1..=6).flat_map(|from| (1..=6).map(move |to| (from, to))) {
        let name = edge[0].trim_matches('`');
        let name = name
            .replace("opN", &format!("op{from}"))
            .replace("opM", &format!("op{to}"));
        listed.push((Area::Graph, 512 * (from - 1) + to - 1, name, edge[1].clone()));
    }
    listed.sort_by_key(|(area, number, _, _)| (*area, *number));
    // No name holds what a JSON Pointer would escape.
    assert!(listed.iter().all(|(_, _, name, _)| !name.contains(['~', '/'])));
    assert!(SPECS.iter().all(|spec| !spec.name.contains(['~', '/'])));
    let every: Vec<(Area, u32, String, String)> = PartParameter::all(6)
        .map(|parameter| {
            (
                parameter.area(),
                parameter.number(),
                parameter.name(),
                values_of(parameter.kind()),
            )
        })
        .collect();
    assert_eq!(listed, every);
    // The system set-up's.
    let system: Vec<(u16, String, String)> = of("6. The system set-up")
        .iter()
        .map(|cells| {
            let number = cells[0].parse().expect("a number");
            (number, cells[1].trim_matches('`').to_owned(), cells[2].clone())
        })
        .collect();
    let parameters: Vec<(u16, String, String)> = SystemParameter::all()
        .map(|parameter| (parameter.number(), parameter.name(), values_of(parameter.kind())))
        .collect();
    assert_eq!(system, parameters);
}

/// And the settings, in MATH §17's order, as each is written.
#[test]
fn the_document_lists_every_setting_as_it_is_written() {
    let rows = tables();
    let settings = rows.iter().filter(|(at, _)| at == "3. Settings");
    let settings: Vec<(String, String)> = settings
        .map(|(_, cells)| {
            assert_eq!(
                cells[0].parse::<u16>().ok(),
                settings::number_of(cells[1].trim_matches('`'))
            );
            (cells[1].trim_matches('`').to_owned(), cells[2].clone())
        })
        .collect();
    let bounds = |bounds: Bounds| match bounds {
        Bounds::Finite => "any number",
        Bounds::Positive => "a number above 0",
        Bounds::NonNegative => "a number of at least 0",
        Bounds::BelowOne => "a number below 1",
    };
    let specs: Vec<(String, String)> = SPECS
        .iter()
        .map(|spec| {
            let written = match spec.kind {
                settings::Kind::Switch => "`true`, `false`".to_owned(),
                settings::Kind::Choice(names) => names
                    .iter()
                    .map(|name| format!("`\"{name}\"`"))
                    .collect::<Vec<_>>()
                    .join(", "),
                settings::Kind::Number(limits) => bounds(limits).to_owned(),
                settings::Kind::Count(least) => format!("an integer of at least {least}"),
                settings::Kind::Seed => "an integer from 0 to 18446744073709551615".to_owned(),
            };
            (spec.name.to_owned(), written)
        })
        .collect();
    assert_eq!(settings, specs);
}
