#version 450
// The bench's vertex shader. The .spv files beside it are made with `glslang -V`; tests of the translator read them too.
layout(push_constant) uniform P { mat4 m; } p;
layout(set = 0, binding = 0) uniform U { vec4 c; } u;
layout(location = 0) in vec4 pos;
layout(location = 0) out vec4 col;
void main() { gl_Position = p.m * pos; col = u.c; }
