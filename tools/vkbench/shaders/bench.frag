#version 450
// bench.frag.spv has a SCALE of 1.0, half.frag.spv one of 0.5.
layout(location = 0) in vec4 col;
layout(location = 0) out vec4 o;
void main() { o = col * SCALE; }
