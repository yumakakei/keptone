// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the renderer sends to Metal's objects and to Core Animation's layer for it, declared by
//! hand after their headers \[METAL\]. `tests/metal_layout.rs` holds the messages against what
//! the runtime knows of them, and the constants against the headers.

use keptone_sys::objc::{Encoded, Object};
use keptone_sys::{constants, linked, messages};
use std::ffi::{c_char, c_void};

/// `MTLClearColor`: red, green, blue and opacity.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Colour(pub [f64; 4]);

impl Encoded for Colour {
    const CODE: &'static str = "{?=dddd}";
}

/// `MTLRegion`: where it begins, to the right, down and into the depth, and how far it goes.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub from: [usize; 3],
    pub size: [usize; 3],
}

impl Encoded for Region {
    const CODE: &'static str = "{?={?=QQQ}{?=QQQ}}";
}

messages! {
    texts = "+NSString" {
        fn of = "stringWithUTF8String:"(text: *const c_char) -> Object;
    }
    text = "NSString" {
        fn read = "UTF8String"() -> *const c_char;
    }
    array = "NSArray" {
        fn count = "count"() -> usize;
        fn at = "objectAtIndex:"(place: usize) -> Object;
    }
    failure = "NSError" {
        fn code = "code"() -> isize;
    }
    device = "<MTLDevice>" {
        fn name = "name"() -> Object;
        fn queue = "newCommandQueue"() -> Object;
        fn library = "newLibraryWithSource:options:error:"(
            source: Object, options: Object, failure: *mut Object,
        ) -> Object;
        fn pipeline = "newRenderPipelineStateWithDescriptor:error:"(about: Object, failure: *mut Object) -> Object;
        fn buffer = "newBufferWithLength:options:"(bytes: usize, options: usize) -> Object;
        fn texture = "newTextureWithDescriptor:"(about: Object) -> Object;
    }
    library = "<MTLLibrary>" {
        fn function = "newFunctionWithName:"(name: Object) -> Object;
    }
    buffer = "<MTLBuffer>" {
        fn bytes = "contents"() -> *mut c_void;
    }
    queue = "<MTLCommandQueue>" {
        fn commands = "commandBuffer"() -> Object;
    }
    commands = "<MTLCommandBuffer>" {
        fn encoder = "renderCommandEncoderWithDescriptor:"(pass: Object) -> Object;
        fn show = "presentDrawable:"(drawable: Object);
        fn commit = "commit"();
        fn wait = "waitUntilCompleted"();
        fn status = "status"() -> usize;
        fn failure = "error"() -> Object;
    }
    encoder = "<MTLRenderCommandEncoder>" {
        fn set_pipeline = "setRenderPipelineState:"(pipeline: Object);
        fn set_corner_bytes = "setVertexBytes:length:atIndex:"(bytes: *const c_void, count: usize, place: usize);
        fn set_corner_buffer = "setVertexBuffer:offset:atIndex:"(buffer: Object, from: usize, place: usize);
        fn set_pixel_buffer = "setFragmentBuffer:offset:atIndex:"(buffer: Object, from: usize, place: usize);
        fn draw = "drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:"(
            kind: usize, corner: usize, corners: usize, count: usize, first: usize,
        );
        fn end = "endEncoding"();
    }
    passes = "+MTLRenderPassDescriptor" {
        fn new = "renderPassDescriptor"() -> Object;
    }
    pass = "MTLRenderPassDescriptor" {
        fn targets = "colorAttachments"() -> Object;
    }
    pass_targets = "MTLRenderPassColorAttachmentDescriptorArray" {
        fn at = "objectAtIndexedSubscript:"(place: usize) -> Object;
    }
    pass_target = "MTLRenderPassColorAttachmentDescriptor" {
        fn set_texture = "setTexture:"(texture: Object);
        fn set_beginning = "setLoadAction:"(action: usize);
        fn set_end = "setStoreAction:"(action: usize);
        fn set_ground = "setClearColor:"(colour: Colour);
    }
    pipeline_info = "MTLRenderPipelineDescriptor" {
        fn init = "init"() -> Object;
        fn set_corners = "setVertexFunction:"(function: Object);
        fn set_pixels = "setFragmentFunction:"(function: Object);
        fn targets = "colorAttachments"() -> Object;
    }
    pipeline_targets = "MTLRenderPipelineColorAttachmentDescriptorArray" {
        fn at = "objectAtIndexedSubscript:"(place: usize) -> Object;
    }
    pipeline_target = "MTLRenderPipelineColorAttachmentDescriptor" {
        fn set_format = "setPixelFormat:"(format: usize);
        fn set_blending = "setBlendingEnabled:"(is_on: bool);
        fn set_light = "setSourceRGBBlendFactor:"(factor: usize);
        fn set_below = "setDestinationRGBBlendFactor:"(factor: usize);
        fn set_opacity = "setSourceAlphaBlendFactor:"(factor: usize);
        fn set_opacity_below = "setDestinationAlphaBlendFactor:"(factor: usize);
    }
    classes = "+NSObject" {
        fn alloc = "alloc"() -> Object;
    }
    options = "MTLCompileOptions" {
        fn init = "init"() -> Object;
        fn set_mathematics = "setMathMode:"(mode: isize);
    }
    texture_infos = "+MTLTextureDescriptor" {
        fn plane = "texture2DDescriptorWithPixelFormat:width:height:mipmapped:"(
            format: usize, wide: usize, high: usize, has_levels: bool,
        ) -> Object;
    }
    texture_info = "MTLTextureDescriptor" {
        fn set_usage = "setUsage:"(usage: usize);
        fn set_storage = "setStorageMode:"(mode: usize);
    }
    texture = "<MTLTexture>" {
        fn width = "width"() -> usize;
        fn height = "height"() -> usize;
        fn read = "getBytes:bytesPerRow:fromRegion:mipmapLevel:"(
            bytes: *mut c_void, row: usize, region: Region, level: usize,
        );
    }
    layer = "CAMetalLayer" {
        fn next = "nextDrawable"() -> Object;
    }
    drawable = "<CAMetalDrawable>" {
        fn texture = "texture"() -> Object;
    }
}

constants! {
    CODED = "MTLPixelFormatBGRA8Unorm_sRGB": usize = 81;
    ONE = "MTLBlendFactorOne": usize = 1;
    REST = "MTLBlendFactorOneMinusSourceAlpha": usize = 5;
    REST_OF_SECOND = "MTLBlendFactorOneMinusSource1Color": usize = 16;
    REST_OF_SECOND_ALPHA = "MTLBlendFactorOneMinusSource1Alpha": usize = 18;
    KEEPS = "MTLLoadActionLoad": usize = 1;
    CLEARS = "MTLLoadActionClear": usize = 2;
    STORES = "MTLStoreActionStore": usize = 1;
    STRIP = "MTLPrimitiveTypeTriangleStrip": usize = 4;
    SEEN_BY_BOTH = "MTLResourceStorageModeShared": usize = 0;
    SHARED = "MTLStorageModeShared": usize = 0;
    DRAWN_ON = "MTLTextureUsageRenderTarget": usize = 4;
    FAILED = "MTLCommandBufferStatusError": usize = 5;
    AS_IEEE_HAS_IT = "MTLMathModeSafe": isize = 0;
}

linked! {
    unsafe extern "Metal" of kind "framework" {
        fn MTLCopyAllDevices() -> Object;
    }
    unsafe extern "Foundation" of kind "framework" {}
    unsafe extern "QuartzCore" of kind "framework" {}
}
