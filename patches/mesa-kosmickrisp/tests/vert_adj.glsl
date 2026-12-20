#version 450
layout(location=0) out vec4 vcol;
void main(){
  // 4 vertices per line-adjacency primitive: a b c d, the line is b-c
  vec2 p[4] = vec2[](vec2(-1,-1), vec2(-0.8,0.0), vec2(0.8,0.0), vec2(1,1));
  gl_Position = vec4(p[gl_VertexIndex % 4], 0, 1);
  vcol = vec4(1,0,0,1);
}
