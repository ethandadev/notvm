//! The few functions of our own that the output may use. SPIR-V gives a value where Metal's
//! language would leave one undefined, so each is written to be defined for every input.

pub(crate) fn source(name: &str) -> &'static str {
    match name {
        "nv_udiv" => "template <typename T> static T nv_udiv(T a, T b) { return a / select(b, T(1u), b == T(0u)); }\n",
        "nv_umod" => "template <typename T> static T nv_umod(T a, T b) { return a % select(b, T(1u), b == T(0u)); }\n",
        "nv_sdiv" => concat!(
            "template <typename T> static T nv_sdiv(T a, T b) {\n",
            "    return a / select(b, T(1), (b == T(0)) || ((a == T(as_type<int>(0x80000000u))) && (b == T(-1))));\n}\n",
        ),
        "nv_srem" => concat!(
            "template <typename T> static T nv_srem(T a, T b) {\n",
            "    return a % select(b, T(1), (b == T(0)) || ((a == T(as_type<int>(0x80000000u))) && (b == T(-1))));\n}\n",
        ),
        "nv_smod" => concat!(
            "template <typename T> static T nv_smod(T a, T b) {\n",
            "    T r = a % select(b, T(1), (b == T(0)) || ((a == T(as_type<int>(0x80000000u))) && (b == T(-1))));\n",
            "    return select(r, r + b, (r != T(0)) && ((r < T(0)) != (b < T(0))));\n}\n",
        ),
        "nv_fmod" => "template <typename T> static T nv_fmod(T a, T b) { return a - b * floor(a / b); }\n",
        "nv_refract" => concat!(
            "static float nv_refract(float i, float n, float eta) {\n",
            "    float d = n * i;\n    float k = 1.0f - eta * eta * (1.0f - d * d);\n",
            "    return k < 0.0f ? 0.0f : eta * i - (eta * d + sqrt(k)) * n;\n}\n",
        ),
        "nv_insert" => concat!(
            "template <typename T> static T nv_insert(T base, T insert, uint offset, uint count) {\n",
            "    uint o = min(offset, 32u);\n    return insert_bits(base, insert, o, min(count, 32u - o));\n}\n",
        ),
        "nv_extract" => concat!(
            "template <typename T> static T nv_extract(T base, uint offset, uint count) {\n",
            "    uint o = min(offset, 32u);\n    return extract_bits(base, o, min(count, 32u - o));\n}\n",
        ),
        "nv_find_lsb" => concat!(
            "template <typename I, typename U> static I nv_find_lsb(U x) {\n",
            "    return select(I(ctz(x)), I(-1), x == U(0u));\n}\n",
        ),
        "nv_find_umsb" => concat!(
            "template <typename I, typename U> static I nv_find_umsb(U x) {\n",
            "    return I(31) - I(clz(x));\n}\n",
        ),
        "nv_find_smsb" => concat!(
            "template <typename I, typename U> static I nv_find_smsb(I x) {\n",
            "    U y = as_type<U>(select(x, ~x, x < I(0)));\n    return I(31) - I(clz(y));\n}\n",
        ),
        _ => "",
    }
}
