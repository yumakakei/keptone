// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! A window that a device draws on: a few images, of which one is shown while the
//! next one is drawn (docs/DESIGN.md §8.3, §8.4).
//!
//! Each image is drawn anew where the next frame differs from what it shows, which is
//! by what has changed since it was itself shown, and whoever shows the window is told
//! where the frame differs from the last one ([`Images`]). A frame like the one that the
//! window shows is not drawn at all. Nothing here waits for a display: whoever draws does
//! so when the display takes a frame.

use super::api::{
    self, Capabilities, ChainInfo, ChangedArea, ChangedAreas, ChangesInfo, Id, Outcome, PresentInfo, SemaphoreInfo,
    SurfaceFormat, WaylandInfo, Windows, XcbInfo,
};
use super::device::{Instance, Object, Open, count, listed, size, view, went, written};
use super::{Device, FORMAT, NEW, Shared, Slot, Target, Use, side};
use crate::damage::Marks;
use crate::gpu::images::Images;
use crate::gpu::{self, Failure, Shown};
use crate::scene::{Masks, Rect, Shape};
use keptone_platform::{Place, Raw as Named, Window};
use std::ptr::null;
use std::rc::Rc;

/// Being shown, or about to be.
const SHOWN: Use = Use {
    layout: api::SHOWN_LAYOUT,
    stage: api::STAGE_END,
    access: 0,
};
/// Given back by who has shown it, once the semaphore says so that the commands wait for as they come to draw on it.
const GIVEN_BACK: Use = Use {
    stage: NEW.stage,
    ..SHOWN
};

/// A window that a device draws on.
#[derive(Debug)]
pub struct Surface {
    /// One draws while the graphics processor may still have the other's.
    slots: [Slot; 2],
    /// What says that an image may be drawn on, one for each of the two.
    got: [Object; 2],
    turn: usize,
    chain: Option<Chain>,
    raw: Raw,
    shared: Rc<Shared>,
}

/// Vulkan's own of a window.
#[derive(Debug)]
struct Raw {
    id: Id,
    windows: Windows,
    instance: Rc<Instance>,
    /// The window stays until this has gone.
    _place: Place,
}

impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: the surface is the instance's, and its images have gone before it.
        unsafe { (self.windows.destroy_surface)(self.instance.handle, self.id, null()) };
    }
}

/// The images of a window of one size.
#[derive(Debug)]
struct Chain {
    images: Vec<Kept>,
    /// What they and the window show.
    shown: Images,
    own: Object,
    extent: [u32; 2],
    /// The size that was asked for.
    asked: [u32; 2],
    /// Whether the window has said that it wants others.
    stale: bool,
}

/// Whether a window has images to draw on.
#[derive(Clone, Copy, Debug)]
enum Ready {
    Now,
    Later,
    Gone,
}

/// One of them.
#[derive(Debug)]
struct Kept {
    id: Id,
    view: Object,
    /// What says that it has been drawn.
    drawn: Object,
}

impl Device {
    /// Draws on a window from now on, whose place stays for as long as this does.
    ///
    /// # Errors
    ///
    /// Where the system's Vulkan or the graphics processor does not show anything on windows like it.
    pub fn surface(&self, window: &Window) -> Result<Surface, Failure> {
        let shared = &self.0;
        let open = &shared.open;
        let instance = &open.instance;
        let place = window.place(&instance.lines);
        let place = place.ok_or(Failure::Absent("connection for who draws"))?;
        let windows = instance
            .windows
            .filter(|_| open.windows[0])
            .ok_or(Failure::Absent("Vulkan for windows"))?;
        // SAFETY: what the place names is there as long as it is, and the surface that holds it lets Vulkan's go first.
        let id = unsafe { surface_of(instance, place.raw()) }?;
        let raw = Raw {
            id,
            windows,
            instance: Rc::clone(instance),
            _place: place,
        };
        let is_shown = |place| {
            // SAFETY: the device, its queue's family and the surface are the instance's, and the place is there.
            unsafe { (windows.is_shown)(open.physical, open.family, id, place) };
        };
        // SAFETY: the function writes it.
        if unsafe { written(is_shown) } == 0 {
            return Err(Failure::Absent("way to show what this graphics processor draws"));
        }
        let surface = Surface {
            slots: [Slot::new(shared)?, Slot::new(shared)?],
            got: [semaphore(open, &windows)?, semaphore(open, &windows)?],
            turn: 0,
            chain: None,
            raw,
            shared: Rc::clone(shared),
        };
        // Some drivers find out only now that they have no way to whoever shows the window.
        surface.can()?;
        surface.format()?;
        Ok(surface)
    }
}

/// Vulkan's own of a window.
///
/// # Safety
///
/// What names the window stays longer than this.
unsafe fn surface_of(instance: &Instance, window: Named) -> Result<Id, Failure> {
    let mut id = 0;
    match window {
        Named::X11(connection, window) => {
            let create = instance.of_xcb.ok_or(Failure::Absent("Vulkan for windows of X11"))?;
            let info = XcbInfo {
                head: XcbInfo::HEAD,
                flags: 0,
                connection,
                window,
            };
            // SAFETY: the instance is there, and the connection and its window are too, as the caller says.
            went("vkCreateXcbSurfaceKHR", unsafe {
                create(instance.handle, &raw const info, null(), &raw mut id)
            })?;
        }
        Named::Wayland(display, surface) => {
            let create = instance
                .of_wayland
                .ok_or(Failure::Absent("Vulkan for windows of Wayland"))?;
            let info = WaylandInfo {
                head: WaylandInfo::HEAD,
                flags: 0,
                display,
                surface,
            };
            // SAFETY: the instance is there, and the connection and its surface are too, as the caller says.
            went("vkCreateWaylandSurfaceKHR", unsafe {
                create(instance.handle, &raw const info, null(), &raw mut id)
            })?;
        }
    }
    Ok(id)
}

fn semaphore(open: &Rc<Open>, windows: &Windows) -> Result<Object, Failure> {
    let info = SemaphoreInfo {
        head: SemaphoreInfo::HEAD,
        flags: 0,
    };
    let functions = (windows.create_semaphore, windows.destroy_semaphore);
    // SAFETY: the description points to nothing.
    unsafe { open.make("vkCreateSemaphore", functions, &info) }
}

impl Surface {
    /// Draws what of a frame differs from what the window shows, and has it shown. `ask` is called just before that,
    /// where anything is to be shown: the display's word for the next frame comes with this one on some systems.
    ///
    /// # Errors
    ///
    /// Where the graphics processor has no memory left or is lost.
    pub fn draw(
        &mut self,
        shapes: &[Shape],
        masks: &Masks,
        asked: [u32; 2],
        ask: impl FnOnce(),
    ) -> Result<Shown, Failure> {
        // Twice at the most: a window may take another size just as its images are made.
        for _ in 0..2 {
            let fits = self
                .chain
                .as_ref()
                .is_some_and(|chain| !chain.stale && chain.asked == asked);
            if !fits {
                match self.renew(asked)? {
                    Ready::Now => {}
                    Ready::Later => return Ok(Shown::Later),
                    Ready::Gone => return Ok(Shown::Gone),
                }
            }
            let Some(chain) = &mut self.chain else { break };
            let next = Marks::new(shapes, masks, chain.extent.map(side));
            if chain.shown.show(&next) {
                return Ok(Shown::Same);
            }
            let (slot, got) = (&mut self.slots[self.turn], &self.got[self.turn]);
            slot.wait()?;
            let open = &self.shared.open;
            let mut place = 0;
            // SAFETY: the images are the device's and this thread's alone, and nothing waits for the semaphore, as what
            // did has been waited for.
            let outcome =
                unsafe { (self.raw.windows.acquire)(open.handle, chain.own.id, 0, got.id, 0, &raw mut place) };
            match outcome {
                api::NOT_READY | api::TIMEOUT => return Ok(Shown::Later),
                api::OUT_OF_DATE => {
                    chain.stale = true;
                    continue;
                }
                api::SURFACE_LOST => return Ok(Shown::Gone),
                _ => went("vkAcquireNextImageKHR", outcome)?,
            }
            let image = &chain.images[size(place)];
            let before = if chain.shown.is_used(size(place)) {
                GIVEN_BACK
            } else {
                NEW
            };
            let parts = chain.shown.take(size(place), next);
            let target = Target {
                image: image.id,
                view: image.view.id,
                size: chain.extent,
                uses: [before, SHOWN],
                turns: Some([got.id, image.drawn.id]),
            };
            // SAFETY: the image is this frame's alone from the semaphore's word on, and stays as long as the chain, which
            // goes once the device does nothing any more. What was to be drawn on it before has been shown.
            unsafe { slot.draw(&target, shapes, masks, &parts.drawn) }?;
            self.turn ^= 1;
            ask();
            let (id, drawn) = (chain.own.id, image.drawn.id);
            let outcome = present(open, &self.raw.windows, id, place, drawn, &parts.changed);
            chain.stale = outcome == api::SUBOPTIMAL || outcome == api::OUT_OF_DATE;
            return match outcome {
                // The next images have shown nothing.
                api::OUT_OF_DATE => Ok(Shown::Later),
                api::SURFACE_LOST => Ok(Shown::Gone),
                _ => went("vkQueuePresentKHR", outcome).map(|()| Shown::Drawn),
            };
        }
        Ok(Shown::Later)
    }

    /// What the window showed is lost, and the next frame is drawn whatever it is.
    pub fn forget(&mut self) {
        if let Some(chain) = &mut self.chain {
            chain.shown.forget();
        }
    }

    /// Makes images of the window's size, of the one that is asked for where the window leaves it open; or none where it
    /// has no pixels.
    fn renew(&mut self, asked: [u32; 2]) -> Result<Ready, Failure> {
        let open = &self.shared.open;
        let windows = &self.raw.windows;
        // What still draws on the images that go, or shows them, has to end first.
        self.slots.iter_mut().try_for_each(Slot::wait)?;
        // SAFETY: the device and its queue are this thread's alone.
        went("vkDeviceWaitIdle", unsafe { (windows.wait_idle)(open.handle) })?;
        let can = match self.can() {
            Err(Failure::Refused(_, api::SURFACE_LOST)) => return Ok(Ready::Gone),
            can => can?,
        };
        let extent: [u32; 2] = if can.now[0] == u32::MAX {
            std::array::from_fn(|n| asked[n].clamp(can.smallest[n], can.largest[n].max(can.smallest[n])))
        } else {
            can.now
        };
        if extent.contains(&0) {
            return Ok(Ready::Later);
        }
        // The window shows what it did until the first of the new ones is shown.
        let before = self.chain.take();
        let info = ChainInfo {
            head: ChainInfo::HEAD,
            flags: 0,
            surface: self.raw.id,
            // One that is shown, one that is to be, and one to draw on.
            images: (can.least + 1)
                .max(3)
                .min(if can.most == 0 { u32::MAX } else { can.most }),
            format: self.format()?,
            space: api::SRGB,
            extent,
            layers: 1,
            usage: api::USED_AS_TARGET,
            sharing: 0,
            families: 0,
            family_list: null(),
            turn: can.turn,
            alpha: if can.alphas & api::OPAQUE != 0 {
                api::OPAQUE
            } else {
                api::BY_THE_WINDOW
            },
            mode: self.mode()?,
            // Each image keeps all of its pixels, since the next frame may draw some of them alone.
            clipped: 0,
            before: before.as_ref().map_or(0, |chain| chain.own.id),
        };
        let functions = (windows.create_chain, windows.destroy_chain);
        // SAFETY: the surface is the instance's and has no other images but those that go, and the description is as the
        // surface can.
        let chain = unsafe { open.make("vkCreateSwapchainKHR", functions, &info) }?;
        drop(before);
        let images = listed("vkGetSwapchainImagesKHR", 0, |count, list| {
            // SAFETY: the images are the device's, and the list has room for so many.
            unsafe { (windows.images)(open.handle, chain.id, count, list) }
        })?;
        let images = images.into_iter().map(|id| {
            Ok(Kept {
                id,
                // SAFETY: the image is the device's, of this format and to draw on, and goes after the view with the
                // chain.
                view: unsafe { view(open, id, FORMAT) }?,
                drawn: semaphore(open, windows)?,
            })
        });
        let images = images.collect::<Result<Vec<_>, Failure>>()?;
        self.chain = Some(Chain {
            shown: Images::new(images.len()),
            images,
            own: chain,
            extent,
            asked,
            stale: false,
        });
        Ok(Ready::Now)
    }

    /// What the window lets its images be.
    fn can(&self) -> Result<Capabilities, Failure> {
        let open = &self.shared.open;
        let mut outcome = 0;
        let can = |place: *mut Capabilities| {
            // SAFETY: the device and the surface are the instance's, and the place is there.
            outcome = unsafe { (self.raw.windows.capabilities)(open.physical, self.raw.id, place) };
            if outcome < 0 {
                // SAFETY: the place is there, and holds numbers alone.
                unsafe { place.write_bytes(0, 1) };
            }
        };
        // SAFETY: the function writes the whole of it, or it is filled with zeros.
        let can = unsafe { written(can) };
        went("vkGetPhysicalDeviceSurfaceCapabilitiesKHR", outcome).map(|()| can)
    }

    /// The format of what is drawn on, if the window takes it.
    fn format(&self) -> Result<u32, Failure> {
        const NONE: SurfaceFormat = SurfaceFormat { format: 0, space: 0 };
        let open = &self.shared.open;
        let formats = listed("vkGetPhysicalDeviceSurfaceFormatsKHR", NONE, |count, list| {
            // SAFETY: the device and the surface are the instance's, and the list has room for so many.
            unsafe { (self.raw.windows.formats)(open.physical, self.raw.id, count, list) }
        })?;
        let ours = |found: &SurfaceFormat| found.format == FORMAT && found.space == api::SRGB;
        formats
            .iter()
            .any(ours)
            .then_some(FORMAT)
            .ok_or(Failure::Absent("window that takes codes of sRGB"))
    }

    /// How one frame follows another: the last one that there is as the display takes it where the window can, so that
    /// nobody ever waits, and else one after another, which every window can.
    fn mode(&self) -> Result<u32, Failure> {
        let open = &self.shared.open;
        let modes = listed("vkGetPhysicalDeviceSurfacePresentModesKHR", 0, |count, list| {
            // SAFETY: the device and the surface are the instance's, and the list has room for so many.
            unsafe { (self.raw.windows.modes)(open.physical, self.raw.id, count, list) }
        })?;
        Ok(if modes.contains(&api::LAST_ONE_WINS) {
            api::LAST_ONE_WINS
        } else {
            api::ONE_AFTER_ANOTHER
        })
    }
}

/// Has an image shown once it has been drawn, and tells what of it has changed where somebody listens.
fn present(open: &Open, windows: &Windows, chain: Id, place: u32, drawn: Id, parts: &[Rect]) -> Outcome {
    let extent = |from: i32, to: i32| u32::try_from(to - from).unwrap_or(0);
    let areas: Vec<ChangedArea> = parts
        .iter()
        .map(|part| ChangedArea {
            at: [part.left, part.top],
            extent: [extent(part.left, part.right), extent(part.top, part.bottom)],
            layer: 0,
        })
        .collect();
    let areas = ChangedAreas {
        count: count(areas.len()),
        list: areas.as_ptr(),
    };
    let changes = ChangesInfo {
        head: ChangesInfo::HEAD,
        chains: 1,
        chain_list: &raw const areas,
    };
    let info = PresentInfo {
        head: if open.windows[1] {
            PresentInfo::HEAD.before(&changes)
        } else {
            PresentInfo::HEAD
        },
        waits: 1,
        wait_list: &raw const drawn,
        chains: 1,
        chain_list: &raw const chain,
        image_list: &raw const place,
        outcomes: std::ptr::null_mut(),
    };
    // SAFETY: the image has been acquired and is laid out to be shown, its semaphore is about to be signalled, and what
    // the description points to is there.
    unsafe { (windows.present)(open.queue, &raw const info) }
}

impl gpu::Device for Device {
    fn surface(&self, window: &Window) -> Result<Box<dyn gpu::Surface>, Failure> {
        Ok(Box::new(Self::surface(self, window)?))
    }
}

impl gpu::Surface for Surface {
    fn draw(
        &mut self,
        shapes: &[Shape],
        masks: &Masks,
        size: [u32; 2],
        ask: &mut dyn FnMut(),
    ) -> Result<Shown, Failure> {
        Self::draw(self, shapes, masks, size, ask)
    }

    fn forget(&mut self) {
        Self::forget(self);
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // What still draws on the images or shows them ends before they go. Where that fails the device is lost, and
        // does nothing any more.
        // SAFETY: the device and its queue are this thread's alone.
        let _ = unsafe { (self.raw.windows.wait_idle)(self.shared.open.handle) };
    }
}
