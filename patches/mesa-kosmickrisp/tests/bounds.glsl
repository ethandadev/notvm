#version 450
// Sums up what the descriptors and push constants of boundstest.c lead to.
layout(local_size_x = 1) in;
layout(set = 0, binding = 0) readonly buffer A { uint v; } a[2];
layout(set = 0, binding = 1) readonly buffer B { uint v; } b;
layout(set = 0, binding = 2) readonly buffer C { uint v; } c;
layout(set = 0, binding = 3) buffer O { uint o[4]; };
layout(push_constant) uniform P { layout(offset = 252) uint last; };
void main() {
    o[0] = a[0].v + a[1].v * 10 + b.v * 100;
    o[1] = c.v;
    o[2] = last;
}
