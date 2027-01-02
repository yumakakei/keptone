// SPDX-FileCopyrightText: 2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What a user does with the list of the algorithms (docs/UI.md §3.6): opens it by the header's field, goes about in it, has
//! the patch play one of them, and closes it by whatever lies beside it.

use super::{Overview, algorithm_of};
use crate::picker::Picker;
use crate::places::{Region, Target};
use crate::popover::is_algorithm;
use keptone_host::parameters::Parameter;
use keptone_host::steps::Origin;

/// The list, and what comes of it.
#[derive(Debug, Default)]
pub(super) struct Listed {
    /// The list, where it is open.
    pub picker: Option<Picker>,
    /// Whether the patch plays the one that the user is at in it, as the settings have it.
    pub is_tried: bool,
    /// What it has played before, where it does so: of which part, and where that belongs.
    tried: Option<(Parameter, f64, Origin)>,
}

impl Overview {
    /// Closes the list where a user does something beside it, and says whether that is so. The header's own buttons for the
    /// next algorithm and the one before leave it open.
    pub(super) fn leave_the_list(&mut self, target: Target) -> bool {
        let is_its_own = self.places.acted() == Region::List || target.parameter().is_some_and(is_algorithm);
        !is_its_own && self.list.picker.take().is_some()
    }

    /// Opens it, or closes it. The keys go to the algorithm that there is.
    pub(super) fn open_the_list(&mut self, parameter: Parameter) {
        if self.list.picker.take().is_some() {
            return;
        }
        self.list.picker = Some(Picker::default());
        let value = self.view.seen().value(parameter);
        let is_one = |number: &u8| value.is_some_and(|value| value.to_bits() == f64::from(*number).to_bits());
        if let Some(number) = (1..=33).find(is_one) {
            self.places.want(Target::Choice(parameter, number), Region::List);
        }
    }

    /// Has the patch play the algorithm in the list that the user is at, for as long as that is so, where the settings have
    /// it do that: a click leaves it that one, and else it plays what it has played before. Another patch that has come
    /// meanwhile plays what it has brought.
    pub(super) fn try_out(&mut self) {
        let is_tried = self.list.is_tried && self.list.picker.is_some();
        let at = match self.places.under() {
            Some(Target::Choice(own, number)) if is_tried && Some(own) == algorithm_of(self.shown()) => {
                Some((own, f64::from(number)))
            }
            _ => None,
        };
        // So it ends where another part is shown, or its patch has gone.
        let goes_on = |(own, _, origin): (Parameter, f64, Origin)| {
            at.is_some_and(|(at, _)| at == own) && self.view.seen().origin(own) == origin
        };
        if !self.list.tried.is_some_and(goes_on) {
            self.stop_trying();
        }
        if let Some((parameter, next)) = at {
            let was = self.hold(parameter);
            let origin = self.view.seen().origin(parameter);
            self.list.tried = self.list.tried.or_else(|| Some((parameter, was?, origin)));
            self.move_on(parameter, next);
        }
    }

    /// Has the patch play what it has played before one of them has been tried out, where that is so, unless another patch
    /// has taken its place.
    pub(super) fn stop_trying(&mut self) {
        let Some((parameter, was, origin)) = self.list.tried.take() else {
            return;
        };
        if self.view.seen().origin(parameter) == origin {
            self.move_on(parameter, was);
        }
        self.let_go();
        self.end_step();
    }

    /// Has it play one of them from now on, whatever it has played before the user was at that.
    pub(super) fn choose(&mut self, parameter: Parameter, number: f64) {
        self.list.tried = None;
        self.give_all(parameter, number);
    }
}
