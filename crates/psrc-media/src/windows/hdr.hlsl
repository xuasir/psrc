Texture2D<float> lumaPlane : register(t0);
Texture2D<float2> chromaPlane : register(t1);
SamplerState sampling : register(s0);
cbuffer Parameters : register(b0) {
    float4 crop;       // 原始纹理中的 UV 起点与跨度
    float4 processing; // HDR 输出、纹理 texel、锐化强度
};
struct Vertex { float4 position : SV_POSITION; float2 uv : TEXCOORD0; };
Vertex vs_main(uint id : SV_VertexID) {
    Vertex output;
    float2 uv = float2((id << 1) & 2, id & 2);
    output.position = float4(uv.x * 2 - 1, 1 - uv.y * 2, 0, 1);
    output.uv = crop.xy + uv * crop.zw;
    return output;
}
float3 pq_to_nits(float3 value) {
    float3 p = pow(saturate(value), 32.0 / 2523.0);
    return 10000 * pow(max(p - 3424.0 / 4096.0, 0) / (2413.0 / 128.0 - 2392.0 / 128.0 * p), 16384.0 / 2610.0);
}
float3 to_srgb(float3 value) {
    value = saturate(value);
    float3 low = 12.92 * value;
    float3 high = 1.055 * pow(value, 1.0 / 2.4) - 0.055;
    return float3(value.r <= 0.0031308 ? low.r : high.r,
                  value.g <= 0.0031308 ? low.g : high.g,
                  value.b <= 0.0031308 ? low.b : high.b);
}
float4 ps_main(Vertex input) : SV_TARGET {
    float yCode = lumaPlane.Sample(sampling, input.uv);
    if (processing.w > 0) {
        float neighbours = lumaPlane.Sample(sampling, input.uv + float2(processing.y, 0))
                         + lumaPlane.Sample(sampling, input.uv - float2(processing.y, 0))
                         + lumaPlane.Sample(sampling, input.uv + float2(0, processing.z))
                         + lumaPlane.Sample(sampling, input.uv - float2(0, processing.z));
        yCode += processing.w * (yCode - neighbours * 0.25);
    }
    // P010 有限范围 BT.2020；码值保存在 16 位纹理的高 10 位。
    float y = (yCode - 4096.0 / 65535.0) / (56064.0 / 65535.0);
    float2 uv = (chromaPlane.Sample(sampling, input.uv) - 32768.0 / 65535.0) / (57344.0 / 65535.0);
    float3 encoded = float3(y + 1.4746 * uv.y, y - 0.164553 * uv.x - 0.571353 * uv.y, y + 1.8814 * uv.x);
    if (processing.x > 0.5) return float4(saturate(encoded), 1);
    float3 nits = pq_to_nits(encoded);
    float3 linear = max(mul(float3x3(1.66049, -0.58764, -0.07285,
                                   -0.12455, 1.13290, -0.00835,
                                   -0.01815, -0.10058, 1.11873), nits), 0) / 100;
    float luminance = max(dot(linear, float3(0.2126, 0.7152, 0.0722)), 0.000001);
    float mapped = min(luminance * (1 + luminance / 100) / (1 + luminance), 1);
    return float4(to_srgb(linear * mapped / luminance), 1);
}
