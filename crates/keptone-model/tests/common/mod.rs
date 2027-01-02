// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the tests of keptone-model share: a random source, and DX7 dumps made
//! by the tests themselves, from \[DEXED-SYSEX\]'s layout stated again here,
//! not from the crate's.

#![allow(dead_code, reason = "each test file takes what it needs of this module")]

use keptone_model::graph::{Edge, Graph, Kind, Refusal};

/// `SplitMix64`, the generator kiral's tests use: a 64-bit state advanced by a
/// constant and mixed, so that a seed gives the same sequence on every system.
#[derive(Debug, Clone)]
pub struct SplitMix64(pub u64);

impl SplitMix64 {
    /// The next 64 bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A uniform integer of [0, n), n not 0.
    pub fn below(&mut self, n: usize) -> usize {
        let n = u64::try_from(n).expect("a usize of 64 bits at most");
        usize::try_from(self.next_u64() % n).expect("below a usize")
    }

    /// A uniform integer of [0, largest].
    pub fn up_to(&mut self, largest: u8) -> u8 {
        u8::try_from(self.next_u64() % (u64::from(largest) + 1)).expect("below 256")
    }

    /// A uniform byte.
    pub fn byte(&mut self) -> u8 {
        self.next_u64().to_le_bytes()[0]
    }
}

/// A graph of six operators drawn at random, of few edges or many, any of the operators carriers.
pub fn random_graph(random: &mut SplitMix64, operators: usize) -> Graph {
    let chance = 1 + random.below(3);
    let mut edges = Vec::new();
    for (from, to) in (0..operators).flat_map(|from| (0..operators).map(move |to| (from, to))) {
        if random.below(operators) < chance {
            let kind = if random.below(3) == 0 {
                Kind::Feedback
            } else {
                Kind::Modulation
            };
            edges.push(Edge { from, to, kind });
        }
    }
    let carriers: Vec<usize> = (0..operators).filter(|_| random.below(2) == 0).collect();
    loop {
        match Graph::new(operators, edges.iter().copied(), carriers.iter().copied()) {
            Ok(graph) => return graph,
            // One of each loop of modulations alone feeds back.
            Err(Refusal::Loop(round)) => {
                let closing = edges.iter_mut().find(|edge| **edge == round[0]);
                closing.expect("one of its edges").kind = Kind::Feedback;
            }
            Err(refusal) => panic!("{refusal}"),
        }
    }
}

/// The largest step of each of an operator's 21 parameters, in the order of
/// the single-voice dump \[DEXED-SYSEX\]: R1 to R4, L1 to L4, the break point
/// and the left and right depths 0–99; the left and right curves 0–3; the rate
/// scaling 0–7; the amplitude sensitivity 0–3; the velocity sensitivity 0–7;
/// the output level 0–99; the mode 0–1; the coarse frequency 0–31; the fine
/// frequency 0–99; the detune 0–14.
const OPERATOR_LARGEST: [u8; 21] = [
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 3, 3, 7, 3, 7, 99, 1, 31, 99, 14,
];

/// The largest step of each of the voice's own 19 parameters, 126 to 144: the
/// pitch envelope's rates and levels 0–99; the algorithm 0–31; the feedback
/// 0–7; the oscillators' key sync 0–1; the LFO's speed, delay and pitch and
/// amplitude depths 0–99; its key sync 0–1; its wave 0–5; the pitch
/// sensitivity 0–7; the transposition 0–48.
const VOICE_LARGEST: [u8; 19] = [99, 99, 99, 99, 99, 99, 99, 99, 31, 7, 1, 99, 99, 99, 99, 1, 5, 7, 48];

/// The largest step of the parameter of a single-voice dump's byte of this
/// number, below 155; the ten bytes of the name take any seven bits.
pub fn largest(number: usize) -> u8 {
    match number {
        0..126 => OPERATOR_LARGEST[number % 21],
        126..145 => VOICE_LARGEST[number - 126],
        _ => 0x7f,
    }
}

/// The largest step that each of an operator's 21 parameters' fields holds in a
/// packed voice \[DEXED-SYSEX\]: a byte of seven bits for R1 to R4, L1 to L4,
/// the break point, the depths, the output level and the fine frequency; two
/// bits for each curve; three for the rate scaling; two for the amplitude
/// sensitivity and three for the velocity sensitivity; one for the mode; five
/// for the coarse frequency; and four for the detune, 0–15, of its 0–14.
const OPERATOR_PACKED_LARGEST: [u8; 21] = [
    127, 127, 127, 127, 127, 127, 127, 127, 127, 127, 127, 3, 3, 7, 3, 7, 127, 1, 31, 127, 15,
];

/// The largest step that each of the voice's own 19 parameters' fields holds
/// in a packed voice: a byte for the pitch envelope's rates and levels; five
/// bits for the algorithm; three for the feedback and one for the oscillators'
/// key sync; a byte for the LFO's speed, delay and depths; one bit for its key
/// sync, three for its wave and three for the pitch sensitivity; and a byte for
/// the transposition.
const VOICE_PACKED_LARGEST: [u8; 19] = [
    127, 127, 127, 127, 127, 127, 127, 127, 31, 7, 1, 127, 127, 127, 127, 1, 7, 7, 127,
];

/// The largest step that the field of the single-voice dump's byte of this
/// number, below 155, holds in a packed voice: a step beyond its parameter's
/// largest that it holds is a number's beyond its scale.
pub fn packed_largest(number: usize) -> u8 {
    match number {
        0..126 => OPERATOR_PACKED_LARGEST[number % 21],
        126..145 => VOICE_PACKED_LARGEST[number - 126],
        _ => 0x7f,
    }
}

/// The largest step of the voice parameter of this number, below 156, in a
/// parameter change: a single-voice dump's, and for 155, which only a parameter
/// change carries, the operators' switches, a bit each in the low six bits
/// \[DX7-MANUAL\] p. 31.
pub fn largest_in_change(number: usize) -> u8 {
    if number == 155 { 0x3f } else { largest(number) }
}

/// The largest step of each function parameter, 64 to 77 \[DX7-MANUAL\] p. 31:
/// mono/poly 0–1; the pitch bend's range and step 0–12; the portamento's mode
/// and glissando 0–1 and its time 0–99; then the range, 0–99, and the
/// assignment, 0–7, of the modulation wheel, the foot controller, the breath
/// controller and the aftertouch.
pub const FUNCTION_LARGEST: [u8; 14] = [1, 12, 12, 1, 1, 99, 99, 7, 99, 7, 99, 7, 99, 7];

/// Where each of an operator's 21 parameters lies in its 17 bytes of a packed
/// voice \[DEXED-SYSEX\], and at which bit: R1 to R4 and L1 to L4 in bytes 0
/// to 7; the break point and the depths in 8 to 10; the left and right curves
/// in 11 at bits 0 and 2; the rate scaling in 12 at bit 0; the amplitude and
/// velocity sensitivities in 13 at bits 0 and 2; the output level in 14; the
/// mode and the coarse frequency in 15 at bits 0 and 1; the fine frequency in
/// 16; the detune in 12 at bit 3.
const OPERATOR_PACKING: [(usize, u8); 21] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 0),
    (11, 2),
    (12, 0),
    (13, 0),
    (13, 2),
    (14, 0),
    (15, 0),
    (15, 1),
    (16, 0),
    (12, 3),
];

/// Where each of the voice's own 19 parameters lies in a packed voice, and at
/// which bit: the pitch envelope in bytes 102 to 109; the algorithm in 110; the
/// feedback and the oscillators' key sync in 111 at bits 0 and 3; the LFO's
/// speed, delay and depths in 112 to 115; its key sync and wave and the pitch
/// sensitivity in 116 at bits 0, 1 and 4; the transposition in 117.
const VOICE_PACKING: [(usize, u8); 19] = [
    (102, 0),
    (103, 0),
    (104, 0),
    (105, 0),
    (106, 0),
    (107, 0),
    (108, 0),
    (109, 0),
    (110, 0),
    (111, 0),
    (111, 3),
    (112, 0),
    (113, 0),
    (114, 0),
    (115, 0),
    (116, 0),
    (116, 1),
    (116, 4),
    (117, 0),
];

/// The 128 bytes of a packed voice of a single-voice dump's 155, laid out by
/// the tables above; the name's ten bytes are its last ten.
pub fn pack(steps: &[u8]) -> Vec<u8> {
    assert_eq!(steps.len(), 155);
    let mut packed = vec![0; 128];
    for (number, &step) in steps.iter().enumerate() {
        let (byte, bit) = match number {
            0..126 => {
                let (byte, bit) = OPERATOR_PACKING[number % 21];
                (17 * (number / 21) + byte, bit)
            }
            126..145 => VOICE_PACKING[number - 126],
            _ => (number - 145 + 118, 0),
        };
        packed[byte] |= step << bit;
    }
    packed
}

/// The checksum of a dump's data: what makes their sum with it a multiple of
/// 128.
pub fn checksum(data: &[u8]) -> u8 {
    let sum: u32 = data.iter().map(|&byte| u32::from(byte)).sum();
    u8::try_from((128 - sum % 128) % 128).expect("below 128")
}

/// A dump's message: F0, Yamaha's ID, the sub-status 0 and the channel, the
/// format, the byte count in two bytes of seven bits, the data, their checksum
/// and F7.
pub fn dump(channel: u8, format: u8, data: &[u8]) -> Vec<u8> {
    let count = data.len();
    let mut message = vec![
        0xf0,
        0x43,
        channel,
        format,
        u8::try_from(count >> 7).expect("a count below 2^14"),
        u8::try_from(count & 0x7f).expect("seven bits"),
    ];
    message.extend_from_slice(data);
    message.push(checksum(data));
    message.push(0xf7);
    message
}

/// The 155 bytes of a single-voice dump of random steps, each within its
/// range.
pub fn random_steps(random: &mut SplitMix64) -> Vec<u8> {
    (0..155).map(|number| random.up_to(largest(number))).collect()
}

/// A valid single-voice dump of random steps, on a channel.
pub fn random_voice(random: &mut SplitMix64, channel: u8) -> Vec<u8> {
    dump(channel, 0, &random_steps(random))
}

/// The steps of 32 random voices, and a valid 32-voice dump of them, on a
/// channel.
pub fn random_bank(random: &mut SplitMix64, channel: u8) -> (Vec<Vec<u8>>, Vec<u8>) {
    let steps: Vec<Vec<u8>> = (0..32).map(|_| random_steps(random)).collect();
    let data: Vec<u8> = steps.iter().flat_map(|steps| pack(steps)).collect();
    let message = dump(channel, 9, &data);
    (steps, message)
}

/// The largest step of each byte of a side's thirty in the dump of one
/// performance, as \[DX5-FORMAT\] and, for the sensitivities to single keys and
/// their rates at 17 to 25, \[DX1-SERVICE\] p. 10 give them: the voice's number at
/// 0 any seven bits, the source select at 1 0–16; mono/poly at 2 0–1; the pitch
/// bend's range and step at 3 and 4 0–12; the portamento's time at 5 0–99,
/// glissando, mode and pedal at 6 to 8 0–1; the sensitivity 0–15 and the
/// assignment 0–7 of the modulation wheel, the foot controller, the aftertouch and
/// the breath controller at 9 to 16; the sensitivities at 17 to 23 0–15 and the
/// rates at 24 and 25 0–99; the attenuation at 26 0–7; the program output and the
/// sustain pedal at 27 and 28 0–1; and the key shift at 29 0–48.
const SIDE_LARGEST: [u8; 30] = [
    0x7f, 16, 1, 12, 12, 99, 1, 1, 1, 15, 7, 15, 7, 15, 7, 15, 7, 15, 15, 15, 15, 15, 15, 15, 99, 99, 7, 1, 1, 48,
];

/// The largest step of the byte of this number, below 94, of the dump of one
/// performance: side A's thirty, side B's, the key assign mode at 60 0–2, the voice
/// memory select at 61 0–1, the dual mode's detune at 62 0–15, the split point at 63
/// 0–99, and the name at 64 to 93, which takes any seven bits.
pub fn performance_largest(number: usize) -> u8 {
    match number {
        0..=59 => SIDE_LARGEST[number % 30],
        60 => 2,
        61 => 1,
        62 => 15,
        63 => 99,
        _ => 0x7f,
    }
}

/// The steps that the initial performance of \[DX1-MANUAL\] p. 44 has of what the
/// dump of 64 has no place for, by their offsets among a side's thirty: no
/// sensitivity to single keys, and its rates at 99.
pub const SINGLE_KEYS: [(usize, u8); 9] = [
    (17, 0),
    (18, 0),
    (19, 0),
    (20, 0),
    (21, 0),
    (22, 0),
    (23, 0),
    (24, 99),
    (25, 99),
];

/// Where some of a field's bits lie: their byte, the bit there of the lowest of
/// them, that bit's place in the field, and how many they are.
type Bits = (usize, u8, u8, u8);

/// Where each of a side's fields lies in its sixteen bytes of a packed
/// performance \[DX5-FORMAT\] \[DX5-DUMPS\], by its byte in the dump of one: a
/// list of (byte, bit, the field's own lowest bit, width). The voice's number has
/// its low six bits in byte 0 at bit 0 and its high one in byte 14 at bit 6; the
/// source select lies in byte 3 at bit 3; mono/poly in byte 0 at bit 6; the pitch
/// bend's range in byte 1 at bit 0, and its step's low three bits in byte 1 at bit 4
/// and its high bit in byte 15 at bit 6; the portamento's time in byte 2, its
/// glissando, mode and pedal in byte 3 at bits 0, 1 and 2; the sensitivity and the
/// assignment of the four controllers in bytes 4 to 7 at bits 0 and 4; the
/// attenuation, the program output and the sustain pedal in byte 14 at bits 0, 3 and
/// 4; and the key shift in byte 15 at bit 0.
const SIDE_PACKING: [(usize, &[Bits]); 21] = [
    (0, &[(0, 0, 0, 6), (14, 6, 6, 1)]),
    (1, &[(3, 3, 0, 4)]),
    (2, &[(0, 6, 0, 1)]),
    (3, &[(1, 0, 0, 4)]),
    (4, &[(1, 4, 0, 3), (15, 6, 3, 1)]),
    (5, &[(2, 0, 0, 7)]),
    (6, &[(3, 0, 0, 1)]),
    (7, &[(3, 1, 0, 1)]),
    (8, &[(3, 2, 0, 1)]),
    (9, &[(4, 0, 0, 4)]),
    (10, &[(4, 4, 0, 3)]),
    (11, &[(5, 0, 0, 4)]),
    (12, &[(5, 4, 0, 3)]),
    (13, &[(6, 0, 0, 4)]),
    (14, &[(6, 4, 0, 3)]),
    (15, &[(7, 0, 0, 4)]),
    (16, &[(7, 4, 0, 3)]),
    (26, &[(14, 0, 0, 3)]),
    (27, &[(14, 3, 0, 1)]),
    (28, &[(14, 4, 0, 1)]),
    (29, &[(15, 0, 0, 6)]),
];

/// The 64 bytes of a packed performance of the 94 steps of the dump of one, laid
/// out by the table above: side A in bytes 0 to 15, side B in 16 to 31, the dual
/// mode's detune, the voice memory select and the key assign mode in byte 32 at
/// bits 3, 2 and 0, the split point in 33 and the name in 34 to 63; and of what it
/// has of each side in the place of the sensitivities to single keys: six bytes at
/// 8 to 13, and a bit at bit 5 of 14.
pub fn pack_performance(steps: &[u8], keys: [[u8; 7]; 2]) -> Vec<u8> {
    assert_eq!(steps.len(), 94);
    let mut packed = vec![0; 64];
    for (side, keys) in keys.into_iter().enumerate() {
        for (offset, places) in SIDE_PACKING {
            let step = steps[30 * side + offset];
            for &(byte, bit, low, width) in places {
                packed[16 * side + byte] |= (step >> low & ((1 << width) - 1)) << bit;
            }
        }
        packed[16 * side + 8..16 * side + 14].copy_from_slice(&keys[..6]);
        packed[16 * side + 14] |= keys[6] << 5;
    }
    packed[32] = steps[62] << 3 | steps[61] << 2 | steps[60];
    packed[33..].copy_from_slice(&steps[63..]);
    packed
}

/// The 94 bytes of the dump of one performance of random steps, each within
/// its range.
pub fn random_performance_steps(random: &mut SplitMix64) -> Vec<u8> {
    (0..94)
        .map(|number| random.up_to(performance_largest(number)))
        .collect()
}

/// A performance of the dump of 64: its steps, as the dump of one has them, and
/// each side's bytes in the place of its sensitivities to single keys.
pub type Packed = (Vec<u8>, [[u8; 7]; 2]);

/// Random performances, as the dump of 64 holds them, the source select no more
/// than 15 and the sensitivities to single keys the initial performance's; and a
/// valid dump of 64 of them, on a channel.
pub fn random_performances(random: &mut SplitMix64, channel: u8) -> (Vec<Packed>, Vec<u8>) {
    let performances: Vec<Packed> = (0..64)
        .map(|_| {
            let mut steps = random_performance_steps(random);
            for side in [0, 30] {
                steps[side + 1] = steps[side + 1].min(15);
                for (offset, step) in SINGLE_KEYS {
                    steps[side + offset] = step;
                }
            }
            let keys =
                std::array::from_fn(|_| std::array::from_fn(|place| random.up_to(if place < 6 { 0x7f } else { 1 })));
            (steps, keys)
        })
        .collect();
    let data: Vec<u8> = performances
        .iter()
        .flat_map(|(steps, keys)| pack_performance(steps, *keys))
        .collect();
    let message = dump(channel, 2, &data);
    (performances, message)
}

/// The largest step of each of the DX7II supplement's 49 parameters, in the
/// order of the ACED format \[DX7II-MANUAL\] p. Add-9, parameters 0 to 38 and
/// 64 to 73: the operators' scaling modes 0–1 and amplitude modulation
/// sensitivities 0–7, OP6's first; the pitch envelope's range 0–3, the LFO's
/// key trigger and velocity's switch of the pitch envelope 0–1, mono/poly with
/// unison 0–3; the pitch bend's range and step 0–12 and mode 0–3, as
/// \[DX7S-MANUAL\] p. Add-10 has it, normal at 0 among them; the random
/// pitch 0–7; the portamento's mode 0–1, step 0–12 and time 0–99; the
/// modulation wheel's three ranges, the first foot controller's four, the
/// breath controller's and the aftertouch's three with a pitch bias 0–100;
/// the pitch envelope's rate scaling 0–7; the second foot controller's and
/// the MIDI controller's four ranges; the unison's detune 0–7; and the first
/// foot controller's switch to the slider 0–1.
const SUPPLEMENT_LARGEST: [u8; 49] = [
    1, 1, 1, 1, 1, 1, 7, 7, 7, 7, 7, 7, 3, 1, 1, 3, 12, 12, 3, 7, 1, 12, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    100, 99, 99, 99, 100, 7, 99, 99, 99, 99, 99, 99, 99, 99, 7, 1,
];

/// The largest step of the supplement's parameter at this place of the ACED
/// format.
pub fn supplement_largest(index: usize) -> u8 {
    SUPPLEMENT_LARGEST[index]
}

/// Where the supplement's parameter at this place of the ACED format lies in a
/// packed supplement \[DX7II-MANUAL\] p. Add-12, its byte and its lowest bit:
/// the scaling modes of OP6 to OP1 in byte 0 at bits 0 to 5; the amplitude
/// modulation sensitivities of OP6 and OP5 in byte 1 at bits 0 and 3, of OP4
/// and OP3 in byte 2, of OP2 and OP1 in byte 3; the pitch envelope's range,
/// the LFO's key trigger, velocity's switch and the random pitch in byte 4 at
/// bits 0, 2, 3 and 4; mono/poly with unison and the pitch bend's range in
/// byte 5 at bits 0 and 2; its step and mode in byte 6 at bits 0 and 4; the
/// portamento's mode and step in byte 7 at bits 0 and 1; the portamento's
/// time and the ranges to the aftertouch's pitch bias in bytes 8 to 23; the
/// pitch envelope's rate scaling in byte 24; the second foot controller's and
/// the MIDI controller's ranges in bytes 26 to 33; the unison's detune and the
/// slider's switch in byte 34 at bits 0 and 3.
pub fn supplement_place(index: usize) -> (usize, u32) {
    match index {
        0..=5 => (0, u32::try_from(index).expect("below 6")),
        6 => (1, 0),
        7 => (1, 3),
        8 => (2, 0),
        9 => (2, 3),
        10 => (3, 0),
        11 => (3, 3),
        12 => (4, 0),
        13 => (4, 2),
        14 => (4, 3),
        15 => (5, 0),
        16 => (5, 2),
        17 => (6, 0),
        18 => (6, 4),
        19 => (4, 4),
        20 => (7, 0),
        21 => (7, 1),
        22..=37 => (index - 14, 0),
        38 => (24, 0),
        39..=46 => (index - 13, 0),
        47 => (34, 0),
        _ => (34, 3),
    }
}

/// The bits of a field whose largest step is this.
fn width(largest: u8) -> u32 {
    largest.bit_width()
}

/// The 35 bytes of a packed supplement of the 49 steps of the ACED format,
/// laid out by [`supplement_place`].
pub fn pack_supplement(steps: &[u8]) -> Vec<u8> {
    assert_eq!(steps.len(), 49);
    let mut packed = vec![0; 35];
    for (index, &step) in steps.iter().enumerate() {
        let (byte, bit) = supplement_place(index);
        packed[byte] |= step << bit;
    }
    packed
}

/// The bits that each of a packed supplement's 35 bytes uses, by
/// [`supplement_place`] and each field's width; the others are unused.
pub fn supplement_used() -> Vec<u8> {
    let mut used = vec![0; 35];
    for (index, &largest) in SUPPLEMENT_LARGEST.iter().enumerate() {
        let (byte, bit) = supplement_place(index);
        used[byte] |= ((1 << width(largest)) - 1) << bit;
    }
    used
}

/// The 49 bytes of the dump of one supplement of random steps, each within its
/// range.
pub fn random_supplement_steps(random: &mut SplitMix64) -> Vec<u8> {
    SUPPLEMENT_LARGEST
        .iter()
        .map(|&largest| random.up_to(largest))
        .collect()
}

/// The steps of 32 random supplements, and a valid dump of 32 of them, on a
/// channel.
pub fn random_supplements(random: &mut SplitMix64, channel: u8) -> (Vec<Vec<u8>>, Vec<u8>) {
    let steps: Vec<Vec<u8>> = (0..32).map(|_| random_supplement_steps(random)).collect();
    let data: Vec<u8> = steps.iter().flat_map(|steps| pack_supplement(steps)).collect();
    let message = dump(channel, 6, &data);
    (steps, message)
}

/// The smallest and largest step of each of the DX7II performance's 51
/// parameters, in the order of the PCED format, as \[DX7II-MANUAL\] p. Add-10
/// and \[DX7S-MANUAL\] p. Add-11 give them, the wider where they differ: the
/// play mode 0–2; the voices' numbers 0–127; the micro tuning's table 0–74,
/// key 0–11 and switches 0–3; the dual detune 0–7; the split point 0–127; the
/// forced damp 0–1; the sustain switches, the foot switch's assignment and
/// switches 0–3; the soft pedal's range 0–7; the note shifts 0–48; the balance
/// 0–100 and the total volume 0–99; the sliders' assignments 0–105 and 0–109
/// and their switches 0–15; the pan's mode 0–3, range 0–99, assignment 0–2
/// and envelope 0–99; the name's twenty bytes of seven bits.
const DX7II_PERFORMANCE_LARGEST: [u8; 31] = [
    2, 127, 127, 74, 11, 3, 7, 127, 1, 3, 3, 3, 7, 48, 48, 100, 99, 105, 109, 15, 3, 99, 2, 99, 99, 99, 99, 99, 99, 99,
    99,
];

/// The largest step of the DX7II performance's parameter of this number, below
/// 51.
pub fn dx7ii_performance_largest(number: usize) -> u8 {
    DX7II_PERFORMANCE_LARGEST.get(number).copied().unwrap_or(0x7f)
}

/// The range of each of the DX7II system set-up's first 20 bytes, its
/// parameters 64 to 83 \[DX7II-MANUAL\] p. Add-13 \[DX7S-MANUAL\] p. Add-14,
/// the wider where they differ: the transmit channel 0–15; its switch 0–1; the
/// receive channels 0–16; the omni 0–1; the MIDI controllers' and the
/// sliders' numbers 0–127, every one that MIDI's seven bits name (9–31 and
/// 5–31 on the DX7s, 11–31 on the DX7II); the key filter and the program
/// change mode 0–2; the local switch and the blocks 0–1; the system channel
/// 0–15 and its switch 0–1; the cartridge banks 0–15; the memory protect 0–3.
/// The bytes after them, 20 to 101, take any seven bits.
const SYSTEM_RANGES: [(u8, u8); 20] = [
    (0, 15),
    (0, 1),
    (0, 16),
    (0, 16),
    (0, 1),
    (0, 0x7f),
    (0, 0x7f),
    (0, 0x7f),
    (0, 0x7f),
    (0, 2),
    (0, 2),
    (0, 1),
    (0, 1),
    (0, 1),
    (0, 15),
    (0, 1),
    (0, 15),
    (0, 15),
    (0, 15),
    (0, 3),
];

/// The smallest and largest step of the DX7II system set-up's byte of this
/// number, below 102.
pub fn system_range(byte: usize) -> (u8, u8) {
    SYSTEM_RANGES.get(byte).copied().unwrap_or((0, 0x7f))
}

/// A universal bulk dump of one group, on a channel \[DX7II-MANUAL\]: F0, 43,
/// the sub-status 0 and the channel, 7E, the byte count of the names and the
/// data, the classification name and the data format name, the data, the
/// checksum of the names and the data, F7.
pub fn universal(channel: u8, names: &[u8; 10], data: &[u8]) -> Vec<u8> {
    let counted: Vec<u8> = names.iter().chain(data).copied().collect();
    let count = counted.len();
    let mut message = vec![
        0xf0,
        0x43,
        channel,
        0x7e,
        u8::try_from(count >> 7).expect("a count below 2^14"),
        u8::try_from(count & 0x7f).expect("seven bits"),
    ];
    message.extend_from_slice(&counted);
    message.push(checksum(&counted));
    message.push(0xf7);
    message
}

/// The 51 bytes of a DX7II performance of random steps, each within its range.
pub fn random_dx7ii_performance(random: &mut SplitMix64) -> Vec<u8> {
    (0..51)
        .map(|number| random.up_to(dx7ii_performance_largest(number)))
        .collect()
}

/// The 102 bytes of a DX7II system set-up of random steps, each within its
/// range.
pub fn random_system_setup(random: &mut SplitMix64) -> Vec<u8> {
    (0..102)
        .map(|byte| {
            let (smallest, largest) = system_range(byte);
            smallest + random.up_to(largest - smallest)
        })
        .collect()
}

/// The 85 bytes of a DX7s system set-up of random steps, each within its
/// range: the DX7II's but for the 17, 20 to 36, that have no name
/// \[DX7S-MANUAL\].
pub fn random_dx7s_system_setup(random: &mut SplitMix64) -> Vec<u8> {
    let steps = random_system_setup(random);
    [&steps[..20], &steps[37..]].concat()
}

/// A universal bulk dump of a group for each of `groups`, on a channel, each
/// group as [`universal`] writes it: its count, the names, its data and the
/// checksum of the names and the data \[DX7II-MANUAL\] p. Add-4.
pub fn universal_groups(channel: u8, names: &[u8; 10], groups: &[Vec<u8>]) -> Vec<u8> {
    let mut message = vec![0xf0, 0x43, channel, 0x7e];
    for data in groups {
        let one = universal(channel, names, data);
        // A group is what lies between the header's four bytes and F7.
        message.extend_from_slice(&one[4..one.len() - 1]);
    }
    message.push(0xf7);
    message
}

/// The largest step of a key of a micro tuning: 84 · 128 + 42
/// \[DX7II-MANUAL\] p. Add-14.
pub const MICRO_TUNING_LARGEST: u16 = 10794;

/// The 256 bytes of a micro tuning of the 128 keys' steps: each step's high
/// seven bits, then its low seven.
pub fn micro_tuning_bytes(steps: &[u16; 128]) -> Vec<u8> {
    steps
        .iter()
        .flat_map(|&step| {
            [
                u8::try_from(step >> 7).expect("a step below 2^14"),
                u8::try_from(step & 0x7f).expect("seven bits"),
            ]
        })
        .collect()
}

/// The steps of a micro tuning's 128 keys at random, each no more than 10794.
pub fn random_micro_tuning_steps(random: &mut SplitMix64) -> [u16; 128] {
    std::array::from_fn(|_| u16::try_from(random.below(usize::from(MICRO_TUNING_LARGEST) + 1)).expect("below 10795"))
}

/// The 492 bytes of a fractional scaling of its 246 bytes, in the order of the
/// dump: each byte's high four bits and then its low four, each sent as the
/// byte 0x30 above them \[DX7S-MANUAL\] p. Add-4.
pub fn scaling_bytes(bytes: &[u8; 246]) -> Vec<u8> {
    bytes
        .iter()
        .flat_map(|&byte| [0x30 + (byte >> 4), 0x30 + (byte & 0x0f)])
        .collect()
}

/// The 246 bytes of a fractional scaling at random: for each operator from
/// OP6, its offset's byte and the levels of its 40 groups of keys, any byte
/// each \[DX7II-MANUAL\] p. Add-15.
pub fn random_scaling_bytes(random: &mut SplitMix64) -> [u8; 246] {
    std::array::from_fn(|_| random.byte())
}

/// The largest step of each of a TX802 performance's twelve parameters of a
/// tone generator \[TX802-SYSEX\] Table 3, eight numbers each: the voice channel
/// offset 0–7, the receive channel 0–16, the voice 0–255, the detune 0–14, the
/// volume 0–99, the output 0–3, the lowest and highest keys 0–127, the note
/// shift 0–48, the forced damp and the key assign group 0–1, the micro tuning
/// table 0–254. The name's twenty bytes take any eight bits.
const TX802_LARGEST: [u8; 12] = [7, 16, 255, 14, 99, 3, 127, 127, 48, 1, 1, 254];

/// The largest step of the TX802 performance's parameter of this number, below
/// 116.
pub fn tx802_performance_largest(number: usize) -> u8 {
    if number < 96 { TX802_LARGEST[number / 8] } else { 0xff }
}

/// The 116 steps of a TX802 performance at random, each within its range.
pub fn random_tx802_performance(random: &mut SplitMix64) -> [u8; 116] {
    std::array::from_fn(|number| random.up_to(tx802_performance_largest(number)))
}

/// The hexadecimal digits of bytes, '0' to '9' and 'A' to 'F', the high first
/// \[TX802-SYSEX\].
pub fn hex_digits(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .flat_map(|byte| format!("{byte:02X}").into_bytes())
        .collect()
}

/// The 84 bytes of a packed TX802 performance of its 116 steps \[TX802-SYSEX\]
/// Table 5: the voice channel offset in bits 7–5 and the receive channel in
/// bits 4–0; the voices; the micro tuning tables; the volumes; the detune in
/// bits 6–3, as the TX802's dumps hold it, the key assign group in bit 2 and
/// the output in bits 1–0; the lowest keys; the highest; the forced damp in bit
/// 6 and the note shift in bits 5–0; the name.
pub fn pack_tx802(steps: &[u8; 116]) -> [u8; 84] {
    let mut packed = [0; 84];
    for tone in 0..8 {
        let step = |kind: usize| steps[kind * 8 + tone];
        packed[tone] = step(0) << 5 | step(1);
        packed[8 + tone] = step(2);
        packed[16 + tone] = step(11);
        packed[24 + tone] = step(4);
        packed[32 + tone] = step(3) << 3 | step(10) << 2 | step(5);
        packed[40 + tone] = step(6);
        packed[48 + tone] = step(7);
        packed[56 + tone] = step(9) << 6 | step(8);
    }
    packed[64..].copy_from_slice(&steps[96..]);
    packed
}

/// A universal bulk dump of the TX802's performances, a group for each of
/// `groups`, on a channel: the count of each group is of its data alone, the
/// names not counted, and its checksum of the names and the data
/// \[TX802-SYSEX\] Fig. 1.
pub fn tx802_universal(channel: u8, names: &[u8; 10], groups: &[Vec<u8>]) -> Vec<u8> {
    let mut message = vec![0xf0, 0x43, channel, 0x7e];
    for data in groups {
        let count = data.len();
        message.push(u8::try_from(count >> 7).expect("a count below 2^14"));
        message.push(u8::try_from(count & 0x7f).expect("seven bits"));
        let counted: Vec<u8> = names.iter().chain(data).copied().collect();
        message.extend_from_slice(&counted);
        message.push(checksum(&counted));
    }
    message.push(0xf7);
    message
}

/// The steps each of the TX802 system set-up's first thirteen bytes takes
/// \[TX802-SYSEX\] Table 6, as the smallest and largest: the performance's
/// channel 0–17, the device number 0–17, the voice block 0–1, the program
/// change, aftertouch and pitch bend switches 0–17, the note switch 0–2, the
/// program table's switch 0–1, the three banks 0–15, the master tune 0–127,
/// the control change switch 0–17.
const TX802_SYSTEM_RANGES: [u8; 13] = [17, 17, 1, 17, 17, 17, 2, 1, 15, 15, 15, 127, 17];

/// The steps an entry of the TX802's table of control changes takes.
pub const TX802_CONTROLS: [u8; 8] = [0, 1, 2, 4, 5, 7, 64, 65];

/// Whether the TX802 system set-up's byte of this number, below 263, takes
/// this step: its range, an entry of the control table one of the eight, an
/// entry of the program table any seven bits.
pub fn tx802_system_takes(byte: usize, step: u8) -> bool {
    match byte {
        0..13 => step <= TX802_SYSTEM_RANGES[byte],
        13..135 => TX802_CONTROLS.contains(&step),
        _ => step < 0x80,
    }
}

/// The 263 bytes of a TX802 system set-up at random, each a step its byte
/// takes.
pub fn random_tx802_system(random: &mut SplitMix64) -> Vec<u8> {
    (0..263)
        .map(|byte| match byte {
            0..13 => random.up_to(TX802_SYSTEM_RANGES[byte]),
            13..135 => TX802_CONTROLS[random.below(8)],
            _ => random.up_to(0x7f),
        })
        .collect()
}
