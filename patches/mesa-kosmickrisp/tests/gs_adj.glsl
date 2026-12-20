#version 450
layout(lines_adjacency) in;
layout(line_strip, max_vertices=2) out;
layout(location=0) in vec4 vcol[];
layout(location=0) out vec4 c;
void main(){
  gl_Position=gl_in[1].gl_Position; c=vec4(0,1,0,1); EmitVertex();
  gl_Position=gl_in[2].gl_Position; c=vec4(0,1,0,1); EmitVertex();
  EndPrimitive();
}
