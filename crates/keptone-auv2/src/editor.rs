// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What an editor has of an instance (docs/DESIGN.md §7.2, §8.1). Whoever makes one is told of the
//! instance by nothing but what the system knows it by, so that the instances that are open are kept
//! here. On macOS that is the view that a host asks for; elsewhere, where there is no host for an Audio
//! Unit, the tests take its place.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use keptone_host::view::View;

use crate::abi::AudioUnit;
use crate::unit::Unit;

/// The instances that are open.
static OPEN: Mutex<Vec<Weak<Unit>>> = Mutex::new(Vec::new());

/// Notes that an instance is open.
pub(crate) fn opens(unit: &Arc<Unit>) {
    let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    open.retain(|unit| unit.strong_count() > 0);
    open.push(Arc::downgrade(unit));
}

/// The open instance that the system knows by a pointer.
pub(crate) fn known(own: AudioUnit) -> Option<Arc<Unit>> {
    let open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    let mut open = open.iter().filter_map(Weak::upgrade);
    open.find(|unit| !own.is_null() && unit.own() == own)
}

/// What the editor of an open instance sees and moves, and what the main thread does each time that
/// the editor calls it. It keeps the instance.
pub fn of(own: AudioUnit) -> Option<(View, impl Fn() + 'static)> {
    let unit = known(own)?;
    let view = unit.plugin.view()?;
    let attend = move || {
        unit.waits.store(true, Ordering::Release);
        unit.attend();
    };
    Some((view, attend))
}
