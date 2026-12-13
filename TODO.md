# To do

## 1. Graphics that are good, not experimental

3D acceleration should be very fast, work, have little to no bugs, and be something nobody has to think about.

- DirectX 11 and 12 and OpenGL in Windows, drawn by the Mac's GPU through Metal, as Parallels does.
- Full 3D in Linux too.
- One better than that: Vulkan as well, in both.
- Still as little like a virtual machine as possible.

Where it stands: 3D is experimental and for Linux only; Windows draws in software. Windows needs a graphics driver of
its own for ARM, which is the largest piece of this. A fast GPU on a Mac has to be a virtual device, so a machine
using one can tell; hiding it and speeding it up pull against each other, and that trade-off has to be worked out.
