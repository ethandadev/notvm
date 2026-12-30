// Asks the driver for image views, among them ones that Metal does not have. Without patch 0009 Metal ends the process
// for those; with it vkCreateImageView returns an error.
//
//   viewtest          a table of views on the Mac, each in a process of its own: made, refused or died
//   viewtest guest    the same table in a guest. Venus does not wait for the result of vkCreateImageView, so what counts
//                     there is the last line: whether a new program still gets a device from the render server
//   viewtest all      every pair of formats, and every type with some layers, levels and samples: "yes" or "no" for each.
//                     "no" is refused or died alike, so two drivers that let the same views through print the same lines
//                     (how many died goes to stderr)
//
// The first two exit with 0 when everything is as it should be.
#include <setjmp.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>
#include <vulkan/vulkan.h>

#define COLOR VK_IMAGE_ASPECT_COLOR_BIT
#define DEPTH VK_IMAGE_ASPECT_DEPTH_BIT
#define STENCIL VK_IMAGE_ASPECT_STENCIL_BIT
#define SAMPLED VK_IMAGE_USAGE_SAMPLED_BIT
#define TARGET VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT
#define DEPTH_TARGET VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT
#define MUTABLE VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT
#define BLOCKS (MUTABLE | VK_IMAGE_CREATE_EXTENDED_USAGE_BIT | VK_IMAGE_CREATE_BLOCK_TEXEL_VIEW_COMPATIBLE_BIT)
#define CUBES VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT
#define SLICES VK_IMAGE_CREATE_2D_ARRAY_COMPATIBLE_BIT

struct picture {
    VkImageType type;
    VkFormat format;
    VkImageCreateFlags flags;
    VkImageUsageFlags usage;
    uint32_t layers, samples;
};

struct look {
    VkImageViewType type;
    VkFormat format;
    VkImageAspectFlags aspects;
    uint32_t level, levels, layer, layers;
    VkComponentSwizzle red;
};

#define D2 VK_IMAGE_TYPE_2D
#define D3 VK_IMAGE_TYPE_3D
#define V2 VK_IMAGE_VIEW_TYPE_2D
#define V2A VK_IMAGE_VIEW_TYPE_2D_ARRAY
#define V3 VK_IMAGE_VIEW_TYPE_3D
#define VC VK_IMAGE_VIEW_TYPE_CUBE
#define VCA VK_IMAGE_VIEW_TYPE_CUBE_ARRAY
#define RGBA8 VK_FORMAT_R8G8B8A8_UNORM
#define D32S8 VK_FORMAT_D32_SFLOAT_S8_UINT
#define BC1 VK_FORMAT_BC1_RGBA_UNORM_BLOCK
#define BC7 VK_FORMAT_BC7_UNORM_BLOCK

static const struct {
    const char *name;
    int made;
    struct picture picture;
    struct look look;
} table[] = {
    {"the format of the image", 1, {D2, RGBA8, 0, SAMPLED | TARGET, 1, 1}, {V2, RGBA8, COLOR, 0, 1, 0, 1}},
    {"sRGB", 1, {D2, RGBA8, MUTABLE, SAMPLED | TARGET, 1, 1}, {V2, VK_FORMAT_R8G8B8A8_SRGB, COLOR, 0, 1, 0, 1}},
    {"another colour format of the size", 1, {D2, RGBA8, MUTABLE, SAMPLED, 1, 1}, {V2, VK_FORMAT_R32_UINT, COLOR, 0, 1, 0, 1}},
    {"all that is left of the levels", 1, {D2, RGBA8, 0, SAMPLED, 1, 1}, {V2, RGBA8, COLOR, 1, VK_REMAINING_MIP_LEVELS, 0, 1}},
    {"two layers of four", 1, {D2, RGBA8, 0, SAMPLED, 4, 1}, {V2A, RGBA8, COLOR, 0, 1, 2, 2}},
    {"a cube", 1, {D2, RGBA8, CUBES, SAMPLED, 6, 1}, {VC, RGBA8, COLOR, 0, 1, 0, 6}},
    {"two cubes", 1, {D2, RGBA8, CUBES, SAMPLED, 12, 1}, {VCA, RGBA8, COLOR, 0, 1, 0, 12}},
    {"3D", 1, {D3, RGBA8, 0, SAMPLED, 1, 1}, {V3, RGBA8, COLOR, 0, 1, 0, 1}},
    {"a slice of 3D", 1, {D3, RGBA8, SLICES, TARGET, 1, 1}, {V2, RGBA8, COLOR, 0, 1, 3, 1}},
    {"4 samples", 1, {D2, RGBA8, 0, TARGET, 1, 4}, {V2, RGBA8, COLOR, 0, 1, 0, 1}},
    {"4 samples, sRGB", 1, {D2, RGBA8, MUTABLE, TARGET, 1, 4}, {V2, VK_FORMAT_R8G8B8A8_SRGB, COLOR, 0, 1, 0, 1}},
    {"depth of depth and stencil", 1, {D2, D32S8, 0, SAMPLED | DEPTH_TARGET, 1, 1}, {V2, D32S8, DEPTH, 0, 1, 0, 1}},
    {"stencil of depth and stencil", 1, {D2, D32S8, 0, SAMPLED | DEPTH_TARGET, 1, 1}, {V2, D32S8, STENCIL, 0, 1, 0, 1}},
    {"depth and stencil", 1, {D2, D32S8, 0, DEPTH_TARGET, 1, 1}, {V2, D32S8, DEPTH | STENCIL, 0, 1, 0, 1}},
    {"BC1 as sRGB", 1, {D2, BC1, MUTABLE, SAMPLED, 1, 1}, {V2, VK_FORMAT_BC1_RGBA_SRGB_BLOCK, COLOR, 0, 1, 0, 1}},
    {"BC4 with a sign", 1, {D2, VK_FORMAT_BC4_UNORM_BLOCK, MUTABLE, SAMPLED, 1, 1}, {V2, VK_FORMAT_BC4_SNORM_BLOCK, COLOR, 0, 1, 0, 1}},
    {"BC6H without a sign", 1, {D2, VK_FORMAT_BC6H_SFLOAT_BLOCK, MUTABLE, SAMPLED, 1, 1}, {V2, VK_FORMAT_BC6H_UFLOAT_BLOCK, COLOR, 0, 1, 0, 1}},
    {"ASTC with floats", 1, {D2, VK_FORMAT_ASTC_4x4_UNORM_BLOCK, MUTABLE, SAMPLED, 1, 1}, {V2, VK_FORMAT_ASTC_4x4_SFLOAT_BLOCK, COLOR, 0, 1, 0, 1}},
    {"the blocks of BC1", 1, {D2, BC1, BLOCKS, SAMPLED, 1, 1}, {V2, VK_FORMAT_R32G32_UINT, COLOR, 1, 1, 0, 1}},
    {"all that is left of the layers", 1, {D2, RGBA8, 0, SAMPLED, 4, 1}, {V2A, RGBA8, COLOR, 0, 1, 1, VK_REMAINING_ARRAY_LAYERS}},
    {"slices of 3D as an array", 1, {D3, RGBA8, SLICES, TARGET, 1, 1}, {V2A, RGBA8, COLOR, 0, 1, 2, 5}},
    {"the 8 slices of a smaller level", 1, {D3, RGBA8, SLICES, TARGET, 1, 1}, {V2A, RGBA8, COLOR, 1, 1, 0, VK_REMAINING_ARRAY_LAYERS}},

    // The first is the one that DXVK makes.
    {"depth and stencil as colour", 0, {D2, D32S8, MUTABLE, SAMPLED | DEPTH_TARGET, 1, 1}, {V2, VK_FORMAT_R32G32_UINT, COLOR, 0, 1, 0, 1}},
    {"the same, by its aspects", 0, {D2, D32S8, MUTABLE, SAMPLED | DEPTH_TARGET, 1, 1}, {V2, VK_FORMAT_R32G32_UINT, DEPTH | STENCIL, 0, 1, 0, 1}},
    {"colour as depth", 0, {D2, VK_FORMAT_R32_SFLOAT, MUTABLE, SAMPLED, 1, 1}, {V2, VK_FORMAT_D32_SFLOAT, COLOR, 0, 1, 0, 1}},
    {"a smaller colour format", 0, {D2, RGBA8, MUTABLE, SAMPLED, 1, 1}, {V2, VK_FORMAT_R8_UNORM, COLOR, 0, 1, 0, 1}},
    {"a larger colour format", 0, {D2, RGBA8, MUTABLE, SAMPLED, 1, 1}, {V2, VK_FORMAT_R32G32B32A32_UINT, COLOR, 0, 1, 0, 1}},
    {"BC1 as BC7", 0, {D2, BC1, MUTABLE, SAMPLED, 1, 1}, {V2, BC7, COLOR, 0, 1, 0, 1}},
    {"colour as BC7", 0, {D2, VK_FORMAT_R32G32B32A32_UINT, MUTABLE, SAMPLED, 1, 1}, {V2, BC7, COLOR, 0, 1, 0, 1}},
    {"the blocks of BC1 as larger ones", 0, {D2, BC1, BLOCKS, SAMPLED, 1, 1}, {V2, VK_FORMAT_R32G32B32A32_UINT, COLOR, 0, 1, 0, 1}},
    {"the blocks of more levels than there are", 0, {D2, BC1, BLOCKS, SAMPLED, 1, 1}, {V2, VK_FORMAT_R32G32_UINT, COLOR, 2, 2, 0, 1}},
    {"the blocks of more layers than there are", 0, {D2, BC1, BLOCKS, SAMPLED, 2, 1}, {V2A, VK_FORMAT_R32G32_UINT, COLOR, 0, 1, 1, 2}},
    {"more slices than a level has", 0, {D3, RGBA8, SLICES, TARGET, 1, 1}, {V2A, RGBA8, COLOR, 1, 1, 4, 8}},
    {"a format the driver does not have", 0, {D2, RGBA8, MUTABLE, SAMPLED, 1, 1}, {V2, VK_FORMAT_R64_SFLOAT, COLOR, 0, 1, 0, 1}},
    {"2D as 3D", 0, {D2, RGBA8, 0, SAMPLED, 1, 1}, {V3, RGBA8, COLOR, 0, 1, 0, 1}},
    {"4 samples as a cube", 0, {D2, RGBA8, 0, SAMPLED | TARGET, 6, 4}, {VC, RGBA8, COLOR, 0, 1, 0, 6}},
    {"a cube of 4 layers", 0, {D2, RGBA8, CUBES, SAMPLED, 6, 1}, {VC, RGBA8, COLOR, 0, 1, 0, 4}},
    {"2D with 2 layers", 0, {D2, RGBA8, 0, SAMPLED, 2, 1}, {V2, RGBA8, COLOR, 0, 1, 0, 2}},
    {"a layer there is not", 0, {D2, RGBA8, 0, SAMPLED, 2, 1}, {V2A, RGBA8, COLOR, 0, 1, 1, 2}},
    {"a level there is not", 0, {D2, RGBA8, 0, SAMPLED, 1, 1}, {V2, RGBA8, COLOR, 1, 9, 0, 1}},
    {"no level", 0, {D2, RGBA8, 0, SAMPLED, 1, 1}, {V2, RGBA8, COLOR, 0, 0, 0, 1}},
    {"a level past 255", 0, {D2, RGBA8, 0, SAMPLED, 1, 1}, {V2, RGBA8, COLOR, 256, 1, 0, 1}},
    {"a view type there is not", 0, {D2, RGBA8, 0, SAMPLED, 1, 1}, {99, RGBA8, COLOR, 0, 1, 0, 1}},
    {"a swizzle there is not", 0, {D2, RGBA8, 0, SAMPLED, 1, 1}, {V2, RGBA8, COLOR, 0, 1, 0, 1, 99}},
    {"more aspects than there are", 0, {D2, RGBA8, 0, SAMPLED, 1, 1}, {V2, RGBA8, 0x7ff, 0, 1, 0, 1}},
};
#define COUNT (sizeof table / sizeof *table)

static VkPhysicalDevice gpu;
static VkDevice device;
static VkQueue queue;

// 0, or what went wrong.
static const char *start(void) {
    // Homebrew's loader wants to be asked for the drivers that are not complete; a guest's may not know the extension.
    const char *portability = "VK_KHR_portability_enumeration";
    VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3};
    VkInstanceCreateInfo info = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .flags = 1, .pApplicationInfo = &app,
                                 .enabledExtensionCount = 1, .ppEnabledExtensionNames = &portability};
    VkInstance instance;
    if (vkCreateInstance(&info, NULL, &instance)) {
        info.flags = info.enabledExtensionCount = 0;
        if (vkCreateInstance(&info, NULL, &instance)) return "no instance";
    }
    uint32_t count = 1;
    if (vkEnumeratePhysicalDevices(instance, &count, &gpu) < 0 || count == 0) return "no GPU";
    VkPhysicalDeviceProperties about;
    vkGetPhysicalDeviceProperties(gpu, &about);
    if (about.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU) return "no GPU but the processor";
    float priority = 1;
    VkDeviceQueueCreateInfo queues = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &priority};
    VkDeviceCreateInfo wanted = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .queueCreateInfoCount = 1, .pQueueCreateInfos = &queues};
    if (vkCreateDevice(gpu, &wanted, NULL, &device)) return "no device";
    vkGetDeviceQueue(device, 0, 0, &queue);
    return NULL;
}

// Whether the GPU still answers.
static int answers(void) {
    VkFenceCreateInfo info = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    VkFence fence;
    return !vkCreateFence(device, &info, NULL, &fence) && !vkQueueSubmit(queue, 0, NULL, fence) &&
           !vkWaitForFences(device, 1, &fence, 1, 5000000000ull);
}

// An image with memory, 16 pixels wide and high (and deep) with 3 levels, or 1 with samples. 0 if there is none like it.
static VkImage make(const struct picture *p, VkDeviceMemory *memory) {
    VkImageFormatProperties can;
    if (vkGetPhysicalDeviceImageFormatProperties(gpu, p->format, p->type, VK_IMAGE_TILING_OPTIMAL, p->usage, p->flags, &can) ||
        !(can.sampleCounts & p->samples) || can.maxArrayLayers < p->layers)
        return VK_NULL_HANDLE;
    VkImageCreateInfo info = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .flags = p->flags, .imageType = p->type, .format = p->format,
                              .extent = {16, 16, p->type == D3 ? 16 : 1}, .mipLevels = p->samples > 1 ? 1 : 3,
                              .arrayLayers = p->layers, .samples = p->samples, .usage = p->usage};
    VkImage image;
    if (vkCreateImage(device, &info, NULL, &image)) return VK_NULL_HANDLE;
    VkMemoryRequirements need;
    vkGetImageMemoryRequirements(device, image, &need);
    VkMemoryAllocateInfo want = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = need.size,
                                 .memoryTypeIndex = __builtin_ctz(need.memoryTypeBits)};
    if (vkAllocateMemory(device, &want, NULL, memory) || vkBindImageMemory(device, image, *memory, 0)) return VK_NULL_HANDLE;
    return image;
}

static VkResult view_of(VkImage image, const struct look *l, VkImageView *view) {
    VkImageViewCreateInfo info = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = image, .viewType = l->type,
                                  .format = l->format, .components = {.r = l->red},
                                  .subresourceRange = {l->aspects, l->level, l->levels, l->layer, l->layers}};
    return vkCreateImageView(device, &info, NULL, view);
}

// The table.

enum { MADE, REFUSED, NO_IMAGE, NO_DEVICE, SILENT };
static const char *const words[] = {"made", "refused", "no such image here", "no device", "no answer from the GPU"};

static void died(int number) { _exit(100 + number); } // without a crash report for each

static int one(unsigned which) {
    signal(SIGABRT, died), signal(SIGSEGV, died), signal(SIGBUS, died), signal(SIGTRAP, died);
    alarm(30);
    if (start()) return NO_DEVICE;
    VkDeviceMemory memory;
    VkImage image = make(&table[which].picture, &memory);
    if (!image) return NO_IMAGE;
    VkImageView view;
    if (view_of(image, &table[which].look, &view)) return REFUSED;
    return answers() ? MADE : SILENT;
}

// What a child process that runs one case, or only starts, ends with.
static const char *self;
static int in_a_child(int which) {
    fflush(stdout);
    pid_t child = fork();
    if (child == 0) {
        // Started anew: Metal's compiler cannot be reached from a process that has only been forked.
        char number[12];
        snprintf(number, sizeof number, "%d", which);
        execl(self, self, "child", number, NULL);
        _exit(NO_DEVICE);
    }
    int status = 0;
    if (child < 0 || waitpid(child, &status, 0) != child) return NO_DEVICE;
    return WIFEXITED(status) ? WEXITSTATUS(status) : 100 + WTERMSIG(status);
}

static int run_table(int guest) {
    int wrong = 0;
    for (unsigned i = 0; i < COUNT; i++) {
        int got = in_a_child(i);
        int right = got == NO_IMAGE || got == (table[i].made ? MADE : REFUSED) || (guest && !table[i].made);
        wrong += !right;
        printf("%-5s %-42s ", right ? "ok" : "WRONG", table[i].name);
        if (got >= 100) printf("died of signal %d\n", got - 100);
        else printf("%s\n", got <= SILENT ? words[got] : "?");
    }
    int alive = in_a_child(-1) == MADE;
    printf("%-5s a new program %s\n", alive ? "ok" : "WRONG", alive ? "gets a device" : "gets NO device");
    return wrong || !alive;
}

// Everything.

static sigjmp_buf out;
static unsigned deaths;
static void jump(int number) { siglongjmp(out, number); }

// Metal gives up before it has begun with the view, so that the next can be asked for in the same process.
static const char *yes_or_no(VkImage image, const struct look *l) {
    VkImageView view;
    if (sigsetjmp(out, 1)) {
        deaths++;
        return "no";
    }
    if (view_of(image, l, &view)) return "no";
    vkDestroyImageView(device, view, NULL);
    return "yes";
}

static VkImageAspectFlags aspects_of(VkFormat f) {
    if (f == VK_FORMAT_S8_UINT) return STENCIL;
    if (f >= VK_FORMAT_D16_UNORM_S8_UINT && f <= D32S8) return DEPTH | STENCIL;
    return f >= VK_FORMAT_D16_UNORM && f <= VK_FORMAT_D32_SFLOAT ? DEPTH : COLOR;
}

static int run_all(void) {
    const char *trouble = start();
    if (trouble) return fprintf(stderr, "%s\n", trouble), 1;
    signal(SIGABRT, jump), signal(SIGSEGV, jump), signal(SIGBUS, jump), signal(SIGTRAP, jump);

    VkFormat formats[256];
    unsigned count = 0;
    for (VkFormat f = 1; f <= VK_FORMAT_ASTC_12x12_SRGB_BLOCK; f++) formats[count++] = f;
    for (VkFormat f = VK_FORMAT_ASTC_4x4_SFLOAT_BLOCK; f <= VK_FORMAT_ASTC_12x12_SFLOAT_BLOCK; f++) formats[count++] = f;
    formats[count++] = VK_FORMAT_A4R4G4B4_UNORM_PACK16;
    formats[count++] = VK_FORMAT_A4B4G4R4_UNORM_PACK16;

    VkDeviceMemory memory;
    for (unsigned i = 0; i < count; i++)
        for (uint32_t samples = 1; samples <= 4; samples += 3) {
            // By the aspects of the image, or the driver would take the format of the image and not the one it is given.
            VkImageAspectFlags aspects = aspects_of(formats[i]);
            VkImageUsageFlags usage = samples == 1 ? SAMPLED : aspects == COLOR ? TARGET : DEPTH_TARGET;
            VkImage image = make(&(struct picture){D2, formats[i], MUTABLE, usage, 1, samples}, &memory);
            if (!image) continue;
            for (unsigned j = 0; j < count; j++)
                printf("format %u as %u, %u samples: %s\n", formats[i], formats[j], samples,
                       yes_or_no(image, &(struct look){V2, formats[j], COLOR, 0, 1, 0, 1}));
            vkDestroyImage(device, image, NULL);
            vkFreeMemory(device, memory, NULL);
        }

    // One size of a layer, and as a target too, whose view the driver makes in another way.
    static const uint32_t layers[] = {1, 6, 12};
    for (unsigned way = 0; way < 2; way++)
        for (unsigned kind = 0; kind < 5; kind++) {
            struct picture p = {kind > 2 ? D3 : D2, RGBA8, MUTABLE | (kind == 4 ? SLICES : 0), way ? TARGET : SAMPLED,
                                kind > 2 ? 1 : layers[kind], 1};
            for (p.samples = 1; p.samples <= 4; p.samples += 3) {
                VkImage image = make(&p, &memory);
                if (!image) continue;
                for (uint32_t type = 0; type <= VCA; type++)
                    for (uint32_t format = RGBA8; format <= VK_FORMAT_R8G8B8A8_SRGB; format += VK_FORMAT_R8G8B8A8_SRGB - RGBA8)
                        for (uint32_t level = 0; level < 4; level++)
                            for (uint32_t levels = 0; levels < 4; levels++)
                                for (uint32_t layer = 0; layer < 13; layer += 6)
                                    for (uint32_t n = 0; n < 13; n++)
                                        printf("%s %u layers %u samples %s, type %u format %u level %u+%u layer %u+%u: %s\n",
                                               kind == 4 ? "3D slices" : kind == 3 ? "3D" : "2D", p.layers, p.samples,
                                               way ? "target" : "sampled", type, format, level, levels, layer, n,
                                               yes_or_no(image, &(struct look){type, format, COLOR, level, levels, layer, n}));
                vkDestroyImage(device, image, NULL);
                vkFreeMemory(device, memory, NULL);
            }
        }
    fprintf(stderr, "%u of them died\n", deaths);
    return 0;
}

int main(int count, char **words_given) {
    self = words_given[0];
    if (count > 2 && !strcmp(words_given[1], "child")) {
        int which = atoi(words_given[2]);
        _exit(which < 0 ? (start() || !answers() ? NO_DEVICE : MADE) : one(which));
    }
    if (count > 1 && !strcmp(words_given[1], "all")) return run_all();
    return run_table(count > 1 && !strcmp(words_given[1], "guest"));
}
