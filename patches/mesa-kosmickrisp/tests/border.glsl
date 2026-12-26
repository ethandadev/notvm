#version 450
layout(local_size_x=1) in;
layout(set=0,binding=0) uniform sampler2D t;
layout(set=0,binding=1) uniform sampler2DShadow s;
layout(set=0,binding=2) buffer O { vec4 o[]; };
void main() {
  o[0] = textureLod(t, vec2(3), 0);
  o[1] = vec4(textureLod(s, vec3(3, 3, .3), 0), textureLod(s, vec3(3, 3, .7), 0), 0, 0);
}
