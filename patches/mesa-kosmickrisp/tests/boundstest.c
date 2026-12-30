// Gives the driver counts, offsets and indices past its limits, and the largest that Vulkan allows. Without patches 0010
// to 0025 the driver writes or reads past its arrays with the first; with them it refuses, and the second still work.
// Run it in the folder with vert.spv, frag.spv and bounds.spv. Each case has a process of its own.
//
// Memory for results ends where a page begins that nobody may touch, so a write over its end is a death. What a write
// over the end of the driver's own memory hits shows only with DYLD_INSERT_LIBRARIES=/usr/lib/libgmalloc.dylib.
//
//   boundstest          every case, and 0 at the end when all are as they should be
//   boundstest NUMBER   one case in this process, for a debugger or a build that looks at the memory
//
// "refused" is an error from the call, or from vkEndCommandBuffer after a command that has no result itself.
// "left out" is for vkUpdateDescriptorSets, which cannot tell: the GPU has to answer afterwards and the sums be right.
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>
#include <vulkan/vulkan.h>

#define COLOR VK_IMAGE_ASPECT_COLOR_BIT
#define RGBA8 VK_FORMAT_R8G8B8A8_UNORM
#define ANY VK_SHADER_STAGE_ALL
#define FAR 0x100000u
#define TOO_MANY 64

enum { TAKEN, REFUSED, WRONG_RESULT, NOT_HERE, NO_DEVICE, SILENT };
static const char *const words[] = {"taken", "refused", "taken, but the result is wrong", "not in this driver", "no device",
                                    "no answer from the GPU"};

static VkInstance instance;
static VkPhysicalDevice gpu;
static VkDevice device;
static VkQueue queue;
static VkCommandPool pool;
static VkPhysicalDeviceSampleLocationsPropertiesEXT locations = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SAMPLE_LOCATIONS_PROPERTIES_EXT};
static VkPhysicalDeviceProperties2 about = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, &locations};

// What the commands are to copy when they are given too much; larger than all of it.
static union { uint32_t words[1 << 16]; VkViewport viewports[1]; VkRect2D rects[1]; VkSampleLocationEXT samples[1]; } much;

static void need(VkResult result, const char *what) {
    if (result) fprintf(stderr, "%s: %d\n", what, result), _exit(NO_DEVICE);
}
#define NEED(call) need(call, #call)

// So many bytes with a page behind them that cannot be read or written.
static void *guarded(size_t bytes) {
    size_t page = getpagesize(), room = (bytes + page - 1) / page * page;
    char *start_of_it = mmap(NULL, room + page, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (start_of_it == MAP_FAILED || mprotect(start_of_it + room, page, PROT_NONE)) _exit(NO_DEVICE);
    return start_of_it + room - bytes;
}

static int has_extension(const char *name) {
    uint32_t count = 0;
    vkEnumerateDeviceExtensionProperties(gpu, NULL, &count, NULL);
    VkExtensionProperties *all = calloc(count, sizeof *all);
    vkEnumerateDeviceExtensionProperties(gpu, NULL, &count, all);
    int found = 0;
    for (uint32_t i = 0; i < count; i++) found |= !strcmp(all[i].extensionName, name);
    free(all);
    return found;
}

// 0, or what went wrong.
static const char *start(void) {
    const char *portability = "VK_KHR_portability_enumeration";
    VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_4};
    VkInstanceCreateInfo info = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .flags = 1, .pApplicationInfo = &app,
                                 .enabledExtensionCount = 1, .ppEnabledExtensionNames = &portability};
    if (vkCreateInstance(&info, NULL, &instance)) {
        info.flags = info.enabledExtensionCount = 0;
        if (vkCreateInstance(&info, NULL, &instance)) return "no instance";
    }
    uint32_t count = 1;
    if (vkEnumeratePhysicalDevices(instance, &count, &gpu) < 0 || count == 0) return "no GPU";
    vkGetPhysicalDeviceProperties2(gpu, &about);
    if (about.properties.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU) return "no GPU but the processor";
    if (about.properties.apiVersion < VK_API_VERSION_1_4) return "no Vulkan 1.4";

    VkPhysicalDeviceVulkan14Features f14 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_4_FEATURES};
    VkPhysicalDeviceVulkan13Features f13 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, &f14};
    VkPhysicalDeviceVulkan12Features f12 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, &f13};
    VkPhysicalDeviceFeatures2 features = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, &f12};
    vkGetPhysicalDeviceFeatures2(gpu, &features);
    const char *extensions[3];
    uint32_t extension_count = 0;
    VkPhysicalDeviceMutableDescriptorTypeFeaturesEXT mutable_types = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MUTABLE_DESCRIPTOR_TYPE_FEATURES_EXT, NULL, VK_TRUE};
    if (has_extension("VK_EXT_mutable_descriptor_type")) {
        extensions[extension_count++] = "VK_EXT_mutable_descriptor_type";
        f14.pNext = &mutable_types;
    }
    if (has_extension("VK_EXT_sample_locations")) extensions[extension_count++] = "VK_EXT_sample_locations";
    if (has_extension("VK_EXT_extended_dynamic_state3")) extensions[extension_count++] = "VK_EXT_extended_dynamic_state3";

    float priority = 1;
    VkDeviceQueueCreateInfo queues = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &priority};
    VkDeviceCreateInfo wanted = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &features, .queueCreateInfoCount = 1,
                                 .pQueueCreateInfos = &queues, .enabledExtensionCount = extension_count,
                                 .ppEnabledExtensionNames = extensions};
    if (vkCreateDevice(gpu, &wanted, NULL, &device)) return "no device";
    vkGetDeviceQueue(device, 0, 0, &queue);
    VkCommandPoolCreateInfo pools = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
    return vkCreateCommandPool(device, &pools, NULL, &pool) ? "no command pool" : NULL;
}

static VkCommandBuffer begin(void) {
    VkCommandBufferAllocateInfo info = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = pool, .commandBufferCount = 1};
    VkCommandBuffer cmd;
    NEED(vkAllocateCommandBuffers(device, &info, &cmd));
    VkCommandBufferBeginInfo start_info = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
    NEED(vkBeginCommandBuffer(cmd, &start_info));
    return cmd;
}

static int run(VkCommandBuffer cmd) {
    VkFenceCreateInfo info = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    VkFence fence;
    VkSubmitInfo submit = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = cmd != NULL, .pCommandBuffers = &cmd};
    return !vkCreateFence(device, &info, NULL, &fence) && !vkQueueSubmit(queue, 1, &submit, fence) &&
           !vkWaitForFences(device, 1, &fence, 1, 5000000000ull);
}

static int end(VkCommandBuffer cmd) {
    if (vkEndCommandBuffer(cmd)) return run(NULL) ? REFUSED : SILENT;
    return run(cmd) ? TAKEN : SILENT;
}

static VkDeviceMemory memory_for(VkMemoryRequirements want, VkMemoryPropertyFlags kind) {
    VkPhysicalDeviceMemoryProperties types;
    vkGetPhysicalDeviceMemoryProperties(gpu, &types);
    uint32_t type = 0;
    while (type < types.memoryTypeCount &&
           (!(want.memoryTypeBits >> type & 1) || (types.memoryTypes[type].propertyFlags & kind) != kind)) type++;
    VkMemoryAllocateInfo info = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = want.size, .memoryTypeIndex = type};
    VkDeviceMemory memory;
    NEED(vkAllocateMemory(device, &info, NULL, &memory));
    return memory;
}

static VkBuffer buffer(VkDeviceSize size, uint32_t **mapped) {
    VkBufferCreateInfo info = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size,
                               .usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT |
                                        VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT};
    VkBuffer made;
    NEED(vkCreateBuffer(device, &info, NULL, &made));
    VkMemoryRequirements want;
    vkGetBufferMemoryRequirements(device, made, &want);
    VkDeviceMemory memory = memory_for(want, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
    NEED(vkBindBufferMemory(device, made, memory, 0));
    NEED(vkMapMemory(device, memory, 0, VK_WHOLE_SIZE, 0, (void **)mapped));
    memset(*mapped, 0, size);
    return made;
}

static VkImage image(VkImageType type, uint32_t size, uint32_t depth, uint32_t layers, VkImageUsageFlags usage) {
    VkImageCreateInfo info = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = type, .format = RGBA8,
                              .extent = {size, size, depth}, .mipLevels = 1, .arrayLayers = layers, .samples = 1, .usage = usage};
    VkImage made;
    NEED(vkCreateImage(device, &info, NULL, &made));
    VkMemoryRequirements want;
    vkGetImageMemoryRequirements(device, made, &want);
    NEED(vkBindImageMemory(device, made, memory_for(want, 0), 0));
    return made;
}

static VkImageView view(VkImage of) {
    VkImageViewCreateInfo info = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = of, .viewType = VK_IMAGE_VIEW_TYPE_2D,
                                  .format = RGBA8, .subresourceRange = {COLOR, 0, 1, 0, 1}};
    VkImageView made;
    NEED(vkCreateImageView(device, &info, NULL, &made));
    return made;
}

static VkShaderModule module(const char *path) {
    static uint32_t code[1 << 14];
    FILE *file = fopen(path, "rb");
    if (!file) fprintf(stderr, "no %s\n", path), _exit(NO_DEVICE);
    VkShaderModuleCreateInfo info = {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = fread(code, 1, sizeof code, file),
                                     .pCode = code};
    fclose(file);
    VkShaderModule made;
    NEED(vkCreateShaderModule(device, &info, NULL, &made));
    return made;
}

// Push constants (0010): offset and size.

static int push(uint32_t offset, uint32_t size, uint32_t unused) {
    VkPushConstantRange range = {ANY, 0, 256};
    VkPipelineLayoutCreateInfo info = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .pushConstantRangeCount = 1, .pPushConstantRanges = &range};
    VkPipelineLayout layout;
    NEED(vkCreatePipelineLayout(device, &info, NULL, &layout));
    VkCommandBuffer cmd = begin();
    vkCmdPushConstants(cmd, layout, ANY, offset, size, &much);
    return end(cmd);
}

// Copies by the processor (0011). The size of the memory goes behind the region, as virglrenderer does it.

struct size_mesa { VkStructureType type; const void *next; size_t size; };

static void general(VkImage of, uint32_t layers) {
    VkHostImageLayoutTransitionInfo info = {VK_STRUCTURE_TYPE_HOST_IMAGE_LAYOUT_TRANSITION_INFO, .image = of,
                                            .newLayout = VK_IMAGE_LAYOUT_GENERAL, .subresourceRange = {COLOR, 0, 1, 0, layers}};
    NEED(vkTransitionImageLayout(device, 1, &info));
}

// A part of 16 by height pixels of an image of 16 by 16, from memory of so many bytes, with rows of so many pixels.
static int host_copy_at(uint32_t bytes, uint32_t height, uint32_t row, uint32_t y, uint32_t level) {
    VkImage of = image(VK_IMAGE_TYPE_2D, 16, 1, 1, VK_IMAGE_USAGE_HOST_TRANSFER_BIT);
    general(of, 1);
    uint32_t *in = guarded(bytes), *out = calloc(16 * 16, 4);
    for (uint32_t i = 0; i < bytes / 4; i++) in[i] = i * 2654435761u;
    struct size_mesa size = {(VkStructureType)1000384009, NULL, bytes};
    VkMemoryToImageCopy region = {VK_STRUCTURE_TYPE_MEMORY_TO_IMAGE_COPY, &size, .pHostPointer = in, .memoryRowLength = row,
                                  .imageSubresource = {COLOR, level, 0, 1}, .imageOffset = {0, y, 0}, .imageExtent = {16, height, 1}};
    VkCopyMemoryToImageInfo info = {VK_STRUCTURE_TYPE_COPY_MEMORY_TO_IMAGE_INFO, .dstImage = of,
                                    .dstImageLayout = VK_IMAGE_LAYOUT_GENERAL, .regionCount = 1, .pRegions = &region};
    if (vkCopyMemoryToImage(device, &info)) return REFUSED;

    size.size = 16 * height * 4;
    VkImageToMemoryCopy back = {VK_STRUCTURE_TYPE_IMAGE_TO_MEMORY_COPY, &size, .pHostPointer = out,
                                .imageSubresource = {COLOR, 0, 0, 1}, .imageOffset = {0, y, 0}, .imageExtent = {16, height, 1}};
    VkCopyImageToMemoryInfo back_info = {VK_STRUCTURE_TYPE_COPY_IMAGE_TO_MEMORY_INFO, .srcImage = of,
                                         .srcImageLayout = VK_IMAGE_LAYOUT_GENERAL, .regionCount = 1, .pRegions = &back};
    if (vkCopyImageToMemory(device, &back_info)) return WRONG_RESULT;
    for (uint32_t line = 0; line < height; line++)
        if (memcmp(out + 16 * line, in + (row ? row : 16) * line, 64)) return WRONG_RESULT;
    return TAKEN;
}
static int host_copy(uint32_t bytes, uint32_t height, uint32_t row) { return host_copy_at(bytes, height, row, 0, 0); }
static int host_copy_from(uint32_t y, uint32_t height, uint32_t level) { return host_copy_at(64 * height, height, 0, y, level); }

// The other way, into too little memory.
static int host_read(uint32_t bytes, uint32_t unused, uint32_t unused_too) {
    VkImage of = image(VK_IMAGE_TYPE_2D, 16, 1, 1, VK_IMAGE_USAGE_HOST_TRANSFER_BIT);
    general(of, 1);
    struct size_mesa size = {(VkStructureType)1000384009, NULL, bytes};
    VkImageToMemoryCopy region = {VK_STRUCTURE_TYPE_IMAGE_TO_MEMORY_COPY, &size, .pHostPointer = guarded(bytes),
                                  .imageSubresource = {COLOR, 0, 0, 1}, .imageExtent = {16, 16, 1}};
    VkCopyImageToMemoryInfo info = {VK_STRUCTURE_TYPE_COPY_IMAGE_TO_MEMORY_INFO, .srcImage = of,
                                    .srcImageLayout = VK_IMAGE_LAYOUT_GENERAL, .regionCount = 1, .pRegions = &region};
    return vkCopyImageToMemory(device, &info) ? REFUSED : TAKEN;
}

// From 4 slices of a 3D image to so many layers of an array from one on, and back out to compare.
static int slices_to_layers(uint32_t first, uint32_t count, uint32_t unused) {
    VkImage from = image(VK_IMAGE_TYPE_3D, 4, 4, 1, VK_IMAGE_USAGE_HOST_TRANSFER_BIT);
    VkImage to = image(VK_IMAGE_TYPE_2D, 4, 1, 4, VK_IMAGE_USAGE_HOST_TRANSFER_BIT);
    general(from, 1), general(to, 4);
    uint32_t in[64], out[64] = {0};
    for (int i = 0; i < 64; i++) in[i] = i * 2654435761u;
    VkMemoryToImageCopy fill = {VK_STRUCTURE_TYPE_MEMORY_TO_IMAGE_COPY, .pHostPointer = in, .imageSubresource = {COLOR, 0, 0, 1},
                                .imageExtent = {4, 4, 4}};
    VkCopyMemoryToImageInfo fill_info = {VK_STRUCTURE_TYPE_COPY_MEMORY_TO_IMAGE_INFO, .dstImage = from,
                                         .dstImageLayout = VK_IMAGE_LAYOUT_GENERAL, .regionCount = 1, .pRegions = &fill};
    NEED(vkCopyMemoryToImage(device, &fill_info));
    VkImageCopy2 region = {VK_STRUCTURE_TYPE_IMAGE_COPY_2, .srcSubresource = {COLOR, 0, 0, 1},
                           .dstSubresource = {COLOR, 0, first, count}, .extent = {4, 4, count}};
    VkCopyImageToImageInfo info = {VK_STRUCTURE_TYPE_COPY_IMAGE_TO_IMAGE_INFO, .srcImage = from,
                                   .srcImageLayout = VK_IMAGE_LAYOUT_GENERAL, .dstImage = to,
                                   .dstImageLayout = VK_IMAGE_LAYOUT_GENERAL, .regionCount = 1, .pRegions = &region};
    if (vkCopyImageToImage(device, &info)) return REFUSED;
    VkImageToMemoryCopy back = {VK_STRUCTURE_TYPE_IMAGE_TO_MEMORY_COPY, .pHostPointer = out,
                                .imageSubresource = {COLOR, 0, first, count}, .imageExtent = {4, 4, 1}};
    VkCopyImageToMemoryInfo back_info = {VK_STRUCTURE_TYPE_COPY_IMAGE_TO_MEMORY_INFO, .srcImage = to,
                                         .srcImageLayout = VK_IMAGE_LAYOUT_GENERAL, .regionCount = 1, .pRegions = &back};
    if (vkCopyImageToMemory(device, &back_info)) return WRONG_RESULT;
    return memcmp(in, out, 64 * count) ? WRONG_RESULT : TAKEN;
}

// Descriptors (0012). A set with 2 + 1 + 1 storage buffers and one for the result, of which one write fills the first
// three, past the end of the first binding. Then the wrong ones, and the shader looks whether the right ones are still there.

static VkDescriptorSetLayout set_layout(uint32_t count, const VkDescriptorSetLayoutBinding *bindings, VkDescriptorSetLayoutCreateFlags flags) {
    VkDescriptorSetLayoutCreateInfo info = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .flags = flags,
                                            .bindingCount = count, .pBindings = bindings};
    VkDescriptorSetLayout made;
    NEED(vkCreateDescriptorSetLayout(device, &info, NULL, &made));
    return made;
}

static VkDescriptorPool pool_for_sets(uint32_t count) {
    VkDescriptorPoolSize sizes[] = {{VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 16}, {VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC, TOO_MANY},
                                    {VK_DESCRIPTOR_TYPE_INLINE_UNIFORM_BLOCK, 256}};
    VkDescriptorPoolInlineUniformBlockCreateInfo blocks = {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_INLINE_UNIFORM_BLOCK_CREATE_INFO,
                                                           .maxInlineUniformBlockBindings = 4};
    VkDescriptorPoolCreateInfo info = {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, &blocks, .maxSets = count, .poolSizeCount = 3,
                                       .pPoolSizes = sizes};
    VkDescriptorPool made;
    NEED(vkCreateDescriptorPool(device, &info, NULL, &made));
    return made;
}

static VkDescriptorSet set_from(VkDescriptorPool from, VkDescriptorSetLayout layout) {
    VkDescriptorSetAllocateInfo want = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, .descriptorPool = from,
                                        .descriptorSetCount = 1, .pSetLayouts = &layout};
    VkDescriptorSet set;
    NEED(vkAllocateDescriptorSets(device, &want, &set));
    return set;
}
static VkDescriptorSet set_of(VkDescriptorSetLayout layout) { return set_from(pool_for_sets(1), layout); }

#define STORAGE VK_DESCRIPTOR_TYPE_STORAGE_BUFFER
static const VkDescriptorSetLayoutBinding five[] = {{0, STORAGE, 2, ANY}, {1, STORAGE, 1, ANY}, {2, STORAGE, 1, ANY}, {3, STORAGE, 1, ANY}};

// What is done wrong, at (binding, element) and with so many descriptors. Nothing with 0.
enum { WRITE, COPY_FROM, COPY_TO };

static int sums(int kind, uint32_t binding, uint32_t element, uint32_t count) {
    VkDescriptorSetLayout layout = set_layout(4, five, 0);
    // A pool gives its memory out from the end, so what is written past the end of the second set is in the first.
    VkDescriptorPool shared = pool_for_sets(2);
    VkDescriptorSet neighbour = set_from(shared, layout), set = set_from(shared, layout), other = set_of(layout);
    uint32_t *numbers[4], *result, *fifth, *neighbours_result;
    VkDescriptorBufferInfo infos[TOO_MANY];
    for (int i = 0; i < 4; i++) {
        infos[i] = (VkDescriptorBufferInfo){buffer(16, &numbers[i]), 0, VK_WHOLE_SIZE};
        *numbers[i] = i + 1;
    }
    for (int i = 4; i < TOO_MANY; i++) infos[i] = infos[3];
    infos[4] = (VkDescriptorBufferInfo){buffer(16, &fifth), 0, VK_WHOLE_SIZE};
    VkDescriptorBufferInfo to = {buffer(16, &result), 0, VK_WHOLE_SIZE}, neighbours = {buffer(16, &neighbours_result), 0, VK_WHOLE_SIZE};
    VkWriteDescriptorSet writes[] = {
        {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, set, 0, 0, 3, STORAGE, .pBufferInfo = infos},
        {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, set, 3, 0, 1, STORAGE, .pBufferInfo = &to},
        {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, other, 0, 0, 5, STORAGE, .pBufferInfo = (VkDescriptorBufferInfo[]){infos[3], infos[3], infos[3], infos[3], infos[3]}},
    };
    vkUpdateDescriptorSets(device, 3, writes, 0, NULL);
    writes[0].dstSet = writes[1].dstSet = neighbour, writes[0].descriptorCount = 4, writes[1].pBufferInfo = &neighbours;
    vkUpdateDescriptorSets(device, 2, writes, 0, NULL);
    VkCopyDescriptorSet right = {VK_STRUCTURE_TYPE_COPY_DESCRIPTOR_SET, NULL, other, 2, 0, set, 2, 0, 1};
    vkUpdateDescriptorSets(device, 0, NULL, 1, &right);

    if (count && kind == WRITE) {
        VkWriteDescriptorSet wrong = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, set, binding, element, count, STORAGE, .pBufferInfo = infos};
        vkUpdateDescriptorSets(device, 1, &wrong, 0, NULL);
    } else if (count) {
        VkCopyDescriptorSet wrong = {VK_STRUCTURE_TYPE_COPY_DESCRIPTOR_SET, NULL, other, binding, element, other, 0, 0, count};
        if (kind == COPY_TO) wrong = (VkCopyDescriptorSet){VK_STRUCTURE_TYPE_COPY_DESCRIPTOR_SET, NULL, other, 0, 0, other, binding, element, count};
        vkUpdateDescriptorSets(device, 0, NULL, 1, &wrong);
    }

    VkPushConstantRange range = {ANY, 0, 256};
    VkPipelineLayoutCreateInfo info = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1, .pSetLayouts = &layout,
                                       .pushConstantRangeCount = 1, .pPushConstantRanges = &range};
    VkPipelineLayout pipeline_layout;
    NEED(vkCreatePipelineLayout(device, &info, NULL, &pipeline_layout));
    VkComputePipelineCreateInfo shader = {VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .layout = pipeline_layout,
                                          .stage = {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_COMPUTE_BIT,
                                                    .module = module("bounds.spv"), .pName = "main"}};
    VkPipeline pipeline;
    NEED(vkCreateComputePipelines(device, NULL, 1, &shader, NULL, &pipeline));
    VkCommandBuffer cmd = begin();
    vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, pipeline);
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, pipeline_layout, 0, 1, &set, 0, NULL);
    uint32_t last = 77;
    vkCmdPushConstants(cmd, pipeline_layout, ANY, 252, 4, &last);
    vkCmdDispatch(cmd, 1, 1, 1);
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, pipeline_layout, 0, 1, &neighbour, 0, NULL);
    vkCmdDispatch(cmd, 1, 1, 1);
    int got = end(cmd);
    if (got != TAKEN) return got;
    if (neighbours_result[0] != 321 || neighbours_result[1] != 4 || neighbours_result[2] != 77) return WRONG_RESULT;
    // A write that starts in the set and runs past its end is done as far as there are descriptors. That is all five of
    // these, and the result goes to the buffer that the fifth is.
    if (count > 4) result = fifth;
    return result[0] == 321 && result[1] == 4 && result[2] == 77 ? TAKEN : WRONG_RESULT;
}
static int set_write(uint32_t binding, uint32_t element, uint32_t count) { return sums(WRITE, binding, element, count); }
static int set_copy_from(uint32_t binding, uint32_t element, uint32_t count) { return sums(COPY_FROM, binding, element, count); }
static int set_copy_to(uint32_t binding, uint32_t element, uint32_t count) { return sums(COPY_TO, binding, element, count); }

// Dynamic buffers, which have an array of their own in the set.
static int dynamic_write(uint32_t element, uint32_t count, uint32_t unused) {
    VkDescriptorSetLayoutBinding binding = {0, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC, 2, ANY};
    uint32_t *mapped;
    VkDescriptorBufferInfo infos[TOO_MANY];
    infos[0] = (VkDescriptorBufferInfo){buffer(256, &mapped), 0, 256};
    for (int i = 1; i < TOO_MANY; i++) infos[i] = infos[0];
    VkWriteDescriptorSet write = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, set_of(set_layout(1, &binding, 0)), 0, element, count,
                                  binding.descriptorType, .pBufferInfo = infos};
    vkUpdateDescriptorSets(device, 1, &write, 0, NULL);
    return run(NULL) ? TAKEN : SILENT;
}

// Bytes of an inline uniform block of 64.
static int inline_write(uint32_t offset, uint32_t size, uint32_t unused) {
    VkDescriptorSetLayoutBinding binding = {0, VK_DESCRIPTOR_TYPE_INLINE_UNIFORM_BLOCK, 64, ANY};
    VkWriteDescriptorSetInlineUniformBlock bytes = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET_INLINE_UNIFORM_BLOCK, .dataSize = size, .pData = &much};
    VkWriteDescriptorSet write = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, &bytes, set_of(set_layout(1, &binding, 0)), 0, offset, size,
                                  binding.descriptorType};
    vkUpdateDescriptorSets(device, 1, &write, 0, NULL);
    return run(NULL) ? TAKEN : SILENT;
}

static int push_write(uint32_t binding, uint32_t element, uint32_t count) {
    VkDescriptorSetLayout layout = set_layout(4, five, VK_DESCRIPTOR_SET_LAYOUT_CREATE_PUSH_DESCRIPTOR_BIT);
    VkPipelineLayoutCreateInfo info = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1, .pSetLayouts = &layout};
    VkPipelineLayout pipeline_layout;
    NEED(vkCreatePipelineLayout(device, &info, NULL, &pipeline_layout));
    uint32_t *mapped;
    VkDescriptorBufferInfo infos[TOO_MANY];
    infos[0] = (VkDescriptorBufferInfo){buffer(16, &mapped), 0, VK_WHOLE_SIZE};
    for (int i = 1; i < TOO_MANY; i++) infos[i] = infos[0];
    VkWriteDescriptorSet write = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, NULL, binding, element, count, STORAGE, .pBufferInfo = infos};
    VkCommandBuffer cmd = begin();
    vkCmdPushDescriptorSet(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, pipeline_layout, 0, 1, &write);
    return end(cmd);
}

// Colour attachments (0013).

static VkCommandBuffer rendering(uint32_t count, uint32_t with_images) {
    static VkRenderingAttachmentInfo attachments[TOO_MANY];
    VkCommandBuffer cmd = begin();
    for (uint32_t i = 0; i < count; i++) {
        attachments[i] = (VkRenderingAttachmentInfo){VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageLayout = VK_IMAGE_LAYOUT_GENERAL,
                                                     .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR, .storeOp = VK_ATTACHMENT_STORE_OP_STORE};
        if (!with_images) continue;
        VkImage of = image(VK_IMAGE_TYPE_2D, 16, 1, 1, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT);
        attachments[i].imageView = view(of);
        VkImageMemoryBarrier barrier = {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, .dstAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
                                        .newLayout = VK_IMAGE_LAYOUT_GENERAL, .image = of, .subresourceRange = {COLOR, 0, 1, 0, 1}};
        vkCmdPipelineBarrier(cmd, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT, 0, 0, NULL, 0, NULL, 1, &barrier);
    }
    VkRenderingInfo info = {VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = {{0, 0}, {16, 16}}, .layerCount = 1,
                            .colorAttachmentCount = count, .pColorAttachments = attachments};
    vkCmdBeginRendering(cmd, &info);
    return cmd;
}

// The clear after it needs the render pass that a refused one still has to have.
static int render_to(uint32_t count, uint32_t with_images, uint32_t cleared) {
    VkCommandBuffer cmd = rendering(count, with_images);
    VkClearAttachment what = {COLOR, cleared, {.color = {{1, 0, 0, 1}}}};
    VkClearRect where = {{{0, 0}, {16, 16}}, 0, 1};
    vkCmdClearAttachments(cmd, 1, &what, 1, &where);
    vkCmdEndRendering(cmd);
    return end(cmd);
}

static int locate(uint32_t count, uint32_t last, uint32_t unused) {
    uint32_t places[TOO_MANY];
    for (uint32_t i = 0; i < count; i++) places[i] = i;
    places[count - 1] = last;
    VkCommandBuffer cmd = rendering(8, 1);
    VkRenderingAttachmentLocationInfo info = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_LOCATION_INFO, .colorAttachmentCount = count,
                                              .pColorAttachmentLocations = places};
    vkCmdSetRenderingAttachmentLocations(cmd, &info);
    vkCmdEndRendering(cmd);
    return end(cmd);
}

static int input_indices(uint32_t count, uint32_t last, uint32_t unused) {
    uint32_t places[TOO_MANY];
    for (uint32_t i = 0; i < count; i++) places[i] = i;
    places[count - 1] = last;
    VkCommandBuffer cmd = rendering(8, 1);
    VkRenderingInputAttachmentIndexInfo info = {VK_STRUCTURE_TYPE_RENDERING_INPUT_ATTACHMENT_INDEX_INFO, .colorAttachmentCount = count,
                                                .pColorAttachmentInputIndices = places};
    vkCmdSetRenderingInputAttachmentIndices(cmd, &info);
    vkCmdEndRendering(cmd);
    return end(cmd);
}

static int render_pass(uint32_t count, uint32_t unused, uint32_t unused_too) {
    VkAttachmentDescription attachment = {0, RGBA8, 1, .storeOp = VK_ATTACHMENT_STORE_OP_STORE, .finalLayout = VK_IMAGE_LAYOUT_GENERAL};
    VkAttachmentReference references[TOO_MANY];
    for (uint32_t i = 0; i < count; i++) references[i] = (VkAttachmentReference){i ? VK_ATTACHMENT_UNUSED : 0, VK_IMAGE_LAYOUT_GENERAL};
    VkSubpassDescription subpass = {.colorAttachmentCount = count, .pColorAttachments = references};
    VkRenderPassCreateInfo info = {VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO, .attachmentCount = 1, .pAttachments = &attachment,
                                   .subpassCount = 1, .pSubpasses = &subpass};
    VkRenderPass made;
    return vkCreateRenderPass(device, &info, NULL, &made) ? REFUSED : TAKEN;
}

// A pipeline (0013 for the first two, 0014 for the others) with one number changed.

enum { TARGETS, LOCATION, BLENDS, VIEWPORTS, SCISSORS, BINDING, ATTRIBUTE, ATTRIBUTE_BINDING, SAMPLES, PLACES, INPUTS,
       DISCARD = 0x100, DYNAMIC = 0x200 };

static int pipeline(uint32_t what, uint32_t number, uint32_t unused) {
    int discard = what & DISCARD, dynamic = what & DYNAMIC;
    what &= 0xff;
    if (what == PLACES && !locations.sampleLocationSampleCounts) return NOT_HERE;
#define IF(which, otherwise) (what == which ? number : (otherwise))
    VkPipelineLayoutCreateInfo layout_info = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    VkPipelineLayout layout;
    NEED(vkCreatePipelineLayout(device, &layout_info, NULL, &layout));
    VkPipelineShaderStageCreateInfo stages[] = {
        {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = module("vert.spv"), .pName = "main"},
        {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .module = module("frag.spv"), .pName = "main"}};
    VkVertexInputBindingDescription bindings[] = {{0, 16}, {IF(BINDING, 1), 16}};
    VkVertexInputAttributeDescription attribute = {IF(ATTRIBUTE, 0), IF(ATTRIBUTE_BINDING, 0), RGBA8, 0};
    VkPipelineVertexInputStateCreateInfo vertices = {VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO,
                                                     .vertexBindingDescriptionCount = 2, .pVertexBindingDescriptions = bindings,
                                                     .vertexAttributeDescriptionCount = 1, .pVertexAttributeDescriptions = &attribute};
    VkPipelineInputAssemblyStateCreateInfo assembly = {VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
                                                       .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
    // The same number of both, when it is one that Vulkan has: it wants them equal.
    uint32_t windows = what == VIEWPORTS || what == SCISSORS ? number : 1;
    int wrong = windows > 16;
    VkPipelineViewportStateCreateInfo viewports = {VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,
                                                   .viewportCount = wrong && what == SCISSORS ? 1 : windows, .pViewports = much.viewports,
                                                   .scissorCount = wrong && what == VIEWPORTS ? 1 : windows, .pScissors = much.rects};
    VkPipelineRasterizationStateCreateInfo raster = {VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,
                                                     .rasterizerDiscardEnable = discard != 0, .lineWidth = 1};
    VkPipelineSampleLocationsStateCreateInfoEXT places = {VK_STRUCTURE_TYPE_PIPELINE_SAMPLE_LOCATIONS_STATE_CREATE_INFO_EXT, NULL, VK_TRUE,
        {VK_STRUCTURE_TYPE_SAMPLE_LOCATIONS_INFO_EXT, NULL, number, {1, 1}, number, much.samples}};
    VkPipelineMultisampleStateCreateInfo samples = {VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,
                                                    what == PLACES ? &places : NULL,
                                                    .rasterizationSamples = what == PLACES ? 4 : IF(SAMPLES, 1)};
    static VkPipelineColorBlendAttachmentState blend[TOO_MANY];
    static VkFormat formats[TOO_MANY];
    for (int i = 0; i < TOO_MANY; i++) formats[i] = RGBA8, blend[i].colorWriteMask = 15;
    uint32_t targets = IF(TARGETS, what == BLENDS && number <= 8 ? number : 1);
    VkPipelineColorBlendStateCreateInfo blending = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
                                                    .attachmentCount = IF(BLENDS, targets <= 8 ? targets : 1), .pAttachments = blend};
    VkRenderingAttachmentLocationInfo location = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_LOCATION_INFO, .colorAttachmentCount = 1,
                                                  .pColorAttachmentLocations = &number};
    uint32_t indices[TOO_MANY] = {0};
    VkRenderingInputAttachmentIndexInfo inputs = {VK_STRUCTURE_TYPE_RENDERING_INPUT_ATTACHMENT_INDEX_INFO, .colorAttachmentCount = number,
                                                  .pColorAttachmentInputIndices = indices};
    if (what == INPUTS) targets = number <= 8 ? number : 1, blending.attachmentCount = targets;
    for (uint32_t i = 0; i < TOO_MANY; i++) indices[i] = i;
    VkPipelineRenderingCreateInfo target = {VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO,
                                            what == LOCATION ? (void *)&location : what == INPUTS ? (void *)&inputs : NULL,
                                            .colorAttachmentCount = targets, .pColorAttachmentFormats = formats};
    VkDynamicState states[] = {VK_DYNAMIC_STATE_VIEWPORT_WITH_COUNT, VK_DYNAMIC_STATE_SCISSOR_WITH_COUNT};
    VkPipelineDynamicStateCreateInfo later = {VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO, .dynamicStateCount = 2, .pDynamicStates = states};
    VkGraphicsPipelineCreateInfo info = {VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, &target, .stageCount = discard ? 1 : 2, .pStages = stages,
                                         .pVertexInputState = &vertices, .pInputAssemblyState = &assembly, .pViewportState = &viewports,
                                         .pRasterizationState = &raster, .pMultisampleState = &samples, .pColorBlendState = &blending,
                                         .pDynamicState = dynamic ? &later : NULL, .layout = layout};
#undef IF
    VkPipeline made;
    if (vkCreateGraphicsPipelines(device, NULL, 1, &info, NULL, &made)) return REFUSED;
    return run(NULL) ? TAKEN : SILENT;
}

// State set in the command buffer (0014): the first and how many.

enum { VIEWPORT, VIEWPORT_WITH_COUNT, SCISSOR, SCISSOR_WITH_COUNT, BLEND_ENABLE, BLEND_EQUATION, WRITE_MASK };

static int state(uint32_t which, uint32_t first, uint32_t count) {
    VkCommandBuffer cmd = begin();
#define EXT(name) PFN_##name name = (PFN_##name)vkGetDeviceProcAddr(device, #name); if (!name) return NOT_HERE
    switch (which) {
    case VIEWPORT: vkCmdSetViewport(cmd, first, count, much.viewports); break;
    case VIEWPORT_WITH_COUNT: vkCmdSetViewportWithCount(cmd, count, much.viewports); break;
    case SCISSOR: vkCmdSetScissor(cmd, first, count, much.rects); break;
    case SCISSOR_WITH_COUNT: vkCmdSetScissorWithCount(cmd, count, much.rects); break;
    case BLEND_ENABLE: { EXT(vkCmdSetColorBlendEnableEXT); vkCmdSetColorBlendEnableEXT(cmd, first, count, much.words); break; }
    case BLEND_EQUATION: { EXT(vkCmdSetColorBlendEquationEXT); vkCmdSetColorBlendEquationEXT(cmd, first, count, (void *)&much); break; }
    case WRITE_MASK: { EXT(vkCmdSetColorWriteMaskEXT); vkCmdSetColorWriteMaskEXT(cmd, first, count, much.words); break; }
    }
    return end(cmd);
}

static int sample_places(uint32_t samples, uint32_t width, uint32_t count) {
    if (!locations.sampleLocationSampleCounts) return NOT_HERE;
    EXT(vkCmdSetSampleLocationsEXT);
    VkSampleLocationsInfoEXT info = {VK_STRUCTURE_TYPE_SAMPLE_LOCATIONS_INFO_EXT, NULL, samples, {width, 1}, count, much.samples};
    VkCommandBuffer cmd = begin();
    vkCmdSetSampleLocationsEXT(cmd, &info);
    return end(cmd);
}

// Queries (0015): how many bytes the memory has, and how far apart the results are. The first of the two queries is only
// reset and the second has a result, which goes to where the stride says.
static VkQueryPool queries(void) {
    VkQueryPoolCreateInfo info = {VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO, .queryType = VK_QUERY_TYPE_OCCLUSION, .queryCount = 2};
    VkQueryPool made;
    NEED(vkCreateQueryPool(device, &info, NULL, &made));
    vkResetQueryPool(device, made, 0, 2);
    return made;
}

static int query_results(uint32_t first, uint32_t bytes, uint32_t stride) {
    VkQueryPool from = queries();
    VkCommandBuffer cmd = begin();
    vkCmdBeginQuery(cmd, from, 1, 0);
    vkCmdEndQuery(cmd, from, 1);
    if (end(cmd) != TAKEN) return SILENT;
    uint32_t count = first ? 1 : 2;
    uint64_t *out = guarded(bytes);
    memset(out, 0xee, bytes);
    // From 32 bits with the sign, so that a stride can also be one that wraps.
    if (vkGetQueryPoolResults(device, from, first, count, bytes, out, (VkDeviceSize)(int32_t)stride, VK_QUERY_RESULT_64_BIT) < 0)
        return REFUSED;
    return out[bytes / 8 - 1] == 0 ? TAKEN : WRONG_RESULT;
}

enum { RESET, HOST_RESET, BEGIN, STAMP, RESULTS_TO_BUFFER };

static int query_command(uint32_t which, uint32_t first, uint32_t count) {
    uint32_t *mapped;
    VkBuffer to = buffer(256, &mapped);
    VkQueryPoolCreateInfo info = {VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO, .queryType = VK_QUERY_TYPE_TIMESTAMP, .queryCount = 2};
    VkQueryPool from;
    if (which == STAMP) NEED(vkCreateQueryPool(device, &info, NULL, &from));
    else from = queries();
    VkCommandBuffer cmd = begin();
    switch (which) {
    case RESET: vkCmdResetQueryPool(cmd, from, first, count); break;
    case HOST_RESET: vkResetQueryPool(device, from, first, count); break;
    case BEGIN: vkCmdBeginQuery(cmd, from, first, 0), vkCmdEndQuery(cmd, from, first); break;
    case STAMP: vkCmdWriteTimestamp2(cmd, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, from, first); break;
    case RESULTS_TO_BUFFER: vkCmdCopyQueryPoolResults(cmd, from, first, count, to, 0, 16, VK_QUERY_RESULT_WITH_AVAILABILITY_BIT); break;
    }
    return end(cmd);
}

// The aspect that a host copy names (0016), of the first line of an image of 16 by 16, into so many bytes. The size of a
// texel is that of the aspect, and Metal copies the texels that the image has.
static int host_aspect(uint32_t format, uint32_t aspects, uint32_t bytes) {
    VkImageCreateInfo info = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = format, .extent = {16, 16, 1},
                              .mipLevels = 1, .arrayLayers = 1, .samples = 1, .usage = VK_IMAGE_USAGE_HOST_TRANSFER_BIT};
    VkImageFormatProperties can;
    if (vkGetPhysicalDeviceImageFormatProperties(gpu, format, info.imageType, info.tiling, info.usage, 0, &can)) return NOT_HERE;
    VkImage of;
    NEED(vkCreateImage(device, &info, NULL, &of));
    VkMemoryRequirements want;
    vkGetImageMemoryRequirements(device, of, &want);
    NEED(vkBindImageMemory(device, of, memory_for(want, 0), 0));
    VkImageAspectFlags own = format == VK_FORMAT_D32_SFLOAT ? VK_IMAGE_ASPECT_DEPTH_BIT
                             : format == VK_FORMAT_S8_UINT ? VK_IMAGE_ASPECT_STENCIL_BIT : COLOR;
    VkHostImageLayoutTransitionInfo change = {VK_STRUCTURE_TYPE_HOST_IMAGE_LAYOUT_TRANSITION_INFO, .image = of,
                                              .newLayout = VK_IMAGE_LAYOUT_GENERAL, .subresourceRange = {own, 0, 1, 0, 1}};
    NEED(vkTransitionImageLayout(device, 1, &change));
    struct size_mesa size = {(VkStructureType)1000384009, NULL, bytes};
    VkImageToMemoryCopy region = {VK_STRUCTURE_TYPE_IMAGE_TO_MEMORY_COPY, &size, .pHostPointer = guarded(bytes),
                                  .imageSubresource = {aspects, 0, 0, 1}, .imageExtent = {16, 1, 1}};
    VkCopyImageToMemoryInfo copy = {VK_STRUCTURE_TYPE_COPY_IMAGE_TO_MEMORY_INFO, .srcImage = of,
                                    .srcImageLayout = VK_IMAGE_LAYOUT_GENERAL, .regionCount = 1, .pRegions = &region};
    return vkCopyImageToMemory(device, &copy) ? REFUSED : TAKEN;
}

// Vertex buffers (0017).
static int vertex_buffers(uint32_t first, uint32_t count, uint32_t with_sizes) {
    uint32_t *mapped;
    VkBuffer all[TOO_MANY];
    VkDeviceSize zeros[TOO_MANY] = {0}, sizes[TOO_MANY];
    all[0] = buffer(256, &mapped);
    for (int i = 0; i < TOO_MANY; i++) all[i] = all[0], sizes[i] = 256;
    VkCommandBuffer cmd = begin();
    if (with_sizes) vkCmdBindVertexBuffers2(cmd, first, count, all, zeros, sizes, zeros);
    else vkCmdBindVertexBuffers(cmd, first, count, all, zeros);
    return end(cmd);
}

// The number of a set to push to (0018), in a layout that has 0 and 1.
static int push_to(uint32_t number, uint32_t with_template, uint32_t unused) {
    VkDescriptorSetLayout layouts[] = {set_layout(4, five, VK_DESCRIPTOR_SET_LAYOUT_CREATE_PUSH_DESCRIPTOR_BIT), set_layout(0, NULL, 0)};
    VkPipelineLayoutCreateInfo info = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 2, .pSetLayouts = layouts};
    VkPipelineLayout layout;
    NEED(vkCreatePipelineLayout(device, &info, NULL, &layout));
    uint32_t *mapped;
    VkDescriptorBufferInfo one_buffer = {buffer(16, &mapped), 0, VK_WHOLE_SIZE};
    VkWriteDescriptorSet write = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .descriptorCount = 1, .descriptorType = STORAGE, .pBufferInfo = &one_buffer};
    VkCommandBuffer cmd = begin();
    if (with_template) {
        VkDescriptorUpdateTemplateEntry entry = {0, 0, 1, STORAGE, 0, sizeof one_buffer};
        VkDescriptorUpdateTemplateCreateInfo plan = {VK_STRUCTURE_TYPE_DESCRIPTOR_UPDATE_TEMPLATE_CREATE_INFO, .descriptorUpdateEntryCount = 1,
            .pDescriptorUpdateEntries = &entry, .templateType = VK_DESCRIPTOR_UPDATE_TEMPLATE_TYPE_PUSH_DESCRIPTORS,
            .descriptorSetLayout = layouts[0], .pipelineBindPoint = VK_PIPELINE_BIND_POINT_COMPUTE, .pipelineLayout = layout};
        VkDescriptorUpdateTemplate made;
        NEED(vkCreateDescriptorUpdateTemplate(device, &plan, NULL, &made));
        vkCmdPushDescriptorSetWithTemplate(cmd, made, layout, number, &one_buffer);
    } else vkCmdPushDescriptorSet(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, layout, number, 1, &write);
    return end(cmd);
}

// Sets to bind (0019): two in a layout, each with so many dynamic buffers, and that many offsets for both together.
static int bind_dynamic(uint32_t each, uint32_t offsets, uint32_t in_the_set) {
    VkDescriptorSetLayoutBinding binding = {0, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC, each, ANY}, other = binding;
    other.descriptorCount = in_the_set;
    VkDescriptorSetLayout layouts[] = {set_layout(1, &binding, 0), set_layout(1, &binding, 0)};
    VkPipelineLayoutCreateInfo info = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 2, .pSetLayouts = layouts};
    VkPipelineLayout layout;
    NEED(vkCreatePipelineLayout(device, &info, NULL, &layout));
    VkDescriptorSetLayout made_with = set_layout(1, &other, 0);
    VkDescriptorSet sets[] = {set_of(made_with), set_of(made_with)};
    uint32_t *zeros = guarded(4 * offsets);
    VkCommandBuffer cmd = begin();
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, layout, 0, 2, sets, offsets, zeros);
    return end(cmd);
}

static int bind_at(uint32_t first, uint32_t count, uint32_t unused) {
    VkDescriptorSetLayout layouts[32];
    VkDescriptorSet sets[TOO_MANY];
    for (int i = 0; i < 32; i++) layouts[i] = i ? layouts[0] : set_layout(4, five, 0);
    sets[0] = set_of(layouts[0]);
    for (int i = 1; i < TOO_MANY; i++) sets[i] = sets[0];
    VkPipelineLayoutCreateInfo info = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 32, .pSetLayouts = layouts};
    VkPipelineLayout layout;
    NEED(vkCreatePipelineLayout(device, &info, NULL, &layout));
    VkCommandBuffer cmd = begin();
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, layout, first, count, sets, 0, NULL);
    return end(cmd);
}

// Sets and ranges of a pipeline layout (0020).
static int pipeline_layout(uint32_t sets, uint32_t ranges, uint32_t unused) {
    VkDescriptorSetLayout layouts[TOO_MANY];
    VkPushConstantRange range[TOO_MANY];
    layouts[0] = set_layout(0, NULL, 0);
    for (int i = 0; i < TOO_MANY; i++) layouts[i] = layouts[0], range[i] = (VkPushConstantRange){1u << i % 6, 0, 4};
    VkPipelineLayoutCreateInfo info = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = sets, .pSetLayouts = layouts,
                                       .pushConstantRangeCount = ranges, .pPushConstantRanges = range};
    VkPipelineLayout made;
    return vkCreatePipelineLayout(device, &info, NULL, &made) ? REFUSED : TAKEN;
}

// The layers of two rectangles to clear (0021).
static int clear_layers(uint32_t one, uint32_t two, uint32_t unused) {
    VkCommandBuffer cmd = rendering(1, 1);
    VkClearAttachment what = {COLOR, 0, {.color = {{1, 0, 0, 1}}}};
    VkClearRect where[] = {{{{0, 0}, {8, 16}}, 0, one}, {{{8, 0}, {8, 16}}, 0, two}};
    vkCmdClearAttachments(cmd, 1, &what, 2, where);
    vkCmdEndRendering(cmd);
    return end(cmd);
}

// Layouts of sets (0022): the number, type and count of a binding.
static int layout_with(uint32_t number, uint32_t type, uint32_t count) {
    VkDescriptorSetLayoutBinding binding = {number, type, count, ANY};
    VkDescriptorSetLayoutCreateInfo info = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 1, .pBindings = &binding};
    VkDescriptorSetLayout made;
    return vkCreateDescriptorSetLayout(device, &info, NULL, &made) ? REFUSED : TAKEN;
}

// A binding of up to 8 whose count comes with the set, and a write to the last that the set has.
static int variable_count(uint32_t count, uint32_t unused, uint32_t unused_too) {
    VkDescriptorBindingFlags flags[] = {0, VK_DESCRIPTOR_BINDING_VARIABLE_DESCRIPTOR_COUNT_BIT};
    VkDescriptorSetLayoutBindingFlagsCreateInfo more = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_BINDING_FLAGS_CREATE_INFO, .bindingCount = 2, .pBindingFlags = flags};
    VkDescriptorSetLayoutBinding bindings[] = {{0, STORAGE, 1, ANY}, {1, STORAGE, 8, ANY}};
    VkDescriptorSetLayoutCreateInfo info = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, &more, .bindingCount = 2, .pBindings = bindings};
    VkDescriptorSetLayout layout;
    NEED(vkCreateDescriptorSetLayout(device, &info, NULL, &layout));
    VkDescriptorSetVariableDescriptorCountAllocateInfo counts = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_VARIABLE_DESCRIPTOR_COUNT_ALLOCATE_INFO,
                                                                .descriptorSetCount = 1, .pDescriptorCounts = &count};
    VkDescriptorSetAllocateInfo want = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, &counts, pool_for_sets(1), 1, &layout};
    VkDescriptorSet set;
    if (vkAllocateDescriptorSets(device, &want, &set)) return REFUSED;
    uint32_t *mapped;
    VkDescriptorBufferInfo one_buffer = {buffer(16, &mapped), 0, VK_WHOLE_SIZE};
    VkWriteDescriptorSet write = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, set, 1, count - 1, 1, STORAGE, .pBufferInfo = &one_buffer};
    if (count <= 8) vkUpdateDescriptorSets(device, 1, &write, 0, NULL);
    return run(NULL) ? TAKEN : SILENT;
}

// A binding that may be a sampled or a storage image, or, without a list, anything.
static int mutable_binding(uint32_t lists, uint32_t unused, uint32_t unused_too) {
    if (!has_extension("VK_EXT_mutable_descriptor_type")) return NOT_HERE;
    VkDescriptorType types[] = {VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, VK_DESCRIPTOR_TYPE_STORAGE_IMAGE};
    VkMutableDescriptorTypeListEXT list = {2, types};
    VkMutableDescriptorTypeCreateInfoEXT more = {VK_STRUCTURE_TYPE_MUTABLE_DESCRIPTOR_TYPE_CREATE_INFO_EXT, NULL, lists, &list};
    VkDescriptorSetLayoutBinding binding = {0, VK_DESCRIPTOR_TYPE_MUTABLE_EXT, 4, ANY};
    VkDescriptorSetLayoutCreateInfo info = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, &more, .bindingCount = 1, .pBindings = &binding};
    VkDescriptorSetLayout made;
    return vkCreateDescriptorSetLayout(device, &info, NULL, &made) ? REFUSED : TAKEN;
}

static const struct {
    const char *name;
    int right;
    int (*try)(uint32_t, uint32_t, uint32_t);
    uint32_t a, b, c;
} table[] = {
    {"push constants: all 256 bytes", TAKEN, push, 0, 256},
    {"push constants: the last 4", TAKEN, push, 252, 4},
    {"push constants: 4 past the end", REFUSED, push, 256, 4},
    {"push constants: over the end", REFUSED, push, 252, 8},
    {"push constants: far away", REFUSED, push, FAR, 4},
    {"push constants: a sum that wraps", REFUSED, push, 0xfffffffc, 8},

    {"host copy: exactly enough memory", TAKEN, host_copy, 1024, 16, 0},
    {"host copy: long rows, none of the last", TAKEN, host_copy, 15 * 128 + 64, 16, 32},
    {"host copy: a part at the bottom", TAKEN, host_copy_from, 8, 8, 0},
    {"host copy: a byte too little memory", REFUSED, host_copy, 1023, 16, 0},
    {"host copy: long rows, too little memory", REFUSED, host_copy, 1024, 16, 32},
    {"host copy: past the bottom of the image", REFUSED, host_copy_from, 8, 16, 0},
    {"host copy: a level there is not", REFUSED, host_copy_from, 0, 1, 7},
    {"host copy: out, enough memory", TAKEN, host_read, 1024},
    {"host copy: out, too little memory", REFUSED, host_read, 1020},
    {"host copy: 3D to 4 layers", TAKEN, slices_to_layers, 0, 4},
    {"host copy: 3D to 2 layers from the third", TAKEN, slices_to_layers, 2, 2},
    {"host copy: 3D to layers there are not", REFUSED, slices_to_layers, 2, 4},

    {"descriptors: on into the next binding", TAKEN, set_write},
    {"descriptors: a binding there is not (left out)", TAKEN, set_write, 99, 0, 1},
    {"descriptors: far past the binding (left out)", TAKEN, set_write, 3, FAR, 1},
    {"descriptors: a write over the end", TAKEN, set_write, 0, 0, TOO_MANY},
    {"descriptors: a copy from nowhere (left out)", TAKEN, set_copy_from, 99, 0, 1},
    {"descriptors: a copy from far away (left out)", TAKEN, set_copy_from, 2, FAR, 1},
    {"descriptors: a copy to nowhere (left out)", TAKEN, set_copy_to, 99, 0, 1},
    {"descriptors: a copy to far away (left out)", TAKEN, set_copy_to, 2, FAR, 1},
    {"descriptors: both dynamic buffers", TAKEN, dynamic_write, 0, 2},
    {"descriptors: dynamic, over the end", TAKEN, dynamic_write, 0, TOO_MANY},
    {"descriptors: dynamic, far away (left out)", TAKEN, dynamic_write, FAR, 1},
    {"descriptors: a whole inline block", TAKEN, inline_write, 0, 64},
    {"descriptors: inline, over the end", TAKEN, inline_write, 32, 65536},
    {"descriptors: inline, far away (left out)", TAKEN, inline_write, FAR * 16, 64},
    {"descriptors: a variable count of 8", TAKEN, variable_count, 8},
    {"descriptors: of 3", TAKEN, variable_count, 3},
    {"descriptors: more than the layout says", REFUSED, variable_count, 9},
    {"descriptors: a variable count that wraps", REFUSED, variable_count, 0x10000001},
    {"push descriptors: on into the next binding", TAKEN, push_write, 0, 0, 5},
    {"push descriptors: a binding there is not", REFUSED, push_write, 99, 0, 1},
    {"push descriptors: far past the binding", REFUSED, push_write, 3, FAR, 1},
    {"push descriptors: over the end", REFUSED, push_write, 0, 0, TOO_MANY},

    {"push descriptors: set 0 with a template", TAKEN, push_to, 0, 1},
    {"push descriptors: set 5 of 2", REFUSED, push_to, 5, 0},
    {"push descriptors: set 5 of 2, with a template", REFUSED, push_to, 5, 1},
    {"push descriptors: set 1000", REFUSED, push_to, 1000, 0},
    {"push descriptors: set 1000, with a template", REFUSED, push_to, 1000, 1},

    {"queries: two results, 16 bytes apart", TAKEN, query_results, 0, 24, 16},
    {"queries: one result, any stride", TAKEN, query_results, 1, 8, 0xfffffff8},
    {"queries: a stride over the end", REFUSED, query_results, 0, 8, 4096},
    {"queries: a stride that wraps", REFUSED, query_results, 0, 8, 0xfffffff8},
    {"queries: 4 bytes too few", REFUSED, query_results, 0, 20, 16},
    {"queries: a result there is not", REFUSED, query_results, FAR, 8, 0},
    {"queries: reset both", TAKEN, query_command, RESET, 0, 2},
    {"queries: reset 3", REFUSED, query_command, RESET, 0, 3},
    {"queries: reset, a sum that wraps", REFUSED, query_command, RESET, 0xffffffff, 2},
    {"queries: reset by the processor, far away (left out)", TAKEN, query_command, HOST_RESET, FAR, 1},
    {"queries: begin the last", TAKEN, query_command, BEGIN, 1},
    {"queries: begin one there is not", REFUSED, query_command, BEGIN, 0x10000000},
    {"queries: a time to the last", TAKEN, query_command, STAMP, 1},
    {"queries: a time to one there is not", REFUSED, query_command, STAMP, 0x10000000},
    {"queries: copy both", TAKEN, query_command, RESULTS_TO_BUFFER, 0, 2},
    {"queries: copy from far away", REFUSED, query_command, RESULTS_TO_BUFFER, FAR, 1},

    {"host copy: a line of colour", TAKEN, host_aspect, VK_FORMAT_R32G32B32A32_SFLOAT, COLOR, 256},
    {"host copy: a line of depth", TAKEN, host_aspect, VK_FORMAT_D32_SFLOAT, VK_IMAGE_ASPECT_DEPTH_BIT, 64},
    {"host copy: a line of stencil", TAKEN, host_aspect, VK_FORMAT_S8_UINT, VK_IMAGE_ASPECT_STENCIL_BIT, 16},
    {"host copy: the stencil of a colour image", REFUSED, host_aspect, VK_FORMAT_R32G32B32A32_SFLOAT, VK_IMAGE_ASPECT_STENCIL_BIT, 16},
    {"host copy: the depth of a colour image", REFUSED, host_aspect, VK_FORMAT_R32G32B32A32_SFLOAT, VK_IMAGE_ASPECT_DEPTH_BIT, 64},
    {"host copy: colour and stencil", REFUSED, host_aspect, VK_FORMAT_R32G32B32A32_SFLOAT, COLOR | VK_IMAGE_ASPECT_STENCIL_BIT, 256},

    {"vertex buffers: all 32", TAKEN, vertex_buffers, 0, 32},
    {"vertex buffers: the last, with a size", TAKEN, vertex_buffers, 31, 1, 1},
    {"vertex buffers: over the end", REFUSED, vertex_buffers, 31, 2},
    {"vertex buffers: number 1000", REFUSED, vertex_buffers, 1000, 1},
    {"vertex buffers: number 1000, with a size", REFUSED, vertex_buffers, 1000, 1, 1},
    {"vertex buffers: a sum that wraps", REFUSED, vertex_buffers, 0xffffffff, 2, 1},

    {"sets: all 32", TAKEN, bind_at, 0, 32},
    {"sets: over the end", REFUSED, bind_at, 31, 2},
    {"sets: number 1000", REFUSED, bind_at, 1000, 1},
    {"sets: 64 dynamic buffers", TAKEN, bind_dynamic, 32, 64, 32},
    {"sets: 128", REFUSED, bind_dynamic, 64, 128, 64},
    {"sets: an offset too few", REFUSED, bind_dynamic, 2, 3, 2},
    {"sets: fewer dynamic buffers than the layout", REFUSED, bind_dynamic, 32, 64, 1},
    {"pipeline layout: 32 sets", TAKEN, pipeline_layout, 32, 0},
    {"pipeline layout: 64 sets", REFUSED, pipeline_layout, TOO_MANY, 0},
    {"pipeline layout: 6 ranges", TAKEN, pipeline_layout, 0, 6},
    {"pipeline layout: 64 ranges", REFUSED, pipeline_layout, 0, TOO_MANY},
    {"set layout: binding 1000", TAKEN, layout_with, 1000, STORAGE, 1},
    {"set layout: binding 0xffffffff", REFUSED, layout_with, 0xffffffff, STORAGE, 1},
    {"set layout: 32 dynamic buffers", TAKEN, layout_with, 0, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC, 32},
    {"set layout: 257", REFUSED, layout_with, 0, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC, 257},
    {"set layout: 100000", REFUSED, layout_with, 0, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC, 100000},
    {"set layout: 1048576 buffers", TAKEN, layout_with, 0, STORAGE, FAR},
    {"set layout: a size that wraps", REFUSED, layout_with, 0, STORAGE, 0x10000001},
    {"set layout: two types in one binding", TAKEN, mutable_binding, 1},
    {"set layout: any type in one binding", TAKEN, mutable_binding, 0},

    {"rendering: 8 colour attachments", TAKEN, render_to, 8, 1, 7},
    {"rendering: 9", REFUSED, render_to, 9, 1, 0},
    {"rendering: 64, all unused", REFUSED, render_to, TOO_MANY, 0, 0},
    {"clear: attachment 8", REFUSED, render_to, 8, 1, 8},
    {"clear: attachment 1048576", REFUSED, render_to, 8, 1, FAR},
    {"clear: an unused attachment", TAKEN, render_to, 8, 1, VK_ATTACHMENT_UNUSED},
    {"clear: the first of 8 that are all unused", TAKEN, render_to, 8, 0, 0},
    {"clear: two rectangles", TAKEN, clear_layers, 1, 1},
    {"clear: 4294967295 layers", REFUSED, clear_layers, 0xffffffff, 1},
    {"clear: a sum of layers that wraps", REFUSED, clear_layers, 0xffffffff, 2},
    {"locations: 8", TAKEN, locate, 8, 7},
    {"locations: 8, one unused", TAKEN, locate, 8, VK_ATTACHMENT_UNUSED},
    {"locations: number 8", REFUSED, locate, 8, 8},
    {"locations: 64", REFUSED, locate, TOO_MANY, 0},
    {"input indices: 8, up to number 20", TAKEN, input_indices, 8, 20},
    {"input indices: 64", REFUSED, input_indices, TOO_MANY, 0},
    {"render pass: 8 colour attachments", TAKEN, render_pass, 8},
    {"render pass: 9", REFUSED, render_pass, 9},
    {"pipeline: 8 colour attachments", TAKEN, pipeline, TARGETS, 8},
    {"pipeline: 9", REFUSED, pipeline, TARGETS, 9},
    {"pipeline: 64", REFUSED, pipeline, TARGETS, TOO_MANY},
    {"pipeline: 64, but nothing is drawn (ignored)", TAKEN, pipeline, TARGETS | DISCARD, TOO_MANY},
    {"pipeline: location 7", TAKEN, pipeline, LOCATION, 7},
    {"pipeline: location 200", REFUSED, pipeline, LOCATION, 200},
    {"pipeline: 8 input indices", TAKEN, pipeline, INPUTS, 8},
    {"pipeline: 64 input indices", REFUSED, pipeline, INPUTS, TOO_MANY},

    {"pipeline: 8 blend states", TAKEN, pipeline, BLENDS, 8},
    {"pipeline: 64", REFUSED, pipeline, BLENDS, TOO_MANY},
    {"pipeline: 16 viewports and scissors", TAKEN, pipeline, VIEWPORTS, 16},
    {"pipeline: 17 viewports", REFUSED, pipeline, VIEWPORTS, 17},
    {"pipeline: 17 scissors", REFUSED, pipeline, SCISSORS, 17},
    {"pipeline: 1000 viewports, dynamic (ignored)", TAKEN, pipeline, VIEWPORTS | DYNAMIC, 1000},
    {"pipeline: 1000 viewports, nothing drawn (ignored)", TAKEN, pipeline, VIEWPORTS | DISCARD, 1000},
    {"pipeline: vertex binding 31", TAKEN, pipeline, BINDING, 31},
    {"pipeline: vertex binding 32", REFUSED, pipeline, BINDING, 32},
    {"pipeline: vertex binding 1048576", REFUSED, pipeline, BINDING, FAR},
    {"pipeline: vertex attribute 31", TAKEN, pipeline, ATTRIBUTE, 31},
    {"pipeline: vertex attribute 1048576", REFUSED, pipeline, ATTRIBUTE, FAR},
    {"pipeline: an attribute of binding 1048576", REFUSED, pipeline, ATTRIBUTE_BINDING, FAR},
    {"pipeline: 4 samples", TAKEN, pipeline, SAMPLES, 4},
    {"pipeline: 3 samples", REFUSED, pipeline, SAMPLES, 3},
    {"pipeline: 64 samples", REFUSED, pipeline, SAMPLES, 64},
    {"pipeline: 4 sample locations", TAKEN, pipeline, PLACES, 4},
    {"pipeline: 16 sample locations", REFUSED, pipeline, PLACES, 16},
    {"pipeline: 4096 sample locations", REFUSED, pipeline, PLACES, 4096},

    {"viewports: the last", TAKEN, state, VIEWPORT, 15, 1},
    {"viewports: one past the last", REFUSED, state, VIEWPORT, 16, 1},
    {"viewports: a sum that wraps", REFUSED, state, VIEWPORT, 0xffffffff, 2},
    {"viewports: 16 with count", TAKEN, state, VIEWPORT_WITH_COUNT, 0, 16},
    {"viewports: 17 with count", REFUSED, state, VIEWPORT_WITH_COUNT, 0, 17},
    {"viewports: 257 with count", REFUSED, state, VIEWPORT_WITH_COUNT, 0, 257},
    {"scissors: the last", TAKEN, state, SCISSOR, 15, 1},
    {"scissors: far away", REFUSED, state, SCISSOR, FAR, 1},
    {"scissors: 16 with count", TAKEN, state, SCISSOR_WITH_COUNT, 0, 16},
    {"scissors: 1000 with count", REFUSED, state, SCISSOR_WITH_COUNT, 0, 1000},
    {"blend enable: far away", REFUSED, state, BLEND_ENABLE, FAR, 1},
    {"blend equation: one past the last", REFUSED, state, BLEND_EQUATION, 8, 1},
    {"write mask: 64", REFUSED, state, WRITE_MASK, 0, TOO_MANY},
    {"sample locations: 4", TAKEN, sample_places, 4, 1, 4},
    {"sample locations: 16", REFUSED, sample_places, 16, 1, 16},
    {"sample locations: 12", REFUSED, sample_places, 12, 1, 12},
    {"sample locations: 4096", REFUSED, sample_places, 4, 1024, 4096},
    {"sample locations: fewer than they say", REFUSED, sample_places, 4, 1, 2},
};
#define COUNT (sizeof table / sizeof *table)

static void died(int number) { _exit(100 + number); } // without a crash report for each

static int one(unsigned which) {
    const char *trouble = start();
    if (trouble) return fprintf(stderr, "%s\n", trouble), NO_DEVICE;
    return table[which].try(table[which].a, table[which].b, table[which].c);
}

int main(int count, char **given) {
    if (count > 1) {
        unsigned which = atoi(given[1]);
        if (which >= COUNT) return NO_DEVICE;
        if (count > 2) {
            signal(SIGABRT, died), signal(SIGSEGV, died), signal(SIGBUS, died), signal(SIGTRAP, died), signal(SIGILL, died);
            alarm(60);
            _exit(one(which));
        }
        int got = one(which);
        printf("%s: %s\n", table[which].name, words[got]);
        return got != table[which].right;
    }
    int wrong = 0;
    for (unsigned i = 0; i < COUNT; i++) {
        fflush(stdout);
        pid_t child = fork();
        if (child == 0) {
            // Started anew: Metal's compiler cannot be reached from a process that has only been forked.
            char number[12];
            snprintf(number, sizeof number, "%u", i);
            execl(given[0], given[0], number, "child", NULL);
            _exit(NO_DEVICE);
        }
        int status = 0, got = NO_DEVICE;
        if (child > 0 && waitpid(child, &status, 0) == child)
            got = WIFEXITED(status) ? WEXITSTATUS(status) : 100 + WTERMSIG(status);
        int right = got == table[i].right || got == NOT_HERE;
        wrong += !right;
        printf("%-5s %3u %-52s ", right ? "ok" : "WRONG", i, table[i].name);
        if (got >= 100) printf("died of signal %d\n", got - 100);
        else printf("%s\n", got <= SILENT ? words[got] : "?");
    }
    printf("%d of %zu wrong\n", wrong, COUNT);
    return wrong != 0;
}
