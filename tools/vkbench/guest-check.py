#!/usr/bin/env python3
"""The smallest proof that a Vulkan device works in a guest that has no compiler: make a device,
fill a buffer and copy it on the GPU, wait for the fence and read the copy back.

    python3 guest-check.py [name of the GPU, a part of it]
"""

import ctypes as c
import sys

u32, u64, ptr = c.c_uint32, c.c_uint64, c.c_void_p
vk = c.CDLL("libvulkan.so.1")


def struct(*fields):
    return type("S", (c.Structure,), {"_fields_": [(f"f{i}", t) for i, t in enumerate(fields)]})


ApplicationInfo = struct(u32, ptr, c.c_char_p, u32, c.c_char_p, u32, u32)
InstanceInfo = struct(u32, ptr, u32, ptr, u32, ptr, u32, ptr)
QueueInfo = struct(u32, ptr, u32, u32, u32, ptr)
DeviceInfo = struct(u32, ptr, u32, u32, ptr, u32, ptr, u32, ptr, ptr)
BufferInfo = struct(u32, ptr, u32, u64, u32, u32, u32, ptr)
AllocateInfo = struct(u32, ptr, u64, u32)
PoolInfo = struct(u32, ptr, u32, u32)
CommandsInfo = struct(u32, ptr, u64, u32, u32)
BeginInfo = struct(u32, ptr, u32, ptr)
FenceInfo = struct(u32, ptr, u32)
SubmitInfo = struct(u32, ptr, u32, ptr, ptr, u32, ptr, u32, ptr)
Copy = struct(u64, u64, u64)
Requirements = struct(u64, u64, u32)


def call(name, *args):
    result = getattr(vk, name)(*args)
    if result != 0:
        sys.exit(f"{name}: VkResult {result}")


def command(name, *args):
    f = getattr(vk, name)
    f.restype = None
    f(*args)


def main():
    wanted = sys.argv[1] if len(sys.argv) > 1 else "notvm"
    application = ApplicationInfo(0, None, b"guest-check", 1, None, 0, (1 << 22) | (2 << 12))
    info = InstanceInfo(1, None, 0, c.cast(c.pointer(application), ptr), 0, None, 0, None)
    instance = ptr()
    call("vkCreateInstance", c.byref(info), None, c.byref(instance))

    count = u32(8)
    found = (ptr * 8)()
    call("vkEnumeratePhysicalDevices", instance, c.byref(count), found)
    for physical in found[: count.value]:
        properties = c.create_string_buffer(2048)
        command("vkGetPhysicalDeviceProperties", ptr(physical), properties)
        # deviceName follows five 32-bit words.
        name = c.string_at(c.addressof(properties) + 20).decode()
        if wanted in name:
            break
    else:
        sys.exit(f"no GPU with {wanted!r} in its name")
    print("GPU:", name)

    priority = c.c_float(1.0)
    queues = QueueInfo(2, None, 0, 0, 1, c.cast(c.pointer(priority), ptr))
    info = DeviceInfo(3, None, 0, 1, c.cast(c.pointer(queues), ptr), 0, None, 0, None, None)
    device = ptr()
    call("vkCreateDevice", ptr(physical), c.byref(info), None, c.byref(device))
    queue = ptr()
    command("vkGetDeviceQueue", device, 0, 0, c.byref(queue))

    size = 1 << 16

    def buffer():
        info = BufferInfo(12, None, 0, size, 3, 0, 0, None)  # TRANSFER_SRC | TRANSFER_DST
        out, memory, address, needs = u64(), u64(), ptr(), Requirements()
        call("vkCreateBuffer", device, c.byref(info), None, c.byref(out))
        command("vkGetBufferMemoryRequirements", device, out, c.byref(needs))
        allocate = AllocateInfo(5, None, needs.f0, 0)
        call("vkAllocateMemory", device, c.byref(allocate), None, c.byref(memory))
        call("vkBindBufferMemory", device, out, memory, u64(0))
        call("vkMapMemory", device, memory, u64(0), u64(size), 0, c.byref(address))
        return out, address

    (source, written), (copy, read) = buffer(), buffer()
    pattern = bytes(i * 7 % 251 for i in range(size))
    c.memmove(written, pattern, size)

    pool = u64()
    call("vkCreateCommandPool", device, c.byref(PoolInfo(39, None, 0, 0)), None, c.byref(pool))
    commands = ptr()
    info = CommandsInfo(40, None, pool.value, 0, 1)
    call("vkAllocateCommandBuffers", device, c.byref(info), c.byref(commands))
    call("vkBeginCommandBuffer", commands, c.byref(BeginInfo(42, None, 1, None)))
    region = Copy(0, 0, size)
    command("vkCmdCopyBuffer", commands, source, copy, 1, c.byref(region))
    # And a fill over the second half of the copy, after it.
    command("vkCmdPipelineBarrier", commands, 0x1000, 0x1000, 0, 0, None, 0, None, 0, None)
    command("vkCmdFillBuffer", commands, copy, u64(size // 2), u64(size // 2), u32(0x5A5A5A5A))
    call("vkEndCommandBuffer", commands)

    fence = u64()
    call("vkCreateFence", device, c.byref(FenceInfo(8, None, 0)), None, c.byref(fence))
    buffers = (ptr * 1)(commands.value)
    submit = SubmitInfo(4, None, 0, None, None, 1, c.cast(buffers, ptr), 0, None)
    call("vkQueueSubmit", queue, 1, c.byref(submit), fence)
    call("vkWaitForFences", device, 1, c.byref(fence), 1, u64(10**10))

    got = c.string_at(read, size)
    good = got == pattern[: size // 2] + b"\x5a" * (size // 2)
    print("read back:", "right" if good else "WRONG")
    sys.exit(0 if good else 1)


if __name__ == "__main__":
    main()
