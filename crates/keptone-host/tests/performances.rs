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
use keptone_host::sysex::{Changed, Rules, Sysex};
use keptone_host::values::{BANK, Naming, ROOM, Selected, Values};
use keptone_math::room;
use keptone_model::arrangement::Arrangement;
use keptone_model::dx7ii::{self, Index};
use keptone_model::id::{Area, PartParameter};
use keptone_model::part::{KeyFilter, NoteLimit, NoteShift, Part};
use keptone_model::patch::Patch;
use keptone_model::performance::{DxPerformanceParameter, VoiceSelect};
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, Performed, Place, State, Stored};
use keptone_model::system::{Block, MasterTune, ProgramSelect};
use keptone_model::syx::{
    self, Change, Channel, Content, Dx7iiPerformanceStep, Export, FamilyPerformance, Instrument, KeptDump,
    KeptPerformance, KeptSetup, Options, PerformanceForm, PerformanceStep, Requested, SetupForm, Sysex as Read,
    SystemStep, Tx802PerformanceStep, TxFunctionParameter, TxStep, UniversalName,
};
use keptone_model::tx802;
use keptone_model::voice::{Name, Parameter as Of, Voice};

/// The host's rate.
const RATE: f64 = 48_000.0;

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

    /// A system set-up of any data, or none.
    fn setup(&mut self) -> Option<KeptSetup> {
        let form = *SetupForm::ALL.get(usize::from(self.up_to(3)))?;
        let data: Vec<u8> = (0..form.length()).map(|_| self.up_to(0x7f)).collect();
        KeptSetup::new(form, &data)
    }
}

/// The dump of a system set-up, on a channel.
fn setup_dump(channel: u8, setup: &KeptSetup) -> Vec<u8> {
    let names: &[u8] = match setup.form() {
        SetupForm::Dx7ii | SetupForm::Dx7s => b"LM  8973S ",
        SetupForm::Tx802 => b"LM  8952S ",
    };
    let counted = [names, setup.data()].concat();
    let half = |half: usize| u8::try_from(half).expect("seven bits");
    let sum = counted.iter().fold(0_u8, |sum, &byte| sum.wrapping_add(byte));
    let head = [
        0xf0,
        0x43,
        channel,
        0x7e,
        half(counted.len() >> 7),
        half(counted.len() & 0x7f),
    ];
    [&head[..], &counted, &[sum.wrapping_neg() & 0x7f, 0xf7]].concat()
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
    Arrangement::new(performance, place, setup).lay(&mut parts, |part, _, place| {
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
    let mut sysex = Sysex::new(values.parts.len(), Rules::default());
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
    let parameter = dx7ii::SystemParameter::new(0).expect("a parameter");
    let step = SystemStep::new(parameter, 1).expect("a step");
    let change = syx::write_change(channel, Change::System(step));
    for (messages, whole) in [
        (vec![&supplement, &voice], true),
        (vec![&supplement, &performance, &voice], false),
        (vec![&supplement, &change, &voice], false),
        (vec![&performance, &supplement, &voice], true),
    ] {
        let mut values = Values::of(&State::new());
        values.parts[0] = Part::initial(true);
        let mut sysex = Sysex::new(values.parts.len(), Rules::default());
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
            assert_eq!(values.program(2, place), selected, "{select:?} {channel:?}");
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
        assert_eq!(values.program(2, place), None);
        assert_eq!(values, Values::of(&state));
    }
    // On a channel that no part receives, a performance all the same.
    let mut values = Values::of(&state);
    values.system.program_change = true;
    assert_eq!(values.program(200, 3), Some(Selected::Performance));
    assert_eq!(values.parts[0].program, Some(3), "the voice of its own place");
    let mut values = Values::of(&state);
    (values.system.program_change, values.system.program_select) = (true, voice);
    assert_eq!(values.program(200, 3), None);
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

/// Where a change writes: a parameter of a performance's, or a byte of a set-up's.
#[derive(Debug, Clone, Copy)]
enum Item {
    Performance(u8),
    Setup(u16),
}

/// Every change of one parameter that the instruments have of a performance or of a system set-up,
/// each to a step drawn within its scale, with the instrument and where it writes, a side's into
/// the side A.
fn changes(random: &mut Random) -> Vec<(Instrument, Item, Change)> {
    let mut changes = Vec::new();
    for parameter in DxPerformanceParameter::all() {
        let step = PerformanceStep::new(parameter, random.up_to(parameter.largest())).expect("a step");
        if let Some(of) = parameter.of(VoiceSelect::A) {
            let item = Item::Performance(of.number());
            changes.push((Instrument::Dx1, item, Change::Performance(step)));
        }
    }
    for parameter in dx7ii::PerformanceParameter::all() {
        let step = Dx7iiPerformanceStep::new(parameter, random.up_to(parameter.largest())).expect("a step");
        let item = Item::Performance(parameter.number());
        changes.push((Instrument::Dx7ii, item, Change::Dx7iiPerformance(step)));
    }
    for parameter in dx7ii::SystemParameter::all().filter(|parameter| parameter.byte() < 20) {
        let step = SystemStep::new(parameter, random.up_to(parameter.largest())).expect("a step");
        let item = Item::Setup(u16::from(parameter.byte()));
        changes.push((Instrument::Dx7ii, item, Change::System(step)));
    }
    for parameter in tx802::PerformanceParameter::all() {
        // Of two bytes of data, or of one.
        let largest = parameter.largest().min(if parameter.is_wide() { 0xff } else { 0x7f });
        let step = Tx802PerformanceStep::new(parameter, random.up_to(largest)).expect("a step");
        let item = Item::Performance(parameter.number());
        changes.push((Instrument::Tx802, item, Change::Tx802Performance(step)));
    }
    changes
}

/// Values whose parts and system set-up have been changed at random, some of them by what no
/// instrument has, on channels of their own, 0, 1, 2 …, and what is kept with them.
fn rearranged(random: &mut Random, voices: &[Patch]) -> (State, Values) {
    let count = [1, 2, 2, 3, 8][usize::from(random.up_to(4))];
    let mut state = furnished(count, voices);
    for part in state.parts_mut() {
        part.on = random.up_to(4) > 0;
        part.key_filter = KeyFilter::from_step(random.up_to(8) / 3).expect("a filter");
        part.note_shift = NoteShift::new(f64::from(random.up_to(96)) / 2.0 - 24.0).expect("a shift");
        part.lowest_key = Index::new(random.up_to(60)).expect("a key");
        part.highest_key = Index::new(127 - random.up_to(60)).expect("a key");
        part.program = Some(usize::from(random.up_to(40))).filter(|place| place % 3 > 0);
    }
    if random.up_to(3) > 0 {
        let form = PerformanceForm::ALL[usize::from(random.up_to(4))];
        let place = Some(usize::from(random.up_to(40))).filter(|place| place % 2 > 0);
        state.performance = Some(Stored::new(Performed {
            performance: random.performance(form),
            place,
        }));
    }
    state.setup = random.setup().map(Stored::new);
    state.system.receive_block = block_of(f64::from(random.up_to(2)));
    state.system.master_tune = MasterTune::new(f64::from(random.up_to(200)) / 2.0 - 50.0).expect("a tune");
    let values = Values::of(&state);
    (state, values)
}

/// What the parts of values are told of where they differ from those of others, a part of `patches`
/// as another patch's.
fn told(before: &Values, after: &Values, patches: &[usize]) -> Vec<Changed> {
    let mut told = Vec::new();
    for (part, (before, after)) in before.parts.iter().zip(&after.parts).enumerate() {
        if patches.contains(&part) {
            told.push(Changed::Patch { part });
            continue;
        }
        for parameter in PartParameter::all() {
            let [was, value] = [before, after].map(|part| part.value(parameter));
            if let Some(value) = value.filter(|_| value != was) {
                told.push(Changed::Value { part, parameter, value });
            }
        }
    }
    if after.system.master_tune != before.system.master_tune {
        told.push(Changed::MasterTune);
    }
    told
}

/// The values after a change of an instrument's data, by keptone-model's arrangement, and what is
/// told of it; none where the data have no place for it.
fn after(
    values: &Values,
    instrument: Instrument,
    change: impl Fn(&mut Arrangement) -> bool,
) -> Option<(Arrangement, Values, Vec<Changed>)> {
    let kept = values.performance();
    let kept = kept.filter(|kept| kept.performance.form().instrument() == instrument);
    let arrangement = match kept {
        Some(&Performed { performance, place }) => Arrangement::new(performance, place, values.setup),
        None => Arrangement::new(KeptPerformance::initial(instrument.form()), None, values.setup),
    };
    let export = Export::default();
    let (arrangement, difference) = arrangement.change(&values.parts, &values.system, export, change)?;
    let mut after = values.clone();
    let mut patches = Vec::new();
    for (number, part) in after.parts.iter_mut().enumerate() {
        if let Some(place) = difference.lay(number, part)
            && let Some(patch) = values.memory.voices().get(place)
        {
            part.patch.set_from(patch);
            part.program = Some(place);
            patches.push(number);
        }
    }
    difference.lay_system(&mut after.system);
    let told = told(values, &after, &patches);
    Some((arrangement, after, told))
}

#[test]
fn a_change_of_one_parameter_is_one_of_what_the_parts_give_back() {
    let mut random = Random(0x6368_616e);
    let voices = voices(30);
    let (mut patches, mut numbers, mut nothing) = (0, 0, 0);
    let draws = if cfg!(debug_assertions) { 6 } else { 60 };
    for _ in 0..draws {
        for (instrument, item, change) in changes(&mut random) {
            let (state, values) = rearranged(&mut random, &voices);
            // Of a side's, that of the part that takes it; every other whatever channel it names.
            let channel = random.up_to(3);
            let part = values.first(channel);
            let item = match (item, change) {
                (Item::Performance(_), Change::Performance(step)) if step.parameter().is_of_a_side() => {
                    let arrangement = values.arrangement(Instrument::Dx1);
                    let side = part.and_then(|part| arrangement.side(part, values.parts.len()));
                    let parameter = side.and_then(|side| step.parameter().of(side));
                    parameter.map(|parameter| Item::Performance(parameter.number()))
                }
                _ => Some(item),
            };
            let message = syx::write_change(Channel::new(channel).expect("a channel"), change);
            let step = message[message.len() - 2]
                | if matches!(change, Change::Tx802Performance(step) if step.parameter().is_wide()) {
                    message[message.len() - 3] << 7
                } else {
                    0
                };
            let expected = item.and_then(|item| {
                after(&values, instrument, |arrangement| match item {
                    Item::Performance(number) => arrangement.performance_mut().put(number, step),
                    Item::Setup(byte) => arrangement.setup_mut().is_some_and(|setup| setup.put(byte, step)),
                })
            });
            let mut taken = values.clone();
            let changed = take(&mut taken, &message);
            let label = format!("{change:?} on {channel}");
            let Some((arrangement, mut expected, mut told)) = expected else {
                assert_eq!((changed, taken), (vec![], values), "{label}");
                nothing += 1;
                continue;
            };
            patches += told.iter().filter(|told| matches!(told, Changed::Patch { .. })).count();
            numbers += told.iter().filter(|told| matches!(told, Changed::Value { .. })).count();
            told.push(Changed::Kept);
            assert_eq!(changed, told, "{label}");
            assert_eq!(named(&taken, &state), with_names(&expected, &state), "{label}");
            // What it is of is kept from then on, and the other of the two as it was.
            let kept = Performed {
                performance: *arrangement.performance(),
                place: arrangement.place(),
            };
            match item.expect("a place") {
                Item::Performance(_) => {
                    assert_eq!(
                        (taken.performance(), taken.setup),
                        (Some(&kept), values.setup),
                        "{label}"
                    );
                }
                Item::Setup(byte) => {
                    assert_eq!(taken.performance(), values.performance(), "{label}");
                    assert_eq!(taken.setup.as_ref(), arrangement.setup(), "{label}");
                    // The protect comes by its change alone.
                    if byte == 19 {
                        expected.system.memory_protect = step & 1 == 1;
                    }
                }
            }
            assert_eq!(taken.system, expected.system, "{label}");
        }
    }
    assert!(
        patches > 0 && numbers > 100 && nothing > 10,
        "{patches} {numbers} {nothing}"
    );
}

/// The parts of values that hold the patches of others, with these patches' names.
fn with_names(values: &Values, state: &State) -> Vec<Part> {
    let mut parts = values.parts.clone();
    for (at, part) in parts.iter_mut().enumerate() {
        let was = &state.parts()[at];
        let of = part.program.filter(|_| part.program != was.program);
        part.patch.voice.name = match of.and_then(|place| state.memory.get(place)) {
            Some(stored) => stored.value().voice.name.clone(),
            None => was.patch.voice.name.clone(),
        };
    }
    parts
}

#[test]
fn a_system_set_up_that_comes_is_a_change_of_all_of_it() {
    let mut random = Random(0x7365_7475);
    let voices = voices(5);
    let mut tuned = 0;
    for _ in 0..200 {
        let (state, values) = rearranged(&mut random, &voices);
        let setup = std::iter::repeat_with(|| random.setup())
            .flatten()
            .next()
            .expect("a set-up");
        let message = setup_dump(random.up_to(15), &setup);
        let (_, expected, mut told) = after(&values, setup.form().instrument(), |arrangement| {
            arrangement.replace_setup(setup)
        })
        .expect("a change");
        let mut taken = values.clone();
        // A protected one takes none.
        taken.system.memory_protect = true;
        let protected = taken.clone();
        assert_eq!(take(&mut taken, &message), []);
        assert_eq!(taken, protected);
        taken.system.memory_protect = false;
        tuned += u32::from(told.contains(&Changed::MasterTune));
        told.push(Changed::Kept);
        assert_eq!(take(&mut taken, &message), told, "{:?}", setup.form());
        assert_eq!(named(&taken, &state), with_names(&expected, &state));
        // It protects nothing by itself.
        assert_eq!(taken.system, expected.system);
        assert_eq!((taken.performance(), taken.setup), (values.performance(), Some(setup)));
    }
    assert!(tuned > 100, "{tuned}");
}

#[test]
fn a_change_leaves_what_it_does_not_name_as_it_is() {
    let channel = |number| Channel::new(number).expect("a channel");
    let voices = voices(4);
    let mut state = furnished(2, &voices);
    // What the DX7II has no step for, and what it has no name for.
    state.parts_mut()[0].note_shift = NoteShift::new(0.25).expect("a shift");
    state.parts_mut()[1].note_limit = NoteLimit::new(5);
    let mut values = Values::of(&state);
    // Two parts on channels of their own are a split of the DX7II's; one point for both comes with
    // the dual mode, in which both receive the first's channel.
    let of = |number, step| {
        let parameter = dx7ii::PerformanceParameter::new(number).expect("a parameter");
        let step = Dx7iiPerformanceStep::new(parameter, step).expect("a step");
        syx::write_change(channel(11), Change::Dx7iiPerformance(step))
    };
    let named = |name: &str| PartParameter::of_name(name).expect("a parameter");
    let value = |part, name: &str, value| Changed::Value {
        part,
        parameter: named(name),
        value,
    };
    assert_eq!(
        take(&mut values, &of(0, 1)),
        [value(1, "part.channel", 0.0), Changed::Kept]
    );
    assert_eq!(
        take(&mut values, &of(0, 2)),
        [
            value(0, "part.highest_key", 60.0),
            value(1, "part.lowest_key", 61.0),
            Changed::Kept
        ]
    );
    assert_eq!(
        take(&mut values, &of(7, 71)),
        [
            value(0, "part.highest_key", 71.0),
            value(1, "part.lowest_key", 72.0),
            Changed::Kept
        ]
    );
    // The voice of A, which the memory holds, and one of B that it does not.
    assert_eq!(
        take(&mut values, &of(1, 3)),
        [Changed::Patch { part: 0 }, Changed::Kept]
    );
    let before = values.performed();
    assert_eq!(take(&mut values, &of(2, 100)), [Changed::Kept]);
    assert_ne!(values.performed(), before);
    // Its name, which no part has.
    assert_eq!(take(&mut values, &of(31, b'K')), [Changed::Kept]);
    let kept = values.performance().expect("a performance").performance;
    let (FamilyPerformance::Dx7ii(read), form) = (kept.read(), kept.form()) else {
        panic!("a performance of the DX7II's");
    };
    assert_eq!((form, read.name.bytes()[0]), (PerformanceForm::Dx7ii, b'K'));
    assert_eq!(
        (read.voice_a.get(), read.voice_b.get(), read.split_point.get()),
        (3, 100, 71)
    );
    let [a, b] = [0, 1].map(|part| &values.parts[part]);
    assert_eq!((a.note_shift.get(), a.program, b.program), (0.25, Some(3), None));
    assert_eq!(b.note_limit, NoteLimit::new(5));
    assert!(values.setup.is_none(), "no instrument has sent one");
    // The TX7's note limits, of the part that receives the channel.
    let limit = |on, number, key| {
        let step = TxStep::new(TxFunctionParameter::new(number).expect("a parameter"), key).expect("a step");
        syx::write_change(channel(on), Change::Tx(step))
    };
    let mut values = Values::of(&state);
    assert_eq!(take(&mut values, &limit(1, 5, 30)), [value(1, "part.lowest_key", 30.0)]);
    assert_eq!(
        take(&mut values, &limit(0, 6, 99)),
        [value(0, "part.highest_key", 99.0)]
    );
    assert_eq!(take(&mut values, &limit(0, 6, 99)), []);
    assert_eq!(take(&mut values, &limit(9, 6, 5)), []);
    for number in [0, 1, 2, 3, 4, 7, 11] {
        assert_eq!(take(&mut values, &limit(0, number, 0)), [], "{number}");
    }
    assert_eq!(values.performance(), None);
}

/// A key's start on a channel.
fn on(channel: u8, key: u8) -> Message<'static> {
    Message::NoteOn {
        channel,
        key: Key::new(key).expect("a key"),
        velocity: 100.0,
        id: None,
        tuning: 0.0,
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
    set: Vec<(u32, String, f64)>,
    renewed: Vec<(u32, usize)>,
    messages: Vec<Vec<u8>>,
}

impl Output for Sent {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, sample: u32, parameter: Parameter, value: f64) {
        self.set.push((sample, parameter.name(), value));
    }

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
fn the_sensitivities_of_a_performance_are_taken_in_proportion() {
    let mut performance = KeptPerformance::initial(PerformanceForm::Dx1);
    let range = PartParameter::of_name("function.modulation_wheel.range").expect("a parameter");
    // The side A's modulation wheel's, 7 of 15 (MATH §7.4): 99/15 a step.
    assert!(performance.put(9, 7));
    let mut state = furnished(1, &voices(1));
    state.performances = vec![Stored::new(performance)];
    state.system.program_select = ProgramSelect::Performance;
    for message in [sysex(&dump(0, &[performance])), program(0, 0)] {
        let plugin = active(&state);
        block(&plugin, &[message]);
        let value = plugin.value(Parameter::Part(0, range)).expect("a value");
        assert!((value - 46.2).abs() < 1e-12, "{value}");
    }
}

/// A channel's controller at a value.
fn controller(channel: u8, number: u8, value: u8) -> Message<'static> {
    Message::Midi {
        group: channel >> 4,
        bytes: [0xb0 | channel & 15, number, value],
    }
}

#[test]
fn a_program_has_the_name_of_what_it_selects() {
    let mut random = Random(0x6e61_6d65);
    let forms = [
        PerformanceForm::Dx1,
        PerformanceForm::Dx1Packed,
        PerformanceForm::Dx7ii,
        PerformanceForm::Tx802,
        PerformanceForm::Tx802Packed,
    ];
    // Some of the voices with spaces after their names, as a dump gives short ones.
    let title = |place: usize| format!("音色 {place}, a longer name");
    let mut held = voices(150);
    for (place, patch) in held.iter_mut().enumerate().filter(|(place, _)| place % 3 == 0) {
        patch.voice.name = Name::new(format!("{}  ", title(place)));
    }
    let mut state = furnished(2, &held);
    let performances: Vec<KeptPerformance> = (0..40).map(|n| random.performance(forms[n % forms.len()])).collect();
    // A name's codes, without the spaces after it.
    let names: Vec<String> = performances
        .iter()
        .map(|performance| {
            let codes = match performance.read() {
                FamilyPerformance::Dx1(performance) => performance.name.bytes().to_vec(),
                FamilyPerformance::Dx7ii(performance) => performance.name.bytes().to_vec(),
                FamilyPerformance::Tx802(performance) => performance.name.bytes().to_vec(),
            };
            let name: String = codes.into_iter().map(char::from).collect();
            name.trim_end().to_owned()
        })
        .collect();
    state.performances = performances.into_iter().map(Stored::new).collect();
    let voice = |place: usize| Some(title(place));
    let performance = |place: usize| names.get(place).cloned();
    for (selects, changes, own) in [
        (ProgramSelect::Voice, true, None),
        (ProgramSelect::Performance, true, None),
        (ProgramSelect::Performance, true, Some(5)),
        (ProgramSelect::Voice, false, None),
    ] {
        (state.system.program_select, state.system.program_change) = (selects, changes);
        state.system.performance_channel = own;
        let plugin = active(&state);
        // In the first bank, in the second one, and beyond what the memories hold.
        for channel in [0, 5, 15, 200] {
            for bank in [0_u8, 1, 9, 0] {
                block(&plugin, &[controller(channel, 32, bank)]);
                for program in [0_u8, 21, 39, 40, 127] {
                    let place = usize::from(bank) * 128 + usize::from(program);
                    let expected = if !changes {
                        None
                    } else if selects == ProgramSelect::Performance && own.is_none_or(|own| own == channel) {
                        performance(place)
                    } else {
                        voice(place).filter(|_| place < 150)
                    };
                    let name = plugin.program_name(channel, program);
                    assert_eq!(name, expected, "{program} in {bank} of {channel}");
                }
            }
        }
        // Another channel keeps its own bank.
        block(&plugin, &[controller(3, 32, 1)]);
        assert_eq!(plugin.program_name(4, 7), plugin.program_name(6, 7));
    }
}

#[test]
fn the_host_is_to_ask_for_the_programs_where_their_names_may_be_others() {
    let (dump, read) = bank(0);
    let state = furnished(2, &voices(40));
    let plugin = active(&state);
    let asks = |messages: &[Message<'_>]| {
        block(&plugin, messages);
        plugin.attend().expect("a word").asks
    };
    // Voices that come to the memory, and a bank, by either of its bytes or with a program.
    let name = |place: usize| Some(read[place].name.as_str().to_owned());
    assert_eq!(asks(&[sysex(&dump)]), [Ask::Values, Ask::Changed, Ask::Programs]);
    assert_eq!(plugin.program_name(0, 7), name(7));
    assert_eq!(asks(&[controller(2, 32, 1)]), [Ask::Programs]);
    assert_eq!(asks(&[controller(2, 32, 1)]), []);
    assert_eq!(asks(&[controller(2, 0, 1), controller(2, 32, 1)]), [Ask::Programs]);
    assert_eq!((plugin.program_name(2, 7), plugin.program_name(3, 7)), (None, name(7)));
    // A program of the memory, which gives a part a patch, leaves the names as they are.
    assert_eq!(asks(&[program(0, 3)]), [Ask::Values, Ask::Changed]);
    // What puts every channel back in the first bank.
    plugin.reset().expect("an active plugin");
    assert_eq!(asks(&[]), [Ask::Programs]);
    assert_eq!(plugin.program_name(2, 7), name(7));
    plugin.reset().expect("an active plugin");
    assert_eq!(asks(&[]), []);
    assert_eq!(asks(&[controller(2, 32, 1)]), [Ask::Programs]);
    plugin.deactivate().expect("no one else calls it");
    assert_eq!(plugin.attend().expect("a word").asks, [Ask::Programs]);
    assert_eq!(plugin.program_name(2, 7), name(7));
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
    assert_eq!(
        plugin.attend().expect("a word").asks,
        [Ask::Values, Ask::Changed, Ask::Programs]
    );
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
fn what_changes_make_is_told_to_the_host_and_saved() {
    let channel = Channel::new(7).expect("a channel");
    let of = |number, step| {
        let parameter = dx7ii::PerformanceParameter::new(number).expect("a parameter");
        let step = Dx7iiPerformanceStep::new(parameter, step).expect("a step");
        syx::write_change(channel, Change::Dx7iiPerformance(step))
    };
    let mut state = furnished(2, &voices(3));
    let plugin = active(&state);
    // Both on one channel, then side by side, then voice B's another, which the memory lacks.
    let sent = block(
        &plugin,
        &[sysex(&of(0, 1)), sysex(&of(0, 2)), sysex(&of(1, 2)), sysex(&of(2, 77))],
    );
    let told = |sample, part: usize, name: &str, value| {
        let parameter = PartParameter::of_name(name).expect("a parameter");
        let part = u16::try_from(part).expect("a part");
        (sample, Parameter::Part(part, parameter).name(), value)
    };
    assert_eq!(
        sent.set,
        [
            told(0, 1, "part.channel", 0.0),
            told(1, 0, "part.highest_key", 60.0),
            told(1, 1, "part.lowest_key", 61.0),
        ]
    );
    assert_eq!(sent.renewed, [(2, 0)]);
    let attention = plugin.attend().expect("a word");
    assert_eq!(attention.asks, [Ask::Values, Ask::Changed]);
    let lacks = "a performance has voice 78 for part 2, which keeps its own, as the memory holds none there";
    assert_eq!(attention.reports, [lacks]);
    let [a, b] = state.parts_mut() else {
        panic!("two parts");
    };
    (a.highest_key, b.lowest_key) = (Index::new(60).expect("a key"), Index::new(61).expect("a key"));
    b.channel = Index::default();
    let patch = state.memory[2].value().clone();
    assert!(state.set_patch(0, patch));
    state.parts_mut()[0].program = Some(2);
    let mut performance = KeptPerformance::initial(PerformanceForm::Dx7ii);
    for (number, step) in [(0, 2), (1, 2), (2, 77), (7, 60)] {
        assert!(performance.put(number, step));
    }
    state.performance = Some(Stored::new(Performed {
        performance,
        place: None,
    }));
    assert_eq!(saved(&plugin), state);
    // A set-up of a TX802's, whose master tune is a parameter of the host's.
    let mut setup = KeptSetup::initial(SetupForm::Tx802);
    for (byte, step) in [(0, 17), (2, 1), (3, 0), (6, 1), (11, 80)] {
        assert!(setup.put(byte, step));
    }
    let sent = block(&plugin, &[sysex(&setup_dump(0, &setup))]);
    let filter = |part| told(0, part, "part.key_filter", 1.0);
    assert_eq!(
        sent.set,
        [filter(0), filter(1), (0, Parameter::MasterTune.name(), 18.75)]
    );
    for part in state.parts_mut() {
        part.key_filter = KeyFilter::Odd;
    }
    state.system.master_tune = MasterTune::new(18.75).expect("a tune");
    state.system.receive_block = Block::SECOND;
    state.system.program_change = false;
    state.system.program_select = ProgramSelect::Performance;
    state.setup = Some(Stored::new(setup));
    assert_eq!(saved(&plugin), state);
    assert_eq!(plugin.attend().expect("a word").reports, Vec::<String>::new());
    // What sounds nothing is told all the same, as it is to be saved.
    block(&plugin, &[sysex(&of(32, b'e'))]);
    assert_eq!(plugin.attend().expect("a word").asks, [Ask::Values, Ask::Changed]);
    plugin.deactivate().expect("no one else calls it");
    assert_ne!(saved(&plugin), state);
}

#[test]
fn a_change_of_every_part_is_told_of_each() {
    // More parts than one of them has parameters.
    let mut state = State::new();
    assert!(state.set_setting(number("part.count"), Value::Integer(250)));
    assert!(state.set_setting(number("voice.count"), Value::Integer(1)));
    let plugin = active(&state);
    let mut setup = KeptSetup::initial(SetupForm::Dx7ii);
    assert!(setup.put(9, 2));
    let sent = block(&plugin, &[sysex(&setup_dump(0, &setup))]);
    assert_eq!(sent.set.len(), 250);
    let filters = saved(&plugin)
        .parts()
        .iter()
        .filter(|part| part.key_filter == KeyFilter::Even)
        .count();
    assert_eq!(filters, 250);
}

#[test]
fn what_the_parts_give_back_is_written_as_the_settings_say() {
    let parameter = dx7ii::PerformanceParameter::new(31).expect("a parameter");
    let step = Dx7iiPerformanceStep::new(parameter, b'x').expect("a step");
    let message = syx::write_change(Channel::new(0).expect("a channel"), Change::Dx7iiPerformance(step));
    // How far the two shift, between two steps and beyond the DX7II's 48.
    for (beyond, shifts) in [(0, [26, 90]), (1, [26, 48])] {
        let mut state = furnished(2, &voices(1));
        for (part, shift) in state.parts_mut().iter_mut().zip([1.75, 66.0]) {
            part.note_shift = NoteShift::new(shift).expect("a shift");
        }
        assert!(state.set_setting(number("syx.export_out_of_range"), Value::Choice(beyond)));
        let plugin = active(&state);
        block(&plugin, &[sysex(&message)]);
        let after = saved(&plugin);
        let kept = after.performance.as_ref().expect("a performance").value().performance;
        assert_eq!(kept.data()[13..15], shifts, "{beyond}");
        // The parts have what they had.
        let had = after.parts().iter().map(|part| part.note_shift.get());
        assert!(had.eq([1.75, 66.0]));
    }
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

/// The request of an instrument's, for the performance that it plays, for its system set-up or for its
/// memory of performances, on a channel.
fn request(of: Asks, channel: u8) -> Vec<u8> {
    let named = |format| Requested::Universal {
        classification: UniversalName::new(*b"LM  ").expect("a name"),
        format: UniversalName::new(format).expect("a name"),
    };
    let requested = match of {
        Asks::Performance(Instrument::Dx1) => Requested::Performance,
        Asks::Memory(Instrument::Dx1) => Requested::Performances,
        Asks::Performance(Instrument::Dx7ii) => named(*b"8973PE"),
        Asks::Memory(Instrument::Dx7ii) => named(*b"8973PM"),
        Asks::Setup(SetupForm::Dx7ii | SetupForm::Dx7s) => named(*b"8973S "),
        Asks::Performance(Instrument::Tx802) => named(*b"8952PE"),
        Asks::Memory(Instrument::Tx802) => named(*b"8952PM"),
        Asks::Setup(SetupForm::Tx802) => named(*b"8952S "),
    };
    syx::write_request(Channel::new(channel).expect("a channel"), requested)
}

/// What a request asks for.
#[derive(Debug, Clone, Copy)]
enum Asks {
    Performance(Instrument),
    Setup(SetupForm),
    Memory(Instrument),
}

/// The dumps with which a plugin answers a request, on the channel that it names, and what it reports of
/// them.
fn answered(plugin: &Plugin, of: Asks, channel: u8) -> (Vec<Vec<u8>>, Vec<String>) {
    block(plugin, &[sysex(&request(of, channel))]);
    let reports = plugin.attend().expect("a word").reports;
    (block(plugin, &[]).messages, reports)
}

#[test]
fn what_nothing_has_changed_is_sent_as_it_came() {
    let mut random = Random(0x7265_7175);
    let voices = voices(256);
    for _ in 0..if cfg!(debug_assertions) { 3 } else { 30 } {
        // Of any data, with parts enough for the TX802's eight.
        let plugin = active(&furnished(9, &voices));
        for form in SINGLE {
            let performance = random.performance(form);
            block(&plugin, &[sysex(&dump(4, &[performance]))]);
            plugin.attend().expect("a word");
            let sent = answered(&plugin, Asks::Performance(form.instrument()), 11);
            assert_eq!(sent, (vec![dump(11, &[performance])], vec![]), "{form:?}");
        }
        for form in SetupForm::ALL {
            let setup = std::iter::repeat_with(|| random.setup())
                .flatten()
                .find(|setup| setup.form() == form)
                .expect("a set-up of the form");
            block(&plugin, &[sysex(&setup_dump(4, &setup))]);
            plugin.attend().expect("a word");
            let (sent, _) = answered(&plugin, Asks::Setup(form), 12);
            assert_eq!(sent, [setup_dump(12, &setup)], "{form:?}");
        }
        for instrument in [Instrument::Dx1, Instrument::Dx7ii, Instrument::Tx802] {
            let (form, count) = instrument.memory();
            let all: Vec<KeptPerformance> = (0..count).map(|_| random.performance(form)).collect();
            block(&plugin, &[sysex(&dump(4, &all))]);
            plugin.attend().expect("a word");
            let sent = answered(&plugin, Asks::Memory(instrument), 0);
            assert_eq!(sent, (vec![dump(0, &all)], vec![]), "{instrument:?}");
        }
    }
}

#[test]
fn what_an_instrument_can_say_of_the_parts_comes_back_whole() {
    let mut random = Random(0x616e_7377);
    let state = furnished(8, &voices(256));
    let plugin = active(&state);
    for draw in 0..if cfg!(debug_assertions) { 24 } else { 300 } {
        let form = SINGLE[draw % SINGLE.len()];
        let instrument = form.instrument();
        // A performance and a set-up of the instrument's, and changes of them.
        let setup = random.setup().filter(|setup| setup.form().instrument() == instrument);
        let mut messages: Vec<Vec<u8>> = setup.iter().map(|setup| setup_dump(0, setup)).collect();
        messages.push(dump(0, &[random.performance(form)]));
        let changes = changes(&mut random);
        let of: Vec<_> = changes.iter().filter(|(of, ..)| *of == instrument).collect();
        for _ in 0..random.up_to(8) {
            let (.., change) = of[usize::from(random.up_to(200)) % of.len()];
            messages.push(syx::write_change(Channel::new(1).expect("a channel"), *change));
        }
        let messages: Vec<Message<'_>> = messages.iter().map(|message| sysex(message)).collect();
        block(&plugin, &messages);
        plugin.attend().expect("a word");
        // And what the host has changed since, which the data that are kept do not say.
        let mut given = saved(&plugin);
        for part in given.parts_mut().iter_mut().filter(|part| part.on) {
            part.note_shift = NoteShift::new(f64::from(random.up_to(48)) - 24.0).expect("a shift");
        }
        given.system.master_tune = MasterTune::of_step(random.up_to(127));
        let latest = active(&given);
        // The set-up first, by which the performance is read.
        let mut others = Values::of(&state);
        let setup = (instrument != Instrument::Dx1).then_some(match instrument {
            Instrument::Tx802 => SetupForm::Tx802,
            Instrument::Dx1 | Instrument::Dx7ii => SetupForm::Dx7ii,
        });
        for of in setup
            .map(Asks::Setup)
            .into_iter()
            .chain([Asks::Performance(instrument)])
        {
            let (sent, reports) = answered(&latest, of, 5);
            assert_eq!(reports, Vec::<String>::new(), "{of:?}");
            assert_ne!(take(&mut others, &sent[0]), []);
        }
        if setup.is_some() {
            assert_eq!(given.system.master_tune, others.system.master_tune, "{form:?}");
        }
        for (part, (given, other)) in given.parts().iter().zip(&others.parts).enumerate() {
            assert_eq!(given.on, other.on, "{form:?}, part {part}");
            if given.on {
                assert_eq!(given.program, other.program, "{form:?}, part {part}");
                // The DX1's have the function data too.
                let of = |parameter: &PartParameter| match parameter.area() {
                    Area::Part => true,
                    Area::Function => instrument == Instrument::Dx1,
                    _ => false,
                };
                for parameter in PartParameter::all().filter(of) {
                    let [given, other] = [given, other].map(|part| part.value(parameter));
                    assert_eq!(given, other, "{form:?}, part {part}: {parameter:?}");
                }
            }
        }
    }
}

#[test]
fn what_never_came_is_answered_with_the_instrument_s_initial_data() {
    let state = furnished(8, &voices(64));
    for (form, setup) in SINGLE
        .into_iter()
        .zip([None, Some(SetupForm::Dx7ii), Some(SetupForm::Tx802)])
    {
        // The parts and Keptone's own set-up as these data give them, but without the data.
        let performance = KeptPerformance::initial(form);
        let setup = setup.map(KeptSetup::initial);
        let plugin = active(&state);
        let messages: Vec<Vec<u8>> = setup.iter().map(|setup| setup_dump(0, setup)).collect();
        for message in messages.iter().chain([&dump(0, &[performance])]) {
            block(&plugin, &[sysex(message)]);
        }
        plugin.attend().expect("a word");
        let mut given = saved(&plugin);
        assert_eq!(
            (given.performance.take().is_some(), given.setup.take().is_some()),
            (true, setup.is_some())
        );
        let plugin = active(&given);
        let sent = answered(&plugin, Asks::Performance(form.instrument()), 3);
        assert_eq!(sent, (vec![dump(3, &[performance])], vec![]), "{form:?}");
        if let Some(setup) = setup {
            let sent = answered(&plugin, Asks::Setup(setup.form()), 3);
            assert_eq!(sent, (vec![setup_dump(3, &setup)], vec![]), "{form:?}");
        }
    }
}

#[test]
fn what_an_answer_does_not_say_is_reported() {
    let mut state = furnished(3, &voices(3));
    let reported = |state: &State, of| answered(&active(state), of, 0).1;
    // Three parts, each on a channel of its own, from keys of its own on.
    let does_not = |sent: &str, part, what: &str| format!("the {sent} sent does not have part {part} as it is: {what}");
    let third = does_not("performance", 3, "whether it is on");
    let keys = |part| does_not("performance", part, "keys");
    let dx7ii = Asks::Performance(Instrument::Dx7ii);
    assert_eq!(reported(&state, dx7ii), [keys(1), keys(2), third.clone()]);
    for (part, filter) in state.parts_mut().iter_mut().zip([KeyFilter::Odd, KeyFilter::Even]) {
        part.lowest_key = Index::default();
        part.key_filter = filter;
    }
    assert_eq!(reported(&state, dx7ii), std::slice::from_ref(&third));
    // Its set-up has the channels, with one switch for both of its voices, which the initial one has on.
    state.parts_mut()[1].omni = true;
    assert_eq!(reported(&state, dx7ii), std::slice::from_ref(&third));
    let of = |part, what| does_not("system set-up", part, what);
    assert_eq!(
        reported(&state, Asks::Setup(SetupForm::Dx7ii)),
        [of(1, "channel, key filter"), of(2, "key filter")]
    );
    state.parts_mut()[1].omni = false;
    let dx1 = Asks::Performance(Instrument::Dx1);
    let filter = |part| does_not("performance", part, "key filter");
    assert_eq!(reported(&state, dx1), [filter(1), filter(2), third.clone()]);
    state.system.receive_block = block_of(2.0);
    state.system.performance_channel = Some(16);
    state.system.program_select = ProgramSelect::Performance;
    let filter = |part| does_not("system set-up", part, "key filter");
    let own = |what: &str| format!("the system set-up sent does not have Keptone's own as it is: {what}");
    let of = Asks::Setup(SetupForm::Dx7ii);
    assert_eq!(
        reported(&state, of),
        [filter(1), filter(2), own("block of voices that receives")]
    );
    let of = Asks::Setup(SetupForm::Tx802);
    let two = "block of voices that receives, channel that selects performances";
    assert_eq!(
        reported(&state, of),
        [own(two)],
        "the one instrument's filter is the set-up's"
    );
    // The memory's: of another instrument, or none; and what one form has and the other has not.
    let of = Asks::Memory(Instrument::Dx7ii);
    let none = |count| {
        format!(
            "{count} places of the dump sent have an initial performance, as the memory holds none of the instrument there"
        )
    };
    assert_eq!(reported(&state, of), [none(32)]);
    let mut random = Random(0x6c61_636b);
    state.performances = [PerformanceForm::Dx7ii, PerformanceForm::Dx1, PerformanceForm::Tx802]
        .map(|form| Stored::new(random.performance(form)))
        .into();
    assert_eq!(reported(&state, of), [none(31)]);
    let cut = "1 performances of the dump sent have no place for something of those that are kept".to_owned();
    assert_eq!(reported(&state, Asks::Memory(Instrument::Dx1)), [none(63), cut.clone()]);
    let (sent, reports) = answered(&active(&state), Asks::Memory(Instrument::Tx802), 0);
    assert_eq!(reports, [none(63), cut]);
    let initial = KeptPerformance::initial(PerformanceForm::Tx802Packed);
    let held = KeptDump::of(&sent[0], Options::default()).expect("a dump");
    for place in (0..64).filter(|&place| place != 2) {
        assert_eq!(held.performance(place), Some(initial), "{place}");
    }
    let (packed, _) = state.performances[2]
        .value()
        .to_form(PerformanceForm::Tx802Packed, Export::default())
        .expect("a form of the instrument's");
    assert_eq!(held.performance(2), Some(packed));
    // One that came from a memory, where the dump of one has no place for all that it says.
    let performance = random.performance(PerformanceForm::Dx1Packed);
    let (_, whole) = performance
        .to_form(PerformanceForm::Dx1, Export::default())
        .expect("a form of the instrument's");
    assert!(!whole);
    let parts = performed(&state, performance, None);
    state.parts_mut().clone_from_slice(&parts);
    state.performance = Some(Stored::new(Performed {
        performance,
        place: None,
    }));
    assert_eq!(
        reported(&state, dx1),
        ["the performance sent has no place for something of the one that is kept"]
    );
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
    let setup = setup_dump(0, &KeptSetup::initial(SetupForm::Dx7s));
    for message in [&voices, &performances, &setup] {
        let protected = "a dump that came was not taken: the memories and the system set-up are protected";
        assert_eq!(reports(&state, message), [protected]);
    }
    for message in [&single, &voice] {
        assert_eq!(reports(&state, message), Vec::<String>::new());
    }
}
