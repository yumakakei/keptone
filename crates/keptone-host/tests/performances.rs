// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What performances do in the plugin (docs/DESIGN.md §11.7): the parts that one gives, by its
//! dump or by a program change; the memory of them, and the blocks of the memory of voices; what
//! is saved of them, and what is reported. What a performance gives a part is keptone-model's to
//! say, whose tests have it against references.

use keptone_engine::engine::{Key, Played};
use keptone_host::io::{Message, Output};
use keptone_host::parameters::Parameter;
use keptone_host::plugin::{Ask, Plugin};
use keptone_host::processor::Processor;
use keptone_host::sysex::{Changed, Sysex};
use keptone_host::values::{BANK, Naming, ROOM, Selected, Values};
use keptone_math::room;
use keptone_model::arrangement::Arrangement;
use keptone_model::dx7ii::Index;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::performance::SensitivityScale;
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, Performed, Place, State, Stored};
use keptone_model::system::{Block, ProgramSelect};
use keptone_model::syx::{
    self, Channel, Content, Export, KeptPerformance, Options, PerformanceForm, Requested, Sysex as Read,
};
use keptone_model::voice::{Name, Parameter as Of, Voice};

/// The host's rate.
const RATE: f64 = 48_000.0;

/// How the sensitivities of a performance's are taken here.
const LINEAR: SensitivityScale = SensitivityScale::Linear;

/// `SplitMix64`.
struct Random(u64);

impl Random {
    /// A number from 0 to `largest`.
    fn up_to(&mut self, largest: u8) -> u8 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        u8::try_from((z ^ (z >> 31)) % (u64::from(largest) + 1)).expect("at most the largest")
    }

    /// A performance of any data that a form has.
    fn performance(&mut self, form: PerformanceForm) -> KeptPerformance {
        let data: Vec<u8> = (0..form.length()).map(|_| self.up_to(form.largest())).collect();
        KeptPerformance::new(form, &data).expect("data of the form")
    }
}

/// The dump of one performance, or that of a memory's, on a channel.
fn dump(channel: u8, performances: &[KeptPerformance]) -> Vec<u8> {
    let form = performances[0].form();
    let (names, digits): (&[u8], bool) = match form {
        PerformanceForm::Dx1 | PerformanceForm::Dx1Packed => (b"", false),
        PerformanceForm::Dx7ii if performances.len() == 1 => (b"LM  8973PE", false),
        PerformanceForm::Dx7ii => (b"LM  8973PM", false),
        PerformanceForm::Tx802 => (b"LM  8952PE", true),
        PerformanceForm::Tx802Packed => (b"LM  8952PM", true),
    };
    let format = match form {
        PerformanceForm::Dx1 => 0x01,
        PerformanceForm::Dx1Packed => 0x02,
        _ => 0x7e,
    };
    let data = performances.iter().map(|performance| {
        let bytes = performance.data();
        let written = || {
            bytes
                .iter()
                .flat_map(|byte| format!("{byte:02X}").into_bytes())
                .collect()
        };
        if digits { written() } else { bytes.to_vec() }
    });
    // The TX802 has a group for each performance, whose count leaves its names out.
    let groups: Vec<Vec<u8>> = if digits {
        data.collect()
    } else {
        vec![data.collect::<Vec<_>>().concat()]
    };
    let mut message = vec![0xf0, 0x43, channel, format];
    for group in groups {
        let count = group.len() + if digits { 0 } else { names.len() };
        message.extend([count >> 7, count & 0x7f].map(|half| u8::try_from(half).expect("seven bits")));
        let counted = [names, &group].concat();
        let sum = counted.iter().fold(0_u8, |sum, &byte| sum.wrapping_add(byte));
        message.extend(counted);
        message.push(sum.wrapping_neg() & 0x7f);
    }
    message.push(0xf7);
    message
}

/// So many voices, no two alike, of steps alone, each with a name that no dump could hold.
fn voices(count: usize) -> Vec<Patch> {
    let mut patches = vec![Patch::init(); count];
    for (place, patch) in patches.iter_mut().enumerate() {
        // The output levels of OP6 and OP5.
        for (number, level) in [(16, place % 100), (37, place / 100)] {
            let parameter = Of::new(number).expect("a parameter");
            let level = f64::from(u8::try_from(level).expect("a level"));
            assert!(patch.voice.set_value(parameter, level));
        }
        patch.voice.name = Name::new(format!("音色 {place}, a longer name"));
    }
    patches
}

/// A setting's number.
fn number(name: &str) -> u16 {
    settings::number_of(name).expect("a setting")
}

/// A state of so many parts, each as a part starts but for a channel and a name of its own, with
/// voices in its memory.
fn furnished(parts: u8, voices: &[Patch]) -> State {
    let mut state = State::new();
    assert!(state.set_setting(number("part.count"), Value::Integer(u64::from(parts))));
    for (at, part) in (0..).zip(state.parts_mut()) {
        *part = Part::initial(true);
        (part.omni, part.channel) = (false, Index::new(at).expect("a channel"));
        part.lowest_key = Index::new(at + 1).expect("a key");
        part.patch.voice.name = Name::new(format!("part {at}"));
    }
    state.memory = voices.iter().cloned().map(Stored::new).collect();
    state
}

/// The parts that a performance gives those of a state, each voice that its memory holds with its
/// name.
fn performed(state: &State, performance: KeptPerformance, place: Option<usize>) -> Vec<Part> {
    let mut parts = state.parts().to_vec();
    let setup = state.setup.as_ref().map(|stored| *stored.value());
    Arrangement::new(performance, place, setup).lay(&mut parts, LINEAR, |part, _, place| {
        if let Some(stored) = state.memory.get(place) {
            (part.patch, part.program) = (stored.value().clone(), Some(place));
        }
    });
    parts
}

/// The parts of values, with the names that their patches have now, those of a state's.
fn named(values: &Values, state: &State) -> Vec<Part> {
    let given = |place| match place {
        Place::Part(part) => state.parts().get(part).map(|part| &part.patch.voice.name),
        Place::Memory(place) => state.memory.get(place).map(|stored| &stored.value().voice.name),
    };
    let name = |part| values.name(part).map(|naming: &Naming| naming.name(given));
    let mut parts = values.parts.clone();
    for (at, part) in parts.iter_mut().enumerate() {
        part.patch.voice.name = name(at).expect("a name");
    }
    parts
}

/// What a message of the first group changes.
fn take(values: &mut Values, message: &[u8]) -> Vec<Changed> {
    let mut sysex = Sysex::new(values.parts.len(), Options::default(), LINEAR);
    let mut all = Vec::new();
    sysex.take(0, message, values, &mut |changed| all.push(changed));
    all
}

/// The forms of a dump of one performance.
const SINGLE: [PerformanceForm; 3] = [PerformanceForm::Dx1, PerformanceForm::Dx7ii, PerformanceForm::Tx802];

#[test]
fn a_performance_gives_the_parts_what_it_has_and_the_voices_that_it_means() {
    let mut random = Random(0x7065_7266);
    let voices = voices(100);
    let (mut given, mut kept) = (0, 0);
    for draw in 0..300 {
        let form = SINGLE[draw % SINGLE.len()];
        let count = [1, 2, 5, 8, 9][draw % 5];
        let state = furnished(count, &voices);
        let mut values = Values::of(&state);
        let performance = random.performance(form);
        // Whatever channel it names, and whatever the parts receive.
        let message = dump(random.up_to(15), &[performance]);
        assert_eq!(take(&mut values, &message), [Changed::Parts]);
        let expected = performed(&state, performance, None);
        assert_eq!(named(&values, &state), expected, "{form:?} for {count} parts");
        let now = Performed {
            performance,
            place: None,
        };
        assert_eq!((values.performance(), values.performed()), (Some(&now), 1));
        for part in expected.iter().filter(|part| part.on) {
            *(if part.program.is_some() { &mut given } else { &mut kept }) += 1;
        }
        // Nothing else.
        assert_eq!(values.memory, Values::of(&state).memory);
        assert_eq!(values.performances.held(), []);
        assert_eq!(values.system, state.system);
    }
    assert!(given > 300 && kept > 50, "{given} {kept}");
}

#[test]
fn a_performance_parts_a_voice_from_what_came_before_it() {
    let seeds = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx");
    let supplement = std::fs::read(seeds.join("supplement.syx")).expect("a seed");
    let supplement = syx::read(&supplement, Options::default())
        .find(
            |message| matches!(&message.result, Ok(Read::Dump(dump)) if matches!(dump.content, Content::Supplement(_))),
        )
        .map(|message| supplement[message.offset..message.offset + message.length].to_vec())
        .expect("the dump of a supplement");
    let channel = Channel::new(supplement[2] & 0x0f).expect("a channel");
    let voice = syx::write_voice(&Voice::init(), channel, Export::default()).0;
    let performance = dump(0, &[KeptPerformance::initial(PerformanceForm::Dx7ii)]);
    for (messages, whole) in [
        (vec![&supplement, &voice], true),
        (vec![&supplement, &performance, &voice], false),
        (vec![&performance, &supplement, &voice], true),
    ] {
        let mut values = Values::of(&State::new());
        values.parts[0] = Part::initial(true);
        let mut sysex = Sysex::new(values.parts.len(), Options::default(), LINEAR);
        for message in messages {
            sysex.take(0, message, &mut values, &mut |_| ());
        }
        assert_eq!(values.parts[0].patch.supplement.is_some(), whole);
    }
}

#[test]
fn a_dump_of_many_goes_to_their_memory() {
    let mut random = Random(0x6d65_6d6f);
    let mut state = furnished(2, &voices(3));
    for (form, count) in [
        (PerformanceForm::Dx1Packed, 64),
        (PerformanceForm::Dx7ii, 32),
        (PerformanceForm::Tx802Packed, 64),
        (PerformanceForm::Tx802Packed, 5),
    ] {
        for before in [0, 40, 70] {
            state.performances = (0..before)
                .map(|_| Stored::new(random.performance(PerformanceForm::Tx802)))
                .collect();
            let mut values = Values::of(&state);
            let came: Vec<KeptPerformance> = (0..count).map(|_| random.performance(form)).collect();
            let message = dump(random.up_to(15), &came);
            // A protected memory takes none.
            values.system.memory_protect = true;
            assert_eq!(take(&mut values, &message), []);
            assert_eq!(values.performances.held().len(), before);
            values.system.memory_protect = false;
            assert_eq!(take(&mut values, &message), [Changed::Memory]);
            // Those that lay beyond it stay.
            let held = values.performances.held();
            assert_eq!(held.len(), before.max(count));
            assert_eq!(held[..count], came);
            let others = state.performances.iter().skip(count).map(Stored::value);
            assert!(held[count..].iter().eq(others));
            // It gives the parts nothing.
            assert_eq!(
                (named(&values, &state), values.performed()),
                (state.parts().to_vec(), 0)
            );
        }
    }
}

#[test]
fn a_program_change_selects_what_the_set_up_says() {
    let mut random = Random(0x7072_6f67);
    let mut state = furnished(3, &voices(20));
    state.performances = [
        PerformanceForm::Dx1,
        PerformanceForm::Dx7ii,
        PerformanceForm::Tx802Packed,
    ]
    .map(|form| Stored::new(random.performance(form)))
    .into();
    // One of the TX7's memory, which means the voice of its own place.
    let of_the_tx7 = KeptPerformance::new(PerformanceForm::Dx1Packed, &[0; 64]).expect("data of the form");
    state.performances.push(Stored::new(of_the_tx7));
    let (voice, performance) = (ProgramSelect::Voice, ProgramSelect::Performance);
    let cases = [
        // What it selects, on which channel, whether any does, and what one on the channel 2 does.
        (voice, None, true, Some(Selected::Voice(2))),
        (voice, Some(2), true, Some(Selected::Voice(2))),
        (performance, None, true, Some(Selected::Performance)),
        (performance, Some(2), true, Some(Selected::Performance)),
        (performance, Some(1), true, Some(Selected::Voice(2))),
        (voice, None, false, None),
        (performance, None, false, None),
    ];
    for (select, channel, on, selected) in cases {
        (state.system.program_select, state.system.performance_channel) = (select, channel);
        state.system.program_change = on;
        for place in 0..4 {
            let mut values = Values::of(&state);
            assert_eq!(values.program(2, place, LINEAR), selected, "{select:?} {channel:?}");
            let held = *state.performances[place].value();
            let mut expected = state.parts().to_vec();
            match selected {
                Some(Selected::Voice(part)) => {
                    expected[part].patch = state.memory[place].value().clone();
                    expected[part].program = Some(place);
                }
                Some(Selected::Performance) => expected = performed(&state, held, Some(place)),
                None => {}
            }
            assert_eq!(named(&values, &state), expected, "{select:?} {channel:?}");
            let now = Performed {
                performance: held,
                place: Some(place),
            };
            let kept = (selected == Some(Selected::Performance)).then_some(&now);
            assert_eq!(values.performance(), kept);
        }
        // Nothing where the memory holds nothing.
        let (mut values, place) = (Values::of(&state), if selected == cases[2].3 { 4 } else { 20 });
        assert_eq!(values.program(2, place, LINEAR), None);
        assert_eq!(values, Values::of(&state));
    }
    // On a channel that no part receives, a performance all the same.
    let mut values = Values::of(&state);
    values.system.program_change = true;
    assert_eq!(values.program(200, 3, LINEAR), Some(Selected::Performance));
    assert_eq!(values.parts[0].program, Some(3), "the voice of its own place");
    let mut values = Values::of(&state);
    (values.system.program_change, values.system.program_select) = (true, voice);
    assert_eq!(values.program(200, 3, LINEAR), None);
}

#[test]
fn what_lies_before_a_block_without_a_voice_is_voice_init() {
    let seeds = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx");
    let supplements = std::fs::read(seeds.join("supplements.syx")).expect("a seed");
    let mut state = furnished(1, &voices(3));
    let mut values = Values::of(&state);
    // The supplements of the first block, of which only the first three have a voice.
    assert_eq!(take(&mut values, &supplements), [Changed::Memory]);
    values.system.receive_block = block_of(1.0);
    assert_eq!(take(&mut values, &bank(0).0), [Changed::Memory]);
    let held = values.memory.voices();
    assert_eq!(held.len(), 64);
    assert!(held[..3].iter().all(|patch| patch.supplement.is_some()));
    assert!(held[3..32].iter().all(|patch| *patch == Patch::init()));
    // They belong to the voices that come for that block next.
    state.memory.clear();
    let mut values = Values::of(&state);
    take(&mut values, &supplements);
    assert_eq!(values.memory.voices().len(), 0);
    assert_eq!(take(&mut values, &bank(0).0), [Changed::Memory]);
    assert_eq!(values.memory.voices().len(), 32);
}

/// A block of the memory of voices.
fn block_of(number: f64) -> Block {
    Block::new(number).expect("a block")
}

/// The dump of 32 voices, whose numbers go on from a first one, and what it holds.
fn bank(first: usize) -> (Vec<u8>, Vec<Voice>) {
    let mut read: Vec<Voice> = voices(first + BANK).drain(first..).map(|patch| patch.voice).collect();
    for (place, voice) in read.iter_mut().enumerate() {
        voice.name = Name::new(format!("VOICE {:4}", first + place));
    }
    let voices: &[Voice; BANK] = read.first_chunk().expect("32 voices");
    let channel = Channel::new(9).expect("a channel");
    (syx::write_bank(voices, channel, Export::default()).0, read)
}

#[test]
fn a_dump_of_voices_goes_to_the_block_that_receives_it() {
    let (message, read) = bank(0);
    for before in [0, 5, 32, 40, 100, 200] {
        let mut state = furnished(1, &voices(before));
        for number in [0.0, 1.0, 2.0, 5.0] {
            state.system.receive_block = block_of(number);
            let mut values = Values::of(&state);
            assert_eq!(take(&mut values, &message), [Changed::Memory]);
            let first = state.system.receive_block.first_place();
            let held = values.memory.voices();
            assert_eq!(held.len(), before.max(first + BANK), "{before} {number}");
            for (place, (patch, naming)) in held.iter().zip(values.memory.names()).enumerate() {
                let given = |place| match place {
                    Place::Memory(place) => state.memory.get(place).map(|stored| &stored.value().voice.name),
                    Place::Part(_) => None,
                };
                let mut patch = patch.clone();
                patch.voice.name = naming.name(given);
                let expected = match (place.checked_sub(first), state.memory.get(place)) {
                    (Some(at @ 0..BANK), _) => Patch {
                        voice: read[at].clone(),
                        supplement: None,
                        fractional_scaling: None,
                    },
                    (_, Some(stored)) => stored.value().clone(),
                    // Before the block, where it held none.
                    _ => Patch::init(),
                };
                assert_eq!(patch, expected, "{before} {number} {place}");
            }
        }
    }
}

#[test]
fn a_block_has_the_room_that_there_is() {
    let (message, _) = bank(0);
    let mut state = furnished(1, &voices(3));
    // Room for the first two blocks there always is.
    state.system.receive_block = block_of(1.0);
    let values = room::within(Some(0), || Values::of(&state));
    assert_eq!(values.memory.room(), ROOM);
    // For any other where there is memory for it, for the main thread's, the audio thread's and
    // the three between them; which for the largest there never is.
    state.system.receive_block = block_of(9.0);
    let room = |bytes: usize| {
        let bytes = u64::try_from(bytes).expect("a few");
        room::within(Some(bytes), || Values::of(&state)).memory.room()
    };
    let needed = 5 * 320 * size_of::<(Patch, Naming)>();
    assert_eq!((room(needed), room(needed - 1)), (320, ROOM));
    state.system.receive_block = block_of(18_446_744_073_709_549_568.0);
    let values = Values::of(&state);
    assert_eq!(values.memory.room(), ROOM);
    let mut taken = values.clone();
    assert_eq!(take(&mut taken, &message), []);
    assert_eq!(taken, values);
}

/// A key's start on a channel.
fn on(channel: u8, key: u8) -> Message<'static> {
    Message::NoteOn {
        channel,
        key: Key::new(key).expect("a key"),
        velocity: 100.0,
        id: None,
    }
}

/// A system-exclusive message of the first group.
const fn sysex(bytes: &[u8]) -> Message<'_> {
    Message::Sysex { group: 0, bytes }
}

/// A program change of MIDI's on a channel of the first group.
const fn program(channel: u8, place: u8) -> Message<'static> {
    Message::Midi {
        group: 0,
        bytes: [0xc0 | channel, place, 0],
    }
}

/// What a plugin sends its host.
#[derive(Debug, Default)]
struct Sent {
    renewed: Vec<(u32, usize)>,
    messages: Vec<Vec<u8>>,
}

impl Output for Sent {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, _: u32, _: Parameter, _: f64) {}

    fn renewed(&mut self, sample: u32, part: usize) {
        self.renewed.push((sample, part));
    }

    fn sysex(&mut self, _: u32, _: u8, bytes: &[u8]) {
        self.messages.push(bytes.to_vec());
    }
}

/// A performance of the DX7II's that splits the keys between two of the memory's voices, B's an
/// octave higher.
fn split() -> KeptPerformance {
    let mut split = KeptPerformance::initial(PerformanceForm::Dx7ii);
    for (number, step) in [(0, 2), (1, 7), (2, 12), (7, 59), (14, 36)] {
        assert!(split.put(number, step));
    }
    split
}

#[test]
fn a_performance_sounds_from_its_sample_on() {
    let mut voices = voices(20);
    for (place, patch) in voices.iter_mut().enumerate() {
        // Two operators, whose ratio the voice's place gives.
        let ratio = Of::new(18).expect("OP6's coarse frequency");
        assert!(
            patch
                .voice
                .set_value(ratio, f64::from(u32::try_from(place).expect("a few")))
        );
        assert!(patch.voice.set_value(Of::new(134).expect("the algorithm"), 31.0));
    }
    let mut state = furnished(2, &voices);
    state.performances.push(Stored::new(split()));
    state.system.program_select = ProgramSelect::Performance;
    let message = dump(3, &[split()]);
    for (selects, place) in [(sysex(&message), None), (program(5, 0), Some(0))] {
        let render = |state: &State, messages: &[(u32, Message<'_>)]| {
            let mut processor = Processor::new(state.settings(), RATE, Values::of(state), None).expect("a processor");
            let (mut left, mut right, mut sent) = (vec![0.0; 3000], vec![0.0; 3000], Sent::default());
            processor.process(&messages, &mut sent, &mut [&mut left, &mut right]);
            (left, sent, processor.values().clone())
        };
        let mut after = state.clone();
        after.parts_mut().clone_from_slice(&performed(&state, split(), place));
        assert_eq!(
            (after.parts()[1].program, after.parts()[1].lowest_key.get()),
            (Some(12), 60)
        );
        for key in [40, 72] {
            // The note comes with it, and belongs to a part that receives its channel then.
            let (given, sent, values) = render(&state, &[(1000, selects), (1000, on(9, key))]);
            let (expected, ..) = render(&after, &[(1000, on(9, key))]);
            assert_eq!(sent.renewed, [(1000, 0), (1000, 1)]);
            assert_eq!(named(&values, &state), after.parts());
            assert!(expected.iter().any(|x| x.abs() > 0.05), "a note that is heard");
            for (n, (a, b)) in given.iter().zip(&expected).enumerate() {
                assert!((a - b).abs() <= 1e-9, "sample {n}: {a} against {b}");
            }
            // Before it no part receives the channel.
            let (silent, ..) = render(&state, &[(999, on(9, key)), (1000, selects)]);
            assert!(silent.iter().all(|&x| x == 0.0));
        }
    }
}

/// A plugin of a state, active.
fn active(state: &State) -> Plugin {
    let plugin = Plugin::new();
    plugin.load(state::write(state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    assert_eq!(plugin.attend().expect("a word").reports, Vec::<String>::new());
    plugin
}

/// A block of messages, one a sample, and what the plugin sends in it.
fn block(plugin: &Plugin, messages: &[Message<'_>]) -> Sent {
    let messages: Vec<(u32, Message<'_>)> = (0..).zip(messages.iter().copied()).collect();
    let (mut left, mut right, mut sent) = ([0.0; 64], [0.0; 64], Sent::default());
    plugin
        .process(&messages.as_slice(), &mut sent, &mut [&mut left, &mut right])
        .expect("an active plugin");
    sent
}

#[test]
fn the_sensitivities_of_a_performance_are_taken_as_the_settings_say() {
    let mut performance = KeptPerformance::initial(PerformanceForm::Dx1);
    let range = PartParameter::of_name("function.modulation_wheel.range").expect("a parameter");
    // The side A's modulation wheel's, 7 of 15 (MATH §7.4): 99/15 a step, or ⌊53s/8⌋.
    assert!(performance.put(9, 7));
    let mut state = furnished(1, &voices(1));
    state.performances = vec![Stored::new(performance)];
    state.system.program_select = ProgramSelect::Performance;
    for (scale, expected) in [(0, 46.2), (1, 46.0)] {
        assert!(state.set_setting(number("syx.performance_sensitivity"), Value::Choice(scale)));
        for message in [sysex(&dump(0, &[performance])), program(0, 0)] {
            let plugin = active(&state);
            block(&plugin, &[message]);
            let value = plugin.value(Parameter::Part(0, range)).expect("a value");
            assert!((value - expected).abs() < 1e-12, "{value} for {expected}");
        }
    }
}

/// The state that a plugin saves.
fn saved(plugin: &Plugin) -> State {
    let text = plugin.save().expect("a state");
    let (state, findings) = state::read(text.as_bytes(), 64).expect("a state");
    assert_eq!(findings, []);
    state
}

#[test]
fn what_is_kept_is_saved() {
    let mut random = Random(0x7361_7665);
    let mut state = furnished(2, &voices(128));
    // One of the TX7's set-ups of parts, that has every voice.
    let one = split();
    let plugin = active(&state);
    assert_eq!(saved(&plugin), state);
    block(&plugin, &[sysex(&dump(3, &[one]))]);
    let parts = performed(&state, one, None);
    state.parts_mut().clone_from_slice(&parts);
    state.performance = Some(Stored::new(Performed {
        performance: one,
        place: None,
    }));
    assert_eq!(saved(&plugin), state);
    let attention = plugin.attend().expect("a word");
    assert_eq!(
        (attention.asks, attention.reports),
        (vec![Ask::Values, Ask::Changed], vec![])
    );
    // Many, one of which a program change selects once the set-up has it so.
    let many: Vec<KeptPerformance> = (0..64)
        .map(|_| random.performance(PerformanceForm::Tx802Packed))
        .collect();
    block(&plugin, &[sysex(&dump(0, &many))]);
    state.performances = many.iter().copied().map(Stored::new).collect();
    assert_eq!(saved(&plugin), state);
    assert_eq!(plugin.attend().expect("a word").asks, [Ask::Values, Ask::Changed]);
    state.system.program_select = ProgramSelect::Performance;
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    block(&plugin, &[program(4, 20)]);
    let parts = performed(&state, many[20], Some(20));
    state.parts_mut().clone_from_slice(&parts);
    state.performance = Some(Stored::new(Performed {
        performance: many[20],
        place: Some(20),
    }));
    assert_eq!(saved(&plugin), state);
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(saved(&plugin), state);
}

#[test]
fn what_a_later_version_put_beside_a_performance_goes_with_it() {
    let mut random = Random(0x6c61_7465);
    let mut state = furnished(1, &voices(2));
    let many: Vec<KeptPerformance> = (0..3).map(|_| random.performance(PerformanceForm::Dx7ii)).collect();
    state.performances = many.iter().copied().map(Stored::new).collect();
    state.performance = Some(Stored::new(Performed {
        performance: many[1],
        place: None,
    }));
    let text = state::write(&state).replace("\"data\":", "\"tomorrow\": 3,\n\"data\":");
    let (state, _) = state::read(text.as_bytes(), 64).expect("a state");
    let known = |state: &State| state::write(state).matches("tomorrow").count();
    assert_eq!(known(&state), 4);
    let plugin = active(&state);
    // The one that they have already, in the memory too, and then others.
    block(&plugin, &[sysex(&dump(0, &[many[1]]))]);
    assert_eq!(known(&saved(&plugin)), 4);
    block(&plugin, &[sysex(&dump(0, &[many[2]]))]);
    assert_eq!(known(&saved(&plugin)), 3);
    let mut others: Vec<KeptPerformance> = (0..32).map(|_| random.performance(PerformanceForm::Dx7ii)).collect();
    others[1] = many[1];
    block(&plugin, &[sysex(&dump(0, &others))]);
    let now = saved(&plugin);
    assert_eq!((known(&now), now.performances.len()), (1, 32));
    assert_eq!(now.performances[1], state.performances[1]);
}

#[test]
fn what_the_parts_have_not_is_reported() {
    let state = furnished(2, &voices(10));
    let reports = |state: &State, messages: &[KeptPerformance]| {
        let plugin = active(state);
        let messages: Vec<Vec<u8>> = messages.iter().map(|one| dump(0, &[*one])).collect();
        let messages: Vec<Message<'_>> = messages.iter().map(|message| sysex(message)).collect();
        block(&plugin, &messages);
        let reports = plugin.attend().expect("a word").reports;
        assert_eq!(
            plugin.attend().expect("a word").reports,
            Vec::<String>::new(),
            "told once"
        );
        reports
    };
    let beyond = |count| format!("a performance has more parts than `part.count` gives: {count} of them do not sound");
    let lacks = |voice, part| {
        format!("a performance has voice {voice} for part {part}, which keeps its own, as the memory holds none there")
    };
    // Eight instruments of a tone generator each, whose voices are the memory's third and others.
    let mut eight = KeptPerformance::initial(PerformanceForm::Tx802);
    for generator in 0..8 {
        assert!(eight.put(generator, generator));
        assert!(eight.put(16 + generator, 2 + 20 * (generator % 2)));
    }
    assert_eq!(reports(&state, &[eight]), [beyond(6), lacks(23, 2)]);
    assert_eq!(reports(&furnished(9, &voices(30)), &[eight]), Vec::<String>::new());
    // A part that is off has no voice to miss.
    let mut single = split();
    assert!(single.put(0, 0) && single.put(1, 9) && single.put(2, 99));
    assert_eq!(reports(&state, &[single]), Vec::<String>::new());
    assert_eq!(reports(&furnished(1, &voices(10)), &[single]), Vec::<String>::new());
    assert_eq!(reports(&furnished(1, &voices(10)), &[split()]), [beyond(1)]);
    assert_eq!(reports(&state, &[split()]), [lacks(13, 2)]);
    // Of more than one within a block, the last.
    assert_eq!(reports(&state, &[eight, single]), Vec::<String>::new());
    assert_eq!(reports(&state, &[single, eight]), [beyond(6), lacks(23, 2)]);
}

#[test]
fn a_state_loaded_while_the_plugin_plays_has_room_of_its_own() {
    let mut random = Random(0x726f_6f6d);
    let plugin = active(&furnished(2, &voices(1)));
    block(&plugin, &[]);
    // Whose memories, and the block that receives, lie beyond those of the state before.
    let mut state = furnished(2, &voices(70));
    state.system.receive_block = block_of(3.0);
    state.system.program_select = ProgramSelect::Performance;
    state.performances = (0..150)
        .map(|_| Stored::new(random.performance(PerformanceForm::Dx7ii)))
        .collect();
    plugin.load(state::write(&state).as_bytes()).expect("a state");
    assert_eq!(saved(&plugin), state, "which has yet to sound");
    let (message, read) = bank(0);
    block(&plugin, &[sysex(&message), program(0, 127)]);
    state.memory.resize_with(96, || Stored::new(Patch::init()));
    state.memory.extend(read.into_iter().map(|voice| {
        Stored::new(Patch {
            voice,
            supplement: None,
            fractional_scaling: None,
        })
    }));
    let performance = *state.performances[127].value();
    let parts = performed(&state, performance, Some(127));
    state.parts_mut().clone_from_slice(&parts);
    state.performance = Some(Stored::new(Performed {
        performance,
        place: Some(127),
    }));
    assert_eq!(saved(&plugin), state);
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(saved(&plugin), state);
}

#[test]
fn a_request_for_voices_is_answered_with_the_block_that_is_sent() {
    let mut state = furnished(1, &[]);
    let voices: Vec<Voice> = [0, 32, 64].into_iter().flat_map(|first| bank(first).1).collect();
    state.memory = voices
        .iter()
        .map(|voice| {
            Stored::new(Patch {
                voice: voice.clone(),
                supplement: None,
                fractional_scaling: None,
            })
        })
        .collect();
    let request = syx::write_request(Channel::new(2).expect("a channel"), Requested::Bank);
    for (number, first) in [(0.0, 0), (1.0, 32), (2.0, 64), (3.0, 96), (1e19, usize::MAX)] {
        state.system.transmit_block = block_of(number);
        // The one that receives has no part in it.
        state.system.receive_block = block_of(1.0);
        let plugin = active(&state);
        block(&plugin, &[sysex(&request)]);
        plugin.attend().expect("a word");
        let sent = block(&plugin, &[]);
        let [answer] = &sent.messages[..] else {
            panic!("{number}: {} answers", sent.messages.len());
        };
        let Ok(Read::Dump(dump)) = syx::decode(answer, Options::default()) else {
            panic!("a dump");
        };
        let Content::Bank(sent) = dump.content else {
            panic!("a bank");
        };
        for (place, voice) in sent.iter().enumerate() {
            let held = voices.get(first.saturating_add(place));
            assert_eq!(voice, held.unwrap_or(&Voice::init()), "{number} {place}");
        }
    }
}

#[test]
fn a_dump_that_a_memory_does_not_take_is_reported() {
    let (voices, _) = bank(0);
    let performances = dump(0, &vec![split(); 32]);
    let single = dump(0, &[split()]);
    let voice = syx::write_voice(&Voice::init(), Channel::new(0).expect("a channel"), Export::default()).0;
    let reports = |state: &State, message: &[u8]| {
        let plugin = active(state);
        block(&plugin, &[sysex(message)]);
        plugin.attend().expect("a word").reports
    };
    let mut state = furnished(2, &self::voices(30));
    for message in [&voices, &performances, &single, &voice] {
        assert_eq!(reports(&state, message), Vec::<String>::new());
    }
    // One without the memory that its places would take, which the performances have.
    state.system.receive_block = block_of(1e19);
    let no_room = "a dump that came was not taken: there is no memory for the block of voices that is to receive it";
    assert_eq!(reports(&state, &voices), [no_room]);
    for message in [&performances, &single, &voice] {
        assert_eq!(reports(&state, message), Vec::<String>::new());
    }
    state.system.memory_protect = true;
    for message in [&voices, &performances] {
        let protected = "a dump that came was not taken: the memories are protected";
        assert_eq!(reports(&state, message), [protected]);
    }
    for message in [&single, &voice] {
        assert_eq!(reports(&state, message), Vec::<String>::new());
    }
}
