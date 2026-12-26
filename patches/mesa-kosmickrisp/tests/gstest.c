// Offscreen Vulkan test: draws with VS (+ optional GS) + FS, reads back, counts green/red pixels.
#define VK_ENABLE_BETA_EXTENSIONS 1
#include <vulkan/vulkan.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define CK(x) do{VkResult r_=(x); if(r_){fprintf(stderr,"%s failed %d line %d\n",#x,r_,__LINE__);exit(2);}}while(0)
#define W 64
#define H 64
static uint32_t *readspv(const char*p,size_t*n){FILE*f=fopen(p,"rb");if(!f){perror(p);exit(1);}fseek(f,0,SEEK_END);*n=ftell(f);fseek(f,0,SEEK_SET);uint32_t*b=malloc(*n);fread(b,1,*n,f);fclose(f);return b;}
static VkShaderModule mod(VkDevice d,const char*p){size_t n;uint32_t*c=readspv(p,&n);VkShaderModuleCreateInfo ci={VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,0,0,n,c};VkShaderModule m;CK(vkCreateShaderModule(d,&ci,0,&m));return m;}
static uint32_t memtype(VkPhysicalDevice pd,uint32_t bits,VkMemoryPropertyFlags f){VkPhysicalDeviceMemoryProperties mp;vkGetPhysicalDeviceMemoryProperties(pd,&mp);for(uint32_t i=0;i<mp.memoryTypeCount;i++)if((bits&(1u<<i))&&(mp.memoryTypes[i].propertyFlags&f)==f)return i;exit(3);}
int main(int argc,char**argv){
  if(argc<5){fprintf(stderr,"usage: vs.spv gs.spv|- tri|adj|lines mode(draw|idx|ind|idxind|inst) \n");return 1;}
  const char*gsp=argv[2];int hasgs=strcmp(gsp,"-");
  VkApplicationInfo ai={VK_STRUCTURE_TYPE_APPLICATION_INFO,0,"t",1,"t",1,VK_API_VERSION_1_3};
  const char*iext[]={"VK_KHR_portability_enumeration","VK_KHR_get_physical_device_properties2"};
  VkInstanceCreateInfo ici={VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,0,VK_INSTANCE_CREATE_ENUMERATE_PORTABILITY_BIT_KHR,&ai,0,0,2,iext};
  VkInstance inst;CK(vkCreateInstance(&ici,0,&inst));
  uint32_t n=1;VkPhysicalDevice pd;vkEnumeratePhysicalDevices(inst,&n,&pd);
  VkPhysicalDeviceFeatures feats={0};feats.geometryShader=hasgs;
  int wire=getenv("WIRE")!=0;feats.fillModeNonSolid=wire; // WIRE=1: draw the triangle's edges only
  VkPhysicalDeviceVulkan13Features f13={VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES};f13.dynamicRendering=1;
  float pr=1;VkDeviceQueueCreateInfo qi={VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,0,0,0,1,&pr};
  VkDeviceCreateInfo dci={VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,&f13,0,1,&qi,0,0,0,0,&feats};
  VkDevice dev;CK(vkCreateDevice(pd,&dci,0,&dev));VkQueue q;vkGetDeviceQueue(dev,0,0,&q);
  // image
  VkImageCreateInfo imi={VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,0,0,VK_IMAGE_TYPE_2D,VK_FORMAT_R8G8B8A8_UNORM,{W,H,1},1,1,VK_SAMPLE_COUNT_1_BIT,VK_IMAGE_TILING_OPTIMAL,VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT|VK_IMAGE_USAGE_TRANSFER_SRC_BIT,0,0,0,VK_IMAGE_LAYOUT_UNDEFINED};
  VkImage img;CK(vkCreateImage(dev,&imi,0,&img));VkMemoryRequirements mr;vkGetImageMemoryRequirements(dev,img,&mr);
  VkMemoryAllocateInfo mai={VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,0,mr.size,memtype(pd,mr.memoryTypeBits,VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)};VkDeviceMemory im;CK(vkAllocateMemory(dev,&mai,0,&im));CK(vkBindImageMemory(dev,img,im,0));
  VkImageViewCreateInfo vci={VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,0,0,img,VK_IMAGE_VIEW_TYPE_2D,VK_FORMAT_R8G8B8A8_UNORM,{0},{VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1}};VkImageView iv;CK(vkCreateImageView(dev,&vci,0,&iv));
  // buffers: readback, index, indirect
  VkBufferCreateInfo bci={VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,0,0,W*H*4,VK_BUFFER_USAGE_TRANSFER_DST_BIT|VK_BUFFER_USAGE_INDEX_BUFFER_BIT|VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT};
  VkBuffer rb,ib,db;CK(vkCreateBuffer(dev,&bci,0,&rb));CK(vkCreateBuffer(dev,&bci,0,&ib));CK(vkCreateBuffer(dev,&bci,0,&db));
  vkGetBufferMemoryRequirements(dev,rb,&mr);
  VkMemoryAllocateInfo mbi={VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,0,mr.size*3,memtype(pd,mr.memoryTypeBits,VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT|VK_MEMORY_PROPERTY_HOST_COHERENT_BIT)};VkDeviceMemory bm;CK(vkAllocateMemory(dev,&mbi,0,&bm));
  CK(vkBindBufferMemory(dev,rb,bm,0));CK(vkBindBufferMemory(dev,ib,bm,mr.size));CK(vkBindBufferMemory(dev,db,bm,mr.size*2));
  uint8_t*map;CK(vkMapMemory(dev,bm,0,mr.size*3,0,(void**)&map));memset(map,0,mr.size*3);
  uint32_t*idx=(uint32_t*)(map+mr.size);int adj=!strcmp(argv[3],"adj");int vc=adj?4:3;for(int i=0;i<vc;i++)idx[i]=i;
  uint32_t*ind=(uint32_t*)(map+mr.size*2);
  // pipeline
  VkPipelineLayoutCreateInfo plci={VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};VkPipelineLayout pl;CK(vkCreatePipelineLayout(dev,&plci,0,&pl));
  VkPipelineShaderStageCreateInfo st[3];int ns=0;
  st[ns++]=(VkPipelineShaderStageCreateInfo){VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,0,0,VK_SHADER_STAGE_VERTEX_BIT,mod(dev,argv[1]),"main"};
  if(hasgs)st[ns++]=(VkPipelineShaderStageCreateInfo){VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,0,0,VK_SHADER_STAGE_GEOMETRY_BIT,mod(dev,gsp),"main"};
  st[ns++]=(VkPipelineShaderStageCreateInfo){VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,0,0,VK_SHADER_STAGE_FRAGMENT_BIT,mod(dev,getenv("FS")?getenv("FS"):"frag.spv"),"main"};
  VkPipelineVertexInputStateCreateInfo vi={VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
  VkPrimitiveTopology top=adj?VK_PRIMITIVE_TOPOLOGY_LINE_LIST_WITH_ADJACENCY:VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
  VkPipelineInputAssemblyStateCreateInfo ia={VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,0,0,top};
  VkViewport vp={0,0,W,H,0,1};VkRect2D sc={{0,0},{W,H}};
  VkPipelineViewportStateCreateInfo vs={VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,0,0,1,&vp,1,&sc};
  VkPipelineRasterizationStateCreateInfo rs={VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,0,0,0,0,wire?VK_POLYGON_MODE_LINE:VK_POLYGON_MODE_FILL,VK_CULL_MODE_NONE,VK_FRONT_FACE_COUNTER_CLOCKWISE,0,0,0,0,1.0f};
  VkPipelineMultisampleStateCreateInfo ms={VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,0,0,VK_SAMPLE_COUNT_1_BIT};
  VkPipelineColorBlendAttachmentState cba={.colorWriteMask=0xf};VkPipelineColorBlendStateCreateInfo cb={VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,0,0,0,0,1,&cba};
  VkFormat cf=VK_FORMAT_R8G8B8A8_UNORM;VkPipelineRenderingCreateInfo pri={VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO,0,0,1,&cf};
  VkGraphicsPipelineCreateInfo gpi={VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,&pri,0,ns,st,&vi,&ia,0,&vs,&rs,&ms,0,&cb,0,pl};
  VkPipeline pipe;CK(vkCreateGraphicsPipelines(dev,0,1,&gpi,0,&pipe));
  VkCommandPoolCreateInfo cpi={VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};VkCommandPool cp;CK(vkCreateCommandPool(dev,&cpi,0,&cp));
  VkCommandBufferAllocateInfo cai={VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,0,cp,0,1};VkCommandBuffer cb_;CK(vkAllocateCommandBuffers(dev,&cai,&cb_));
  VkCommandBufferBeginInfo cbi={VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};CK(vkBeginCommandBuffer(cb_,&cbi));
  VkImageMemoryBarrier b1={VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,0,0,VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,VK_IMAGE_LAYOUT_UNDEFINED,VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,0,0,img,{VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1}};
  vkCmdPipelineBarrier(cb_,VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,0,0,0,0,0,1,&b1);
  VkRenderingAttachmentInfo ca={VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO,0,iv,VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,0,0,0,VK_ATTACHMENT_LOAD_OP_CLEAR,VK_ATTACHMENT_STORE_OP_STORE,{.color={{0,0,1,1}}}};
  VkRenderingInfo ri={VK_STRUCTURE_TYPE_RENDERING_INFO,0,0,{{0,0},{W,H}},1,0,1,&ca};
  vkCmdBeginRendering(cb_,&ri);vkCmdBindPipeline(cb_,VK_PIPELINE_BIND_POINT_GRAPHICS,pipe);
  const char*mode=argv[4];uint32_t inst_n=getenv("INST")?atoi(getenv("INST")):1;
  if(!strcmp(mode,"draw")||!strcmp(mode,"inst"))vkCmdDraw(cb_,vc,inst_n,0,0);
  else if(!strcmp(mode,"idx")){vkCmdBindIndexBuffer(cb_,ib,0,VK_INDEX_TYPE_UINT32);vkCmdDrawIndexed(cb_,vc,inst_n,0,0,0);}
  else if(!strcmp(mode,"ind")){ind[0]=vc;ind[1]=inst_n;vkCmdDrawIndirect(cb_,db,0,1,16);}
  else if(!strcmp(mode,"idxind")){ind[0]=vc;ind[1]=inst_n;vkCmdBindIndexBuffer(cb_,ib,0,VK_INDEX_TYPE_UINT32);vkCmdDrawIndexedIndirect(cb_,db,0,1,20);}
  vkCmdEndRendering(cb_);
  VkImageMemoryBarrier b2={VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,0,VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,VK_ACCESS_TRANSFER_READ_BIT,VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,0,0,img,{VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1}};
  vkCmdPipelineBarrier(cb_,VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,VK_PIPELINE_STAGE_TRANSFER_BIT,0,0,0,0,0,1,&b2);
  VkBufferImageCopy bc={0,0,0,{VK_IMAGE_ASPECT_COLOR_BIT,0,0,1},{0,0,0},{W,H,1}};vkCmdCopyImageToBuffer(cb_,img,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,rb,1,&bc);
  CK(vkEndCommandBuffer(cb_));
  VkSubmitInfo si={VK_STRUCTURE_TYPE_SUBMIT_INFO,0,0,0,0,1,&cb_};CK(vkQueueSubmit(q,1,&si,0));CK(vkQueueWaitIdle(q));
  int g=0,r=0,bl=0,o=0;for(int i=0;i<W*H;i++){uint8_t*p=map+i*4;if(p[1]>200&&p[0]<50)g++;else if(p[0]>200&&p[1]<50)r++;else if(p[2]>200&&p[0]<50&&p[1]<50)bl++;else o++;}
  printf("green=%d red=%d blue(bg)=%d other=%d center=(%d,%d,%d)\n",g,r,bl,o,map[(32*W+32)*4],map[(32*W+32)*4+1],map[(32*W+32)*4+2]);
  if(getenv("DUMP")){FILE*f=fopen(getenv("DUMP"),"wb");fprintf(f,"P6 %d %d 255\n",W,H);for(int i=0;i<W*H;i++)fwrite(map+i*4,1,3,f);fclose(f);}
  return 0;}
