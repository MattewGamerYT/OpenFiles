#define VK_USE_PLATFORM_WAYLAND_KHR
#include "vk_backend.h"

#include <vulkan/vulkan.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MAX_FRAMES_IN_FLIGHT 2
#define MAX_TEXTURES 1024
#define INITIAL_INSTANCE_CAP 4096

typedef struct RectInstance {
    float rect[4];
    float fill[4];
    float border[4];
    float params[4];
    float clip[4];
} RectInstance;

typedef struct TexInstance {
    float rect[4];
    float uv[4];
    float tint[4];
    float params[4];
    float clip[4];
} TexInstance;

typedef struct GpuTexture {
    int in_use;
    uint32_t width;
    uint32_t height;
    int is_alpha_only;
    VkImage image;
    VkDeviceMemory memory;
    VkImageView view;
    VkDescriptorSet desc_set;
} GpuTexture;

typedef struct FrameSync {
    VkCommandBuffer cmd_buf;
    VkSemaphore image_available;
    VkSemaphore render_finished;
    VkFence in_flight;

    VkBuffer rect_buf;
    VkDeviceMemory rect_mem;
    void* rect_mapped;
    uint32_t rect_cap;

    VkBuffer tex_buf;
    VkDeviceMemory tex_mem;
    void* tex_mapped;
    uint32_t tex_cap;
} FrameSync;

struct VkBackend {
    VkInstance instance;
    VkSurfaceKHR surface;
    VkPhysicalDevice phys_dev;
    VkDevice device;
    uint32_t graphics_family;
    VkQueue graphics_queue;
    char gpu_name[256];

    VkSwapchainKHR swapchain;
    VkFormat swapchain_format;
    VkExtent2D swapchain_extent;
    uint32_t swapchain_image_count;
    VkImage* swapchain_images;
    VkImageView* swapchain_views;
    VkFramebuffer* framebuffers;

    VkRenderPass render_pass;
    VkCommandPool cmd_pool;
    VkDescriptorPool desc_pool;
    VkDescriptorSetLayout tex_desc_layout;
    VkSampler sampler_linear;

    VkPipelineLayout rect_pipe_layout;
    VkPipeline rect_pipeline;
    VkPipelineLayout tex_pipe_layout;
    VkPipeline tex_pipeline;

    FrameSync frames[MAX_FRAMES_IN_FLIGHT];
    uint32_t current_frame;

    GpuTexture textures[MAX_TEXTURES];

    uint32_t target_w;
    uint32_t target_h;
    int needs_recreate;
};

static uint32_t find_memory_type(VkPhysicalDevice phys, uint32_t type_filter, VkMemoryPropertyFlags props) {
    VkPhysicalDeviceMemoryProperties mem_props;
    vkGetPhysicalDeviceMemoryProperties(phys, &mem_props);
    for (uint32_t i = 0; i < mem_props.memoryTypeCount; i++) {
        if ((type_filter & (1u << i)) &&
            (mem_props.memoryTypes[i].propertyFlags & props) == props) {
            return i;
        }
    }
    return UINT32_MAX;
}

static int create_buffer(
    VkBackend* vk,
    VkDeviceSize size,
    VkBufferUsageFlags usage,
    VkMemoryPropertyFlags props,
    VkBuffer* out_buf,
    VkDeviceMemory* out_mem
) {
    VkBufferCreateInfo bci = {
        .sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,
        .size = size,
        .usage = usage,
        .sharingMode = VK_SHARING_MODE_EXCLUSIVE,
    };
    if (vkCreateBuffer(vk->device, &bci, NULL, out_buf) != VK_SUCCESS) return 0;

    VkMemoryRequirements req;
    vkGetBufferMemoryRequirements(vk->device, *out_buf, &req);
    uint32_t mem_idx = find_memory_type(vk->phys_dev, req.memoryTypeBits, props);
    if (mem_idx == UINT32_MAX) {
        vkDestroyBuffer(vk->device, *out_buf, NULL);
        return 0;
    }

    VkMemoryAllocateInfo mai = {
        .sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
        .allocationSize = req.size,
        .memoryTypeIndex = mem_idx,
    };
    if (vkAllocateMemory(vk->device, &mai, NULL, out_mem) != VK_SUCCESS) {
        vkDestroyBuffer(vk->device, *out_buf, NULL);
        return 0;
    }
    vkBindBufferMemory(vk->device, *out_buf, *out_mem, 0);
    return 1;
}

static int ensure_instance_buffer(
    VkBackend* vk,
    VkBuffer* buf,
    VkDeviceMemory* mem,
    void** mapped,
    uint32_t* cap,
    uint32_t needed,
    size_t elem_size
) {
    if (needed <= *cap && *buf != VK_NULL_HANDLE) return 1;

    uint32_t new_cap = (*cap == 0) ? INITIAL_INSTANCE_CAP : *cap;
    while (new_cap < needed) new_cap *= 2;

    if (*buf != VK_NULL_HANDLE) {
        vkDeviceWaitIdle(vk->device);
        if (*mapped) vkUnmapMemory(vk->device, *mem);
        vkDestroyBuffer(vk->device, *buf, NULL);
        vkFreeMemory(vk->device, *mem, NULL);
        *buf = VK_NULL_HANDLE;
        *mem = VK_NULL_HANDLE;
        *mapped = NULL;
    }

    VkDeviceSize sz = (VkDeviceSize)new_cap * (VkDeviceSize)elem_size;
    if (!create_buffer(
            vk,
            sz,
            VK_BUFFER_USAGE_VERTEX_BUFFER_BIT,
            VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
            buf,
            mem
        )) {
        return 0;
    }
    if (vkMapMemory(vk->device, *mem, 0, sz, 0, mapped) != VK_SUCCESS) {
        return 0;
    }
    *cap = new_cap;
    return 1;
}

static VkShaderModule create_shader_module(VkDevice dev, const uint8_t* code, uint32_t len) {
    VkShaderModuleCreateInfo ci = {
        .sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
        .codeSize = len,
        .pCode = (const uint32_t*)code,
    };
    VkShaderModule mod = VK_NULL_HANDLE;
    if (vkCreateShaderModule(dev, &ci, NULL, &mod) != VK_SUCCESS) return VK_NULL_HANDLE;
    return mod;
}

static void destroy_swapchain(VkBackend* vk) {
    if (!vk->device) return;
    if (vk->framebuffers) {
        for (uint32_t i = 0; i < vk->swapchain_image_count; i++) {
            if (vk->framebuffers[i]) vkDestroyFramebuffer(vk->device, vk->framebuffers[i], NULL);
        }
        free(vk->framebuffers);
        vk->framebuffers = NULL;
    }
    if (vk->swapchain_views) {
        for (uint32_t i = 0; i < vk->swapchain_image_count; i++) {
            if (vk->swapchain_views[i]) vkDestroyImageView(vk->device, vk->swapchain_views[i], NULL);
        }
        free(vk->swapchain_views);
        vk->swapchain_views = NULL;
    }
    free(vk->swapchain_images);
    vk->swapchain_images = NULL;
    vk->swapchain_image_count = 0;

    if (vk->swapchain) {
        vkDestroySwapchainKHR(vk->device, vk->swapchain, NULL);
        vk->swapchain = VK_NULL_HANDLE;
    }
}

static int create_swapchain(VkBackend* vk, char* err_buf, int err_cap) {
    VkSurfaceCapabilitiesKHR caps;
    if (vkGetPhysicalDeviceSurfaceCapabilitiesKHR(vk->phys_dev, vk->surface, &caps) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkGetPhysicalDeviceSurfaceCapabilitiesKHR failed");
        return 0;
    }

    uint32_t fmt_count = 0;
    vkGetPhysicalDeviceSurfaceFormatsKHR(vk->phys_dev, vk->surface, &fmt_count, NULL);
    if (fmt_count == 0) {
        snprintf(err_buf, (size_t)err_cap, "No Vulkan surface formats available");
        return 0;
    }
    VkSurfaceFormatKHR* fmts = (VkSurfaceFormatKHR*)malloc(sizeof(VkSurfaceFormatKHR) * fmt_count);
    vkGetPhysicalDeviceSurfaceFormatsKHR(vk->phys_dev, vk->surface, &fmt_count, fmts);

    VkSurfaceFormatKHR chosen = fmts[0];
    for (uint32_t i = 0; i < fmt_count; i++) {
        if (fmts[i].format == VK_FORMAT_B8G8R8A8_UNORM || fmts[i].format == VK_FORMAT_R8G8B8A8_UNORM) {
            chosen = fmts[i];
            break;
        }
    }
    free(fmts);
    vk->swapchain_format = chosen.format;

    VkExtent2D extent = {
        .width = vk->target_w > 0 ? vk->target_w : 1200,
        .height = vk->target_h > 0 ? vk->target_h : 760,
    };
    if (caps.currentExtent.width != UINT32_MAX) {
        extent = caps.currentExtent;
    } else {
        if (extent.width < caps.minImageExtent.width) extent.width = caps.minImageExtent.width;
        if (extent.width > caps.maxImageExtent.width) extent.width = caps.maxImageExtent.width;
        if (extent.height < caps.minImageExtent.height) extent.height = caps.minImageExtent.height;
        if (extent.height > caps.maxImageExtent.height) extent.height = caps.maxImageExtent.height;
    }
    if (extent.width == 0) extent.width = 1;
    if (extent.height == 0) extent.height = 1;
    vk->swapchain_extent = extent;

    uint32_t img_count = caps.minImageCount + 1;
    if (caps.maxImageCount > 0 && img_count > caps.maxImageCount) {
        img_count = caps.maxImageCount;
    }

    VkSwapchainCreateInfoKHR sci = {
        .sType = VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR,
        .surface = vk->surface,
        .minImageCount = img_count,
        .imageFormat = chosen.format,
        .imageColorSpace = chosen.colorSpace,
        .imageExtent = extent,
        .imageArrayLayers = 1,
        .imageUsage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT,
        .imageSharingMode = VK_SHARING_MODE_EXCLUSIVE,
        .preTransform = caps.currentTransform,
        .compositeAlpha = (caps.supportedCompositeAlpha & VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR)
                              ? VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR
                              : VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR,
        .presentMode = VK_PRESENT_MODE_FIFO_KHR,
        .clipped = VK_TRUE,
        .oldSwapchain = VK_NULL_HANDLE,
    };

    if (vkCreateSwapchainKHR(vk->device, &sci, NULL, &vk->swapchain) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreateSwapchainKHR failed");
        return 0;
    }

    vkGetSwapchainImagesKHR(vk->device, vk->swapchain, &vk->swapchain_image_count, NULL);
    vk->swapchain_images = (VkImage*)malloc(sizeof(VkImage) * vk->swapchain_image_count);
    vk->swapchain_views = (VkImageView*)calloc(vk->swapchain_image_count, sizeof(VkImageView));
    vk->framebuffers = (VkFramebuffer*)calloc(vk->swapchain_image_count, sizeof(VkFramebuffer));
    vkGetSwapchainImagesKHR(vk->device, vk->swapchain, &vk->swapchain_image_count, vk->swapchain_images);

    for (uint32_t i = 0; i < vk->swapchain_image_count; i++) {
        VkImageViewCreateInfo ivci = {
            .sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
            .image = vk->swapchain_images[i],
            .viewType = VK_IMAGE_VIEW_TYPE_2D,
            .format = vk->swapchain_format,
            .subresourceRange = {
                .aspectMask = VK_IMAGE_ASPECT_COLOR_BIT,
                .baseMipLevel = 0,
                .levelCount = 1,
                .baseArrayLayer = 0,
                .layerCount = 1,
            },
        };
        if (vkCreateImageView(vk->device, &ivci, NULL, &vk->swapchain_views[i]) != VK_SUCCESS) {
            snprintf(err_buf, (size_t)err_cap, "vkCreateImageView failed");
            return 0;
        }
    }

    if (vk->render_pass == VK_NULL_HANDLE) {
        VkAttachmentDescription color_att = {
            .format = vk->swapchain_format,
            .samples = VK_SAMPLE_COUNT_1_BIT,
            .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR,
            .storeOp = VK_ATTACHMENT_STORE_OP_STORE,
            .stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE,
            .stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE,
            .initialLayout = VK_IMAGE_LAYOUT_UNDEFINED,
            .finalLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
        };
        VkAttachmentReference color_ref = {
            .attachment = 0,
            .layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
        };
        VkSubpassDescription subpass = {
            .pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS,
            .colorAttachmentCount = 1,
            .pColorAttachments = &color_ref,
        };
        VkSubpassDependency dep = {
            .srcSubpass = VK_SUBPASS_EXTERNAL,
            .dstSubpass = 0,
            .srcStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
            .srcAccessMask = 0,
            .dstStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
            .dstAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
        };
        VkRenderPassCreateInfo rpci = {
            .sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO,
            .attachmentCount = 1,
            .pAttachments = &color_att,
            .subpassCount = 1,
            .pSubpasses = &subpass,
            .dependencyCount = 1,
            .pDependencies = &dep,
        };
        if (vkCreateRenderPass(vk->device, &rpci, NULL, &vk->render_pass) != VK_SUCCESS) {
            snprintf(err_buf, (size_t)err_cap, "vkCreateRenderPass failed");
            return 0;
        }
    }

    for (uint32_t i = 0; i < vk->swapchain_image_count; i++) {
        VkFramebufferCreateInfo fbci = {
            .sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO,
            .renderPass = vk->render_pass,
            .attachmentCount = 1,
            .pAttachments = &vk->swapchain_views[i],
            .width = extent.width,
            .height = extent.height,
            .layers = 1,
        };
        if (vkCreateFramebuffer(vk->device, &fbci, NULL, &vk->framebuffers[i]) != VK_SUCCESS) {
            snprintf(err_buf, (size_t)err_cap, "vkCreateFramebuffer failed");
            return 0;
        }
    }

    vk->needs_recreate = 0;
    return 1;
}

static int create_pipelines(VkBackend* vk, const OpenFilesShaderBlobs* shaders, char* err_buf, int err_cap) {
    VkDescriptorSetLayoutBinding binding = {
        .binding = 0,
        .descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
        .descriptorCount = 1,
        .stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT,
    };
    VkDescriptorSetLayoutCreateInfo dslci = {
        .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
        .bindingCount = 1,
        .pBindings = &binding,
    };
    if (vkCreateDescriptorSetLayout(vk->device, &dslci, NULL, &vk->tex_desc_layout) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreateDescriptorSetLayout failed");
        return 0;
    }

    VkPushConstantRange pcr = {
        .stageFlags = VK_SHADER_STAGE_VERTEX_BIT,
        .offset = 0,
        .size = sizeof(float) * 2,
    };

    VkPipelineLayoutCreateInfo rplci = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
        .setLayoutCount = 0,
        .pushConstantRangeCount = 1,
        .pPushConstantRanges = &pcr,
    };
    if (vkCreatePipelineLayout(vk->device, &rplci, NULL, &vk->rect_pipe_layout) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreatePipelineLayout (rect) failed");
        return 0;
    }

    VkPipelineLayoutCreateInfo tplci = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
        .setLayoutCount = 1,
        .pSetLayouts = &vk->tex_desc_layout,
        .pushConstantRangeCount = 1,
        .pPushConstantRanges = &pcr,
    };
    if (vkCreatePipelineLayout(vk->device, &tplci, NULL, &vk->tex_pipe_layout) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreatePipelineLayout (tex) failed");
        return 0;
    }

    VkShaderModule rv = create_shader_module(vk->device, shaders->rect_vert, shaders->rect_vert_len);
    VkShaderModule rf = create_shader_module(vk->device, shaders->rect_frag, shaders->rect_frag_len);
    VkShaderModule tv = create_shader_module(vk->device, shaders->tex_vert, shaders->tex_vert_len);
    VkShaderModule tf = create_shader_module(vk->device, shaders->tex_frag, shaders->tex_frag_len);
    if (!rv || !rf || !tv || !tf) {
        if (rv) vkDestroyShaderModule(vk->device, rv, NULL);
        if (rf) vkDestroyShaderModule(vk->device, rf, NULL);
        if (tv) vkDestroyShaderModule(vk->device, tv, NULL);
        if (tf) vkDestroyShaderModule(vk->device, tf, NULL);
        snprintf(err_buf, (size_t)err_cap, "Failed to create SPIR-V shader modules");
        return 0;
    }

    VkPipelineInputAssemblyStateCreateInfo ia = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
        .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,
    };
    VkPipelineViewportStateCreateInfo vp = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,
        .viewportCount = 1,
        .scissorCount = 1,
    };
    VkPipelineRasterizationStateCreateInfo rast = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,
        .polygonMode = VK_POLYGON_MODE_FILL,
        .cullMode = VK_CULL_MODE_NONE,
        .frontFace = VK_FRONT_FACE_CLOCKWISE,
        .lineWidth = 1.0f,
    };
    VkPipelineMultisampleStateCreateInfo ms = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,
        .rasterizationSamples = VK_SAMPLE_COUNT_1_BIT,
    };
    VkPipelineColorBlendAttachmentState cba = {
        .blendEnable = VK_TRUE,
        .srcColorBlendFactor = VK_BLEND_FACTOR_SRC_ALPHA,
        .dstColorBlendFactor = VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
        .colorBlendOp = VK_BLEND_OP_ADD,
        .srcAlphaBlendFactor = VK_BLEND_FACTOR_ONE,
        .dstAlphaBlendFactor = VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
        .alphaBlendOp = VK_BLEND_OP_ADD,
        .colorWriteMask = VK_COLOR_COMPONENT_R_BIT | VK_COLOR_COMPONENT_G_BIT | VK_COLOR_COMPONENT_B_BIT | VK_COLOR_COMPONENT_A_BIT,
    };
    VkPipelineColorBlendStateCreateInfo cb = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
        .attachmentCount = 1,
        .pAttachments = &cba,
    };
    VkDynamicState dyn_states[] = { VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR };
    VkPipelineDynamicStateCreateInfo dyn = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
        .dynamicStateCount = 2,
        .pDynamicStates = dyn_states,
    };

    // Rect pipeline vertex input (5 vec4s per instance)
    VkVertexInputBindingDescription rect_bind = {
        .binding = 0,
        .stride = sizeof(RectInstance),
        .inputRate = VK_VERTEX_INPUT_RATE_INSTANCE,
    };
    VkVertexInputAttributeDescription rect_attrs[5] = {
        { 0, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(RectInstance, rect) },
        { 1, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(RectInstance, fill) },
        { 2, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(RectInstance, border) },
        { 3, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(RectInstance, params) },
        { 4, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(RectInstance, clip) },
    };
    VkPipelineVertexInputStateCreateInfo rect_vi = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO,
        .vertexBindingDescriptionCount = 1,
        .pVertexBindingDescriptions = &rect_bind,
        .vertexAttributeDescriptionCount = 5,
        .pVertexAttributeDescriptions = rect_attrs,
    };

    VkPipelineShaderStageCreateInfo rect_stages[2] = {
        { .sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = rv, .pName = "main" },
        { .sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .module = rf, .pName = "main" },
    };
    VkGraphicsPipelineCreateInfo rect_gpci = {
        .sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,
        .stageCount = 2,
        .pStages = rect_stages,
        .pVertexInputState = &rect_vi,
        .pInputAssemblyState = &ia,
        .pViewportState = &vp,
        .pRasterizationState = &rast,
        .pMultisampleState = &ms,
        .pColorBlendState = &cb,
        .pDynamicState = &dyn,
        .layout = vk->rect_pipe_layout,
        .renderPass = vk->render_pass,
        .subpass = 0,
    };
    if (vkCreateGraphicsPipelines(vk->device, VK_NULL_HANDLE, 1, &rect_gpci, NULL, &vk->rect_pipeline) != VK_SUCCESS) {
        vkDestroyShaderModule(vk->device, rv, NULL);
        vkDestroyShaderModule(vk->device, rf, NULL);
        vkDestroyShaderModule(vk->device, tv, NULL);
        vkDestroyShaderModule(vk->device, tf, NULL);
        snprintf(err_buf, (size_t)err_cap, "vkCreateGraphicsPipelines (rect) failed");
        return 0;
    }

    // Tex pipeline vertex input (5 vec4s per instance)
    VkVertexInputBindingDescription tex_bind = {
        .binding = 0,
        .stride = sizeof(TexInstance),
        .inputRate = VK_VERTEX_INPUT_RATE_INSTANCE,
    };
    VkVertexInputAttributeDescription tex_attrs[5] = {
        { 0, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(TexInstance, rect) },
        { 1, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(TexInstance, uv) },
        { 2, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(TexInstance, tint) },
        { 3, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(TexInstance, params) },
        { 4, 0, VK_FORMAT_R32G32B32A32_SFLOAT, offsetof(TexInstance, clip) },
    };
    VkPipelineVertexInputStateCreateInfo tex_vi = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO,
        .vertexBindingDescriptionCount = 1,
        .pVertexBindingDescriptions = &tex_bind,
        .vertexAttributeDescriptionCount = 5,
        .pVertexAttributeDescriptions = tex_attrs,
    };
    VkPipelineShaderStageCreateInfo tex_stages[2] = {
        { .sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = tv, .pName = "main" },
        { .sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .module = tf, .pName = "main" },
    };
    VkGraphicsPipelineCreateInfo tex_gpci = {
        .sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,
        .stageCount = 2,
        .pStages = tex_stages,
        .pVertexInputState = &tex_vi,
        .pInputAssemblyState = &ia,
        .pViewportState = &vp,
        .pRasterizationState = &rast,
        .pMultisampleState = &ms,
        .pColorBlendState = &cb,
        .pDynamicState = &dyn,
        .layout = vk->tex_pipe_layout,
        .renderPass = vk->render_pass,
        .subpass = 0,
    };
    VkResult res = vkCreateGraphicsPipelines(vk->device, VK_NULL_HANDLE, 1, &tex_gpci, NULL, &vk->tex_pipeline);

    vkDestroyShaderModule(vk->device, rv, NULL);
    vkDestroyShaderModule(vk->device, rf, NULL);
    vkDestroyShaderModule(vk->device, tv, NULL);
    vkDestroyShaderModule(vk->device, tf, NULL);

    if (res != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreateGraphicsPipelines (tex) failed");
        return 0;
    }
    return 1;
}

VkBackend* vk_backend_create(
    struct wl_display* display,
    struct wl_surface* surface,
    uint32_t fb_width,
    uint32_t fb_height,
    const OpenFilesShaderBlobs* shaders,
    char* err_buf,
    int err_cap
) {
    VkBackend* vk = (VkBackend*)calloc(1, sizeof(VkBackend));
    if (!vk) {
        snprintf(err_buf, (size_t)err_cap, "Out of memory allocating VkBackend");
        return NULL;
    }
    vk->target_w = fb_width;
    vk->target_h = fb_height;

    const char* inst_exts[] = {
        VK_KHR_SURFACE_EXTENSION_NAME,
        VK_KHR_WAYLAND_SURFACE_EXTENSION_NAME,
    };
    VkApplicationInfo app_info = {
        .sType = VK_STRUCTURE_TYPE_APPLICATION_INFO,
        .pApplicationName = "OpenFiles",
        .applicationVersion = VK_MAKE_VERSION(0, 1, 0),
        .pEngineName = "OpenFilesVK",
        .engineVersion = VK_MAKE_VERSION(0, 1, 0),
        .apiVersion = VK_API_VERSION_1_2,
    };
    VkInstanceCreateInfo ici = {
        .sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        .pApplicationInfo = &app_info,
        .enabledExtensionCount = 2,
        .ppEnabledExtensionNames = inst_exts,
    };
    if (vkCreateInstance(&ici, NULL, &vk->instance) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreateInstance failed (check Vulkan ICD driver on CachyOS)");
        vk_backend_destroy(vk);
        return NULL;
    }

    VkWaylandSurfaceCreateInfoKHR wsci = {
        .sType = VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR,
        .display = display,
        .surface = surface,
    };
    if (vkCreateWaylandSurfaceKHR(vk->instance, &wsci, NULL, &vk->surface) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreateWaylandSurfaceKHR failed");
        vk_backend_destroy(vk);
        return NULL;
    }

    uint32_t dev_count = 0;
    vkEnumeratePhysicalDevices(vk->instance, &dev_count, NULL);
    if (dev_count == 0) {
        snprintf(err_buf, (size_t)err_cap, "No Vulkan physical GPUs found");
        vk_backend_destroy(vk);
        return NULL;
    }
    VkPhysicalDevice* devs = (VkPhysicalDevice*)malloc(sizeof(VkPhysicalDevice) * dev_count);
    vkEnumeratePhysicalDevices(vk->instance, &dev_count, devs);

    int best_score = -1;
    for (uint32_t i = 0; i < dev_count; i++) {
        uint32_t qf_count = 0;
        vkGetPhysicalDeviceQueueFamilyProperties(devs[i], &qf_count, NULL);
        VkQueueFamilyProperties* qfs = (VkQueueFamilyProperties*)malloc(sizeof(VkQueueFamilyProperties) * qf_count);
        vkGetPhysicalDeviceQueueFamilyProperties(devs[i], &qf_count, qfs);

        uint32_t chosen_qf = UINT32_MAX;
        for (uint32_t q = 0; q < qf_count; q++) {
            VkBool32 present_ok = VK_FALSE;
            vkGetPhysicalDeviceSurfaceSupportKHR(devs[i], q, vk->surface, &present_ok);
            if ((qfs[q].queueFlags & VK_QUEUE_GRAPHICS_BIT) && present_ok) {
                chosen_qf = q;
                break;
            }
        }
        free(qfs);
        if (chosen_qf == UINT32_MAX) continue;

        VkPhysicalDeviceProperties props;
        vkGetPhysicalDeviceProperties(devs[i], &props);
        int score = 10;
        if (props.deviceType == VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU) score = 100;
        else if (props.deviceType == VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU) score = 60;

        if (score > best_score) {
            best_score = score;
            vk->phys_dev = devs[i];
            vk->graphics_family = chosen_qf;
            snprintf(vk->gpu_name, sizeof(vk->gpu_name), "%s", props.deviceName);
        }
    }
    free(devs);

    if (vk->phys_dev == VK_NULL_HANDLE) {
        snprintf(err_buf, (size_t)err_cap, "No Vulkan GPU supports Wayland presentation");
        vk_backend_destroy(vk);
        return NULL;
    }

    float q_prio = 1.0f;
    VkDeviceQueueCreateInfo qci = {
        .sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
        .queueFamilyIndex = vk->graphics_family,
        .queueCount = 1,
        .pQueuePriorities = &q_prio,
    };
    const char* dev_exts[] = { VK_KHR_SWAPCHAIN_EXTENSION_NAME };
    VkDeviceCreateInfo dci = {
        .sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
        .queueCreateInfoCount = 1,
        .pQueueCreateInfos = &qci,
        .enabledExtensionCount = 1,
        .ppEnabledExtensionNames = dev_exts,
    };
    if (vkCreateDevice(vk->phys_dev, &dci, NULL, &vk->device) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreateDevice failed");
        vk_backend_destroy(vk);
        return NULL;
    }
    vkGetDeviceQueue(vk->device, vk->graphics_family, 0, &vk->graphics_queue);

    if (!create_swapchain(vk, err_buf, err_cap)) {
        vk_backend_destroy(vk);
        return NULL;
    }

    VkCommandPoolCreateInfo cpci = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
        .flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT,
        .queueFamilyIndex = vk->graphics_family,
    };
    if (vkCreateCommandPool(vk->device, &cpci, NULL, &vk->cmd_pool) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreateCommandPool failed");
        vk_backend_destroy(vk);
        return NULL;
    }

    VkDescriptorPoolSize dps = {
        .type = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
        .descriptorCount = MAX_TEXTURES,
    };
    VkDescriptorPoolCreateInfo dpci = {
        .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
        .flags = VK_DESCRIPTOR_POOL_CREATE_FREE_DESCRIPTOR_SET_BIT,
        .maxSets = MAX_TEXTURES,
        .poolSizeCount = 1,
        .pPoolSizes = &dps,
    };
    if (vkCreateDescriptorPool(vk->device, &dpci, NULL, &vk->desc_pool) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreateDescriptorPool failed");
        vk_backend_destroy(vk);
        return NULL;
    }

    VkSamplerCreateInfo smpci = {
        .sType = VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO,
        .magFilter = VK_FILTER_LINEAR,
        .minFilter = VK_FILTER_LINEAR,
        .mipmapMode = VK_SAMPLER_MIPMAP_MODE_LINEAR,
        .addressModeU = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
        .addressModeV = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
        .addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
    };
    if (vkCreateSampler(vk->device, &smpci, NULL, &vk->sampler_linear) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkCreateSampler failed");
        vk_backend_destroy(vk);
        return NULL;
    }

    if (!create_pipelines(vk, shaders, err_buf, err_cap)) {
        vk_backend_destroy(vk);
        return NULL;
    }

    for (uint32_t i = 0; i < MAX_FRAMES_IN_FLIGHT; i++) {
        VkCommandBufferAllocateInfo cbai = {
            .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
            .commandPool = vk->cmd_pool,
            .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY,
            .commandBufferCount = 1,
        };
        vkAllocateCommandBuffers(vk->device, &cbai, &vk->frames[i].cmd_buf);

        VkSemaphoreCreateInfo smci = { .sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO };
        VkFenceCreateInfo fci = {
            .sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO,
            .flags = VK_FENCE_CREATE_SIGNALED_BIT,
        };
        vkCreateSemaphore(vk->device, &smci, NULL, &vk->frames[i].image_available);
        vkCreateSemaphore(vk->device, &smci, NULL, &vk->frames[i].render_finished);
        vkCreateFence(vk->device, &fci, NULL, &vk->frames[i].in_flight);
    }

    return vk;
}

void vk_backend_destroy(VkBackend* vk) {
    if (!vk) return;
    if (vk->device) {
        vkDeviceWaitIdle(vk->device);

        for (uint32_t i = 0; i < MAX_TEXTURES; i++) {
            if (vk->textures[i].in_use) {
                vk_backend_free_texture(vk, i + 1);
            }
        }
        for (uint32_t i = 0; i < MAX_FRAMES_IN_FLIGHT; i++) {
            FrameSync* f = &vk->frames[i];
            if (f->rect_mapped) vkUnmapMemory(vk->device, f->rect_mem);
            if (f->rect_buf) vkDestroyBuffer(vk->device, f->rect_buf, NULL);
            if (f->rect_mem) vkFreeMemory(vk->device, f->rect_mem, NULL);
            if (f->tex_mapped) vkUnmapMemory(vk->device, f->tex_mem);
            if (f->tex_buf) vkDestroyBuffer(vk->device, f->tex_buf, NULL);
            if (f->tex_mem) vkFreeMemory(vk->device, f->tex_mem, NULL);
            if (f->image_available) vkDestroySemaphore(vk->device, f->image_available, NULL);
            if (f->render_finished) vkDestroySemaphore(vk->device, f->render_finished, NULL);
            if (f->in_flight) vkDestroyFence(vk->device, f->in_flight, NULL);
        }

        destroy_swapchain(vk);
        if (vk->rect_pipeline) vkDestroyPipeline(vk->device, vk->rect_pipeline, NULL);
        if (vk->rect_pipe_layout) vkDestroyPipelineLayout(vk->device, vk->rect_pipe_layout, NULL);
        if (vk->tex_pipeline) vkDestroyPipeline(vk->device, vk->tex_pipeline, NULL);
        if (vk->tex_pipe_layout) vkDestroyPipelineLayout(vk->device, vk->tex_pipe_layout, NULL);
        if (vk->sampler_linear) vkDestroySampler(vk->device, vk->sampler_linear, NULL);
        if (vk->tex_desc_layout) vkDestroyDescriptorSetLayout(vk->device, vk->tex_desc_layout, NULL);
        if (vk->desc_pool) vkDestroyDescriptorPool(vk->device, vk->desc_pool, NULL);
        if (vk->cmd_pool) vkDestroyCommandPool(vk->device, vk->cmd_pool, NULL);
        if (vk->render_pass) vkDestroyRenderPass(vk->device, vk->render_pass, NULL);
        vkDestroyDevice(vk->device, NULL);
    }
    if (vk->surface) vkDestroySurfaceKHR(vk->instance, vk->surface, NULL);
    if (vk->instance) vkDestroyInstance(vk->instance, NULL);
    free(vk);
}

void vk_backend_notify_resize(VkBackend* vk, uint32_t fb_width, uint32_t fb_height) {
    if (!vk) return;
    vk->target_w = fb_width;
    vk->target_h = fb_height;
    vk->needs_recreate = 1;
}

static int upload_image_data(
    VkBackend* vk,
    GpuTexture* tex,
    uint32_t width,
    uint32_t height,
    const uint8_t* pixels,
    int is_alpha_only
) {
    VkFormat fmt = is_alpha_only ? VK_FORMAT_R8_UNORM : VK_FORMAT_R8G8B8A8_UNORM;
    VkDeviceSize byte_size = (VkDeviceSize)width * (VkDeviceSize)height * (is_alpha_only ? 1 : 4);

    VkBuffer staging_buf = VK_NULL_HANDLE;
    VkDeviceMemory staging_mem = VK_NULL_HANDLE;
    if (!create_buffer(
            vk,
            byte_size,
            VK_BUFFER_USAGE_TRANSFER_SRC_BIT,
            VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
            &staging_buf,
            &staging_mem
        )) {
        return 0;
    }

    void* dst = NULL;
    vkMapMemory(vk->device, staging_mem, 0, byte_size, 0, &dst);
    memcpy(dst, pixels, (size_t)byte_size);
    vkUnmapMemory(vk->device, staging_mem);

    // Recreate image only if dimensions or format changed
    if (tex->image == VK_NULL_HANDLE || tex->width != width || tex->height != height || tex->is_alpha_only != is_alpha_only) {
        vkDeviceWaitIdle(vk->device);
        if (tex->view) vkDestroyImageView(vk->device, tex->view, NULL);
        if (tex->image) vkDestroyImage(vk->device, tex->image, NULL);
        if (tex->memory) vkFreeMemory(vk->device, tex->memory, NULL);

        VkImageCreateInfo ici = {
            .sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
            .imageType = VK_IMAGE_TYPE_2D,
            .format = fmt,
            .extent = { width, height, 1 },
            .mipLevels = 1,
            .arrayLayers = 1,
            .samples = VK_SAMPLE_COUNT_1_BIT,
            .tiling = VK_IMAGE_TILING_OPTIMAL,
            .usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_SAMPLED_BIT,
            .sharingMode = VK_SHARING_MODE_EXCLUSIVE,
            .initialLayout = VK_IMAGE_LAYOUT_UNDEFINED,
        };
        if (vkCreateImage(vk->device, &ici, NULL, &tex->image) != VK_SUCCESS) {
            vkDestroyBuffer(vk->device, staging_buf, NULL);
            vkFreeMemory(vk->device, staging_mem, NULL);
            return 0;
        }
        VkMemoryRequirements req;
        vkGetImageMemoryRequirements(vk->device, tex->image, &req);
        uint32_t mem_idx = find_memory_type(vk->phys_dev, req.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT);
        VkMemoryAllocateInfo mai = {
            .sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
            .allocationSize = req.size,
            .memoryTypeIndex = mem_idx,
        };
        vkAllocateMemory(vk->device, &mai, NULL, &tex->memory);
        vkBindImageMemory(vk->device, tex->image, tex->memory, 0);

        VkImageViewCreateInfo ivci = {
            .sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
            .image = tex->image,
            .viewType = VK_IMAGE_VIEW_TYPE_2D,
            .format = fmt,
            .subresourceRange = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 },
        };
        vkCreateImageView(vk->device, &ivci, NULL, &tex->view);

        if (tex->desc_set == VK_NULL_HANDLE) {
            VkDescriptorSetAllocateInfo dsai = {
                .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
                .descriptorPool = vk->desc_pool,
                .descriptorSetCount = 1,
                .pSetLayouts = &vk->tex_desc_layout,
            };
            vkAllocateDescriptorSets(vk->device, &dsai, &tex->desc_set);
        }

        VkDescriptorImageInfo dii = {
            .sampler = vk->sampler_linear,
            .imageView = tex->view,
            .imageLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        };
        VkWriteDescriptorSet wds = {
            .sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
            .dstSet = tex->desc_set,
            .dstBinding = 0,
            .descriptorCount = 1,
            .descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            .pImageInfo = &dii,
        };
        vkUpdateDescriptorSets(vk->device, 1, &wds, 0, NULL);

        tex->width = width;
        tex->height = height;
        tex->is_alpha_only = is_alpha_only;
    }

    // One-shot upload command buffer
    VkCommandBufferAllocateInfo cbai = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
        .commandPool = vk->cmd_pool,
        .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY,
        .commandBufferCount = 1,
    };
    VkCommandBuffer cmd = VK_NULL_HANDLE;
    vkAllocateCommandBuffers(vk->device, &cbai, &cmd);

    VkCommandBufferBeginInfo cbbi = {
        .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
        .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
    };
    vkBeginCommandBuffer(cmd, &cbbi);

    VkImageMemoryBarrier to_dst = {
        .sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
        .srcAccessMask = 0,
        .dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT,
        .oldLayout = VK_IMAGE_LAYOUT_UNDEFINED,
        .newLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
        .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
        .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
        .image = tex->image,
        .subresourceRange = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 },
    };
    vkCmdPipelineBarrier(
        cmd,
        VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,
        VK_PIPELINE_STAGE_TRANSFER_BIT,
        0, 0, NULL, 0, NULL, 1, &to_dst
    );

    VkBufferImageCopy region = {
        .imageSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 },
        .imageExtent = { width, height, 1 },
    };
    vkCmdCopyBufferToImage(cmd, staging_buf, tex->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);

    VkImageMemoryBarrier to_read = {
        .sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
        .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT,
        .dstAccessMask = VK_ACCESS_SHADER_READ_BIT,
        .oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
        .newLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
        .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
        .image = tex->image,
        .subresourceRange = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 },
    };
    vkCmdPipelineBarrier(
        cmd,
        VK_PIPELINE_STAGE_TRANSFER_BIT,
        VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,
        0, 0, NULL, 0, NULL, 1, &to_read
    );

    vkEndCommandBuffer(cmd);

    VkSubmitInfo si = {
        .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO,
        .commandBufferCount = 1,
        .pCommandBuffers = &cmd,
    };
    vkQueueSubmit(vk->graphics_queue, 1, &si, VK_NULL_HANDLE);
    vkQueueWaitIdle(vk->graphics_queue);

    vkFreeCommandBuffers(vk->device, vk->cmd_pool, 1, &cmd);
    vkDestroyBuffer(vk->device, staging_buf, NULL);
    vkFreeMemory(vk->device, staging_mem, NULL);
    return 1;
}

uint32_t vk_backend_upload_texture(
    VkBackend* vk,
    uint32_t slot,
    uint32_t width,
    uint32_t height,
    const uint8_t* pixels,
    int is_alpha_only
) {
    if (!vk || !pixels || width == 0 || height == 0) return 0;

    uint32_t idx = UINT32_MAX;
    if (slot > 0 && slot <= MAX_TEXTURES) {
        idx = slot - 1;
    } else {
        for (uint32_t i = 0; i < MAX_TEXTURES; i++) {
            if (!vk->textures[i].in_use) {
                idx = i;
                break;
            }
        }
    }
    if (idx == UINT32_MAX) return 0;

    GpuTexture* tex = &vk->textures[idx];
    tex->in_use = 1;
    if (!upload_image_data(vk, tex, width, height, pixels, is_alpha_only)) {
        tex->in_use = 0;
        return 0;
    }
    return idx + 1;
}

void vk_backend_free_texture(VkBackend* vk, uint32_t slot) {
    if (!vk || slot == 0 || slot > MAX_TEXTURES) return;
    GpuTexture* tex = &vk->textures[slot - 1];
    if (!tex->in_use) return;
    vkDeviceWaitIdle(vk->device);
    if (tex->desc_set) vkFreeDescriptorSets(vk->device, vk->desc_pool, 1, &tex->desc_set);
    if (tex->view) vkDestroyImageView(vk->device, tex->view, NULL);
    if (tex->image) vkDestroyImage(vk->device, tex->image, NULL);
    if (tex->memory) vkFreeMemory(vk->device, tex->memory, NULL);
    memset(tex, 0, sizeof(*tex));
}

int vk_backend_render_frame(
    VkBackend* vk,
    float bg_r,
    float bg_g,
    float bg_b,
    float logical_w,
    float logical_h,
    float scale,
    const OpenFilesDrawCmd* cmds,
    uint32_t cmd_count,
    char* err_buf,
    int err_cap
) {
    if (!vk) return 0;

    if (vk->needs_recreate) {
        vkDeviceWaitIdle(vk->device);
        destroy_swapchain(vk);
        if (!create_swapchain(vk, err_buf, err_cap)) return 0;
    }

    FrameSync* f = &vk->frames[vk->current_frame];
    vkWaitForFences(vk->device, 1, &f->in_flight, VK_TRUE, UINT64_MAX);

    uint32_t img_idx = 0;
    VkResult acq = vkAcquireNextImageKHR(vk->device, vk->swapchain, UINT64_MAX, f->image_available, VK_NULL_HANDLE, &img_idx);
    if (acq == VK_ERROR_OUT_OF_DATE_KHR) {
        vkDeviceWaitIdle(vk->device);
        destroy_swapchain(vk);
        if (!create_swapchain(vk, err_buf, err_cap)) return 0;
        return 1;
    } else if (acq != VK_SUCCESS && acq != VK_SUBOPTIMAL_KHR) {
        snprintf(err_buf, (size_t)err_cap, "vkAcquireNextImageKHR failed");
        return 0;
    }

    // Count rect & tex instances
    uint32_t total_rects = 0;
    uint32_t total_texs = 0;
    for (uint32_t i = 0; i < cmd_count; i++) {
        if (cmds[i].kind == OF_DRAW_RECT) total_rects++;
        else total_texs++;
    }

    if (total_rects > 0 && !ensure_instance_buffer(vk, &f->rect_buf, &f->rect_mem, &f->rect_mapped, &f->rect_cap, total_rects, sizeof(RectInstance))) {
        snprintf(err_buf, (size_t)err_cap, "Failed to resize Vulkan rect instance buffer");
        return 0;
    }
    if (total_texs > 0 && !ensure_instance_buffer(vk, &f->tex_buf, &f->tex_mem, &f->tex_mapped, &f->tex_cap, total_texs, sizeof(TexInstance))) {
        snprintf(err_buf, (size_t)err_cap, "Failed to resize Vulkan tex instance buffer");
        return 0;
    }

    RectInstance* rect_dst = (RectInstance*)f->rect_mapped;
    TexInstance* tex_dst = (TexInstance*)f->tex_mapped;

    vkResetFences(vk->device, 1, &f->in_flight);
    vkResetCommandBuffer(f->cmd_buf, 0);

    VkCommandBufferBeginInfo cbbi = { .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO };
    vkBeginCommandBuffer(f->cmd_buf, &cbbi);

    VkClearValue clear_val = { .color = { .float32 = { bg_r, bg_g, bg_b, 1.0f } } };
    VkRenderPassBeginInfo rpbi = {
        .sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO,
        .renderPass = vk->render_pass,
        .framebuffer = vk->framebuffers[img_idx],
        .renderArea = { { 0, 0 }, vk->swapchain_extent },
        .clearValueCount = 1,
        .pClearValues = &clear_val,
    };
    vkCmdBeginRenderPass(f->cmd_buf, &rpbi, VK_SUBPASS_CONTENTS_INLINE);

    VkViewport viewport = {
        .x = 0.0f,
        .y = 0.0f,
        .width = (float)vk->swapchain_extent.width,
        .height = (float)vk->swapchain_extent.height,
        .minDepth = 0.0f,
        .maxDepth = 1.0f,
    };
    VkRect2D scissor = { .offset = { 0, 0 }, .extent = vk->swapchain_extent };
    vkCmdSetViewport(f->cmd_buf, 0, 1, &viewport);
    vkCmdSetScissor(f->cmd_buf, 0, 1, &scissor);

    float screen_pc[2] = { logical_w > 0 ? logical_w : (float)vk->swapchain_extent.width / scale,
                           logical_h > 0 ? logical_h : (float)vk->swapchain_extent.height / scale };

    // Record ordered coalesced batches with minimal pipeline/push-constant rebinds
    int bound_pipe = 0; // 0 = none, 1 = rect, 2 = tex
    uint32_t r_off = 0;
    uint32_t t_off = 0;
    uint32_t i = 0;
    while (i < cmd_count) {
        if (cmds[i].kind == OF_DRAW_RECT) {
            uint32_t start = r_off;
            while (i < cmd_count && cmds[i].kind == OF_DRAW_RECT) {
                const OpenFilesRectCmd* c = &cmds[i].data.rect;
                RectInstance* ri = &rect_dst[r_off++];
                ri->rect[0] = c->x; ri->rect[1] = c->y; ri->rect[2] = c->w; ri->rect[3] = c->h;
                ri->fill[0] = c->r; ri->fill[1] = c->g; ri->fill[2] = c->b; ri->fill[3] = c->a;
                ri->border[0] = c->border_r; ri->border[1] = c->border_g; ri->border[2] = c->border_b; ri->border[3] = c->border_a;
                ri->params[0] = c->corner_radius; ri->params[1] = c->border_width; ri->params[2] = c->shadow_softness; ri->params[3] = 0.0f;
                ri->clip[0] = c->clip_x; ri->clip[1] = c->clip_y; ri->clip[2] = c->clip_w; ri->clip[3] = c->clip_h;
                i++;
            }
            uint32_t count = r_off - start;
            if (count > 0) {
                if (bound_pipe != 1) {
                    vkCmdBindPipeline(f->cmd_buf, VK_PIPELINE_BIND_POINT_GRAPHICS, vk->rect_pipeline);
                    vkCmdPushConstants(f->cmd_buf, vk->rect_pipe_layout, VK_SHADER_STAGE_VERTEX_BIT, 0, sizeof(screen_pc), screen_pc);
                    bound_pipe = 1;
                }
                VkDeviceSize vb_off = (VkDeviceSize)start * sizeof(RectInstance);
                vkCmdBindVertexBuffers(f->cmd_buf, 0, 1, &f->rect_buf, &vb_off);
                vkCmdDraw(f->cmd_buf, 6, count, 0, 0);
            }
        } else {
            uint32_t slot = cmds[i].data.tex.tex_slot;
            uint32_t start = t_off;
            while (i < cmd_count && cmds[i].kind == OF_DRAW_TEX && cmds[i].data.tex.tex_slot == slot) {
                const OpenFilesTexCmd* c = &cmds[i].data.tex;
                TexInstance* ti = &tex_dst[t_off++];
                ti->rect[0] = c->x; ti->rect[1] = c->y; ti->rect[2] = c->w; ti->rect[3] = c->h;
                ti->uv[0] = c->u0; ti->uv[1] = c->v0; ti->uv[2] = c->u1; ti->uv[3] = c->v1;
                ti->tint[0] = c->r; ti->tint[1] = c->g; ti->tint[2] = c->b; ti->tint[3] = c->a;
                ti->params[0] = (float)c->mode; ti->params[1] = c->corner_radius; ti->params[2] = 0.0f; ti->params[3] = 0.0f;
                ti->clip[0] = c->clip_x; ti->clip[1] = c->clip_y; ti->clip[2] = c->clip_w; ti->clip[3] = c->clip_h;
                i++;
            }
            uint32_t count = t_off - start;
            if (count > 0 && slot > 0 && slot <= MAX_TEXTURES && vk->textures[slot - 1].in_use) {
                if (bound_pipe != 2) {
                    vkCmdBindPipeline(f->cmd_buf, VK_PIPELINE_BIND_POINT_GRAPHICS, vk->tex_pipeline);
                    vkCmdPushConstants(f->cmd_buf, vk->tex_pipe_layout, VK_SHADER_STAGE_VERTEX_BIT, 0, sizeof(screen_pc), screen_pc);
                    bound_pipe = 2;
                }
                vkCmdBindDescriptorSets(
                    f->cmd_buf,
                    VK_PIPELINE_BIND_POINT_GRAPHICS,
                    vk->tex_pipe_layout,
                    0, 1, &vk->textures[slot - 1].desc_set,
                    0, NULL
                );
                VkDeviceSize vb_off = (VkDeviceSize)start * sizeof(TexInstance);
                vkCmdBindVertexBuffers(f->cmd_buf, 0, 1, &f->tex_buf, &vb_off);
                vkCmdDraw(f->cmd_buf, 6, count, 0, 0);
            }
        }
    }

    vkCmdEndRenderPass(f->cmd_buf);
    vkEndCommandBuffer(f->cmd_buf);

    VkPipelineStageFlags wait_stage = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
    VkSubmitInfo submit = {
        .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO,
        .waitSemaphoreCount = 1,
        .pWaitSemaphores = &f->image_available,
        .pWaitDstStageMask = &wait_stage,
        .commandBufferCount = 1,
        .pCommandBuffers = &f->cmd_buf,
        .signalSemaphoreCount = 1,
        .pSignalSemaphores = &f->render_finished,
    };
    if (vkQueueSubmit(vk->graphics_queue, 1, &submit, f->in_flight) != VK_SUCCESS) {
        snprintf(err_buf, (size_t)err_cap, "vkQueueSubmit failed");
        return 0;
    }

    VkPresentInfoKHR present = {
        .sType = VK_STRUCTURE_TYPE_PRESENT_INFO_KHR,
        .waitSemaphoreCount = 1,
        .pWaitSemaphores = &f->render_finished,
        .swapchainCount = 1,
        .pSwapchains = &vk->swapchain,
        .pImageIndices = &img_idx,
    };
    VkResult pres = vkQueuePresentKHR(vk->graphics_queue, &present);
    if (pres == VK_ERROR_OUT_OF_DATE_KHR || pres == VK_SUBOPTIMAL_KHR) {
        vk->needs_recreate = 1;
    }

    vk->current_frame = (vk->current_frame + 1) % MAX_FRAMES_IN_FLIGHT;
    return 1;
}

const char* vk_backend_gpu_name(VkBackend* vk) {
    return vk ? vk->gpu_name : "Unknown GPU";
}
