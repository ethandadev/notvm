#version 450
layout(lines_adjacency) in;
layout(triangle_strip, max_vertices=4) out;
layout(location=0) in vec4 vcol[];
layout(location=0) out vec4 c;
void main(){
  vec2 a = gl_in[1].gl_Position.xy, b = gl_in[2].gl_Position.xy;
  // emit only when the prim id is 0 (dynamic condition), a quad around the line
  if (gl_PrimitiveIDIn == 0 && vcol[0].r > 0.5) {
    vec2 d = normalize(b-a); vec2 n = vec2(-d.y,d.x)*0.2;
    gl_Position=vec4(a+n,0,1); c=vec4(0,1,0,1); EmitVertex();
    gl_Position=vec4(a-n,0,1); c=vec4(0,1,0,1); EmitVertex();
    gl_Position=vec4(b+n,0,1); c=vec4(0,1,0,1); EmitVertex();
    gl_Position=vec4(b-n,0,1); c=vec4(0,1,0,1); EmitVertex();
    EndPrimitive();
  }
}
