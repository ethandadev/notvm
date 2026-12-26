#version 450
// The textured cube of the bench, its corners from the vertex's number. The .spv beside it is made with `glslang -V`.
layout(push_constant) uniform P { mat4 m; } p;
layout(location = 0) out vec2 uv;
layout(location = 1) out float light;
void main() {
    int face = gl_VertexIndex / 6;
    int axis = face / 2;
    float side = (face & 1) == 0 ? -1.0 : 1.0;
    const vec2 corners[6] = vec2[](vec2(0, 0), vec2(1, 0), vec2(1, 1), vec2(0, 0), vec2(1, 1), vec2(0, 1));
    vec2 corner = corners[gl_VertexIndex % 6];
    vec3 at;
    at[axis] = side;
    at[(axis + 1) % 3] = corner.x * 2.0 - 1.0;
    at[(axis + 2) % 3] = corner.y * 2.0 - 1.0;
    uv = corner;
    light = 0.4 + 0.1 * float(face);
    gl_Position = p.m * vec4(at, 1.0);
}
