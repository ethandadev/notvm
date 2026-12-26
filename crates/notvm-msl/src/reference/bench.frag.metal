#include <metal_stdlib>
using namespace metal;

struct In { float4 col [[user(locn0)]]; };

fragment float4 fragment_main(In in [[stage_in]]) {
    return in.col * 1.0;
}
