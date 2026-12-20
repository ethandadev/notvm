#version 450
layout(triangles) in;
layout(triangle_strip, max_vertices=6) out;
layout(location=0) in vec4 vcol[];
layout(location=0) out vec4 c;
void main(){
  int n = int(vcol[0].r) * 3;   // 3 at run time
  for(int i=0;i<n;i++){ gl_Position=gl_in[i%3].gl_Position; c=vec4(0,1,0,1); EmitVertex(); }
  EndPrimitive();
}
