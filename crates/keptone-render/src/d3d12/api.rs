// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the renderer calls of Direct3D 12 and of DXGI, declared by hand after their headers
//! \[D3D12\] \[DXGI\]: the structures by the names of their fields there, and of each interface the
//! functions that are called, by their places in its table. `tests/d3d12_layout.rs` holds it
//! against the headers.

use keptone_sys::declared::Passed;
use keptone_sys::{constants, linked, structures};
use std::ffi::c_void;
use std::marker::PhantomData;
use std::mem::transmute_copy;
use std::ptr::{NonNull, null_mut};

/// `HRESULT`: below 0 where a function fails.
pub type Outcome = i32;

/// `GUID`, by which an interface is asked for.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

/// An interface of COM's, by its name.
pub trait Interface {
    const ID: Guid;
}

/// A holder of an object, by one of its interfaces: the object lives as long as anybody holds it.
#[derive(Debug)]
pub struct Com<T: Interface> {
    raw: NonNull<c_void>,
    interface: PhantomData<T>,
}

impl<T: Interface> Drop for Com<T> {
    fn drop(&mut self) {
        // SAFETY: every interface has this function there.
        let release: unsafe extern "system" fn(NonNull<c_void>) -> u32 = unsafe { function(self.raw, 2) };
        // SAFETY: the object is there, and this holder of it goes.
        unsafe { release(self.raw) };
    }
}

impl<T: Interface> Com<T> {
    /// What a function gives that makes an object, or why there is none.
    ///
    /// # Safety
    ///
    /// `make` writes a pointer to an object of this interface, whose holder the caller is, where it succeeds.
    pub unsafe fn made(make: impl FnOnce(*const Guid, *mut *mut c_void) -> Outcome) -> Result<Self, Outcome> {
        let (id, mut raw) = (T::ID, null_mut());
        let outcome = make(&raw const id, &raw mut raw);
        let raw = NonNull::new(raw).filter(|_| outcome >= 0);
        raw.map(|raw| Self {
            raw,
            interface: PhantomData,
        })
        .ok_or(outcome)
    }

    /// The object, for a function that takes it.
    pub const fn raw(&self) -> *mut c_void {
        self.raw.as_ptr()
    }

    /// Another interface of the object, if it has that one.
    pub fn by<Other: Interface>(&self) -> Result<Com<Other>, Outcome> {
        type Query = unsafe extern "system" fn(NonNull<c_void>, *const Guid, *mut *mut c_void) -> Outcome;
        // SAFETY: every interface has this function there.
        let query: Query = unsafe { function(self.raw, 0) };
        // SAFETY: the object is there, and so are both places.
        let make = |id, place| unsafe { query(self.raw, id, place) };
        // SAFETY: the function gives a holder of the interface that is named.
        unsafe { Com::made(make) }
    }
}

/// A function of an object's by its place in the object's table.
///
/// # Safety
///
/// The object lives, and has a function of this type there.
unsafe fn function<F: Copy>(object: NonNull<c_void>, place: usize) -> F {
    // SAFETY: an object begins with where its table lies.
    let table = unsafe { object.cast::<NonNull<*const c_void>>().read() };
    // SAFETY: the table has so many functions, as the caller says.
    let place = unsafe { table.add(place) };
    // SAFETY: as above.
    let function = unsafe { place.read() };
    // SAFETY: a function's pointer is one of this type, as the caller says.
    unsafe { transmute_copy::<*const c_void, F>(&function) }
}

macro_rules! interfaces {
    ($(
        $name:ident = $there:literal($a:literal, $b:literal, $c:literal, $d:expr) {
            $($place:literal fn $function:ident($($argument:ident: $type:ty),* $(,)?) $(-> $result:ty)?;)*
        }
    )*) => {
        $(
            #[doc = concat!("`", $there, "`")]
            #[derive(Debug)]
            pub enum $name {}

            impl Interface for $name {
                const ID: Guid = Guid($a, $b, $c, $d);
            }

            impl Com<$name> {
                $(
                    #[doc = concat!("`", $there, "::", stringify!($function), "`")]
                    ///
                    /// # Safety
                    ///
                    /// What the function takes is as its documentation asks for.
                    pub unsafe fn $function(&self, $($argument: $type),*) $(-> $result)? {
                        type Function = unsafe extern "system" fn(NonNull<c_void>, $($type),*) $(-> $result)?;
                        // SAFETY: the object has this interface, whose table has this function there.
                        let function: Function = unsafe { function(self.raw, $place) };
                        // SAFETY: the object is there, and the rest is the caller's.
                        unsafe { function(self.raw, $($argument),*) }
                    }
                )*
            }
        )*
        /// Each interface's name, its identifier, and its functions with their places in its table.
        #[cfg(test)]
        #[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
        pub const INTERFACES: &[(&str, Guid, &[(&str, usize)])] = &[$((
            $there,
            <$name as Interface>::ID,
            &[$((stringify!($function), $place)),*],
        )),*];
        /// Each interface's functions, and how each one's result and then its arguments go.
        #[cfg(test)]
        #[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
        pub const METHODS: &[(&str, &[(char, usize)])] = &[$($((
            concat!($there, "::", stringify!($function)),
            &[
                <fn() $(-> $result)? as keptone_sys::declared::Gives>::AS,
                $(<$type as keptone_sys::declared::Passed>::AS),*
            ],
        ),)*)*];
    };
}

interfaces! {
    Factory = "IDXGIFactory2"(0x50c8_3a1c, 0xe072, 0x4c48, [0x87, 0xb0, 0x36, 0x30, 0xfa, 0x36, 0xa6, 0xd0]) {
        8 fn MakeWindowAssociation(window: *mut c_void, how: u32) -> Outcome;
        12 fn EnumAdapters1(place: u32, adapter: *mut *mut c_void) -> Outcome;
        15 fn CreateSwapChainForHwnd(
            queue: *mut c_void, window: *mut c_void, info: *const ChainInfo, full: *const c_void, output: *mut c_void,
            chain: *mut *mut c_void,
        ) -> Outcome;
    }
    Adapter = "IDXGIAdapter1"(0x2903_8f61, 0x3839, 0x4626, [0x91, 0xfd, 0x08, 0x68, 0x79, 0x01, 0x1a, 0x05]) {
        10 fn GetDesc1(about: *mut AdapterInfo) -> Outcome;
    }
    FirstChain = "IDXGISwapChain1"(
        0x790a_45f7, 0x0d42, 0x4876, [0x98, 0x3a, 0x0a, 0x55, 0xcf, 0xe6, 0xf4, 0xaa]
    ) {}
    Chain = "IDXGISwapChain3"(0x94d9_9bdb, 0xf1f8, 0x4ab0, [0xb2, 0x36, 0x7d, 0xa0, 0x17, 0x0e, 0xda, 0xb1]) {
        9 fn GetBuffer(place: u32, id: *const Guid, image: *mut *mut c_void) -> Outcome;
        13 fn ResizeBuffers(count: u32, wide: u32, high: u32, format: u32, flags: u32) -> Outcome;
        22 fn Present1(interval: u32, flags: u32, changes: *const Changes) -> Outcome;
        33 fn GetFrameLatencyWaitableObject() -> *mut c_void;
        36 fn GetCurrentBackBufferIndex() -> u32;
    }
    Device = "ID3D12Device"(0x1898_19f1, 0x1db6, 0x4b57, [0xbe, 0x54, 0x18, 0x21, 0x33, 0x9b, 0x85, 0xf7]) {
        8 fn CreateCommandQueue(info: *const QueueInfo, id: *const Guid, queue: *mut *mut c_void) -> Outcome;
        9 fn CreateCommandAllocator(kind: u32, id: *const Guid, allocator: *mut *mut c_void) -> Outcome;
        10 fn CreateGraphicsPipelineState(
            info: *const PipelineInfo, id: *const Guid, pipeline: *mut *mut c_void,
        ) -> Outcome;
        12 fn CreateCommandList(
            node: u32, kind: u32, allocator: *mut c_void, pipeline: *mut c_void, id: *const Guid, list: *mut *mut c_void,
        ) -> Outcome;
        13 fn CheckFeatureSupport(what: u32, about: *mut c_void, bytes: u32) -> Outcome;
        14 fn CreateDescriptorHeap(info: *const PlacesInfo, id: *const Guid, places: *mut *mut c_void) -> Outcome;
        15 fn GetDescriptorHandleIncrementSize(kind: u32) -> u32;
        16 fn CreateRootSignature(
            node: u32, bytes: *const c_void, count: usize, id: *const Guid, signature: *mut *mut c_void,
        ) -> Outcome;
        20 fn CreateRenderTargetView(image: *mut c_void, info: *const ViewInfo, place: At);
        27 fn CreateCommittedResource(
            memory: *const MemoryInfo, flags: u32, info: *const ResourceInfo, state: u32, clear: *const c_void,
            id: *const Guid, resource: *mut *mut c_void,
        ) -> Outcome;
        36 fn CreateFence(value: u64, flags: u32, id: *const Guid, fence: *mut *mut c_void) -> Outcome;
        37 fn GetDeviceRemovedReason() -> Outcome;
    }
    Queue = "ID3D12CommandQueue"(0x0ec8_70a6, 0x5d7e, 0x4c22, [0x8c, 0xfc, 0x5b, 0xaa, 0xe0, 0x76, 0x16, 0xed]) {
        10 fn ExecuteCommandLists(count: u32, lists: *const *mut c_void);
        14 fn Signal(fence: *mut c_void, value: u64) -> Outcome;
    }
    Allocator = "ID3D12CommandAllocator"(
        0x6102_dee4, 0xaf59, 0x4b09, [0xb9, 0x99, 0xb4, 0x4d, 0x73, 0xf0, 0x9b, 0x24]
    ) {
        8 fn Reset() -> Outcome;
    }
    Commands = "ID3D12GraphicsCommandList"(
        0x5b16_0d0f, 0xac1b, 0x4185, [0x8b, 0xa8, 0xb3, 0xae, 0x42, 0xa5, 0xa4, 0x55]
    ) {
        9 fn Close() -> Outcome;
        10 fn Reset(allocator: *mut c_void, pipeline: *mut c_void) -> Outcome;
        12 fn DrawInstanced(corners: u32, count: u32, corner: u32, first: u32);
        16 fn CopyTextureRegion(
            to: *const CopyPlace, x: u32, y: u32, z: u32, from: *const CopyPlace, part: *const c_void,
        );
        20 fn IASetPrimitiveTopology(topology: u32);
        21 fn RSSetViewports(count: u32, viewports: *const Viewport);
        22 fn RSSetScissorRects(count: u32, areas: *const Edges);
        25 fn SetPipelineState(pipeline: *mut c_void);
        26 fn ResourceBarrier(count: u32, barriers: *const Barrier);
        30 fn SetGraphicsRootSignature(signature: *mut c_void);
        36 fn SetGraphicsRoot32BitConstants(place: u32, count: u32, words: *const c_void, from: u32);
        40 fn SetGraphicsRootShaderResourceView(place: u32, address: u64);
        46 fn OMSetRenderTargets(count: u32, views: *const At, in_a_row: i32, depth: *const At);
        48 fn ClearRenderTargetView(view: At, colour: *const [f32; 4], count: u32, areas: *const Edges);
    }
    Fence = "ID3D12Fence"(0x0a75_3dcf, 0xc4d8, 0x4b91, [0xad, 0xf6, 0xbe, 0x5a, 0x60, 0xd9, 0x5a, 0x76]) {
        8 fn GetCompletedValue() -> u64;
        9 fn SetEventOnCompletion(value: u64, event: *mut c_void) -> Outcome;
    }
    Signature = "ID3D12RootSignature"(
        0xc54a_6b66, 0x72df, 0x4ee8, [0x8b, 0xe5, 0xa9, 0x46, 0xa1, 0x42, 0x92, 0x14]
    ) {}
    Pipeline = "ID3D12PipelineState"(
        0x765a_30f3, 0xf624, 0x4c6f, [0xa8, 0x28, 0xac, 0xe9, 0x48, 0x62, 0x24, 0x45]
    ) {}
    Resource = "ID3D12Resource"(0x6964_42be, 0xa72e, 0x4059, [0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad]) {
        8 fn Map(part: u32, read: *const c_void, bytes: *mut *mut c_void) -> Outcome;
        11 fn GetGPUVirtualAddress() -> u64;
    }
    Places = "ID3D12DescriptorHeap"(0x8efb_471d, 0x616c, 0x4f49, [0x90, 0xf7, 0x12, 0x7b, 0xb7, 0x63, 0xfa, 0x51]) {}
    Blob = "ID3D10Blob"(0x8ba5_fb08, 0x5195, 0x40e2, [0xac, 0x58, 0x0d, 0x98, 0x9c, 0x3a, 0x01, 0x02]) {
        3 fn GetBufferPointer() -> *mut c_void;
        4 fn GetBufferSize() -> usize;
    }
}

/// The place of `ID3D12DescriptorHeap::GetCPUDescriptorHandleForHeapStart` in its table.
pub const START: usize = 9;

impl Com<Places> {
    /// Where the first of the places lies. It comes as a structure, which an interface's functions write where they are
    /// told to.
    pub fn start(&self) -> At {
        type Start = unsafe extern "system" fn(NonNull<c_void>, *mut At) -> *mut At;
        // SAFETY: the interface has this function there.
        let function: Start = unsafe { function(self.raw, START) };
        let mut start = At { place: 0 };
        // SAFETY: the object is there, and so is the place for the address.
        unsafe { function(self.raw, &raw mut start) };
        start
    }
}

/// The one structure that goes to functions itself, as the number that it is.
impl Passed for At {
    const AS: (char, usize) = ('s', size_of::<Self>());
}

structures! {
    AdapterInfo = "DXGI_ADAPTER_DESC1" {
        name = "Description": [u16; 128],
        vendor = "VendorId": u32,
        device = "DeviceId": u32,
        system = "SubSysId": u32,
        revision = "Revision": u32,
        own = "DedicatedVideoMemory": usize,
        kept = "DedicatedSystemMemory": usize,
        shared = "SharedSystemMemory": usize,
        id = "AdapterLuid": [u32; 2],
        flags = "Flags": u32,
    }
    Samples = "DXGI_SAMPLE_DESC" {
        count = "Count": u32,
        quality = "Quality": u32,
    }
    ChainInfo = "DXGI_SWAP_CHAIN_DESC1" {
        wide = "Width": u32,
        high = "Height": u32,
        format = "Format": u32,
        stereo = "Stereo": i32,
        samples = "SampleDesc": Samples,
        usage = "BufferUsage": u32,
        images = "BufferCount": u32,
        scaling = "Scaling": u32,
        effect = "SwapEffect": u32,
        alpha = "AlphaMode": u32,
        flags = "Flags": u32,
    }
    Edges = "RECT" {
        left = "left": i32,
        top = "top": i32,
        right = "right": i32,
        bottom = "bottom": i32,
    }
    Changes = "DXGI_PRESENT_PARAMETERS" {
        count = "DirtyRectsCount": u32,
        parts = "pDirtyRects": *const Edges,
        scrolled = "pScrollRect": *const Edges,
        by = "pScrollOffset": *const c_void,
    }
    QueueInfo = "D3D12_COMMAND_QUEUE_DESC" {
        kind = "Type": u32,
        priority = "Priority": i32,
        flags = "Flags": u32,
        node = "NodeMask": u32,
    }
    PlacesInfo = "D3D12_DESCRIPTOR_HEAP_DESC" {
        kind = "Type": u32,
        count = "NumDescriptors": u32,
        flags = "Flags": u32,
        node = "NodeMask": u32,
    }
    At = "D3D12_CPU_DESCRIPTOR_HANDLE" {
        place = "ptr": usize,
    }
    Constants = "D3D12_ROOT_CONSTANTS" {
        register = "ShaderRegister": u32,
        space = "RegisterSpace": u32,
        count = "Num32BitValues": u32,
    }
    SignatureInfo = "D3D12_ROOT_SIGNATURE_DESC" {
        parameters = "NumParameters": u32,
        parameter_list = "pParameters": *const Parameter,
        samplers = "NumStaticSamplers": u32,
        sampler_list = "pStaticSamplers": *const c_void,
        flags = "Flags": u32,
    }
    Code = "D3D12_SHADER_BYTECODE" {
        bytes = "pShaderBytecode": *const c_void,
        count = "BytecodeLength": usize,
    }
    StreamInfo = "D3D12_STREAM_OUTPUT_DESC" {
        list = "pSODeclaration": *const c_void,
        count = "NumEntries": u32,
        strides = "pBufferStrides": *const u32,
        stride_count = "NumStrides": u32,
        stream = "RasterizedStream": u32,
    }
    Blend = "D3D12_RENDER_TARGET_BLEND_DESC" {
        on = "BlendEnable": i32,
        logic = "LogicOpEnable": i32,
        light = "SrcBlend": u32,
        below = "DestBlend": u32,
        with = "BlendOp": u32,
        opacity = "SrcBlendAlpha": u32,
        opacity_below = "DestBlendAlpha": u32,
        opacity_with = "BlendOpAlpha": u32,
        logic_with = "LogicOp": u32,
        channels = "RenderTargetWriteMask": u8,
    }
    BlendInfo = "D3D12_BLEND_DESC" {
        by_coverage = "AlphaToCoverageEnable": i32,
        one_by_one = "IndependentBlendEnable": i32,
        targets = "RenderTarget": [Blend; 8],
    }
    RasterInfo = "D3D12_RASTERIZER_DESC" {
        fill = "FillMode": u32,
        cull = "CullMode": u32,
        front = "FrontCounterClockwise": i32,
        bias = "DepthBias": i32,
        bias_clamp = "DepthBiasClamp": f32,
        bias_slope = "SlopeScaledDepthBias": f32,
        clip = "DepthClipEnable": i32,
        samples = "MultisampleEnable": i32,
        lines = "AntialiasedLineEnable": i32,
        forced = "ForcedSampleCount": u32,
        conservative = "ConservativeRaster": u32,
    }
    Face = "D3D12_DEPTH_STENCILOP_DESC" {
        fail = "StencilFailOp": u32,
        depth_fail = "StencilDepthFailOp": u32,
        pass = "StencilPassOp": u32,
        compare = "StencilFunc": u32,
    }
    DepthInfo = "D3D12_DEPTH_STENCIL_DESC" {
        on = "DepthEnable": i32,
        writes = "DepthWriteMask": u32,
        compare = "DepthFunc": u32,
        stencil = "StencilEnable": i32,
        reads = "StencilReadMask": u8,
        changes = "StencilWriteMask": u8,
        front = "FrontFace": Face,
        back = "BackFace": Face,
    }
    InputInfo = "D3D12_INPUT_LAYOUT_DESC" {
        list = "pInputElementDescs": *const c_void,
        count = "NumElements": u32,
    }
    PipelineInfo = "D3D12_GRAPHICS_PIPELINE_STATE_DESC" {
        signature = "pRootSignature": *mut c_void,
        vertex = "VS": Code,
        pixel = "PS": Code,
        domain = "DS": Code,
        hull = "HS": Code,
        geometry = "GS": Code,
        stream = "StreamOutput": StreamInfo,
        blend = "BlendState": BlendInfo,
        samples_drawn = "SampleMask": u32,
        raster = "RasterizerState": RasterInfo,
        depth = "DepthStencilState": DepthInfo,
        input = "InputLayout": InputInfo,
        cut = "IBStripCutValue": u32,
        topology = "PrimitiveTopologyType": u32,
        targets = "NumRenderTargets": u32,
        formats = "RTVFormats": [u32; 8],
        depth_format = "DSVFormat": u32,
        samples = "SampleDesc": Samples,
        node = "NodeMask": u32,
        cached = "CachedPSO": Code,
        flags = "Flags": u32,
    }
    MemoryInfo = "D3D12_HEAP_PROPERTIES" {
        kind = "Type": u32,
        page = "CPUPageProperty": u32,
        pool = "MemoryPoolPreference": u32,
        node = "CreationNodeMask": u32,
        seen_by = "VisibleNodeMask": u32,
    }
    ResourceInfo = "D3D12_RESOURCE_DESC" {
        kind = "Dimension": u32,
        alignment = "Alignment": u64,
        wide = "Width": u64,
        high = "Height": u32,
        layers = "DepthOrArraySize": u16,
        levels = "MipLevels": u16,
        format = "Format": u32,
        samples = "SampleDesc": Samples,
        layout = "Layout": u32,
        flags = "Flags": u32,
    }
    Turn = "D3D12_RESOURCE_TRANSITION_BARRIER" {
        resource = "pResource": *mut c_void,
        part = "Subresource": u32,
        before = "StateBefore": u32,
        after = "StateAfter": u32,
    }
    Viewport = "D3D12_VIEWPORT" {
        x = "TopLeftX": f32,
        y = "TopLeftY": f32,
        wide = "Width": f32,
        high = "Height": f32,
        near = "MinDepth": f32,
        far = "MaxDepth": f32,
    }
    Rows = "D3D12_SUBRESOURCE_FOOTPRINT" {
        format = "Format": u32,
        wide = "Width": u32,
        high = "Height": u32,
        deep = "Depth": u32,
        row = "RowPitch": u32,
    }
    Laid = "D3D12_PLACED_SUBRESOURCE_FOOTPRINT" {
        offset = "Offset": u64,
        rows = "Footprint": Rows,
    }
}

/// `D3D12_ROOT_PARAMETER`, what its union has as numbers, of which a descriptor takes the first two: the register and
/// its space.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct Parameter {
    pub kind: u32,
    /// The union lies as the address does that it may hold.
    pub gap: u32,
    pub constants: Constants,
    pub rest: u32,
    pub seen_by: u32,
}

/// `D3D12_RESOURCE_BARRIER`, as one of a transition.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Barrier {
    pub kind: u32,
    pub flags: u32,
    pub turn: Turn,
}

/// `D3D12_RENDER_TARGET_VIEW_DESC`, as one of a plane: its level and its slice.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub struct ViewInfo {
    pub format: u32,
    pub kind: u32,
    pub plane: [u32; 2],
    pub rest: [u32; 2],
}

/// `D3D12_TEXTURE_COPY_LOCATION`: the first word of the union is an image's part, and all of it is where the rows of a
/// buffer lie.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CopyPlace {
    pub resource: *mut c_void,
    pub kind: u32,
    pub laid: Laid,
}

/// Where the fields of these four lie, by the names that the headers have for them.
#[cfg(test)]
#[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
pub const UNIONS: &[keptone_sys::declared::Layout] = &[
    (
        "D3D12_ROOT_PARAMETER",
        size_of::<Parameter>(),
        align_of::<Parameter>(),
        &[
            ("ParameterType", core::mem::offset_of!(Parameter, kind)),
            ("Constants", core::mem::offset_of!(Parameter, constants)),
            ("Descriptor", core::mem::offset_of!(Parameter, constants)),
            ("ShaderVisibility", core::mem::offset_of!(Parameter, seen_by)),
        ],
    ),
    (
        "D3D12_RESOURCE_BARRIER",
        size_of::<Barrier>(),
        align_of::<Barrier>(),
        &[
            ("Type", core::mem::offset_of!(Barrier, kind)),
            ("Flags", core::mem::offset_of!(Barrier, flags)),
            ("Transition", core::mem::offset_of!(Barrier, turn)),
        ],
    ),
    (
        "D3D12_RENDER_TARGET_VIEW_DESC",
        size_of::<ViewInfo>(),
        align_of::<ViewInfo>(),
        &[
            ("Format", core::mem::offset_of!(ViewInfo, format)),
            ("ViewDimension", core::mem::offset_of!(ViewInfo, kind)),
            ("Texture2D", core::mem::offset_of!(ViewInfo, plane)),
        ],
    ),
    (
        "D3D12_TEXTURE_COPY_LOCATION",
        size_of::<CopyPlace>(),
        align_of::<CopyPlace>(),
        &[
            ("pResource", core::mem::offset_of!(CopyPlace, resource)),
            ("Type", core::mem::offset_of!(CopyPlace, kind)),
            ("PlacedFootprint", core::mem::offset_of!(CopyPlace, laid)),
            ("SubresourceIndex", core::mem::offset_of!(CopyPlace, laid)),
        ],
    ),
];

constants! {
    SOFTWARE = "DXGI_ADAPTER_FLAG_SOFTWARE": u32 = 2;
    NO_CHANGES = "DXGI_MWA_NO_WINDOW_CHANGES": u32 = 1;
    NO_KEYS = "DXGI_MWA_NO_ALT_ENTER": u32 = 2;
    BGRA = "DXGI_FORMAT_B8G8R8A8_UNORM": u32 = 87;
    BGRA_CODED = "DXGI_FORMAT_B8G8R8A8_UNORM_SRGB": u32 = 91;
    DRAWN_ON = "DXGI_USAGE_RENDER_TARGET_OUTPUT": u32 = 0x20;
    AT_ITS_CORNER = "DXGI_SCALING_NONE": u32 = 1;
    ONE_AFTER_ANOTHER = "DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL": u32 = 3;
    NO_ALPHA = "DXGI_ALPHA_MODE_IGNORE": u32 = 3;
    TELLS = "DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT": u32 = 0x40;
    LEVEL = "D3D_FEATURE_LEVEL_11_0": u32 = 0xb000;
    SHADER_MODEL = "D3D12_FEATURE_SHADER_MODEL": u32 = 7;
    MODEL = "D3D_SHADER_MODEL_6_0": u32 = 0x60;
    DIRECT = "D3D12_COMMAND_LIST_TYPE_DIRECT": u32 = 0;
    TARGETS = "D3D12_DESCRIPTOR_HEAP_TYPE_RTV": u32 = 2;
    NUMBERS = "D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS": u32 = 1;
    READ = "D3D12_ROOT_PARAMETER_TYPE_SRV": u32 = 3;
    BY_CORNERS = "D3D12_SHADER_VISIBILITY_VERTEX": u32 = 1;
    BY_PIXELS = "D3D12_SHADER_VISIBILITY_PIXEL": u32 = 5;
    VERSION = "D3D_ROOT_SIGNATURE_VERSION_1": u32 = 1;
    ONE = "D3D12_BLEND_ONE": u32 = 2;
    REST = "D3D12_BLEND_INV_SRC_ALPHA": u32 = 6;
    REST_OF_SECOND = "D3D12_BLEND_INV_SRC1_COLOR": u32 = 17;
    REST_OF_SECOND_ALPHA = "D3D12_BLEND_INV_SRC1_ALPHA": u32 = 19;
    ADD = "D3D12_BLEND_OP_ADD": u32 = 1;
    NO_LOGIC = "D3D12_LOGIC_OP_NOOP": u32 = 4;
    EVERY_CHANNEL = "D3D12_COLOR_WRITE_ENABLE_ALL": u32 = 15;
    FILLED = "D3D12_FILL_MODE_SOLID": u32 = 3;
    BOTH_SIDES = "D3D12_CULL_MODE_NONE": u32 = 1;
    ALWAYS = "D3D12_COMPARISON_FUNC_ALWAYS": u32 = 8;
    KEEP = "D3D12_STENCIL_OP_KEEP": u32 = 1;
    TRIANGLES = "D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE": u32 = 3;
    STRIP = "D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP": u32 = 5;
    ITS_OWN = "D3D12_HEAP_TYPE_DEFAULT": u32 = 1;
    WRITTEN = "D3D12_HEAP_TYPE_UPLOAD": u32 = 2;
    READ_BACK = "D3D12_HEAP_TYPE_READBACK": u32 = 3;
    BUFFER = "D3D12_RESOURCE_DIMENSION_BUFFER": u32 = 1;
    PLANE = "D3D12_RESOURCE_DIMENSION_TEXTURE2D": u32 = 3;
    IN_ROWS = "D3D12_TEXTURE_LAYOUT_ROW_MAJOR": u32 = 1;
    TARGET = "D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET": u32 = 1;
    PLANE_VIEW = "D3D12_RTV_DIMENSION_TEXTURE2D": u32 = 4;
    SHOWN = "D3D12_RESOURCE_STATE_PRESENT": u32 = 0;
    BEING_DRAWN_ON = "D3D12_RESOURCE_STATE_RENDER_TARGET": u32 = 4;
    BEING_COPIED = "D3D12_RESOURCE_STATE_COPY_SOURCE": u32 = 0x800;
    BEING_COPIED_TO = "D3D12_RESOURCE_STATE_COPY_DEST": u32 = 0x400;
    BEING_READ = "D3D12_RESOURCE_STATE_GENERIC_READ": u32 = 0xac3;
    TURNS = "D3D12_RESOURCE_BARRIER_TYPE_TRANSITION": u32 = 0;
    COPY_IMAGE = "D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX": u32 = 0;
    COPY_ROWS = "D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT": u32 = 1;
    ROW = "D3D12_TEXTURE_DATA_PITCH_ALIGNMENT": u32 = 256;
    LONGEST = "D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION": u32 = 16384;
}

linked! {
    unsafe extern "dxgi" {
        fn CreateDXGIFactory2(u32, *const Guid, *mut *mut c_void) -> Outcome;
    }
    unsafe extern "d3d12" {
        fn D3D12CreateDevice(*mut c_void, u32, *const Guid, *mut *mut c_void) -> Outcome;
        fn D3D12SerializeRootSignature(*const SignatureInfo, u32, *mut *mut c_void, *mut *mut c_void) -> Outcome;
    }
}
