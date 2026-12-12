// Vulkan measurements that run the same on the Mac and in a guest: how fast the GPU computes and copies, and how
// many times a second a program can give it work and wait for the answer, which is where a virtual GPU costs most.
// Prints "name|unit|value|more-is-better" lines. Usage: gpu <gpu.spv>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <vulkan/vulkan.h>

#define CHECK(call)                                              \
    do {                                                         \
        VkResult r = (call);                                     \
        if (r != VK_SUCCESS) {                                   \
            fprintf(stderr, "gpu.c:%d: %d\n", __LINE__, r);      \
            exit(1);                                             \
        }                                                        \
    } while (0)

// Enough work in one go, some milliseconds, that handing it over is a small part of the time.
#define INVOCATIONS (64 * 32768)
#define COPY (256u << 20)

static VkDevice device;
static VkQueue queue;
static VkPhysicalDeviceMemoryProperties memories;

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

static VkBuffer buffer_of(VkDeviceSize size) {
    VkBufferCreateInfo info = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size,
                               .usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_TRANSFER_SRC_BIT |
                                        VK_BUFFER_USAGE_TRANSFER_DST_BIT};
    VkBuffer buffer;
    CHECK(vkCreateBuffer(device, &info, 0, &buffer));
    VkMemoryRequirements needs;
    vkGetBufferMemoryRequirements(device, buffer, &needs);
    uint32_t type = 0;
    while (!(needs.memoryTypeBits & 1u << type) ||
           !(memories.memoryTypes[type].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT))
        type++;
    VkMemoryAllocateInfo allocate = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, 0, needs.size, type};
    VkDeviceMemory memory;
    CHECK(vkAllocateMemory(device, &allocate, 0, &memory));
    CHECK(vkBindBufferMemory(device, buffer, memory, 0));
    return buffer;
}

// Submit `commands` again and again for three seconds, waiting each time; returns submissions per second.
static double repeat(VkCommandBuffer commands) {
    VkFenceCreateInfo info = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    VkFence fence;
    CHECK(vkCreateFence(device, &info, 0, &fence));
    VkSubmitInfo submit = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &commands};
    double start = now();
    uint64_t n = 0;
    while (now() - start < 3) {
        CHECK(vkQueueSubmit(queue, 1, &submit, fence));
        CHECK(vkWaitForFences(device, 1, &fence, VK_TRUE, UINT64_MAX));
        CHECK(vkResetFences(device, 1, &fence));
        n++;
    }
    vkDestroyFence(device, fence, 0);
    return n / (now() - start);
}

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    static uint32_t code[65536];
    FILE *file = fopen(argv[1], "rb");
    if (!file) return 2;
    size_t length = fread(code, 1, sizeof code, file);
    fclose(file);

    VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_1};
    VkInstanceCreateInfo ic = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &app};
    VkInstance instance;
    CHECK(vkCreateInstance(&ic, 0, &instance));
    uint32_t count = 1;
    VkPhysicalDevice physical;
    vkEnumeratePhysicalDevices(instance, &count, &physical);
    VkPhysicalDeviceProperties properties;
    vkGetPhysicalDeviceProperties(physical, &properties);
    fprintf(stderr, "GPU: %s\n", properties.deviceName);
    vkGetPhysicalDeviceMemoryProperties(physical, &memories);

    float priority = 1;
    VkDeviceQueueCreateInfo qc = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1,
                                  .pQueuePriorities = &priority};
    VkDeviceCreateInfo dc = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qc};
    CHECK(vkCreateDevice(physical, &dc, 0, &device));
    vkGetDeviceQueue(device, 0, 0, &queue);

    VkBuffer data = buffer_of(INVOCATIONS * 16), from = buffer_of(COPY), to = buffer_of(COPY);

    VkDescriptorSetLayoutBinding binding = {0, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, VK_SHADER_STAGE_COMPUTE_BIT, 0};
    VkDescriptorSetLayoutCreateInfo slc = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 1,
                                           .pBindings = &binding};
    VkDescriptorSetLayout set_layout;
    CHECK(vkCreateDescriptorSetLayout(device, &slc, 0, &set_layout));
    VkPipelineLayoutCreateInfo plc = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1,
                                      .pSetLayouts = &set_layout};
    VkPipelineLayout layout;
    CHECK(vkCreatePipelineLayout(device, &plc, 0, &layout));
    VkShaderModuleCreateInfo smc = {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = length, .pCode = code};
    VkShaderModule shader;
    CHECK(vkCreateShaderModule(device, &smc, 0, &shader));
    VkComputePipelineCreateInfo cpc = {
        VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
        .stage = {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_COMPUTE_BIT,
                  .module = shader, .pName = "main"},
        .layout = layout};
    VkPipeline pipeline;
    CHECK(vkCreateComputePipelines(device, 0, 1, &cpc, 0, &pipeline));

    VkDescriptorPoolSize size = {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1};
    VkDescriptorPoolCreateInfo dpc = {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = 1,
                                      .poolSizeCount = 1, .pPoolSizes = &size};
    VkDescriptorPool pool;
    CHECK(vkCreateDescriptorPool(device, &dpc, 0, &pool));
    VkDescriptorSetAllocateInfo dsa = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, 0, pool, 1, &set_layout};
    VkDescriptorSet set;
    CHECK(vkAllocateDescriptorSets(device, &dsa, &set));
    VkDescriptorBufferInfo dbi = {data, 0, VK_WHOLE_SIZE};
    VkWriteDescriptorSet write = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, 0, set, 0, 0, 1,
                                  VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 0, &dbi, 0};
    vkUpdateDescriptorSets(device, 1, &write, 0, 0);

    VkCommandPoolCreateInfo cp = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
    VkCommandPool commands;
    CHECK(vkCreateCommandPool(device, &cp, 0, &commands));
    VkCommandBufferAllocateInfo cba = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = commands,
                                       .commandBufferCount = 3};
    VkCommandBuffer cb[3];
    CHECK(vkAllocateCommandBuffers(device, &cba, cb));
    VkCommandBufferBeginInfo begin = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
    CHECK(vkBeginCommandBuffer(cb[0], &begin));
    vkCmdBindPipeline(cb[0], VK_PIPELINE_BIND_POINT_COMPUTE, pipeline);
    vkCmdBindDescriptorSets(cb[0], VK_PIPELINE_BIND_POINT_COMPUTE, layout, 0, 1, &set, 0, 0);
    vkCmdDispatch(cb[0], INVOCATIONS / 64, 1, 1);
    CHECK(vkEndCommandBuffer(cb[0]));
    CHECK(vkBeginCommandBuffer(cb[1], &begin));
    VkBufferCopy region = {0, 0, COPY};
    vkCmdCopyBuffer(cb[1], from, to, 1, &region);
    CHECK(vkEndCommandBuffer(cb[1]));
    CHECK(vkBeginCommandBuffer(cb[2], &begin));
    CHECK(vkEndCommandBuffer(cb[2]));

    // 2048 iterations of a multiply and an add on four numbers.
    printf("GPU compute|GFLOPS|%.1f|1\n", repeat(cb[0]) * INVOCATIONS * 2048.0 * 8 / 1e9);
    printf("GPU memory copy|GB/s|%.1f|1\n", repeat(cb[1]) * COPY / 1e9);
    printf("GPU round trips, empty work|per second|%.0f|1\n", repeat(cb[2]));
    return 0;
}
