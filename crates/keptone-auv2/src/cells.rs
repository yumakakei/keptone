// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The parameters' values as a host reads them and sets them, on any thread and without waiting for
//! the one that renders (docs/DESIGN.md §7.2).
//!
//! Each parameter has a cell of 64 bits: a value in 32, as the format has it, a mark, and a number of
//! 31. A value that the host has set is marked for as long as no render has taken it, and its number is
//! the frame of the next render at which it acts. One without a mark is that which sounds, or will once
//! the render finds the state with which it came, whose number it has among those that the instance was
//! given.
//!
//! Three write into a cell: whoever sets a value for the host; the main thread, where it gives a state;
//! and the render, which puts what a parameter has come to in the place of the marked value that it has
//! taken, or of one of the state that it has. Each of these is an exchange for just what was there, so that
//! nothing that comes meanwhile is lost, but for the main thread's: a state replaces whatever there is, and
//! before it does, the cells say its number, by which a render knows that a marked value may be one that
//! the host has set over a value of a state that it has yet to find.

use core::sync::atomic::{AtomicU64, Ordering};

use keptone_host::io;
use keptone_host::parameters::{Extent, Parameter};
use keptone_host::values::Values;
use keptone_math::room;
use keptone_model::id::ParameterId;

/// The mark, above the value's 32 bits, the first bit of the number, and the largest that there is.
const MARK: u64 = 1 << 32;
const NUMBER: u32 = 33;
const LAST: u32 = u32::MAX >> 1;

/// What a cell holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Held(u64);

impl Held {
    /// A value that the host has set, at a frame of the next render, or at the last that a cell holds.
    fn set(value: f32, at: u32) -> Self {
        Self(u64::from(value.to_bits()) | MARK | u64::from(at.min(LAST)) << NUMBER)
    }

    /// One of a state of this number, or that one of its values has come to.
    fn sounding(value: f32, state: u64) -> Self {
        Self(u64::from(value.to_bits()) | (state & u64::from(LAST)) << NUMBER)
    }

    /// The value.
    pub(crate) fn value(self) -> f32 {
        f32::from_bits(u32::try_from(self.0 & (MARK - 1)).unwrap_or(0))
    }

    /// The frame at which it acts, none for one that sounds.
    pub(crate) fn frame(self) -> Option<u32> {
        (self.0 & MARK != 0).then(|| u32::try_from(self.0 >> NUMBER).unwrap_or(LAST))
    }

    /// Whether it is one of the state of this number.
    fn is_of(self, state: u64) -> bool {
        self.0 & MARK == 0 && self.0 >> NUMBER == state & u64::from(LAST)
    }
}

/// The value that a parameter which has one is to have where a host gives it another
/// ([`Parameter::taken`]): the same where the host means that, and none where what it gives stands for
/// none.
fn taken(parameter: Parameter, value: f32, given: f32) -> Option<f32> {
    let [now, next] = [value, given].map(f64::from);
    parameter.has_one_for(next).then(|| match parameter.taken(now, next) {
        // A number is taken as it is.
        Some(_) if parameter.is_number() => given,
        Some(whole) => io::narrowed(whole),
        None => value,
    })
}

/// The value of a parameter among those of a state, or what they have come to, as the host is shown it:
/// the least of its range where a patch does not have it, as a supplement's.
fn shown(parameter: Parameter, values: &Values) -> f32 {
    parameter.narrowed(values.value(parameter).unwrap_or_else(|| parameter.range().0))
}

/// The cells of all parameters that a host sees.
#[derive(Debug)]
pub(crate) struct Cells {
    all: Vec<AtomicU64>,
    extent: Extent,
    /// The number of the state that the main thread has given last.
    state: AtomicU64,
}

impl Cells {
    /// Those of these parameters, with the values of a state of this number; none where there is no memory
    /// for them.
    pub(crate) fn of(values: &Values, state: u64, extent: Extent) -> Option<Self> {
        let mut all = room::empty(Parameter::count(extent))?;
        all.extend(Parameter::all(extent).map(|of| AtomicU64::new(Held::sounding(shown(of, values), state).0)));
        Some(Self {
            all,
            extent,
            state: AtomicU64::new(state),
        })
    }

    /// The number of the state that the main thread has given last, or is about to give: whoever has
    /// found a value that was set over one of its finds this one here, or a later.
    pub(crate) fn state(&self) -> u64 {
        self.state.load(Ordering::Acquire)
    }

    /// How many there are.
    pub(crate) const fn count(&self) -> usize {
        self.all.len()
    }

    /// Which parameters they are for.
    pub(crate) const fn extent(&self) -> Extent {
        self.extent
    }

    /// The parameter of an identifier of the host's.
    pub(crate) fn parameter(&self, id: u32) -> Option<Parameter> {
        Parameter::of(ParameterId::from_bits(id)?, self.extent)
    }

    /// The cell of a parameter.
    fn cell(&self, parameter: Parameter) -> Option<&AtomicU64> {
        self.all.get(parameter.place(self.extent)?)
    }

    /// What it holds.
    pub(crate) fn held(&self, parameter: Parameter) -> Option<Held> {
        Some(Held(self.cell(parameter)?.load(Ordering::Acquire)))
    }

    /// Has it hold something else in the place of what it held, if it holds that still.
    fn exchange(&self, parameter: Parameter, before: Held, after: Held) -> bool {
        self.cell(parameter).is_some_and(|cell| {
            cell.compare_exchange(before.0, after.0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        })
    }

    /// The value that the host is shown for a parameter.
    pub(crate) fn get(&self, parameter: Parameter) -> Option<f32> {
        let held = self.held(parameter)?;
        Some(parameter.narrowed(f64::from(held.value())))
    }

    /// Takes a value that the host sets, for the next render to take at a frame of its: the one that the
    /// host is shown already as well, which a message of that render may have moved by then. Where it takes
    /// the place of one that no render has taken, and whose frame comes before its own, a function is given
    /// that one with its frame first.
    pub(crate) fn set(&self, parameter: Parameter, given: f32, at: u32, mut gives_way: impl FnMut(f32, u32)) {
        while let Some(held) = self.held(parameter)
            && let Some(own) = taken(parameter, held.value(), given)
        {
            if let Some(before) = held.frame().filter(|&before| before < at) {
                gives_way(held.value(), before);
            }
            if self.exchange(parameter, held, Held::set(own, at)) {
                return;
            }
        }
    }

    /// The parameters that are marked, each with what its cell holds.
    pub(crate) fn marks(&self) -> impl Iterator<Item = (Parameter, Held)> {
        let held = self.all.iter().map(|cell| Held(cell.load(Ordering::Acquire)));
        let marked = held.enumerate().filter(|(_, held)| held.frame().is_some());
        marked.filter_map(|(place, held)| Some((Parameter::at(place, self.extent)?, held)))
    }

    /// Shows the value that a parameter has after a render that has moved it, whose values are those of
    /// the state of this number: in the place of the marked one that the render has taken, or else of the
    /// one that sounded before. It says whether that is another than the host was shown.
    ///
    /// What the host has set meanwhile stays, and what the main thread has given of another state.
    pub(crate) fn settle(&self, parameter: Parameter, taken: Option<Held>, (values, state): (&Values, u64)) -> bool {
        let before = taken.or_else(|| self.held(parameter).filter(|held| held.is_of(state)));
        let Some(before) = before else {
            return false;
        };
        let now = Held::sounding(shown(parameter, values), state);
        if self.exchange(parameter, before, now) {
            if taken.is_none() || self.state() == state {
                return now.value().to_bits() != parameter.narrowed(f64::from(before.value())).to_bits();
            }
            // Another state is on its way, over whose value the host may have set this one once more: it
            // is the next render's again, unless that state takes its place first.
            self.exchange(parameter, now, before);
        } else if taken.is_some()
            && let Some(given) = self.held(parameter).filter(|held| held.frame().is_none())
        {
            // A state's, which the engine may have had before the one that the render has taken.
            self.exchange(parameter, given, Held::set(given.value(), 0));
        }
        false
    }

    /// Shows the values that all parameters have after a render, but where the host has set another or
    /// the main thread has given another state.
    pub(crate) fn refresh(&self, (values, state): (&Values, u64)) {
        for parameter in Parameter::all(self.extent) {
            self.settle(parameter, None, (values, state));
        }
    }

    /// Shows the values of a state that the main thread gives, by its number, in the place of whatever the
    /// host has set before it.
    pub(crate) fn renew(&self, (values, state): (&Values, u64)) {
        self.state.store(state, Ordering::Release);
        for (parameter, cell) in Parameter::all(self.extent).zip(&self.all) {
            cell.store(Held::sounding(shown(parameter, values), state).0, Ordering::Release);
        }
    }

    /// Takes over what the host has set in others, which nobody sets any longer, for the next render.
    pub(crate) fn inherit(&self, others: &Self) {
        for (parameter, held) in others.marks() {
            self.set(parameter, held.value(), 0, |_, _| ());
        }
    }
}

#[cfg(test)]
mod tests {
    use keptone_model::state::State;

    use super::*;

    /// The number of the state with which the cells begin, the largest that they hold, so that the next
    /// one's is 0 for them.
    const STATE: u64 = 0x7fff_ffff;

    /// Two parts of six operators.
    fn extent() -> Extent {
        Extent::new(2, 6)
    }

    /// The cells of a new state's values, and one of their parameters.
    fn cells() -> (Cells, Values, Parameter) {
        let values = Values::of(&State::new());
        let cells = Cells::of(&values, STATE, extent()).expect("memory");
        let level = numbers().next().expect("a number");
        (cells, values, level)
    }

    /// The parameters of the first part that are numbers.
    fn numbers() -> impl Iterator<Item = Parameter> {
        Parameter::all(Extent::new(1, 6))
            .skip(3)
            .filter(|parameter| parameter.is_number())
    }

    /// Sets a value where none is to give way.
    fn set(cells: &Cells, parameter: Parameter, given: f32, at: u32) {
        cells.set(parameter, given, at, |value, at| panic!("{value} at {at} gives way"));
    }

    /// Sets one, and what gives way to it.
    fn given_way(cells: &Cells, parameter: Parameter, given: f32, at: u32) -> Vec<(f32, u32)> {
        let mut before = Vec::new();
        cells.set(parameter, given, at, |value, at| before.push((value, at)));
        before
    }

    /// The marked ones as a render takes them, each with its value and its frame.
    fn marked(cells: &Cells) -> Vec<(Parameter, f32, u32)> {
        let marks = cells.marks();
        marks
            .map(|(parameter, held)| (parameter, held.value(), held.frame().expect("a frame")))
            .collect()
    }

    /// The parameter at a place of a part's own.
    fn of_part(part: u16) -> Parameter {
        Parameter::Part(
            part,
            keptone_model::id::PartParameter::all(6).next().expect("a parameter"),
        )
    }

    #[test]
    fn a_new_state_s_values_are_shown() {
        let (cells, values, _) = cells();
        assert_eq!(cells.count(), Parameter::count(extent()));
        for place in 0..cells.count() {
            let parameter = Parameter::at(place, extent()).expect("a parameter");
            assert_eq!(cells.parameter(parameter.id().bits()), Some(parameter));
            let value = values.value(parameter).unwrap_or_else(|| parameter.initial());
            assert_eq!(cells.get(parameter), Some(parameter.narrowed(value)), "{parameter:?}");
        }
        assert_eq!(cells.parameter(u32::MAX), None);
        set(&cells, of_part(2), 1.0, 0);
        assert_eq!((cells.get(of_part(2)), marked(&cells)), (None, vec![]));
        assert!(!cells.settle(of_part(2), None, (&values, STATE)));
    }

    #[test]
    fn a_value_keeps_its_mark_until_a_render_has_taken_it() {
        let (cells, mut values, level) = cells();
        let before = cells.get(level).expect("a value");
        // What is no value marks nothing, and the one that is there does as any other.
        for given in [f32::NAN, f32::INFINITY] {
            set(&cells, level, given, 3);
        }
        assert_eq!(marked(&cells), []);
        set(&cells, level, before, 3);
        assert_eq!(marked(&cells), [(level, before, 3)]);
        assert!(!cells.settle(level, cells.held(level), (&values, STATE)));
        assert_eq!((cells.marks().count(), cells.get(level)), (0, Some(before)));
        set(&cells, level, 12.5, 30);
        assert_eq!(cells.get(level), Some(12.5));
        assert_eq!(marked(&cells), [(level, 12.5, 30)]);
        // Of the value that it comes to the host is told where it is another, to which a message has moved
        // it since, and not where it is the one that was set.
        let held = cells.held(level);
        assert!(values.set(level, 12.5));
        assert!(!cells.settle(level, held, (&values, STATE)));
        assert_eq!((cells.marks().count(), cells.get(level)), (0, Some(12.5)));
        set(&cells, level, 20.0, 0);
        assert!(values.set(level, 13.0));
        assert!(cells.settle(level, cells.held(level), (&values, STATE)));
        assert_eq!((cells.marks().count(), cells.get(level)), (0, Some(13.0)));
        // One beyond the scale is taken as it is, and shown as the end, by which the host means it again. A
        // frame beyond what a cell holds is the last that it does.
        set(&cells, level, 120.0, 1 << 31);
        assert_eq!(cells.get(level), Some(99.0));
        assert_eq!(marked(&cells), [(level, 120.0, LAST)]);
        assert!(values.set(level, 120.0));
        set(&cells, level, 99.0, LAST);
        assert_eq!(marked(&cells), [(level, 120.0, LAST)]);
        assert!(!cells.settle(level, cells.held(level), (&values, STATE)));
        assert_eq!((cells.get(level), marked(&cells)), (Some(99.0), vec![]));
        // One between the whole ones of a parameter that takes no others is the one below.
        let wave = Parameter::at(3 + 142, extent()).expect("a parameter");
        assert!(!wave.is_number() && wave.range().1 > 3.0, "{wave:?}");
        set(&cells, wave, 2.75, 0);
        assert_eq!((cells.get(wave), marked(&cells)), (Some(2.0), vec![(wave, 2.0, 0)]));
        assert!(values.set(wave, 2.0));
        assert!(!cells.settle(wave, cells.held(wave), (&values, STATE)));
        set(&cells, wave, 2.5, 4);
        assert_eq!(marked(&cells), [(wave, 2.0, 4)]);
        cells.settle(wave, cells.held(wave), (&values, STATE));
        // What the engine does not take, as it has no place for it, is shown as it is there.
        let supplement = Parameter::all(Extent::new(1, 6))
            .find(|&of| values.value(of).is_none())
            .expect("one");
        set(&cells, supplement, supplement.narrowed(supplement.range().1), 0);
        assert!(cells.settle(supplement, cells.held(supplement), (&values, STATE)));
        assert_eq!(cells.get(supplement), Some(supplement.narrowed(supplement.initial())));
    }

    #[test]
    fn a_value_has_the_earlier_one_go_first_whose_place_it_takes() {
        let (cells, values, level) = cells();
        assert_eq!(given_way(&cells, level, 1.0, 5), []);
        assert_eq!(given_way(&cells, level, 2.0, 9), [(1.0, 5)]);
        // The same value once more as well, between which a message may move it.
        assert_eq!(given_way(&cells, level, 2.0, 11), [(2.0, 9)]);
        assert_eq!(given_way(&cells, level, 2.0, 9), []);
        // Not one at its own frame or a later one, in whose stead the host has set it.
        assert_eq!(given_way(&cells, level, 3.0, 9), []);
        assert_eq!(given_way(&cells, level, 4.0, 0), []);
        assert_eq!(given_way(&cells, level, 5.0, 1), [(4.0, 0)]);
        assert_eq!(marked(&cells), [(level, 5.0, 1)]);
        // Nor one that a render has taken.
        cells.settle(level, cells.held(level), (&values, STATE));
        assert_eq!(given_way(&cells, level, 6.0, 7), []);
        // Before its place is taken: a render that comes between the two finds it there, and then the new one
        // takes the place of what that has left.
        let mut times = 0;
        cells.set(level, 7.0, 8, |value, at| {
            assert_eq!((value, at, marked(&cells)), (6.0, 7, vec![(level, 6.0, 7)]));
            cells.settle(level, cells.held(level), (&values, STATE));
            times += 1;
        });
        assert_eq!((times, marked(&cells)), (1, vec![(level, 7.0, 8)]));
    }

    #[test]
    fn a_frequency_that_is_none_is_not_shown() {
        let (cells, ..) = cells();
        for given in [0.0, -3.0, f32::NEG_INFINITY] {
            set(&cells, Parameter::A4, given, 0);
            assert_eq!((cells.get(Parameter::A4), marked(&cells)), (Some(440.0), vec![]));
        }
        // The least that there is, which is one, and shown as the nearer end of what a host sees.
        let least = f32::from_bits(1);
        set(&cells, Parameter::A4, least, 0);
        assert_eq!(cells.get(Parameter::A4), Some(400.0));
        assert_eq!(marked(&cells), [(Parameter::A4, least, 0)]);
    }

    #[test]
    fn what_comes_while_a_render_is_under_way_stays() {
        let (cells, mut values, level) = cells();
        set(&cells, level, 12.5, 3);
        let taken = cells.held(level);
        // Another value of the host's keeps the mark, and is taken by the next render.
        set(&cells, level, 25.0, 0);
        assert!(values.set(level, 12.5));
        assert!(!cells.settle(level, taken, (&values, STATE)));
        assert_eq!(marked(&cells), [(level, 25.0, 0)]);
        // A state's comes after the one that the render has taken, whether the render has found the state
        // or not: the next one is given it again.
        let mut given = values.clone();
        assert!(given.set(level, 40.0));
        for (sounding, state) in [(&values, STATE), (&given, STATE + 1)] {
            set(&cells, level, 25.0, 0);
            let taken = cells.held(level);
            cells.renew((&given, STATE + 1));
            assert_eq!((cells.get(level), marked(&cells)), (Some(40.0), vec![]));
            assert!(!cells.settle(level, taken, (sounding, state)));
            assert_eq!(marked(&cells), [(level, 40.0, 0)]);
        }
        // Where the host has set the same again over the state's, that comes after it.
        set(&cells, level, 120.0, 0);
        let taken = cells.held(level);
        cells.renew((&given, STATE + 2));
        assert_eq!(cells.state(), STATE + 2);
        set(&cells, level, 120.0, 0);
        assert_eq!(cells.held(level), taken);
        assert!(!cells.settle(level, taken, (&values, STATE + 1)));
        assert_eq!(marked(&cells), [(level, 120.0, 0)]);
    }

    #[test]
    fn a_render_shows_what_a_message_has_moved() {
        let (cells, mut values, level) = cells();
        let other = numbers().nth(1).expect("another");
        // Whether the host is to be told: where it was shown another.
        assert!(values.set(level, 33.0));
        assert!(cells.settle(level, None, (&values, STATE)) && !cells.settle(level, None, (&values, STATE)));
        assert_eq!((cells.get(level), marked(&cells)), (Some(33.0), vec![]));
        // Not what the host has set since.
        set(&cells, level, 12.5, 0);
        assert!(values.set(level, 50.0) && values.set(other, 60.1));
        assert!(!cells.settle(level, None, (&values, STATE)));
        cells.refresh((&values, STATE));
        assert_eq!([level, other].map(|of| cells.get(of)), [Some(12.5), Some(60.1)]);
        assert_eq!(marked(&cells), [(level, 12.5, 0)]);
        // Nor a state that it has not found yet, and then what that comes to.
        let mut given = values.clone();
        assert!(given.set(level, 40.0));
        cells.renew((&given, STATE + 1));
        assert!(!cells.settle(other, None, (&values, STATE)));
        assert!(values.set(other, 7.0));
        cells.refresh((&values, STATE));
        assert_eq!([level, other].map(|of| cells.get(of)), [Some(40.0), Some(60.1)]);
        cells.refresh((&values, STATE + 1));
        assert_eq!([level, other].map(|of| cells.get(of)), [Some(50.0), Some(7.0)]);
    }

    #[test]
    fn others_take_over_what_the_host_has_set() {
        let (cells, values, level) = cells();
        set(&cells, level, 7.0, 90);
        set(&cells, of_part(1), 3.0, 0);
        // All that they have a place for, at once.
        let fewer = Cells::of(&values, STATE, Extent::new(1, 6)).expect("memory");
        fewer.inherit(&cells);
        assert_eq!((fewer.get(level), fewer.get(of_part(1))), (Some(7.0), None));
        assert_eq!(marked(&fewer), [(level, 7.0, 0)]);
    }
}
