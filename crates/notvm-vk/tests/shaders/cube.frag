#version 450
// Red is the texture's; green and blue tell the normal that dFdx and dFdy give, as vkcube finds it.
layout(set = 0, binding = 1) uniform sampler2D tex;
layout(location = 0) in vec4 texcoord;
layout(location = 1) in vec3 frag_pos;
layout(location = 0) out vec4 color;

void main() {
    vec3 normal = normalize(cross(dFdx(frag_pos), dFdy(frag_pos)));
    color = vec4(texture(tex, texcoord.xy).r, 0.5 + 0.5 * normal.x, 0.5 + 0.5 * normal.z, 1.0);
}
