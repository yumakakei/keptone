// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The properties of an instance (docs/DESIGN.md §7.2): which there are, and what a host reads and
//! sets.

use core::ffi::{CStr, c_void};
use core::mem::size_of;

use keptone_host::io;

use crate::abi::{
    self, AuChannelInfo, AuMidiOutputCallbackStruct, AuPreset, AudioStreamBasicDescription, AudioUnitCocoaViewInfo,
    AudioUnitParameterInfo, AudioUnitParameterNameInfo, AudioUnitParameterStringFromValue,
    AudioUnitParameterValueFromString, OsStatus, error, preset, property, scope,
};
use crate::calls::About;
use crate::entry::{KIND, MANUFACTURER, SUBTYPE};
use crate::foundation::{self, Dictionary, Entry, Held, Object};
use crate::parameters;
use crate::unit::{Main, UNTITLED, Unit};
use crate::view;

/// The key of a state's text, in the text of docs/STATE-FORMAT.md, in the dictionary that is the whole
/// of an instance.
const STATE: &CStr = c"keptone-state";

/// The name of the output of MIDI, by which the answers to dump requests go out.
const DUMPS: &str = "Dumps";

/// The properties of one scope that have one size, each with these and whether a host may set it.
const PROPERTIES: [(u32, u32, usize, bool); 19] = [
    (property::CLASS_INFO, scope::GLOBAL, size_of::<*const c_void>(), true),
    (property::SAMPLE_RATE, scope::OUTPUT, size_of::<f64>(), true),
    (
        property::STREAM_FORMAT,
        scope::OUTPUT,
        size_of::<AudioStreamBasicDescription>(),
        true,
    ),
    (property::LATENCY, scope::GLOBAL, size_of::<f64>(), false),
    (
        property::SUPPORTED_NUM_CHANNELS,
        scope::GLOBAL,
        size_of::<AuChannelInfo>(),
        false,
    ),
    (
        property::MAXIMUM_FRAMES_PER_SLICE,
        scope::GLOBAL,
        size_of::<u32>(),
        true,
    ),
    (property::TAIL_TIME, scope::GLOBAL, size_of::<f64>(), false),
    (property::LAST_RENDER_ERROR, scope::GLOBAL, size_of::<OsStatus>(), false),
    (
        property::COCOA_UI,
        scope::GLOBAL,
        size_of::<AudioUnitCocoaViewInfo>(),
        false,
    ),
    (
        property::PARAMETER_STRING_FROM_VALUE,
        scope::GLOBAL,
        size_of::<AudioUnitParameterStringFromValue>(),
        false,
    ),
    (
        property::PARAMETER_VALUE_FROM_STRING,
        scope::GLOBAL,
        size_of::<AudioUnitParameterValueFromString>(),
        false,
    ),
    (
        property::PARAMETER_CLUMP_NAME,
        scope::GLOBAL,
        size_of::<AudioUnitParameterNameInfo>(),
        false,
    ),
    (property::PRESENT_PRESET, scope::GLOBAL, size_of::<AuPreset>(), true),
    (
        property::MIDI_OUTPUT_CALLBACK_INFO,
        scope::GLOBAL,
        size_of::<*const c_void>(),
        false,
    ),
    (
        property::MIDI_OUTPUT_CALLBACK,
        scope::GLOBAL,
        size_of::<AuMidiOutputCallbackStruct>(),
        true,
    ),
    (property::SUPPORTS_MPE, scope::GLOBAL, size_of::<u32>(), false),
    (
        property::AUDIO_UNIT_MIDI_PROTOCOL,
        scope::GLOBAL,
        size_of::<i32>(),
        false,
    ),
    (property::INSTRUMENT_COUNT, scope::GLOBAL, size_of::<u32>(), false),
    (
        property::SUPPORTS_START_STOP_NOTE,
        scope::GLOBAL,
        size_of::<u32>(),
        false,
    ),
];

/// Where a host has room for a property, and how many bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Room {
    data: *mut c_void,
    size: usize,
}

impl Room {
    /// That of a pointer.
    ///
    /// # Safety
    ///
    /// The pointer is one to so many bytes, which nobody else reaches for as long as this is used, and
    /// which hold what the host asks about where the property is a structure in which it does.
    pub(crate) const unsafe fn of(data: *mut c_void, size: usize) -> Self {
        Self { data, size }
    }

    /// Gives the host as much of some values as it has room for, and says how many bytes that is.
    fn give<T: Copy>(self, values: &[T]) -> usize {
        let size = size_of_val(values).min(self.size);
        // SAFETY: as many bytes as there are on both sides, as `Room::of` was promised.
        unsafe { core::ptr::copy_nonoverlapping(values.as_ptr().cast::<u8>(), self.data.cast(), size) };
        size
    }

    /// Gives it an object to let go of.
    fn give_object<T: Object>(self, object: Option<Held<T>>) -> Result<usize, OsStatus> {
        let object = object.ok_or(error::MEMORY_FULL)?;
        Ok(self.give(&[object.give()]))
    }

    /// The structure in which the host asks.
    ///
    /// # Safety
    ///
    /// The room has at least its size, and any bytes are such a structure.
    unsafe fn asked<T: Copy>(self) -> T {
        // SAFETY: the caller's.
        unsafe { self.data.cast::<T>().read_unaligned() }
    }
}

/// The format of samples at a rate, of 64 bits or of 32, in as many buffers as there are channels.
fn format((rate, wide): (f64, bool), channels: u8) -> AudioStreamBasicDescription {
    let bytes = if wide { 8 } else { 4 };
    AudioStreamBasicDescription {
        sample_rate: rate,
        format_id: abi::LINEAR_PCM,
        format_flags: abi::FORMAT_IS_FLOAT | abi::FORMAT_IS_PACKED | abi::FORMAT_IS_NON_INTERLEAVED,
        bytes_per_packet: bytes,
        frames_per_packet: 1,
        bytes_per_frame: bytes,
        channels_per_frame: u32::from(channels),
        bits_per_channel: 8 * bytes,
        reserved: 0,
    }
}

/// Whether a value that a host may set, or may not for now, is to be taken: one that is there already
/// changes nothing, and may always be set.
const fn taken(set: bool, same: bool) -> Result<bool, OsStatus> {
    if same {
        Ok(false)
    } else if set {
        Ok(true)
    } else {
        Err(error::INITIALIZED)
    }
}

/// Whether there can be a rate.
fn is_rate(rate: f64) -> bool {
    rate.is_finite() && rate > 0.0
}

impl Unit {
    /// The size of a property and whether the host may set it now.
    pub(crate) fn property_info(&self, id: u32, scope: u32, element: u32) -> Result<(usize, bool), OsStatus> {
        self.info(&self.main(), id, scope, element)
    }

    fn info(&self, main: &Main, id: u32, scope: u32, element: u32) -> Result<(usize, bool), OsStatus> {
        let global = || {
            if scope == scope::GLOBAL {
                Ok(())
            } else {
                Err(error::INVALID_SCOPE)
            }
        };
        match id {
            // Of the parameters a scope other than the instance itself has none, and of the elements
            // the instance has one, the inputs none and the outputs one.
            property::PARAMETER_LIST | property::ELEMENT_COUNT => {
                if scope > scope::GROUP {
                    return Err(error::INVALID_SCOPE);
                }
                let count = match (id, scope) {
                    (property::ELEMENT_COUNT, _) => 1,
                    (_, scope::GLOBAL) => self.listed().len(),
                    _ => 0,
                };
                Ok((count * size_of::<u32>(), false))
            }
            property::PARAMETER_INFO => {
                global()?;
                self.parameter(element).ok_or(error::INVALID_PARAMETER)?;
                Ok((size_of::<AudioUnitParameterInfo>(), false))
            }
            property::PARAMETER_VALUE_STRINGS => {
                global()?;
                let parameter = self.parameter(element).ok_or(error::INVALID_PARAMETER)?;
                parameters::names(parameter).ok_or(error::INVALID_PROPERTY)?;
                Ok((size_of::<*const c_void>(), false))
            }
            property::COCOA_UI if !view::IS_THERE => Err(error::INVALID_PROPERTY),
            _ => {
                let found = PROPERTIES.iter().find(|(own, ..)| *own == id);
                let &(_, own, size, set) = found.ok_or(error::INVALID_PROPERTY)?;
                if scope != own {
                    return Err(error::INVALID_SCOPE);
                }
                if element != 0 {
                    return Err(error::INVALID_ELEMENT);
                }
                // The engine and the render's room are for these.
                let fixed = matches!(
                    id,
                    property::SAMPLE_RATE | property::STREAM_FORMAT | property::MAXIMUM_FRAMES_PER_SLICE
                );
                Ok((size, set && !(fixed && main.is_initialized())))
            }
        }
    }

    /// The identifiers of the parameters that a host sees.
    fn listed(&self) -> Vec<u32> {
        let shape = self.plugin.shape();
        let ids = |shape| parameters::listed(shape).map(|parameter| parameter.id().bits());
        shape.as_ref().map_or(Vec::new(), |shape| ids(shape).collect())
    }

    /// The channels of the output.
    fn channels(&self) -> u8 {
        self.plugin.shape().map_or(2, |shape| shape.channels)
    }

    /// Gives the host a property's value, and says how many bytes of it there was room for.
    pub(crate) fn property(&self, id: u32, scope: u32, element: u32, room: Room) -> Result<usize, OsStatus> {
        let main = self.main();
        let (size, _) = self.info(&main, id, scope, element)?;
        // A list alone may be cut short.
        if room.size < size && id != property::PARAMETER_LIST {
            return Err(error::INVALID_PROPERTY_VALUE);
        }
        Ok(match id {
            property::CLASS_INFO => {
                drop(main);
                return self.class_info(room);
            }
            property::SAMPLE_RATE => room.give(&[main.rate]),
            property::PARAMETER_LIST if scope == scope::GLOBAL => room.give(&self.listed()),
            property::PARAMETER_LIST => 0,
            property::PARAMETER_INFO => {
                let parameter = self.parameter(element).ok_or(error::INVALID_PARAMETER)?;
                room.give(&[parameters::info(parameter).ok_or(error::MEMORY_FULL)?])
            }
            property::PARAMETER_VALUE_STRINGS => {
                let names = self.parameter(element).and_then(parameters::names);
                return room.give_object(names.and_then(|names| foundation::texts(names.iter().copied())));
            }
            property::STREAM_FORMAT => room.give(&[format((main.rate, main.wide), self.channels())]),
            property::ELEMENT_COUNT => room.give(&[match scope {
                scope::INPUT => 0_u32,
                scope::GROUP => 16,
                _ => 1,
            }]),
            property::LATENCY => room.give(&[self.latency(&main)]),
            property::SUPPORTED_NUM_CHANNELS => room.give(&[AuChannelInfo {
                in_channels: 0,
                out_channels: i16::from(self.channels()),
            }]),
            property::MAXIMUM_FRAMES_PER_SLICE => room.give(&[main.most]),
            // A note sounds on for as long as its patch says, or its pedal.
            property::TAIL_TIME => room.give(&[f64::INFINITY]),
            property::LAST_RENDER_ERROR => room.give(&[self.last_failure()]),
            property::COCOA_UI => room.give(&[view::info().ok_or(error::MEMORY_FULL)?]),
            property::PARAMETER_STRING_FROM_VALUE => return self.text_of_value(room),
            property::PARAMETER_VALUE_FROM_STRING => return self.value_of_text(room),
            property::PARAMETER_CLUMP_NAME => return self.clump_name(room),
            property::PRESENT_PRESET => {
                let name = foundation::text(&main.preset).ok_or(error::MEMORY_FULL)?;
                room.give(&[AuPreset {
                    number: -1,
                    name: name.give(),
                }])
            }
            property::MIDI_OUTPUT_CALLBACK_INFO => return room.give_object(foundation::texts([DUMPS])),
            property::SUPPORTS_MPE | property::SUPPORTS_START_STOP_NOTE => room.give(&[1_u32]),
            property::AUDIO_UNIT_MIDI_PROTOCOL => room.give(&[abi::MIDI_2]),
            // The voices are in the memory, which program changes select.
            property::INSTRUMENT_COUNT => room.give(&[0_u32]),
            // One that is set alone.
            _ => return Err(error::PROPERTY_NOT_IN_USE),
        })
    }

    /// The text of a parameter's value, of the one that it has where the host asks for none.
    fn text_of_value(&self, room: Room) -> Result<usize, OsStatus> {
        // SAFETY: the host's structure, for which there is room.
        let mut asked: AudioUnitParameterStringFromValue = unsafe { room.asked() };
        let parameter = self.parameter(asked.parameter).ok_or(error::INVALID_PARAMETER)?;
        // SAFETY: null, or the host's value.
        let value = match unsafe { asked.value.as_ref() } {
            Some(&value) => value,
            None => self.value(asked.parameter, scope::GLOBAL, 0)?,
        };
        let text = foundation::text(&parameter.text(f64::from(value)));
        asked.string = text.ok_or(error::MEMORY_FULL)?.give();
        Ok(room.give(&[asked]))
    }

    /// The value of a parameter's text.
    fn value_of_text(&self, room: Room) -> Result<usize, OsStatus> {
        // SAFETY: as above.
        let mut asked: AudioUnitParameterValueFromString = unsafe { room.asked() };
        let parameter = self.parameter(asked.parameter).ok_or(error::INVALID_PARAMETER)?;
        // SAFETY: a text of the host's, or null.
        let text = unsafe { foundation::read(asked.string) };
        let value = text.and_then(|text| parameter.value_of(&text));
        asked.value = io::narrowed(value.ok_or(error::INVALID_PROPERTY_VALUE)?);
        Ok(room.give(&[asked]))
    }

    /// The name of a clump.
    fn clump_name(&self, room: Room) -> Result<usize, OsStatus> {
        // SAFETY: as above.
        let mut asked: AudioUnitParameterNameInfo = unsafe { room.asked() };
        let shape = self.plugin.shape();
        let name = shape.and_then(|shape| parameters::clump_name(asked.id, shape.extent));
        let name = name.ok_or(error::INVALID_PROPERTY_VALUE)?;
        asked.name = foundation::text(&name).ok_or(error::MEMORY_FULL)?.give();
        Ok(room.give(&[asked]))
    }

    /// The whole of the instance as a dictionary \[AUDIO-UNIT\]: which component it is of, the name of its
    /// preset, and Keptone's state.
    fn class_info(&self, room: Room) -> Result<usize, OsStatus> {
        self.attend();
        let state = self.save().ok_or(error::CANNOT_DO_IN_CURRENT_CONTEXT)?;
        let name = self.main().preset.clone();
        room.give_object(foundation::dictionary(&[
            (preset::VERSION, Entry::Number(0)),
            (preset::KIND, Entry::Number(KIND.cast_signed())),
            (preset::SUBTYPE, Entry::Number(SUBTYPE.cast_signed())),
            (preset::MANUFACTURER, Entry::Number(MANUFACTURER.cast_signed())),
            (preset::NAME, Entry::Text(&name)),
            (STATE, Entry::Data(state.as_bytes())),
        ]))
    }

    /// Takes such a dictionary of an instance of this component, and says whether the preset has another
    /// name with it.
    fn set_class_info(&self, info: Dictionary) -> Result<bool, OsStatus> {
        let codes = [
            (preset::KIND, KIND),
            (preset::SUBTYPE, SUBTYPE),
            (preset::MANUFACTURER, MANUFACTURER),
        ];
        let own = codes
            .iter()
            .all(|&(key, code)| info.number(key) == Some(code.cast_signed()));
        let (Some(state), true) = (info.data(STATE), own) else {
            return Err(error::INVALID_PROPERTY_VALUE);
        };
        self.load(&state, info.text(preset::NAME))
    }

    /// Sets a property.
    pub(crate) fn set_property(&self, id: u32, scope: u32, element: u32, given: Room) -> OsStatus {
        let mut main = self.main();
        let (size, set) = match self.info(&main, id, scope, element) {
            Ok(info) => info,
            Err(error) => return error,
        };
        let mut changes = vec![(id, scope)];
        if given.size < size || size == 0 {
            return error::INVALID_PROPERTY_VALUE;
        }
        let result = match id {
            property::CLASS_INFO => {
                // SAFETY: as many bytes as a pointer has.
                let info = unsafe { given.asked() };
                // SAFETY: a dictionary of the host's, or null.
                let info = unsafe { Dictionary::of(info) };
                drop(main);
                match self.set_class_info(info) {
                    Ok(true) => changes.push((property::PRESENT_PRESET, scope::GLOBAL)),
                    Ok(false) => {}
                    Err(error) => return error,
                }
                self.tell(&changes);
                self.attend();
                return abi::OK;
            }
            property::SAMPLE_RATE => {
                // SAFETY: as many bytes as a rate has.
                let rate: f64 = unsafe { given.asked() };
                changes.push((property::STREAM_FORMAT, scope));
                if is_rate(rate) {
                    let taken = taken(set, rate.to_bits() == main.rate.to_bits());
                    if taken == Ok(true) {
                        main.rate = rate;
                    }
                    taken
                } else {
                    Err(error::INVALID_PROPERTY_VALUE)
                }
            }
            property::STREAM_FORMAT => {
                // SAFETY: as many bytes as a format has.
                let asked: AudioStreamBasicDescription = unsafe { given.asked() };
                changes.push((property::SAMPLE_RATE, scope));
                self.set_format(&mut main, asked, set)
            }
            property::MAXIMUM_FRAMES_PER_SLICE => {
                // SAFETY: as many bytes as a count has.
                let most: u32 = unsafe { given.asked() };
                if most > 0 {
                    let taken = taken(set, most == main.most);
                    if taken == Ok(true) {
                        main.most = most;
                    }
                    taken
                } else {
                    Err(error::INVALID_PROPERTY_VALUE)
                }
            }
            property::PRESENT_PRESET => {
                // SAFETY: as many bytes as a preset has.
                let asked: AuPreset = unsafe { given.asked() };
                // Those from 0 on would be the unit's own, which has none.
                if asked.number < 0 {
                    // SAFETY: a text of the host's, or null.
                    let name = unsafe { foundation::read(asked.name) };
                    Ok(main.rename(name.unwrap_or_else(|| UNTITLED.to_owned())))
                } else {
                    Err(error::INVALID_PROPERTY_VALUE)
                }
            }
            property::MIDI_OUTPUT_CALLBACK => {
                // SAFETY: as many bytes as the structure has, whose function is the host's, or null.
                let asked: AuMidiOutputCallbackStruct = unsafe { given.asked() };
                drop(main);
                let about = About(asked.user_data);
                self.call(|calls| calls.dumps = asked.callback.map(|call| (call, about)));
                return abi::OK;
            }
            _ => Err(error::PROPERTY_NOT_WRITABLE),
        };
        match result {
            Ok(true) => {
                changes.extend(self.changes(&mut main));
                drop(main);
                self.tell(&changes);
                abi::OK
            }
            Ok(false) => abi::OK,
            Err(error) => error,
        }
    }

    /// Takes a format of the output where that is one of 32 or 64 bits with as many channels as there
    /// are, which the host may or may not change for now.
    fn set_format(&self, main: &mut Main, asked: AudioStreamBasicDescription, set: bool) -> Result<bool, OsStatus> {
        let (rate, wide) = (asked.sample_rate, asked.bits_per_channel == 64);
        let own = format((rate, wide), self.channels());
        if !is_rate(rate) || asked != own {
            return Err(error::FORMAT_NOT_SUPPORTED);
        }
        let taken = taken(set, own == format((main.rate, main.wide), self.channels()));
        if taken == Ok(true) {
            (main.rate, main.wide) = (rate, wide);
        }
        taken
    }
}
