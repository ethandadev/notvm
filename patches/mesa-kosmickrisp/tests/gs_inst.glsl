#version 450
layout(triangles, invocations=2) in;
layout(triangle_strip, max_vertices=3) out;
layout(location=0) in vec4 vcol[];
layout(location=0) out vec4 c;
void main(){
  for(int i=0;i<3;i++){ gl_Position=gl_in[i].gl_Position + vec4(0,0,0,0); c=vec4(0,1,0,1); EmitVertex(); }
  EndPrimitive();
}
