#include <metal_stdlib>
using namespace metal;

struct Descriptor { ulong first; ulong second; };
struct Root {
    constant Descriptor* set0; // byte 0
    uint dynamic0;             // byte 8, then nothing up to byte 16
    uint nothing;
    float4x4 m;                // byte 16: the push constants
};
struct U { float4 c; };
struct In { float4 pos [[attribute(0)]]; };
struct Out { float4 position [[position]]; float4 col [[user(locn0)]]; };

vertex Out vertex_main(In in [[stage_in]], constant Root& root [[buffer(0)]]) {
    constant U& u = *reinterpret_cast<constant U*>(root.set0[0].first + root.dynamic0);
    Out out;
    out.position = root.m * in.pos;
    out.col = u.c;
    out.position.y = -out.position.y;
    return out;
}
