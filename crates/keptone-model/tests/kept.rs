// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The performances and the system set-ups that are kept as their bytes came (docs/DESIGN.md
//! §11.7), against dumps that these tests write and packed data that they lay out themselves.
//! That what is kept says what the decoded dump says is a property of any message, which
//! `any_bytes.rs` and the fuzz target check (`properties::read_syx`).

mod common;

use common::{
    SplitMix64, dump, hex_digits, pack_performance, pack_tx802, random_performance_steps, random_tx802_performance,
    tx802_universal, universal,
};
use keptone_model::dx7ii;
use keptone_model::syx::{
    self, Channel, Content, Export, FamilyPerformance, KeptDump, KeptPerformance, KeptSetup, Options, OutOfRange,
    PerformanceForm, SetupForm, Sysex,
};
use keptone_model::tx802;
use keptone_model::voice::Rounding;

/// How many times each test draws anew.
const DRAWS: usize = 200;

/// The options under which numbers beyond their scales are read as `out_of_range` says.
const fn options(out_of_range: OutOfRange) -> Options {
    Options {
        accept_bad_checksum: false,
        out_of_range,
    }
}

/// Random data of a form, each byte any that it can have.
fn any_data(random: &mut SplitMix64, form: PerformanceForm) -> Vec<u8> {
    (0..form.length()).map(|_| random.up_to(form.largest())).collect()
}

/// Random data of a system set-up, of any bytes of seven bits.
fn any_setup(random: &mut SplitMix64, form: SetupForm) -> Vec<u8> {
    (0..form.length()).map(|_| random.up_to(0x7f)).collect()
}

/// A performance of any data that a form can have.
fn random_kept(random: &mut SplitMix64, form: PerformanceForm) -> KeptPerformance {
    let data = any_data(random, form);
    KeptPerformance::new(form, &data).expect("data of the form")
}

/// The forms of the system set-ups' dumps, with their names.
const SETUPS: [(SetupForm, &[u8; 10]); 3] = [
    (SetupForm::Dx7ii, b"LM  8973S "),
    (SetupForm::Dx7s, b"LM  8973S "),
    (SetupForm::Tx802, b"LM  8952S "),
];

/// The dump of one performance or, for the packed forms and the DX7II's, of its memory's, of
/// data that the form has.
fn message_of(form: PerformanceForm, channel: u8, performances: &[Vec<u8>]) -> Vec<u8> {
    let data = performances.concat();
    let digits: Vec<Vec<u8>> = performances.iter().map(|data| hex_digits(data)).collect();
    match form {
        PerformanceForm::Dx1 => dump(channel, 1, &data),
        PerformanceForm::Dx1Packed => dump(channel, 2, &data),
        PerformanceForm::Dx7ii if performances.len() == 1 => universal(channel, b"LM  8973PE", &data),
        PerformanceForm::Dx7ii => universal(channel, b"LM  8973PM", &data),
        PerformanceForm::Tx802 => tx802_universal(channel, b"LM  8952PE", &digits),
        PerformanceForm::Tx802Packed => tx802_universal(channel, b"LM  8952PM", &digits),
    }
}

/// How many performances the dumps of each form hold, the TX802's memory as many as it has
/// groups, and whether they are a memory's.
const DUMPS: [(PerformanceForm, usize, bool); 7] = [
    (PerformanceForm::Dx1, 1, false),
    (PerformanceForm::Dx1Packed, 64, true),
    (PerformanceForm::Dx7ii, 1, false),
    (PerformanceForm::Dx7ii, 32, true),
    (PerformanceForm::Tx802, 1, false),
    (PerformanceForm::Tx802Packed, 64, true),
    (PerformanceForm::Tx802Packed, 3, true),
];

#[test]
fn a_dump_of_performances_is_kept_byte_for_byte() {
    let mut random = SplitMix64(0x6b65_7074);
    for (form, count, is_memory) in DUMPS {
        for _ in 0..DRAWS / 10 {
            let channel = random.up_to(15);
            let performances: Vec<Vec<u8>> = (0..count).map(|_| any_data(&mut random, form)).collect();
            let message = message_of(form, channel, &performances);
            let kept = KeptDump::of(&message, options(OutOfRange::Keep)).expect("a dump of performances");
            assert_eq!(kept.channel().get(), channel);
            assert_eq!((kept.count(), kept.is_memory()), (count, is_memory));
            assert_eq!(kept.setup(), None);
            for (place, data) in performances.iter().enumerate() {
                let performance = kept.performance(place).expect("a performance there");
                assert_eq!(performance.form(), form);
                assert_eq!(performance.data(), data, "{form:?} {place}");
                assert_eq!(KeptPerformance::new(form, data), Some(performance));
            }
            assert_eq!(kept.performance(count), None);
        }
    }
}

#[test]
fn a_dump_of_a_system_set_up_is_kept_byte_for_byte() {
    let mut random = SplitMix64(0x7365_7475);
    for (form, names) in SETUPS {
        for _ in 0..DRAWS {
            let channel = random.up_to(15);
            let data = any_setup(&mut random, form);
            let message = universal(channel, names, &data);
            let kept = KeptDump::of(&message, options(OutOfRange::Keep)).expect("a dump of a system set-up");
            assert_eq!(kept.channel().get(), channel);
            assert_eq!((kept.count(), kept.is_memory()), (0, false));
            assert_eq!(kept.performance(0), None);
            let setup = kept.setup().expect("a system set-up");
            assert_eq!((setup.form(), setup.data()), (form, &data[..]));
            assert_eq!(KeptSetup::new(form, &data), Some(setup));
        }
    }
}

#[test]
fn what_is_kept_is_written_as_its_dump() {
    let mut random = SplitMix64(0x7772_6974);
    for (form, count, _) in DUMPS {
        let data: Vec<Vec<u8>> = (0..count).map(|_| any_data(&mut random, form)).collect();
        let channel = random.up_to(15);
        let kept: Vec<KeptPerformance> = data
            .iter()
            .map(|data| KeptPerformance::new(form, data).expect("data of the form"))
            .collect();
        let written = syx::write_kept(&kept, Channel::new(channel).expect("a channel"));
        assert_eq!(written, Some(message_of(form, channel, &data)), "{form:?} {count}");
    }
    for (form, names) in SETUPS {
        let data = any_setup(&mut random, form);
        let setup = KeptSetup::new(form, &data).expect("data of the form");
        let written = syx::write_kept_setup(&setup, Channel::new(3).expect("a channel"));
        assert_eq!(written, universal(3, names, &data), "{form:?}");
    }
    // More groups than a message has go to another; and what no dump has is none.
    let channel = Channel::new(0).expect("a channel");
    let mut kept = |form, count| vec![random_kept(&mut random, form); count];
    let many = syx::write_kept(&kept(PerformanceForm::Tx802Packed, 65), channel).expect("two dumps");
    let messages = many.split_inclusive(|&byte| byte == 0xf7);
    let counts = messages.map(|message| KeptDump::of(message, Options::default()).map(|dump| dump.count()));
    assert!(counts.eq([Some(64), Some(1)]));
    for (form, count) in [
        (PerformanceForm::Dx1, 0),
        (PerformanceForm::Dx1, 2),
        (PerformanceForm::Dx1, 64),
        (PerformanceForm::Dx1Packed, 1),
        (PerformanceForm::Dx1Packed, 32),
        (PerformanceForm::Dx7ii, 2),
        (PerformanceForm::Dx7ii, 64),
        (PerformanceForm::Tx802, 2),
    ] {
        assert_eq!(syx::write_kept(&kept(form, count), channel), None, "{form:?} {count}");
    }
    let mut mixed = kept(PerformanceForm::Dx1Packed, 63);
    mixed.extend(kept(PerformanceForm::Tx802Packed, 1));
    assert_eq!(syx::write_kept(&mixed, channel), None);
}

#[test]
fn a_performance_goes_from_one_form_of_its_instrument_s_to_the_other() {
    use PerformanceForm::{Dx1, Dx1Packed, Dx7ii, Tx802, Tx802Packed};
    let mut random = SplitMix64(0x666f_726d);
    let export = Export::default();
    for (from, to) in [
        (Dx1Packed, Dx1),
        (Tx802Packed, Tx802),
        (Dx1, Dx1Packed),
        (Tx802, Tx802Packed),
    ] {
        let (mut whole, mut cut) = (0, 0);
        for _ in 0..DRAWS {
            let kept = random_kept(&mut random, from);
            let (other, exact) = kept.to_form(to, export).expect("a form of the instrument's");
            assert_eq!(other.form(), to);
            // It says the same, or the writers say that it does not.
            assert_eq!(other.read() == kept.read(), exact, "{from:?} {:?}", kept.data());
            *(if exact { &mut whole } else { &mut cut }) += 1;
            assert_eq!(kept.to_form(from, export), Some((kept, true)));
        }
        // The packed ones of the TX802's have a place in the other for everything; the DX1's have
        // the sensitivities to single keys there alone, which they hardly ever have not.
        match from {
            Tx802Packed => assert_eq!(cut, 0),
            _ => assert!(cut > 0, "{from:?} {whole} {cut}"),
        }
        let initial = KeptPerformance::initial(from);
        assert_eq!(initial.to_form(to, export), Some((KeptPerformance::initial(to), true)));
    }
    for (from, to) in [(Dx1, Dx7ii), (Dx7ii, Dx1Packed), (Tx802, Dx1), (Dx1Packed, Tx802Packed)] {
        assert_eq!(KeptPerformance::initial(from).to_form(to, export), None);
    }
}

#[test]
fn data_of_another_length_or_beyond_their_bytes_are_none() {
    for form in PerformanceForm::ALL {
        let largest = vec![form.largest(); form.length()];
        assert!(KeptPerformance::new(form, &largest).is_some());
        assert_eq!(KeptPerformance::new(form, &largest[1..]), None);
        assert_eq!(KeptPerformance::new(form, &[&largest[..], &[0]].concat()), None);
        for place in [0, form.length() - 1] {
            let mut data = largest.clone();
            data[place] = 0x80;
            assert_eq!(
                KeptPerformance::new(form, &data).is_some(),
                form.largest() == 0xff,
                "{form:?}"
            );
        }
    }
    for form in SetupForm::ALL {
        let largest = vec![0x7f; form.length()];
        assert!(KeptSetup::new(form, &largest).is_some());
        assert_eq!(KeptSetup::new(form, &largest[1..]), None);
        assert_eq!(KeptSetup::new(form, &[&largest[..], &[0]].concat()), None);
        for place in [0, form.length() - 1] {
            let mut data = largest.clone();
            data[place] = 0x80;
            assert_eq!(KeptSetup::new(form, &data), None);
        }
    }
}

/// The largest step that the packed dump of the DX1's performances has room for, by the
/// parameter's number, 0 where it has none: the widths of [`common::pack_performance`]'s fields.
fn dx1_packed_field(number: usize) -> u8 {
    const SIDE: [u8; 30] = [
        127, 15, 1, 15, 15, 127, 1, 1, 1, 15, 7, 15, 7, 15, 7, 15, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7, 1, 1, 63,
    ];
    match number {
        0..60 => SIDE[number % 30],
        60 => 3,
        61 => 1,
        62 => 15,
        _ => 127,
    }
}

/// The largest step that the TX802's packed performance has room for, by the parameter's number:
/// the widths of [`common::pack_tx802`]'s fields.
fn tx802_packed_field(number: usize) -> u8 {
    const TONE: [u8; 12] = [7, 31, 255, 15, 127, 3, 127, 127, 63, 1, 1, 255];
    if number < 96 { TONE[number / 8] } else { 255 }
}

/// Puts steps into a performance of a form, whose data `lay` makes of the steps, one parameter
/// after another: each on its field's ends, at random within it and beyond it.
fn put_everywhere(
    random: &mut SplitMix64,
    form: PerformanceForm,
    mut steps: Vec<u8>,
    field: impl Fn(usize) -> u8,
    lay: impl Fn(&[u8]) -> Vec<u8>,
) {
    let mut kept = KeptPerformance::new(form, &lay(&steps)).expect("data of the form");
    for number in 0..steps.len() {
        let parameter = u8::try_from(number).expect("below 116");
        let largest = field(number);
        for step in [0, largest, random.up_to(largest)] {
            if largest > 0 {
                steps[number] = step;
            }
            assert_eq!(kept.put(parameter, step), largest > 0, "{form:?} {number} {step}");
            assert_eq!(kept.data(), lay(&steps), "{form:?} {number} {step}");
        }
        if let Some(beyond) = largest.checked_add(1) {
            assert!(!kept.put(parameter, beyond), "{form:?} {number}");
            assert_eq!(kept.data(), lay(&steps), "{form:?} {number}");
        }
    }
    let count = u8::try_from(steps.len()).expect("116 at the most");
    for number in [count, u8::MAX] {
        assert!(!kept.put(number, 0), "{form:?} {number}");
    }
    assert_eq!(kept.data(), lay(&steps));
}

#[test]
fn a_step_is_written_where_its_parameter_lies_and_nothing_else_changes() {
    let mut random = SplitMix64(0x7075_7473);
    for _ in 0..DRAWS / 10 {
        for form in [PerformanceForm::Dx1, PerformanceForm::Dx7ii, PerformanceForm::Tx802] {
            let data = any_data(&mut random, form);
            put_everywhere(&mut random, form, data, |_| form.largest(), <[u8]>::to_vec);
        }
        let keys = std::array::from_fn(|_| std::array::from_fn(|place| random.up_to(if place < 6 { 0x7f } else { 1 })));
        let steps = (0..94).map(|number| random.up_to(dx1_packed_field(number))).collect();
        put_everywhere(
            &mut random,
            PerformanceForm::Dx1Packed,
            steps,
            dx1_packed_field,
            |steps| pack_performance(steps, keys),
        );
        // The bits that the TX802's table leaves unused stay as they came too.
        let unused: Vec<u8> = (0..84)
            .map(|byte| {
                if (24..64).contains(&byte) {
                    random.up_to(1) << 7
                } else {
                    0
                }
            })
            .collect();
        let steps = (0..116)
            .map(|number| random.up_to(tx802_packed_field(number)))
            .collect();
        put_everywhere(
            &mut random,
            PerformanceForm::Tx802Packed,
            steps,
            tx802_packed_field,
            |steps| {
                let packed = pack_tx802(steps.try_into().expect("116 steps"));
                packed.iter().zip(&unused).map(|(&byte, &bit)| byte | bit).collect()
            },
        );
    }
}

#[test]
fn a_step_of_a_set_up_is_written_where_its_byte_lies_and_nothing_else_changes() {
    let mut random = SplitMix64(0x7075_7473_6574);
    for form in SetupForm::ALL {
        for _ in 0..DRAWS / 10 {
            let mut data = any_setup(&mut random, form);
            let mut kept = KeptSetup::new(form, &data).expect("data of the form");
            let bytes = if form == SetupForm::Tx802 { 263 } else { 102 };
            for byte in 0..bytes + 2 {
                let place = match (form, byte) {
                    (SetupForm::Dx7s, 0..20) => Some(byte),
                    (SetupForm::Dx7s, 37..102) => Some(byte - 17),
                    (SetupForm::Dx7ii | SetupForm::Tx802, _) if byte < bytes => Some(byte),
                    _ => None,
                };
                let parameter = u16::try_from(byte).expect("below 265");
                for step in [0, 0x7f, random.up_to(0x7f)] {
                    if let Some(place) = place {
                        data[place] = step;
                    }
                    assert_eq!(kept.put(parameter, step), place.is_some(), "{form:?} {byte}");
                    assert_eq!(kept.data(), data, "{form:?} {byte}");
                }
                assert!(!kept.put(parameter, 0x80), "{form:?} {byte}");
                assert_eq!(kept.data(), data, "{form:?} {byte}");
            }
        }
    }
}

#[test]
fn clamp_takes_what_lies_beyond_its_range_as_its_largest_and_leaves_the_rest_as_it_came() {
    let mut random = SplitMix64(0x63_6c61_6d70);
    let kept = |message: &[u8], out_of_range| {
        let dump = KeptDump::of(message, options(out_of_range)).expect("a dump");
        dump.performance(0).expect("a performance")
    };
    for _ in 0..DRAWS {
        // Every step within its range stays.
        let steps = random_performance_steps(&mut random);
        let message = dump(0, 1, &steps);
        assert_eq!(kept(&message, OutOfRange::Clamp).data(), steps);
        // One beyond it is taken as its largest, and nothing else is touched.
        let number = random.below(64);
        let largest = common::performance_largest(number);
        if largest < 0x7f {
            let mut beyond = steps.clone();
            beyond[number] = largest + 1 + random.up_to(0x7f - largest - 1);
            let message = dump(0, 1, &beyond);
            assert_eq!(kept(&message, OutOfRange::Keep).data(), beyond);
            assert!(KeptDump::of(&message, options(OutOfRange::Reject)).is_none());
            beyond[number] = largest;
            assert_eq!(kept(&message, OutOfRange::Clamp).data(), beyond, "{number}");
        }
        // The bits that no parameter of the TX802's has stay, and its digits' letters are capitals.
        let steps = random_tx802_performance(&mut random);
        let mut packed = pack_tx802(&steps);
        packed[24 + random.below(40)] |= 0x80;
        let message = tx802_universal(0, b"LM  8952PM", &[hex_digits(&packed)]);
        assert_eq!(kept(&message, OutOfRange::Clamp).data(), packed);
        let small = hex_digits(&packed).to_ascii_lowercase();
        let message = tx802_universal(0, b"LM  8952PM", &[small]);
        assert_eq!(kept(&message, OutOfRange::Keep).data(), packed);
        let refused = KeptDump::of(&message, options(OutOfRange::Reject)).is_none();
        assert!(refused, "a bit that the table leaves unused");
    }
}

/// The dump that a message of a system set-up is decoded as under `syx.out_of_range = clamp`, by
/// the byte that each of its parameters has: its step.
fn clamped_steps(message: &[u8]) -> Vec<u8> {
    let nearest = Rounding::Nearest;
    let Ok(Sysex::Dump(dump)) = syx::decode(message, options(OutOfRange::Clamp)) else {
        panic!("a dump");
    };
    match dump.content {
        Content::SystemSetup(setup) => dx7ii::SystemParameter::all()
            .map(|byte| setup.step(byte, nearest))
            .collect(),
        Content::Dx7sSystemSetup(setup) => dx7ii::SystemParameter::in_dx7s_dump()
            .map(|byte| setup.step(byte, nearest))
            .collect(),
        Content::Tx802SystemSetup(setup) => tx802::SystemParameter::all()
            .map(|byte| setup.step(byte, nearest))
            .collect(),
        _ => panic!("a system set-up"),
    }
}

#[test]
fn clamp_takes_the_bytes_of_a_set_up_beyond_their_ranges_as_their_largest() {
    let mut random = SplitMix64(0x63_6c61_6d74);
    for (form, names) in SETUPS {
        let mut beyond = 0;
        for _ in 0..DRAWS / 10 {
            let data = any_setup(&mut random, form);
            let message = universal(0, names, &data);
            let kept = KeptDump::of(&message, options(OutOfRange::Clamp)).and_then(|dump| dump.setup());
            let steps = clamped_steps(&message);
            assert_eq!(kept.map(|setup| setup.data().to_vec()), Some(steps.clone()), "{form:?}");
            beyond += steps.iter().zip(&data).filter(|(step, byte)| step != byte).count();
            // And reject refuses it where that has changed anything.
            let whole = KeptDump::of(&message, options(OutOfRange::Reject)).is_some();
            assert_eq!(whole, steps == data, "{form:?}");
        }
        assert!(beyond > DRAWS, "{form:?}: {beyond} bytes beyond their ranges");
    }
}

#[test]
fn a_dump_of_the_tx802_s_memory_with_a_group_of_another_kind_is_none() {
    let mut random = SplitMix64(0x6772_6f75);
    let performances: Vec<Vec<u8>> = (0..3)
        .map(|_| any_data(&mut random, PerformanceForm::Tx802Packed))
        .collect();
    let digits: Vec<Vec<u8>> = performances.iter().map(|data| hex_digits(data)).collect();
    let of = |groups: &[Vec<u8>]| {
        let message = tx802_universal(0, b"LM  8952PM", groups);
        let kept = KeptDump::of(&message, options(OutOfRange::Keep)).map(|dump| dump.count());
        // As the reader has it.
        assert_eq!(syx::decode(&message, options(OutOfRange::Keep)).is_ok(), kept.is_some());
        kept
    };
    assert_eq!(of(&digits), Some(3));
    for place in 0..3 {
        // Two digits fewer than a group has, or two more.
        let mut fewer = digits.clone();
        fewer[place].truncate(166);
        assert_eq!(of(&fewer), None, "{place}");
        let mut more = digits.clone();
        more[place].extend(b"00");
        assert_eq!(of(&more), None, "{place}");
    }
}

#[test]
fn a_voice_s_dump_is_none_of_a_performance() {
    let mut random = SplitMix64(0x6e6f_6e65);
    let message = common::random_voice(&mut random, 0);
    assert!(syx::decode(&message, options(OutOfRange::Keep)).is_ok());
    assert!(KeptDump::of(&message, options(OutOfRange::Keep)).is_none());
}

#[test]
fn a_dump_with_a_wrong_checksum_is_kept_where_the_options_take_it() {
    let mut random = SplitMix64(0x7375_6d73);
    let mut message = dump(0, 1, &random_performance_steps(&mut random));
    let checksum = message.len() - 2;
    message[checksum] ^= 1;
    assert!(KeptDump::of(&message, options(OutOfRange::Keep)).is_none());
    let accepting = Options {
        accept_bad_checksum: true,
        out_of_range: OutOfRange::Keep,
    };
    let kept = KeptDump::of(&message, accepting).and_then(|dump| dump.performance(0));
    let Ok(Sysex::Dump(decoded)) = syx::decode(&message, accepting) else {
        panic!("a dump");
    };
    let Content::Performance(performance) = decoded.content else {
        panic!("a performance");
    };
    assert_eq!(kept.map(|kept| kept.read()), Some(FamilyPerformance::Dx1(*performance)));
}
