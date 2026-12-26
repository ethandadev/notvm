// Asks what an image of a format the driver does not have would need (Apple GPUs have no D24S8). Without patch 0008 it
// crashes; with it, prints "size 0 align 1".
#include <vulkan/vulkan.h>
#include <stdio.h>
int main(void){const char*ie[]={"VK_KHR_portability_enumeration"};VkApplicationInfo ai={VK_STRUCTURE_TYPE_APPLICATION_INFO,.apiVersion=VK_API_VERSION_1_3};
VkInstanceCreateInfo ii={VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,.flags=1,.pApplicationInfo=&ai,.enabledExtensionCount=1,.ppEnabledExtensionNames=ie};VkInstance in;if(vkCreateInstance(&ii,0,&in))return 1;uint32_t n=1;VkPhysicalDevice pd;vkEnumeratePhysicalDevices(in,&n,&pd);
float p=1;VkDeviceQueueCreateInfo q={VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,.queueCount=1,.pQueuePriorities=&p};VkPhysicalDeviceVulkan13Features f={VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES,.maintenance4=1};VkDeviceCreateInfo di={VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,&f,.queueCreateInfoCount=1,.pQueueCreateInfos=&q};VkDevice d;if(vkCreateDevice(pd,&di,0,&d))return 2;
VkImageCreateInfo im={VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,.imageType=1,.format=VK_FORMAT_D24_UNORM_S8_UINT,.extent={64,64,1},.mipLevels=1,.arrayLayers=1,.samples=1,.usage=0x20};
VkDeviceImageMemoryRequirements r={VK_STRUCTURE_TYPE_DEVICE_IMAGE_MEMORY_REQUIREMENTS,.pCreateInfo=&im};VkMemoryRequirements2 m={VK_STRUCTURE_TYPE_MEMORY_REQUIREMENTS_2};
vkGetDeviceImageMemoryRequirements(d,&r,&m);printf("size %llu align %llu\n",m.memoryRequirements.size,m.memoryRequirements.alignment);return 0;}
