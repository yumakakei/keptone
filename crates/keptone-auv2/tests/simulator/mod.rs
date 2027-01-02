// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A host that drives the plugin through an Audio Unit's binary interface (docs/DESIGN.md §9.2): from
//! the component's factory to the functions of its selectors, in the place of the system, with listeners
//! that note what they are told, and buffers of 32 bits and of 64. The thread that renders is watched as
//! `watch` has it.

#![allow(
    dead_code,
    unreachable_pub,
    reason = "each of the tests drives the plugin with some of it"
)]

use core::cell::Cell;
use core::ffi::{CStr, c_void};
use core::hint::black_box;
use core::mem::{MaybeUninit, size_of};
use core::ptr;
use std::sync::{Mutex, PoisonError};

use keptone_auv2::abi::{
    self, AudioBuffer, AudioComponentDescription, AudioComponentMethod, AudioComponentPlugInInterface,
    AudioStreamBasicDescription, AudioTimeStamp, AudioUnit, AudioUnitEvent, AudioUnitParameterEvent,
    AudioUnitParameterInfo, MidiEventList, MidiPacketList, OsStatus, ParameterEventValues, ParameterRamp,
    ParameterStep, PropertyListener, action, error, preset, property, scope, select,
};
use keptone_auv2::foundation::{self, Dictionary, Entry, Held};
use keptone_auv2::{KIND, MANUFACTURER, SUBTYPE, factory, told};
use keptone_sys::foundation::{CfArray, CfDictionary, CfString};

#[path = "../../../keptone-clap/tests/watch/mod.rs"]
mod watch;

pub use watch::*;

/// The component, as the system asks its factory for it.
pub const COMPONENT: AudioComponentDescription = AudioComponentDescription {
    kind: KIND,
    subtype: SUBTYPE,
    manufacturer: MANUFACTURER,
    flags: 0,
    flags_mask: 0,
};

/// The key of Keptone's state in the dictionary that is an instance's.
pub const STATE: &CStr = c"keptone-state";

/// What the host has heard of an instance, which it knows by a pointer to this.
#[derive(Debug, Default)]
pub struct Seen {
    /// The parameters whose values are others.
    values: Mutex<Vec<u32>>,
    /// Those that a user moves, each with whether the movement begins or ends, or that it goes on.
    moves: Mutex<Vec<(u32, u32)>>,
    /// The properties that are, each with its scope.
    properties: Mutex<Vec<(u32, u32)>>,
    /// The messages that went out, each with its time.
    sent: Mutex<Vec<(u64, Vec<u8>)>>,
    /// The flags with which it was called about renders, and their frames.
    renders: Mutex<Vec<(u32, u32)>>,
}

/// Puts something down, whichever thread it is on.
fn note<T>(list: &Mutex<Vec<T>>, what: T) {
    list.lock().unwrap_or_else(PoisonError::into_inner).push(what);
}

/// What has been put down since this was asked last.
fn noted<T>(list: &Mutex<Vec<T>>) -> Vec<T> {
    core::mem::take(&mut *list.lock().unwrap_or_else(PoisonError::into_inner))
}

/// What the host has heard of an instance that the system knows by a pointer.
///
/// # Safety
///
/// The pointer is null, or one to what a host here has heard that is still there.
unsafe fn seen<'a>(own: *mut c_void) -> &'a Seen {
    // SAFETY: the caller's.
    unsafe { own.cast::<Seen>().as_ref() }.expect("an instance that is open")
}

/// The host's listener to values.
fn hears(event: &AudioUnitEvent) {
    hosted(|| {
        assert_eq!((event.parameter.scope, event.parameter.element), (scope::GLOBAL, 0));
        // SAFETY: the plugin gives back what it was opened with.
        let seen = unsafe { seen(event.parameter.audio_unit.cast()) };
        note(&seen.moves, (event.parameter.parameter, event.kind));
        if event.kind == abi::PARAMETER_VALUE_CHANGE {
            note(&seen.values, event.parameter.parameter);
        }
    });
}

/// Its listener to properties.
unsafe extern "C" fn listens(about: *mut c_void, own: AudioUnit, property: u32, scope: u32, element: u32) {
    assert!(!own.is_null() && element == 0);
    // SAFETY: a host's own pointer.
    note(&unsafe { seen(about) }.properties, (property, scope));
}

/// Its function that takes what goes out.
unsafe extern "C" fn takes(
    about: *mut c_void,
    time: *const AudioTimeStamp,
    output: u32,
    list: *const MidiPacketList,
) -> OsStatus {
    hosted(|| {
        assert_eq!(output, 0);
        assert!(!time.is_null());
        // SAFETY: a list of the plugin's, until this returns.
        assert_eq!(unsafe { (*list).num_packets }, 1);
        // SAFETY: as above; the packet has the bytes that it says.
        let packet = unsafe { &raw const (*list).packet }.cast::<abi::MidiPacket>();
        // SAFETY: as above.
        let at = unsafe { (*packet).time_stamp };
        // SAFETY: as above.
        let length = usize::from(unsafe { (*packet).length });
        // SAFETY: as above.
        let first = unsafe { &raw const (*packet).data }.cast::<u8>();
        // SAFETY: as above.
        let bytes = unsafe { core::slice::from_raw_parts(first, length) };
        // SAFETY: the host's own pointer.
        note(&unsafe { seen(about) }.sent, (at, bytes.to_vec()));
    });
    abi::OK
}

/// Its function that is called before and after a render.
unsafe extern "C" fn renders(
    about: *mut c_void,
    flags: *mut u32,
    _: *const AudioTimeStamp,
    bus: u32,
    frames: u32,
    data: *mut abi::AudioBufferList,
) -> OsStatus {
    let clumsy = is_clumsy();
    let call = || {
        assert_eq!(bus, 0);
        assert!(!data.is_null());
        // SAFETY: the plugin's flags, until this returns.
        let flags = unsafe { *flags };
        // SAFETY: the host's own pointer.
        note(&unsafe { seen(about) }.renders, (flags, frames));
    };
    if clumsy {
        // What the watchers are to find.
        drop(black_box(Box::new(frames)));
    } else {
        hosted(call);
    }
    abi::OK
}

/// What a render gave.
#[derive(Debug, Clone)]
pub struct Block {
    /// The samples of each channel.
    pub channels: Vec<Vec<f64>>,
    pub result: OsStatus,
    /// Whether the plugin says that they are all 0.
    pub silent: bool,
    /// The messages that went out, each with its frame.
    pub sent: Vec<(u64, Vec<u8>)>,
    /// The parameters of whose other values the host's listeners were told.
    pub told: Vec<u32>,
}

/// An instance, and the host that drives it.
#[derive(Debug)]
pub struct Host {
    face: *mut AudioComponentPlugInInterface,
    seen: Box<Seen>,
    /// How many buffers it gives, whether they are of 64 bits, and whether it has room for them.
    pub channels: Cell<usize>,
    pub wide: Cell<bool>,
    pub room: Cell<bool>,
    /// The frame at which its next render begins.
    time: Cell<f64>,
}

// SAFETY: the instance may be called on any thread, as the interface has it.
unsafe impl Send for Host {}
// SAFETY: as above; the cells are the rendering thread's while another calls.
unsafe impl Sync for Host {}

/// The function of a selector, as the type that is its own.
macro_rules! method {
    ($host:expr, $selector:ident as $own:ident) => {{
        let found = $host.lookup(select::$selector).expect("a function");
        // SAFETY: the selector's own type.
        unsafe { core::mem::transmute::<AudioComponentMethod, select::$own>(found) }
    }};
}

/// How a call went.
fn done(result: OsStatus) -> Result<(), OsStatus> {
    if result == abi::OK { Ok(()) } else { Err(result) }
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

impl Host {
    /// Has an instance made and opened, whose properties, values and dumps it listens to.
    pub fn new() -> Self {
        told::hear(hears);
        let component = COMPONENT;
        // SAFETY: a description that lies there until it returns.
        let face = unsafe { factory(&raw const component) };
        assert!(!face.is_null());
        let host = Self {
            face,
            seen: Box::default(),
            channels: Cell::new(2),
            wide: Cell::new(false),
            room: Cell::new(true),
            time: Cell::new(0.0),
        };
        // SAFETY: the table of an instance.
        let open = unsafe { (*face).open }.expect("a function");
        // SAFETY: the instance's own pointer, and the one by which it is known from now on.
        assert_eq!(unsafe { open(face.cast(), host.own().cast()) }, abi::OK);
        let properties = [
            property::LATENCY,
            property::PARAMETER_LIST,
            property::PARAMETER_INFO,
            property::STREAM_FORMAT,
            property::SAMPLE_RATE,
            property::MAXIMUM_FRAMES_PER_SLICE,
            property::SUPPORTED_NUM_CHANNELS,
            property::PRESENT_PRESET,
            property::CLASS_INFO,
            property::LAST_RENDER_ERROR,
        ];
        for property in properties {
            assert_eq!(host.listen(property), Ok(()));
        }
        let takes = abi::AuMidiOutputCallbackStruct {
            callback: Some(takes),
            user_data: host.own(),
        };
        assert_eq!(
            host.set(property::MIDI_OUTPUT_CALLBACK, scope::GLOBAL, 0, &takes),
            Ok(())
        );
        host
    }

    /// The pointer by which the plugin knows the instance, and by which it tells of it.
    pub fn own(&self) -> *mut c_void {
        ptr::from_ref(&*self.seen).cast_mut().cast()
    }

    /// The function of a selector.
    pub fn lookup(&self, selector: i16) -> Option<AudioComponentMethod> {
        // SAFETY: the table of the instance.
        let lookup = unsafe { (*self.face).lookup }.expect("a function");
        // SAFETY: the plugin's function.
        unsafe { lookup(selector) }
    }

    /// The parameters of whose values the listeners have been told since this was asked last.
    pub fn told_values(&self) -> Vec<u32> {
        noted(&self.seen.values)
    }

    /// What they have been told of parameters since then, each with the kind of the event.
    pub fn told_moves(&self) -> Vec<(u32, u32)> {
        noted(&self.seen.moves)
    }

    /// The properties of which they have.
    pub fn told_properties(&self) -> Vec<(u32, u32)> {
        noted(&self.seen.properties)
    }

    /// The calls about renders since then.
    pub fn told_renders(&self) -> Vec<(u32, u32)> {
        noted(&self.seen.renders)
    }

    /// Listens to a property.
    pub fn listen(&self, property: u32) -> Result<(), OsStatus> {
        self.listen_for(property, self)
    }

    /// Has another host, which goes after this one, listen to a property of this one's instance.
    pub fn listen_for(&self, property: u32, other: &Self) -> Result<(), OsStatus> {
        self.listen_by(property, listens, other.own())
    }

    /// Has a function called with something as a property changes.
    pub fn listen_by(&self, property: u32, call: PropertyListener, about: *mut c_void) -> Result<(), OsStatus> {
        let add = method!(self, ADD_PROPERTY_LISTENER as AddPropertyListener);
        // SAFETY: the plugin's function, with its own pointer and a function that takes what it is given.
        done(unsafe { add(self.face.cast(), property, Some(call), about) })
    }

    /// Listens to it no more.
    pub fn unlisten(&self, property: u32, by_what_it_is_given: bool) -> Result<(), OsStatus> {
        if by_what_it_is_given {
            let remove = method!(
                self,
                REMOVE_PROPERTY_LISTENER_WITH_USER_DATA as RemovePropertyListenerWithUserData
            );
            // SAFETY: the plugin's function, with its own pointer.
            return done(unsafe { remove(self.face.cast(), property, Some(listens), self.own()) });
        }
        let remove = method!(self, REMOVE_PROPERTY_LISTENER as RemovePropertyListener);
        // SAFETY: as above.
        done(unsafe { remove(self.face.cast(), property, Some(listens)) })
    }

    /// Has itself called before and after each render, or no more.
    pub fn notify(&self, on: bool) -> Result<(), OsStatus> {
        if on {
            let add = method!(self, ADD_RENDER_NOTIFY as AddRenderNotify);
            // SAFETY: the plugin's function, with its own pointer and a function that is there as long as the
            // instance.
            return done(unsafe { add(self.face.cast(), Some(renders), self.own()) });
        }
        let remove = method!(self, REMOVE_RENDER_NOTIFY as RemoveRenderNotify);
        // SAFETY: as above.
        done(unsafe { remove(self.face.cast(), Some(renders), self.own()) })
    }

    /// The size of a property and whether it can be set.
    pub fn info(&self, id: u32, scope: u32, element: u32) -> Result<(usize, bool), OsStatus> {
        let info = method!(self, GET_PROPERTY_INFO as GetPropertyInfo);
        let (mut size, mut writable) = (u32::MAX, 2);
        // SAFETY: the plugin's function, with its own pointer and room for both answers.
        let result = unsafe { info(self.face.cast(), id, scope, element, &raw mut size, &raw mut writable) };
        done(result)?;
        assert!(writable < 2);
        Ok((usize::try_from(size).expect("a small property"), writable == 1))
    }

    /// The size of a property, asked for as the property itself where there is no room for one.
    pub fn size(&self, id: u32, scope: u32, element: u32) -> Result<usize, OsStatus> {
        let get = method!(self, GET_PROPERTY as GetProperty);
        let mut size = 0;
        // SAFETY: the plugin's function, with its own pointer and room for the size.
        let result = unsafe { get(self.face.cast(), id, scope, element, ptr::null_mut(), &raw mut size) };
        done(result)?;
        Ok(usize::try_from(size).expect("a small property"))
    }

    /// Asks for a property in a structure, in which something may be asked about.
    pub fn ask<T>(&self, id: u32, scope: u32, element: u32, mut about: T) -> Result<T, OsStatus> {
        let get = method!(self, GET_PROPERTY as GetProperty);
        let whole = u32::try_from(size_of::<T>()).expect("a small property");
        let mut size = whole;
        // SAFETY: the plugin's function, with its own pointer and the host's structure.
        let result = unsafe {
            get(
                self.face.cast(),
                id,
                scope,
                element,
                (&raw mut about).cast(),
                &raw mut size,
            )
        };
        done(result)?;
        assert_eq!(size, whole);
        Ok(about)
    }

    /// A property of the instance itself.
    pub fn get<T: Default>(&self, id: u32) -> Result<T, OsStatus> {
        self.ask(id, scope::GLOBAL, 0, T::default())
    }

    /// Sets a property.
    pub fn set<T>(&self, id: u32, scope: u32, element: u32, value: &T) -> Result<(), OsStatus> {
        let size = u32::try_from(size_of::<T>()).expect("a small property");
        self.set_some(id, scope, element, value, size)
    }

    /// Sets it with a size of the host's own.
    pub fn set_some<T>(&self, id: u32, scope: u32, element: u32, value: &T, size: u32) -> Result<(), OsStatus> {
        let set = method!(self, SET_PROPERTY as SetProperty);
        let value: *const c_void = ptr::from_ref(value).cast();
        // SAFETY: the plugin's function, with its own pointer and a value of so many bytes.
        done(unsafe { set(self.face.cast(), id, scope, element, value, size) })
    }

    /// An object of a property's, of which the host then is a holder.
    pub fn object<T: foundation::Object>(&self, id: u32, element: u32) -> Result<Held<T>, OsStatus> {
        let raw: *const T = self.ask(id, scope::GLOBAL, element, ptr::null())?;
        // SAFETY: an object that the plugin has made for the host.
        Ok(unsafe { Held::of(raw) }.expect("an object"))
    }

    /// The identifiers of the parameters.
    pub fn parameters(&self) -> Vec<u32> {
        let (size, _) = self.info(property::PARAMETER_LIST, scope::GLOBAL, 0).expect("a list");
        self.parameters_in(size / size_of::<u32>())
    }

    /// Those for which there is so much room.
    pub fn parameters_in(&self, room: usize) -> Vec<u32> {
        let mut ids = vec![u32::MAX; room];
        let mut size = u32::try_from(size_of_val(&ids[..])).expect("a short list");
        let get = method!(self, GET_PROPERTY as GetProperty);
        // SAFETY: the plugin's function, with its own pointer and room for so many.
        let result = unsafe {
            get(
                self.face.cast(),
                property::PARAMETER_LIST,
                scope::GLOBAL,
                0,
                ids.as_mut_ptr().cast(),
                &raw mut size,
            )
        };
        assert_eq!(result, abi::OK);
        // A message may have made them others since the plugin was asked how many there are.
        ids.truncate(usize::try_from(size).expect("a short list") / size_of::<u32>());
        ids
    }

    /// What a parameter is, and its name.
    pub fn parameter(&self, id: u32) -> Result<(AudioUnitParameterInfo, String), OsStatus> {
        // SAFETY: a structure of numbers and pointers may be all 0.
        let empty = unsafe { MaybeUninit::<AudioUnitParameterInfo>::zeroed().assume_init() };
        let info = self.ask(property::PARAMETER_INFO, scope::GLOBAL, id, empty)?;
        Ok((info, owned(info.cf_name_string)))
    }

    /// The texts of an array that a property is.
    pub fn texts(&self, id: u32, element: u32) -> Result<Vec<String>, OsStatus> {
        let array: Held<CfArray> = self.object(id, element)?;
        // SAFETY: an array that is held here.
        Ok(unsafe { foundation::read_texts(array.raw()) }.expect("texts"))
    }

    /// A parameter's value.
    pub fn value(&self, id: u32) -> Result<f32, OsStatus> {
        self.value_at(id, scope::GLOBAL, 0)
    }

    /// That of a scope and an element.
    pub fn value_at(&self, id: u32, scope: u32, element: u32) -> Result<f32, OsStatus> {
        let get = method!(self, GET_PARAMETER as GetParameter);
        let mut value = f32::NAN;
        // SAFETY: the plugin's function, with its own pointer and room for a value.
        done(audio(|| unsafe {
            get(self.face.cast(), id, scope, element, &raw mut value)
        }))?;
        Ok(value)
    }

    /// Sets a parameter, at a frame of the next render.
    pub fn move_at(&self, id: u32, value: f32, at: u32) -> Result<(), OsStatus> {
        self.move_of(id, (scope::GLOBAL, 0), value, at)
    }

    /// Sets one of a scope and an element.
    pub fn move_of(&self, id: u32, (scope, element): (u32, u32), value: f32, at: u32) -> Result<(), OsStatus> {
        let set = method!(self, SET_PARAMETER as SetParameter);
        // SAFETY: the plugin's function, with its own pointer.
        done(audio(|| unsafe {
            set(self.face.cast(), id, scope, element, value, at)
        }))
    }

    /// Has parameters change in the next render.
    pub fn schedule(&self, events: &[AudioUnitParameterEvent]) -> Result<(), OsStatus> {
        let schedule = method!(self, SCHEDULE_PARAMETERS as ScheduleParameters);
        let count = u32::try_from(events.len()).expect("a few");
        // SAFETY: the plugin's function, with its own pointer and so many events.
        done(audio(|| unsafe { schedule(self.face.cast(), events.as_ptr(), count) }))
    }

    /// Gives it a message of MIDI 1.0's.
    pub fn midi(&self, bytes: [u8; 3], at: u32) -> Result<(), OsStatus> {
        let event = method!(self, MIDI_EVENT as MidiEvent);
        let [status, one, two] = bytes.map(u32::from);
        // SAFETY: the plugin's function, with its own pointer.
        done(audio(|| unsafe { event(self.face.cast(), status, one, two, at) }))
    }

    /// Gives it a system-exclusive one.
    pub fn sysex(&self, bytes: &[u8]) -> Result<(), OsStatus> {
        let event = method!(self, SYS_EX as SysEx);
        let length = u32::try_from(bytes.len()).expect("a short message");
        // SAFETY: the plugin's function, with its own pointer and so many bytes.
        done(audio(|| unsafe { event(self.face.cast(), bytes.as_ptr(), length) }))
    }

    /// Gives it packets of the Universal MIDI Packet format, each some words at a time after a frame.
    pub fn packets(&self, packets: &[(u64, Vec<u32>)], at: u32) -> Result<(), OsStatus> {
        let give = method!(self, MIDI_EVENT_LIST as MidiEventLists);
        // As the system lays them: the protocol, how many there are, and of each its time, how many words it
        // has and these.
        let mut list = vec![
            u32::from_ne_bytes(abi::MIDI_2.to_ne_bytes()),
            u32::try_from(packets.len()).expect("a few"),
        ];
        for (time, words) in packets {
            let [one, other]: [[u8; 4]; 2] = {
                let bytes = time.to_ne_bytes();
                [0, 4].map(|from| core::array::from_fn(|at| bytes[from + at]))
            };
            list.extend([u32::from_ne_bytes(one), u32::from_ne_bytes(other)]);
            list.push(u32::try_from(words.len()).expect("a few"));
            list.extend(words);
        }
        let raw = list.as_ptr().cast::<MidiEventList>();
        // SAFETY: the plugin's function, with its own pointer and a list of so many packets.
        done(audio(|| unsafe { give(self.face.cast(), at, raw) }))
    }

    /// Has a note start by the interface, and gives the identifier that it is known by.
    pub fn start(&self, group: u32, pitch: f32, velocity: f32, at: u32) -> Result<u32, OsStatus> {
        let start = method!(self, START_NOTE as StartNote);
        let note = abi::MusicDeviceNoteParams {
            arg_count: 2,
            pitch,
            velocity,
            controls: [abi::NoteParamsControlValue { id: 0, value: 0.0 }],
        };
        let mut id = 0;
        // SAFETY: the plugin's function, with its own pointer, room for an identifier and the note.
        done(audio(|| unsafe {
            start(self.face.cast(), u32::MAX, group, &raw mut id, at, &raw const note)
        }))?;
        Ok(id)
    }

    /// Has it end.
    pub fn stop(&self, group: u32, id: u32, at: u32) -> Result<(), OsStatus> {
        let stop = method!(self, STOP_NOTE as StopNote);
        // SAFETY: the plugin's function, with its own pointer.
        done(audio(|| unsafe { stop(self.face.cast(), group, id, at) }))
    }

    /// The format of the output.
    pub fn format(&self) -> AudioStreamBasicDescription {
        self.ask(
            property::STREAM_FORMAT,
            scope::OUTPUT,
            0,
            AudioStreamBasicDescription::default(),
        )
        .expect("a format")
    }

    /// Asks for the format of the host's buffers at a rate, and for renders of so many frames at most.
    pub fn prepare(&self, rate: f64, frames: u32) -> Result<(), OsStatus> {
        let bytes = if self.wide.get() { 8 } else { 4 };
        let format = AudioStreamBasicDescription {
            sample_rate: rate,
            bytes_per_packet: bytes,
            bytes_per_frame: bytes,
            bits_per_channel: 8 * bytes,
            ..self.format()
        };
        self.set(property::STREAM_FORMAT, scope::OUTPUT, 0, &format)?;
        self.set(property::MAXIMUM_FRAMES_PER_SLICE, scope::GLOBAL, 0, &frames)?;
        self.channels
            .set(usize::try_from(format.channels_per_frame).expect("a few"));
        Ok(())
    }

    /// Has it be ready for renders.
    pub fn initialize(&self) -> Result<(), OsStatus> {
        let initialize = method!(self, INITIALIZE as Initialize);
        // SAFETY: the plugin's function, with its own pointer.
        done(unsafe { initialize(self.face.cast()) })
    }

    /// Or no more.
    pub fn uninitialize(&self) {
        let uninitialize = method!(self, UNINITIALIZE as Uninitialize);
        // SAFETY: as above.
        assert_eq!(unsafe { uninitialize(self.face.cast()) }, abi::OK);
    }

    /// Prepares it at a rate for renders of up to 4096 frames.
    pub fn activate(&self, rate: f64) -> Result<(), OsStatus> {
        self.prepare(rate, 4096)?;
        self.initialize()
    }

    /// Has it forget what sounds.
    pub fn reset(&self) -> Result<(), OsStatus> {
        let reset = method!(self, RESET as Reset);
        // SAFETY: the plugin's function, with its own pointer.
        done(audio(|| unsafe { reset(self.face.cast(), scope::GLOBAL, 0) }))
    }

    /// Renders so many frames.
    pub fn render(&self, frames: u32) -> Block {
        self.render_from(0, frames, frames)
    }

    /// Renders them from an output, into buffers of as many frames as are given.
    pub fn render_from(&self, bus: u32, frames: u32, given: u32) -> Block {
        let render = method!(self, RENDER as Render);
        let (count, length) = (self.channels.get(), usize::try_from(given).expect("a short render"));
        // What lay there is to be written over.
        let mut wide = vec![vec![f64::NAN; length]; count];
        let mut narrow = vec![vec![f32::NAN; length]; count];
        let bytes = given * if self.wide.get() { 8 } else { 4 };
        let room = self.room.get();
        // A list as the system lays it: how many buffers there are, and these.
        let mut list: Vec<AudioBuffer> = Vec::with_capacity(count + 1);
        for channel in 0..count {
            list.push(AudioBuffer {
                number_channels: 1,
                data_byte_size: bytes,
                data: match (room, self.wide.get()) {
                    (false, _) => ptr::null_mut(),
                    (true, true) => wide[channel].as_mut_ptr().cast(),
                    (true, false) => narrow[channel].as_mut_ptr().cast(),
                },
            });
        }
        let mut data = Buffers::new(&list);
        let time = AudioTimeStamp {
            sample_time: self.time.get(),
            flags: abi::SAMPLE_TIME_VALID,
            ..AudioTimeStamp::default()
        };
        // As a render before may have left them.
        let mut flags = action::OUTPUT_IS_SILENCE;
        let raw = data.raw();
        // SAFETY: the plugin's function, with its own pointer and what is valid until it returns.
        let result = audio(|| unsafe { render(self.face.cast(), &raw mut flags, &raw const time, bus, frames, raw) });
        self.time.set(self.time.get() + f64::from(frames));
        let mut channels = Vec::new();
        for (channel, buffer) in data.buffers().iter().enumerate().filter(|_| result == abi::OK) {
            assert_eq!(buffer.data_byte_size, frames * if self.wide.get() { 8 } else { 4 });
            let length = usize::try_from(frames).expect("a short render");
            let own = if room {
                assert_eq!(buffer.data, list[channel].data);
                None
            } else {
                Some(buffer.data)
            };
            channels.push(match (own, self.wide.get()) {
                // SAFETY: the plugin's own room for the render, until its next.
                (Some(own), true) => unsafe { core::slice::from_raw_parts(own.cast::<f64>(), length) }.to_vec(),
                (Some(own), false) => {
                    // SAFETY: as above.
                    let own = unsafe { core::slice::from_raw_parts(own.cast::<f32>(), length) };
                    own.iter().copied().map(f64::from).collect()
                }
                (None, true) => wide[channel][..length].to_vec(),
                (None, false) => narrow[channel][..length].iter().copied().map(f64::from).collect(),
            });
        }
        Block {
            channels,
            result,
            silent: flags & action::OUTPUT_IS_SILENCE != 0,
            sent: noted(&self.seen.sent),
            told: self.told_values(),
        }
    }

    /// Renders what is to go well.
    pub fn block(&self, frames: u32) -> Block {
        let block = self.render(frames);
        assert_eq!(block.result, abi::OK);
        block
    }

    /// The whole of the instance.
    pub fn save_whole(&self) -> Result<Held<CfDictionary>, OsStatus> {
        self.object(property::CLASS_INFO, 0)
    }

    /// Its state, in the text of docs/STATE-FORMAT.md.
    pub fn save(&self) -> Vec<u8> {
        let whole = self.save_whole().expect("a dictionary");
        // SAFETY: a dictionary that is held here.
        unsafe { Dictionary::of(whole.raw()) }.data(STATE).expect("a state")
    }

    /// Gives it a dictionary as the whole of an instance.
    pub fn load_whole(&self, whole: &Held<CfDictionary>) -> Result<(), OsStatus> {
        self.set(property::CLASS_INFO, scope::GLOBAL, 0, &whole.raw())
    }

    /// Gives it a state's text, as a preset of a name.
    pub fn load(&self, state: &[u8], name: &str) -> Result<(), OsStatus> {
        let codes = [
            (preset::KIND, KIND),
            (preset::SUBTYPE, SUBTYPE),
            (preset::MANUFACTURER, MANUFACTURER),
        ];
        let codes = codes.map(|(key, code)| (key, Entry::Number(code.cast_signed())));
        let entries = [
            (preset::VERSION, Entry::Number(0)),
            codes[0],
            codes[1],
            codes[2],
            (preset::NAME, Entry::Text(name)),
            (STATE, Entry::Data(state)),
        ];
        self.load_whole(&foundation::dictionary(&entries).expect("a dictionary"))
    }

    /// Gives it a state that it takes.
    pub fn take(&self, text: &str) {
        assert_eq!(self.load(text.as_bytes(), "A preset"), Ok(()));
    }

    /// Has the plugin do what waits for the main thread, as its timer does, which on macOS is that
    /// thread's own, where no test is: by asking for the whole of the instance, before which it does so.
    pub fn attend(&self) {
        drop(self.save_whole());
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: the table of the instance.
        let close = unsafe { (*self.face).close }.expect("a function");
        // SAFETY: the instance's own pointer, which is not used again.
        let closed = unsafe { close(self.face.cast()) };
        // A test that has failed is told of, and a second panic would end the process before that.
        assert!(closed == abi::OK || std::thread::panicking());
    }
}

/// A list of buffers of a host's, in memory of the length that it says.
#[derive(Debug)]
struct Buffers {
    words: Vec<u64>,
    count: usize,
}

impl Buffers {
    /// One of some buffers.
    fn new(buffers: &[AudioBuffer]) -> Self {
        let first = core::mem::offset_of!(abi::AudioBufferList, buffers);
        let bytes = first + size_of_val(buffers);
        let mut list = Self {
            words: vec![0; bytes.div_ceil(8)],
            count: buffers.len(),
        };
        // SAFETY: room for the count, and after it for the buffers.
        unsafe {
            (*list.raw()).number_buffers = u32::try_from(buffers.len()).expect("a few");
        }
        for (at, &buffer) in buffers.iter().enumerate() {
            // SAFETY: as above.
            let place = unsafe { list.first().add(at) };
            // SAFETY: as above.
            unsafe { place.write(buffer) };
        }
        list
    }

    fn raw(&mut self) -> *mut abi::AudioBufferList {
        self.words.as_mut_ptr().cast()
    }

    fn first(&mut self) -> *mut AudioBuffer {
        let first = core::mem::offset_of!(abi::AudioBufferList, buffers);
        // SAFETY: the buffers lie so far behind the list's beginning.
        unsafe { self.raw().byte_add(first) }.cast()
    }

    /// The buffers as the plugin has left them.
    fn buffers(&mut self) -> Vec<AudioBuffer> {
        // SAFETY: there are as many.
        unsafe { core::slice::from_raw_parts(self.first(), self.count) }.to_vec()
    }
}

/// What a text of the plugin's says, of which the host then lets go.
pub fn owned(text: *const CfString) -> String {
    // SAFETY: an object that the plugin has made for the host.
    let text = unsafe { Held::of(text) }.expect("a text");
    // SAFETY: it is held here.
    unsafe { foundation::read(text.raw()) }.expect("a text")
}

/// A new value of a parameter's at a frame.
pub const fn step(parameter: u32, at: u32, value: f32) -> AudioUnitParameterEvent {
    AudioUnitParameterEvent {
        scope: scope::GLOBAL,
        element: 0,
        parameter,
        kind: abi::IMMEDIATE_EVENT,
        values: ParameterEventValues {
            immediate: ParameterStep {
                buffer_offset: at,
                value,
            },
        },
    }
}

/// A line of a parameter's from one value to another over so many frames.
pub const fn line(parameter: u32, from: i32, frames: u32, [start, end]: [f32; 2]) -> AudioUnitParameterEvent {
    AudioUnitParameterEvent {
        scope: scope::GLOBAL,
        element: 0,
        parameter,
        kind: abi::RAMPED_EVENT,
        values: ParameterEventValues {
            ramp: ParameterRamp {
                start_buffer_offset: from,
                duration_in_frames: frames,
                start_value: start,
                end_value: end,
            },
        },
    }
}

/// The errors that calls give where the instance is not ready for them.
pub const NOT_READY: OsStatus = error::UNINITIALIZED;
