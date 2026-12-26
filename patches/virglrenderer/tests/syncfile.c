// Sync files of semaphores in a guest with Vulkan (Venus). A program may ask for one once the signal is submitted; one
// that asks before, or after its device was lost, must lose only its own device, not stop the 3D of every other program.
//
//   cc -O1 -o syncfile syncfile.c -lvulkan
//   ./syncfile
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>
#include <vulkan/vulkan.h>

#define SYNC_FD VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT

static VkDevice device;
static VkQueue queue;
static PFN_vkGetSemaphoreFdKHR get_fd;
static PFN_vkImportSemaphoreFdKHR import_fd;

#define TRY(call) \
   do { \
      VkResult r_ = (call); \
      if (r_ != VK_SUCCESS) { \
         printf("%s: %d\n", #call, r_); \
         exit(1); \
      } \
   } while (0)

static void open_device(void)
{
   VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3};
   VkInstanceCreateInfo ii = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &app};
   VkInstance instance;
   TRY(vkCreateInstance(&ii, 0, &instance));
   uint32_t n = 1;
   VkPhysicalDevice gpu;
   vkEnumeratePhysicalDevices(instance, &n, &gpu);
   float one = 1;
   VkDeviceQueueCreateInfo q = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &one};
   const char *extension = "VK_KHR_external_semaphore_fd";
   VkPhysicalDeviceVulkan12Features f12 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES,
                                           .timelineSemaphore = 1};
   VkPhysicalDeviceVulkan13Features f = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, &f12,
                                         .synchronization2 = 1};
   VkDeviceCreateInfo di = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &f, .queueCreateInfoCount = 1, .pQueueCreateInfos = &q,
                            .enabledExtensionCount = 1, .ppEnabledExtensionNames = &extension};
   TRY(vkCreateDevice(gpu, &di, 0, &device));
   vkGetDeviceQueue(device, 0, 0, &queue);
   get_fd = (PFN_vkGetSemaphoreFdKHR)vkGetDeviceProcAddr(device, "vkGetSemaphoreFdKHR");
   import_fd = (PFN_vkImportSemaphoreFdKHR)vkGetDeviceProcAddr(device, "vkImportSemaphoreFdKHR");
}

static VkSemaphore semaphore(void)
{
   VkExportSemaphoreCreateInfo x = {VK_STRUCTURE_TYPE_EXPORT_SEMAPHORE_CREATE_INFO, .handleTypes = SYNC_FD};
   VkSemaphoreCreateInfo si = {VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, &x};
   VkSemaphore s;
   TRY(vkCreateSemaphore(device, &si, 0, &s));
   return s;
}

static int sync_file(VkSemaphore s)
{
   VkSemaphoreGetFdInfoKHR gi = {VK_STRUCTURE_TYPE_SEMAPHORE_GET_FD_INFO_KHR, 0, s, SYNC_FD};
   int fd = -1;
   TRY(get_fd(device, &gi, &fd));
   return fd;
}

static void submit(VkSemaphore wait, VkSemaphore signal, int second)
{
   if (second) {
      VkSemaphoreSubmitInfo w = {VK_STRUCTURE_TYPE_SEMAPHORE_SUBMIT_INFO, .semaphore = wait,
                                 .stageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT};
      VkSemaphoreSubmitInfo s = {VK_STRUCTURE_TYPE_SEMAPHORE_SUBMIT_INFO, .semaphore = signal,
                                 .stageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT};
      VkSubmitInfo2 si = {VK_STRUCTURE_TYPE_SUBMIT_INFO_2, .waitSemaphoreInfoCount = !!wait, .pWaitSemaphoreInfos = &w,
                          .signalSemaphoreInfoCount = !!signal, .pSignalSemaphoreInfos = &s};
      TRY(vkQueueSubmit2(queue, 1, &si, 0));
   } else {
      VkPipelineStageFlags stage = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
      VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .waitSemaphoreCount = !!wait, .pWaitSemaphores = &wait,
                         .pWaitDstStageMask = &stage, .signalSemaphoreCount = !!signal, .pSignalSemaphores = &signal};
      TRY(vkQueueSubmit(queue, 1, &si, 0));
   }
}

// every allowed way: signalled by either submit, many times over, imported again and waited for
static int proper(void)
{
   open_device();
   VkSemaphore a = semaphore(), b = semaphore();
   for (int i = 0; i < 200; i++) {
      submit(0, a, i & 1);
      int fd = sync_file(a);
      struct pollfd p = {fd, POLLIN};
      if (fd >= 0 && poll(&p, 1, 5000) != 1) {
         printf("round %d: the sync file is not signalled\n", i);
         return 1;
      }
      VkImportSemaphoreFdInfoKHR ii = {VK_STRUCTURE_TYPE_IMPORT_SEMAPHORE_FD_INFO_KHR, 0, b,
                                       VK_SEMAPHORE_IMPORT_TEMPORARY_BIT, SYNC_FD, fd};
      TRY(import_fd(device, &ii));
      submit(b, 0, i & 2);
      submit(0, b, i & 1);
      submit(b, a, i & 2);
      submit(a, 0, i & 1);
   }
   TRY(vkDeviceWaitIdle(device));
   return 0;
}

static int too_early(void)
{
   open_device();
   close(sync_file(semaphore()));
   vkDeviceWaitIdle(device);
   return 0;
}

// A timeline signal of a value that is not greater than its own loses the Mac's device. The driver then refuses the
// next submit, so that signal never comes. The submits are made to wait for their results: without that, the renderer
// ends the program at the first refused one, and it never gets as far as asking.
static int after_loss(void)
{
   setenv("VN_PERF", "no_async_queue_submit", 1);
   open_device();
   VkSemaphoreTypeCreateInfo type = {VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO,
                                     .semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE};
   VkSemaphoreCreateInfo si = {VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, &type};
   VkSemaphore timeline, b = semaphore();
   TRY(vkCreateSemaphore(device, &si, 0, &timeline));
   uint64_t value = 0;
   VkTimelineSemaphoreSubmitInfo values = {VK_STRUCTURE_TYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO,
                                           .signalSemaphoreValueCount = 1, .pSignalSemaphoreValues = &value};
   VkSubmitInfo bad = {VK_STRUCTURE_TYPE_SUBMIT_INFO, &values, .signalSemaphoreCount = 1,
                       .pSignalSemaphores = &timeline};
   vkQueueSubmit(queue, 1, &bad, 0);
   VkSubmitInfo next = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .signalSemaphoreCount = 1, .pSignalSemaphores = &b};
   vkQueueSubmit(queue, 1, &next, 0);
   close(sync_file(b));
   return 0;
}

// the child's exit code, or -1 if it had to be killed after 20 seconds or ended by a signal
static int run(int (*test)(void))
{
   pid_t child = fork();
   if (!child) {
      alarm(20);
      _exit(test());
   }
   int status;
   waitpid(child, &status, 0);
   return WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

int main(void)
{
   setbuf(stdout, 0);
   int wrong = run(proper) != 0;
   printf("signal submitted first: %s\n", wrong ? "WRONG" : "right");
   run(too_early); // however it ends
   int after = run(proper) != 0;
   printf("another program after one that asked too early: %s\n", after ? "WRONG" : "right");
   run(after_loss); // however it ends
   int lost = run(proper) != 0;
   printf("another program after one that asked after its device was lost: %s\n", lost ? "WRONG" : "right");
   return wrong + after + lost;
}
