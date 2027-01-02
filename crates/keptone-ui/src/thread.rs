// SPDX-FileCopyrightText: 2026-2027 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! The thread that draws every editor of a process (docs/DESIGN.md §8.4).
//!
//! It comes with the first editor and goes with the last one. The fonts, the masks of
//! the letters and the graphics processor's device are its own, one of each for all of
//! the editors; so are their windows, which it opens where the system lets it, and whose
//! events it hears and hands to what they show. It alone waits for a display or for a
//! graphics processor: the host's threads leave it a word and go on. But for two: who
//! opens an editor waits until the window is there, since the host may look for it, and
//! who closes one until it has gone, since the host may take its own window away right
//! after. Meanwhile they answer what others ask of their own windows (`Called::wait`).
//!
//! A frame is drawn once something has changed or moves, when the display takes the
//! next one, and only if it differs from what the window shows. An editor in which
//! nothing happens takes none of the processor's time.

use crate::frame;
use crate::grid::Grid;
use crate::settings::Settings;
use crate::store::{Desktop, Look, SETTINGS, Store, THEMES};
use crate::text::Text;
use crate::theme::Variant;
use crate::words::Language;
use keptone_host::parameters::Parameter;
use keptone_host::view::Last;
use keptone_math::MinMax;
use keptone_platform::{Composition, Event, Owner, Shade, Takes, Window, languages, wait};
use keptone_render::cpu::Canvas;
use keptone_render::damage::Marks;
use keptone_render::gpu::{self, Device, Devices, Failure, Shown, Surface};
use keptone_render::scene::{Masks, Rect, Scene, Shape};
use keptone_sys::wait::{Called, Caller};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// What a frame is made of.
#[derive(Debug)]
pub struct Frame<'a> {
    /// What it shows.
    pub scene: Scene,
    /// What sets text.
    pub text: &'a mut Text,
    /// The window's pixels across and down.
    pub size: [u32; 2],
    /// The pixels for each of the editor's own.
    pub scale: f64,
    /// When it is made.
    pub now: Instant,
    /// What draws it, by its driver's name, or why the processor does.
    pub drawn_by: &'a str,
    /// The user's settings, and the theme that they name.
    pub look: &'a Look,
}

/// When an editor is to be drawn again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Once something changes.
    Change,
    /// As the display takes the next frame: something moves.
    Frame,
    /// At a time, or before it once something changes.
    At(Instant),
}

/// Has an editor look at what there is to see, from any thread but the audio one, as it calls
/// the system.
#[derive(Clone, Debug)]
pub struct Waker {
    changed: Arc<AtomicBool>,
    caller: Caller,
}

impl Waker {
    /// Says that something that the editor shows has changed.
    pub fn wake(&self) {
        self.changed.store(true, Ordering::Release);
        self.caller.call();
    }
}

/// What an editor shows and hears. The thread that draws has it to itself; what others
/// change reaches it by ways of its own.
pub trait Content: Send {
    /// Takes what is to be called whenever others have changed something that it shows, as
    /// its window has opened.
    fn begin(&mut self, waker: Waker);

    /// Adds what there is to see to a frame's scene, from its ground on, and says when it
    /// is to be asked again.
    fn show(&mut self, frame: &mut Frame<'_>) -> Next;

    /// Hears what the window has heard, and when, and says whether that may have changed what
    /// there is to see. A new size or scale always does.
    fn hear(&mut self, event: Event, now: Instant) -> bool;

    /// Which keys it takes from the host, for a field in which its user writes or for as long as the user goes about in it.
    fn takes_keys(&self) -> Takes {
        Takes::None
    }

    /// The user's settings as the user would have them from now on, by those that there are: none where nothing of them has
    /// been changed here since this was asked last.
    fn wishes(&mut self, _: &Settings) -> Option<Settings> {
        None
    }

    /// Whether the user would have the theme written into a file of the user's own, since this was asked last.
    fn exports(&mut self) -> bool {
        false
    }

    /// The value of which the user would have the host's menu, since this was asked last.
    fn menu(&mut self) -> Option<Menu> {
        None
    }

    /// What the user has done that the system's clipboard is for, since this was asked last, as it is after all that the
    /// window hears.
    fn clip(&mut self) -> Option<Clip> {
        None
    }

    /// Hears the clipboard's text, which comes some time after [`Clip::Paste`], and says what [`Content::hear`] does.
    fn paste(&mut self, _: &str, _: Instant) -> bool {
        false
    }

    /// Where its user writes a text of words, as it was shown last, for which there is the system's input method: in logical
    /// pixels from the window's corner, across and down.
    fn writes_at(&self) -> Option<[f64; 4]> {
        None
    }

    /// Hears what that method is about to write there, and says what [`Content::hear`] does.
    fn compose(&mut self, _: Composition) -> bool {
        false
    }
}

/// What a user does with the system's clipboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clip {
    /// Copies a text.
    Copy(String),
    /// Asks for the one that is there.
    Paste,
}

/// A value of which a user would have the host's own menu, by a click of the second button at a place, in logical pixels
/// from the window's corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Menu {
    /// The value's parameter.
    pub parameter: Parameter,
    /// The place.
    pub at: [f64; 2],
}

/// What draws, `ui.renderer`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Renderer {
    /// The graphics processor where there is one, and else the processor.
    #[default]
    Automatic,
    /// The processor.
    Processor,
    /// The graphics processor by the way that the system has to one, even where a program
    /// on the processor stands for it.
    Graphics,
}

/// How everything is drawn.
#[derive(Clone, Debug)]
pub struct Drawing {
    /// The user's settings, until the user's files say something else.
    pub settings: Settings,
    /// The user's files, which are read as an editor opens.
    pub store: Store,
    /// What the desktop says of what the user's settings leave to it.
    pub desktop: Desktop,
    /// How it is asked whether everything is to be dark, where that is left to it.
    pub shade: fn() -> Shade,
    /// The graphics processors that may draw, the first before the others: with the
    /// programs that stand for one, or without.
    pub devices: fn(bool) -> Result<Devices, Failure>,
}

impl Default for Drawing {
    /// By no files, with every setting at its default, and in English.
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            store: Store::default(),
            desktop: Desktop::default(),
            shade: Shade::new,
            devices: gpu::devices,
        }
    }
}

impl Drawing {
    /// By the user's own files.
    #[must_use]
    pub fn of_the_user() -> Self {
        Self {
            store: Store::of_the_user(),
            desktop: Desktop {
                language: Language::of(&languages()),
                variant: None,
            },
            ..Self::default()
        }
    }
}

/// How many of the display's pixels go for each logical one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    /// By the display, as the desktop says, or the host.
    pub display: f64,
    /// So many times that, by the user's own setting.
    pub user: f64,
}

impl Default for Scale {
    fn default() -> Self {
        Self {
            display: 1.0,
            user: 1.0,
        }
    }
}

/// The least and the largest scale by which there is anything to see: the smaller one makes a pixel of 64 logical ones, and by the
/// larger one a letter is as high as a window.
const SCALES: [f64; 2] = [1.0 / 64.0, 64.0];

impl Scale {
    /// All of them, as far as there is anything to see by it.
    #[must_use]
    pub fn whole(self) -> f64 {
        (self.display * self.user).at_least(SCALES[0]).at_most(SCALES[1])
    }
}

/// How whoever opens an editor has it.
#[derive(Clone, Debug, Default)]
pub struct Place {
    /// The display's scale, where the host says it in the desktop's place.
    pub scale: Option<f64>,
    /// The scale by which the window's size was reckoned.
    pub reckoned: Scale,
    /// Where its size is noted as it closes.
    pub last: Last,
}

/// An open editor, which closes with this, on the thread that has opened it.
#[derive(Debug)]
pub struct Editor {
    number: u64,
    seen: Arc<Mutex<Seen>>,
    menu: Arc<Mutex<Option<Menu>>>,
    /// The end at which it hears that the thread has answered, and the other one.
    answered: (Called, Caller),
    /// What the window's own thread has of it, which goes once the other one has let go of the window.
    owner: Option<Owner>,
    stage: Arc<Stage>,
}

/// What others see of an editor.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    /// The pixels of its window across and down, or the last ones that it had.
    size: [u32; 2],
    scale: Scale,
    /// Whether the window is there: neither before it opens nor once it has closed by itself.
    is_there: bool,
}

impl Editor {
    /// Opens an editor in a window, which the thread that draws is given in turn. Whose files
    /// say how things are drawn is the first editor's word for as long as there is any; they are
    /// read with each that opens, and what they say goes for all of them. `told` is called on
    /// that thread whenever whoever has opened it is to look at it: as the window's user or its
    /// system has closed it ([`Self::has_closed`]), as everything in it has another size
    /// ([`Self::scale`]), and as its user asks for the host's menu ([`Self::menu`]). None where
    /// there is no window, or the system has no thread or nothing left to wait by.
    pub fn open(
        window: impl FnOnce() -> Option<Window> + Send + 'static,
        content: Box<dyn Content>,
        drawing: Drawing,
        place: Place,
        told: impl Fn() + Send + 'static,
    ) -> Option<Self> {
        static NUMBERS: AtomicU64 = AtomicU64::new(0);
        let stage = Stage::get(drawing).ok()?;
        let mut editor = Self {
            number: NUMBERS.fetch_add(1, Ordering::Relaxed),
            seen: Arc::default(),
            menu: Arc::default(),
            answered: Called::new().ok()?,
            owner: None,
            stage,
        };
        let new = New {
            number: editor.number,
            window: Box::new(window),
            content,
            place,
            told: Box::new(told),
            waker: Waker {
                changed: Arc::new(AtomicBool::new(true)),
                caller: editor.stage.caller.clone(),
            },
            seen: Arc::clone(&editor.seen),
            menu: Arc::clone(&editor.menu),
        };
        editor.owner = editor.ask(|answer| Order::Open(Box::new(new), answer)).flatten();
        editor.owner.is_some().then_some(editor)
    }

    /// Orders something and waits for the answer, none where the thread has gone without one.
    fn ask<T>(&mut self, order: impl FnOnce(Answer<T>) -> Order) -> Option<T> {
        let (to, from) = channel();
        let (waiting, by) = &mut self.answered;
        let caller = by.clone();
        self.stage.order(order(Answer { to, caller }));
        waiting.wait();
        waiting.take();
        from.try_recv().ok()
    }

    /// The pixels of its window across and down, or the last ones that it had, where it has closed by itself.
    #[must_use]
    pub fn size(&self) -> [u32; 2] {
        locked(&self.seen).size
    }

    /// The scale by which it is drawn.
    #[must_use]
    pub fn scale(&self) -> Scale {
        locked(&self.seen).scale
    }

    /// Whether its window has closed by itself.
    #[must_use]
    pub fn has_closed(&self) -> bool {
        !locked(&self.seen).is_there
    }

    /// The value of which its user would have the host's menu, once each time.
    #[must_use]
    pub fn menu(&self) -> Option<Menu> {
        locked(&self.menu).take()
    }

    /// Gives the window another size in pixels.
    pub fn resize(&self, size: [u32; 2]) {
        self.stage.order(Order::Resize(self.number, size));
    }

    /// Gives it another scale: so many pixels for each of the editor's own.
    pub fn rescale(&self, scale: f64) {
        self.stage.order(Order::Rescale(self.number, scale));
    }

    /// Tells the window something, and gives what that answers; none where it has closed by itself.
    pub fn tell<T: Send + 'static>(&mut self, word: impl FnOnce(&mut Window) -> T + Send + 'static) -> Option<T> {
        let number = self.number;
        self.ask(|answer| Order::Tell(number, Tells(Box::new(|window| answer.give(word(window))))))
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        let number = self.number;
        // Where the thread has gone, so has what it had of the window.
        self.ask(|answer| Order::Close(number, answer));
    }
}

/// The thread, as the others have it.
#[derive(Debug)]
struct Stage {
    orders: Orders,
    caller: Caller,
    /// Called once the thread has let go of everything.
    ended: Called,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// What it is told, until it takes no more.
type Orders = Arc<Mutex<Option<Vec<Order>>>>;

/// Goes with the thread, however that ends: nobody waits for an answer any more, and whoever waits for the end hears of it.
struct Ends(Orders, Caller);

impl Drop for Ends {
    fn drop(&mut self) {
        let left = locked(&self.0).take();
        drop(left);
        self.1.call();
    }
}

/// An editor that is to be opened.
struct New {
    number: u64,
    window: Box<dyn FnOnce() -> Option<Window> + Send>,
    content: Box<dyn Content>,
    place: Place,
    told: Box<dyn Fn() + Send>,
    waker: Waker,
    seen: Arc<Mutex<Seen>>,
    menu: Arc<Mutex<Option<Menu>>>,
}

impl std::fmt::Debug for New {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.debug_struct("New")
            .field("number", &self.number)
            .finish_non_exhaustive()
    }
}

/// What a window is told.
struct Tells(Box<dyn FnOnce(&mut Window) + Send>);

impl std::fmt::Debug for Tells {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str("Tells")
    }
}

/// Whoever waits for the thread to have done something hears so as this goes, and what
/// comes of it before that.
#[derive(Debug)]
struct Answer<T> {
    to: Sender<T>,
    caller: Caller,
}

impl<T> Answer<T> {
    fn give(self, answer: T) {
        // Where nobody waits any more, nobody needs it.
        let _ = self.to.send(answer);
    }
}

impl<T> Drop for Answer<T> {
    fn drop(&mut self) {
        self.caller.call();
    }
}

/// What the thread is told.
#[derive(Debug)]
enum Order {
    /// Answered by what the window's own thread is to keep of it, where there is a window.
    Open(Box<New>, Answer<Option<Owner>>),
    Resize(u64, [u32; 2]),
    Rescale(u64, f64),
    Tell(u64, Tells),
    Close(u64, Answer<()>),
    End,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Stage {
    /// The one that there is, or a new one.
    fn get(drawing: Drawing) -> std::io::Result<Arc<Self>> {
        static STAGE: Mutex<Weak<Stage>> = Mutex::new(Weak::new());
        let mut place = locked(&STAGE);
        if let Some(stage) = place.upgrade() {
            return Ok(stage);
        }
        let (called, by) = Called::new()?;
        let (ended, at_the_end) = Called::new()?;
        let orders: Orders = Arc::new(Mutex::new(Some(Vec::new())));
        let own = Arc::clone(&orders);
        let thread = std::thread::Builder::new()
            .name("keptone-editor".into())
            .spawn(move || {
                let ends = Ends(own, at_the_end);
                run(called, &ends.0, drawing);
            })?;
        let stage = Arc::new(Self {
            orders,
            caller: by,
            ended,
            thread: Mutex::new(Some(thread)),
        });
        *place = Arc::downgrade(&stage);
        Ok(stage)
    }

    /// Orders something, of which nothing is left where the thread has gone.
    fn order(&self, order: Order) {
        if let Some(orders) = &mut *locked(&self.orders) {
            orders.push(order);
        }
        self.caller.call();
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.order(Order::End);
        // As a driver goes it may ask something of the windows of whoever waits.
        self.ended.wait();
        // The code of the thread may go with the plugin's file as soon as the last editor has.
        if let Some(thread) = locked(&self.thread).take() {
            let _ = thread.join();
        }
    }
}

/// An editor as the thread has it.
struct Open {
    number: u64,
    size: [u32; 2],
    scale: f64,
    /// Whether the host has said it, whose word goes before the window's.
    is_scaled: bool,
    content: Box<dyn Content>,
    told: Box<dyn Fn() + Send>,
    changed: Arc<AtomicBool>,
    seen: Arc<Mutex<Seen>>,
    /// Where the value goes of which its user would have the host's menu.
    menu: Arc<Mutex<Option<Menu>>>,
    /// Where its size is noted as it closes.
    noted: Last,
    /// The last frame, for the memory that it has.
    scene: Scene,
    /// What draws it, once anything does. It goes before the window.
    painter: Option<Painter>,
    window: Window,
    next: Next,
    /// Whether the display's word for the next frame is to come.
    waits: bool,
    /// When the last frame was drawn.
    last: Option<Instant>,
    /// What draws it, by its name, or why the processor does.
    drawn_by: String,
}

/// What draws one editor.
#[derive(Debug)]
enum Painter {
    Graphics(Box<dyn Surface>),
    Processor(Canvas, [u32; 2], Marks),
}

/// The graphics processor, for all of them.
#[derive(Debug)]
enum Graphics {
    /// None has drawn on a window yet.
    Untried,
    /// One, and its name.
    Some(Box<dyn Device>, String),
    /// None, and why.
    None(String),
}

/// Everything that the thread has.
struct Desk {
    drawing: Drawing,
    /// Who is asked whether everything is to be dark, for as long as that is left to the desktop.
    shade: Option<Shade>,
    look: Look,
    text: Text,
    /// They go before the device, whose surfaces they have.
    editors: Vec<Open>,
    graphics: Graphics,
}

/// How many words the masks take before all of them are made anew: 16 MiB.
const WORDS: usize = 1 << 22;

/// Draws until the last editor has gone.
fn run(mut called: Called, orders: &Orders, drawing: Drawing) {
    let look = look_of(&drawing, &drawing.settings);
    let mut desk = Desk {
        drawing,
        shade: None,
        text: Text::new(look.settings.hinting, look.settings.stripes),
        editors: Vec::new(),
        // What draws is what it is for as long as there is an editor.
        graphics: match look.settings.renderer {
            Renderer::Processor => Graphics::None(String::new()),
            Renderer::Automatic | Renderer::Graphics => Graphics::Untried,
        },
        look,
    };
    loop {
        // Whoever calls after this ends the wait below.
        called.take();
        let orders = locked(orders).as_mut().map(std::mem::take);
        for order in orders.into_iter().flatten() {
            if !desk.obey(order) {
                return;
            }
        }
        let until = desk.turn();
        let mut windows: Vec<&mut Window> = desk.editors.iter_mut().map(|open| &mut open.window).collect();
        wait(&mut windows, Some(&called), desk.shade.as_ref(), until);
    }
}

/// What the user's files say now, or where there are none, what settings come to.
fn look_of(drawing: &Drawing, settings: &Settings) -> Look {
    let own = drawing.store.settings();
    let (settings, wrong) = own.unwrap_or_else(|| (settings.clone(), Vec::new()));
    drawing.store.look(settings, wrong, drawing.desktop)
}

impl Desk {
    /// Has every editor drawn as the user's files say now.
    fn look_again(&mut self) {
        self.wear(look_of(&self.drawing, &self.look.settings));
    }

    /// Takes the settings that a user has changed in any of the editors, for all of them, and keeps them: whether there
    /// were any.
    fn grant(&mut self) -> bool {
        let mut settings: Option<Settings> = None;
        for open in &mut self.editors {
            let own = open.content.wishes(settings.as_ref().unwrap_or(&self.look.settings));
            settings = own.or(settings);
        }
        let Drawing { store, desktop, .. } = &self.drawing;
        let is_other = settings.is_some();
        if let Some(settings) = settings {
            self.wear(match store.keep(&settings, &self.look.settings) {
                // With what others have changed in the file meanwhile, and what is wrong there.
                Ok(()) => look_of(&self.drawing, &settings),
                Err(error) => store.look(settings, vec![format!("{SETTINGS}: {error}")], *desktop),
            });
        }
        self.export();
        is_other
    }

    /// Writes the theme into a file where a user asks for that in any of the editors, and has all of them say so.
    fn export(&mut self) {
        let mut asked = false;
        for open in &mut self.editors {
            asked |= open.content.exports();
        }
        if !asked {
            return;
        }
        let written = self.drawing.store.export(&self.look.theme);
        // With that theme among the others.
        let mut look = look_of(&self.drawing, &self.look.settings);
        match written {
            Ok(file) => look.written = Some(file),
            Err(error) => look.wrong.push(format!("{THEMES}: {error}")),
        }
        self.wear(look);
    }

    /// Asks the desktop whether everything is to be dark, where that is left to it, and has every editor drawn so.
    fn ask(&mut self) {
        if self.look.settings.variant.is_some() {
            self.shade = None;
            return;
        }
        let shade = self.shade.get_or_insert_with(self.drawing.shade);
        let variant = shade
            .is_dark()
            .map(|is_dark| if is_dark { Variant::Dark } else { Variant::Light });
        if core::mem::replace(&mut self.drawing.desktop.variant, variant) != variant {
            self.look_again();
        }
    }

    /// Has every editor drawn by another look, where it is another.
    fn wear(&mut self, look: Look) {
        if look == self.look {
            return;
        }
        let letters = |look: &Look| (look.settings.hinting, look.settings.stripes);
        let (hinting, stripes) = letters(&look);
        if (hinting, stripes) != letters(&self.look) {
            self.text = Text::new(hinting, stripes);
        }
        self.look = look;
        for open in &mut self.editors {
            open.changed.store(true, Ordering::Release);
        }
    }

    /// Lets go of an editor. The next one of its instance is as large as it was, and so is any other instance's first one.
    fn leave(&mut self, open: Open) {
        let scale = open.scale(&self.look.settings).whole();
        let size = open.size.map(|side| f64::from(side) / scale);
        if !size.iter().all(|side| *side > 0.0 && *side <= f64::MAX) {
            return;
        }
        open.noted.note(size);
        drop(open);
        let (before, size) = (self.look.settings.clone(), size.map(|side| side.round().at_least(1.0)));
        if size.map(f64::to_bits) != before.size.map(f64::to_bits) {
            self.look.settings.size = size;
            // Where it cannot be kept, it is this instance's alone.
            let _ = self.drawing.store.keep(&self.look.settings, &before);
        }
    }

    /// Does what it is told; false at the end.
    fn obey(&mut self, order: Order) -> bool {
        let find = |editors: &mut Vec<Open>, number: u64| editors.iter().position(|open| open.number == number);
        match order {
            Order::Open(new, answer) => {
                let New {
                    number,
                    window,
                    mut content,
                    place: Place { scale, reckoned, last },
                    told,
                    waker,
                    seen,
                    menu,
                } = *new;
                let changed = Arc::clone(&waker.changed);
                self.look_again();
                let mut window = window();
                if window.is_some() {
                    content.begin(waker);
                }
                // Where everything has another size by now than the window was made for, the next turn finds that.
                *locked(&seen) = Seen {
                    size: window.as_ref().map_or([0; 2], Window::size),
                    scale: reckoned,
                    is_there: window.is_some(),
                };
                answer.give(window.as_mut().and_then(Window::owner));
                self.editors.extend(window.map(|window| Open {
                    number,
                    size: window.size(),
                    scale: scale.or_else(|| window.scale()).unwrap_or(1.0),
                    is_scaled: scale.is_some(),
                    content,
                    told,
                    changed,
                    seen,
                    menu,
                    noted: last,
                    scene: Scene::default(),
                    painter: None,
                    window,
                    next: Next::Frame,
                    waits: false,
                    last: None,
                    drawn_by: String::new(),
                }));
            }
            Order::Resize(number, size) => {
                if let Some(place) = find(&mut self.editors, number) {
                    self.editors[place].window.resize(size);
                }
            }
            Order::Rescale(number, scale) => {
                if let Some(place) = find(&mut self.editors, number) {
                    self.editors[place].is_scaled = true;
                    self.editors[place].hear(Event::Rescaled(scale));
                }
            }
            Order::Tell(number, Tells(word)) => {
                if let Some(place) = find(&mut self.editors, number) {
                    word(&mut self.editors[place].window);
                }
            }
            Order::Close(number, answer) => {
                if let Some(place) = find(&mut self.editors, number) {
                    let open = self.editors.remove(place);
                    self.leave(open);
                }
                answer.give(());
            }
            Order::End => return false,
        }
        true
    }

    /// Hears every window and draws every editor that is to be drawn, and says until when there is nothing to do.
    fn turn(&mut self) -> Option<Instant> {
        let mut until: Option<Instant> = None;
        // One whose window has closed goes at once, and with it what is left of the window.
        let mut place = 0;
        while place < self.editors.len() {
            if self.editors[place].listen(&self.look.settings) {
                place += 1;
            } else {
                let open = self.editors.remove(place);
                self.leave(open);
            }
        }
        let is_other = self.grant();
        self.ask();
        for place in 0..self.editors.len() {
            let now = Instant::now();
            let time = match self.editors[place].time(now, self.look.settings.frame_rate) {
                Some(time) if time <= now => self.draw(place, now),
                time => time,
            };
            until = [until, time].into_iter().flatten().min();
        }
        // The next turn finds which size everything has now.
        if is_other { Some(Instant::now()) } else { until }
    }

    /// Draws an editor, and says when it is to be drawn again, where that is known.
    fn draw(&mut self, place: usize, now: Instant) -> Option<Instant> {
        if self.editors[place].painter.is_none() {
            let painter = self.painter(place);
            self.editors[place].painter = Some(painter);
        }
        let open = &mut self.editors[place];
        if let Some(bar) = open.window.bar() {
            let picture = frame::bar(&mut self.text, &self.look.theme, &bar, open.scale);
            open.window.draw_bar(bar.size, &picture);
        }
        // What changes from here on is another frame's.
        open.changed.store(false, Ordering::Release);
        let sides = open.size.map(|side| i32::try_from(side).unwrap_or(i32::MAX));
        let mut frame = Frame {
            scene: core::mem::take(&mut open.scene).emptied(Rect::new(0, 0, sides[0], sides[1])),
            text: &mut self.text,
            size: open.size,
            scale: open.scale(&self.look.settings).whole(),
            now,
            drawn_by: &open.drawn_by,
            look: &self.look,
        };
        open.next = open.content.show(&mut frame);
        let scene = frame.scene;
        open.tell_of_writing(&self.look.settings);
        let shown = open.paint(scene.shapes(), self.text.masks());
        open.scene = scene;
        match shown {
            Ok(Shown::Drawn) => {
                open.window.shown();
                open.waits = true;
                open.last = Some(now);
            }
            // The next one is due as the display says it, whether or not there was anything new to see.
            Ok(Shown::Same | Shown::Later) => {
                if shown == Ok(Shown::Later) {
                    open.changed.store(true, Ordering::Release);
                }
                if open.next == Next::Frame || shown == Ok(Shown::Later) || open.window.is_unsettled() {
                    open.window.tick();
                    open.waits = true;
                }
            }
            // Where the window itself has gone, it says so soon; where it has not, the processor can still draw on it.
            Ok(Shown::Gone) => {
                open.painter = Some(Painter::processor());
                open.drawn_by = "a window that the graphics processor has lost".into();
                open.changed.store(true, Ordering::Release);
                return Some(now);
            }
            Err(failure) => {
                self.fail(failure);
                return Some(now);
            }
        }
        if self.text.masks().words().len() > WORDS {
            // The letters that are still to be seen come back with the next frame of each.
            let Settings { hinting, stripes, .. } = self.look.settings;
            self.text = Text::new(hinting, stripes);
        }
        self.editors[place].time(now, self.look.settings.frame_rate)
    }

    /// What is to draw an editor.
    fn painter(&mut self, place: usize) -> Painter {
        let open = &mut self.editors[place];
        if !open.window.has_place() {
            open.drawn_by = "a window whose compositor is the host".into();
            return Painter::processor();
        }
        if matches!(self.graphics, Graphics::Untried) {
            // The first that can draw on this window draws on all of them.
            self.graphics = Graphics::None(Failure::Absent("graphics processor").to_string());
            let devices = (self.drawing.devices)(self.look.settings.renderer == Renderer::Graphics);
            match devices {
                Err(failure) => self.graphics = Graphics::None(failure.to_string()),
                Ok(devices) => {
                    for (name, device) in devices {
                        match device.and_then(|device| Ok((device.surface(&open.window)?, device))) {
                            Ok((surface, device)) => {
                                open.drawn_by.clone_from(&name);
                                self.graphics = Graphics::Some(device, name);
                                return Painter::Graphics(surface);
                            }
                            Err(failure) => self.graphics = Graphics::None(failure.to_string()),
                        }
                    }
                }
            }
        }
        let (surface, by) = match &self.graphics {
            Graphics::Some(device, name) => (
                device.surface(&open.window).map_err(|failure| failure.to_string()),
                name,
            ),
            Graphics::None(why) => (Err(why.clone()), why),
            Graphics::Untried => return Painter::processor(),
        };
        open.drawn_by
            .clone_from(surface.as_ref().map_or_else(|why| why, |_| by));
        surface.map_or_else(|_| Painter::processor(), Painter::Graphics)
    }

    /// The graphics processor draws no more, and the processor draws every editor from now on.
    fn fail(&mut self, failure: Failure) {
        for open in &mut self.editors {
            open.painter = None;
            open.waits = false;
            open.changed.store(true, Ordering::Release);
        }
        self.graphics = Graphics::None(failure.to_string());
    }
}

impl Painter {
    /// The processor, which has drawn nothing yet.
    fn processor() -> Self {
        Self::Processor(Canvas::new(0, 0), [0; 2], Marks::default())
    }
}

impl Open {
    /// The scale by which it is drawn.
    const fn scale(&self, settings: &Settings) -> Scale {
        Scale {
            display: self.scale,
            user: settings.scale,
        }
    }

    /// Hears everything that the window has heard; false once that has closed.
    fn listen(&mut self, settings: &Settings) -> bool {
        let mut heard = Vec::new();
        self.window.events(&mut heard);
        let is_closed = heard.contains(&Event::Closed);
        let is_own = |event: &Event| !matches!(event, Event::Rescaled(_));
        let is_scaled = self.is_scaled;
        for event in heard.into_iter().filter(|event| !is_scaled || is_own(event)) {
            self.hear(event);
        }
        self.tell_of_writing(settings);
        let seen = Seen {
            size: self.size,
            scale: self.scale(settings),
            is_there: !is_closed,
        };
        let before = std::mem::replace(&mut *locked(&self.seen), seen);
        let asked = self.content.menu();
        let is_asked = asked.is_some();
        if is_asked {
            *locked(&self.menu) = asked;
        }
        if is_closed || before.scale != seen.scale || is_asked {
            (self.told)();
        }
        !is_closed
    }

    /// Tells the window which keys the content takes, and where its user writes by more than those.
    fn tell_of_writing(&mut self, settings: &Settings) {
        let grid = Grid(self.scale(settings).whole());
        let place = self.content.writes_at().map(|place| {
            let Rect {
                left,
                top,
                right,
                bottom,
            } = grid.rect(place);
            [left, top, right, bottom].map(|side| u32::try_from(side).unwrap_or(0))
        });
        // What has not been ended goes before the keyboard does, by whose loss the system's method might end it.
        if place.is_none() {
            self.window.write_at(None);
        }
        self.window.take_keys(self.content.takes_keys());
        if place.is_some() {
            self.window.write_at(place);
        }
    }

    /// Hears an event of the window's.
    fn hear(&mut self, event: Event) {
        let changes = match event {
            Event::Due => {
                self.waits = false;
                return;
            }
            Event::Resized(size) => {
                self.size = size;
                true
            }
            Event::Rescaled(scale) => {
                self.scale = scale;
                true
            }
            Event::Lost => {
                match &mut self.painter {
                    Some(Painter::Graphics(surface)) => surface.forget(),
                    Some(Painter::Processor(_, _, marks)) => *marks = Marks::default(),
                    None => {}
                }
                true
            }
            Event::Pasted => {
                let text = self.window.pasted();
                text.is_some_and(|text| self.content.paste(&text, Instant::now()))
            }
            Event::Composed => self.content.compose(self.window.composed()),
            Event::Closed | Event::Pointer(_) | Event::Key(..) | Event::Written(_) | Event::Focused(_) => false,
        };
        if self.content.hear(event, Instant::now()) || changes {
            self.changed.store(true, Ordering::Release);
        }
        match self.content.clip() {
            Some(Clip::Copy(text)) => self.window.copy(&text),
            Some(Clip::Paste) => self.window.paste(),
            None => {}
        }
    }

    /// When it is to be drawn next, where that is known: not while the display has not taken the last frame.
    fn time(&self, now: Instant, frame_rate: Option<f64>) -> Option<Instant> {
        if self.waits {
            return None;
        }
        let time = match self.next {
            _ if self.changed.load(Ordering::Acquire) => now,
            Next::Frame => now,
            Next::At(time) => time,
            Next::Change => return None,
        };
        // Not more often than the user asks for.
        let least = frame_rate.and_then(|rate| Duration::try_from_secs_f64(1.0 / rate).ok());
        let bound = self.last.zip(least).and_then(|(last, least)| last.checked_add(least));
        Some(bound.map_or(time, |bound| time.max(bound)))
    }

    /// Draws a frame on the window, where it differs from what that shows.
    fn paint(&mut self, shapes: &[Shape], masks: &Masks) -> Result<Shown, Failure> {
        let (window, size) = (&mut self.window, self.size);
        match &mut self.painter {
            Some(Painter::Graphics(surface)) => surface.draw(shapes, masks, size, &mut || window.ask()),
            Some(Painter::Processor(canvas, drawn, before)) => {
                if *drawn != size {
                    let sides = size.map(|side| usize::try_from(side).unwrap_or(0));
                    (*canvas, *drawn, *before) = (Canvas::new(sides[0], sides[1]), size, Marks::default());
                }
                let sides = size.map(|side| i32::try_from(side).unwrap_or(i32::MAX));
                let next = Marks::new(shapes, masks, sides);
                let parts = next.parts(before);
                if parts.is_empty() {
                    return Ok(Shown::Same);
                }
                for part in &parts {
                    canvas.draw(shapes, masks.words(), *part);
                }
                let sides = |part: &Rect| {
                    [part.left, part.top, part.right, part.bottom].map(|side| u32::try_from(side).unwrap_or(0))
                };
                let parts: Vec<[u32; 4]> = parts.iter().map(sides).collect();
                if window.show(canvas.pixels(), size, &parts) {
                    *before = next;
                    Ok(Shown::Drawn)
                } else {
                    // The canvas has the frame, and the window nothing of it.
                    *before = Marks::default();
                    Ok(Shown::Later)
                }
            }
            None => Ok(Shown::Later),
        }
    }
}
