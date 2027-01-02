// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The plugin through VST3's binary interface (docs/DESIGN.md §7.2), as a host drives it: what the
//! library and an instance say of themselves; what each event and each parameter does, beside
//! `keptone-host`, which is given the same as messages one sample later, in 64 bits and in 32; a
//! host's curves, whatever the blocks into which it cuts them; what the plugin gives back, and what
//! it has the host ask for; its state through streams that move a few bytes at once; blocks with more
//! than the plugin holds at once, and with what no host should send; and that the audio thread never
//! calls the allocator, whatever it is given.

mod simulator;

use core::ffi::{CStr, c_char, c_void};
use core::mem::MaybeUninit;
use core::ptr;
use core::sync::atomic::Ordering;
use std::path::Path;

use keptone_engine::engine::{Key, Notes, Played};
use keptone_host::io::{Expression, Message, Output};
use keptone_host::parameters::{Extent, Parameter};
use keptone_host::plugin::Plugin;
use keptone_math::MinMax;
use keptone_model::id::{Kind, PartParameter};
use keptone_model::settings::{self, Value};
use keptone_model::state::{self, State, Stored};
use keptone_model::supplement::Supplement;
use keptone_model::system::ProgramSelect;
use keptone_model::syx::{self, Channel, Content, Export, Options, Requested, Sysex};
use keptone_model::voice::Name;
use keptone_vst3::abi::{self, Tuid};
use keptone_vst3::{CLASS, factory};
use simulator::{ANY, Block, Curve, Event, Face, Format, Host, Seen, Terms, create, curve, query, release, string};

/// The host's rate.
const RATE: f64 = 48_000.0;

/// The first of the identifiers of what is MIDI's, and that by which the plugin asks for the main thread.
const MIDI: u32 = 1 << 18;
const ATTENTION: u32 = 17 << 18;

/// Those of the first channel's pressure, bend and program and of its first registered controller.
const PRESSURE: u32 = MIDI | 0x80;
const BEND: u32 = MIDI | 0x81;
const PROGRAMS: u32 = MIDI | 0x82;
const REGISTERED: u32 = MIDI | 0x100;

/// That of a controller of a channel's.
const fn controller(channel: u32, number: u32) -> u32 {
    MIDI + (channel << 18 | number)
}

/// A text of an array of bytes.
fn text(bytes: &[c_char]) -> String {
    let bytes: Vec<u8> = bytes.iter().map(|byte| byte.to_ne_bytes()[0]).collect();
    let text = CStr::from_bytes_until_nul(&bytes).expect("a text that ends");
    text.to_str().expect("UTF-8").to_owned()
}

/// Every interface of the instance's.
const INTERFACES: [Tuid; 11] = [
    abi::FUNKNOWN,
    abi::IPLUGIN_BASE,
    abi::ICOMPONENT,
    abi::IAUDIO_PROCESSOR,
    abi::IPROCESS_CONTEXT_REQUIREMENTS,
    abi::IEDIT_CONTROLLER,
    abi::IUNIT_INFO,
    abi::IMIDI_MAPPING,
    abi::IMIDI_MAPPING2,
    abi::INOTE_EXPRESSION_CONTROLLER,
    abi::INOTE_EXPRESSION_PHYSICAL_UI_MAPPING,
];

/// The table of the library's factory, and its pointer.
fn made() -> Face<abi::IPluginFactory3Vtbl> {
    let raw = factory();
    // SAFETY: the library's factory, which lies there for as long as the library.
    let vtbl = unsafe { raw.read() }.vtbl;
    // SAFETY: as above.
    let table = unsafe { vtbl.read() };
    Face { raw: raw.cast(), table }
}

/// What a function of the plugin's writes, where it says that it has.
fn written<T>(call: impl FnOnce(*mut T) -> abi::Tresult) -> Result<T, abi::Tresult> {
    let mut room = MaybeUninit::uninit();
    let result = call(room.as_mut_ptr());
    if result != abi::OK {
        return Err(result);
    }
    // SAFETY: the plugin says that it has written it.
    Ok(unsafe { room.assume_init() })
}

#[test]
fn the_library_says_what_it_holds() {
    let Face { raw, table } = made();
    // SAFETY: the factory's function.
    let made = written(|info| unsafe { table.get_factory_info.expect("a factory")(raw, info) }).expect("a word");
    assert_eq!(text(&made.vendor), "Yuma Kakei");
    assert_eq!(text(&made.url), "https://github.com/yumakakei/keptone");
    assert_eq!(made.flags, 1 << 4);
    // SAFETY: as above.
    assert_eq!(unsafe { table.count_classes.expect("a factory")(raw) }, 1);
    // The bytes of the class's identifier lie as those of a UUID, or as COM has them.
    let bytes = CLASS.map(|byte| byte.to_ne_bytes()[0]);
    let uuid = [
        0x84, 0x89, 0x56, 0x21, 0xbf, 0x18, 0x52, 0x4d, 0xbe, 0x03, 0xf9, 0xa0, 0x8f, 0x17, 0x81, 0xb8,
    ];
    let mut expected = uuid;
    if cfg!(windows) {
        expected[..4].reverse();
        expected[4..6].reverse();
        expected[6..8].reverse();
    }
    assert_eq!(bytes, expected);
    // SAFETY: as above.
    let class = written(|info| unsafe { table.get_class_info.expect("a factory")(raw, 0, info) }).expect("a class");
    assert_eq!((class.cid, class.cardinality), (CLASS, i32::MAX));
    assert_eq!(
        (text(&class.category), text(&class.name)),
        ("Audio Module Class".to_owned(), "Keptone".to_owned())
    );
    // SAFETY: as above.
    let second = written(|info| unsafe { table.get_class_info2.expect("a factory")(raw, 0, info) }).expect("a class");
    assert_eq!((second.cid, second.class_flags), (CLASS, 0));
    let words = [
        text(&second.category),
        text(&second.name),
        text(&second.sub_categories),
        text(&second.vendor),
        text(&second.version),
        text(&second.sdk_version),
    ];
    assert_eq!(
        words,
        [
            "Audio Module Class",
            "Keptone",
            "Instrument|Synth",
            "Yuma Kakei",
            env!("CARGO_PKG_VERSION"),
            "VST 3.8.1"
        ]
    );
    // SAFETY: as above.
    let third = written(|info| unsafe { table.get_class_info_unicode.expect("a factory")(raw, 0, info) });
    let third = third.expect("a class");
    let same = [
        text(&third.category),
        string(&third.name),
        text(&third.sub_categories),
        string(&third.vendor),
        string(&third.version),
        string(&third.sdk_version),
    ];
    assert_eq!((third.cid, same), (CLASS, words));
    for place in [-1, 1] {
        // SAFETY: as above.
        let info = written(|info| unsafe { table.get_class_info2.expect("a factory")(raw, place, info) });
        assert_eq!(info.err(), Some(abi::INVALID_ARGUMENT));
    }
    // SAFETY: as above, with no room.
    let none = unsafe { table.get_class_info.expect("a factory")(raw, 0, ptr::null_mut()) };
    assert_eq!(none, abi::INVALID_ARGUMENT);
    // The factory outlives whoever holds it.
    for id in [
        abi::FUNKNOWN,
        abi::IPLUGIN_FACTORY,
        abi::IPLUGIN_FACTORY2,
        abi::IPLUGIN_FACTORY3,
    ] {
        // SAFETY: the library's factory.
        assert_eq!(unsafe { query(raw, &id) }, Some(raw));
    }
    // SAFETY: as above.
    assert_eq!(unsafe { query(raw, &abi::ICOMPONENT) }, None);
    for _ in 0..9 {
        // SAFETY: as above.
        assert_eq!(unsafe { release(raw) }, 1);
    }
    // SAFETY: as above.
    let met = unsafe { table.set_host_context.expect("a factory")(raw, ptr::null_mut()) };
    assert_eq!(met, abi::OK);
    // One of another class, or by an interface that it has not.
    assert_eq!(create(&abi::ICOMPONENT, &abi::ICOMPONENT), Err(abi::NO_INTERFACE));
    assert_eq!(create(&CLASS, &abi::IPLUGIN_FACTORY), Err(abi::NO_INTERFACE));
}

#[test]
fn an_instance_is_one_object_whatever_its_interface() {
    for first in INTERFACES {
        let object = create(&CLASS, &first).expect("an instance");
        // SAFETY: an interface of the plugin's.
        let own = unsafe { query(object, &abi::FUNKNOWN) }.expect("an object");
        let mut faces = vec![object, own];
        for from in INTERFACES {
            // SAFETY: as above.
            let from = unsafe { query(object, &from) }.expect("an interface");
            for to in INTERFACES {
                // SAFETY: as above.
                let [one, other] = [object, from].map(|raw| unsafe { query(raw, &to) }.expect("an interface"));
                assert_eq!(one, other, "whatever it was asked of");
                faces.extend([one, other]);
            }
            // SAFETY: as above.
            assert_eq!(unsafe { query(from, &abi::IBSTREAM) }, None);
            // SAFETY: as above.
            assert_eq!(unsafe { query(from, &abi::FUNKNOWN) }, Some(own));
            faces.extend([from, own]);
        }
        for (left, face) in (0..u32::try_from(faces.len()).expect("a few")).rev().zip(faces) {
            // SAFETY: as above, of which the host is a holder, once for each.
            assert_eq!(unsafe { release(face) }, left);
        }
    }
}

/// What a bus is.
fn bus(host: &Host, media: i32, direction: i32, place: i32) -> Result<abi::BusInfo, abi::Tresult> {
    let get = host.component.table.get_bus_info.expect("a component");
    // SAFETY: the plugin's function, with its own pointer and room for an answer.
    written(|info| unsafe { get(host.component.raw, media, direction, place, info) })
}

/// Whether the plugin takes speakers for its output.
fn arranged(host: &Host, inputs: &mut [u64], outputs: &mut [u64]) -> abi::Tresult {
    let set = host.processor.table.set_bus_arrangements.expect("a processor");
    let count = |speakers: &[u64]| i32::try_from(speakers.len()).expect("a few");
    let (ins, outs) = (count(inputs), count(outputs));
    // SAFETY: the plugin's function, with its own pointer and the speakers of so many buses.
    unsafe { set(host.processor.raw, inputs.as_mut_ptr(), ins, outputs.as_mut_ptr(), outs) }
}

/// The speakers of the plugin's output.
fn speakers(host: &Host) -> u64 {
    let get = host.processor.table.get_bus_arrangement.expect("a processor");
    // SAFETY: the plugin's function, with its own pointer and room for an answer.
    written(|speakers| unsafe { get(host.processor.raw, abi::OUTPUT, 0, speakers) }).expect("an output")
}

/// A state with a setting of its own.
fn with(mut state: State, name: &str, value: Value) -> State {
    let number = settings::number_of(name).expect("a setting");
    assert!(state.set_setting(number, value), "{name}");
    state
}

#[test]
fn an_instance_has_its_buses() {
    let host = Host::new();
    let count = host.component.table.get_bus_count.expect("a component");
    let kinds = [
        (abi::AUDIO, abi::INPUT, 0),
        (abi::AUDIO, abi::OUTPUT, 1),
        (abi::EVENT, abi::INPUT, 1),
        (abi::EVENT, abi::OUTPUT, 1),
        (2, abi::OUTPUT, 0),
    ];
    let activate = host.component.table.activate_bus.expect("a component");
    for (media, direction, buses) in kinds {
        // SAFETY: the plugin's function, with its own pointer.
        assert_eq!(unsafe { count(host.component.raw, media, direction) }, buses);
        for place in [-1, 0, 1] {
            let there = place == 0 && buses == 1;
            let info = bus(&host, media, direction, place);
            assert_eq!(info.is_ok(), there);
            if let Ok(info) = info {
                assert_eq!((info.media_type, info.direction), (media, direction));
                assert_eq!((info.bus_type, info.flags), (abi::MAIN, abi::DEFAULT_ACTIVE));
            }
            // SAFETY: as above.
            let result = unsafe { activate(host.component.raw, media, direction, place, 1) };
            assert_eq!(result == abi::OK, there);
        }
    }
    let named = |media, direction| {
        let info = bus(&host, media, direction, 0).expect("a bus");
        (string(&info.name), info.channel_count)
    };
    assert_eq!(named(abi::AUDIO, abi::OUTPUT), ("Output".to_owned(), 2));
    assert_eq!(named(abi::EVENT, abi::INPUT), ("Notes".to_owned(), 16));
    assert_eq!(named(abi::EVENT, abi::OUTPUT), ("Dumps".to_owned(), 16));
    let (mono, stereo) = (abi::SPEAKER_MONO, abi::SPEAKER_STEREO);
    assert_eq!(speakers(&host), stereo);
    assert_eq!(arranged(&host, &mut [], &mut [stereo]), abi::OK);
    for (inputs, outputs) in [
        (&mut [][..], &mut [mono][..]),
        (&mut [], &mut []),
        (&mut [], &mut [stereo, stereo]),
        (&mut [stereo], &mut [stereo]),
    ] {
        assert_eq!(arranged(&host, inputs, outputs), abi::FALSE);
    }
    let sizes = host.processor.table.can_process_sample_size.expect("a processor");
    // SAFETY: the plugin's function, with its own pointer.
    let sizes = [0, 1, 2].map(|size| unsafe { sizes(host.processor.raw, size) });
    assert_eq!(sizes, [abi::OK, abi::OK, abi::FALSE]);
    let tail = host.processor.table.get_tail_samples.expect("a processor");
    // SAFETY: as above.
    assert_eq!(unsafe { tail(host.processor.raw) }, u32::MAX);
    // SAFETY: as above.
    let needs = unsafe { query(host.component.raw, &abi::IPROCESS_CONTEXT_REQUIREMENTS) }.expect("an interface");
    // SAFETY: the interface of that identifier.
    let vtbl = unsafe { needs.cast::<abi::IProcessContextRequirements>().read() }.vtbl;
    // SAFETY: as above.
    let get = unsafe { vtbl.read() }
        .get_process_context_requirements
        .expect("a table");
    // SAFETY: as above.
    assert_eq!(unsafe { get(needs) }, 1 << 1, "the continuous count of samples");
    // SAFETY: as above, of which the host is a holder.
    unsafe { release(needs) };
    // No controller of another class, no way of use, and the notes' way to the output.
    let class = host.component.table.get_controller_class_id.expect("a component");
    // SAFETY: as above, with room for an identifier.
    let class = written::<Tuid>(|id| unsafe { class(host.component.raw, id.cast()) });
    assert_eq!(class.err(), Some(abi::NOT_IMPLEMENTED));
    let mode = host.component.table.set_io_mode.expect("a component");
    // SAFETY: as above.
    assert_eq!(unsafe { mode(host.component.raw, 0) }, abi::NOT_IMPLEMENTED);
    let route = host.component.table.get_routing_info.expect("a component");
    let mut from = abi::RoutingInfo {
        media_type: abi::EVENT,
        bus_index: 0,
        channel: 3,
    };
    // SAFETY: as above, with what is asked of and room for an answer.
    let to = written::<abi::RoutingInfo>(|to| unsafe { route(host.component.raw, &raw mut from, to) });
    let to = to.expect("a way");
    assert_eq!((to.media_type, to.bus_index, to.channel), (abi::AUDIO, 0, -1));
}

#[test]
fn the_output_comes_one_sample_later_than_the_engine_s() {
    let host = Host::new();
    let hosted = Plugin::new();
    for rate in [44_100.0, 192_000.0] {
        assert_eq!(host.setup(rate), abi::OK);
        let expected = hosted.latency_at(rate).expect("a latency") + 1;
        // A host may ask before the plugin is active, and while it is.
        assert_eq!(u64::from(host.latency()), expected);
        assert_eq!(host.set_active(true), abi::OK);
        assert_eq!(u64::from(host.latency()), expected);
        // To be active already is no error, and a rate that comes meanwhile holds from the next time on.
        assert_eq!(host.set_active(true), abi::OK);
        assert_eq!(host.setup(96_000.0), abi::OK);
        assert_eq!(u64::from(host.latency()), expected);
        assert_eq!(host.set_active(false), abi::OK);
    }
    // No rate at which there is an engine.
    assert_eq!(host.setup(-1.0), abi::OK);
    assert_ne!(host.set_active(true), abi::OK);
}

#[test]
fn a_plugin_of_one_channel_gives_one() {
    let state = with(pair(), "output.channels", Value::Choice(1));
    let mut host = Host::new();
    host.take(&state::write(&state));
    let output = bus(&host, abi::AUDIO, abi::OUTPUT, 0).expect("an output");
    assert_eq!((output.channel_count, speakers(&host)), (1, abi::SPEAKER_MONO));
    assert_eq!(arranged(&host, &mut [], &mut [abi::SPEAKER_MONO]), abi::OK);
    assert_eq!(arranged(&host, &mut [], &mut [abi::SPEAKER_STEREO]), abi::FALSE);
    assert!(host.activate(RATE));
    host.channels = 1;
    let block = host.block(&[], &[Event::on(0, -1, [0, 60], 1.0)], 3000);
    let (expected, _) = hosted(&state, &[(1, start(60, None, 1.0))], 3000);
    assert_eq!((block.channels.len(), block.silence), (1, 0b10));
    assert_one(&block.channels[0], &expected[0]);
    host.deactivate();
}

/// Every parameter of Keptone's own that a host sees of two parts.
fn parameters() -> Vec<Parameter> {
    (0..Parameter::count(Extent::new(2, 6)))
        .map(|place| Parameter::at(place, Extent::new(2, 6)).expect("a parameter"))
        .collect()
}

/// A parameter of the first part, by its name.
fn named(name: &str) -> Parameter {
    Parameter::Part(0, PartParameter::of_name(name).expect("a parameter"))
}

/// Its identifier.
fn id(name: &str) -> u32 {
    named(name).id().bits()
}

#[test]
fn a_host_sees_every_parameter() {
    let host = Host::new();
    let own = parameters();
    let count = usize::try_from(host.count()).expect("a count");
    // Beside Keptone's own those of the channels, each of 128 controllers, pressure, bend, program
    // and three registered controllers, and the one that asks for the main thread.
    assert_eq!(count, own.len() + 16 * 134 + 1);
    assert!(host.info(host.count()).is_none() && host.info(-1).is_none());
    let convert = (
        host.controller.table.normalized_param_to_plain.expect("a controller"),
        host.controller.table.plain_param_to_normalized.expect("a controller"),
    );
    for (place, &parameter) in (0..).zip(&own) {
        let info = host.info(place).expect("a parameter");
        let label = format!("{parameter:?}");
        assert_eq!(info.id, parameter.id().bits(), "{label}");
        assert_eq!(string(&info.title), parameter.name(), "{label}");
        assert_eq!(string(&info.short_title), parameter.name(), "{label}");
        assert_eq!(string(&info.units), "", "{label}");
        let (least, most) = parameter.range();
        let steps = if parameter.is_number() { 0.0 } else { most - least };
        assert!((f64::from(info.step_count) - steps).abs() < 0.5, "{label}");
        let hidden = string(&info.title).contains("upplement");
        let list = matches!(parameter.kind(), Kind::Choice(_));
        // Hidden and read alone, or to be automated, a list or none.
        let flags = if hidden {
            1 << 4 | 1 << 1
        } else {
            1 | i32::from(list) << 3
        };
        assert_eq!(info.flags, flags, "{label}");
        let expected = parameter.normalized(parameter.initial());
        assert_eq!(info.default_normalized_value.to_bits(), expected.to_bits(), "{label}");
        assert_eq!(host.value(info.id).to_bits(), expected.to_bits(), "{label}");
        for value in [0.0, 0.3, 1.0, expected] {
            let plain = parameter.plain(value);
            // SAFETY: the plugin's function, with its own pointer.
            let given = unsafe { convert.0(host.controller.raw, info.id, value) };
            // SAFETY: as above.
            let back = unsafe { convert.1(host.controller.raw, info.id, plain) };
            let expected = [plain, parameter.normalized(plain)].map(f64::to_bits);
            assert_eq!([given, back].map(f64::to_bits), expected, "{label}");
            let text = host.text(info.id, value).expect("a text");
            assert_eq!(text, parameter.text(plain), "{label}");
            let read = host.read(info.id, &text).expect("a value");
            assert_eq!(host.text(info.id, read), Some(text), "{label}");
        }
    }
    let last = host.info(host.count() - 1).expect("a parameter");
    assert_eq!((last.id, last.flags), (ATTENTION, 1 << 4 | 1 << 1));
    // One that there is not, a text that says nothing, and a value that is none.
    assert!(host.text(u32::MAX, 0.0).is_none() && host.read(u32::MAX, "1").is_none());
    assert!(host.read(id("voice.algorithm"), "none").is_none());
    assert!(host.text(id("voice.algorithm"), f64::NAN).is_none());
    assert_eq!(host.show(id("voice.algorithm"), f64::NAN), abi::INVALID_ARGUMENT);
    assert_eq!(host.show(u32::MAX, 0.0), abi::INVALID_ARGUMENT);
    assert!(host.value(u32::MAX) == 0.0 && host.value(id("part.on") | 2 << 18) == 0.0);
}

/// The parameter of a controller of a channel's, as the plugin names it.
fn assigned(host: &Host, bus: i32, channel: i16, controller: i16) -> Option<u32> {
    // SAFETY: the plugin's pointer.
    let raw = unsafe { query(host.component.raw, &abi::IMIDI_MAPPING) }.expect("an interface");
    // SAFETY: the interface of that identifier.
    let vtbl = unsafe { raw.cast::<abi::IMidiMapping>().read() }.vtbl;
    // SAFETY: as above.
    let get = unsafe { vtbl.read() }.get_midi_controller_assignment.expect("a table");
    // SAFETY: the plugin's function, with its own pointer and room for an answer.
    let id = written(|id| unsafe { get(raw, bus, channel, controller, id) });
    // SAFETY: as above, of which the host is a holder.
    unsafe { release(raw) };
    id.ok()
}

#[test]
fn midi_s_controllers_are_parameters() {
    let host = Host::new();
    let mut infos = Vec::new();
    for place in 0..host.count() {
        let info = host.info(place).expect("a parameter");
        if info.id >> 28 == 0 && info.id >> 18 > 0 {
            infos.push(info);
        }
    }
    let find = |id: u32| infos.iter().find(|info| info.id == id).expect("a parameter");
    let mut known = Vec::new();
    for channel in 0..16 {
        for controller in 0..130 {
            let id = assigned(&host, 0, channel, controller).expect("a parameter");
            assert!(!known.contains(&id));
            known.push(id);
            let info = find(id);
            // Not to be automated, and shown.
            assert_eq!((info.flags, info.step_count), (0, 0));
            let rests = match controller {
                7 | 11 => 1.0,
                129 => 0.5,
                _ => 0.0,
            };
            assert_eq!(info.default_normalized_value.to_bits(), f64::to_bits(rests));
            assert_eq!(host.value(id).to_bits(), rests.to_bits());
        }
    }
    for (bus, channel, controller) in [(1, 0, 0), (0, 16, 0), (0, -1, 0), (0, 0, 130), (0, 0, -1)] {
        assert_eq!(assigned(&host, bus, channel, controller), None);
    }
    // The same for a host that knows MIDI 2.0, in lists that it fills, and the registered ones.
    // SAFETY: the plugin's pointer.
    let raw = unsafe { query(host.component.raw, &abi::IMIDI_MAPPING2) }.expect("an interface");
    // SAFETY: the interface of that identifier.
    let vtbl = unsafe { raw.cast::<abi::IMidiMapping2>().read() }.vtbl;
    // SAFETY: as above.
    let table = unsafe { vtbl.read() };
    let (into, out) = (abi::BusDirections(abi::INPUT), abi::BusDirections(abi::OUTPUT));
    // SAFETY: the plugin's function, with its own pointer.
    let count = |direction| unsafe { table.get_num_midi1_controller_assignments.expect("a table")(raw, direction) };
    assert_eq!((count(into), count(out)), (16 * 130, 0));
    // SAFETY: as above.
    let count = |direction| unsafe { table.get_num_midi2_controller_assignments.expect("a table")(raw, direction) };
    assert_eq!((count(into), count(out)), (16 * 3, 0));
    for room in [16 * 130, 5, 3000] {
        let nothing = abi::Midi1ControllerParamIdAssignment {
            p_id: u32::MAX,
            bus_index: -1,
            channel: 99,
            controller: -1,
        };
        // With one after the host's room.
        let mut all = vec![nothing; room + 1];
        let list = abi::Midi1ControllerParamIdAssignmentList {
            count: u32::try_from(room).expect("a few"),
            map: all.as_mut_ptr(),
        };
        let get = table.get_midi1_controller_assignments.expect("a table");
        // SAFETY: the plugin's function, with its own pointer and room for so many.
        assert_eq!(unsafe { get(raw, into, &raw const list) }, abi::OK);
        // SAFETY: as above.
        assert_ne!(unsafe { get(raw, out, &raw const list) }, abi::OK);
        for (place, one) in all.iter().enumerate() {
            if place >= room.min(16 * 130) {
                assert_eq!(one.p_id, u32::MAX);
                continue;
            }
            let id = assigned(&host, one.bus_index, i16::from(one.channel), one.controller);
            assert_eq!((id, Some(known[place])), (Some(one.p_id), Some(one.p_id)));
        }
    }
    let nothing = abi::Midi2ControllerParamIdAssignment {
        p_id: u32::MAX,
        bus_index: -1,
        channel: 99,
        controller: abi::Midi2Controller { byte1: 0, byte2: 0 },
    };
    let mut all = vec![nothing; 16 * 3];
    let list = abi::Midi2ControllerParamIdAssignmentList {
        count: 16 * 3,
        map: all.as_mut_ptr(),
    };
    let get = table.get_midi2_controller_assignments.expect("a table");
    // SAFETY: the plugin's function, with its own pointer and room for so many.
    assert_eq!(unsafe { get(raw, into, &raw const list) }, abi::OK);
    for (place, one) in (0_u8..).zip(&all) {
        let number = [0, 6, 7][usize::from(place % 3)];
        assert_eq!((one.bus_index, one.channel), (0, place / 3));
        // Of the first bank, a registered one.
        assert_eq!((one.controller.byte1, one.controller.byte2), (0x80, number));
        let title = format!("Channel {} registered controller {number}", one.channel + 1);
        assert_eq!(string(&find(one.p_id).title), title);
        assert!(!known.contains(&one.p_id));
    }
    // SAFETY: as above, of which the host is a holder.
    unsafe { release(raw) };
}

/// A state of voices and names of its own, and whose first part has two operators, one modulating the
/// other, and whose notes end soon.
fn pair() -> State {
    let mut state = State::new();
    let part = &mut state.parts_mut()[0];
    for (name, value) in [
        ("voice.op2.output_level", 78.0),
        ("voice.op2.coarse", 2.0),
        ("voice.op1.eg.rate.4", 85.0),
        ("voice.op1.velocity_sensitivity", 4.0),
        ("voice.op2.velocity_sensitivity", 3.0),
        ("function.modulation_wheel.range", 99.0),
        ("function.aftertouch.range", 99.0),
        ("function.aftertouch.assign.pitch", 1.0),
        ("function.breath_controller.range", 80.0),
        ("function.breath_controller.assign.pitch", 1.0),
        ("function.foot_controller.range", 60.0),
        ("function.foot_controller.assign.pitch", 1.0),
        ("voice.pitch_sensitivity", 6.0),
        ("voice.lfo.speed", 60.0),
    ] {
        assert!(
            part.set_value(PartParameter::of_name(name).expect("a parameter"), value),
            "{name}"
        );
    }
    state
}

/// What `keptone-host` sends.
#[derive(Debug, Default)]
struct Words {
    set: Vec<(u32, u32, f64)>,
    sent: Vec<(u32, Vec<u8>)>,
}

impl Output for Words {
    fn ended(&mut self, _: u32, _: &Played) {}

    fn set(&mut self, sample: u32, parameter: Parameter, value: f64) {
        self.set
            .push((sample, parameter.id().bits(), parameter.normalized(value)));
    }

    fn renewed(&mut self, _: u32, _: usize) {}

    fn sysex(&mut self, sample: u32, _: u8, bytes: &[u8]) {
        self.sent.push((sample, bytes.to_vec()));
    }
}

/// A block that `keptone-host` renders of messages, in a state.
fn hosted(state: &State, messages: &[(u32, Message<'_>)], samples: usize) -> ([Vec<f64>; 2], Words) {
    let plugin = Plugin::new();
    plugin.load(state::write(state).as_bytes()).expect("a state");
    plugin.activate(RATE).expect("an active plugin");
    let mut channels = [vec![0.0; samples], vec![0.0; samples]];
    let mut words = Words::default();
    let [left, right] = &mut channels;
    plugin
        .process(&messages, &mut words, &mut [left, right])
        .expect("an active plugin");
    (channels, words)
}

/// Asserts that two renders are one signal, each sum of whose phases rounds apart.
#[track_caller]
fn assert_one(given: &[f64], expected: &[f64]) {
    assert_eq!(given.len(), expected.len());
    assert!(expected.iter().any(|x| x.abs() > 0.05), "a signal that is heard");
    for (n, (a, b)) in given.iter().zip(expected).enumerate() {
        assert!((a - b).abs() <= 1e-9, "sample {n}: {a} against {b}");
    }
}

/// A key.
fn key(number: u8) -> Key {
    Key::new(number).expect("a key")
}

/// A note's start.
fn start(number: u8, id: Option<u32>, velocity: f64) -> Message<'static> {
    Message::NoteOn {
        channel: 0,
        key: key(number),
        velocity: 127.0 * velocity,
        id,
        tuning: 0.0,
    }
}

/// The notes of an identifier.
fn of(id: u64) -> Notes {
    Notes {
        id: Some(id),
        ..Notes::ALL
    }
}

/// A plugin in a state, active, of which the host has been told nothing else yet.
fn active(state: &State) -> Host {
    let host = Host::new();
    host.take(&state::write(state));
    assert!(host.activate(RATE));
    host.attend(&host.block(&[], &[], 0));
    Seen::list(&host.seen().restarts);
    Seen::list(&host.seen().lists);
    host
}

/// Events, and the messages that do what they do, each at its sample.
type Case<'a> = (&'static str, Vec<Event>, Vec<(u32, Message<'a>)>);

#[test]
#[expect(clippy::too_many_lines, reason = "each event stands beside its message")]
fn every_event_does_what_its_message_does() {
    let state = pair();
    let on = |channel, number, id| Notes {
        channel: Some(channel),
        key: Some(key(number)),
        id,
        ..Notes::ALL
    };
    let expression = |notes, expression, value| Message::Expression {
        notes,
        expression,
        value,
    };
    let (dump, _) = syx::write_voice(
        &State::new().parts()[1].patch.voice,
        Channel::new(0).expect("a channel"),
        Export::default(),
    );
    let bare = &dump[1..dump.len() - 1];
    // Each with a message that does the same.
    let cases: Vec<Case<'_>> = vec![
        (
            "a release of a note by its key",
            vec![Event::off(700, -1, [0, 60])],
            vec![(701, Message::NoteOff(on(0, 60, None)))],
        ),
        (
            "a release of one of two by its identifier",
            vec![Event::on(300, 9, [0, 60], 0.5), Event::off(700, 9, [0, 60])],
            vec![
                (301, start(60, Some(9), 0.5)),
                (701, Message::NoteOff(on(0, 60, Some(9)))),
            ],
        ),
        (
            "a note a third of a semitone and a half from its key",
            vec![Event::tuned(500, 3, [0, 67], 0.25, 125.0)],
            vec![(
                501,
                Message::NoteOn {
                    channel: 0,
                    key: key(67),
                    velocity: 127.0 * 0.25,
                    id: Some(3),
                    tuning: 1.25,
                },
            )],
        ),
        (
            "the pressure of a key",
            vec![Event::pressure(400, 1, [0, 60], 0.75)],
            vec![(401, expression(on(0, 60, Some(1)), Expression::Pressure, 0.75))],
        ),
        (
            "a pressure of Keptone's own",
            vec![Event::expression(400, 100_000, 1, 0.75)],
            vec![(401, expression(of(1), Expression::Pressure, 0.75))],
        ),
        (
            "a volume, a gain four times as much",
            vec![Event::expression(400, 0, 1, 0.375)],
            vec![(401, expression(of(1), Expression::Volume, 1.5))],
        ),
        (
            "a tuning, of 240 semitones about its middle",
            vec![Event::expression(400, 2, 1, 0.5 + 0.625 / 240.0)],
            vec![(401, expression(of(1), Expression::Tuning, 0.625))],
        ),
        (
            "a vibrato",
            vec![Event::expression(400, 3, 1, 0.5)],
            vec![(401, expression(of(1), Expression::Vibrato, 0.5))],
        ),
        (
            "an expression",
            vec![Event::expression(400, 4, 1, 0.5)],
            vec![(401, expression(of(1), Expression::Expression, 0.5))],
        ),
        (
            "a brightness",
            vec![Event::expression(400, 5, 1, 0.5)],
            vec![(401, expression(of(1), Expression::Brightness, 0.5))],
        ),
        (
            "a modulation by its registered number",
            vec![Event::expression(400, 202_001, 1, 0.5)],
            vec![(401, expression(of(1), Expression::Modulation, 0.5))],
        ),
        (
            "a breath by its registered number",
            vec![Event::expression(400, 202_002, 1, 0.5)],
            vec![(401, expression(of(1), Expression::Breath, 0.5))],
        ),
        (
            "a dump, and one without its first byte and its last",
            vec![Event::sysex(400, &dump), Event::sysex(1000, bare)],
            vec![
                (401, Message::Sysex { group: 0, bytes: &dump }),
                (1001, Message::Sysex { group: 0, bytes: &dump }),
            ],
        ),
    ];
    let first = Event::on(0, 1, [0, 60], 1.0);
    let alone = hosted(&state, &[(1, start(60, Some(1), 1.0))], 3000).0;
    for (label, events, messages) in cases {
        let events = [vec![first.clone()], events].concat();
        let messages = [vec![(1, start(60, Some(1), 1.0))], messages].concat();
        let (expected, _) = hosted(&state, &messages, 3000);
        let apart = expected[0].iter().zip(&alone[0]).any(|(a, b)| (a - b).abs() > 1e-6);
        assert!(apart, "{label}: it changes nothing");
        for format in [Format::Wide, Format::Narrow] {
            let host = active(&state);
            let block = host.render(&[], &events, 3000, Terms { format, ..ANY });
            assert_eq!((block.result, block.silence), (abi::OK, 0), "{label}");
            let expected: Vec<Vec<f64>> = expected
                .iter()
                .map(|channel| match format {
                    Format::Wide => channel.clone(),
                    Format::Narrow => channel.iter().map(|&x| f64::from(narrow(x))).collect(),
                })
                .collect();
            for (given, expected) in block.channels.iter().zip(&expected) {
                assert_one(given, expected);
            }
            host.deactivate();
        }
    }
}

/// A sample in 32 bits.
#[expect(clippy::cast_possible_truncation, reason = "the nearest of 32 bits")]
#[expect(clippy::as_conversions, reason = "no other conversion rounds a binary64 to 32 bits")]
fn narrow(sample: f64) -> f32 {
    sample as f32
}

#[test]
fn what_no_host_should_send_does_nothing() {
    let state = pair();
    let mut elsewhere = Event::on(5, 2, [0, 64], 1.0);
    elsewhere.raw.bus_index = 1;
    let mut picture = Event::sysex(5, &[0xf0, 0x43, 0xf7]);
    let nothing = abi::DataEvent {
        size: 3,
        kind: abi::MIDI_SYSEX,
        bytes: ptr::null(),
    };
    let bare = Event::new(5, abi::DATA, abi::EventData { data: nothing });
    picture.raw.kind = 77;
    let events = [
        Event::on(0, 1, [0, 60], 1.0),
        elsewhere,
        bare,
        picture,
        Event::on(5, 2, [16, 60], 1.0),
        Event::on(5, 2, [-1, 60], 1.0),
        Event::on(5, 2, [0, 128], 1.0),
        Event::on(5, 2, [0, -1], 1.0),
        Event::off(5, 1, [0, 200]),
        Event::off(5, 1, [3, 60]),
        Event::expression(5, 0, -1, 0.0),
        Event::expression(5, 1, 1, 0.0),
        Event::expression(5, u32::MAX, 1, 0.0),
    ];
    let host = active(&state);
    let wild = [
        curve(u32::MAX, &[(3, 1.0)]),
        curve(id("part.on") | 2 << 18, &[(3, 0.0)]),
        curve(ATTENTION, &[(3, 0.7)]),
        curve(id("voice.op1.output_level"), &[(3, f64::NAN), (9, f64::INFINITY)]),
        curve(id("voice.op2.output_level"), &[]),
    ];
    let block = host.block(&wild, &events, 3000);
    let (expected, _) = hosted(&state, &[(1, start(60, Some(1), 1.0))], 3000);
    assert_one(&block.channels[0], &expected[0]);
    // A velocity that is none is the least, samples before the block's first or after its last are
    // these, and an expression beyond its ends is at them.
    let host = active(&state);
    let events = [
        Event::on(-7, 1, [0, 60], f32::NAN),
        Event::on(0, 2, [0, 67], 9.0),
        Event::expression(700, abi::VOLUME_TYPE, 2, 2.0),
        Event::expression(1100, abi::VOLUME_TYPE, 2, -3.0),
        Event::off(5000, 2, [0, 67]),
    ];
    let volume = |value| Message::Expression {
        notes: of(2),
        expression: Expression::Volume,
        value,
    };
    let block = host.block(&[curve(id("voice.op2.fine"), &[(-9, 0.5)])], &events, 1500);
    let messages = [
        (
            0,
            Message::Normalized {
                parameter: named("voice.op2.fine"),
                value: 0.5,
                over: None,
            },
        ),
        (0, start(60, Some(1), 0.0)),
        (1, start(67, Some(2), 1.0)),
        (701, volume(4.0)),
        (1101, volume(0.0)),
        (1500, Message::NoteOff(of(2))),
    ];
    let (expected, _) = hosted(&state, &messages, 1500);
    assert_one(&block.channels[0], &expected[0]);
}

/// The value at a sample of the straight lines from each point to the next, by their samples, the
/// first of which is held before it and the last after it.
fn along(points: &[(i64, f64)], sample: i64) -> f64 {
    let after = points.iter().position(|&(at, _)| at >= sample);
    let real = |sample: i64| f64::from(i32::try_from(sample).expect("a short curve"));
    match after {
        None => points.last().expect("a point").1,
        Some(0) => points[0].1,
        Some(place) => {
            let ((from, low), (to, high)) = (points[place - 1], points[place]);
            (real(sample - from) / real(to - from)).mul_add(high - low, low)
        }
    }
}

/// The curve as a host gives it with a block of so many samples from one on: its points there, and
/// where it moves over the block's end the value at its last sample.
fn cut(id: u32, points: &[(i64, f64)], (from, samples): (i64, i64)) -> Curve {
    let last = from + samples - 1;
    let mut given: Vec<(i32, f64)> = points
        .iter()
        .filter(|(at, _)| (from..=last).contains(at))
        .map(|&(at, value)| (i32::try_from(at - from).expect("a short block"), value))
        .collect();
    let on_its_way = points.windows(2).any(|pair| pair[0].0 < last && last < pair[1].0);
    if on_its_way {
        given.push((i32::try_from(samples - 1).expect("a short block"), along(points, last)));
    }
    Curve { id, points: given }
}

#[test]
#[expect(clippy::too_many_lines, reason = "the curves stand beside what they are as messages")]
fn a_curve_is_the_same_however_the_host_cuts_it() {
    // From where the parameters are: a hold, a fall, a hold, a jump, a fall right after it, another
    // hold and a jump at the end of what is drawn.
    let level = [
        (-1, 0.9),
        (400, 0.9),
        (1700, 0.4),
        (2300, 0.4),
        (2301, 0.8),
        (3500, 0.55),
        (4100, 0.55),
        (4101, 0.7),
    ];
    // A bend by MIDI's parameter, which is no number of a patch.
    let bend = [(-1, 0.5), (900, 0.5), (2600, 0.9), (2601, 0.2), (3900, 0.5)];
    let mut state = pair();
    let PartParameterOf(own) = PartParameterOf::of(named("voice.op2.output_level"));
    assert!(state.parts_mut()[0].set_value(own, 0.9 * 99.0));
    let targets = [(id("voice.op2.output_level"), &level[..]), (BEND, &bend[..])];
    let render = |lengths: &mut dyn FnMut() -> i64| {
        let host = active(&state);
        let (mut from, mut all) = (0, Vec::new());
        while from < 6000 {
            let samples = lengths().min(6000 - from);
            let curves = targets.map(|(id, points)| cut(id, points, (from, samples)));
            let events: Vec<Event> = [(0, 1, 60), (2000, 2, 67), (2301, 3, 72), (3000, 4, 55)]
                .iter()
                .filter(|(at, ..)| (from..from + samples).contains(at))
                .map(|&(at, id, pitch)| Event::on(i32::try_from(at - from).expect("a sample"), id, [0, pitch], 0.8))
                .collect();
            let given: Vec<Curve> = curves.into_iter().filter(|curve| !curve.points.is_empty()).collect();
            let block = host.block(&given, &events, i32::try_from(samples).expect("a short block"));
            all.extend_from_slice(&block.channels[0]);
            from += samples;
        }
        host.deactivate();
        all
    };
    let whole = render(&mut || 6000);
    for (label, sizes) in [
        ("short ones", &[64][..]),
        ("of a sample", &[1]),
        ("of many lengths", &[17, 401, 1, 2, 900, 33, 1301]),
        ("about the jump", &[2301, 1, 5000]),
        ("before the jump", &[2300, 1, 1, 5000]),
        ("about the beginning of a slope", &[401, 1, 499, 2, 6000]),
        ("before the end of a slope", &[1700, 6000]),
    ] {
        let mut place = 0;
        let cut = render(&mut || {
            place += 1;
            sizes[(place - 1) % sizes.len()]
        });
        let apart = cut
            .iter()
            .zip(&whole)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::at_least);
        assert!(apart < 1e-9, "{label}: {apart:e}");
    }
    // It is the lines that the notes follow, and the jump is a new value at its sample.
    let parameter = named("voice.op2.output_level");
    let line = |at: u32, value: f64, over: f64| {
        (
            at,
            Message::Normalized {
                parameter,
                value,
                over: Some(over),
            },
        )
    };
    let sweep = |at: u32, position: f64, over: f64| {
        (
            at,
            Message::Moved {
                channel: 0,
                moved: keptone_host::io::Moved::Bend,
                position,
                over: Some(over),
            },
        )
    };
    let mut messages = vec![
        line(0, 0.9, 401.0),
        line(401, 0.4, 1300.0),
        (
            2302,
            Message::Normalized {
                parameter,
                value: 0.8,
                over: None,
            },
        ),
        line(2302, 0.55, 1199.0),
        (
            4102,
            Message::Normalized {
                parameter,
                value: 0.7,
                over: None,
            },
        ),
        sweep(901, 0.9, 1700.0),
        (
            2602,
            Message::Moved {
                channel: 0,
                moved: keptone_host::io::Moved::Bend,
                position: 0.2,
                over: None,
            },
        ),
        sweep(2602, 0.5, 1299.0),
        (1, start(60, Some(1), 0.0)),
        (2001, start(67, Some(2), 0.0)),
        (2302, start(72, Some(3), 0.0)),
        (3001, start(55, Some(4), 0.0)),
    ];
    for (_, message) in &mut messages {
        if let Message::NoteOn { velocity, .. } = message {
            *velocity = 127.0 * f64::from(0.8_f32);
        }
    }
    messages.sort_by_key(|&(at, _)| at);
    let (expected, _) = hosted(&state, &messages, 6000);
    assert_one(&whole, &expected[0]);
}

#[test]
fn a_block_with_more_than_there_is_room_for_is_rendered_whole() {
    let state = pair();
    // A point at each sample of several curves, and many events at one sample and all over the block.
    let samples = 1500;
    let names = [
        "voice.op2.output_level",
        "voice.op2.fine",
        "voice.op1.fine",
        "voice.lfo.speed",
        "voice.op3.output_level",
        "voice.op4.output_level",
        "voice.op5.output_level",
        "voice.op6.output_level",
    ];
    let wave = |sample: i32, k: usize| {
        let turn = f64::from(sample) / (300.0 + 41.0 * f64::from(u8::try_from(k).expect("a few")));
        0.2_f64.mul_add(keptone_math::sin2pi(turn), 0.5)
    };
    let curves: Vec<Curve> = names
        .iter()
        .enumerate()
        .map(|(k, name)| Curve {
            id: id(name),
            points: (0..samples).map(|sample| (sample, wave(sample, k))).collect(),
        })
        .collect();
    let mut events = vec![Event::on(0, 1, [0, 60], 1.0)];
    events.extend((0..6000).map(|n| Event::expression(700, 0, 1, f64::from(n) / 24_000.0)));
    events.extend((0..samples).map(|n| Event::expression(n, 2, 1, 0.5 + f64::from(n) / 1e6)));
    events.sort_by_key(|event| event.raw.sample_offset);
    let host = active(&state);
    let block = host.block(&curves, &events, samples);
    // The first of each curve is a jump from rest, and every other a line of one sample.
    let mut messages: Vec<(u32, Message<'_>)> = Vec::new();
    for sample in 0..samples {
        let at = u32::try_from(sample).expect("a sample");
        for (k, name) in names.iter().enumerate() {
            messages.push((
                if sample == 0 { 1 } else { at },
                Message::Normalized {
                    parameter: named(name),
                    value: wave(sample, k),
                    over: (sample > 0).then_some(1.0),
                },
            ));
        }
        for event in events.iter().filter(|event| event.raw.sample_offset == sample) {
            let message = if event.raw.kind == abi::NOTE_ON {
                start(60, Some(1), 1.0)
            } else {
                // SAFETY: what an event of this kind holds.
                let moved = unsafe { event.raw.data.note_expression_value };
                let (expression, value) = if moved.type_id == 0 {
                    (Expression::Volume, 4.0 * moved.value)
                } else {
                    (Expression::Tuning, 240.0 * (moved.value - 0.5))
                };
                Message::Expression {
                    notes: of(1),
                    expression,
                    value,
                }
            };
            messages.push((at + 1, message));
        }
    }
    messages.sort_by_key(|&(at, message)| (at, !matches!(message, Message::Normalized { .. })));
    let (expected, _) = hosted(&state, &messages, 1500);
    assert_one(&block.channels[0], &expected[0]);
}

/// The units, by their identifiers and those of the ones in which they are.
fn units(host: &Host) -> Vec<(i32, i32, String, i32)> {
    let count = host.units.table.get_unit_count.expect("units");
    // SAFETY: the plugin's function, with its own pointer.
    let count = unsafe { count(host.units.raw) };
    let get = host.units.table.get_unit_info.expect("units");
    // SAFETY: as above, with room for an answer.
    let info = |place| written::<abi::UnitInfo>(|info| unsafe { get(host.units.raw, place, info) });
    assert!(info(-1).is_err() && info(count).is_err());
    (0..count)
        .map(|place| {
            let unit = info(place).expect("a unit");
            (unit.id, unit.parent_unit_id, string(&unit.name), unit.program_list_id)
        })
        .collect()
}

#[test]
fn a_host_finds_the_programs_of_each_channel() {
    let host = Host::new();
    let units = units(&host);
    assert_eq!(units[0], (0, -1, "Keptone".to_owned(), -1));
    let lists: Vec<(i32, i32)> = units
        .iter()
        .filter(|unit| unit.3 >= 0)
        .map(|unit| (unit.0, unit.3))
        .collect();
    assert_eq!(lists.len(), 16);
    // SAFETY: the plugin's function, with its own pointer.
    let count = unsafe { host.units.table.get_program_list_count.expect("units")(host.units.raw) };
    assert_eq!(count, 16);
    let by_bus = host.units.table.get_unit_by_bus.expect("units");
    let unit_of = |media, direction, bus, channel| {
        // SAFETY: as above, with room for an answer.
        written(|unit| unsafe { by_bus(host.units.raw, media, direction, bus, channel, unit) })
    };
    let all: Vec<abi::ParameterInfo> = (0..host.count())
        .map(|place| host.info(place).expect("a parameter"))
        .collect();
    for (channel, &(unit, list)) in (0..).zip(&lists) {
        assert_eq!(unit_of(abi::EVENT, abi::INPUT, 0, channel), Ok(unit));
        // One parameter of the unit's selects its programs, in as many steps as it has.
        let selects: Vec<&abi::ParameterInfo> = all
            .iter()
            .filter(|info| info.unit_id == unit && info.flags & 1 << 15 != 0)
            .collect();
        assert_eq!(selects.len(), 1);
        assert_eq!((selects[0].step_count, selects[0].flags), (127, 1 << 15 | 1 << 3));
        let get = host.units.table.get_program_list_info.expect("units");
        // SAFETY: as above.
        let info = written::<abi::ProgramListInfo>(|info| unsafe { get(host.units.raw, channel, info) });
        let info = info.expect("a list");
        assert_eq!((info.id, info.program_count), (list, 128));
        assert_eq!(string(&info.name), format!("Channel {} programs", channel + 1));
    }
    assert_eq!(unit_of(abi::AUDIO, abi::OUTPUT, 0, 0), Ok(0));
    assert_eq!(unit_of(abi::EVENT, abi::INPUT, 0, 16), Ok(0));
    assert!(unit_of(abi::EVENT, abi::INPUT, 1, 0).is_err());
    // Those of no channel, and what no program has.
    assert!(host.program(16, 0).is_none() && host.program(0, 128).is_none() && host.program(-1, 0).is_none());
    assert_eq!(host.program(0, 0).as_deref(), Some("(empty)"));
    // SAFETY: as above.
    let pitches = unsafe { host.units.table.has_program_pitch_names.expect("units")(host.units.raw, 0, 0) };
    assert_eq!(pitches, abi::FALSE);
    // SAFETY: as above.
    let selected = unsafe { host.units.table.get_selected_unit.expect("units")(host.units.raw) };
    // SAFETY: as above.
    let taken = unsafe { host.units.table.select_unit.expect("units")(host.units.raw, 3) };
    assert_eq!((selected, taken), (0, abi::OK));
}

/// A state whose memory holds so many voices, each with a level of its own and a name.
fn furnished(count: u8) -> State {
    let mut state = pair();
    let mut patch = state.parts()[0].patch.clone();
    for place in 0..count {
        let level = PartParameter::of_name("voice.op2.output_level").expect("a parameter");
        let number = u8::try_from(level.number()).expect("a voice's number");
        let parameter = keptone_model::voice::Parameter::new(number).expect("a parameter");
        assert!(patch.voice.set_value(parameter, f64::from(50 + place % 50)));
        patch.voice.name = Name::new(format!("音色 {place}"));
        state.memory.push(Stored::new(patch.clone()));
    }
    state
}

#[test]
fn a_program_selects_a_voice_of_its_channel_s_bank() {
    let state = furnished(200);
    let host = active(&state);
    assert_eq!(host.program(0, 7).as_deref(), Some("音色 7"));
    let programs = PROGRAMS;
    // Its text says which, by its number and its name, and reads back.
    assert_eq!(host.text(programs, 7.0 / 127.0).as_deref(), Some("8: 音色 7"));
    assert_eq!(host.read(programs, "8: 音色 7"), Some(7.0 / 127.0));
    // The bank and the program at one sample, in whatever order the host has them.
    let curves = [
        curve(programs, &[(3, 7.0 / 127.0)]),
        curve(controller(0, 32), &[(3, 1.0 / 127.0)]),
    ];
    let block = host.block(&curves, &[Event::on(3, 1, [0, 60], 1.0)], 2000);
    // The voice 135 of the memory, from the note's start on.
    let messages = [
        (
            4,
            Message::Midi {
                group: 0,
                bytes: [0xb0, 32, 1],
            },
        ),
        (
            4,
            Message::Midi {
                group: 0,
                bytes: [0xc0, 7, 0],
            },
        ),
        (4, start(60, Some(1), 1.0)),
    ];
    let (expected, _) = hosted(&state, &messages, 2000);
    assert_one(&block.channels[0], &expected[0]);
    // The host is told that the names are others now, and that values are.
    assert!(host.attend(&block));
    assert_eq!(
        Seen::list(&host.seen().lists),
        (0..16).map(|list| (list, -1)).collect::<Vec<_>>()
    );
    assert_eq!(Seen::list(&host.seen().restarts), [abi::PARAM_VALUES_CHANGED]);
    assert_eq!(host.program(0, 7).as_deref(), Some("音色 135"));
    assert_eq!(host.program(0, 72).as_deref(), Some("(empty)"));
    assert_eq!(host.program(1, 7).as_deref(), Some("音色 7"));
    let level = named("voice.op2.output_level");
    assert!((host.value(level.id().bits()) - level.normalized(50.0 + 35.0)).abs() < 1e-15);
    host.deactivate();
    // Of performances, where program changes select from those.
    let mut state = state;
    state.system.program_select = ProgramSelect::Performance;
    host.take(&state::write(&state));
    assert_eq!(host.program(0, 7).as_deref(), Some("(empty)"));
}

/// The points of a controller's messages as the format has them where it goes from one position to another by
/// way of those between: each a jump, of the value until then and the new one, from where it rests at the start.
fn jumps(messages: &Curve) -> Curve {
    let mut value = match messages.id & 0xfff {
        7 | 11 => 1.0,
        0x81 => 0.5,
        1 | 0x80 => 0.0,
        _ => return messages.clone(),
    };
    let points = messages.points.iter().flat_map(|&(at, to)| {
        let before = core::mem::replace(&mut value, to);
        [(at - 1, before), (at, to)]
    });
    curve(messages.id, &points.collect::<Vec<_>>())
}

#[test]
fn midi_s_controllers_move_what_their_messages_move() {
    let state = pair();
    let midi = |at: u32, bytes: [u8; 3]| (at, Message::Midi { group: 0, bytes });
    // Each byte of a value as the host has it, by the number of MIDI's that it is.
    let seven = |byte: u8| f64::from(byte) / 127.0;
    let at = |number: u32, sample: i32, value: f64| curve(controller(0, number), &[(sample, value)]);
    let cases = [
        (
            "the modulation wheel, twice",
            vec![curve(controller(0, 1), &[(200, seven(90)), (1400, seven(10))])],
            vec![midi(201, [0xb0, 1, 90]), midi(1401, [0xb0, 1, 10])],
        ),
        (
            "the pressure",
            vec![at(128, 200, seven(64))],
            vec![midi(201, [0xd0, 64, 0])],
        ),
        (
            "the volume and the expression",
            vec![at(7, 200, seven(30)), at(11, 500, seven(77))],
            vec![midi(201, [0xb0, 7, 30]), midi(501, [0xb0, 11, 77])],
        ),
        (
            "the pedal",
            vec![curve(controller(0, 64), &[(100, 1.0), (2000, 0.0)])],
            vec![midi(101, [0xb0, 64, 127]), midi(2001, [0xb0, 64, 0])],
        ),
        (
            "the bend's range by a registered parameter, all of it at one sample",
            vec![
                // The data's bytes before what they are of, as a host may well have them.
                at(6, 50, seven(12)),
                at(38, 50, seven(0)),
                at(100, 50, seven(0)),
                at(101, 50, seven(0)),
                at(129, 300, 1.0),
            ],
            vec![
                midi(51, [0xb0, 101, 0]),
                midi(51, [0xb0, 100, 0]),
                midi(51, [0xb0, 6, 12]),
                midi(51, [0xb0, 38, 0]),
                midi(301, [0xe0, 127, 127]),
            ],
        ),
        (
            "two of them at one sample, one after the other",
            vec![
                curve(controller(0, 6), &[(50, seven(12)), (50, seven(5))]),
                curve(controller(0, 100), &[(50, seven(0)), (50, seven(1))]),
                curve(controller(0, 101), &[(50, seven(0)), (50, seven(0))]),
                at(129, 300, 1.0),
            ],
            vec![
                midi(51, [0xb0, 101, 0]),
                midi(51, [0xb0, 100, 0]),
                midi(51, [0xb0, 6, 12]),
                midi(301, [0xe0, 127, 127]),
            ],
        ),
        (
            "every note off",
            vec![at(123, 900, 0.0)],
            vec![midi(901, [0xb0, 123, 0])],
        ),
    ];
    let events = [Event::on(0, 1, [0, 60], 1.0), Event::off(1500, 1, [0, 60])];
    let notes = [(1, start(60, Some(1), 1.0)), (1501, Message::NoteOff(of(1)))];
    let alone = hosted(&state, &notes, 3000).0;
    for (label, curves, messages) in cases {
        let mut messages = [notes.to_vec(), messages].concat();
        messages.sort_by_key(|&(at, _)| at);
        let (expected, words) = hosted(&state, &messages, 3000);
        assert!(
            expected[0].iter().zip(&alone[0]).any(|(a, b)| (a - b).abs() > 1e-6),
            "{label}"
        );
        // From a host that keeps to the format, and from one that gives a point for each message alone.
        for curves in [curves.iter().map(jumps).collect(), curves] {
            let host = active(&state);
            let block = host.block(&curves, &events, 3000);
            assert_one(&block.channels[0], &expected[0]);
            // The parts' own parameters go with them, which the host is told, each at its sample.
            for &(at, id, value) in &words.set {
                let sample = i32::try_from(at - 1).expect("a sample");
                let curve = block.changes.iter().find(|curve| curve.id == id).expect("a curve");
                assert!(
                    curve.points.contains(&(sample, value)),
                    "{label}: {curve:?} at {sample}"
                );
            }
            // Which is all that there is to say of them.
            assert!(!host.attend(&block), "{label}");
            host.deactivate();
        }
    }
}

#[test]
fn a_controller_s_curve_is_told_as_that_of_what_it_moves() {
    // As messages, and as a curve, which has a point where it begins to move.
    for begins in [&[][..], &[(9, 1.0)], &[(9, 0.0)]] {
        let host = active(&pair());
        let volume = [(99, 0.9), (300, 0.25), (301, 0.75), (390, 0.5)];
        let time = [(50, 0.5), (399, 0.25)];
        let curves = [
            curve(controller(0, 7), &[begins, &volume].concat()),
            curve(controller(0, 5), &[begins, &time].concat()),
        ];
        let block = host.block(&curves, &[], 400);
        let mut told = block.changes;
        told.retain(|curve| curve.id != ATTENTION);
        told.sort_by_key(|curve| curve.id);
        let moved = |name: &str, points: &[(i32, f64)]| {
            // What it is at already it is not told.
            let begins = begins
                .iter()
                .filter(|&&(_, value)| (value > 0.5) != (name == "controller.volume"));
            curve(id(name), &begins.chain(points).copied().collect::<Vec<_>>())
        };
        let expected = [
            moved("function.portamento_time", &time),
            moved("controller.volume", &volume),
        ];
        assert_eq!(told, expected, "{begins:?}");
    }
}

#[test]
fn a_registered_controller_of_midi_2_0_s_is_one_value() {
    let state = pair();
    let host = active(&state);
    // A bend's range of 12 semitones and a half, in the 7 and 7 highest of 32 bits.
    let data = 12_u32 << 25 | 50 << 18;
    let block = host.block(
        &[
            curve(REGISTERED, &[(10, f64::from(data) / f64::from(u32::MAX))]),
            curve(BEND, &[(299, 0.5), (300, 1.0)]),
        ],
        &[Event::on(0, 1, [0, 60], 1.0)],
        3000,
    );
    let messages = [
        (1, start(60, Some(1), 1.0)),
        (
            11,
            Message::Packet([u32::from_be_bytes([0x40, 0x20, 0, 0]), data, 0, 0]),
        ),
        (
            301,
            Message::Packet([u32::from_be_bytes([0x40, 0xe0, 0, 0]), u32::MAX, 0, 0]),
        ),
    ];
    let (expected, _) = hosted(&state, &messages, 3000);
    assert_one(&block.channels[0], &expected[0]);
}

#[test]
fn a_request_is_answered_with_a_dump() {
    let state = furnished(3);
    let host = active(&state);
    let request = syx::write_request(Channel::new(0).expect("a channel"), Requested::Voice);
    let block = host.block(&[], &[Event::sysex(5, &request)], 64);
    assert_eq!(block.sent, []);
    // The host is asked for the main thread, once with every block until that has come, each time by another
    // value, since a host may pass one that it has seen over.
    let asked = |block: &Block| {
        let curve = block
            .changes
            .iter()
            .find(|curve| curve.id == ATTENTION)
            .expect("it is asked");
        let last = i32::try_from(block.channels[0].len() - 1).expect("a short block");
        assert_eq!((curve.points.len(), curve.points[0].0), (1, last));
        curve.points[0].1
    };
    // The second is as long as several of the pieces in which the plugin renders one.
    let again = host.block(&[], &[], 2500);
    assert!((asked(&block) - asked(&again)).abs() > 1e-6);
    assert!(host.attend(&again));
    let answered = host.block(&[], &[], 64);
    let (voice, _) = syx::write_voice(
        &state.parts()[0].patch.voice,
        Channel::new(0).expect("a channel"),
        Export::default(),
    );
    assert_eq!(answered.sent, [(0, voice)]);
    // The answer goes back to the main thread with the next block, and then nothing is asked any longer.
    let after = host.block(&[], &[], 64);
    assert!(after.sent.is_empty() && host.attend(&after));
    assert_eq!(host.block(&[], &[], 64).changes, []);
}

#[test]
fn a_host_without_room_is_told_to_ask() {
    let state = pair();
    let level = id("controller.modulation_wheel");
    for room in [None, Some(0), Some(1)] {
        let host = active(&state);
        let terms = Terms {
            format: Format::Wide,
            room,
        };
        // A wheel and a pressure, which move two of the parts' own parameters in each of two parts.
        let curves = [curve(controller(0, 1), &[(2, 0.5)]), curve(PRESSURE, &[(2, 0.25)])];
        let block = host.render(&curves, &[], 16, terms);
        assert_eq!(block.result, abi::OK);
        assert_eq!(block.changes.len(), room.unwrap_or(0));
        // With the next that has room the main thread is asked for.
        let next = host.block(&[], &[], 16);
        assert_eq!(next.changes.len(), 1);
        assert_eq!(Seen::list(&host.seen().restarts), []);
        assert!(host.attend(&next));
        assert_eq!(Seen::list(&host.seen().restarts), [abi::PARAM_VALUES_CHANGED]);
        assert!((host.value(level) - 0.5).abs() < 1e-15);
        host.deactivate();
    }
}

/// The supplement of a dump that the seeds of the reader's fuzzing hold.
fn supplement() -> Supplement {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/syx/supplement.syx");
    let bytes = std::fs::read(path).expect("a seed");
    let found = syx::read(&bytes, Options::default()).find_map(|message| match message.result {
        Ok(Sysex::Dump(dump)) => match dump.content {
            Content::Supplement(found) => Some(*found),
            _ => None,
        },
        _ => None,
    });
    found.expect("a supplement")
}

#[test]
fn what_changes_is_told_to_the_host() {
    let host = Host::new();
    let restarts = || Seen::list(&host.seen().restarts);
    // A state with a supplement, one channel and three parts, while the plugin is not active.
    let mut other = with(pair(), "part.count", Value::Integer(3));
    other = with(other, "output.channels", Value::Choice(1));
    let mut patch = other.parts()[0].patch.clone();
    patch.supplement = Some(supplement());
    assert!(other.set_patch(0, patch));
    host.take(&state::write(&other));
    assert_eq!(
        restarts(),
        [abi::PARAM_VALUES_CHANGED | abi::PARAM_TITLES_CHANGED | abi::IO_CHANGED]
    );
    assert_eq!(Seen::list(&host.seen().lists).len(), 16);
    assert_eq!(
        host.count(),
        i32::try_from(Parameter::count(Extent::new(3, 6)) + 16 * 134 + 1).expect("a few")
    );
    let of_a_supplement = PartParameter::of_name("supplement.op1.amplitude_sensitivity")
        .or_else(|| PartParameter::all(6).find(|parameter| parameter.name().starts_with("supplement.")));
    let shown = Parameter::Part(0, of_a_supplement.expect("a parameter")).id().bits();
    let flags = |id: u32| {
        let info = (0..host.count()).find_map(|place| host.info(place).filter(|info| info.id == id));
        info.expect("a parameter").flags & 1 << 4
    };
    assert_eq!((flags(shown), flags(shown | 1 << 18)), (0, 1 << 4));
    // While it is active another count of channels asks for a restart, and is there after it.
    assert!(host.activate(RATE));
    host.take(&state::write(&pair()));
    assert_eq!(
        restarts(),
        [abi::PARAM_VALUES_CHANGED | abi::LATENCY_CHANGED | abi::IO_CHANGED | abi::PARAM_TITLES_CHANGED]
    );
    assert_eq!(speakers(&host), abi::SPEAKER_MONO);
    host.deactivate();
    assert_eq!((restarts(), speakers(&host)), (vec![], abi::SPEAKER_STEREO));
    assert!(host.activate(RATE));
    // What the host has seen otherwise it hears with the next word of its own.
    assert_eq!(host.show(id("voice.feedback"), 0.5), abi::OK);
    assert_eq!(restarts(), [abi::PARAM_TITLES_CHANGED | abi::IO_CHANGED]);
    // A setting that asks for a restart alone.
    host.take(&state::write(&with(pair(), "voice.count", Value::Integer(3))));
    assert_eq!(restarts(), [abi::PARAM_VALUES_CHANGED | abi::LATENCY_CHANGED]);
    host.deactivate();
    // More operators in as many parts, and six again.
    for (operators, count) in [(9, 9), (6, 6)] {
        host.take(&state::write(&with(
            pair(),
            "graph.operators",
            Value::Integer(operators),
        )));
        assert_eq!(restarts(), [abi::PARAM_VALUES_CHANGED | abi::PARAM_TITLES_CHANGED]);
        let own = Parameter::count(Extent::new(2, count));
        assert_eq!(host.count(), i32::try_from(own + 16 * 134 + 1).expect("a few"));
    }
    // A state that says what it is already.
    assert!(host.activate(RATE));
    host.show(0, 0.5);
    restarts();
    Seen::list(&host.seen().lists);
    assert_eq!(Seen::taken(&host.seen().dirty), 0);
    // The dump of a bank, by which the state is another though no parameter is.
    let voices: Vec<_> = furnished(32)
        .memory
        .iter()
        .map(|stored| stored.value().voice.clone())
        .collect();
    let voices: &[_; 32] = voices.first_chunk().expect("32 voices");
    let (bank, _) = syx::write_bank(voices, Channel::new(0).expect("a channel"), Export::default());
    let block = host.block(&[], &[Event::sysex(0, &bank)], 64);
    assert!(host.attend(&block));
    assert_eq!(Seen::taken(&host.seen().dirty), 1);
    assert_eq!(Seen::list(&host.seen().lists).len(), 16);
    host.deactivate();
    // A host that has no more than the first interface, and one that has none.
    let host = Host::with(false);
    host.take(&state::write(&other));
    assert_eq!(Seen::list(&host.seen().restarts).len(), 1);
    assert_eq!(Seen::list(&host.seen().lists), []);
    host.meet(false);
    host.take(&state::write(&pair()));
    assert_eq!(Seen::list(&host.seen().restarts), []);
}

/// A host that takes the word for another latency for that alone, as Ardour and Qtractor do, goes on as it was; and a
/// second of blocks later it is asked to make the plugin anew, which those take for what the first word was to have done.
#[test]
fn a_host_that_does_not_activate_the_plugin_again_is_asked_by_another_word() {
    let host = Host::new();
    let restarts = || Seen::list(&host.seen().restarts);
    let take = |voices| {
        host.take(&state::write(&with(pair(), "voice.count", Value::Integer(voices))));
        assert_eq!(restarts(), [abi::PARAM_VALUES_CHANGED | abi::LATENCY_CHANGED]);
    };
    // So many samples of blocks, with the host's main thread heeding whatever they ask for.
    let render = |samples: i32| {
        for _ in 0..samples / 480 {
            host.attend(&host.block(&[], &[], 480));
        }
    };
    assert!(host.activate(48_000.0));
    restarts();
    take(3);
    render(47_520);
    assert_eq!(restarts(), []);
    render(480);
    assert_eq!(restarts(), [abi::RELOAD_COMPONENT]);
    // Once.
    render(96_000);
    assert_eq!(restarts(), []);
    // The next setting is waited for as long again, from the last one on.
    take(4);
    render(40_000);
    take(5);
    render(47_520);
    assert_eq!(restarts(), []);
    render(960);
    assert_eq!(restarts(), [abi::RELOAD_COMPONENT]);
    // Nothing waits where the host has done it, or where the settings are those again by which the plugin plays.
    take(6);
    host.deactivate();
    assert!(host.activate(48_000.0));
    // And nothing of that wait goes on, by which the next one would be over as it begins.
    for _ in 0..100 {
        host.block(&[], &[], 480);
    }
    take(7);
    host.take(&state::write(&with(pair(), "voice.count", Value::Integer(6))));
    assert_eq!(restarts(), [abi::PARAM_VALUES_CHANGED]);
    render(96_000);
    assert_eq!(restarts(), []);
    host.deactivate();
}

#[test]
fn a_state_goes_through_streams_of_any_kind() {
    let state = furnished(9);
    let text = state::write(&state);
    let host = Host::new();
    for (piece, end) in [(1 << 20, abi::OK), (7, abi::FALSE), (4096, abi::INTERNAL_ERROR)] {
        assert!(host.load(text.as_bytes(), piece, usize::MAX, end), "{piece}");
        assert_eq!(
            host.save(piece, usize::MAX).as_deref(),
            Some(text.as_bytes()),
            "{piece}"
        );
    }
    // One that is none, one that ends too soon, and one that takes no more.
    assert!(!host.load(b"{}", 100, usize::MAX, abi::OK));
    assert!(!host.load(text.as_bytes(), 100, 1000, abi::OK));
    assert!(host.save(100, 1000).is_none());
    assert_eq!(host.save(1 << 20, usize::MAX).as_deref(), Some(text.as_bytes()));
    // SAFETY: the plugin's function, with its own pointer and no stream.
    let none = unsafe { host.component.table.set_state.expect("a component")(host.component.raw, ptr::null_mut()) };
    assert_eq!(none, abi::INVALID_ARGUMENT);
    // SAFETY: as above.
    let none = unsafe { host.component.table.get_state.expect("a component")(host.component.raw, ptr::null_mut()) };
    assert_ne!(none, abi::OK);
    // The controller has nothing of its own to take or to give.
    let table = host.controller.table;
    for call in [table.set_component_state, table.set_state, table.get_state] {
        // SAFETY: as above.
        let result = unsafe { call.expect("a controller")(host.controller.raw, ptr::null_mut()) };
        assert_eq!(result, abi::OK);
    }
    let view = table.create_view.expect("a controller");
    // SAFETY: the plugin's function, with its own pointer and a name.
    assert!(unsafe { view(host.controller.raw, c"another".as_ptr()) }.is_null());
}

#[test]
fn a_value_that_the_controller_is_told_is_not_what_sounds() {
    let state = pair();
    let host = active(&state);
    let level = id("voice.op2.output_level");
    let before = host.value(level);
    // The controller shows it, and the processor has what the blocks bring.
    assert_eq!(host.show(level, 0.25), abi::OK);
    assert_eq!(host.value(level).to_bits(), 0.25_f64.to_bits());
    let block = host.block(&[], &[Event::on(0, 1, [0, 60], 1.0)], 2000);
    let (expected, _) = hosted(&state, &[(1, start(60, Some(1), 1.0))], 2000);
    assert_one(&block.channels[0], &expected[0]);
    host.block(&[curve(level, &[(0, 0.5)])], &[], 64);
    assert!((host.value(level) - 0.5).abs() < 1e-15);
    // It is told after the block before, whatever of that the main thread has not seen yet.
    host.block(&[curve(level, &[(0, 0.625)])], &[], 64);
    assert_eq!(host.show(level, 0.75), abi::OK);
    assert_eq!(host.value(level).to_bits(), 0.75_f64.to_bits());
    // The number that the host was given for a value does not change it, by whatever its way rounds.
    let saved = || host.save(1 << 20, usize::MAX).expect("a state");
    host.block(&[curve(level, &[(0, before)])], &[], 64);
    let (now, shown) = (saved(), host.value(level));
    host.block(&[curve(level, &[(5, shown)])], &[], 64);
    assert_eq!(saved(), now);
    // One of MIDI's is what the host has said of it.
    assert_eq!(host.show(controller(5, 74), 0.3), abi::OK);
    assert_eq!(host.value(controller(5, 74)).to_bits(), 0.3_f64.to_bits());
    assert_eq!(host.value(controller(6, 74)).to_bits(), 0.0_f64.to_bits());
    for (beyond, end) in [(7.0, 1.0_f64), (-0.5, 0.0)] {
        assert_eq!(host.show(controller(5, 74), beyond), abi::OK);
        assert_eq!(host.value(controller(5, 74)).to_bits(), end.to_bits());
    }
    host.deactivate();
    // While the plugin is not active what the controller is told is the value.
    assert_eq!(host.show(level, 0.75), abi::OK);
    assert!(host.activate(RATE));
    let block = host.block(&[], &[Event::on(0, 1, [0, 60], 1.0)], 2000);
    let parameter = named("voice.op2.output_level");
    let mut louder = pair();
    let PartParameterOf(own) = PartParameterOf::of(parameter);
    assert!(louder.parts_mut()[0].set_value(own, parameter.plain(0.75)));
    let (expected, _) = hosted(&louder, &[(1, start(60, Some(1), 1.0))], 2000);
    assert_one(&block.channels[0], &expected[0]);
}

/// What of a part a parameter is.
struct PartParameterOf(PartParameter);

impl PartParameterOf {
    fn of(parameter: Parameter) -> Self {
        match parameter {
            Parameter::Part(_, own) => Self(own),
            _ => panic!("a part's"),
        }
    }
}

#[test]
fn a_block_without_samples_brings_values() {
    let state = pair();
    let host = active(&state);
    let level = id("voice.op2.output_level");
    // By a jump and by a line, which has no samples to go along.
    let empty = host.block(
        &[curve(level, &[(0, 0.3)]), curve(controller(0, 1), &[(0, 0.5)])],
        &[],
        0,
    );
    assert_eq!(empty.channels, vec![Vec::<f64>::new(); 2]);
    assert!((host.value(level) - 0.3).abs() < 1e-15);
    let block = host.block(&[], &[Event::on(0, 1, [0, 60], 1.0)], 2000);
    let messages = [
        (
            0,
            Message::Normalized {
                parameter: named("voice.op2.output_level"),
                value: 0.3,
                over: None,
            },
        ),
        (
            0,
            Message::Moved {
                channel: 0,
                moved: keptone_host::io::Moved::Controller(1),
                position: 0.5,
                over: None,
            },
        ),
        (1, start(60, Some(1), 1.0)),
    ];
    let (expected, _) = hosted(&state, &messages, 2000);
    assert_one(&block.channels[0], &expected[0]);
}

#[test]
fn silence_is_told_of_each_channel() {
    let host = active(&pair());
    assert_eq!(host.block(&[], &[], 256).silence, 0b11);
    let block = host.block(&[], &[Event::on(100, 1, [0, 60], 1.0)], 2000);
    assert_eq!(block.silence, 0);
    host.reset();
    assert_eq!(host.block(&[], &[], 256).silence, 0b11);
    // A block in whose midst a note comes to its end is not silent, though its last samples are.
    let mut ending = 0;
    for release in [0, 600, 1200, 1800] {
        host.block(&[], &[Event::on(0, 1, [0, 60], 1.0)], 2000);
        host.block(&[], &[Event::off(release, 1, [0, 60])], 2500);
        for block in (0..20).map(|_| host.block(&[], &[], 2500)) {
            let [heard, silent] = [&block.channels[0][..], &block.channels[0][2400..]]
                .map(|samples| samples.iter().any(|&sample| sample != 0.0));
            assert_eq!(block.silence, if heard { 0 } else { 0b11 });
            ending += u32::from(heard && !silent);
        }
    }
    assert!(ending > 0);
    // A host that has no output for it, or no list, is given what there is.
    let mut data = abi::ProcessData {
        process_mode: 0,
        symbolic_sample_size: abi::SAMPLE_64,
        num_samples: 64,
        num_inputs: 0,
        num_outputs: 0,
        inputs: ptr::null_mut(),
        outputs: ptr::null_mut(),
        input_parameter_changes: ptr::null_mut(),
        output_parameter_changes: ptr::null_mut(),
        input_events: ptr::null_mut(),
        output_events: ptr::null_mut(),
        process_context: ptr::null_mut(),
    };
    let mut channels: [*mut c_void; 2] = [ptr::null_mut(); 2];
    let mut bus = abi::AudioBusBuffers {
        num_channels: 2,
        silence_flags: 0,
        channel_buffers: ptr::null_mut(),
    };
    let process = host.processor.table.process.expect("a processor");
    for (outputs, buffers) in [(0, 0), (1, 0), (1, 1)] {
        bus.channel_buffers = if buffers == 0 {
            ptr::null_mut()
        } else {
            channels.as_mut_ptr()
        };
        data.num_outputs = outputs;
        data.outputs = if outputs == 0 { ptr::null_mut() } else { &raw mut bus };
        // SAFETY: the plugin's function, with its own pointer and a block that has nothing else.
        assert_eq!(unsafe { process(host.processor.raw, &raw mut data) }, abi::OK);
    }
    // SAFETY: as above, without a block.
    let none = unsafe { process(host.processor.raw, ptr::null_mut()) };
    assert_eq!(none, abi::INVALID_ARGUMENT);
    host.deactivate();
    // One that is not active renders none.
    // SAFETY: as above.
    assert_ne!(unsafe { process(host.processor.raw, &raw mut data) }, abi::OK);
    assert_eq!(host.seen().dirty.load(Ordering::Relaxed), 0);
}

#[test]
fn the_time_for_which_a_host_does_not_call_goes_by() {
    // An LFO that no key starts anew, slow enough that what a note is given hangs on when it comes.
    let mut state = pair();
    for (name, value) in [
        ("voice.lfo.sync", 0.0),
        ("voice.lfo.speed", 5.0),
        ("voice.lfo.pitch_depth", 99.0),
        ("voice.pitch_sensitivity", 7.0),
    ] {
        let parameter = PartParameter::of_name(name).expect(name);
        assert!(state.parts_mut()[0].set_value(parameter, value), "{name}");
    }
    let render = |blocks: &dyn Fn(&Host)| {
        let host = active(&state);
        host.time.set(Some(5000));
        host.block(&[], &[], 64);
        blocks(&host);
        host.block(&[], &[Event::on(0, 1, [0, 60], 1.0)], 3000).channels[0].clone()
    };
    let silent = render(&|host| {
        for _ in 0..100 {
            host.block(&[], &[], 300);
        }
    });
    let slept = render(&|host| host.sleep(30_000));
    assert_one(&slept, &silent);
    let at_once = render(&|_| {});
    assert!(at_once.iter().zip(&silent).any(|(a, b)| (a - b).abs() > 1e-3));
    // A host that counts no longer says nothing of it.
    assert_one(&render(&|host| host.time.set(None)), &at_once);
}

/// The table of the plugin's expressions of notes.
fn expressions(host: &Host) -> Face<abi::INoteExpressionControllerVtbl> {
    // SAFETY: the plugin's pointer.
    let raw = unsafe { query(host.component.raw, &abi::INOTE_EXPRESSION_CONTROLLER) }.expect("an interface");
    // SAFETY: the interface of that identifier.
    let vtbl = unsafe { raw.cast::<abi::INoteExpressionController>().read() }.vtbl;
    // SAFETY: as above.
    let table = unsafe { vtbl.read() };
    Face { raw, table }
}

#[test]
fn notes_have_their_expressions() {
    let host = Host::new();
    let Face { raw, table } = expressions(&host);
    let count = table.get_note_expression_count.expect("a table");
    // SAFETY: the plugin's function, with its own pointer.
    let count = |bus, channel| unsafe { count(raw, bus, channel) };
    assert_eq!([count(0, 0), count(0, 15), count(0, 16), count(1, 0)], [8, 8, 0, 0]);
    let get = table.get_note_expression_info.expect("a table");
    // SAFETY: as above, with room for an answer.
    let info = |place| written::<abi::NoteExpressionTypeInfo>(|info| unsafe { get(raw, 0, 0, place, info) });
    assert!(info(-1).is_err() && info(8).is_err());
    let all: Vec<abi::NoteExpressionTypeInfo> = (0..8).map(|place| info(place).expect("an expression")).collect();
    let types: Vec<(u32, String, f64)> = all
        .iter()
        .map(|info| (info.type_id, string(&info.title), info.value_desc.default_value))
        .collect();
    assert_eq!(
        types,
        [
            (0, "Volume", 0.25),
            (2, "Tuning", 0.5),
            (3, "Vibrato", 0.0),
            (4, "Expression", 0.0),
            (5, "Brightness", 0.0),
            (100_000, "Pressure", 0.0),
            (202_001, "Modulation", 0.0),
            (202_002, "Breath", 0.0),
        ]
        .map(|(id, name, rests)| (id, name.to_owned(), rests))
    );
    for info in &all {
        let ends = (
            info.value_desc.minimum,
            info.value_desc.maximum,
            info.value_desc.step_count,
        );
        assert_eq!(ends, (0.0, 1.0, 0));
        assert_eq!((info.unit_id, info.associated_parameter_id), (-1, u32::MAX));
        assert_eq!(info.flags, i32::from(info.type_id == 2));
    }
    let to_text = table.get_note_expression_string_by_value.expect("a table");
    let shown = |type_id, value| {
        // SAFETY: as above, with room for 128 units.
        let text = written::<abi::String128>(|text| unsafe { to_text(raw, 0, 0, type_id, value, text.cast()) });
        text.ok().map(|text| string(&text))
    };
    assert_eq!(shown(0, 0.25).as_deref(), Some("0"));
    assert_eq!(shown(0, 0.5).as_deref(), Some("6.021"));
    assert_eq!(shown(2, 0.525).as_deref(), Some("6"));
    assert_eq!(shown(5, 0.5).as_deref(), Some("0.5"));
    assert!(shown(1, 0.5).is_none() && shown(0, f64::NAN).is_none());
    let to_value = table.get_note_expression_value_by_string.expect("a table");
    for type_id in [0, 2, 3, 4, 5, 100_000, 202_001, 202_002] {
        for value in [0.0, 0.1, 0.25, 0.5, 1.0] {
            let text = shown(type_id, value).expect("a text");
            let units: Vec<abi::Char16> = text.encode_utf16().chain([0]).map(abi::Char16).collect();
            // SAFETY: as above, with a text that ends and room for a number.
            let read = written(|room| unsafe { to_value(raw, 0, 0, type_id, units.as_ptr(), room) });
            let read = read.expect("a value");
            assert_eq!(shown(type_id, read).as_deref(), Some(&text[..]), "{type_id} at {value}");
            assert!((read - value).abs() < 1e-3, "{type_id} at {value}: {read}");
        }
    }
    // SAFETY: as above, of which the host is a holder.
    unsafe { release(raw) };
    // Across a key, along it and into it, and what a finger may do beside.
    // SAFETY: the plugin's pointer.
    let raw = unsafe { query(host.component.raw, &abi::INOTE_EXPRESSION_PHYSICAL_UI_MAPPING) }.expect("an interface");
    // SAFETY: the interface of that identifier.
    let vtbl = unsafe { raw.cast::<abi::INoteExpressionPhysicalUIMapping>().read() }.vtbl;
    // SAFETY: as above.
    let get = unsafe { vtbl.read() }.get_physical_ui_mapping.expect("a table");
    let mut maps = [1, 2, 0, 3].map(|physical_ui_type_id| abi::PhysicalUIMap {
        physical_ui_type_id,
        note_expression_type_id: 77,
    });
    let mut list = abi::PhysicalUIMapList {
        count: 4,
        map: maps.as_mut_ptr(),
    };
    // SAFETY: the plugin's function, with its own pointer and a list of so many.
    assert_eq!(unsafe { get(raw, 0, 0, &raw mut list) }, abi::OK);
    // SAFETY: as above.
    assert_ne!(unsafe { get(raw, 1, 0, &raw mut list) }, abi::OK);
    assert_eq!(maps.map(|map| map.note_expression_type_id), [5, 100_000, 2, u32::MAX]);
    // SAFETY: as above, of which the host is a holder.
    unsafe { release(raw) };
}
