// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The keys that a window hears on Linux and that no field in it has a use for, as whoever takes them is told: a host that
//! is to have its shortcuts while the editor's window has the keyboard.

/// What a user does with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stroke {
    /// It is let go.
    Released,
    /// It is pressed.
    Pressed,
    /// It goes on, as it is held.
    Repeated,
}

/// A key that the window does not take, as the keyboard's map has it on X11 and Wayland.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spare {
    /// Its number in the map.
    pub key: u32,
    /// Its symbol, with what is held.
    pub symbol: u32,
    /// Whether Shift, Control, Alt and the system's own key are held.
    pub held: [bool; 4],
    /// What the user does with it.
    pub stroke: Stroke,
}

impl Spare {
    /// The keys that are held, by the bits that they have on X11 and in every map.
    pub(crate) fn held(bits: u32) -> [bool; 4] {
        [0, 2, 3, 6].map(|bit| bits & 1 << bit != 0)
    }
}

/// Who is told of those keys: of each that is pressed also as it goes on and as it is let go, or as the window has the
/// keyboard no longer, and of no other.
pub(crate) struct Spares {
    to: Box<dyn Fn(Spare) + Send>,
    /// Those that are pressed.
    pressed: Vec<Spare>,
}

impl std::fmt::Debug for Spares {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.debug_struct("Spares")
            .field("pressed", &self.pressed)
            .finish_non_exhaustive()
    }
}

impl Spares {
    pub(crate) fn new(to: impl Fn(Spare) + Send + 'static) -> Self {
        Self {
            to: Box::new(to),
            pressed: Vec::new(),
        }
    }

    /// Whether a key is pressed of which somebody has been told.
    pub(crate) fn has(&self, key: u32) -> bool {
        self.pressed.iter().any(|spare| spare.key == key)
    }

    /// Tells of a key: of one that goes on or is let go only where it has been pressed for whoever is told, and of one
    /// that is pressed though it is that already, as X11's server has it, that it goes on.
    pub(crate) fn tell(&mut self, mut spare: Spare) {
        let is_pressed = self.has(spare.key);
        if is_pressed && spare.stroke == Stroke::Pressed {
            spare.stroke = Stroke::Repeated;
        } else if !is_pressed && spare.stroke != Stroke::Pressed {
            return;
        }
        self.pressed.retain(|other| other.key != spare.key);
        if spare.stroke != Stroke::Released {
            self.pressed.push(spare);
        }
        (self.to)(spare);
    }

    /// Lets go of every key, as the window has the keyboard no longer.
    pub(crate) fn let_go(&mut self) {
        for spare in std::mem::take(&mut self.pressed) {
            (self.to)(Spare {
                stroke: Stroke::Released,
                ..spare
            });
        }
    }
}

impl Drop for Spares {
    fn drop(&mut self) {
        self.let_go();
    }
}
