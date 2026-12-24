// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What performances give the parts, and what the parts give back (docs/DESIGN.md §11.7),
//! against the same rules written a second time, in `scripts/arrangement_references.py`, on the
//! performances, the system set-ups, the edits and the changes that it draws
//! (`tests/data/arrangement.txt`, whose head describes its lines); and on data of any bytes, what
//! nothing has changed comes back as it came.

mod common;

use common::SplitMix64;
use keptone_model::arrangement::{Arrangement, Given, Lost};
use keptone_model::dx7ii::Index;
use keptone_model::function::{Function, FunctionParameter};
use keptone_model::part::{KeyFilter, NoteLimit, NoteShift, Part};
use keptone_model::performance::{SensitivityScale, VoiceSelect};
use keptone_model::system::{Block, MasterTune, ProgramSelect, System};
use keptone_model::syx::{Export, ExportOutOfRange, KeptPerformance, KeptSetup, PerformanceForm, SetupForm};
use keptone_model::voice::{Rounding, Value};

/// The references.
const REFERENCES: &str = include_str!("data/arrangement.txt");

/// The fields of the references' lines of a kind, after it.
fn lines(kind: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    let lines = REFERENCES.lines().filter(|line| !line.starts_with('#'));
    lines
        .map(|line| line.split(" | ").collect::<Vec<_>>())
        .filter(move |fields| fields[0] == kind)
        .map(|fields| fields[1..].to_vec())
}

/// The form of a name.
fn form_of(name: &str) -> PerformanceForm {
    let named = |form: &&PerformanceForm| format!("{form:?}") == name;
    *PerformanceForm::ALL.iter().find(named).expect("a form")
}

/// The form of a system set-up's name.
fn setup_form_of(name: &str) -> SetupForm {
    let named = |form: &&SetupForm| format!("{form:?}") == name;
    *SetupForm::ALL.iter().find(named).expect("a form")
}

/// The bytes of hexadecimal digits.
fn bytes_of(digits: &str) -> Vec<u8> {
    let pairs = (0..digits.len()).step_by(2);
    pairs
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("two digits"))
        .collect()
}

/// Bytes with others written into them, `place=byte` each; a dash for none.
fn written(mut bytes: Vec<u8>, writes: &str) -> Vec<u8> {
    for write in writes.split(',').filter(|&write| write != "-" && !write.is_empty()) {
        let (place, byte) = write.split_once('=').expect("a place and a byte");
        bytes[place.parse::<usize>().expect("a place")] = byte.parse().expect("a byte");
    }
    bytes
}

/// The system set-up of a form and of its bytes that are not 0; none for a dash.
fn setup_of(text: &str) -> Option<KeptSetup> {
    let (form, writes) = text.split_once(':')?;
    let form = setup_form_of(form);
    KeptSetup::new(form, &written(vec![0; form.length()], writes))
}

/// The place in the memory of voices that a part had before a performance came.
const BEFORE: usize = 301;

/// An arrangement of the references, for as many parts, with the scale of its sensitivities.
#[derive(Debug, Clone, Copy)]
struct Case {
    arrangement: Arrangement,
    count: usize,
    scale: SensitivityScale,
}

impl Case {
    /// The case of a line's field.
    fn of(text: &str) -> Self {
        let [form, data, setup, place, count, scale] = text.split(' ').collect::<Vec<_>>()[..] else {
            panic!("an arrangement: {text}");
        };
        let performance = KeptPerformance::new(form_of(form), &bytes_of(data)).expect("data of the form");
        Self {
            arrangement: Arrangement::new(performance, place.parse().ok(), setup_of(setup)),
            count: count.parse().expect("a number of parts"),
            scale: match scale {
                "firmware" => SensitivityScale::Firmware,
                _ => SensitivityScale::Linear,
            },
        }
    }

    /// The parts that the arrangement gives, those that it does not give off, and with them the
    /// places of the voices that it has told, of which a memory has every other one.
    fn parts(&self) -> (Vec<Part>, Vec<(usize, usize)>) {
        let mut parts = vec![Part::initial(true); self.count];
        for part in &mut parts {
            part.program = Some(BEFORE);
        }
        let mut voices = Vec::new();
        self.arrangement.lay(&mut parts, self.scale, |part, number, place| {
            assert_eq!(part.program, None);
            part.program = Some(place).filter(|place| place % 2 == 0);
            voices.push((number, place));
        });
        (parts, voices)
    }

    /// Keptone's own system set-up, which has what the instrument's says of it.
    fn system(&self) -> System {
        let mut system = System::initial();
        let bare = Arrangement::new(*self.arrangement.performance(), None, None);
        let whole = |arrangement: &mut Arrangement| {
            *arrangement = self.arrangement;
            true
        };
        let changed = bare.change(&[], &system, self.scale, Export::default(), whole);
        let (_, difference) = changed.expect("a change");
        difference.lay_system(&mut system);
        system
    }

    /// The same arrangement after the writes of a line: into its performance, into its set-up, or
    /// into the initial one where it had none, and the place that it has then.
    fn written(&self, writes: &str, setup: &str, place: &str) -> Arrangement {
        let form = self.arrangement.performance().form();
        let data = written(self.arrangement.performance().data().to_vec(), writes);
        let performance = KeptPerformance::new(form, &data).expect("data of the form");
        let before = self.arrangement.setup().copied();
        let setup = match (setup, before) {
            ("-", before) => before,
            ("initial", _) => Some(KeptSetup::initial(initial_form(form))),
            (whole, _) if whole.contains(':') => setup_of(whole),
            (writes, before) => {
                let before = before.unwrap_or_else(|| KeptSetup::initial(initial_form(form)));
                KeptSetup::new(before.form(), &written(before.data().to_vec(), writes))
            }
        };
        Arrangement::new(performance, place.parse().ok(), setup)
    }
}

/// The form of the initial system set-up that goes with a performance.
fn initial_form(form: PerformanceForm) -> SetupForm {
    match form {
        PerformanceForm::Tx802 | PerformanceForm::Tx802Packed => SetupForm::Tx802,
        _ => SetupForm::Dx7ii,
    }
}

/// The parameter of the DX7's function data of a number, 64 to 77.
fn function_parameter(number: &str) -> FunctionParameter {
    let number = number.parse().expect("a number");
    FunctionParameter::new(number).expect("one of the function data")
}

/// Sets one of the function data to a value, between two steps too where it is a number.
fn set_function(function: &mut Function, parameter: FunctionParameter, value: f64) {
    let number = |value| Value::new(value).expect("a finite number");
    match parameter.number() {
        65 => function.pitch_bend_range = Value::new(value).expect("a finite number"),
        66 => function.pitch_bend_step = Value::new(value).expect("a finite number"),
        69 => function.portamento_time = number(value),
        70 => function.modulation_wheel.range = number(value),
        72 => function.foot_controller.range = number(value),
        74 => function.breath_controller.range = number(value),
        76 => function.aftertouch.range = number(value),
        _ => {
            let step = (0..8).find(|&step| f64::from(step).to_bits() == value.to_bits());
            assert!(function.set_step(parameter, step.expect("a step")));
        }
    }
}

/// Edits the parts as a line says, `part.name=value` each, a dash for nothing, a voice as a
/// program change selects it; and gives the places of the voices, by the parts' numbers.
fn edit(parts: &mut [Part], edits: &str) -> Vec<(usize, usize)> {
    let mut voices = Vec::new();
    for edit in edits.split(' ').filter(|&edit| edit != "-") {
        let (name, value) = edit.split_once('=').expect("a name and a value");
        let (number, name) = name.split_once('.').expect("a part and a name");
        let number = number.parse::<usize>().expect("a part");
        let part = &mut parts[number];
        let byte = || value.parse::<u8>().expect("a byte");
        let key = || Index::new(byte()).expect("a key");
        let real = || value.parse::<f64>().expect("a number");
        match name {
            "on" => part.on = value == "1",
            "channel" => {
                part.omni = value == "*";
                let own = if part.omni { 0 } else { byte() };
                part.group = Index::new(own >> 4).expect("a group");
                part.channel = Index::new(own & 15).expect("a channel");
            }
            "low" => part.lowest_key = key(),
            "high" => part.highest_key = key(),
            "filter" => part.key_filter = KeyFilter::from_step(byte()).expect("a filter"),
            "shift" => part.note_shift = NoteShift::new(real()).expect("a shift"),
            "limit" => part.note_limit = NoteLimit::new(value.parse().expect("a limit")),
            "alternate" => part.alternate = value == "1",
            "voice" => {
                let place = value.parse().expect("a place");
                part.program = Some(place);
                voices.push((number, place));
            }
            _ => {
                let parameter = function_parameter(name.strip_prefix('f').expect("a function parameter"));
                set_function(&mut part.function, parameter, real());
            }
        }
    }
    voices
}

/// What a part has as a performance gives it, as a line has it.
fn text_of(given: &Given) -> String {
    let channel = given
        .channel
        .map_or("*".to_owned(), |channel| channel.get().to_string());
    let shift = given.note_shift.get();
    let limit = given.note_limit.map_or(0, NoteLimit::get);
    let mut text = format!(
        "{},{channel},{},{},{},{shift:?},{limit},{},{}",
        u8::from(given.on),
        given.lowest_key.get(),
        given.highest_key.get(),
        given.key_filter.step(),
        u8::from(given.alternate),
        given.voice,
    );
    if let Some(function) = &given.function {
        text.extend(FunctionParameter::all().map(|parameter| format!(",{:?}", function.value(parameter))));
    }
    text
}

/// What is lost of a part, or of Keptone's own set-up, as a line has it.
fn lost_text(number: Option<usize>, lost: Lost) -> String {
    let what = match lost {
        Lost::On => "on".to_owned(),
        Lost::Channel => "channel".to_owned(),
        Lost::Keys => "keys".to_owned(),
        Lost::KeyFilter => "filter".to_owned(),
        Lost::NoteShift => "shift".to_owned(),
        Lost::NoteLimit => "limit".to_owned(),
        Lost::Alternate => "alternate".to_owned(),
        Lost::Voice => "voice".to_owned(),
        Lost::Function(parameter) => format!("f{}", parameter.number()),
        Lost::MasterTune => "tune".to_owned(),
        Lost::ReceiveBlock => "receive".to_owned(),
        Lost::TransmitBlock => "transmit".to_owned(),
        Lost::PerformanceChannel => "selects".to_owned(),
    };
    number.map_or(what.clone(), |number| format!("{number}.{what}"))
}

/// How the writers write, by a line's two words.
fn export_of(how: &str) -> Export {
    let (rounding, beyond) = how.split_once('-').expect("two words");
    Export {
        rounding: if rounding == "floor" {
            Rounding::Floor
        } else {
            Rounding::Nearest
        },
        out_of_range: match beyond {
            "clamp" => ExportOutOfRange::Clamp,
            _ => ExportOutOfRange::Keep,
        },
    }
}

#[test]
fn the_initial_performances_and_set_ups_are_the_manuals() {
    let mut count = 0;
    for fields in lines("initial") {
        let [form, data] = fields[..] else {
            panic!("a form and its data")
        };
        let kept = match form.strip_suffix("Setup") {
            Some(form) => KeptSetup::initial(setup_form_of(form)).data().to_vec(),
            None => KeptPerformance::initial(form_of(form)).data().to_vec(),
        };
        assert_eq!(kept, bytes_of(data), "{form}");
        count += 1;
    }
    assert_eq!(count, PerformanceForm::ALL.len() + SetupForm::ALL.len());
}

#[test]
fn a_performance_gives_the_parts_what_the_references_say() {
    let mut given_parts = 0;
    for fields in lines("given") {
        let [arrangement, expected] = fields[..] else {
            panic!("an arrangement and its parts")
        };
        let case = Case::of(arrangement);
        let given = case.arrangement.given(case.count, case.scale);
        let text: Vec<String> = given.iter().flatten().map(text_of).collect();
        let text = if text.is_empty() {
            "-".to_owned()
        } else {
            text.join(" ")
        };
        assert_eq!(text, expected, "{arrangement}");
        // What is given is given from the first part on, and the parts have it, whatever they
        // had; those that nothing is given are off, and keep the rest.
        let (parts, voices) = case.parts();
        for (number, part) in parts.iter().enumerate() {
            let Some(given) = given.get(number).and_then(Option::as_ref) else {
                let mut other = Part::initial(true);
                (other.on, other.program) = (false, Some(BEFORE));
                assert_eq!(*part, other, "{arrangement}");
                continue;
            };
            let mut other = Part::initial(false);
            edit(
                std::slice::from_mut(&mut other),
                "0.channel=77 0.low=9 0.high=3 0.filter=2 0.shift=1.5 0.limit=3",
            );
            (other.alternate, other.program) = (true, Some(1));
            given.lay(&mut other);
            other.program = Some(given.voice).filter(|place| place % 2 == 0);
            assert_eq!(*part, other, "{arrangement}");
            assert_eq!(voices[number], (number, given.voice), "{arrangement}");
            given_parts += 1;
        }
        assert_eq!(voices.len(), given.iter().flatten().count(), "{arrangement}");
    }
    assert!(given_parts > 200, "{given_parts} parts");
}

#[test]
fn a_performance_of_the_tx7_s_is_one_without_what_its_manual_leaves_unnamed() {
    let mut forms = 0;
    for fields in lines("tx7") {
        let [form, bits] = fields[..] else {
            panic!("a form and its bits")
        };
        let (form, bits) = (form_of(form), bytes_of(bits));
        for (place, of_the_tx7) in bits.iter().enumerate() {
            for bit in 0..7 {
                let mut data = vec![0; form.length()];
                data[place] = 1 << bit;
                let performance = KeptPerformance::new(form, &data).expect("data of the form");
                let given = Arrangement::new(performance, Some(200), None).given(1, SensitivityScale::Linear);
                let given = given[0].as_ref().expect("a part");
                // One of the TX7's gives no shift, and means the voice of its place.
                let taken = (given.note_shift == NoteShift::NONE, given.voice == 200);
                let expected = of_the_tx7 >> bit & 1 == 1;
                assert_eq!(taken, (expected, expected), "{form:?}, bit {bit} of byte {place}");
            }
        }
        forms += 1;
    }
    assert_eq!(forms, 2);
}

#[test]
fn the_parts_give_back_what_the_references_say() {
    let mut count = 0;
    for fields in lines("back") {
        let [arrangement, how, edits, writes, setup, place, expected] = fields[..] else {
            panic!("a line of what is given back: {fields:?}");
        };
        let case = Case::of(arrangement);
        let (mut parts, _) = case.parts();
        edit(&mut parts, edits);
        let mut lost = Vec::new();
        let back = case
            .arrangement
            .back(&parts, &case.system(), case.scale, export_of(how), |number, what| {
                lost.push(lost_text(number, what));
            });
        let message = format!("{arrangement}\n{edits}");
        assert_eq!(back, case.written(writes, setup, place), "{message}");
        let lost = if lost.is_empty() {
            "-".to_owned()
        } else {
            lost.join(" ")
        };
        assert_eq!(lost, expected, "{message}");
        count += 1;
    }
    assert_eq!(count, 707);
}

/// Changes the data as a line says: a parameter of the performance (p), a byte of the set-up (s),
/// or a whole set-up (@).
fn change(arrangement: &mut Arrangement, what: &str) -> bool {
    let (kind, what) = what.split_at(1);
    if kind == "@" {
        let setup = setup_of(what).expect("a set-up");
        *arrangement = Arrangement::new(*arrangement.performance(), arrangement.place(), Some(setup));
        return true;
    }
    let (number, step) = what.split_once('=').expect("a number and a step");
    let step = step.parse().expect("a step");
    if kind == "p" {
        arrangement
            .performance_mut()
            .put(number.parse().expect("a number"), step)
    } else {
        let byte = number.parse().expect("a byte");
        arrangement.setup_mut().is_some_and(|setup| setup.put(byte, step))
    }
}

#[test]
fn a_change_gives_the_parts_what_the_references_say_and_nothing_else() {
    let (mut count, mut nothing) = (0, 0);
    for fields in lines("change") {
        let case = Case::of(fields[0]);
        let (edits, what) = (fields[1], fields[2]);
        let (mut parts, _) = case.parts();
        edit(&mut parts, edits);
        let before = parts.clone();
        let system = case.system();
        let changed = case
            .arrangement
            .change(&parts, &system, case.scale, Export::default(), |arrangement| {
                change(arrangement, what)
            });
        let message = format!("{}\n{edits}\n{what}", fields[0]);
        let mut expected = before;
        if let [_, _, _, writes, setup, place, changes] = fields[..] {
            let (after, difference) = changed.expect("a change");
            assert_eq!(after, case.written(writes, setup, place), "{message}");
            let mut voices = Vec::new();
            for (number, part) in parts.iter_mut().enumerate() {
                if let Some(place) = difference.lay(number, part) {
                    assert_eq!(part.program, None, "{message}");
                    part.program = Some(place);
                    voices.push((number, place));
                }
            }
            assert_eq!(voices, edit(&mut expected, changes), "{message}");
        } else {
            assert_eq!((changed, fields[3]), (None, "none"), "{message}");
            nothing += 1;
        }
        assert_eq!(parts, expected, "{message}");
        count += 1;
    }
    assert_eq!(count, 504);
    assert!(nothing > 0, "no change that the form has no room for");
}

/// Keptone's own system set-up of a line's text.
fn system_of(text: &str) -> System {
    let [tune, on, performances, channel, receive, transmit] = text.split(',').collect::<Vec<_>>()[..] else {
        panic!("a system set-up: {text}");
    };
    let block = |number: &str| Block::new(number.parse().expect("a number")).expect("a block");
    System {
        master_tune: MasterTune::new(tune.parse().expect("cents")).expect("a tune"),
        program_change: on == "1",
        program_select: if performances == "1" {
            ProgramSelect::Performance
        } else {
            ProgramSelect::Voice
        },
        performance_channel: channel.parse().ok(),
        receive_block: block(receive),
        transmit_block: block(transmit),
        ..System::initial()
    }
}

#[test]
fn keptone_s_own_set_up_gives_back_what_the_references_say() {
    let mut count = 0;
    for fields in lines("system") {
        let [arrangement, how, system, writes, expected] = fields[..] else {
            panic!("a line of what is given back: {fields:?}");
        };
        let case = Case::of(arrangement);
        let (parts, _) = case.parts();
        let mut lost = Vec::new();
        let back = case.arrangement.back(
            &parts,
            &system_of(system),
            case.scale,
            export_of(how),
            |number, what| lost.push(lost_text(number, what)),
        );
        let place = case
            .arrangement
            .place()
            .map_or("-".to_owned(), |place| place.to_string());
        assert_eq!(back, case.written("-", writes, &place), "{fields:?}");
        let lost = if lost.is_empty() {
            "-".to_owned()
        } else {
            lost.join(" ")
        };
        assert_eq!(lost, expected, "{fields:?}");
        count += 1;
    }
    assert_eq!(count, 300);
}

#[test]
fn a_change_gives_keptone_s_own_set_up_what_the_references_say() {
    let mut count = 0;
    for fields in lines("tuned") {
        let [arrangement, system, what, writes, expected] = fields[..] else {
            panic!("a line of a change: {fields:?}");
        };
        let case = Case::of(arrangement);
        let (parts, _) = case.parts();
        for protect in [false, true] {
            // Which nothing that is read changes.
            let [mut system, expected] = [system, expected].map(|text| System {
                memory_protect: protect,
                ..system_of(text)
            });
            let changed = case
                .arrangement
                .change(&parts, &system, case.scale, Export::default(), |arrangement| {
                    change(arrangement, what)
                });
            let (after, difference) = changed.expect("a change");
            assert_eq!(after, case.written("-", writes, "-"), "{fields:?}");
            difference.lay_system(&mut system);
            assert_eq!(system, expected, "{fields:?}");
        }
        count += 1;
    }
    assert_eq!(count, 300);
}

#[test]
fn the_sides_of_a_dx1_s_performance_are_the_parts() {
    let mut performance = KeptPerformance::initial(PerformanceForm::Dx1);
    let mut sides = |mode: u8, select: u8, count: usize| {
        assert!(performance.put(60, mode) && performance.put(61, select));
        let arrangement = Arrangement::new(performance, None, None);
        [0, 1, 2].map(|part| arrangement.side(part, count))
    };
    let (a, b) = (Some(VoiceSelect::A), Some(VoiceSelect::B));
    // One part is the side that the TX7 would play; of more the first two are the two sides.
    for (mode, select, one) in [(0, 0, a), (0, 1, b), (1, 0, a), (1, 1, a), (2, 1, a)] {
        assert_eq!(sides(mode, select, 1), [one, None, None], "{mode} {select}");
        for count in [2, 3, 9] {
            assert_eq!(sides(mode, select, count), [a, b, None], "{mode} {select} {count}");
        }
    }
    for form in [
        PerformanceForm::Dx7ii,
        PerformanceForm::Tx802,
        PerformanceForm::Tx802Packed,
    ] {
        let arrangement = Arrangement::new(KeptPerformance::initial(form), None, None);
        assert_eq!([0, 1].map(|part| arrangement.side(part, 2)), [None; 2]);
    }
}

#[test]
fn what_nothing_has_changed_comes_back_as_it_came() {
    let mut random = SplitMix64(0x6261_636b);
    for form in PerformanceForm::ALL {
        for _ in 0..500 {
            let data: Vec<u8> = (0..form.length()).map(|_| random.up_to(form.largest())).collect();
            let performance = KeptPerformance::new(form, &data).expect("data of the form");
            let setups = match form {
                PerformanceForm::Tx802 | PerformanceForm::Tx802Packed => &[SetupForm::Tx802][..],
                PerformanceForm::Dx7ii => &[SetupForm::Dx7ii, SetupForm::Dx7s],
                PerformanceForm::Dx1 | PerformanceForm::Dx1Packed => &[],
            };
            let setup = setups.get(random.below(3)).map(|&form| {
                let data: Vec<u8> = (0..form.length()).map(|_| random.up_to(0x7f)).collect();
                KeptSetup::new(form, &data).expect("data of the form")
            });
            let place = (random.below(2) == 0).then(|| random.below(300));
            let case = Case {
                arrangement: Arrangement::new(performance, place, setup),
                count: 1 + random.below(9),
                scale: SensitivityScale::Linear,
            };
            let (parts, _) = case.parts();
            let mut lost = Vec::new();
            let system = case.system();
            let back = case
                .arrangement
                .back(&parts, &system, case.scale, Export::default(), |number, what| {
                    lost.push((number, what));
                });
            assert_eq!((back, lost), (case.arrangement, Vec::new()), "{form:?}");
        }
    }
}

#[test]
fn a_set_up_of_another_instrument_is_none_of_a_performance_s() {
    for form in PerformanceForm::ALL {
        for setup in SetupForm::ALL {
            let mut arrangement =
                Arrangement::new(KeptPerformance::initial(form), None, Some(KeptSetup::initial(setup)));
            let same = initial_form(form) == setup || (form, setup) == (PerformanceForm::Dx7ii, SetupForm::Dx7s);
            let has = !matches!(form, PerformanceForm::Dx1 | PerformanceForm::Dx1Packed);
            assert_eq!(arrangement.setup().is_some(), same && has, "{form:?} {setup:?}");
            let mut other = Arrangement::new(KeptPerformance::initial(form), None, None);
            assert_eq!(other.replace_setup(KeptSetup::initial(setup)), same && has);
            assert_eq!(other, arrangement, "{form:?} {setup:?}");
            assert_eq!(arrangement.setup_mut().is_some(), has, "{form:?} {setup:?}");
            assert_eq!(
                arrangement.setup().map(KeptSetup::form).is_some(),
                has,
                "{form:?} {setup:?}"
            );
        }
    }
}
