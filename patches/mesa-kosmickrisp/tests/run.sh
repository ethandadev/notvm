#!/bin/bash
# Draws with a geometry shader on the Mac's KosmicKrisp and counts pixels (green is from the geometry shader). Needs
# glslangValidator and the Vulkan loader (brew install glslang vulkan-loader vulkan-headers). Run from any folder:
#   VK_DRIVER_FILES=<folder from scripts/build-kosmickrisp.sh> patches/mesa-kosmickrisp/tests/run.sh
# Every line must print green=1352 (triangle tests), green=52 (line test) or green=624 (quad test); there are 16.
# The two wireframe lines are apart from those: they have no geometry shader, so their pixels are red.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
W=$(mktemp -d)
FAILED=
cd "$W"
for f in vert vert_adj frag gs_tri gs_dyn gs_adj gs_inst gs_outline; do
  case $f in vert*) s=vert;; frag) s=frag;; *) s=geom;; esac
  glslangValidator -V -S $s "$HERE/$f.glsl" -o "$f.spv" >/dev/null
done
cc -O1 -I/opt/homebrew/include "$HERE/gstest.c" -o gstest -L/opt/homebrew/lib -lvulkan -Wl,-rpath,/opt/homebrew/lib
cc -O1 -I/opt/homebrew/include "$HERE/imgtest.c" -o imgtest -L/opt/homebrew/lib -lvulkan -Wl,-rpath,/opt/homebrew/lib
cc -O1 -I/opt/homebrew/include "$HERE/viewtest.c" -o viewtest -L/opt/homebrew/lib -lvulkan -Wl,-rpath,/opt/homebrew/lib
cc -O1 -I/opt/homebrew/include "$HERE/boundstest.c" -o boundstest -L/opt/homebrew/lib -lvulkan -Wl,-rpath,/opt/homebrew/lib
glslangValidator -V -S comp "$HERE/bounds.glsl" -o bounds.spv >/dev/null
glslangValidator -V -S comp "$HERE/border.glsl" -o border.spv >/dev/null
cc -O1 -I/opt/homebrew/include "$HERE/bordertest.c" -o bordertest -L/opt/homebrew/lib -lvulkan -Wl,-rpath,/opt/homebrew/lib
echo "== border colours, as colour and shadow: opaque black 0.0 1 1, custom 0.1 the same but 0.1, custom 0.9 0.9 0 0"
./bordertest
echo "== an image of an unsupported format: size 0 align 1"
./imgtest
echo "== image views, among them ones that Metal does not have: every line ok"
./viewtest || FAILED="$FAILED viewtest"
echo "== counts, offsets and indices at the driver's limits and past them: every line ok, 0 wrong"
./boundstest || FAILED="$FAILED boundstest"
while read -r t; do
  echo "== $t"
  ./gstest $t 2>&1 | tail -3 | cut -c1-200
done <<'LIST'
vert.spv gs_tri.spv tri draw
vert.spv gs_tri.spv tri idx
vert.spv gs_tri.spv tri ind
vert.spv gs_tri.spv tri idxind
vert.spv gs_dyn.spv tri draw
vert.spv gs_dyn.spv tri idx
vert.spv gs_dyn.spv tri ind
vert.spv gs_dyn.spv tri idxind
vert_adj.spv gs_adj.spv adj draw
vert_adj.spv gs_adj.spv adj idx
vert_adj.spv gs_adj.spv adj ind
vert.spv gs_inst.spv tri draw
vert_adj.spv gs_outline.spv adj draw
vert_adj.spv gs_outline.spv adj idx
vert_adj.spv gs_outline.spv adj ind
LIST
echo "== wireframe (fillModeNonSolid): edges only, a few hundred red pixels, then the filled triangle, red=1352"
WIRE=1 ./gstest vert.spv - tri draw
./gstest vert.spv - tri draw
echo "== instanced, dynamic count"
INST=3 ./gstest vert.spv gs_dyn.spv tri inst
rm -rf "$W"
[ -z "$FAILED" ] || { echo "error: wrong lines above, in:$FAILED" >&2; exit 1; }
