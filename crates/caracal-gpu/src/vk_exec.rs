use core::ffi::{c_char, c_void, CStr};
use core::mem::zeroed;
use core::ptr;
use std::collections::BTreeMap;
use std::sync::Mutex;

use caracal_proto::{
    Cr3dBlitCmd, Cr3dClearCmd, Cr3dDispatchCmd, Cr3dDrawCmd, CR3D_DRAW_FLAG_BLEND_ALPHA,
    CR3D_DRAW_FLAG_CLEAR, CR3D_FILTER_LINEAR, CR3D_MAX_DISPATCH_DIM, CR3D_MAX_VERTICES,
    CR3D_TOPO_TRIANGLE_STRIP, GPU_STATUS_ERR_INVALID, GPU_STATUS_ERR_NOMEM,
    GPU_STATUS_ERR_UNSUPPORTED, SPIRV_MAGIC,
};

const VK_SUCCESS: i32 = 0;
const VK_NULL_HANDLE: u64 = 0;
const VK_FORMAT_R8G8B8A8_UNORM: u32 = 37;
const VK_FORMAT_R32G32B32_SFLOAT: u32 = 106;
const VK_FORMAT_R32G32B32A32_SFLOAT: u32 = 109;
const VK_FORMAT_R32G32_SFLOAT: u32 = 103;
const VK_MAX_DIM: u32 = 8192;
const VK_MAX_ENUM_DEVS: usize = 16;
const VK_MAX_QUEUES: usize = 16;
const MAX_CACHED_PIPELINES: usize = 32;
const MAX_CACHED_STAGE_BYTES: u64 = 16 * 1024 * 1024;

const VK_STYPE_APPLICATION_INFO: u32 = 0;
const VK_STYPE_INSTANCE_CREATE_INFO: u32 = 1;
const VK_STYPE_DEVICE_QUEUE_CREATE_INFO: u32 = 2;
const VK_STYPE_DEVICE_CREATE_INFO: u32 = 3;
const VK_STYPE_SUBMIT_INFO: u32 = 4;
const VK_STYPE_MEMORY_ALLOCATE_INFO: u32 = 5;
const VK_STYPE_FENCE_CREATE_INFO: u32 = 8;
const VK_STYPE_BUFFER_CREATE_INFO: u32 = 12;
const VK_STYPE_IMAGE_CREATE_INFO: u32 = 14;
const VK_STYPE_IMAGE_VIEW_CREATE_INFO: u32 = 15;
const VK_STYPE_SHADER_MODULE_CREATE_INFO: u32 = 16;
const VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO: u32 = 18;
const VK_STYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO: u32 = 19;
const VK_STYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO: u32 = 20;
const VK_STYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO: u32 = 22;
const VK_STYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO: u32 = 23;
const VK_STYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO: u32 = 24;
const VK_STYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO: u32 = 26;
const VK_STYPE_GRAPHICS_PIPELINE_CREATE_INFO: u32 = 28;
const VK_STYPE_COMPUTE_PIPELINE_CREATE_INFO: u32 = 29;
const VK_STYPE_PIPELINE_LAYOUT_CREATE_INFO: u32 = 30;
const VK_STYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO: u32 = 32;
const VK_STYPE_DESCRIPTOR_POOL_CREATE_INFO: u32 = 33;
const VK_STYPE_DESCRIPTOR_SET_ALLOCATE_INFO: u32 = 34;
const VK_STYPE_WRITE_DESCRIPTOR_SET: u32 = 35;
const VK_STYPE_FRAMEBUFFER_CREATE_INFO: u32 = 37;
const VK_STYPE_RENDER_PASS_CREATE_INFO: u32 = 38;
const VK_STYPE_COMMAND_POOL_CREATE_INFO: u32 = 39;
const VK_STYPE_COMMAND_BUFFER_ALLOCATE_INFO: u32 = 40;
const VK_STYPE_COMMAND_BUFFER_BEGIN_INFO: u32 = 42;
const VK_STYPE_RENDER_PASS_BEGIN_INFO: u32 = 43;
const VK_STYPE_MEMORY_BARRIER: u32 = 46;
const VK_STYPE_IMAGE_MEMORY_BARRIER: u32 = 45;

const VK_QUEUE_GRAPHICS_BIT: u32 = 1 << 0;
const VK_QUEUE_COMPUTE_BIT: u32 = 1 << 1;
const VK_CMD_POOL_RESET_BIT: u32 = 1 << 1;
const VK_CMD_BUF_ONE_TIME_SUBMIT: u32 = 1 << 0;
const VK_MEM_DEVICE_LOCAL: u32 = 1 << 0;
const VK_MEM_HOST_VISIBLE: u32 = 1 << 1;
const VK_MEM_HOST_COHERENT: u32 = 1 << 2;
const VK_SHARING_EXCLUSIVE: u32 = 0;
const VK_IMAGE_TYPE_2D: u32 = 1;
const VK_IMAGE_VIEW_TYPE_2D: u32 = 1;
const VK_IMAGE_TILING_OPTIMAL: u32 = 0;
const VK_IMAGE_ASPECT_COLOR: u32 = 1;
const VK_IMAGE_LAYOUT_UNDEFINED: u32 = 0;
const VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL: u32 = 2;
const VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL: u32 = 6;
const VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL: u32 = 7;

const VK_BUFFER_USAGE_TRANSFER_SRC: u32 = 1 << 0;
const VK_BUFFER_USAGE_TRANSFER_DST: u32 = 1 << 1;
const VK_BUFFER_USAGE_STORAGE_BUFFER: u32 = 1 << 5;
const VK_BUFFER_USAGE_VERTEX_BUFFER: u32 = 1 << 7;

const VK_IMAGE_USAGE_TRANSFER_SRC: u32 = 1 << 0;
const VK_IMAGE_USAGE_TRANSFER_DST: u32 = 1 << 1;
const VK_IMAGE_USAGE_COLOR_ATTACHMENT: u32 = 1 << 4;

const VK_STAGE_VERTEX: u32 = 1 << 0;
const VK_STAGE_FRAGMENT: u32 = 1 << 4;
const VK_STAGE_COMPUTE: u32 = 1 << 5;
const VK_PIPE_STAGE_COLOR_ATT_OUT: u32 = 1 << 10;
const VK_PIPE_STAGE_COMPUTE_SHADER: u32 = 1 << 11;
const VK_PIPE_STAGE_TRANSFER: u32 = 1 << 12;
const VK_PIPE_STAGE_HOST: u32 = 1 << 14;
const VK_PIPE_STAGE_TOP: u32 = 1 << 0;

const VK_ACCESS_SHADER_WRITE: u32 = 1 << 6;
const VK_ACCESS_COLOR_ATT_READ: u32 = 1 << 7;
const VK_ACCESS_COLOR_ATT_WRITE: u32 = 1 << 8;
const VK_ACCESS_TRANSFER_READ: u32 = 1 << 11;
const VK_ACCESS_TRANSFER_WRITE: u32 = 1 << 12;
const VK_ACCESS_HOST_READ: u32 = 1 << 13;

const VK_TOPO_TRI_LIST: u32 = 3;
const VK_TOPO_TRI_STRIP: u32 = 4;
const VK_DESC_TYPE_STORAGE_BUFFER: u32 = 7;
const VK_LOAD_OP_LOAD: u32 = 0;
const VK_LOAD_OP_CLEAR: u32 = 1;
const VK_STORE_OP_STORE: u32 = 0;
const VK_STORE_OP_DONT_CARE: u32 = 1;
const VK_BLEND_FACTOR_SRC_ALPHA: u32 = 6;
const VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA: u32 = 7;
const VK_BLEND_FACTOR_ONE: u32 = 1;
const VK_COLOR_WRITE_ALL: u32 = 0x0f;
const VK_QUEUE_FAMILY_IGNORED: u32 = u32::MAX;
const VK_SUBPASS_EXTERNAL: u32 = u32::MAX;
const VK_FILTER_NEAREST: u32 = 0;
const VK_FILTER_LINEAR: u32 = 1;
const VK_API_1_0: u32 = 1 << 22;

type VkInstance = *mut c_void;
type VkPhysicalDevice = *mut c_void;
type VkDevice = *mut c_void;
type VkQueue = *mut c_void;
type VkCommandBuffer = *mut c_void;
type VkDeviceMemory = u64;
type VkBuffer = u64;
type VkImage = u64;
type VkImageView = u64;
type VkShaderModule = u64;
type VkRenderPass = u64;
type VkFramebuffer = u64;
type VkPipelineLayout = u64;
type VkPipeline = u64;
type VkDescriptorSetLayout = u64;
type VkDescriptorPool = u64;
type VkDescriptorSet = u64;
type VkCommandPool = u64;
type VkFence = u64;

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkExtent2D {
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkExtent3D {
    width: u32,
    height: u32,
    depth: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkOffset2D {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkOffset3D {
    x: i32,
    y: i32,
    z: i32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkRect2D {
    offset: VkOffset2D,
    extent: VkExtent2D,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkViewport {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    min_depth: f32,
    max_depth: f32,
}

#[repr(C)]
struct VkApplicationInfo {
    s_type: u32,
    p_next: *const c_void,
    p_application_name: *const c_char,
    application_version: u32,
    p_engine_name: *const c_char,
    engine_version: u32,
    api_version: u32,
}

#[repr(C)]
struct VkInstanceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    p_application_info: *const VkApplicationInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
}

#[repr(C)]
struct VkPhysicalDevicePropsBuf {
    api_version: u32,
    driver_version: u32,
    vendor_id: u32,
    device_id: u32,
    device_type: u32,
    device_name: [u8; 256],
    tail: [u8; 1024],
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkQueueFamilyProperties {
    queue_flags: u32,
    queue_count: u32,
    timestamp_valid_bits: u32,
    min_image_transfer_granularity: VkExtent3D,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkMemoryType {
    property_flags: u32,
    heap_index: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkMemoryHeap {
    size: u64,
    flags: u32,
    _pad: u32,
}

#[repr(C)]
struct VkMemoryProperties {
    memory_type_count: u32,
    memory_types: [VkMemoryType; 32],
    memory_heap_count: u32,
    memory_heaps: [VkMemoryHeap; 16],
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkMemoryRequirements {
    size: u64,
    alignment: u64,
    memory_type_bits: u32,
}

#[repr(C)]
struct VkDeviceQueueCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_family_index: u32,
    queue_count: u32,
    p_queue_priorities: *const f32,
}

#[repr(C)]
struct VkDeviceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_create_info_count: u32,
    p_queue_create_infos: *const VkDeviceQueueCreateInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
    p_enabled_features: *const c_void,
}

#[repr(C)]
struct VkCommandPoolCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_family_index: u32,
}

#[repr(C)]
struct VkCommandBufferAllocateInfo {
    s_type: u32,
    p_next: *const c_void,
    command_pool: VkCommandPool,
    level: u32,
    command_buffer_count: u32,
}

#[repr(C)]
struct VkCommandBufferBeginInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    p_inheritance_info: *const c_void,
}

#[repr(C)]
struct VkFenceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
}

#[repr(C)]
struct VkSubmitInfo {
    s_type: u32,
    p_next: *const c_void,
    wait_semaphore_count: u32,
    p_wait_semaphores: *const u64,
    p_wait_dst_stage_mask: *const u32,
    command_buffer_count: u32,
    p_command_buffers: *const VkCommandBuffer,
    signal_semaphore_count: u32,
    p_signal_semaphores: *const u64,
}

#[repr(C)]
struct VkMemoryAllocateInfo {
    s_type: u32,
    p_next: *const c_void,
    allocation_size: u64,
    memory_type_index: u32,
}

#[repr(C)]
struct VkBufferCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    size: u64,
    usage: u32,
    sharing_mode: u32,
    queue_family_index_count: u32,
    p_queue_family_indices: *const u32,
}

#[repr(C)]
struct VkImageCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    image_type: u32,
    format: u32,
    extent: VkExtent3D,
    mip_levels: u32,
    array_layers: u32,
    samples: u32,
    tiling: u32,
    usage: u32,
    sharing_mode: u32,
    queue_family_index_count: u32,
    p_queue_family_indices: *const u32,
    initial_layout: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkImageSubresourceRange {
    aspect_mask: u32,
    base_mip_level: u32,
    level_count: u32,
    base_array_layer: u32,
    layer_count: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct VkImageSubresourceLayers {
    aspect_mask: u32,
    mip_level: u32,
    base_array_layer: u32,
    layer_count: u32,
}

#[repr(C)]
struct VkImageViewCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    image: VkImage,
    view_type: u32,
    format: u32,
    components: [u32; 4],
    subresource_range: VkImageSubresourceRange,
}

#[repr(C)]
struct VkShaderModuleCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    code_size: usize,
    p_code: *const u32,
}

#[repr(C)]
struct VkAttachmentDescription {
    flags: u32,
    format: u32,
    samples: u32,
    load_op: u32,
    store_op: u32,
    stencil_load_op: u32,
    stencil_store_op: u32,
    initial_layout: u32,
    final_layout: u32,
}

#[repr(C)]
struct VkAttachmentReference {
    attachment: u32,
    layout: u32,
}

#[repr(C)]
struct VkSubpassDescription {
    flags: u32,
    pipeline_bind_point: u32,
    input_attachment_count: u32,
    p_input_attachments: *const VkAttachmentReference,
    color_attachment_count: u32,
    p_color_attachments: *const VkAttachmentReference,
    p_resolve_attachments: *const VkAttachmentReference,
    p_depth_stencil_attachment: *const VkAttachmentReference,
    preserve_attachment_count: u32,
    p_preserve_attachments: *const u32,
}

#[repr(C)]
struct VkSubpassDependency {
    src_subpass: u32,
    dst_subpass: u32,
    src_stage_mask: u32,
    dst_stage_mask: u32,
    src_access_mask: u32,
    dst_access_mask: u32,
    dependency_flags: u32,
}

#[repr(C)]
struct VkRenderPassCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    attachment_count: u32,
    p_attachments: *const VkAttachmentDescription,
    subpass_count: u32,
    p_subpasses: *const VkSubpassDescription,
    dependency_count: u32,
    p_dependencies: *const VkSubpassDependency,
}

#[repr(C)]
struct VkFramebufferCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    render_pass: VkRenderPass,
    attachment_count: u32,
    p_attachments: *const VkImageView,
    width: u32,
    height: u32,
    layers: u32,
}

#[repr(C)]
struct VkPushConstantRange {
    stage_flags: u32,
    offset: u32,
    size: u32,
}

#[repr(C)]
struct VkPipelineLayoutCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    set_layout_count: u32,
    p_set_layouts: *const VkDescriptorSetLayout,
    push_constant_range_count: u32,
    p_push_constant_ranges: *const VkPushConstantRange,
}

#[repr(C)]
struct VkPipelineShaderStageCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    stage: u32,
    module: VkShaderModule,
    p_name: *const c_char,
    p_specialization_info: *const c_void,
}

#[repr(C)]
struct VkVertexInputBindingDescription {
    binding: u32,
    stride: u32,
    input_rate: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct VkVertexInputAttributeDescription {
    location: u32,
    binding: u32,
    format: u32,
    offset: u32,
}

#[repr(C)]
struct VkPipelineVertexInputStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    vertex_binding_description_count: u32,
    p_vertex_binding_descriptions: *const VkVertexInputBindingDescription,
    vertex_attribute_description_count: u32,
    p_vertex_attribute_descriptions: *const VkVertexInputAttributeDescription,
}

#[repr(C)]
struct VkPipelineInputAssemblyStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    topology: u32,
    primitive_restart_enable: u32,
}

#[repr(C)]
struct VkPipelineViewportStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    viewport_count: u32,
    p_viewports: *const VkViewport,
    scissor_count: u32,
    p_scissors: *const VkRect2D,
}

#[repr(C)]
struct VkPipelineRasterizationStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    depth_clamp_enable: u32,
    rasterizer_discard_enable: u32,
    polygon_mode: u32,
    cull_mode: u32,
    front_face: u32,
    depth_bias_enable: u32,
    depth_bias_constant_factor: f32,
    depth_bias_clamp: f32,
    depth_bias_slope_factor: f32,
    line_width: f32,
}

#[repr(C)]
struct VkPipelineMultisampleStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    rasterization_samples: u32,
    sample_shading_enable: u32,
    min_sample_shading: f32,
    p_sample_mask: *const u32,
    alpha_to_coverage_enable: u32,
    alpha_to_one_enable: u32,
}

#[repr(C)]
struct VkPipelineColorBlendAttachmentState {
    blend_enable: u32,
    src_color_blend_factor: u32,
    dst_color_blend_factor: u32,
    color_blend_op: u32,
    src_alpha_blend_factor: u32,
    dst_alpha_blend_factor: u32,
    alpha_blend_op: u32,
    color_write_mask: u32,
}

#[repr(C)]
struct VkPipelineColorBlendStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    logic_op_enable: u32,
    logic_op: u32,
    attachment_count: u32,
    p_attachments: *const VkPipelineColorBlendAttachmentState,
    blend_constants: [f32; 4],
}

#[repr(C)]
struct VkGraphicsPipelineCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    stage_count: u32,
    p_stages: *const VkPipelineShaderStageCreateInfo,
    p_vertex_input_state: *const VkPipelineVertexInputStateCreateInfo,
    p_input_assembly_state: *const VkPipelineInputAssemblyStateCreateInfo,
    p_tessellation_state: *const c_void,
    p_viewport_state: *const VkPipelineViewportStateCreateInfo,
    p_rasterization_state: *const VkPipelineRasterizationStateCreateInfo,
    p_multisample_state: *const VkPipelineMultisampleStateCreateInfo,
    p_depth_stencil_state: *const c_void,
    p_color_blend_state: *const VkPipelineColorBlendStateCreateInfo,
    p_dynamic_state: *const c_void,
    layout: VkPipelineLayout,
    render_pass: VkRenderPass,
    subpass: u32,
    base_pipeline_handle: VkPipeline,
    base_pipeline_index: i32,
}

#[repr(C)]
struct VkComputePipelineCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    stage: VkPipelineShaderStageCreateInfo,
    layout: VkPipelineLayout,
    base_pipeline_handle: VkPipeline,
    base_pipeline_index: i32,
}

#[repr(C)]
struct VkDescriptorSetLayoutBinding {
    binding: u32,
    descriptor_type: u32,
    descriptor_count: u32,
    stage_flags: u32,
    p_immutable_samplers: *const u64,
}

#[repr(C)]
struct VkDescriptorSetLayoutCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    binding_count: u32,
    p_bindings: *const VkDescriptorSetLayoutBinding,
}

#[repr(C)]
struct VkDescriptorPoolSize {
    desc_type: u32,
    descriptor_count: u32,
}

#[repr(C)]
struct VkDescriptorPoolCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    max_sets: u32,
    pool_size_count: u32,
    p_pool_sizes: *const VkDescriptorPoolSize,
}

#[repr(C)]
struct VkDescriptorSetAllocateInfo {
    s_type: u32,
    p_next: *const c_void,
    descriptor_pool: VkDescriptorPool,
    descriptor_set_count: u32,
    p_set_layouts: *const VkDescriptorSetLayout,
}

#[repr(C)]
struct VkDescriptorBufferInfo {
    buffer: VkBuffer,
    offset: u64,
    range: u64,
}

#[repr(C)]
struct VkWriteDescriptorSet {
    s_type: u32,
    p_next: *const c_void,
    dst_set: VkDescriptorSet,
    dst_binding: u32,
    dst_array_element: u32,
    descriptor_count: u32,
    descriptor_type: u32,
    p_image_info: *const c_void,
    p_buffer_info: *const VkDescriptorBufferInfo,
    p_texel_buffer_view: *const u64,
}

#[repr(C)]
struct VkMemoryBarrier {
    s_type: u32,
    p_next: *const c_void,
    src_access_mask: u32,
    dst_access_mask: u32,
}

#[repr(C)]
struct VkImageMemoryBarrier {
    s_type: u32,
    p_next: *const c_void,
    src_access_mask: u32,
    dst_access_mask: u32,
    old_layout: u32,
    new_layout: u32,
    src_queue_family_index: u32,
    dst_queue_family_index: u32,
    image: VkImage,
    subresource_range: VkImageSubresourceRange,
}

#[repr(C)]
struct VkBufferImageCopy {
    buffer_offset: u64,
    buffer_row_length: u32,
    buffer_image_height: u32,
    image_subresource: VkImageSubresourceLayers,
    image_offset: VkOffset3D,
    image_extent: VkExtent3D,
}

#[repr(C)]
struct VkImageBlit {
    src_subresource: VkImageSubresourceLayers,
    src_offsets: [VkOffset3D; 2],
    dst_subresource: VkImageSubresourceLayers,
    dst_offsets: [VkOffset3D; 2],
}

#[repr(C)]
#[derive(Copy, Clone)]
struct VkClearColorValue {
    float32: [f32; 4],
}

#[repr(C)]
struct VkClearAttachment {
    aspect_mask: u32,
    color_attachment: u32,
    clear_value: VkClearColorValue,
}

#[repr(C)]
struct VkClearRect {
    rect: VkRect2D,
    base_array_layer: u32,
    layer_count: u32,
}

#[repr(C)]
struct VkRenderPassBeginInfo {
    s_type: u32,
    p_next: *const c_void,
    render_pass: VkRenderPass,
    framebuffer: VkFramebuffer,
    render_area: VkRect2D,
    clear_value_count: u32,
    p_clear_values: *const VkClearColorValue,
}

type PfnCreateInstance =
    unsafe extern "C" fn(*const VkInstanceCreateInfo, *const c_void, *mut VkInstance) -> i32;
type PfnDestroyInstance = unsafe extern "C" fn(VkInstance, *const c_void);
type PfnEnumPhysDevs = unsafe extern "C" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> i32;
type PfnGetPhysProps = unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDevicePropsBuf);
type PfnGetQueueProps =
    unsafe extern "C" fn(VkPhysicalDevice, *mut u32, *mut VkQueueFamilyProperties);
type PfnGetMemProps = unsafe extern "C" fn(VkPhysicalDevice, *mut VkMemoryProperties);
type PfnCreateDevice = unsafe extern "C" fn(
    VkPhysicalDevice,
    *const VkDeviceCreateInfo,
    *const c_void,
    *mut VkDevice,
) -> i32;
type PfnGetDeviceProcAddr = unsafe extern "C" fn(VkDevice, *const c_char) -> *const c_void;

type PfnDestroyDevice = unsafe extern "C" fn(VkDevice, *const c_void);
type PfnGetDeviceQueue = unsafe extern "C" fn(VkDevice, u32, u32, *mut VkQueue);
type PfnDeviceWaitIdle = unsafe extern "C" fn(VkDevice) -> i32;
type PfnCreateCmdPool = unsafe extern "C" fn(
    VkDevice,
    *const VkCommandPoolCreateInfo,
    *const c_void,
    *mut VkCommandPool,
) -> i32;
type PfnDestroyCmdPool = unsafe extern "C" fn(VkDevice, VkCommandPool, *const c_void);
type PfnResetCmdPool = unsafe extern "C" fn(VkDevice, VkCommandPool, u32) -> i32;
type PfnAllocCmdBufs =
    unsafe extern "C" fn(VkDevice, *const VkCommandBufferAllocateInfo, *mut VkCommandBuffer) -> i32;
type PfnBeginCmdBuf = unsafe extern "C" fn(VkCommandBuffer, *const VkCommandBufferBeginInfo) -> i32;
type PfnEndCmdBuf = unsafe extern "C" fn(VkCommandBuffer) -> i32;
type PfnQueueSubmit = unsafe extern "C" fn(VkQueue, u32, *const VkSubmitInfo, VkFence) -> i32;
type PfnCreateFence =
    unsafe extern "C" fn(VkDevice, *const VkFenceCreateInfo, *const c_void, *mut VkFence) -> i32;
type PfnDestroyFence = unsafe extern "C" fn(VkDevice, VkFence, *const c_void);
type PfnWaitForFences = unsafe extern "C" fn(VkDevice, u32, *const VkFence, u32, u64) -> i32;
type PfnResetFences = unsafe extern "C" fn(VkDevice, u32, *const VkFence) -> i32;
type PfnCreateBuffer =
    unsafe extern "C" fn(VkDevice, *const VkBufferCreateInfo, *const c_void, *mut VkBuffer) -> i32;
type PfnDestroyBuffer = unsafe extern "C" fn(VkDevice, VkBuffer, *const c_void);
type PfnGetBufMemReq = unsafe extern "C" fn(VkDevice, VkBuffer, *mut VkMemoryRequirements);
type PfnCreateImage =
    unsafe extern "C" fn(VkDevice, *const VkImageCreateInfo, *const c_void, *mut VkImage) -> i32;
type PfnDestroyImage = unsafe extern "C" fn(VkDevice, VkImage, *const c_void);
type PfnGetImgMemReq = unsafe extern "C" fn(VkDevice, VkImage, *mut VkMemoryRequirements);
type PfnCreateImageView = unsafe extern "C" fn(
    VkDevice,
    *const VkImageViewCreateInfo,
    *const c_void,
    *mut VkImageView,
) -> i32;
type PfnDestroyImageView = unsafe extern "C" fn(VkDevice, VkImageView, *const c_void);
type PfnAllocMem = unsafe extern "C" fn(
    VkDevice,
    *const VkMemoryAllocateInfo,
    *const c_void,
    *mut VkDeviceMemory,
) -> i32;
type PfnFreeMem = unsafe extern "C" fn(VkDevice, VkDeviceMemory, *const c_void);
type PfnBindBufMem = unsafe extern "C" fn(VkDevice, VkBuffer, VkDeviceMemory, u64) -> i32;
type PfnBindImgMem = unsafe extern "C" fn(VkDevice, VkImage, VkDeviceMemory, u64) -> i32;
type PfnMapMem =
    unsafe extern "C" fn(VkDevice, VkDeviceMemory, u64, u64, u32, *mut *mut c_void) -> i32;
type PfnUnmapMem = unsafe extern "C" fn(VkDevice, VkDeviceMemory);
type PfnCreateShader = unsafe extern "C" fn(
    VkDevice,
    *const VkShaderModuleCreateInfo,
    *const c_void,
    *mut VkShaderModule,
) -> i32;
type PfnDestroyShader = unsafe extern "C" fn(VkDevice, VkShaderModule, *const c_void);
type PfnCreateRenderPass = unsafe extern "C" fn(
    VkDevice,
    *const VkRenderPassCreateInfo,
    *const c_void,
    *mut VkRenderPass,
) -> i32;
type PfnDestroyRenderPass = unsafe extern "C" fn(VkDevice, VkRenderPass, *const c_void);
type PfnCreateFramebuffer = unsafe extern "C" fn(
    VkDevice,
    *const VkFramebufferCreateInfo,
    *const c_void,
    *mut VkFramebuffer,
) -> i32;
type PfnDestroyFramebuffer = unsafe extern "C" fn(VkDevice, VkFramebuffer, *const c_void);
type PfnCreatePipeLayout = unsafe extern "C" fn(
    VkDevice,
    *const VkPipelineLayoutCreateInfo,
    *const c_void,
    *mut VkPipelineLayout,
) -> i32;
type PfnDestroyPipeLayout = unsafe extern "C" fn(VkDevice, VkPipelineLayout, *const c_void);
type PfnCreateGfxPipes = unsafe extern "C" fn(
    VkDevice,
    u64,
    u32,
    *const VkGraphicsPipelineCreateInfo,
    *const c_void,
    *mut VkPipeline,
) -> i32;
type PfnCreateCompPipes = unsafe extern "C" fn(
    VkDevice,
    u64,
    u32,
    *const VkComputePipelineCreateInfo,
    *const c_void,
    *mut VkPipeline,
) -> i32;
type PfnDestroyPipe = unsafe extern "C" fn(VkDevice, VkPipeline, *const c_void);
type PfnCreateDescLayout = unsafe extern "C" fn(
    VkDevice,
    *const VkDescriptorSetLayoutCreateInfo,
    *const c_void,
    *mut VkDescriptorSetLayout,
) -> i32;
type PfnDestroyDescLayout = unsafe extern "C" fn(VkDevice, VkDescriptorSetLayout, *const c_void);
type PfnCreateDescPool = unsafe extern "C" fn(
    VkDevice,
    *const VkDescriptorPoolCreateInfo,
    *const c_void,
    *mut VkDescriptorPool,
) -> i32;
type PfnDestroyDescPool = unsafe extern "C" fn(VkDevice, VkDescriptorPool, *const c_void);
type PfnAllocDescSets =
    unsafe extern "C" fn(VkDevice, *const VkDescriptorSetAllocateInfo, *mut VkDescriptorSet) -> i32;
type PfnUpdateDescSets =
    unsafe extern "C" fn(VkDevice, u32, *const VkWriteDescriptorSet, u32, *const c_void);
type PfnCmdPipeBarrier = unsafe extern "C" fn(
    VkCommandBuffer,
    u32,
    u32,
    u32,
    u32,
    *const VkMemoryBarrier,
    u32,
    *const c_void,
    u32,
    *const VkImageMemoryBarrier,
);
type PfnCmdClearColor = unsafe extern "C" fn(
    VkCommandBuffer,
    VkImage,
    u32,
    *const VkClearColorValue,
    u32,
    *const VkImageSubresourceRange,
);
type PfnCmdClearAttachments =
    unsafe extern "C" fn(VkCommandBuffer, u32, *const VkClearAttachment, u32, *const VkClearRect);
type PfnCmdBlitImage =
    unsafe extern "C" fn(VkCommandBuffer, VkImage, u32, VkImage, u32, u32, *const VkImageBlit, u32);
type PfnCmdCopyBufToImg =
    unsafe extern "C" fn(VkCommandBuffer, VkBuffer, VkImage, u32, u32, *const VkBufferImageCopy);
type PfnCmdCopyImgToBuf =
    unsafe extern "C" fn(VkCommandBuffer, VkImage, u32, VkBuffer, u32, *const VkBufferImageCopy);
type PfnCmdBeginRP = unsafe extern "C" fn(VkCommandBuffer, *const VkRenderPassBeginInfo, u32);
type PfnCmdEndRP = unsafe extern "C" fn(VkCommandBuffer);
type PfnCmdBindPipe = unsafe extern "C" fn(VkCommandBuffer, u32, VkPipeline);
type PfnCmdBindVB = unsafe extern "C" fn(VkCommandBuffer, u32, u32, *const VkBuffer, *const u64);
type PfnCmdBindDesc = unsafe extern "C" fn(
    VkCommandBuffer,
    u32,
    VkPipelineLayout,
    u32,
    u32,
    *const VkDescriptorSet,
    u32,
    *const u32,
);
type PfnCmdPushConst =
    unsafe extern "C" fn(VkCommandBuffer, VkPipelineLayout, u32, u32, u32, *const c_void);
type PfnCmdDraw = unsafe extern "C" fn(VkCommandBuffer, u32, u32, u32, u32);
type PfnCmdDispatch = unsafe extern "C" fn(VkCommandBuffer, u32, u32, u32);

struct VkFns {
    destroy_instance: PfnDestroyInstance,
    destroy_device: PfnDestroyDevice,
    device_wait_idle: PfnDeviceWaitIdle,
    destroy_cmd_pool: PfnDestroyCmdPool,
    reset_cmd_pool: PfnResetCmdPool,
    begin_cmd_buf: PfnBeginCmdBuf,
    end_cmd_buf: PfnEndCmdBuf,
    queue_submit: PfnQueueSubmit,
    destroy_fence: PfnDestroyFence,
    wait_for_fences: PfnWaitForFences,
    reset_fences: PfnResetFences,
    create_buffer: PfnCreateBuffer,
    destroy_buffer: PfnDestroyBuffer,
    get_buf_mem_req: PfnGetBufMemReq,
    create_image: PfnCreateImage,
    destroy_image: PfnDestroyImage,
    get_img_mem_req: PfnGetImgMemReq,
    create_image_view: PfnCreateImageView,
    destroy_image_view: PfnDestroyImageView,
    alloc_mem: PfnAllocMem,
    free_mem: PfnFreeMem,
    bind_buf_mem: PfnBindBufMem,
    bind_img_mem: PfnBindImgMem,
    map_mem: PfnMapMem,
    unmap_mem: PfnUnmapMem,
    create_shader: PfnCreateShader,
    destroy_shader: PfnDestroyShader,
    create_render_pass: PfnCreateRenderPass,
    destroy_render_pass: PfnDestroyRenderPass,
    create_framebuffer: PfnCreateFramebuffer,
    destroy_framebuffer: PfnDestroyFramebuffer,
    create_pipe_layout: PfnCreatePipeLayout,
    destroy_pipe_layout: PfnDestroyPipeLayout,
    create_gfx_pipes: PfnCreateGfxPipes,
    create_comp_pipes: PfnCreateCompPipes,
    destroy_pipe: PfnDestroyPipe,
    create_desc_layout: PfnCreateDescLayout,
    destroy_desc_layout: PfnDestroyDescLayout,
    create_desc_pool: PfnCreateDescPool,
    destroy_desc_pool: PfnDestroyDescPool,
    alloc_desc_sets: PfnAllocDescSets,
    update_desc_sets: PfnUpdateDescSets,
    cmd_pipe_barrier: PfnCmdPipeBarrier,
    cmd_clear_color: PfnCmdClearColor,
    cmd_clear_attachments: PfnCmdClearAttachments,
    cmd_blit_image: PfnCmdBlitImage,
    cmd_copy_buf_to_img: PfnCmdCopyBufToImg,
    cmd_copy_img_to_buf: PfnCmdCopyImgToBuf,
    cmd_begin_rp: PfnCmdBeginRP,
    cmd_end_rp: PfnCmdEndRP,
    cmd_bind_pipe: PfnCmdBindPipe,
    cmd_bind_vb: PfnCmdBindVB,
    cmd_bind_desc: PfnCmdBindDesc,
    cmd_push_const: PfnCmdPushConst,
    cmd_draw: PfnCmdDraw,
    cmd_dispatch: PfnCmdDispatch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct GfxPipeKey {
    vert_mod: u64,
    frag_mod: u64,
    width: u32,
    height: u32,
    has_vbo: bool,
    stride: u32,
    is_strip: bool,
    blend: bool,
    do_clear: bool,
}

struct VkCtx {
    lib: *mut c_void,
    instance: VkInstance,
    device: VkDevice,
    queue: VkQueue,
    cmd_pool: VkCommandPool,
    cmd_buf: VkCommandBuffer,
    fence: VkFence,
    mem_props: VkMemoryProperties,
    render_passes: [VkRenderPass; 2],
    gfx_pipe_layout: VkPipelineLayout,
    comp_ds_layout: VkDescriptorSetLayout,
    comp_pipe_layout: VkPipelineLayout,
    gfx_pipelines: BTreeMap<GfxPipeKey, VkPipeline>,
    comp_pipelines: BTreeMap<u64, VkPipeline>,
    stage_buf: Option<(VkBuffer, VkDeviceMemory, u64)>,
    fns: VkFns,
}

unsafe impl Send for VkCtx {}

impl Drop for VkCtx {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.fns.device_wait_idle)(self.device);
            for (_, pipe) in core::mem::take(&mut self.gfx_pipelines) {
                if pipe != VK_NULL_HANDLE {
                    (self.fns.destroy_pipe)(self.device, pipe, ptr::null());
                }
            }
            for (_, pipe) in core::mem::take(&mut self.comp_pipelines) {
                if pipe != VK_NULL_HANDLE {
                    (self.fns.destroy_pipe)(self.device, pipe, ptr::null());
                }
            }
            if self.gfx_pipe_layout != VK_NULL_HANDLE {
                (self.fns.destroy_pipe_layout)(self.device, self.gfx_pipe_layout, ptr::null());
            }
            if self.comp_pipe_layout != VK_NULL_HANDLE {
                (self.fns.destroy_pipe_layout)(self.device, self.comp_pipe_layout, ptr::null());
            }
            if self.comp_ds_layout != VK_NULL_HANDLE {
                (self.fns.destroy_desc_layout)(self.device, self.comp_ds_layout, ptr::null());
            }
            for rp in self.render_passes {
                if rp != VK_NULL_HANDLE {
                    (self.fns.destroy_render_pass)(self.device, rp, ptr::null());
                }
            }
            if let Some((buf, mem, _)) = self.stage_buf.take() {
                if buf != VK_NULL_HANDLE {
                    (self.fns.destroy_buffer)(self.device, buf, ptr::null());
                }
                if mem != VK_NULL_HANDLE {
                    (self.fns.free_mem)(self.device, mem, ptr::null());
                }
            }
            (self.fns.destroy_fence)(self.device, self.fence, ptr::null());
            (self.fns.destroy_cmd_pool)(self.device, self.cmd_pool, ptr::null());
            (self.fns.destroy_device)(self.device, ptr::null());
            (self.fns.destroy_instance)(self.instance, ptr::null());
            if !self.lib.is_null() {
                libc::dlclose(self.lib);
            }
        }
    }
}

struct BufRes<'a> {
    ctx: &'a VkCtx,
    buf: VkBuffer,
    mem: VkDeviceMemory,
    size: u64,
}

impl Drop for BufRes<'_> {
    fn drop(&mut self) {
        unsafe {
            if self.buf != VK_NULL_HANDLE {
                (self.ctx.fns.destroy_buffer)(self.ctx.device, self.buf, ptr::null());
            }
            if self.mem != VK_NULL_HANDLE {
                (self.ctx.fns.free_mem)(self.ctx.device, self.mem, ptr::null());
            }
        }
    }
}

struct ImgRes<'a> {
    ctx: &'a VkCtx,
    img: VkImage,
    mem: VkDeviceMemory,
}

impl Drop for ImgRes<'_> {
    fn drop(&mut self) {
        unsafe {
            if self.img != VK_NULL_HANDLE {
                (self.ctx.fns.destroy_image)(self.ctx.device, self.img, ptr::null());
            }
            if self.mem != VK_NULL_HANDLE {
                (self.ctx.fns.free_mem)(self.ctx.device, self.mem, ptr::null());
            }
        }
    }
}

struct GfxObjs<'a> {
    ctx: &'a VkCtx,
    view: VkImageView,
    fb: VkFramebuffer,
}

impl Drop for GfxObjs<'_> {
    fn drop(&mut self) {
        unsafe {
            if self.fb != VK_NULL_HANDLE {
                (self.ctx.fns.destroy_framebuffer)(self.ctx.device, self.fb, ptr::null());
            }
            if self.view != VK_NULL_HANDLE {
                (self.ctx.fns.destroy_image_view)(self.ctx.device, self.view, ptr::null());
            }
        }
    }
}

struct CompObjs<'a> {
    ctx: &'a VkCtx,
    ds_pool: VkDescriptorPool,
}

impl Drop for CompObjs<'_> {
    fn drop(&mut self) {
        unsafe {
            if self.ds_pool != VK_NULL_HANDLE {
                (self.ctx.fns.destroy_desc_pool)(self.ctx.device, self.ds_pool, ptr::null());
            }
        }
    }
}

struct StageGuard {
    buf: VkBuffer,
    mem: VkDeviceMemory,
    transient: bool,
}

impl StageGuard {
    fn cleanup(&self, ctx: &VkCtx) {
        if self.transient {
            unsafe {
                if self.buf != VK_NULL_HANDLE {
                    (ctx.fns.destroy_buffer)(ctx.device, self.buf, ptr::null());
                }
                if self.mem != VK_NULL_HANDLE {
                    (ctx.fns.free_mem)(ctx.device, self.mem, ptr::null());
                }
            }
        }
    }
}

unsafe fn dl_sym<T: Copy>(lib: *mut c_void, name: &CStr) -> Option<T> {
    let p = libc::dlsym(lib, name.as_ptr());
    (!p.is_null()).then(|| core::mem::transmute_copy(&p))
}

unsafe fn dev_sym<T: Copy>(gdpa: PfnGetDeviceProcAddr, dev: VkDevice, name: &CStr) -> Option<T> {
    let p = gdpa(dev, name.as_ptr());
    (!p.is_null()).then(|| core::mem::transmute_copy(&p))
}

fn device_rank(device_type: u32) -> u8 {
    match device_type {
        2 => 4, // discrete
        1 => 3, // integrated
        3 => 2, // virtual
        4 => 1, // cpu
        _ => 0,
    }
}

impl VkCtx {
    fn find_mem_type(&self, type_bits: u32, req_flags: u32) -> Option<u32> {
        let count = (self.mem_props.memory_type_count as usize).min(32);
        for (i, mt) in self.mem_props.memory_types.iter().enumerate().take(count) {
            if (type_bits & (1u32 << i)) != 0 && (mt.property_flags & req_flags) == req_flags {
                return Some(i as u32);
            }
        }
        None
    }

    fn alloc_raw_buffer(
        &self,
        size: u64,
        usage: u32,
        req_flags: u32,
    ) -> Result<(VkBuffer, VkDeviceMemory, u64), u16> {
        let actual_size = size.max(16);
        let ci = VkBufferCreateInfo {
            s_type: VK_STYPE_BUFFER_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            size: actual_size,
            usage,
            sharing_mode: VK_SHARING_EXCLUSIVE,
            queue_family_index_count: 0,
            p_queue_family_indices: ptr::null(),
        };
        let mut buf = VK_NULL_HANDLE;
        if unsafe { (self.fns.create_buffer)(self.device, &ci, ptr::null(), &mut buf) }
            != VK_SUCCESS
        {
            return Err(GPU_STATUS_ERR_NOMEM);
        }
        let mut req: VkMemoryRequirements = unsafe { zeroed() };
        unsafe { (self.fns.get_buf_mem_req)(self.device, buf, &mut req) };
        let Some(mem_idx) = self.find_mem_type(req.memory_type_bits, req_flags) else {
            unsafe { (self.fns.destroy_buffer)(self.device, buf, ptr::null()) };
            return Err(GPU_STATUS_ERR_UNSUPPORTED);
        };
        let ai = VkMemoryAllocateInfo {
            s_type: VK_STYPE_MEMORY_ALLOCATE_INFO,
            p_next: ptr::null(),
            allocation_size: req.size,
            memory_type_index: mem_idx,
        };
        let mut mem = VK_NULL_HANDLE;
        if unsafe { (self.fns.alloc_mem)(self.device, &ai, ptr::null(), &mut mem) } != VK_SUCCESS {
            unsafe { (self.fns.destroy_buffer)(self.device, buf, ptr::null()) };
            return Err(GPU_STATUS_ERR_NOMEM);
        }
        if unsafe { (self.fns.bind_buf_mem)(self.device, buf, mem, 0) } != VK_SUCCESS {
            unsafe {
                (self.fns.destroy_buffer)(self.device, buf, ptr::null());
                (self.fns.free_mem)(self.device, mem, ptr::null());
            }
            return Err(GPU_STATUS_ERR_NOMEM);
        }
        Ok((buf, mem, actual_size))
    }

    fn alloc_buffer(&self, size: u64, usage: u32, req_flags: u32) -> Result<BufRes<'_>, u16> {
        let (buf, mem, actual_size) = self.alloc_raw_buffer(size, usage, req_flags)?;
        Ok(BufRes {
            ctx: self,
            buf,
            mem,
            size: actual_size,
        })
    }

    fn acquire_stage(&mut self, size: u64) -> Result<StageGuard, u16> {
        let usage = VK_BUFFER_USAGE_TRANSFER_SRC | VK_BUFFER_USAGE_TRANSFER_DST;
        let flags = VK_MEM_HOST_VISIBLE | VK_MEM_HOST_COHERENT;
        if size > MAX_CACHED_STAGE_BYTES {
            let (buf, mem, _) = self.alloc_raw_buffer(size, usage, flags)?;
            return Ok(StageGuard {
                buf,
                mem,
                transient: true,
            });
        }
        if let Some((buf, mem, cap)) = self.stage_buf {
            if cap >= size {
                return Ok(StageGuard {
                    buf,
                    mem,
                    transient: false,
                });
            }
        }
        if let Some((old_buf, old_mem, _)) = self.stage_buf.take() {
            unsafe {
                if old_buf != VK_NULL_HANDLE {
                    (self.fns.destroy_buffer)(self.device, old_buf, ptr::null());
                }
                if old_mem != VK_NULL_HANDLE {
                    (self.fns.free_mem)(self.device, old_mem, ptr::null());
                }
            }
        }
        let alloc_size = size.max(16);
        let (buf, mem, cap) = self.alloc_raw_buffer(alloc_size, usage, flags)?;
        self.stage_buf = Some((buf, mem, cap));
        Ok(StageGuard {
            buf,
            mem,
            transient: false,
        })
    }

    fn ensure_render_pass(&mut self, do_clear: bool) -> Result<VkRenderPass, u16> {
        let idx = usize::from(do_clear);
        if self.render_passes[idx] != VK_NULL_HANDLE {
            return Ok(self.render_passes[idx]);
        }
        let att = VkAttachmentDescription {
            flags: 0,
            format: VK_FORMAT_R8G8B8A8_UNORM,
            samples: 1,
            load_op: if do_clear {
                VK_LOAD_OP_CLEAR
            } else {
                VK_LOAD_OP_LOAD
            },
            store_op: VK_STORE_OP_STORE,
            stencil_load_op: VK_LOAD_OP_LOAD,
            stencil_store_op: VK_STORE_OP_DONT_CARE,
            initial_layout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
            final_layout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
        };
        let att_ref = VkAttachmentReference {
            attachment: 0,
            layout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
        };
        let subpass = VkSubpassDescription {
            flags: 0,
            pipeline_bind_point: 0,
            input_attachment_count: 0,
            p_input_attachments: ptr::null(),
            color_attachment_count: 1,
            p_color_attachments: &att_ref,
            p_resolve_attachments: ptr::null(),
            p_depth_stencil_attachment: ptr::null(),
            preserve_attachment_count: 0,
            p_preserve_attachments: ptr::null(),
        };
        let dep = VkSubpassDependency {
            src_subpass: VK_SUBPASS_EXTERNAL,
            dst_subpass: 0,
            src_stage_mask: VK_PIPE_STAGE_COLOR_ATT_OUT,
            dst_stage_mask: VK_PIPE_STAGE_COLOR_ATT_OUT,
            src_access_mask: 0,
            dst_access_mask: VK_ACCESS_COLOR_ATT_WRITE,
            dependency_flags: 0,
        };
        let rpci = VkRenderPassCreateInfo {
            s_type: VK_STYPE_RENDER_PASS_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            attachment_count: 1,
            p_attachments: &att,
            subpass_count: 1,
            p_subpasses: &subpass,
            dependency_count: 1,
            p_dependencies: &dep,
        };
        let mut rp = VK_NULL_HANDLE;
        if unsafe { (self.fns.create_render_pass)(self.device, &rpci, ptr::null(), &mut rp) }
            != VK_SUCCESS
        {
            return Err(GPU_STATUS_ERR_NOMEM);
        }
        self.render_passes[idx] = rp;
        Ok(rp)
    }

    fn ensure_gfx_pipe_layout(&mut self) -> Result<VkPipelineLayout, u16> {
        if self.gfx_pipe_layout != VK_NULL_HANDLE {
            return Ok(self.gfx_pipe_layout);
        }
        let pc = VkPushConstantRange {
            stage_flags: VK_STAGE_VERTEX | VK_STAGE_FRAGMENT,
            offset: 0,
            size: 64,
        };
        let plci = VkPipelineLayoutCreateInfo {
            s_type: VK_STYPE_PIPELINE_LAYOUT_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            set_layout_count: 0,
            p_set_layouts: ptr::null(),
            push_constant_range_count: 1,
            p_push_constant_ranges: &pc,
        };
        let mut layout = VK_NULL_HANDLE;
        if unsafe { (self.fns.create_pipe_layout)(self.device, &plci, ptr::null(), &mut layout) }
            != VK_SUCCESS
        {
            return Err(GPU_STATUS_ERR_NOMEM);
        }
        self.gfx_pipe_layout = layout;
        Ok(layout)
    }

    fn ensure_comp_layouts(&mut self) -> Result<(VkDescriptorSetLayout, VkPipelineLayout), u16> {
        if self.comp_ds_layout == VK_NULL_HANDLE {
            let bindings = [
                VkDescriptorSetLayoutBinding {
                    binding: 0,
                    descriptor_type: VK_DESC_TYPE_STORAGE_BUFFER,
                    descriptor_count: 1,
                    stage_flags: VK_STAGE_COMPUTE,
                    p_immutable_samplers: ptr::null(),
                },
                VkDescriptorSetLayoutBinding {
                    binding: 1,
                    descriptor_type: VK_DESC_TYPE_STORAGE_BUFFER,
                    descriptor_count: 1,
                    stage_flags: VK_STAGE_COMPUTE,
                    p_immutable_samplers: ptr::null(),
                },
            ];
            let dslci = VkDescriptorSetLayoutCreateInfo {
                s_type: VK_STYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                binding_count: 2,
                p_bindings: bindings.as_ptr(),
            };
            let mut dsl = VK_NULL_HANDLE;
            if unsafe { (self.fns.create_desc_layout)(self.device, &dslci, ptr::null(), &mut dsl) }
                != VK_SUCCESS
            {
                return Err(GPU_STATUS_ERR_NOMEM);
            }
            self.comp_ds_layout = dsl;
        }
        if self.comp_pipe_layout == VK_NULL_HANDLE {
            let pc = VkPushConstantRange {
                stage_flags: VK_STAGE_COMPUTE,
                offset: 0,
                size: 16,
            };
            let plci = VkPipelineLayoutCreateInfo {
                s_type: VK_STYPE_PIPELINE_LAYOUT_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                set_layout_count: 1,
                p_set_layouts: &self.comp_ds_layout,
                push_constant_range_count: 1,
                p_push_constant_ranges: &pc,
            };
            let mut pl = VK_NULL_HANDLE;
            if unsafe { (self.fns.create_pipe_layout)(self.device, &plci, ptr::null(), &mut pl) }
                != VK_SUCCESS
            {
                return Err(GPU_STATUS_ERR_NOMEM);
            }
            self.comp_pipe_layout = pl;
        }
        Ok((self.comp_ds_layout, self.comp_pipe_layout))
    }

    fn get_or_create_gfx_pipeline(
        &mut self,
        key: GfxPipeKey,
        rp: VkRenderPass,
        layout: VkPipelineLayout,
    ) -> Result<VkPipeline, u16> {
        if let Some(&pipe) = self.gfx_pipelines.get(&key) {
            return Ok(pipe);
        }
        let pipe = create_gfx_pipeline(self, key, rp, layout)?;
        while self.gfx_pipelines.len() >= MAX_CACHED_PIPELINES {
            if let Some((_, evicted)) = self.gfx_pipelines.pop_first() {
                unsafe { (self.fns.destroy_pipe)(self.device, evicted, ptr::null()) };
            } else {
                break;
            }
        }
        self.gfx_pipelines.insert(key, pipe);
        Ok(pipe)
    }

    fn get_or_create_comp_pipeline(
        &mut self,
        comp_mod: u64,
        layout: VkPipelineLayout,
    ) -> Result<VkPipeline, u16> {
        if let Some(&pipe) = self.comp_pipelines.get(&comp_mod) {
            return Ok(pipe);
        }
        let cpci = VkComputePipelineCreateInfo {
            s_type: VK_STYPE_COMPUTE_PIPELINE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            stage: VkPipelineShaderStageCreateInfo {
                s_type: VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                stage: VK_STAGE_COMPUTE,
                module: comp_mod,
                p_name: c"main".as_ptr(),
                p_specialization_info: ptr::null(),
            },
            layout,
            base_pipeline_handle: VK_NULL_HANDLE,
            base_pipeline_index: -1,
        };
        let mut pipe = VK_NULL_HANDLE;
        if unsafe {
            (self.fns.create_comp_pipes)(
                self.device,
                VK_NULL_HANDLE,
                1,
                &cpci,
                ptr::null(),
                &mut pipe,
            )
        } != VK_SUCCESS
        {
            return Err(GPU_STATUS_ERR_INVALID);
        }
        while self.comp_pipelines.len() >= MAX_CACHED_PIPELINES {
            if let Some((_, evicted)) = self.comp_pipelines.pop_first() {
                unsafe { (self.fns.destroy_pipe)(self.device, evicted, ptr::null()) };
            } else {
                break;
            }
        }
        self.comp_pipelines.insert(comp_mod, pipe);
        Ok(pipe)
    }

    fn write_mem(&self, mem: VkDeviceMemory, data: &[u8]) -> Result<(), u16> {
        let mut mapped: *mut c_void = ptr::null_mut();
        if unsafe { (self.fns.map_mem)(self.device, mem, 0, data.len() as u64, 0, &mut mapped) }
            != VK_SUCCESS
            || mapped.is_null()
        {
            return Err(GPU_STATUS_ERR_NOMEM);
        }
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), mapped.cast::<u8>(), data.len());
            (self.fns.unmap_mem)(self.device, mem);
        }
        Ok(())
    }

    fn read_mem(&self, mem: VkDeviceMemory, dst: &mut [u8]) -> Result<(), u16> {
        let mut mapped: *mut c_void = ptr::null_mut();
        if unsafe { (self.fns.map_mem)(self.device, mem, 0, dst.len() as u64, 0, &mut mapped) }
            != VK_SUCCESS
            || mapped.is_null()
        {
            return Err(GPU_STATUS_ERR_NOMEM);
        }
        unsafe {
            ptr::copy_nonoverlapping(mapped.cast::<u8>(), dst.as_mut_ptr(), dst.len());
            (self.fns.unmap_mem)(self.device, mem);
        }
        Ok(())
    }

    fn write_buffer(&self, buf: &BufRes<'_>, data: &[u8]) -> Result<(), u16> {
        self.write_mem(buf.mem, data)
    }

    fn read_buffer(&self, buf: &BufRes<'_>, dst: &mut [u8]) -> Result<(), u16> {
        self.read_mem(buf.mem, dst)
    }

    fn alloc_image(&self, w: u32, h: u32, usage: u32) -> Result<ImgRes<'_>, u16> {
        let ci = VkImageCreateInfo {
            s_type: VK_STYPE_IMAGE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            image_type: VK_IMAGE_TYPE_2D,
            format: VK_FORMAT_R8G8B8A8_UNORM,
            extent: VkExtent3D {
                width: w,
                height: h,
                depth: 1,
            },
            mip_levels: 1,
            array_layers: 1,
            samples: 1,
            tiling: VK_IMAGE_TILING_OPTIMAL,
            usage,
            sharing_mode: VK_SHARING_EXCLUSIVE,
            queue_family_index_count: 0,
            p_queue_family_indices: ptr::null(),
            initial_layout: VK_IMAGE_LAYOUT_UNDEFINED,
        };
        let mut img = VK_NULL_HANDLE;
        if unsafe { (self.fns.create_image)(self.device, &ci, ptr::null(), &mut img) } != VK_SUCCESS
        {
            return Err(GPU_STATUS_ERR_NOMEM);
        }
        let mut res = ImgRes {
            ctx: self,
            img,
            mem: VK_NULL_HANDLE,
        };
        let mut req: VkMemoryRequirements = unsafe { zeroed() };
        unsafe { (self.fns.get_img_mem_req)(self.device, img, &mut req) };
        let mem_idx = self
            .find_mem_type(req.memory_type_bits, VK_MEM_DEVICE_LOCAL)
            .or_else(|| self.find_mem_type(req.memory_type_bits, 0))
            .ok_or(GPU_STATUS_ERR_UNSUPPORTED)?;
        let ai = VkMemoryAllocateInfo {
            s_type: VK_STYPE_MEMORY_ALLOCATE_INFO,
            p_next: ptr::null(),
            allocation_size: req.size,
            memory_type_index: mem_idx,
        };
        let mut mem = VK_NULL_HANDLE;
        if unsafe { (self.fns.alloc_mem)(self.device, &ai, ptr::null(), &mut mem) } != VK_SUCCESS {
            return Err(GPU_STATUS_ERR_NOMEM);
        }
        res.mem = mem;
        if unsafe { (self.fns.bind_img_mem)(self.device, img, mem, 0) } != VK_SUCCESS {
            return Err(GPU_STATUS_ERR_NOMEM);
        }
        Ok(res)
    }

    fn begin_cmd(&self) -> Result<(), u16> {
        unsafe {
            if (self.fns.reset_cmd_pool)(self.device, self.cmd_pool, 0) != VK_SUCCESS {
                return Err(GPU_STATUS_ERR_INVALID);
            }
            let bi = VkCommandBufferBeginInfo {
                s_type: VK_STYPE_COMMAND_BUFFER_BEGIN_INFO,
                p_next: ptr::null(),
                flags: VK_CMD_BUF_ONE_TIME_SUBMIT,
                p_inheritance_info: ptr::null(),
            };
            if (self.fns.begin_cmd_buf)(self.cmd_buf, &bi) != VK_SUCCESS {
                return Err(GPU_STATUS_ERR_INVALID);
            }
        }
        Ok(())
    }

    fn submit_and_wait(&self) -> Result<(), u16> {
        unsafe {
            if (self.fns.end_cmd_buf)(self.cmd_buf) != VK_SUCCESS {
                return Err(GPU_STATUS_ERR_INVALID);
            }
            let _ = (self.fns.reset_fences)(self.device, 1, &self.fence);
            let si = VkSubmitInfo {
                s_type: VK_STYPE_SUBMIT_INFO,
                p_next: ptr::null(),
                wait_semaphore_count: 0,
                p_wait_semaphores: ptr::null(),
                p_wait_dst_stage_mask: ptr::null(),
                command_buffer_count: 1,
                p_command_buffers: &self.cmd_buf,
                signal_semaphore_count: 0,
                p_signal_semaphores: ptr::null(),
            };
            if (self.fns.queue_submit)(self.queue, 1, &si, self.fence) != VK_SUCCESS {
                return Err(GPU_STATUS_ERR_INVALID);
            }
            if (self.fns.wait_for_fences)(self.device, 1, &self.fence, 1, 5_000_000_000)
                != VK_SUCCESS
            {
                return Err(GPU_STATUS_ERR_INVALID);
            }
        }
        Ok(())
    }

    fn img_barrier(
        &self,
        img: VkImage,
        layouts: (u32, u32),
        access: (u32, u32),
        stages: (u32, u32),
    ) {
        let b = VkImageMemoryBarrier {
            s_type: VK_STYPE_IMAGE_MEMORY_BARRIER,
            p_next: ptr::null(),
            src_access_mask: access.0,
            dst_access_mask: access.1,
            old_layout: layouts.0,
            new_layout: layouts.1,
            src_queue_family_index: VK_QUEUE_FAMILY_IGNORED,
            dst_queue_family_index: VK_QUEUE_FAMILY_IGNORED,
            image: img,
            subresource_range: color_range(),
        };
        unsafe {
            (self.fns.cmd_pipe_barrier)(
                self.cmd_buf,
                stages.0,
                stages.1,
                0,
                0,
                ptr::null(),
                0,
                ptr::null(),
                1,
                &b,
            );
        }
    }

    fn copy_buf_to_img(&self, buf: VkBuffer, img: VkImage, w: u32, h: u32) {
        let region = VkBufferImageCopy {
            buffer_offset: 0,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image_subresource: color_layers(),
            image_offset: VkOffset3D { x: 0, y: 0, z: 0 },
            image_extent: VkExtent3D {
                width: w,
                height: h,
                depth: 1,
            },
        };
        unsafe {
            (self.fns.cmd_copy_buf_to_img)(
                self.cmd_buf,
                buf,
                img,
                VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                1,
                &region,
            );
        }
    }

    fn copy_img_to_buf(&self, img: VkImage, buf: VkBuffer, w: u32, h: u32) {
        let region = VkBufferImageCopy {
            buffer_offset: 0,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image_subresource: color_layers(),
            image_offset: VkOffset3D { x: 0, y: 0, z: 0 },
            image_extent: VkExtent3D {
                width: w,
                height: h,
                depth: 1,
            },
        };
        unsafe {
            (self.fns.cmd_copy_img_to_buf)(
                self.cmd_buf,
                img,
                VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                buf,
                1,
                &region,
            );
        }
    }
}

fn color_range() -> VkImageSubresourceRange {
    VkImageSubresourceRange {
        aspect_mask: VK_IMAGE_ASPECT_COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    }
}

fn color_layers() -> VkImageSubresourceLayers {
    VkImageSubresourceLayers {
        aspect_mask: VK_IMAGE_ASPECT_COLOR,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 1,
    }
}

fn check_dims(w: u32, h: u32, buf_len: usize) -> Result<usize, u16> {
    if w == 0 || h == 0 || w > VK_MAX_DIM || h > VK_MAX_DIM {
        return Err(GPU_STATUS_ERR_INVALID);
    }
    let bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(GPU_STATUS_ERR_INVALID)?;
    if buf_len < bytes {
        return Err(GPU_STATUS_ERR_INVALID);
    }
    Ok(bytes)
}

pub struct VkExecutor {
    ctx: Mutex<VkCtx>,
}

impl VkExecutor {
    pub fn try_new() -> Option<Self> {
        let mut lib: *mut c_void = ptr::null_mut();
        for name in [c"libvulkan.so", c"libvulkan.so.1"] {
            let h = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if !h.is_null() {
                lib = h;
                break;
            }
        }
        if lib.is_null() {
            return None;
        }
        unsafe {
            let (
                Some(create_inst),
                Some(destroy_inst),
                Some(enum_pd),
                Some(get_props),
                Some(get_qp),
                Some(get_mp),
                Some(create_dev),
                Some(gdpa),
            ) = (
                dl_sym::<PfnCreateInstance>(lib, c"vkCreateInstance"),
                dl_sym::<PfnDestroyInstance>(lib, c"vkDestroyInstance"),
                dl_sym::<PfnEnumPhysDevs>(lib, c"vkEnumeratePhysicalDevices"),
                dl_sym::<PfnGetPhysProps>(lib, c"vkGetPhysicalDeviceProperties"),
                dl_sym::<PfnGetQueueProps>(lib, c"vkGetPhysicalDeviceQueueFamilyProperties"),
                dl_sym::<PfnGetMemProps>(lib, c"vkGetPhysicalDeviceMemoryProperties"),
                dl_sym::<PfnCreateDevice>(lib, c"vkCreateDevice"),
                dl_sym::<PfnGetDeviceProcAddr>(lib, c"vkGetDeviceProcAddr"),
            )
            else {
                libc::dlclose(lib);
                return None;
            };
            let app = VkApplicationInfo {
                s_type: VK_STYPE_APPLICATION_INFO,
                p_next: ptr::null(),
                p_application_name: c"caracal-gpu".as_ptr(),
                application_version: 1,
                p_engine_name: c"caracal".as_ptr(),
                engine_version: 1,
                api_version: VK_API_1_0,
            };
            let ici = VkInstanceCreateInfo {
                s_type: VK_STYPE_INSTANCE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                p_application_info: &app,
                enabled_layer_count: 0,
                pp_enabled_layer_names: ptr::null(),
                enabled_extension_count: 0,
                pp_enabled_extension_names: ptr::null(),
            };
            let mut inst: VkInstance = ptr::null_mut();
            if create_inst(&ici, ptr::null(), &mut inst) != VK_SUCCESS || inst.is_null() {
                libc::dlclose(lib);
                return None;
            }
            let Some((pd, qfam)) = select_physical_device(inst, enum_pd, get_props, get_qp) else {
                destroy_inst(inst, ptr::null());
                libc::dlclose(lib);
                return None;
            };
            let mut mem_props: VkMemoryProperties = zeroed();
            get_mp(pd, &mut mem_props);
            let prio = 1.0f32;
            let qci = VkDeviceQueueCreateInfo {
                s_type: VK_STYPE_DEVICE_QUEUE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                queue_family_index: qfam,
                queue_count: 1,
                p_queue_priorities: &prio,
            };
            let dci = VkDeviceCreateInfo {
                s_type: VK_STYPE_DEVICE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                queue_create_info_count: 1,
                p_queue_create_infos: &qci,
                enabled_layer_count: 0,
                pp_enabled_layer_names: ptr::null(),
                enabled_extension_count: 0,
                pp_enabled_extension_names: ptr::null(),
                p_enabled_features: ptr::null(),
            };
            let mut dev: VkDevice = ptr::null_mut();
            if create_dev(pd, &dci, ptr::null(), &mut dev) != VK_SUCCESS || dev.is_null() {
                destroy_inst(inst, ptr::null());
                libc::dlclose(lib);
                return None;
            }
            let Some(fns) = load_device_fns(gdpa, dev, destroy_inst) else {
                if let Some(dd) = dev_sym::<PfnDestroyDevice>(gdpa, dev, c"vkDestroyDevice") {
                    dd(dev, ptr::null());
                }
                destroy_inst(inst, ptr::null());
                libc::dlclose(lib);
                return None;
            };
            let (Some(get_q), Some(create_cp), Some(alloc_cb), Some(create_fence)) = (
                dev_sym::<PfnGetDeviceQueue>(gdpa, dev, c"vkGetDeviceQueue"),
                dev_sym::<PfnCreateCmdPool>(gdpa, dev, c"vkCreateCommandPool"),
                dev_sym::<PfnAllocCmdBufs>(gdpa, dev, c"vkAllocateCommandBuffers"),
                dev_sym::<PfnCreateFence>(gdpa, dev, c"vkCreateFence"),
            ) else {
                (fns.destroy_device)(dev, ptr::null());
                destroy_inst(inst, ptr::null());
                libc::dlclose(lib);
                return None;
            };
            let mut queue: VkQueue = ptr::null_mut();
            get_q(dev, qfam, 0, &mut queue);
            let cpci = VkCommandPoolCreateInfo {
                s_type: VK_STYPE_COMMAND_POOL_CREATE_INFO,
                p_next: ptr::null(),
                flags: VK_CMD_POOL_RESET_BIT,
                queue_family_index: qfam,
            };
            let mut cmd_pool = VK_NULL_HANDLE;
            if create_cp(dev, &cpci, ptr::null(), &mut cmd_pool) != VK_SUCCESS {
                (fns.destroy_device)(dev, ptr::null());
                destroy_inst(inst, ptr::null());
                libc::dlclose(lib);
                return None;
            }
            let cbai = VkCommandBufferAllocateInfo {
                s_type: VK_STYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                p_next: ptr::null(),
                command_pool: cmd_pool,
                level: 0,
                command_buffer_count: 1,
            };
            let mut cmd_buf: VkCommandBuffer = ptr::null_mut();
            if alloc_cb(dev, &cbai, &mut cmd_buf) != VK_SUCCESS || cmd_buf.is_null() {
                (fns.destroy_cmd_pool)(dev, cmd_pool, ptr::null());
                (fns.destroy_device)(dev, ptr::null());
                destroy_inst(inst, ptr::null());
                libc::dlclose(lib);
                return None;
            }
            let fci = VkFenceCreateInfo {
                s_type: VK_STYPE_FENCE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
            };
            let mut fence = VK_NULL_HANDLE;
            if create_fence(dev, &fci, ptr::null(), &mut fence) != VK_SUCCESS {
                (fns.destroy_cmd_pool)(dev, cmd_pool, ptr::null());
                (fns.destroy_device)(dev, ptr::null());
                destroy_inst(inst, ptr::null());
                libc::dlclose(lib);
                return None;
            }
            Some(Self {
                ctx: Mutex::new(VkCtx {
                    lib,
                    instance: inst,
                    device: dev,
                    queue,
                    cmd_pool,
                    cmd_buf,
                    fence,
                    mem_props,
                    render_passes: [VK_NULL_HANDLE; 2],
                    gfx_pipe_layout: VK_NULL_HANDLE,
                    comp_ds_layout: VK_NULL_HANDLE,
                    comp_pipe_layout: VK_NULL_HANDLE,
                    gfx_pipelines: BTreeMap::new(),
                    comp_pipelines: BTreeMap::new(),
                    stage_buf: None,
                    fns,
                }),
            })
        }
    }

    pub fn create_shader(&self, code: &[u8]) -> Result<u64, u16> {
        if code.len() < 20 || !code.len().is_multiple_of(4) {
            return Err(GPU_STATUS_ERR_INVALID);
        }
        let magic = u32::from_le_bytes([code[0], code[1], code[2], code[3]]);
        if magic != SPIRV_MAGIC {
            return Err(GPU_STATUS_ERR_INVALID);
        }
        let words: Vec<u32> = code
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect();
        let ctx = self.ctx.lock().unwrap_or_else(|e| e.into_inner());
        let ci = VkShaderModuleCreateInfo {
            s_type: VK_STYPE_SHADER_MODULE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            code_size: words.len() * 4,
            p_code: words.as_ptr(),
        };
        let mut module = VK_NULL_HANDLE;
        if unsafe { (ctx.fns.create_shader)(ctx.device, &ci, ptr::null(), &mut module) }
            != VK_SUCCESS
            || module == VK_NULL_HANDLE
        {
            return Err(GPU_STATUS_ERR_INVALID);
        }
        Ok(module)
    }

    pub fn destroy_shader(&self, module: u64) {
        if module != VK_NULL_HANDLE {
            let mut ctx = self.ctx.lock().unwrap_or_else(|e| e.into_inner());
            let dead_gfx: Vec<GfxPipeKey> = ctx
                .gfx_pipelines
                .keys()
                .copied()
                .filter(|k| k.vert_mod == module || k.frag_mod == module)
                .collect();
            for key in dead_gfx {
                if let Some(pipe) = ctx.gfx_pipelines.remove(&key) {
                    unsafe { (ctx.fns.destroy_pipe)(ctx.device, pipe, ptr::null()) };
                }
            }
            if let Some(pipe) = ctx.comp_pipelines.remove(&module) {
                unsafe { (ctx.fns.destroy_pipe)(ctx.device, pipe, ptr::null()) };
            }
            unsafe { (ctx.fns.destroy_shader)(ctx.device, module, ptr::null()) };
        }
    }

    pub fn exec_clear(
        &self,
        width: u32,
        height: u32,
        pixels: &mut [u8],
        cmd: &Cr3dClearCmd,
    ) -> Result<(), u16> {
        let bytes = check_dims(width, height, pixels.len())?;
        let mut ctx = self.ctx.lock().unwrap_or_else(|e| e.into_inner());
        let full = (cmd.w == 0 && cmd.h == 0)
            || (cmd.x == 0 && cmd.y == 0 && cmd.w >= width && cmd.h >= height);
        let rp = if full {
            VK_NULL_HANDLE
        } else {
            ctx.ensure_render_pass(false)?
        };
        let stage = ctx.acquire_stage(bytes as u64)?;
        let res = (|| {
            let img = ctx.alloc_image(
                width,
                height,
                VK_IMAGE_USAGE_TRANSFER_SRC
                    | VK_IMAGE_USAGE_TRANSFER_DST
                    | VK_IMAGE_USAGE_COLOR_ATTACHMENT,
            )?;
            if !full {
                ctx.write_mem(stage.mem, &pixels[..bytes])?;
            }
            let color = VkClearColorValue {
                float32: [cmd.r, cmd.g, cmd.b, cmd.a],
            };
            ctx.begin_cmd()?;
            if full {
                ctx.img_barrier(
                    img.img,
                    (
                        VK_IMAGE_LAYOUT_UNDEFINED,
                        VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                    ),
                    (0, VK_ACCESS_TRANSFER_WRITE),
                    (VK_PIPE_STAGE_TOP, VK_PIPE_STAGE_TRANSFER),
                );
                let range = color_range();
                unsafe {
                    (ctx.fns.cmd_clear_color)(
                        ctx.cmd_buf,
                        img.img,
                        VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                        &color,
                        1,
                        &range,
                    );
                }
                ctx.img_barrier(
                    img.img,
                    (
                        VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                        VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                    ),
                    (VK_ACCESS_TRANSFER_WRITE, VK_ACCESS_TRANSFER_READ),
                    (VK_PIPE_STAGE_TRANSFER, VK_PIPE_STAGE_TRANSFER),
                );
            } else {
                let x = cmd.x.min(width);
                let y = cmd.y.min(height);
                let cw = cmd.w.min(width - x);
                let ch = cmd.h.min(height - y);
                let objs = create_render_objects(&ctx, img.img, width, height, rp)?;
                ctx.img_barrier(
                    img.img,
                    (
                        VK_IMAGE_LAYOUT_UNDEFINED,
                        VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                    ),
                    (0, VK_ACCESS_TRANSFER_WRITE),
                    (VK_PIPE_STAGE_TOP, VK_PIPE_STAGE_TRANSFER),
                );
                ctx.copy_buf_to_img(stage.buf, img.img, width, height);
                ctx.img_barrier(
                    img.img,
                    (
                        VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                        VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                    ),
                    (VK_ACCESS_TRANSFER_WRITE, VK_ACCESS_COLOR_ATT_WRITE),
                    (VK_PIPE_STAGE_TRANSFER, VK_PIPE_STAGE_COLOR_ATT_OUT),
                );
                let rpbi = VkRenderPassBeginInfo {
                    s_type: VK_STYPE_RENDER_PASS_BEGIN_INFO,
                    p_next: ptr::null(),
                    render_pass: rp,
                    framebuffer: objs.fb,
                    render_area: VkRect2D {
                        offset: VkOffset2D { x: 0, y: 0 },
                        extent: VkExtent2D { width, height },
                    },
                    clear_value_count: 0,
                    p_clear_values: ptr::null(),
                };
                let clear_att = VkClearAttachment {
                    aspect_mask: VK_IMAGE_ASPECT_COLOR,
                    color_attachment: 0,
                    clear_value: color,
                };
                let clear_rect = VkClearRect {
                    rect: VkRect2D {
                        offset: VkOffset2D {
                            x: x as i32,
                            y: y as i32,
                        },
                        extent: VkExtent2D {
                            width: cw,
                            height: ch,
                        },
                    },
                    base_array_layer: 0,
                    layer_count: 1,
                };
                unsafe {
                    (ctx.fns.cmd_begin_rp)(ctx.cmd_buf, &rpbi, 0);
                    if cw > 0 && ch > 0 {
                        (ctx.fns.cmd_clear_attachments)(ctx.cmd_buf, 1, &clear_att, 1, &clear_rect);
                    }
                    (ctx.fns.cmd_end_rp)(ctx.cmd_buf);
                }
                ctx.img_barrier(
                    img.img,
                    (
                        VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                        VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                    ),
                    (VK_ACCESS_COLOR_ATT_WRITE, VK_ACCESS_TRANSFER_READ),
                    (VK_PIPE_STAGE_COLOR_ATT_OUT, VK_PIPE_STAGE_TRANSFER),
                );
            }
            ctx.copy_img_to_buf(img.img, stage.buf, width, height);
            ctx.submit_and_wait()?;
            ctx.read_mem(stage.mem, &mut pixels[..bytes])
        })();
        stage.cleanup(&ctx);
        res
    }

    #[allow(clippy::too_many_arguments)]
    pub fn exec_blit(
        &self,
        src_w: u32,
        src_h: u32,
        src_pixels: &[u8],
        dst_w: u32,
        dst_h: u32,
        dst_pixels: &mut [u8],
        cmd: &Cr3dBlitCmd,
    ) -> Result<(), u16> {
        let src_bytes = check_dims(src_w, src_h, src_pixels.len())?;
        let dst_bytes = check_dims(dst_w, dst_h, dst_pixels.len())?;
        let sx0 = cmd.src_x.min(src_w);
        let sy0 = cmd.src_y.min(src_h);
        let sw = if cmd.src_w == 0 {
            src_w - sx0
        } else {
            cmd.src_w.min(src_w - sx0)
        };
        let sh = if cmd.src_h == 0 {
            src_h - sy0
        } else {
            cmd.src_h.min(src_h - sy0)
        };
        let dx0 = cmd.dst_x.min(dst_w);
        let dy0 = cmd.dst_y.min(dst_h);
        let dw = if cmd.dst_w == 0 {
            dst_w - dx0
        } else {
            cmd.dst_w.min(dst_w - dx0)
        };
        let dh = if cmd.dst_h == 0 {
            dst_h - dy0
        } else {
            cmd.dst_h.min(dst_h - dy0)
        };
        if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
            return Err(GPU_STATUS_ERR_INVALID);
        }
        let mut ctx = self.ctx.lock().unwrap_or_else(|e| e.into_inner());
        let dst_stage = ctx.acquire_stage(dst_bytes as u64)?;
        let res = (|| {
            let src_buf = ctx.alloc_buffer(
                src_bytes as u64,
                VK_BUFFER_USAGE_TRANSFER_SRC,
                VK_MEM_HOST_VISIBLE | VK_MEM_HOST_COHERENT,
            )?;
            ctx.write_buffer(&src_buf, &src_pixels[..src_bytes])?;
            ctx.write_mem(dst_stage.mem, &dst_pixels[..dst_bytes])?;
            let src_img = ctx.alloc_image(
                src_w,
                src_h,
                VK_IMAGE_USAGE_TRANSFER_SRC | VK_IMAGE_USAGE_TRANSFER_DST,
            )?;
            let dst_img = ctx.alloc_image(
                dst_w,
                dst_h,
                VK_IMAGE_USAGE_TRANSFER_SRC | VK_IMAGE_USAGE_TRANSFER_DST,
            )?;
            ctx.begin_cmd()?;
            ctx.img_barrier(
                src_img.img,
                (
                    VK_IMAGE_LAYOUT_UNDEFINED,
                    VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                ),
                (0, VK_ACCESS_TRANSFER_WRITE),
                (VK_PIPE_STAGE_TOP, VK_PIPE_STAGE_TRANSFER),
            );
            ctx.copy_buf_to_img(src_buf.buf, src_img.img, src_w, src_h);
            ctx.img_barrier(
                src_img.img,
                (
                    VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                    VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                ),
                (VK_ACCESS_TRANSFER_WRITE, VK_ACCESS_TRANSFER_READ),
                (VK_PIPE_STAGE_TRANSFER, VK_PIPE_STAGE_TRANSFER),
            );
            ctx.img_barrier(
                dst_img.img,
                (
                    VK_IMAGE_LAYOUT_UNDEFINED,
                    VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                ),
                (0, VK_ACCESS_TRANSFER_WRITE),
                (VK_PIPE_STAGE_TOP, VK_PIPE_STAGE_TRANSFER),
            );
            ctx.copy_buf_to_img(dst_stage.buf, dst_img.img, dst_w, dst_h);
            let blit = VkImageBlit {
                src_subresource: color_layers(),
                src_offsets: [
                    VkOffset3D {
                        x: sx0 as i32,
                        y: sy0 as i32,
                        z: 0,
                    },
                    VkOffset3D {
                        x: (sx0 + sw) as i32,
                        y: (sy0 + sh) as i32,
                        z: 1,
                    },
                ],
                dst_subresource: color_layers(),
                dst_offsets: [
                    VkOffset3D {
                        x: dx0 as i32,
                        y: dy0 as i32,
                        z: 0,
                    },
                    VkOffset3D {
                        x: (dx0 + dw) as i32,
                        y: (dy0 + dh) as i32,
                        z: 1,
                    },
                ],
            };
            let filter = if cmd.filter == CR3D_FILTER_LINEAR {
                VK_FILTER_LINEAR
            } else {
                VK_FILTER_NEAREST
            };
            unsafe {
                (ctx.fns.cmd_blit_image)(
                    ctx.cmd_buf,
                    src_img.img,
                    VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                    dst_img.img,
                    VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                    1,
                    &blit,
                    filter,
                );
            }
            ctx.img_barrier(
                dst_img.img,
                (
                    VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                    VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                ),
                (VK_ACCESS_TRANSFER_WRITE, VK_ACCESS_TRANSFER_READ),
                (VK_PIPE_STAGE_TRANSFER, VK_PIPE_STAGE_TRANSFER),
            );
            ctx.copy_img_to_buf(dst_img.img, dst_stage.buf, dst_w, dst_h);
            ctx.submit_and_wait()?;
            ctx.read_mem(dst_stage.mem, &mut dst_pixels[..dst_bytes])
        })();
        dst_stage.cleanup(&ctx);
        res
    }

    #[allow(clippy::too_many_arguments)]
    pub fn exec_draw(
        &self,
        width: u32,
        height: u32,
        target_pixels: &mut [u8],
        vbo_data: Option<&[u8]>,
        vert_mod: u64,
        frag_mod: u64,
        cmd: &Cr3dDrawCmd,
    ) -> Result<(), u16> {
        let bytes = check_dims(width, height, target_pixels.len())?;
        if cmd.vertex_count == 0 || cmd.vertex_count > CR3D_MAX_VERTICES {
            return Err(GPU_STATUS_ERR_INVALID);
        }
        if let Some(data) = vbo_data {
            if data.is_empty() || cmd.vertex_stride < 12 {
                return Err(GPU_STATUS_ERR_INVALID);
            }
        }
        let mut ctx = self.ctx.lock().unwrap_or_else(|e| e.into_inner());
        let do_clear = (cmd.flags & CR3D_DRAW_FLAG_CLEAR) != 0;
        let do_blend = (cmd.flags & CR3D_DRAW_FLAG_BLEND_ALPHA) != 0;
        let rp = ctx.ensure_render_pass(do_clear)?;
        let pipe_layout = ctx.ensure_gfx_pipe_layout()?;
        let pipe_key = GfxPipeKey {
            vert_mod,
            frag_mod,
            width,
            height,
            has_vbo: vbo_data.is_some(),
            stride: cmd.vertex_stride,
            is_strip: cmd.topology == CR3D_TOPO_TRIANGLE_STRIP,
            blend: do_blend,
            do_clear,
        };
        let pipe = ctx.get_or_create_gfx_pipeline(pipe_key, rp, pipe_layout)?;
        let stage = ctx.acquire_stage(bytes as u64)?;
        let res = (|| {
            if !do_clear {
                ctx.write_mem(stage.mem, &target_pixels[..bytes])?;
            }
            let vbo_res = if let Some(data) = vbo_data {
                let b = ctx.alloc_buffer(
                    data.len() as u64,
                    VK_BUFFER_USAGE_VERTEX_BUFFER,
                    VK_MEM_HOST_VISIBLE | VK_MEM_HOST_COHERENT,
                )?;
                ctx.write_buffer(&b, data)?;
                Some(b)
            } else {
                None
            };
            let img = ctx.alloc_image(
                width,
                height,
                VK_IMAGE_USAGE_TRANSFER_SRC
                    | VK_IMAGE_USAGE_TRANSFER_DST
                    | VK_IMAGE_USAGE_COLOR_ATTACHMENT,
            )?;
            let objs = create_render_objects(&ctx, img.img, width, height, rp)?;
            ctx.begin_cmd()?;
            if do_clear {
                ctx.img_barrier(
                    img.img,
                    (
                        VK_IMAGE_LAYOUT_UNDEFINED,
                        VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                    ),
                    (0, VK_ACCESS_COLOR_ATT_WRITE),
                    (VK_PIPE_STAGE_TOP, VK_PIPE_STAGE_COLOR_ATT_OUT),
                );
            } else {
                ctx.img_barrier(
                    img.img,
                    (
                        VK_IMAGE_LAYOUT_UNDEFINED,
                        VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                    ),
                    (0, VK_ACCESS_TRANSFER_WRITE),
                    (VK_PIPE_STAGE_TOP, VK_PIPE_STAGE_TRANSFER),
                );
                ctx.copy_buf_to_img(stage.buf, img.img, width, height);
                ctx.img_barrier(
                    img.img,
                    (
                        VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                        VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                    ),
                    (
                        VK_ACCESS_TRANSFER_WRITE,
                        VK_ACCESS_COLOR_ATT_WRITE | VK_ACCESS_COLOR_ATT_READ,
                    ),
                    (VK_PIPE_STAGE_TRANSFER, VK_PIPE_STAGE_COLOR_ATT_OUT),
                );
            }
            let clear = VkClearColorValue {
                float32: cmd.clear_rgba,
            };
            let rpbi = VkRenderPassBeginInfo {
                s_type: VK_STYPE_RENDER_PASS_BEGIN_INFO,
                p_next: ptr::null(),
                render_pass: rp,
                framebuffer: objs.fb,
                render_area: VkRect2D {
                    offset: VkOffset2D { x: 0, y: 0 },
                    extent: VkExtent2D { width, height },
                },
                clear_value_count: u32::from(do_clear),
                p_clear_values: if do_clear { &clear } else { ptr::null() },
            };
            unsafe {
                (ctx.fns.cmd_begin_rp)(ctx.cmd_buf, &rpbi, 0);
                (ctx.fns.cmd_bind_pipe)(ctx.cmd_buf, 0, pipe);
                (ctx.fns.cmd_push_const)(
                    ctx.cmd_buf,
                    pipe_layout,
                    VK_STAGE_VERTEX | VK_STAGE_FRAGMENT,
                    0,
                    64,
                    cmd.push_constants.as_ptr().cast(),
                );
                if let Some(ref vb) = vbo_res {
                    let off = 0u64;
                    (ctx.fns.cmd_bind_vb)(ctx.cmd_buf, 0, 1, &vb.buf, &off);
                }
                (ctx.fns.cmd_draw)(ctx.cmd_buf, cmd.vertex_count, 1, 0, 0);
                (ctx.fns.cmd_end_rp)(ctx.cmd_buf);
            }
            ctx.img_barrier(
                img.img,
                (
                    VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                    VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                ),
                (VK_ACCESS_COLOR_ATT_WRITE, VK_ACCESS_TRANSFER_READ),
                (VK_PIPE_STAGE_COLOR_ATT_OUT, VK_PIPE_STAGE_TRANSFER),
            );
            ctx.copy_img_to_buf(img.img, stage.buf, width, height);
            ctx.submit_and_wait()?;
            ctx.read_mem(stage.mem, &mut target_pixels[..bytes])
        })();
        stage.cleanup(&ctx);
        res
    }

    pub fn exec_compute(
        &self,
        comp_mod: u64,
        ssbo0: &mut [u8],
        ssbo1: Option<&mut [u8]>,
        cmd: &Cr3dDispatchCmd,
    ) -> Result<(), u16> {
        if ssbo0.len() < 4
            || cmd.group_x == 0
            || cmd.group_y == 0
            || cmd.group_z == 0
            || cmd.group_x > CR3D_MAX_DISPATCH_DIM
            || cmd.group_y > CR3D_MAX_DISPATCH_DIM
            || cmd.group_z > CR3D_MAX_DISPATCH_DIM
        {
            return Err(GPU_STATUS_ERR_INVALID);
        }
        let mut ctx = self.ctx.lock().unwrap_or_else(|e| e.into_inner());
        let (ds_layout, pipe_layout) = ctx.ensure_comp_layouts()?;
        let pipe = ctx.get_or_create_comp_pipeline(comp_mod, pipe_layout)?;
        let b0 = ctx.alloc_buffer(
            ssbo0.len() as u64,
            VK_BUFFER_USAGE_STORAGE_BUFFER,
            VK_MEM_HOST_VISIBLE | VK_MEM_HOST_COHERENT,
        )?;
        ctx.write_buffer(&b0, ssbo0)?;
        let b1 = if let Some(ref s1) = ssbo1 {
            if s1.len() < 4 {
                return Err(GPU_STATUS_ERR_INVALID);
            }
            let b = ctx.alloc_buffer(
                s1.len() as u64,
                VK_BUFFER_USAGE_STORAGE_BUFFER,
                VK_MEM_HOST_VISIBLE | VK_MEM_HOST_COHERENT,
            )?;
            ctx.write_buffer(&b, s1)?;
            Some(b)
        } else {
            None
        };
        let (_objs, dset) =
            create_compute_objects(&ctx, ds_layout, &b0, b1.as_ref().unwrap_or(&b0))?;
        ctx.begin_cmd()?;
        unsafe {
            (ctx.fns.cmd_bind_pipe)(ctx.cmd_buf, 1, pipe);
            (ctx.fns.cmd_bind_desc)(ctx.cmd_buf, 1, pipe_layout, 0, 1, &dset, 0, ptr::null());
            (ctx.fns.cmd_push_const)(
                ctx.cmd_buf,
                pipe_layout,
                VK_STAGE_COMPUTE,
                0,
                16,
                cmd.push_constants.as_ptr().cast(),
            );
            (ctx.fns.cmd_dispatch)(ctx.cmd_buf, cmd.group_x, cmd.group_y, cmd.group_z);
            let mb = VkMemoryBarrier {
                s_type: VK_STYPE_MEMORY_BARRIER,
                p_next: ptr::null(),
                src_access_mask: VK_ACCESS_SHADER_WRITE,
                dst_access_mask: VK_ACCESS_HOST_READ,
            };
            (ctx.fns.cmd_pipe_barrier)(
                ctx.cmd_buf,
                VK_PIPE_STAGE_COMPUTE_SHADER,
                VK_PIPE_STAGE_HOST,
                0,
                1,
                &mb,
                0,
                ptr::null(),
                0,
                ptr::null(),
            );
        }
        ctx.submit_and_wait()?;
        ctx.read_buffer(&b0, ssbo0)?;
        if let (Some(b), Some(dst1)) = (b1, ssbo1) {
            ctx.read_buffer(&b, dst1)?;
        }
        Ok(())
    }
}

unsafe fn select_physical_device(
    inst: VkInstance,
    enum_pd: PfnEnumPhysDevs,
    get_props: PfnGetPhysProps,
    get_qp: PfnGetQueueProps,
) -> Option<(VkPhysicalDevice, u32)> {
    let mut count = 0u32;
    if enum_pd(inst, &mut count, ptr::null_mut()) != VK_SUCCESS || count == 0 {
        return None;
    }
    let mut devs = [ptr::null_mut(); VK_MAX_ENUM_DEVS];
    count = count.min(VK_MAX_ENUM_DEVS as u32);
    if enum_pd(inst, &mut count, devs.as_mut_ptr()) != VK_SUCCESS || count == 0 {
        return None;
    }
    let mut best: Option<(u8, VkPhysicalDevice, u32)> = None;
    for &pd in &devs[..count as usize] {
        let mut qcount = 0u32;
        get_qp(pd, &mut qcount, ptr::null_mut());
        if qcount == 0 {
            continue;
        }
        qcount = qcount.min(VK_MAX_QUEUES as u32);
        let mut qprops = [VkQueueFamilyProperties::default(); VK_MAX_QUEUES];
        get_qp(pd, &mut qcount, qprops.as_mut_ptr());
        let want = VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT;
        let Some(qfam) = qprops[..qcount as usize]
            .iter()
            .position(|q| q.queue_count > 0 && (q.queue_flags & want) == want)
        else {
            continue;
        };
        let mut props: VkPhysicalDevicePropsBuf = zeroed();
        get_props(pd, &mut props);
        let rank = device_rank(props.device_type);
        if best.is_none_or(|(br, _, _)| rank > br) {
            best = Some((rank, pd, qfam as u32));
        }
    }
    best.map(|(_, pd, qf)| (pd, qf))
}

unsafe fn load_device_fns(
    gdpa: PfnGetDeviceProcAddr,
    dev: VkDevice,
    destroy_instance: PfnDestroyInstance,
) -> Option<VkFns> {
    Some(VkFns {
        destroy_instance,
        destroy_device: dev_sym(gdpa, dev, c"vkDestroyDevice")?,
        device_wait_idle: dev_sym(gdpa, dev, c"vkDeviceWaitIdle")?,
        destroy_cmd_pool: dev_sym(gdpa, dev, c"vkDestroyCommandPool")?,
        reset_cmd_pool: dev_sym(gdpa, dev, c"vkResetCommandPool")?,
        begin_cmd_buf: dev_sym(gdpa, dev, c"vkBeginCommandBuffer")?,
        end_cmd_buf: dev_sym(gdpa, dev, c"vkEndCommandBuffer")?,
        queue_submit: dev_sym(gdpa, dev, c"vkQueueSubmit")?,
        destroy_fence: dev_sym(gdpa, dev, c"vkDestroyFence")?,
        wait_for_fences: dev_sym(gdpa, dev, c"vkWaitForFences")?,
        reset_fences: dev_sym(gdpa, dev, c"vkResetFences")?,
        create_buffer: dev_sym(gdpa, dev, c"vkCreateBuffer")?,
        destroy_buffer: dev_sym(gdpa, dev, c"vkDestroyBuffer")?,
        get_buf_mem_req: dev_sym(gdpa, dev, c"vkGetBufferMemoryRequirements")?,
        create_image: dev_sym(gdpa, dev, c"vkCreateImage")?,
        destroy_image: dev_sym(gdpa, dev, c"vkDestroyImage")?,
        get_img_mem_req: dev_sym(gdpa, dev, c"vkGetImageMemoryRequirements")?,
        create_image_view: dev_sym(gdpa, dev, c"vkCreateImageView")?,
        destroy_image_view: dev_sym(gdpa, dev, c"vkDestroyImageView")?,
        alloc_mem: dev_sym(gdpa, dev, c"vkAllocateMemory")?,
        free_mem: dev_sym(gdpa, dev, c"vkFreeMemory")?,
        bind_buf_mem: dev_sym(gdpa, dev, c"vkBindBufferMemory")?,
        bind_img_mem: dev_sym(gdpa, dev, c"vkBindImageMemory")?,
        map_mem: dev_sym(gdpa, dev, c"vkMapMemory")?,
        unmap_mem: dev_sym(gdpa, dev, c"vkUnmapMemory")?,
        create_shader: dev_sym(gdpa, dev, c"vkCreateShaderModule")?,
        destroy_shader: dev_sym(gdpa, dev, c"vkDestroyShaderModule")?,
        create_render_pass: dev_sym(gdpa, dev, c"vkCreateRenderPass")?,
        destroy_render_pass: dev_sym(gdpa, dev, c"vkDestroyRenderPass")?,
        create_framebuffer: dev_sym(gdpa, dev, c"vkCreateFramebuffer")?,
        destroy_framebuffer: dev_sym(gdpa, dev, c"vkDestroyFramebuffer")?,
        create_pipe_layout: dev_sym(gdpa, dev, c"vkCreatePipelineLayout")?,
        destroy_pipe_layout: dev_sym(gdpa, dev, c"vkDestroyPipelineLayout")?,
        create_gfx_pipes: dev_sym(gdpa, dev, c"vkCreateGraphicsPipelines")?,
        create_comp_pipes: dev_sym(gdpa, dev, c"vkCreateComputePipelines")?,
        destroy_pipe: dev_sym(gdpa, dev, c"vkDestroyPipeline")?,
        create_desc_layout: dev_sym(gdpa, dev, c"vkCreateDescriptorSetLayout")?,
        destroy_desc_layout: dev_sym(gdpa, dev, c"vkDestroyDescriptorSetLayout")?,
        create_desc_pool: dev_sym(gdpa, dev, c"vkCreateDescriptorPool")?,
        destroy_desc_pool: dev_sym(gdpa, dev, c"vkDestroyDescriptorPool")?,
        alloc_desc_sets: dev_sym(gdpa, dev, c"vkAllocateDescriptorSets")?,
        update_desc_sets: dev_sym(gdpa, dev, c"vkUpdateDescriptorSets")?,
        cmd_pipe_barrier: dev_sym(gdpa, dev, c"vkCmdPipelineBarrier")?,
        cmd_clear_color: dev_sym(gdpa, dev, c"vkCmdClearColorImage")?,
        cmd_clear_attachments: dev_sym(gdpa, dev, c"vkCmdClearAttachments")?,
        cmd_blit_image: dev_sym(gdpa, dev, c"vkCmdBlitImage")?,
        cmd_copy_buf_to_img: dev_sym(gdpa, dev, c"vkCmdCopyBufferToImage")?,
        cmd_copy_img_to_buf: dev_sym(gdpa, dev, c"vkCmdCopyImageToBuffer")?,
        cmd_begin_rp: dev_sym(gdpa, dev, c"vkCmdBeginRenderPass")?,
        cmd_end_rp: dev_sym(gdpa, dev, c"vkCmdEndRenderPass")?,
        cmd_bind_pipe: dev_sym(gdpa, dev, c"vkCmdBindPipeline")?,
        cmd_bind_vb: dev_sym(gdpa, dev, c"vkCmdBindVertexBuffers")?,
        cmd_bind_desc: dev_sym(gdpa, dev, c"vkCmdBindDescriptorSets")?,
        cmd_push_const: dev_sym(gdpa, dev, c"vkCmdPushConstants")?,
        cmd_draw: dev_sym(gdpa, dev, c"vkCmdDraw")?,
        cmd_dispatch: dev_sym(gdpa, dev, c"vkCmdDispatch")?,
    })
}

fn create_render_objects<'a>(
    ctx: &'a VkCtx,
    img: VkImage,
    width: u32,
    height: u32,
    rp: VkRenderPass,
) -> Result<GfxObjs<'a>, u16> {
    let mut objs = GfxObjs {
        ctx,
        view: VK_NULL_HANDLE,
        fb: VK_NULL_HANDLE,
    };
    let vci = VkImageViewCreateInfo {
        s_type: VK_STYPE_IMAGE_VIEW_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        image: img,
        view_type: VK_IMAGE_VIEW_TYPE_2D,
        format: VK_FORMAT_R8G8B8A8_UNORM,
        components: [0; 4],
        subresource_range: color_range(),
    };
    if unsafe { (ctx.fns.create_image_view)(ctx.device, &vci, ptr::null(), &mut objs.view) }
        != VK_SUCCESS
    {
        return Err(GPU_STATUS_ERR_NOMEM);
    }
    let fci = VkFramebufferCreateInfo {
        s_type: VK_STYPE_FRAMEBUFFER_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        render_pass: rp,
        attachment_count: 1,
        p_attachments: &objs.view,
        width,
        height,
        layers: 1,
    };
    if unsafe { (ctx.fns.create_framebuffer)(ctx.device, &fci, ptr::null(), &mut objs.fb) }
        != VK_SUCCESS
    {
        return Err(GPU_STATUS_ERR_NOMEM);
    }
    Ok(objs)
}

fn create_gfx_pipeline(
    ctx: &VkCtx,
    key: GfxPipeKey,
    rp: VkRenderPass,
    layout: VkPipelineLayout,
) -> Result<VkPipeline, u16> {
    let stages = [
        VkPipelineShaderStageCreateInfo {
            s_type: VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            stage: VK_STAGE_VERTEX,
            module: key.vert_mod,
            p_name: c"main".as_ptr(),
            p_specialization_info: ptr::null(),
        },
        VkPipelineShaderStageCreateInfo {
            s_type: VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            stage: VK_STAGE_FRAGMENT,
            module: key.frag_mod,
            p_name: c"main".as_ptr(),
            p_specialization_info: ptr::null(),
        },
    ];
    let binding = VkVertexInputBindingDescription {
        binding: 0,
        stride: key.stride,
        input_rate: 0,
    };
    let mut attrs = [VkVertexInputAttributeDescription {
        location: 0,
        binding: 0,
        format: VK_FORMAT_R32G32B32_SFLOAT,
        offset: 0,
    }; 3];
    let mut attr_count = 0usize;
    if key.has_vbo && key.stride >= 12 {
        attr_count = 1;
        if key.stride >= 28 {
            attrs[1] = VkVertexInputAttributeDescription {
                location: 1,
                binding: 0,
                format: VK_FORMAT_R32G32B32A32_SFLOAT,
                offset: 12,
            };
            attr_count = 2;
        }
        if key.stride >= 36 {
            attrs[2] = VkVertexInputAttributeDescription {
                location: 2,
                binding: 0,
                format: VK_FORMAT_R32G32_SFLOAT,
                offset: 28,
            };
            attr_count = 3;
        }
    }
    let vi = VkPipelineVertexInputStateCreateInfo {
        s_type: VK_STYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        vertex_binding_description_count: u32::from(key.has_vbo && attr_count > 0),
        p_vertex_binding_descriptions: if key.has_vbo { &binding } else { ptr::null() },
        vertex_attribute_description_count: attr_count as u32,
        p_vertex_attribute_descriptions: if attr_count > 0 {
            attrs.as_ptr()
        } else {
            ptr::null()
        },
    };
    let ia = VkPipelineInputAssemblyStateCreateInfo {
        s_type: VK_STYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        topology: if key.is_strip {
            VK_TOPO_TRI_STRIP
        } else {
            VK_TOPO_TRI_LIST
        },
        primitive_restart_enable: 0,
    };
    let vp = VkViewport {
        x: 0.0,
        y: 0.0,
        width: key.width as f32,
        height: key.height as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    };
    let sc = VkRect2D {
        offset: VkOffset2D { x: 0, y: 0 },
        extent: VkExtent2D {
            width: key.width,
            height: key.height,
        },
    };
    let vps = VkPipelineViewportStateCreateInfo {
        s_type: VK_STYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        viewport_count: 1,
        p_viewports: &vp,
        scissor_count: 1,
        p_scissors: &sc,
    };
    let rs = VkPipelineRasterizationStateCreateInfo {
        s_type: VK_STYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        depth_clamp_enable: 0,
        rasterizer_discard_enable: 0,
        polygon_mode: 0,
        cull_mode: 0,
        front_face: 0,
        depth_bias_enable: 0,
        depth_bias_constant_factor: 0.0,
        depth_bias_clamp: 0.0,
        depth_bias_slope_factor: 0.0,
        line_width: 1.0,
    };
    let ms = VkPipelineMultisampleStateCreateInfo {
        s_type: VK_STYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        rasterization_samples: 1,
        sample_shading_enable: 0,
        min_sample_shading: 0.0,
        p_sample_mask: ptr::null(),
        alpha_to_coverage_enable: 0,
        alpha_to_one_enable: 0,
    };
    let cba = VkPipelineColorBlendAttachmentState {
        blend_enable: u32::from(key.blend),
        src_color_blend_factor: VK_BLEND_FACTOR_SRC_ALPHA,
        dst_color_blend_factor: VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
        color_blend_op: 0,
        src_alpha_blend_factor: VK_BLEND_FACTOR_ONE,
        dst_alpha_blend_factor: VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
        alpha_blend_op: 0,
        color_write_mask: VK_COLOR_WRITE_ALL,
    };
    let cbs = VkPipelineColorBlendStateCreateInfo {
        s_type: VK_STYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        logic_op_enable: 0,
        logic_op: 0,
        attachment_count: 1,
        p_attachments: &cba,
        blend_constants: [0.0; 4],
    };
    let gpci = VkGraphicsPipelineCreateInfo {
        s_type: VK_STYPE_GRAPHICS_PIPELINE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        stage_count: 2,
        p_stages: stages.as_ptr(),
        p_vertex_input_state: &vi,
        p_input_assembly_state: &ia,
        p_tessellation_state: ptr::null(),
        p_viewport_state: &vps,
        p_rasterization_state: &rs,
        p_multisample_state: &ms,
        p_depth_stencil_state: ptr::null(),
        p_color_blend_state: &cbs,
        p_dynamic_state: ptr::null(),
        layout,
        render_pass: rp,
        subpass: 0,
        base_pipeline_handle: VK_NULL_HANDLE,
        base_pipeline_index: -1,
    };
    let mut pipe = VK_NULL_HANDLE;
    if unsafe {
        (ctx.fns.create_gfx_pipes)(ctx.device, VK_NULL_HANDLE, 1, &gpci, ptr::null(), &mut pipe)
    } != VK_SUCCESS
    {
        return Err(GPU_STATUS_ERR_INVALID);
    }
    Ok(pipe)
}

fn create_compute_objects<'a>(
    ctx: &'a VkCtx,
    ds_layout: VkDescriptorSetLayout,
    b0: &BufRes<'_>,
    b1: &BufRes<'_>,
) -> Result<(CompObjs<'a>, VkDescriptorSet), u16> {
    let mut objs = CompObjs {
        ctx,
        ds_pool: VK_NULL_HANDLE,
    };
    let ps = VkDescriptorPoolSize {
        desc_type: VK_DESC_TYPE_STORAGE_BUFFER,
        descriptor_count: 2,
    };
    let dpci = VkDescriptorPoolCreateInfo {
        s_type: VK_STYPE_DESCRIPTOR_POOL_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        max_sets: 1,
        pool_size_count: 1,
        p_pool_sizes: &ps,
    };
    if unsafe { (ctx.fns.create_desc_pool)(ctx.device, &dpci, ptr::null(), &mut objs.ds_pool) }
        != VK_SUCCESS
    {
        return Err(GPU_STATUS_ERR_NOMEM);
    }
    let dsai = VkDescriptorSetAllocateInfo {
        s_type: VK_STYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
        p_next: ptr::null(),
        descriptor_pool: objs.ds_pool,
        descriptor_set_count: 1,
        p_set_layouts: &ds_layout,
    };
    let mut dset = VK_NULL_HANDLE;
    if unsafe { (ctx.fns.alloc_desc_sets)(ctx.device, &dsai, &mut dset) } != VK_SUCCESS {
        return Err(GPU_STATUS_ERR_NOMEM);
    }
    let bi0 = VkDescriptorBufferInfo {
        buffer: b0.buf,
        offset: 0,
        range: b0.size,
    };
    let bi1 = VkDescriptorBufferInfo {
        buffer: b1.buf,
        offset: 0,
        range: b1.size,
    };
    let writes = [
        VkWriteDescriptorSet {
            s_type: VK_STYPE_WRITE_DESCRIPTOR_SET,
            p_next: ptr::null(),
            dst_set: dset,
            dst_binding: 0,
            dst_array_element: 0,
            descriptor_count: 1,
            descriptor_type: VK_DESC_TYPE_STORAGE_BUFFER,
            p_image_info: ptr::null(),
            p_buffer_info: &bi0,
            p_texel_buffer_view: ptr::null(),
        },
        VkWriteDescriptorSet {
            s_type: VK_STYPE_WRITE_DESCRIPTOR_SET,
            p_next: ptr::null(),
            dst_set: dset,
            dst_binding: 1,
            dst_array_element: 0,
            descriptor_count: 1,
            descriptor_type: VK_DESC_TYPE_STORAGE_BUFFER,
            p_image_info: ptr::null(),
            p_buffer_info: &bi1,
            p_texel_buffer_view: ptr::null(),
        },
    ];
    unsafe { (ctx.fns.update_desc_sets)(ctx.device, 2, writes.as_ptr(), 0, ptr::null()) };
    Ok((objs, dset))
}
