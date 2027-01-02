// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! An editor as its plugin's host has it (docs/DESIGN.md §8.1): how many of the display's
//! pixels it takes and at which scale, before it has a window and while it is open.

use crate::overview::{LEAST, Overview};
use crate::settings::Settings;
use crate::store::Store;
use crate::thread::{Drawing, Editor, Menu, Place, Scale};
use keptone_host::parameters::Parameter;
use keptone_host::view::{Last, View};
use keptone_platform::{Attendant, Opening, Other, System, Window};

/// The editor of an instance of the plugin, on the main thread.
#[derive(Debug)]
pub struct Held {
    system: System,
    is_floating: bool,
    /// The pixels of the display for each of its own, none where its windows have their
    /// compositor's.
    scale: Option<f64>,
    /// Whether the host has said that.
    is_scaled: bool,
    /// How many times as large as that everything is, by the user's own setting.
    times: f64,
    size: [u32; 2],
    last: Last,
    editor: Option<Editor>,
}

impl Held {
    /// One without a window yet, which is to be a floating one, whose size is its user's, or
    /// one within its host's, whose size the host says. It is as large as the instance's last one
    /// was, or as the user's settings have it. None where the system has none such.
    #[must_use]
    pub fn new(system: System, is_floating: bool, last: &Last) -> Option<Self> {
        Self::by(&Store::of_the_user(), system, is_floating, last)
    }

    fn by(store: &Store, system: System, is_floating: bool, last: &Last) -> Option<Self> {
        if !system.has(is_floating) {
            return None;
        }
        let settings = store
            .settings()
            .map_or_else(Settings::default, |(settings, _)| settings);
        let scale = system.scale();
        let mut held = Self {
            system,
            is_floating,
            scale,
            is_scaled: false,
            times: settings.scale,
            size: [1; 2],
            last: last.clone(),
            editor: None,
        };
        held.size = held.adjusted(held.pixels(last.size().unwrap_or(settings.size)));
        Some(held)
    }

    /// The scale by which sizes go here.
    fn scale(&self) -> Scale {
        Scale {
            display: self.scale.unwrap_or(1.0),
            user: self.times,
        }
    }

    fn pixels(&self, size: [f64; 2]) -> [u32; 2] {
        size.map(|side| whole(side * self.scale().whole()))
    }

    /// How large it is where it shows as much as at another scale.
    fn as_at(&self, before: Scale) -> [u32; 2] {
        self.size()
            .map(|side| whole(f64::from(side) / before.whole() * self.scale().whole()))
    }

    /// Whose windows it has.
    #[must_use]
    pub const fn system(&self) -> System {
        self.system
    }

    /// Whether its window is a floating one.
    #[must_use]
    pub const fn is_floating(&self) -> bool {
        self.is_floating
    }

    /// Whether it has a window.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.editor.is_some()
    }

    /// The display's pixels across and down that it takes, or is to take.
    #[must_use]
    pub fn size(&self) -> [u32; 2] {
        let floating = self.editor.as_ref().filter(|_| self.is_floating);
        floating.map_or(self.size, Editor::size)
    }

    /// The nearest size to one that shows all of it.
    #[must_use]
    pub fn adjusted(&self, size: [u32; 2]) -> [u32; 2] {
        let least = self.pixels(LEAST);
        [size[0].max(least[0]), size[1].max(least[1])]
    }

    /// Gives it a size, but for one that has no pixels.
    pub fn resize(&mut self, size: [u32; 2]) -> bool {
        if size.contains(&0) {
            return false;
        }
        self.size = size;
        if let Some(editor) = &self.editor {
            editor.resize(size);
        }
        true
    }

    /// Gives it the scale that its host says, and says at which size it would show as much as
    /// before; none where it takes no scale from its host, or that is none.
    pub fn rescale(&mut self, scale: f64) -> Option<[u32; 2]> {
        let size = self.rescaled(scale)?;
        self.is_scaled = true;
        if let Some(editor) = &self.editor {
            editor.rescale(scale);
        }
        Some(size)
    }

    /// Hears in which window of the host's it is to lie, and says at which size it would show
    /// as much there: none where the display there has the scale that was thought, or the host
    /// has said one.
    pub fn lies_in(&mut self, other: Other) -> Option<[u32; 2]> {
        self.lies_at(other.scale())
    }

    fn lies_at(&mut self, scale: Option<f64>) -> Option<[u32; 2]> {
        let is_another = |scale: &f64| !self.is_scaled && self.scale != Some(*scale);
        self.rescaled(scale.filter(is_another)?)
    }

    fn rescaled(&mut self, scale: f64) -> Option<[u32; 2]> {
        let before = self.scale();
        self.scale.filter(|_| scale > 0.0 && scale.is_finite())?;
        self.scale = Some(scale);
        Some(self.as_at(before))
    }

    /// Opens it in a window of its size within one of the host's, or in a floating one of
    /// this title, which is kept above the host's where there is one, to show what a view
    /// sees: whether there is one. The window is told something first, before it shows
    /// anything, and `told` is called once it has closed by itself ([`Self::has_closed`]) or
    /// is to have another size ([`Self::asks`]), both on the thread that draws.
    pub fn open(
        &mut self,
        other: Option<Other>,
        title: &str,
        first: impl FnOnce(&mut Window) + Send + 'static,
        view: View,
        told: impl Fn() + Send + 'static,
    ) -> bool {
        let opening = self.opening(other, title);
        opening.is_some_and(|opening| self.open_by(opened(opening, first), view, told))
    }

    /// The same, where this thread is to do something whenever the user has done something in the
    /// editor, and whenever that is told of something, as soon as it comes to that: on a system
    /// whose windows have a thread of their own. Elsewhere the view goes on calling what it has
    /// been given to call, and whoever has the editor looks at it by itself.
    pub fn open_attended(&mut self, other: Option<Other>, mut view: View, attend: impl Fn() + 'static) -> bool {
        let opening = self.opening(other, "");
        opening.is_some_and(|opening| {
            let attendant = opening.attend_by(attend);
            if let Some(attendant) = attendant.clone() {
                view.call_by(move || attendant.call());
            }
            let told = move || attendant.iter().for_each(Attendant::call);
            self.open_by(|| opening.window(), view, told)
        })
    }

    fn opening(&self, other: Option<Other>, title: &str) -> Option<Opening> {
        Opening::new(self.system, other, self.is_floating.then_some(title), self.size)
    }

    /// The same in the window that something else opens on the thread that draws.
    pub fn open_by(
        &mut self,
        window: impl FnOnce() -> Option<Window> + Send + 'static,
        view: View,
        told: impl Fn() + Send + 'static,
    ) -> bool {
        let content = Box::new(Overview::new(view));
        let place = Place {
            // The window knows its desktop's scale itself.
            scale: self.scale.filter(|_| self.is_scaled),
            reckoned: self.scale(),
            last: self.last.clone(),
        };
        self.editor = Editor::open(window, content, Drawing::of_the_user(), place, told);
        self.is_open()
    }

    /// Tells its window something on the thread that draws, and gives what that answers; none
    /// where there is no window.
    pub fn tell<T: Send + 'static>(&mut self, word: impl FnOnce(&mut Window) -> T + Send + 'static) -> Option<T> {
        self.editor.as_mut()?.tell(word)
    }

    /// Closes it. The next window has the size of this one.
    pub fn close(&mut self) {
        // The thread that draws notes the size as it lets go of the window, and one within the host's has what that has said.
        if self.editor.take().is_some()
            && self.is_floating
            && let Some(last) = self.last.size()
        {
            self.size = self.pixels(last);
        }
    }

    /// At which size it shows as much as it did, where everything in it has another size by now: once each time, for its host
    /// to be asked, or for itself where it is a floating one.
    pub fn asks(&mut self) -> Option<[u32; 2]> {
        let scale = self.editor.as_ref()?.scale();
        self.goes_by(scale)
    }

    /// The parameter of which its user would have the host's menu, and where, by the host's measure from the corner of its
    /// window within the host's: once each time, and none in a window of its own, of which nobody knows where it lies.
    #[must_use]
    pub fn menu(&self) -> Option<(Parameter, [i32; 2])> {
        let menu = self.editor.as_ref()?.menu()?;
        self.measured(menu)
    }

    fn measured(&self, Menu { parameter, at }: Menu) -> Option<(Parameter, [i32; 2])> {
        let whole = self.scale().whole();
        (!self.is_floating).then(|| (parameter, at.map(|side| signed(side * whole))))
    }

    fn goes_by(&mut self, scale: Scale) -> Option<[u32; 2]> {
        let mut before = self.scale();
        // The host says how the display is where it says anything about that.
        self.scale = self.scale.map(|own| if self.is_scaled { own } else { scale.display });
        self.times = scale.user;
        // A window of its own has followed its display already.
        if self.is_floating {
            before.display = self.scale().display;
        }
        let is_other = self.scale().whole().to_bits() != before.whole().to_bits();
        is_other.then(|| self.as_at(before))
    }

    /// Whether its window has closed by itself, which it says once.
    pub fn has_closed(&mut self) -> bool {
        let has_closed = self.editor.as_ref().is_some_and(Editor::has_closed);
        if has_closed {
            self.close();
        }
        has_closed
    }
}

/// What opens a window on the thread that draws, and tells it something first.
fn opened(
    opening: Opening,
    first: impl FnOnce(&mut Window) + Send + 'static,
) -> impl FnOnce() -> Option<Window> + Send + 'static {
    move || {
        let mut window = opening.window()?;
        first(&mut window);
        Some(window)
    }
}

/// The nearest whole number of pixels, 1 at the least.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the nearest that a u32 holds"
)]
fn whole(side: f64) -> u32 {
    (side.round() as u32).max(1)
}

/// The nearest whole number.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the nearest that an i32 holds"
)]
fn signed(side: f64) -> i32 {
    side.round() as i32
}

#[cfg(test)]
mod tests {
    use super::Held;
    use crate::overview::{LEAST, SIZE};
    use crate::store::Store;
    use crate::thread::{Menu, Scale};
    use keptone_host::parameters::Parameter;
    use keptone_host::view::Last;
    use keptone_platform::System;

    /// One within a host's window, on a display of this scale.
    fn within(scale: Option<f64>, times: f64) -> Held {
        let mut here = [System::X11, System::Win32, System::AppKit].into_iter();
        let mut held = here
            .find_map(|system| Held::new(system, false, &Last::default()))
            .unwrap();
        (held.scale, held.times) = (scale, times);
        held.size = held.pixels(SIZE);
        held
    }

    #[test]
    fn an_editor_is_as_large_as_the_last_one_was_or_as_the_file_says() {
        let folder = std::env::temp_dir().join(format!("keptone-held-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (store, closed) = (Store::new(folder.clone()), Last::default());
        closed.note([950.0, 600.0]);
        for (file, last, size, times) in [
            (None, &Last::default(), SIZE, 1.0),
            (
                Some("{\"ui.size\": [1000, 700]}"),
                &Last::default(),
                [1_000.0, 700.0],
                1.0,
            ),
            (
                Some("{\"ui.size\": [1000, 700], \"ui.scale\": 1.5}"),
                &closed,
                [950.0, 600.0],
                1.5,
            ),
            // As much as takes to show all of it, whatever the file has.
            (
                Some("{\"ui.size\": [2, 1500]}"),
                &Last::default(),
                [LEAST[0], 1_500.0],
                1.0,
            ),
        ] {
            if let Some(file) = file {
                std::fs::write(folder.join("settings.json"), file).unwrap();
            }
            let mut here = [System::X11, System::Win32, System::AppKit].into_iter();
            let held = here.find_map(|system| Held::by(&store, system, false, last)).unwrap();
            assert_eq!(held.times.to_bits(), f64::to_bits(times));
            assert_eq!(held.size(), held.pixels(size), "{file:?}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_displays_scale_counts_until_the_host_says_one() {
        let mut held = within(Some(1.0), 1.0);
        assert_eq!([None, Some(1.0)].map(|scale| held.lies_at(scale)), [None; 2]);
        assert_eq!(held.lies_at(Some(1.5)), Some([1_800, 1_140]));
        assert_eq!(held.lies_at(Some(1.5)), None);
        assert_eq!((held.size(), held.adjusted([1, 1])), ([1_200, 760], [1_320, 840]));
        assert!(held.resize([1_800, 1_140]));
        assert_eq!(held.lies_at(Some(1.0)), Some([1_200, 760]));
        assert_eq!(held.rescale(2.0), Some([3_600, 2_280]));
        assert_eq!(held.lies_at(Some(1.5)), None);
    }

    #[test]
    fn the_host_s_menu_goes_by_its_measure() {
        let (parameter, at) = (Parameter::Gain, [100.0, 41.0]);
        let menu = Menu { parameter, at };
        let mut held = within(Some(1.25), 1.5);
        assert_eq!(held.measured(menu), Some((parameter, [188, 77])));
        // The pointer may have left the window where it had pressed something.
        let at = [-10.0, 0.2];
        assert_eq!(held.measured(Menu { parameter, at }), Some((parameter, [-19, 0])));
        held.is_floating = true;
        assert_eq!(held.measured(menu), None);
    }

    #[test]
    fn another_scale_asks_for_the_size_that_shows_as_much() {
        let scale = |display: f64, user: f64| Scale { display, user };
        // The display's and the user's both count, until the host says the first, as far as there is anything to see.
        let mut held = within(Some(1.25), 1.5);
        assert_eq!((held.size(), held.adjusted([1, 1])), ([2_250, 1_425], [1_650, 1_050]));
        assert_eq!(held.goes_by(scale(1.25, 1.5)), None);
        let more = held.goes_by(scale(1.25, 2.0)).unwrap();
        assert_eq!((more, held.goes_by(scale(1.25, 2.0))), ([3_000, 1_900], None));
        assert!(held.resize(more));
        assert_eq!(held.goes_by(scale(2.5, 1.0)), None);
        assert_eq!(held.goes_by(scale(1.0, 1.0)), Some([1_200, 760]));
        assert!(held.resize([1_200, 760]) && held.rescale(2.0) == Some([2_400, 1_520]));
        assert_eq!(held.goes_by(scale(3.0, 1.0)), None);
        assert!(held.resize([2_400, 1_520]));
        assert_eq!(held.goes_by(scale(2.0, 0.5)), Some([1_200, 760]));
        assert_eq!(held.adjusted([1, 1]), [880, 560]);
        assert!(held.resize([1_200, 760]));
        assert_eq!(held.goes_by(scale(2.0, 1e300)), Some([76_800, 48_640]));
        assert_eq!(held.goes_by(scale(2.0, 1e-300)), Some([1, 1]));
        // A window of its own has gone by its display already.
        let mut held = within(Some(1.0), 1.0);
        held.is_floating = true;
        assert_eq!(held.goes_by(scale(2.0, 1.0)), None);
        assert_eq!(held.adjusted([1, 1]), [1_760, 1_120]);
        assert_eq!(held.goes_by(scale(2.0, 1.5)), Some([1_800, 1_140]));
        // Where windows have the units of their compositor, no display's scale is anything to them.
        let mut held = within(None, 1.0);
        assert_eq!(held.goes_by(scale(2.0, 1.0)), None);
        assert_eq!(held.goes_by(scale(2.0, 3.0)), Some([3_600, 2_280]));
    }
}
