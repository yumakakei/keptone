// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).

//! What the renderer calls of Vulkan 1.3, declared by hand after its specification
//! \[VULKAN\]: structures with the names of their fields there, constants and
//! functions. `tests/vulkan_layout.rs` holds the first two against Vulkan's own headers.

use std::ffi::{CStr, c_char, c_void};
use std::ptr::null;

/// What the driver gives as a pointer: an instance, a device, a queue, a list of commands.
pub type Handle = *mut c_void;
/// Any other object of a device's.
pub type Id = u64;
/// What a call says of how it went: 0, more than it where there is something to say, and less where it failed.
pub type Outcome = i32;

/// The first two fields of most structures: what the structure is, and what follows it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Head {
    kind: u32,
    next: *const c_void,
}

impl Head {
    /// The same with another structure after it.
    pub const fn before<T>(self, next: &T) -> Self {
        Self {
            next: std::ptr::from_ref(next).cast(),
            ..self
        }
    }
}

/// The name of a structure in Vulkan, its size and its alignment, and its fields' names there and their places.
#[cfg(test)]
#[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
pub type Layout = (&'static str, usize, usize, &'static [(&'static str, usize)]);

macro_rules! structures {
    ($(
        $name:ident = $vulkan:literal $(($kind:literal = $kind_name:literal))? {
            $($field:ident = $there:literal: $type:ty),* $(,)?
        }
    )*) => {
        $(
            #[doc = concat!("`", $vulkan, "`")]
            #[repr(C)]
            #[derive(Clone, Copy, Debug)]
            pub struct $name {
                $(#[doc = concat!("`", $kind_name, "`")] pub head: Head,)?
                $(#[doc = concat!("`", $there, "`")] pub $field: $type),*
            }
            $(impl $name {
                #[doc = concat!("`", $kind_name, "`")]
                pub const HEAD: Head = Head { kind: $kind, next: null() };
            })?
        )*
        #[cfg(test)]
        #[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
        pub const LAYOUTS: &[Layout] = &[$((
            $vulkan,
            size_of::<$name>(),
            align_of::<$name>(),
            &[$(($there, core::mem::offset_of!($name, $field))),*],
        )),*];
        #[cfg(test)]
        #[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
        pub const KINDS: &[(&str, u64)] = &[$($(($kind_name, $kind),)?)*];
    };
}

structures! {
    AboutInfo = "VkApplicationInfo" (0 = "VK_STRUCTURE_TYPE_APPLICATION_INFO") {
        name = "pApplicationName": *const c_char,
        version = "applicationVersion": u32,
        engine = "pEngineName": *const c_char,
        engine_version = "engineVersion": u32,
        api = "apiVersion": u32,
    }
    InstanceInfo = "VkInstanceCreateInfo" (1 = "VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO") {
        flags = "flags": u32,
        application = "pApplicationInfo": *const AboutInfo,
        layers = "enabledLayerCount": u32,
        layer_list = "ppEnabledLayerNames": *const *const c_char,
        extensions = "enabledExtensionCount": u32,
        extension_list = "ppEnabledExtensionNames": *const *const c_char,
    }
    Extension = "VkExtensionProperties" {
        name = "extensionName": [c_char; 256],
        version = "specVersion": u32,
    }
    Limits = "VkPhysicalDeviceLimits" {
        line = "maxImageDimension1D": u32,
        plane = "maxImageDimension2D": u32,
        others = "maxImageDimension3D": [u64; 62],
    }
    Properties = "VkPhysicalDeviceProperties" {
        api = "apiVersion": u32,
        driver = "driverVersion": u32,
        vendor = "vendorID": u32,
        device = "deviceID": u32,
        kind = "deviceType": u32,
        name = "deviceName": [c_char; 256],
        cache = "pipelineCacheUUID": [u8; 16],
        limits = "limits": Limits,
        sparse = "sparseProperties": [u32; 5],
    }
    QueueFamily = "VkQueueFamilyProperties" {
        flags = "queueFlags": u32,
        count = "queueCount": u32,
        time_bits = "timestampValidBits": u32,
        granularity = "minImageTransferGranularity": [u32; 3],
    }
    MemoryType = "VkMemoryType" {
        flags = "propertyFlags": u32,
        heap = "heapIndex": u32,
    }
    MemoryHeap = "VkMemoryHeap" {
        size = "size": u64,
        flags = "flags": u32,
    }
    MemoryProperties = "VkPhysicalDeviceMemoryProperties" {
        types = "memoryTypeCount": u32,
        type_list = "memoryTypes": [MemoryType; 32],
        heaps = "memoryHeapCount": u32,
        heap_list = "memoryHeaps": [MemoryHeap; 16],
    }
    QueueInfo = "VkDeviceQueueCreateInfo" (2 = "VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO") {
        flags = "flags": u32,
        family = "queueFamilyIndex": u32,
        count = "queueCount": u32,
        priorities = "pQueuePriorities": *const f32,
    }
    DynamicRendering = "VkPhysicalDeviceDynamicRenderingFeatures"
        (1_000_044_003 = "VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_FEATURES") {
        on = "dynamicRendering": u32,
    }
    DeviceInfo = "VkDeviceCreateInfo" (3 = "VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO") {
        flags = "flags": u32,
        queues = "queueCreateInfoCount": u32,
        queue_list = "pQueueCreateInfos": *const QueueInfo,
        layers = "enabledLayerCount": u32,
        layer_list = "ppEnabledLayerNames": *const *const c_char,
        extensions = "enabledExtensionCount": u32,
        extension_list = "ppEnabledExtensionNames": *const *const c_char,
        features = "pEnabledFeatures": *const Features,
    }
    BufferInfo = "VkBufferCreateInfo" (12 = "VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO") {
        flags = "flags": u32,
        size = "size": u64,
        usage = "usage": u32,
        sharing = "sharingMode": u32,
        families = "queueFamilyIndexCount": u32,
        family_list = "pQueueFamilyIndices": *const u32,
    }
    Requirements = "VkMemoryRequirements" {
        size = "size": u64,
        alignment = "alignment": u64,
        types = "memoryTypeBits": u32,
    }
    MemoryInfo = "VkMemoryAllocateInfo" (5 = "VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO") {
        size = "allocationSize": u64,
        kind = "memoryTypeIndex": u32,
    }
    ImageInfo = "VkImageCreateInfo" (14 = "VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO") {
        flags = "flags": u32,
        kind = "imageType": u32,
        format = "format": u32,
        extent = "extent": [u32; 3],
        levels = "mipLevels": u32,
        layers = "arrayLayers": u32,
        samples = "samples": u32,
        tiling = "tiling": u32,
        usage = "usage": u32,
        sharing = "sharingMode": u32,
        families = "queueFamilyIndexCount": u32,
        family_list = "pQueueFamilyIndices": *const u32,
        layout = "initialLayout": u32,
    }
    Range = "VkImageSubresourceRange" {
        aspect = "aspectMask": u32,
        level = "baseMipLevel": u32,
        levels = "levelCount": u32,
        layer = "baseArrayLayer": u32,
        layers = "layerCount": u32,
    }
    ViewInfo = "VkImageViewCreateInfo" (15 = "VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO") {
        flags = "flags": u32,
        image = "image": Id,
        kind = "viewType": u32,
        format = "format": u32,
        channels = "components": [u32; 4],
        range = "subresourceRange": Range,
    }
    ModuleInfo = "VkShaderModuleCreateInfo" (16 = "VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO") {
        flags = "flags": u32,
        size = "codeSize": usize,
        code = "pCode": *const u32,
    }
    Binding = "VkDescriptorSetLayoutBinding" {
        place = "binding": u32,
        kind = "descriptorType": u32,
        count = "descriptorCount": u32,
        stages = "stageFlags": u32,
        samplers = "pImmutableSamplers": *const Id,
    }
    SetInfo = "VkDescriptorSetLayoutCreateInfo" (32 = "VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO") {
        flags = "flags": u32,
        bindings = "bindingCount": u32,
        binding_list = "pBindings": *const Binding,
    }
    PushRange = "VkPushConstantRange" {
        stages = "stageFlags": u32,
        offset = "offset": u32,
        size = "size": u32,
    }
    LayoutInfo = "VkPipelineLayoutCreateInfo" (30 = "VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO") {
        flags = "flags": u32,
        sets = "setLayoutCount": u32,
        set_list = "pSetLayouts": *const Id,
        ranges = "pushConstantRangeCount": u32,
        range_list = "pPushConstantRanges": *const PushRange,
    }
    StageInfo = "VkPipelineShaderStageCreateInfo" (18 = "VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO") {
        flags = "flags": u32,
        stage = "stage": u32,
        module = "module": Id,
        name = "pName": *const c_char,
        constants = "pSpecializationInfo": *const c_void,
    }
    InputInfo = "VkPipelineVertexInputStateCreateInfo"
        (19 = "VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO") {
        flags = "flags": u32,
        bindings = "vertexBindingDescriptionCount": u32,
        binding_list = "pVertexBindingDescriptions": *const c_void,
        attributes = "vertexAttributeDescriptionCount": u32,
        attribute_list = "pVertexAttributeDescriptions": *const c_void,
    }
    AssemblyInfo = "VkPipelineInputAssemblyStateCreateInfo"
        (20 = "VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO") {
        flags = "flags": u32,
        topology = "topology": u32,
        restart = "primitiveRestartEnable": u32,
    }
    ViewportInfo = "VkPipelineViewportStateCreateInfo"
        (22 = "VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO") {
        flags = "flags": u32,
        viewports = "viewportCount": u32,
        viewport_list = "pViewports": *const Viewport,
        scissors = "scissorCount": u32,
        scissor_list = "pScissors": *const Area,
    }
    RasterInfo = "VkPipelineRasterizationStateCreateInfo"
        (23 = "VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO") {
        flags = "flags": u32,
        clamp = "depthClampEnable": u32,
        discard = "rasterizerDiscardEnable": u32,
        polygon = "polygonMode": u32,
        cull = "cullMode": u32,
        front = "frontFace": u32,
        bias = "depthBiasEnable": u32,
        bias_constant = "depthBiasConstantFactor": f32,
        bias_clamp = "depthBiasClamp": f32,
        bias_slope = "depthBiasSlopeFactor": f32,
        line = "lineWidth": f32,
    }
    SamplesInfo = "VkPipelineMultisampleStateCreateInfo"
        (24 = "VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO") {
        flags = "flags": u32,
        samples = "rasterizationSamples": u32,
        shading = "sampleShadingEnable": u32,
        least = "minSampleShading": f32,
        mask = "pSampleMask": *const u32,
        to_coverage = "alphaToCoverageEnable": u32,
        to_one = "alphaToOneEnable": u32,
    }
    Blend = "VkPipelineColorBlendAttachmentState" {
        on = "blendEnable": u32,
        light = "srcColorBlendFactor": u32,
        below = "dstColorBlendFactor": u32,
        with = "colorBlendOp": u32,
        opacity = "srcAlphaBlendFactor": u32,
        opacity_below = "dstAlphaBlendFactor": u32,
        opacity_with = "alphaBlendOp": u32,
        channels = "colorWriteMask": u32,
    }
    BlendInfo = "VkPipelineColorBlendStateCreateInfo"
        (26 = "VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO") {
        flags = "flags": u32,
        logic = "logicOpEnable": u32,
        logic_with = "logicOp": u32,
        targets = "attachmentCount": u32,
        target_list = "pAttachments": *const Blend,
        constants = "blendConstants": [f32; 4],
    }
    DynamicInfo = "VkPipelineDynamicStateCreateInfo"
        (27 = "VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO") {
        flags = "flags": u32,
        states = "dynamicStateCount": u32,
        state_list = "pDynamicStates": *const u32,
    }
    TargetsInfo = "VkPipelineRenderingCreateInfo" (1_000_044_002 = "VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO") {
        views = "viewMask": u32,
        targets = "colorAttachmentCount": u32,
        format_list = "pColorAttachmentFormats": *const u32,
        depth = "depthAttachmentFormat": u32,
        stencil = "stencilAttachmentFormat": u32,
    }
    PipelineInfo = "VkGraphicsPipelineCreateInfo" (28 = "VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO") {
        flags = "flags": u32,
        stages = "stageCount": u32,
        stage_list = "pStages": *const StageInfo,
        input = "pVertexInputState": *const InputInfo,
        assembly = "pInputAssemblyState": *const AssemblyInfo,
        tessellation = "pTessellationState": *const c_void,
        viewport = "pViewportState": *const ViewportInfo,
        raster = "pRasterizationState": *const RasterInfo,
        samples = "pMultisampleState": *const SamplesInfo,
        depth = "pDepthStencilState": *const c_void,
        blend = "pColorBlendState": *const BlendInfo,
        dynamic = "pDynamicState": *const DynamicInfo,
        layout = "layout": Id,
        pass = "renderPass": Id,
        subpass = "subpass": u32,
        base = "basePipelineHandle": Id,
        base_index = "basePipelineIndex": i32,
    }
    PoolInfo = "VkCommandPoolCreateInfo" (39 = "VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO") {
        flags = "flags": u32,
        family = "queueFamilyIndex": u32,
    }
    CommandsInfo = "VkCommandBufferAllocateInfo" (40 = "VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO") {
        pool = "commandPool": Id,
        level = "level": u32,
        count = "commandBufferCount": u32,
    }
    BeginInfo = "VkCommandBufferBeginInfo" (42 = "VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO") {
        flags = "flags": u32,
        inherited = "pInheritanceInfo": *const c_void,
    }
    FenceInfo = "VkFenceCreateInfo" (8 = "VK_STRUCTURE_TYPE_FENCE_CREATE_INFO") {
        flags = "flags": u32,
    }
    MemoryBarrier = "VkMemoryBarrier" (46 = "VK_STRUCTURE_TYPE_MEMORY_BARRIER") {
        from = "srcAccessMask": u32,
        to = "dstAccessMask": u32,
    }
    ImageBarrier = "VkImageMemoryBarrier" (45 = "VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER") {
        from = "srcAccessMask": u32,
        to = "dstAccessMask": u32,
        before = "oldLayout": u32,
        after = "newLayout": u32,
        family_from = "srcQueueFamilyIndex": u32,
        family_to = "dstQueueFamilyIndex": u32,
        image = "image": Id,
        range = "subresourceRange": Range,
    }
    Viewport = "VkViewport" {
        x = "x": f32,
        y = "y": f32,
        width = "width": f32,
        height = "height": f32,
        near = "minDepth": f32,
        far = "maxDepth": f32,
    }
    Area = "VkRect2D" {
        at = "offset": [i32; 2],
        extent = "extent": [u32; 2],
    }
    TargetInfo = "VkRenderingAttachmentInfo" (1_000_044_001 = "VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO") {
        view = "imageView": Id,
        layout = "imageLayout": u32,
        resolve = "resolveMode": u32,
        resolve_view = "resolveImageView": Id,
        resolve_layout = "resolveImageLayout": u32,
        load = "loadOp": u32,
        store = "storeOp": u32,
        clear = "clearValue": [f32; 4],
    }
    RenderingInfo = "VkRenderingInfo" (1_000_044_000 = "VK_STRUCTURE_TYPE_RENDERING_INFO") {
        flags = "flags": u32,
        area = "renderArea": Area,
        layers = "layerCount": u32,
        views = "viewMask": u32,
        targets = "colorAttachmentCount": u32,
        target_list = "pColorAttachments": *const TargetInfo,
        depth = "pDepthAttachment": *const TargetInfo,
        stencil = "pStencilAttachment": *const TargetInfo,
    }
    Clear = "VkClearAttachment" {
        aspect = "aspectMask": u32,
        target = "colorAttachment": u32,
        value = "clearValue": [f32; 4],
    }
    ClearArea = "VkClearRect" {
        area = "rect": Area,
        layer = "baseArrayLayer": u32,
        layers = "layerCount": u32,
    }
    Part = "VkDescriptorBufferInfo" {
        buffer = "buffer": Id,
        offset = "offset": u64,
        size = "range": u64,
    }
    Write = "VkWriteDescriptorSet" (35 = "VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET") {
        set = "dstSet": Id,
        place = "dstBinding": u32,
        element = "dstArrayElement": u32,
        count = "descriptorCount": u32,
        kind = "descriptorType": u32,
        images = "pImageInfo": *const c_void,
        buffers = "pBufferInfo": *const Part,
        texels = "pTexelBufferView": *const c_void,
    }
    Copied = "VkImageSubresourceLayers" {
        aspect = "aspectMask": u32,
        level = "mipLevel": u32,
        layer = "baseArrayLayer": u32,
        layers = "layerCount": u32,
    }
    Copy_ = "VkBufferImageCopy" {
        offset = "bufferOffset": u64,
        row = "bufferRowLength": u32,
        height = "bufferImageHeight": u32,
        from = "imageSubresource": Copied,
        at = "imageOffset": [i32; 3],
        extent = "imageExtent": [u32; 3],
    }
    SemaphoreInfo = "VkSemaphoreCreateInfo" (9 = "VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO") {
        flags = "flags": u32,
    }
    XcbInfo = "VkXcbSurfaceCreateInfoKHR" (1_000_005_000 = "VK_STRUCTURE_TYPE_XCB_SURFACE_CREATE_INFO_KHR") {
        flags = "flags": u32,
        connection = "connection": *mut c_void,
        window = "window": u32,
    }
    WaylandInfo = "VkWaylandSurfaceCreateInfoKHR" (1_000_006_000 = "VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR") {
        flags = "flags": u32,
        display = "display": *mut c_void,
        surface = "surface": *mut c_void,
    }
    Capabilities = "VkSurfaceCapabilitiesKHR" {
        least = "minImageCount": u32,
        most = "maxImageCount": u32,
        now = "currentExtent": [u32; 2],
        smallest = "minImageExtent": [u32; 2],
        largest = "maxImageExtent": [u32; 2],
        layers = "maxImageArrayLayers": u32,
        turns = "supportedTransforms": u32,
        turn = "currentTransform": u32,
        alphas = "supportedCompositeAlpha": u32,
        usage = "supportedUsageFlags": u32,
    }
    SurfaceFormat = "VkSurfaceFormatKHR" {
        format = "format": u32,
        space = "colorSpace": u32,
    }
    ChainInfo = "VkSwapchainCreateInfoKHR" (1_000_001_000 = "VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR") {
        flags = "flags": u32,
        surface = "surface": Id,
        images = "minImageCount": u32,
        format = "imageFormat": u32,
        space = "imageColorSpace": u32,
        extent = "imageExtent": [u32; 2],
        layers = "imageArrayLayers": u32,
        usage = "imageUsage": u32,
        sharing = "imageSharingMode": u32,
        families = "queueFamilyIndexCount": u32,
        family_list = "pQueueFamilyIndices": *const u32,
        turn = "preTransform": u32,
        alpha = "compositeAlpha": u32,
        mode = "presentMode": u32,
        clipped = "clipped": u32,
        before = "oldSwapchain": Id,
    }
    ChangedArea = "VkRectLayerKHR" {
        at = "offset": [i32; 2],
        extent = "extent": [u32; 2],
        layer = "layer": u32,
    }
    ChangedAreas = "VkPresentRegionKHR" {
        count = "rectangleCount": u32,
        list = "pRectangles": *const ChangedArea,
    }
    ChangesInfo = "VkPresentRegionsKHR" (1_000_084_000 = "VK_STRUCTURE_TYPE_PRESENT_REGIONS_KHR") {
        chains = "swapchainCount": u32,
        chain_list = "pRegions": *const ChangedAreas,
    }
    PresentInfo = "VkPresentInfoKHR" (1_000_001_001 = "VK_STRUCTURE_TYPE_PRESENT_INFO_KHR") {
        waits = "waitSemaphoreCount": u32,
        wait_list = "pWaitSemaphores": *const Id,
        chains = "swapchainCount": u32,
        chain_list = "pSwapchains": *const Id,
        image_list = "pImageIndices": *const u32,
        outcomes = "pResults": *mut Outcome,
    }
    SubmitInfo = "VkSubmitInfo" (4 = "VK_STRUCTURE_TYPE_SUBMIT_INFO") {
        waits = "waitSemaphoreCount": u32,
        wait_list = "pWaitSemaphores": *const Id,
        wait_stages = "pWaitDstStageMask": *const u32,
        commands = "commandBufferCount": u32,
        command_list = "pCommandBuffers": *const Handle,
        signals = "signalSemaphoreCount": u32,
        signal_list = "pSignalSemaphores": *const Id,
    }
}

/// `VkPhysicalDeviceFeatures`: whether the device can, or is to, do each of its 55 features.
pub type Features = [u32; 55];

macro_rules! constants {
    ($($name:ident = $vulkan:literal: $type:ty = $value:expr;)*) => {
        $(#[doc = concat!("`", $vulkan, "`")] pub const $name: $type = $value;)*
        #[cfg(test)]
        #[allow(dead_code, reason = "for the test that takes this file as a module of its own")]
        pub const CONSTANTS: &[(&str, u64)] = &[$(($vulkan, $name as u64)),*];
    };
}

constants! {
    GRAPHICS = "VK_QUEUE_GRAPHICS_BIT": u32 = 1;
    SOFTWARE = "VK_PHYSICAL_DEVICE_TYPE_CPU": u32 = 4;
    INCOMPLETE = "VK_INCOMPLETE": Outcome = 5;
    NOT_READY = "VK_NOT_READY": Outcome = 1;
    TIMEOUT = "VK_TIMEOUT": Outcome = 2;
    SUBOPTIMAL = "VK_SUBOPTIMAL_KHR": Outcome = 1_000_001_003;
    BGRA = "VK_FORMAT_B8G8R8A8_SRGB": u32 = 50;
    PLANE = "VK_IMAGE_TYPE_2D": u32 = 1;
    PLANE_VIEW = "VK_IMAGE_VIEW_TYPE_2D": u32 = 1;
    COLOUR = "VK_IMAGE_ASPECT_COLOR_BIT": u32 = 1;
    USED_AS_TARGET = "VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT": u32 = 0x10;
    USED_FOR_COPIES = "VK_IMAGE_USAGE_TRANSFER_SRC_BIT": u32 = 1;
    USED_BY_SHADERS = "VK_BUFFER_USAGE_STORAGE_BUFFER_BIT": u32 = 0x20;
    USED_TO_COPY_TO = "VK_BUFFER_USAGE_TRANSFER_DST_BIT": u32 = 2;
    LOCAL = "VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT": u32 = 1;
    VISIBLE = "VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT": u32 = 2;
    COHERENT = "VK_MEMORY_PROPERTY_HOST_COHERENT_BIT": u32 = 4;
    CACHED = "VK_MEMORY_PROPERTY_HOST_CACHED_BIT": u32 = 8;
    WHOLE_SIZE = "VK_WHOLE_SIZE": u64 = u64::MAX;
    BUFFERS = "VK_DESCRIPTOR_TYPE_STORAGE_BUFFER": u32 = 7;
    PUSHED = "VK_DESCRIPTOR_SET_LAYOUT_CREATE_PUSH_DESCRIPTOR_BIT": u32 = 1;
    VERTEX = "VK_SHADER_STAGE_VERTEX_BIT": u32 = 1;
    FRAGMENT = "VK_SHADER_STAGE_FRAGMENT_BIT": u32 = 0x10;
    STRIP = "VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP": u32 = 4;
    ONE = "VK_BLEND_FACTOR_ONE": u32 = 1;
    REST = "VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA": u32 = 7;
    REST_OF_SECOND = "VK_BLEND_FACTOR_ONE_MINUS_SRC1_COLOR": u32 = 16;
    REST_OF_SECOND_ALPHA = "VK_BLEND_FACTOR_ONE_MINUS_SRC1_ALPHA": u32 = 18;
    DYNAMIC_VIEWPORT = "VK_DYNAMIC_STATE_VIEWPORT": u32 = 0;
    DYNAMIC_SCISSOR = "VK_DYNAMIC_STATE_SCISSOR": u32 = 1;
    RESET_ONE_BY_ONE = "VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT": u32 = 2;
    ONCE = "VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT": u32 = 1;
    ANY_LAYOUT = "VK_IMAGE_LAYOUT_UNDEFINED": u32 = 0;
    TARGET_LAYOUT = "VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL": u32 = 2;
    COPY_LAYOUT = "VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL": u32 = 6;
    LOAD = "VK_ATTACHMENT_LOAD_OP_LOAD": u32 = 0;
    CLEAR = "VK_ATTACHMENT_LOAD_OP_CLEAR": u32 = 1;
    STORE = "VK_ATTACHMENT_STORE_OP_STORE": u32 = 0;
    STAGE_TARGET = "VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT": u32 = 0x400;
    STAGE_COPY = "VK_PIPELINE_STAGE_TRANSFER_BIT": u32 = 0x1000;
    STAGE_HOST = "VK_PIPELINE_STAGE_HOST_BIT": u32 = 0x4000;
    READS_TARGET = "VK_ACCESS_COLOR_ATTACHMENT_READ_BIT": u32 = 0x80;
    WRITES_TARGET = "VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT": u32 = 0x100;
    READS_COPY = "VK_ACCESS_TRANSFER_READ_BIT": u32 = 0x800;
    WRITES_COPY = "VK_ACCESS_TRANSFER_WRITE_BIT": u32 = 0x1000;
    READS_AS_HOST = "VK_ACCESS_HOST_READ_BIT": u32 = 0x2000;
    SAME_FAMILY = "VK_QUEUE_FAMILY_IGNORED": u32 = u32::MAX;
    SHOWN_LAYOUT = "VK_IMAGE_LAYOUT_PRESENT_SRC_KHR": u32 = 1_000_001_002;
    STAGE_END = "VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT": u32 = 0x2000;
    LAST_ONE_WINS = "VK_PRESENT_MODE_MAILBOX_KHR": u32 = 1;
    ONE_AFTER_ANOTHER = "VK_PRESENT_MODE_FIFO_KHR": u32 = 2;
    OPAQUE = "VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR": u32 = 1;
    BY_THE_WINDOW = "VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR": u32 = 8;
    SRGB = "VK_COLOR_SPACE_SRGB_NONLINEAR_KHR": u32 = 0;
    VERSION = "VK_API_VERSION_1_3": u32 = 1 << 22 | 3 << 12;
}

/// `VK_ERROR_OUT_OF_DATE_KHR`: the window has another size than the images.
pub const OUT_OF_DATE: Outcome = -1_000_001_004;
/// `VK_ERROR_SURFACE_LOST_KHR`: there is no such window any more.
pub const SURFACE_LOST: Outcome = -1_000_000_000;

/// The feature by which a program has two outputs for the blending, `dualSrcBlend`: its place among the [`Features`].
pub const TWO_OUTPUTS: usize = 7;
/// The extension by which a list of commands holds what the programs read, no set of descriptors beside it.
pub const PUSH_DESCRIPTOR: &CStr = c"VK_KHR_push_descriptor";
/// A device's by which it draws on windows.
pub const SWAPCHAIN: &CStr = c"VK_KHR_swapchain";
/// A device's by which whoever shows a window is told what has changed.
pub const INCREMENTAL_PRESENT: &CStr = c"VK_KHR_incremental_present";
/// An instance's for windows at all.
pub const SURFACE: &CStr = c"VK_KHR_surface";
/// The one for those of X11.
pub const XCB_SURFACE: &CStr = c"VK_KHR_xcb_surface";
/// The one for those of Wayland's.
pub const WAYLAND_SURFACE: &CStr = c"VK_KHR_wayland_surface";

/// `vkGetInstanceProcAddr`.
pub type GetFunction = unsafe extern "system" fn(Handle, *const c_char) -> Option<unsafe extern "system" fn()>;
/// `vkCreateInstance`.
pub type CreateInstance = unsafe extern "system" fn(*const InstanceInfo, *const c_void, *mut Handle) -> Outcome;
/// `vkEnumerateInstanceExtensionProperties`.
pub type InstanceExtensions = unsafe extern "system" fn(*const c_char, *mut u32, *mut Extension) -> Outcome;
/// What makes one of a device's objects after a description.
pub type Create<T> = unsafe extern "system" fn(Handle, *const T, *const c_void, *mut Id) -> Outcome;
/// What takes one away.
pub type Destroy = unsafe extern "system" fn(Handle, Id, *const c_void);

/// Finds one function of an instance's or of its devices, if it is there.
///
/// # Safety
///
/// `get` is the `vkGetInstanceProcAddr` of the system's Vulkan, `instance` one of its instances, and `T` the type that
/// the function of this name has by Vulkan's specification.
pub unsafe fn find<T: Copy>(get: GetFunction, instance: Handle, name: &CStr) -> Option<T> {
    const { assert!(size_of::<T>() == size_of::<unsafe extern "system" fn()>()) };
    // SAFETY: the instance is one of this Vulkan's, as the caller says, and the name a string that ends.
    let found = unsafe { get(instance, name.as_ptr()) }?;
    // SAFETY: `T` is the type of a function, as the caller says, and has a pointer's size.
    Some(unsafe { std::mem::transmute_copy(&found) })
}

macro_rules! functions {
    ($(#[$note:meta])* $all:ident $($name:ident = $vulkan:literal: $type:ty;)*) => {
        $(#[$note])*
        #[derive(Clone, Copy, Debug)]
        pub struct $all {
            $(#[doc = concat!("`", stringify!($vulkan), "`")] pub $name: $type),*
        }

        impl $all {
            /// Finds every one of them, or the name of one that is not there.
            ///
            /// # Safety
            ///
            /// `get` is the `vkGetInstanceProcAddr` of the system's Vulkan, and `instance` one of its instances.
            pub unsafe fn find(get: GetFunction, instance: Handle) -> Result<Self, &'static str> {
                Ok(Self {
                    $(
                        // SAFETY: the instance is as the caller says, and the function of this name has this type by
                        // Vulkan's specification.
                        $name: unsafe { find(get, instance, $vulkan) }.ok_or($vulkan.to_str().unwrap_or(""))?,
                    )*
                })
            }
        }
    };
}

functions! {
    /// The functions of an instance's and of its devices for drawing off the screen.
    Functions
    destroy_instance = c"vkDestroyInstance": unsafe extern "system" fn(Handle, *const c_void);
    enumerate_devices = c"vkEnumeratePhysicalDevices": unsafe extern "system" fn(Handle, *mut u32, *mut Handle) -> Outcome;
    device_properties = c"vkGetPhysicalDeviceProperties": unsafe extern "system" fn(Handle, *mut Properties);
    device_features = c"vkGetPhysicalDeviceFeatures": unsafe extern "system" fn(Handle, *mut Features);
    device_queues = c"vkGetPhysicalDeviceQueueFamilyProperties": unsafe extern "system" fn(Handle, *mut u32, *mut QueueFamily);
    device_memory = c"vkGetPhysicalDeviceMemoryProperties": unsafe extern "system" fn(Handle, *mut MemoryProperties);
    device_extensions = c"vkEnumerateDeviceExtensionProperties":
        unsafe extern "system" fn(Handle, *const c_char, *mut u32, *mut Extension) -> Outcome;
    create_device = c"vkCreateDevice": unsafe extern "system" fn(Handle, *const DeviceInfo, *const c_void, *mut Handle) -> Outcome;
    destroy_device = c"vkDestroyDevice": unsafe extern "system" fn(Handle, *const c_void);
    get_queue = c"vkGetDeviceQueue": unsafe extern "system" fn(Handle, u32, u32, *mut Handle);
    create_buffer = c"vkCreateBuffer": Create<BufferInfo>;
    destroy_buffer = c"vkDestroyBuffer": Destroy;
    buffer_needs = c"vkGetBufferMemoryRequirements": unsafe extern "system" fn(Handle, Id, *mut Requirements);
    allocate_memory = c"vkAllocateMemory": Create<MemoryInfo>;
    free_memory = c"vkFreeMemory": Destroy;
    bind_buffer = c"vkBindBufferMemory": unsafe extern "system" fn(Handle, Id, Id, u64) -> Outcome;
    map_memory = c"vkMapMemory": unsafe extern "system" fn(Handle, Id, u64, u64, u32, *mut *mut c_void) -> Outcome;
    create_image = c"vkCreateImage": Create<ImageInfo>;
    destroy_image = c"vkDestroyImage": Destroy;
    image_needs = c"vkGetImageMemoryRequirements": unsafe extern "system" fn(Handle, Id, *mut Requirements);
    bind_image = c"vkBindImageMemory": unsafe extern "system" fn(Handle, Id, Id, u64) -> Outcome;
    create_view = c"vkCreateImageView": Create<ViewInfo>;
    destroy_view = c"vkDestroyImageView": Destroy;
    create_module = c"vkCreateShaderModule": Create<ModuleInfo>;
    destroy_module = c"vkDestroyShaderModule": Destroy;
    create_set_layout = c"vkCreateDescriptorSetLayout": Create<SetInfo>;
    destroy_set_layout = c"vkDestroyDescriptorSetLayout": Destroy;
    create_layout = c"vkCreatePipelineLayout": Create<LayoutInfo>;
    destroy_layout = c"vkDestroyPipelineLayout": Destroy;
    create_pipelines = c"vkCreateGraphicsPipelines":
        unsafe extern "system" fn(Handle, Id, u32, *const PipelineInfo, *const c_void, *mut Id) -> Outcome;
    destroy_pipeline = c"vkDestroyPipeline": Destroy;
    create_pool = c"vkCreateCommandPool": Create<PoolInfo>;
    destroy_pool = c"vkDestroyCommandPool": Destroy;
    allocate_commands = c"vkAllocateCommandBuffers": unsafe extern "system" fn(Handle, *const CommandsInfo, *mut Handle) -> Outcome;
    create_fence = c"vkCreateFence": Create<FenceInfo>;
    destroy_fence = c"vkDestroyFence": Destroy;
    wait_for_fences = c"vkWaitForFences": unsafe extern "system" fn(Handle, u32, *const Id, u32, u64) -> Outcome;
    reset_fences = c"vkResetFences": unsafe extern "system" fn(Handle, u32, *const Id) -> Outcome;
    begin_commands = c"vkBeginCommandBuffer": unsafe extern "system" fn(Handle, *const BeginInfo) -> Outcome;
    end_commands = c"vkEndCommandBuffer": unsafe extern "system" fn(Handle) -> Outcome;
    barrier = c"vkCmdPipelineBarrier": unsafe extern "system" fn(
        Handle, u32, u32, u32, u32, *const MemoryBarrier, u32, *const c_void, u32, *const ImageBarrier,
    );
    begin_rendering = c"vkCmdBeginRendering": unsafe extern "system" fn(Handle, *const RenderingInfo);
    end_rendering = c"vkCmdEndRendering": unsafe extern "system" fn(Handle);
    bind_pipeline = c"vkCmdBindPipeline": unsafe extern "system" fn(Handle, u32, Id);
    set_viewport = c"vkCmdSetViewport": unsafe extern "system" fn(Handle, u32, u32, *const Viewport);
    set_scissor = c"vkCmdSetScissor": unsafe extern "system" fn(Handle, u32, u32, *const Area);
    push_constants = c"vkCmdPushConstants": unsafe extern "system" fn(Handle, Id, u32, u32, u32, *const c_void);
    push_descriptors = c"vkCmdPushDescriptorSetKHR": unsafe extern "system" fn(Handle, u32, Id, u32, u32, *const Write);
    draw = c"vkCmdDraw": unsafe extern "system" fn(Handle, u32, u32, u32, u32);
    clear = c"vkCmdClearAttachments": unsafe extern "system" fn(Handle, u32, *const Clear, u32, *const ClearArea);
    copy_image = c"vkCmdCopyImageToBuffer": unsafe extern "system" fn(Handle, Id, u32, Id, u32, *const Copy_);
    submit = c"vkQueueSubmit": unsafe extern "system" fn(Handle, u32, *const SubmitInfo, Id) -> Outcome;
}

functions! {
    /// Those for windows, which are there where the instance and the device have the extensions for them.
    Windows
    destroy_surface = c"vkDestroySurfaceKHR": Destroy;
    is_shown = c"vkGetPhysicalDeviceSurfaceSupportKHR": unsafe extern "system" fn(Handle, u32, Id, *mut u32) -> Outcome;
    capabilities = c"vkGetPhysicalDeviceSurfaceCapabilitiesKHR": unsafe extern "system" fn(Handle, Id, *mut Capabilities) -> Outcome;
    formats = c"vkGetPhysicalDeviceSurfaceFormatsKHR":
        unsafe extern "system" fn(Handle, Id, *mut u32, *mut SurfaceFormat) -> Outcome;
    modes = c"vkGetPhysicalDeviceSurfacePresentModesKHR": unsafe extern "system" fn(Handle, Id, *mut u32, *mut u32) -> Outcome;
    create_chain = c"vkCreateSwapchainKHR": Create<ChainInfo>;
    destroy_chain = c"vkDestroySwapchainKHR": Destroy;
    images = c"vkGetSwapchainImagesKHR": unsafe extern "system" fn(Handle, Id, *mut u32, *mut Id) -> Outcome;
    acquire = c"vkAcquireNextImageKHR": unsafe extern "system" fn(Handle, Id, u64, Id, Id, *mut u32) -> Outcome;
    present = c"vkQueuePresentKHR": unsafe extern "system" fn(Handle, *const PresentInfo) -> Outcome;
    create_semaphore = c"vkCreateSemaphore": Create<SemaphoreInfo>;
    destroy_semaphore = c"vkDestroySemaphore": Destroy;
    wait_idle = c"vkDeviceWaitIdle": unsafe extern "system" fn(Handle) -> Outcome;
}
