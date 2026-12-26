#version 450
// As vkcube's: the cube's corners are in the uniform block, picked by the vertex's number.
layout(std140, set = 0, binding = 0) uniform Cube {
    mat4 mvp;
    vec4 position[36];
    vec4 attr[36];
} cube;
layout(location = 0) out vec4 texcoord;
layout(location = 1) out vec3 frag_pos;

void main() {
    texcoord = cube.attr[gl_VertexIndex];
    gl_Position = cube.mvp * cube.position[gl_VertexIndex];
    frag_pos = gl_Position.xyz;
}
