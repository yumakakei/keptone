// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a system-exclusive message does to the values (docs/DESIGN.md §11.2): whom it reaches,
//! what a voice keeps of what came before it, the memory of voices and its programs, every
//! parameter that a change names, and what changes nothing.

use std::path::Path;

use keptone_host::sysex::{Changed, Rules, Sysex};
use keptone_host::values::{BANK, Memory, Naming, Selected, Values};
use keptone_model::dx7ii::{Index, ScalingParameter};
use keptone_model::function::FunctionParameter;
use keptone_model::id::PartParameter;
use keptone_model::part::Part;
use keptone_model::patch::Patch;
use keptone_model::performance::{DxPerformanceParameter, SensitivityScale};
use keptone_model::settings::{self, Value};
use keptone_model::state::{Place, State};
use keptone_model::supplement::SupplementParameter;
use keptone_model::system::MasterTune;
use keptone_model::syx::{
    self, Change, Channel, Content, Export, FunctionStep, KeptDump, Options, OutOfRange, ParameterChange,
    PerformanceStep, ScalingStep, SupplementStep, VoiceStep,
};
use keptone_model::voice::{Name, Parameter, Rounding, Voice};

/// The first dump of a seed of the fuzz target of the messages, of the content that `of` finds.
fn seed<T>(name: &str, of: impl Fn(Content) -> Option<T>) -> T {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/seeds/syx")
        .join(name);
    let bytes = std::fs::read(path).expect("a seed");
    syx::read(&bytes, Options::default())
        .find_map(|message| match message.result {
            Ok(syx::Sysex::Dump(dump)) => of(dump.content),
            _ => None,
        })
        .expect("a dump")
}

/// How the sensitivities of a performance's are taken here.
const LINEAR: SensitivityScale = SensitivityScale::Linear;

/// A channel.
fn channel(number: u8) -> Channel {
    Channel::new(number).expect("a channel")
}

/// So many parts, every one on and receiving every channel, each patch with a name of its own.
fn values(parts: usize) -> Values {
    let mut state = State::new();
    let count = settings::number_of("part.count").expect("a setting");
    let parts = u64::try_from(parts).expect("a few");
    assert!(state.set_setting(count, Value::Integer(parts)));
    for part in state.parts_mut() {
        *part = Part::initial(true);
    }
    Values::of(&state)
}

/// What a part's patch is called, where each place's was named after it.
fn called(naming: &Naming) -> String {
    let given = |place| match place {
        Place::Part(part) => Name::new(format!("the patch of part {part}")),
        Place::Memory(place) => Name::new(format!("voice {place}")),
    };
    let was = naming.from().map(given);
    naming.name(|_| was.as_ref()).as_str().to_owned()
}

/// What a message of the first group changes.
fn take(sysex: &mut Sysex, values: &mut Values, message: &[u8]) -> Vec<Changed> {
    let mut all = Vec::new();
    sysex.take(0, message, values, &mut |changed| all.push(changed));
    all
}

/// The dumps that a patch takes, for a part and for the memory: a voice, a supplement and a
/// fractional scaling, and 32 of each, with what they hold.
struct Dumps {
    voice: Vec<u8>,
    supplement: Vec<u8>,
    scaling: Vec<u8>,
    voices: Vec<u8>,
    supplements: Vec<u8>,
    scalings: Vec<u8>,
    /// What the first three hold together.
    patch: Patch,
    /// What the last three do.
    patches: Vec<Patch>,
}

fn dumps(on: u8) -> Dumps {
    let (export, on) = (Export::default(), channel(on));
    let voices = seed("bank.syx", |content| match content {
        Content::Bank(voices) => Some(voices),
        _ => None,
    });
    let supplements = seed("supplements.syx", |content| match content {
        Content::Supplements(supplements) => Some(supplements),
        _ => None,
    });
    let one = seed("keys.syx", |content| match content {
        Content::FractionalScaling(scaling) => Some(scaling),
        _ => None,
    });
    // 32 that differ in a level.
    let scalings: Vec<_> = (0..32)
        .map(|place| {
            let mut scaling = (*one).clone();
            scaling.set_step(ScalingParameter::new(7).expect("a parameter"), place);
            scaling
        })
        .collect();
    let patches = voices.iter().zip(supplements.iter()).zip(&scalings);
    let patches: Vec<Patch> = patches
        .map(|((voice, supplement), scaling)| Patch {
            voice: voice.clone(),
            supplement: Some(supplement.clone()),
            fractional_scaling: Some(scaling.clone()),
        })
        .collect();
    Dumps {
        voice: syx::write_voice(&voices[3], on, export).0,
        supplement: syx::write_supplement(&supplements[3], on, export).0,
        scaling: syx::write_fractional_scaling(&scalings[3], on, export).0,
        voices: syx::write_bank(&voices, on, export).0,
        supplements: syx::write_supplements(&supplements, on, export).0,
        scalings: syx::write_fractional_scalings(&scalings, on, export).0,
        patch: patches[3].clone(),
        patches,
    }
}

/// Whether two patches are alike but for their voices' names.
fn alike(patch: &Patch, other: &Patch) -> bool {
    let mut named = patch.clone();
    named.voice.name = other.voice.name.clone();
    named == *other
}

/// A patch of a voice alone, or with what else is given of another's.
fn with(patch: &Patch, supplement: bool, scaling: bool) -> Patch {
    Patch {
        voice: patch.voice.clone(),
        supplement: patch.supplement.clone().filter(|_| supplement),
        fractional_scaling: patch.fractional_scaling.clone().filter(|_| scaling),
    }
}

#[test]
fn a_message_reaches_the_first_part_that_receives_its_channel() {
    let mut values = values(4);
    let on = |values: &mut Values, part: usize, group: u8, of: u8| {
        let part = &mut values.parts[part];
        (part.omni, part.group, part.channel) = (
            false,
            Index::new(group).expect("a group"),
            Index::new(of).expect("a channel"),
        );
    };
    values.parts[0].on = false;
    on(&mut values, 1, 0, 3);
    on(&mut values, 3, 1, 5);
    let mut sysex = Sysex::new(4, Rules::default());
    let mut reached = |values: &mut Values, group: u8, of: u8| {
        let mut parts = Vec::new();
        let before = values.clone();
        sysex.take(group, &dumps(of).voice, values, &mut |changed| match changed {
            Changed::Patch { part } => parts.push(part),
            other => panic!("{other:?}"),
        });
        for (part, (now, before)) in values.parts.iter().zip(&before.parts).enumerate() {
            assert_eq!(now != before, parts.contains(&part), "{part}");
        }
        values.clone_from(&before);
        parts
    };
    assert_eq!(reached(&mut values, 0, 3), [1]);
    assert_eq!(reached(&mut values, 0, 5), [2]);
    assert_eq!(reached(&mut values, 1, 5), [2]);
    values.parts[2].on = false;
    assert_eq!(reached(&mut values, 1, 5), [3]);
    assert_eq!(reached(&mut values, 0, 5), []);
    assert_eq!(reached(&mut values, 1, 3), []);
}

#[test]
fn what_is_for_the_whole_of_keptone_is_taken_on_every_channel() {
    // Of two parts, one that receives a channel of its own, and none that is on.
    let mut own = values(2);
    own.parts[1].on = false;
    let part = &mut own.parts[0];
    (part.omni, part.channel) = (false, Index::new(3).expect("a channel"));
    let mut off = own.clone();
    off.parts[0].on = false;
    let function = FunctionStep::new(FunctionParameter::new(65).expect("a parameter"), 7).expect("a step");
    let tune = PerformanceStep::new(DxPerformanceParameter::MASTER_TUNE, 100).expect("a step");
    for (values, group, of) in [(&own, 0, 0), (&own, 1, 3), (&own, 15, 15), (&off, 0, 3)] {
        let (dumps, mut taken) = (dumps(of), values.clone());
        let mut sysex = Sysex::new(2, Rules::default());
        let mut take = |taken: &mut Values, message: &[u8]| {
            let mut all = Vec::new();
            sysex.take(group, message, taken, &mut |changed| all.push(changed));
            all
        };
        let write = |change| syx::write_change(channel(of), change);
        // What is for a part changes nothing where none takes it.
        let change = write(Change::Function(function));
        for message in [&dumps.scaling, &dumps.supplement, &dumps.voice, &change] {
            assert_eq!(take(&mut taken, message), [], "{group} {of}");
        }
        assert_eq!(taken, *values);
        // The memory of voices takes all that is for it, and the system set-up its tune.
        for message in [&dumps.scalings, &dumps.supplements, &dumps.voices] {
            assert_eq!(take(&mut taken, message), [Changed::Memory], "{group} {of}");
        }
        assert_eq!(taken.memory.voices().len(), BANK);
        for (patch, expected) in taken.memory.voices().iter().zip(&dumps.patches) {
            assert!(alike(patch, expected));
        }
        let changed = take(&mut taken, &write(Change::Performance(tune)));
        assert_eq!(changed, [Changed::MasterTune], "{group} {of}");
        assert_eq!(taken.system.master_tune, MasterTune::of_step(100));
        assert_eq!(taken.parts, values.parts);
    }
}

#[test]
fn a_voice_keeps_what_came_just_before_it() {
    let dumps = dumps(0);
    let change = syx::write_change(
        channel(0),
        Change::Function(FunctionStep::new(FunctionParameter::new(65).expect("a parameter"), 7).expect("a step")),
    );
    let Dumps {
        voice,
        supplement,
        scaling,
        patch,
        ..
    } = &dumps;
    // A character of the voice's name.
    let letter = vec![0xf0, 0x43, 0x10, 0x01, 0x11, b'A', 0xf7];
    let cases: [(&[&Vec<u8>], bool, bool); 9] = [
        (&[voice], false, false),
        (&[supplement, voice], true, false),
        (&[scaling, voice], false, true),
        (&[scaling, supplement, voice], true, true),
        (&[supplement, scaling, voice], true, true),
        // Those of the voice before, and those that something else follows.
        (&[scaling, supplement, voice, voice], false, false),
        (&[supplement, &change, voice], false, false),
        (&[supplement, &letter, voice], false, false),
        // The memory's are not the part's.
        (&[&dumps.supplements, &dumps.scalings, voice], false, false),
    ];
    for (place, (messages, with_supplement, with_scaling)) in cases.into_iter().enumerate() {
        let mut values = values(1);
        // A part that has both already.
        values.parts[0].patch = dumps.patches[9].clone();
        let mut sysex = Sysex::new(1, Rules::default());
        for message in messages {
            take(&mut sysex, &mut values, message);
        }
        let expected = with(patch, with_supplement, with_scaling);
        assert!(alike(&values.parts[0].patch, &expected), "case {place}");
    }
    // Each goes to the part at once, and the text of a voice's name is not touched.
    let mut values = values(1);
    let mut sysex = Sysex::new(1, Rules::default());
    let changed = take(&mut sysex, &mut values, supplement);
    assert_eq!(changed, [Changed::Patch { part: 0 }]);
    let part = &values.parts[0];
    assert_eq!(part.patch.supplement, patch.supplement);
    assert_eq!(part.patch.voice, Voice::init());
    take(&mut sysex, &mut values, scaling);
    assert_eq!(values.parts[0].patch.fractional_scaling, patch.fractional_scaling);
    take(&mut sysex, &mut values, voice);
    assert_eq!(values.parts[0].patch.voice.name, Voice::init().name);
    // What came is forgotten with everything else.
    take(&mut sysex, &mut values, supplement);
    sysex.reset();
    take(&mut sysex, &mut values, voice);
    assert!(alike(&values.parts[0].patch, &with(patch, false, false)));
}

#[test]
fn a_bank_fills_the_memory() {
    let dumps = dumps(0);
    let mut values = values(2);
    let mut sysex = Sysex::new(2, Rules::default());
    assert_eq!(values.program(0, 0, LINEAR), None);
    for message in [&dumps.scalings, &dumps.supplements] {
        assert_eq!(take(&mut sysex, &mut values, message), [Changed::Memory]);
        // No voice yet, to which they belong.
        assert_eq!(values.memory.voices().len(), 0);
    }
    assert_eq!(take(&mut sysex, &mut values, &dumps.voices), [Changed::Memory]);
    assert_eq!(values.memory.voices().len(), BANK);
    for (patch, expected) in values.memory.voices().iter().zip(&dumps.patches) {
        assert!(alike(patch, expected));
    }
    // Supplements that come by themselves are the voices' at once; voices that do have none.
    let mut others = dumps.patches.clone();
    others.rotate_left(1);
    let mut bare = values.clone();
    bare.memory = Memory::new(others[..5].iter().map(|patch| with(patch, false, false)).collect());
    take(&mut sysex, &mut bare, &dumps.supplements);
    assert_eq!(bare.memory.voices().len(), 5);
    for ((patch, other), dumped) in bare.memory.voices().iter().zip(&others).zip(&dumps.patches) {
        assert_eq!((&patch.voice, &patch.supplement), (&other.voice, &dumped.supplement));
    }
    sysex.reset();
    take(&mut sysex, &mut bare, &dumps.voices);
    assert_eq!(bare.memory.voices().len(), BANK);
    assert!(bare.memory.voices().iter().all(|patch| patch.supplement.is_none()));
    // A longer memory keeps what lies beyond the first 32.
    let mut long = values.clone();
    long.memory = Memory::new([&dumps.patches[..], &others].concat());
    take(&mut sysex, &mut long, &dumps.voices);
    assert_eq!(long.memory.voices().len(), 2 * BANK);
    assert_eq!(long.memory.voices()[BANK..], others);
    assert!(alike(
        &long.memory.voices()[31],
        &with(&dumps.patches[31], false, false)
    ));
    // A protected memory takes none.
    let mut protected = values.clone();
    protected.system.memory_protect = true;
    for message in [&dumps.voices, &dumps.supplements, &dumps.scalings] {
        assert_eq!(take(&mut sysex, &mut protected, message), []);
    }
    assert_eq!(protected.memory, values.memory);
}

#[test]
fn a_program_gives_a_part_a_voice_of_the_memory() {
    let dumps = dumps(0);
    let mut values = values(3);
    values.memory = Memory::new(dumps.patches.clone());
    values.parts[0].on = false;
    let (name, function) = (
        values.parts[1].patch.voice.name.clone(),
        values.parts[1].function.clone(),
    );
    assert_eq!(values.program(4, 30, LINEAR), Some(Selected::Voice(1)));
    let part = &values.parts[1];
    assert!(alike(&part.patch, &dumps.patches[30]));
    assert_eq!((&part.patch.voice.name, &part.function), (&name, &function));
    assert_eq!(part.program, Some(30));
    assert_eq!(values.parts[2], Part::initial(true));
    let before = values.clone();
    assert_eq!(values.program(4, BANK, LINEAR), None);
    values.system.program_change = false;
    assert_eq!(values.program(4, 3, LINEAR), None);
    assert_eq!(values.parts, before.parts);
}

/// The names and values of the parameters that a change of a part changes, in order.
fn changes(part: &mut Values, change: Change) -> Vec<(String, f64)> {
    let mut sysex = Sysex::new(1, Rules::default());
    let before = part.parts[0].clone();
    let changed = take(&mut sysex, part, &syx::write_change(channel(0), change));
    let named: Vec<(String, f64)> = changed
        .iter()
        .map(|changed| match *changed {
            Changed::Value {
                part: 0,
                parameter,
                value,
            } => (parameter.name(), value),
            ref other => panic!("{other:?}"),
        })
        .collect();
    // Every parameter that has changed is given, with its value, and no other.
    let differ: Vec<(String, f64)> = PartParameter::all()
        .filter(|&parameter| part.parts[0].value(parameter) != before.value(parameter))
        .map(|parameter| (parameter.name(), part.parts[0].value(parameter).expect("a value")))
        .collect();
    assert_eq!(named, differ, "{change:?}");
    named
}

#[test]
fn a_name_follows_its_patch() {
    let dumps = dumps(0);
    let mut sysex = Sysex::new(2, Rules::default());
    let mut values = values(2);
    values.memory = Memory::new(dumps.patches[..3].to_vec());
    let part = |values: &Values| called(values.name(0).expect("a name"));
    assert_eq!(part(&values), "the patch of part 0");
    // A program brings the name of the memory's voice, which messages then write in.
    assert_eq!(values.program(0, 2, LINEAR), Some(Selected::Voice(0)));
    assert_eq!(part(&values), "voice 2");
    let mut write = |values: &mut Values, place: u8, code: u8| {
        let parameter = Parameter::new(145 + place).expect("a parameter");
        let change = Change::Voice(VoiceStep::new(parameter, code).expect("a step"));
        assert_eq!(
            take(&mut sysex, values, &syx::write_change(channel(0), change)),
            [Changed::Name]
        );
    };
    write(&mut values, 0, b'V');
    assert_eq!(part(&values), "Voice 2");
    write(&mut values, 9, b'!');
    assert_eq!(part(&values), "Voice 2  !");
    assert_eq!(called(&values.memory.names()[2]), "voice 2");
    assert_eq!(called(values.name(1).expect("a name")), "the patch of part 1");
    // Another keeps up with them.
    let mut other = self::values(2);
    other.memory = Memory::new(dumps.patches[..3].to_vec());
    other.set_from(&values);
    assert_eq!(part(&other), "Voice 2  !");
    // The dump of a voice brings a whole name, that of what belongs to it none.
    take(&mut sysex, &mut values, &dumps.voice);
    assert_eq!(part(&values), dumps.patch.voice.name.as_str());
    take(&mut sysex, &mut values, &dumps.supplement);
    assert_eq!(part(&values), dumps.patch.voice.name.as_str());
    // And that of 32 theirs.
    take(&mut sysex, &mut values, &dumps.supplements);
    assert_eq!(called(&values.memory.names()[1]), "voice 1");
    take(&mut sysex, &mut values, &dumps.voices);
    for (naming, patch) in values.memory.names().iter().zip(&dumps.patches) {
        assert_eq!(called(naming), patch.voice.name.as_str());
    }
    assert_eq!(values.program(0, 31, LINEAR), Some(Selected::Voice(0)));
    assert_eq!(part(&values), dumps.patches[31].voice.name.as_str());
    other.set_from(&values);
    assert_eq!(other.memory.names(), values.memory.names());
    for (patch, expected) in other.memory.voices().iter().zip(values.memory.voices()) {
        assert!(alike(patch, expected));
    }
    assert_eq!(part(&other), part(&values));
}

#[test]
fn a_change_sets_the_parameters_that_it_names() {
    let dumps = dumps(0);
    let mut values = values(1);
    values.parts[0].patch = dumps.patch.clone();
    // Each of the voice's in a message of its own, to a step other than its own.
    for parameter in (0..145).map(|number| Parameter::new(number).expect("a parameter")) {
        let now = values.parts[0].patch.voice.value(parameter);
        let step = u8::from(now == 0.0);
        let given = changes(
            &mut values,
            Change::Voice(VoiceStep::new(parameter, step).expect("a step")),
        );
        assert_eq!(given.len(), 1, "{parameter}");
        // The algorithm's steps begin at 0, and its values at 1.
        let value = f64::from(step) + f64::from(u8::from(parameter.number() == 134));
        assert_eq!(given[0].1, value, "{parameter}");
    }
    let voice = |number: u8, step: u8| {
        let parameter = Parameter::new(number).expect("a parameter");
        Change::Voice(VoiceStep::new(parameter, step).expect("a step"))
    };
    // The switches of all the operators, in one; and the name, which is no parameter's.
    let off = [1.0, 0.0].map(|value| ("voice.op2.on".to_owned(), value));
    assert_eq!(changes(&mut values, voice(155, 0b10_1111)), [off[1].clone()]);
    assert_eq!(changes(&mut values, voice(155, 0b11_1111)), [off[0].clone()]);
    for number in 145..155 {
        let message = syx::write_change(channel(0), voice(number, 65));
        let changed = take(&mut Sysex::new(1, Rules::default()), &mut values, &message);
        assert_eq!(changed, [Changed::Name]);
    }
    assert_eq!(called(values.name(0).expect("a name")), "AAAAAAAAAA");
    // The function data: an assignment is three switches.
    let function = |number: u8, step: u8| {
        let parameter = FunctionParameter::new(number).expect("a parameter");
        Change::Function(FunctionStep::new(parameter, step).expect("a step"))
    };
    let assigned = [("amplitude", 1.0), ("eg_bias", 1.0)];
    let assigned = assigned.map(|(to, value)| (format!("function.foot_controller.assign.{to}"), value));
    assert_eq!(changes(&mut values, function(73, 6)), assigned);
    assert_eq!(
        changes(&mut values, function(65, 11)),
        [("function.pitch_bend_range".to_owned(), 11.0)]
    );
    assert_eq!(changes(&mut values, function(65, 11)), []);
    for number in 64..78 {
        let largest = FunctionParameter::new(number).expect("a parameter").largest();
        changes(&mut values, function(number, largest));
        assert_ne!(changes(&mut values, function(number, 0)), [], "{number}");
    }
    // The supplement, where the part has one.
    for parameter in SupplementParameter::all() {
        let supplement = values.parts[0].patch.supplement.as_ref().expect("a supplement");
        let step = u8::from(supplement.step(parameter, Rounding::default()) == 0);
        let change = Change::Supplement(SupplementStep::new(parameter, step).expect("a step"));
        assert_ne!(changes(&mut values, change), [], "{parameter}");
        assert_eq!(changes(&mut self::values(1), change), []);
    }
}

#[test]
fn a_fractional_scaling_changes_a_patch() {
    let dumps = dumps(0);
    let parameter = ScalingParameter::new(45).expect("a parameter");
    let message = syx::write_change(channel(0), Change::FractionalScaling(ScalingStep::new(parameter, 200)));
    let mut sysex = Sysex::new(1, Rules::default());
    let mut bare = values(1);
    assert_eq!(take(&mut sysex, &mut bare, &message), []);
    bare.parts[0].patch = dumps.patch;
    assert_eq!(take(&mut sysex, &mut bare, &message), [Changed::Patch { part: 0 }]);
    let scaling = bare.parts[0].patch.fractional_scaling.as_ref().expect("a scaling");
    assert_eq!(scaling.value(parameter), 200.0);
}

#[test]
fn the_master_tune_is_keptone_s() {
    let mut values = values(2);
    let mut sysex = Sysex::new(2, Rules::default());
    // MATH §2.4: 1200/1024 of a cent a step about 64, the DX7's ±75 cents.
    for (step, cents) in [(0, -75.0), (64, 0.0), (65, 1.171_875), (127, 73.828_125)] {
        let step = PerformanceStep::new(DxPerformanceParameter::MASTER_TUNE, step).expect("a step");
        let message = syx::write_change(channel(9), Change::Performance(step));
        assert_eq!(take(&mut sysex, &mut values, &message), [Changed::MasterTune]);
        assert_eq!(values.system.master_tune.cents(), cents);
    }
    // No other parameter of a performance is it.
    for parameter in DxPerformanceParameter::all().filter(|&other| other != DxPerformanceParameter::MASTER_TUNE) {
        let step = PerformanceStep::new(parameter, 1).expect("a step");
        let message = syx::write_change(channel(9), Change::Performance(step));
        let changed = take(&mut sysex, &mut values, &message);
        assert!(!changed.contains(&Changed::MasterTune), "{parameter:?}");
        assert_eq!(values.system.master_tune.cents(), 73.828_125);
    }
}

#[test]
fn other_messages_and_those_refused_change_nothing() {
    let mut values = values(2);
    values.memory = Memory::new(dumps(0).patches);
    let before = values.clone();
    let strict = Options {
        accept_bad_checksum: false,
        out_of_range: OutOfRange::Reject,
    };
    let seeds = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx");
    for (name, options) in [
        ("performance.syx", Options::default()),
        ("performances.syx", Options::default()),
        ("dx7ii.syx", Options::default()),
        ("tx802.syx", Options::default()),
        // A wrong checksum and steps beyond their ranges, and unused bits.
        ("beyond.syx", strict),
        ("unused.syx", strict),
    ] {
        let bytes = std::fs::read(seeds.join(name)).expect("a seed");
        let rules = Rules {
            options,
            ..Rules::default()
        };
        let mut sysex = Sysex::new(2, rules);
        for message in syx::read(&bytes, options) {
            let message = &bytes[message.offset..message.offset + message.length];
            // What those of performances and of set-ups do, `performances.rs` says.
            let arranges = ParameterChange::of(message, options).is_some_and(|change| {
                matches!(
                    change.change,
                    Change::Performance(_)
                        | Change::Dx7iiPerformance(_)
                        | Change::System(_)
                        | Change::Tx802Performance(_)
                )
            });
            if KeptDump::of(message, options).is_none() && !arranges {
                let changed = take(&mut sysex, &mut values, message);
                assert_eq!(changed, [], "{name}");
            }
        }
        assert_eq!(values, before, "{name}");
    }
    // An edit buffer has one fractional scaling, of which a message may not hold two.
    let one = dumps(0).scaling;
    let group = &one[4..one.len() - 1];
    let two = [&one[..4], group, group, &[0xf7]].concat();
    assert!(syx::decode(&two, Options::default()).is_err());
    let mut sysex = Sysex::new(2, Rules::default());
    for message in [
        &two[..],
        &[],
        &[0xf0],
        &[0xf0, 0xf7],
        &[0xf0, 0x41, 0x10, 0xf7],
        &[0xf0, 0x43, 0x00, 0xf7],
    ] {
        assert_eq!(take(&mut sysex, &mut values, message), []);
    }
}
