#!/usr/bin/env python3
"""Compares the text of `vulkaninfo` (the first device) with what DXVK and vkd3d-proton insist on, and lists what is
missing. The lists are read from the projects' sources: DXVK v3.2.1 src/dxvk/dxvk_device_info.cpp (entries with
`true`, checked by checkDeviceCompatibility), vkd3d-proton v3.2 README ("Drivers") and libs/vkd3d/device.c (the ERR("... required") checks and vkd3d_init_device_caps: transform feedback with queries, vertex attribute divisors, single-texel alignment). Usage: dx-check.py vulkaninfo.txt"""
import re, sys

text = open(sys.argv[1], errors="replace").read()
text = text[text.index("Device Extensions:"):] if "Device Extensions:" in text else text   # the device, not the instance
# only the first device: from "GPU0" on (vulkaninfo prints "Device Properties and Extensions" then features)
feats = {}
for m in re.finditer(r"^\s+(\w+)\s+= (true|false)\s*$", text, re.M):
    feats.setdefault(m.group(1), m.group(2) == "true")
exts = set(re.findall(r"^\s+(VK_\w+)\s*: extension revision", text, re.M))
lim = dict(re.findall(r"^\s+(maxDescriptorSetUpdateAfterBind\w+|maxPerStageDescriptorUpdateAfterBind\w+)\s+= (\d+)", open(sys.argv[1], errors="replace").read(), re.M))
print("update-after-bind limits:", {k: int(v) for k, v in lim.items() if "Uniform" not in k or "Dynamic" in k})

DXVK_FEATURES = """depthBiasClamp depthClamp dualSrcBlend fillModeNonSolid fragmentStoresAndAtomics fullDrawIndexUint32
geometryShader imageCubeArray independentBlend multiDrawIndirect multiViewport occlusionQueryPrecise robustBufferAccess
sampleRateShading samplerAnisotropy shaderClipDistance shaderCullDistance shaderImageGatherExtended shaderInt16 shaderInt64
shaderSampledImageArrayDynamicIndexing textureCompressionBC shaderDrawParameters storageBuffer16BitAccess
bufferDeviceAddress descriptorIndexing storageBuffer8BitAccess descriptorBindingSampledImageUpdateAfterBind
descriptorBindingUpdateUnusedWhilePending descriptorBindingPartiallyBound hostQueryReset runtimeDescriptorArray
samplerMirrorClampToEdge scalarBlockLayout shaderInt8 timelineSemaphore uniformBufferStandardLayout vulkanMemoryModel
inlineUniformBlock computeFullSubgroups dynamicRendering maintenance4 shaderDemoteToHelperInvocation
shaderZeroInitializeWorkgroupMemory subgroupSizeControl synchronization2 depthClipEnable robustBufferAccess2 nullDescriptor
maintenance5 maintenance6""".split()
DXVK_EXT = "VK_KHR_swapchain VK_KHR_load_store_op_none VK_EXT_load_store_op_none VK_EXT_depth_clip_enable VK_EXT_robustness2 VK_KHR_maintenance5 VK_KHR_maintenance6".split()
DXVK_OPTIONAL = "tessellationShader geometryShader shaderFloat64 depthBounds logicOp pipelineStatisticsQuery transformFeedback".split()
VKD3D_FEATURES = """samplerMirrorClampToEdge shaderDrawParameters descriptorBindingUniformBufferUpdateAfterBind
descriptorBindingSampledImageUpdateAfterBind descriptorBindingStorageImageUpdateAfterBind
descriptorBindingStorageBufferUpdateAfterBind descriptorBindingUniformTexelBufferUpdateAfterBind
descriptorBindingStorageTexelBufferUpdateAfterBind descriptorBindingUpdateUnusedWhilePending descriptorBindingPartiallyBound
descriptorBindingVariableDescriptorCount runtimeDescriptorArray shaderSampledImageArrayNonUniformIndexing
shaderStorageBufferArrayNonUniformIndexing bufferDeviceAddress robustBufferAccess2 robustImageAccess2 nullDescriptor
maintenance5 maintenance6 vertexAttributeInstanceRateDivisor vertexAttributeInstanceRateZeroDivisor
transformFeedback transformFeedbackQueries""".split()
VKD3D_EXT = "VK_EXT_robustness2 VK_KHR_push_descriptor VK_KHR_maintenance5 VK_KHR_maintenance6 VK_EXT_vertex_attribute_divisor VK_EXT_transform_feedback".split()
VKD3D_SOFT = "VK_EXT_image_view_min_lod VK_EXT_mutable_descriptor_type VK_EXT_descriptor_buffer".split()

def report(title, fl, el, soft=(), softf=()):
    print(f"\n== {title}")
    mf = [f for f in fl if not feats.get(f)]
    me = [e for e in el if e not in exts]
    print("required features missing or not reported:", mf or "none")
    print("required extensions missing:", me or "none")
    if softf:
        print("optional features missing:", [f for f in softf if not feats.get(f)] or "none")
    if soft:
        print("recommended extensions missing:", [e for e in soft if e not in exts] or "none")

report("DXVK v3.2.1 (D3D9/10/11)", DXVK_FEATURES, DXVK_EXT, softf=DXVK_OPTIONAL)
report("vkd3d-proton v3.2 (D3D12)", VKD3D_FEATURES, VKD3D_EXT, soft=VKD3D_SOFT)
