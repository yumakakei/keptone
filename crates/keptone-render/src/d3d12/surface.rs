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
//! by what has changed since it was itself shown, and the system is told where the frame
//! differs from the last one ([`Images`]). A frame like the one that the window shows is
//! not drawn at all. Nothing here waits for a display: DXGI has an object that is
//! signalled as the display takes a frame, by which the window says when the next one is
//! due.

use super::api::{self, At, Chain, ChainInfo, Changes, Com, Edges, FirstChain, Resource};
use super::{Device, ONCE, Shared, Slot, Target, Views, count, edges, made, side, size, went};
use crate::damage::Marks;
use crate::gpu::images::Images;
use crate::gpu::{self, Failure, Shown};
use crate::scene::{Masks, Rect, Shape};
use keptone_platform::{Place, Window};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::rc::Rc;

/// One that is shown, one that is to be, and one to draw on.
const IMAGES: u32 = 3;

/// A window that a device draws on.
#[derive(Debug)]
pub struct Surface {
    /// One draws while the graphics processor may still have the other's.
    slots: [Slot; 2],
    turn: usize,
    images: Vec<Kept>,
    /// What they and the window show, and which of them was the last one to be drawn.
    shown: Images,
    last: usize,
    views: Views,
    size: [u32; 2],
    chain: Com<Chain>,
    /// The window stays until the images have gone.
    place: Place,
    shared: Rc<Shared>,
}

/// One of the images.
#[derive(Debug)]
struct Kept {
    image: Com<Resource>,
    view: At,
}

impl Device {
    /// Draws on a window from now on, whose place stays for as long as this does.
    ///
    /// # Errors
    ///
    /// Where the system or the graphics processor does not show anything on windows like it.
    pub fn surface(&self, window: &Window) -> Result<Surface, Failure> {
        let shared = &self.0;
        let place = window.place().ok_or(Failure::Absent("window for who draws"))?;
        let size = window.size();
        let info = ChainInfo {
            wide: size[0],
            high: size[1],
            format: api::BGRA,
            stereo: 0,
            samples: ONCE,
            usage: api::DRAWN_ON,
            images: IMAGES,
            scaling: api::AT_ITS_CORNER,
            effect: api::ONE_AFTER_ANOTHER,
            alpha: api::NO_ALPHA,
            flags: api::TELLS,
        };
        let (factory, queue, on) = (&shared.factory, shared.queue.raw(), place.raw());
        let make = |_, chain| {
            // SAFETY: the queue, the description and the place for the object are there, and the window is there or has
            // gone, which the system knows.
            unsafe { factory.CreateSwapChainForHwnd(queue, on, &raw const info, null(), null_mut(), chain) }
        };
        // SAFETY: the function gives a holder of such an object.
        let chain: Com<FirstChain> = unsafe { made("IDXGIFactory2::CreateSwapChainForHwnd", make) }?;
        // Neither the display's mode nor the keys that change it are anything of the plugin's.
        // SAFETY: the window is as above.
        unsafe { factory.MakeWindowAssociation(on, api::NO_CHANGES | api::NO_KEYS) };
        let chain = chain
            .by::<Chain>()
            .map_err(|outcome| Failure::Refused("QueryInterface", outcome))?;
        // SAFETY: the chain has been made with such an object.
        let object = unsafe { chain.GetFrameLatencyWaitableObject() };
        if object.is_null() {
            return Err(Failure::Absent("word for when a frame is taken"));
        }
        // SAFETY: the function gives a holder of the object, which is to be closed.
        place.go_by(unsafe { OwnedHandle::from_raw_handle(object) });
        let views = Views::new(shared, IMAGES)?;
        Ok(Surface {
            slots: [Slot::new(shared)?, Slot::new(shared)?],
            turn: 0,
            // SAFETY: the views are for so many images, and nothing draws by them.
            images: unsafe { images(shared, &chain, &views) }?,
            shown: Images::new(super::size(IMAGES)),
            last: 0,
            views,
            size,
            chain,
            place,
            shared: Rc::clone(shared),
        })
    }
}

/// The images of a chain.
///
/// # Safety
///
/// There are views for so many, by which the graphics processor draws nothing meanwhile.
unsafe fn images(shared: &Shared, chain: &Com<Chain>, views: &Views) -> Result<Vec<Kept>, Failure> {
    let image = |(place, number): (usize, u32)| {
        // SAFETY: the places for the object are there.
        let make = |id, image| unsafe { chain.GetBuffer(number, id, image) };
        // SAFETY: the function gives a holder of the image, by the interface that is named.
        let image: Com<Resource> = unsafe { made("IDXGISwapChain::GetBuffer", make) }?;
        Ok(Kept {
            // SAFETY: there is a place for it, the image is one to be drawn on, of a format that takes this view, and the
            // rest is the caller's.
            view: unsafe { views.set(shared, place, &image) },
            image,
        })
    };
    (0..).zip(0..IMAGES).map(image).collect()
}

impl Surface {
    /// Draws what of a frame of so many pixels differs from what the window shows, and has it shown. `ask` is called
    /// just before that, where anything is to be shown: the window's word for the next frame comes with this one.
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
        // No image is so large, whatever draws on it.
        if self.place.raw().is_null() || asked.iter().any(|side| *side > api::LONGEST) {
            return Ok(Shown::Gone);
        }
        let shown = self.frame(shapes, masks, asked, ask);
        // The window may go meanwhile, which is no fault of the graphics processor's.
        if shown.is_err() && self.place.raw().is_null() {
            return Ok(Shown::Gone);
        }
        shown
    }

    fn frame(
        &mut self,
        shapes: &[Shape],
        masks: &Masks,
        asked: [u32; 2],
        ask: impl FnOnce(),
    ) -> Result<Shown, Failure> {
        if asked != self.size {
            self.renew(asked)?;
        }
        let next = Marks::new(shapes, masks, self.size.map(side));
        if self.shown.show(&next) {
            return Ok(Shown::Same);
        }
        if !self.place.takes() {
            // Where the graphics processor is lost, the display never does.
            // SAFETY: the device is there.
            went("ID3D12Device::GetDeviceRemovedReason", unsafe {
                self.shared.device.GetDeviceRemovedReason()
            })?;
            return Ok(Shown::Later);
        }
        // SAFETY: the chain is there.
        let place = size(unsafe { self.chain.GetCurrentBackBufferIndex() });
        let image = &self.images[place];
        let parts = self.shown.take(place, next);
        self.last = place;
        let target = Target {
            image: image.image.raw(),
            view: image.view,
            size: self.size,
            uses: api::SHOWN,
        };
        let slot = &mut self.slots[self.turn];
        // SAFETY: the image is the device's and is not shown now, and stays as long as the chain has it, which lets it go
        // once the graphics processor does nothing any more.
        unsafe { slot.draw(&target, shapes, masks, &parts.drawn) }?;
        self.turn ^= 1;
        ask();
        let whole = Rect::new(0, 0, side(self.size[0]), side(self.size[1]));
        let areas: Vec<Edges> = parts.changed.iter().copied().map(edges).collect();
        // The first image has to be told as a whole, which goes by none at all.
        let areas = if parts.changed == [whole] { Vec::new() } else { areas };
        let changes = Changes {
            count: count(areas.len()),
            parts: if areas.is_empty() { null() } else { areas.as_ptr() },
            scrolled: null(),
            by: null(),
        };
        // SAFETY: the chain is there, and so is the list of the parts, which lie within the image.
        let outcome = unsafe { self.chain.Present1(1, 0, &raw const changes) };
        went("IDXGISwapChain1::Present1", outcome).map(|()| Shown::Drawn)
    }

    /// What the window showed is lost, and the next frame is drawn whatever it is.
    pub fn forget(&mut self) {
        self.shown.forget();
    }

    /// Gives the images another size.
    fn renew(&mut self, asked: [u32; 2]) -> Result<(), Failure> {
        // What still draws on them, or shows them, has to end first, and nobody may have them.
        self.shared.idle()?;
        self.images.clear();
        (self.size, self.shown) = ([0; 2], Images::new(size(IMAGES)));
        // SAFETY: nothing has the chain's images any more, and what it has been made with stays.
        went("IDXGISwapChain::ResizeBuffers", unsafe {
            self.chain.ResizeBuffers(IMAGES, asked[0], asked[1], 0, api::TELLS)
        })?;
        // SAFETY: the views are for so many images, and nothing draws by them any more.
        self.images = unsafe { images(&self.shared, &self.chain, &self.views) }?;
        self.size = asked;
        Ok(())
    }

    /// The pixels of what the window shows, as [`super::Image::pixels`] has them, where it shows anything: for tests.
    ///
    /// # Errors
    ///
    /// Where the graphics processor has no memory left or is lost.
    pub fn pixels(&mut self) -> Result<Option<Vec<u32>>, Failure> {
        if !self.shown.is_used(self.last) {
            return Ok(None);
        }
        let image = self.images[self.last].image.raw();
        let slot = &mut self.slots[self.turn];
        // SAFETY: the image is the device's, and nothing draws on it.
        unsafe { super::pixels(slot, image, self.size, api::SHOWN) }.map(Some)
    }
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
        let _ = self.shared.idle();
    }
}
