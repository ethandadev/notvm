#version 450
// A rectangle of the clip space at one depth, its corners named counter-clockwise as seen on the
// screen.
layout(push_constant) uniform Push {
    vec4 rect; // left, top, right, bottom
    vec4 color;
    float depth;
    float level;
} push;
layout(location = 0) out vec2 uv;

void main() {
    const vec2 corners[6] = vec2[](vec2(0, 0), vec2(0, 1), vec2(1, 0), vec2(1, 0), vec2(0, 1), vec2(1, 1));
    uv = corners[gl_VertexIndex];
    gl_Position = vec4(mix(push.rect.xy, push.rect.zw, uv), push.depth, 1.0);
}
