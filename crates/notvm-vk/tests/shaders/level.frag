#version 450
// One level of an image, with the sampler in a descriptor of its own.
layout(set = 0, binding = 2) uniform texture2D tex;
layout(set = 0, binding = 3) uniform sampler nearest;
layout(push_constant) uniform Push {
    vec4 rect;
    vec4 color;
    float depth;
    float level;
} push;
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 color;

void main() {
    color = textureLod(sampler2D(tex, nearest), uv, push.level);
}
