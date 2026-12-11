#include <metal_stdlib>
using namespace metal;

struct VideoUniforms {
    float4 geometry;
    float4 range;
    float4 coefficients;
    float4 processing;
    float4 primary0;
    float4 primary1;
    float4 primary2;
    float4 deband;
};
uint psPixelHash(uint2 pixel) {
    uint value = pixel.x * 1973u + pixel.y * 9277u + 89173u;
    value = (value ^ (value >> 16)) * 2246822519u;
    return value ^ (value >> 13);
}
float4 psReadClamped(texture2d<float, access::read> image, int2 pixel) {
    return image.read(uint2(clamp(pixel, int2(0), int2(image.get_width()-1, image.get_height()-1))));
}
// 源平面只平滑小幅码值阶梯，四邻域差同时保护真实边缘；颗粒在最终显示阶段添加。
kernel void psVideoDeband(texture2d<float, access::read> source [[texture(0)]],
                          texture2d<float, access::write> target [[texture(1)]],
                          constant float4 &parameters [[buffer(0)]], uint2 pixel [[thread_position_in_grid]]) {
    if(pixel.x >= target.get_width() || pixel.y >= target.get_height()) return;
    float4 center = source.read(pixel);
    uint random = psPixelHash(pixel), radius = uint(max(1.0f, parameters.y));
    int2 offset = int2(1 + random % radius, 1 + (random >> 8) % radius), point = int2(pixel);
    float4 a=psReadClamped(source,point+offset), b=psReadClamped(source,point-offset);
    float4 c=psReadClamped(source,point+int2(-offset.y,offset.x)), d=psReadClamped(source,point+int2(offset.y,-offset.x));
    float4 average=(a+b+c+d)*0.25;
    float4 maximum=max(max(abs(a-center),abs(b-center)),max(abs(c-center),abs(d-center)));
    bool4 smooth=(maximum <= parameters.x*2) & (abs(average-center) <= parameters.x);
    target.write(select(center,average,smooth),pixel);
}
float3 psDisplayDither(float3 color, float grain, float2 position) {
    if(grain <= 0) return color;
    // 固定像素图样避免静止画面闪烁；以显示编码的局部斜率控制线性空间噪声。
    float noise=float(psPixelHash(uint2(position)))/4294967295.0-0.5;
    float3 slope=max(float3(1.0/12.92), (2.4/1.055)*pow(max(color,0.0),float3(1.0-1.0/2.4)));
    return max(color + noise*grain*slope,0.0);
}
struct VertexOut { float4 position [[position]]; float2 uv; };
vertex VertexOut psVideoVertex(uint id [[vertex_id]], constant VideoUniforms &u [[buffer(0)]]) {
    const float2 positions[] = {{-1,-1},{1,-1},{-1,1},{1,1}};
    const float2 uv[] = {{0,1},{1,1},{0,0},{1,0}};
    return {float4(positions[id] * u.geometry.xy, 0, 1), uv[id] + u.geometry.zw};
}
float4 cubic(float t) {
    float t2=t*t, t3=t2*t;
    return float4(-0.5*t+t2-0.5*t3, 1-2.5*t2+1.5*t3, 0.5*t+2*t2-1.5*t3, -0.5*t2+0.5*t3);
}
float4 bicubic(texture2d<float> image, sampler s, float2 uv) {
    float2 size=float2(image.get_width(),image.get_height());
    float2 p=uv*size-0.5, base=floor(p), f=fract(p);
    float4 wx=cubic(f.x), wy=cubic(f.y), color=0;
    for(int y=0;y<4;y++) for(int x=0;x<4;x++) color+=image.sample(s,(base+float2(x-1,y-1)+0.5)/size)*wx[x]*wy[y];
    return color;
}
inline float3 psVideoEOTF(float3 color, float transfer) {
    color=max(color,0.0);
    if(transfer==1) {
        const float m1=2610.0/16384.0,m2=2523.0/32.0,c1=3424.0/4096.0,c2=2413.0/128.0,c3=2392.0/128.0;
        float3 p=pow(color,float3(1/m2));
        return pow(max(p-c1,0.0)/max(c2-c3*p,1e-6),float3(1/m1))*(10000.0/203.0);
    }
    if(transfer==2) {
        const float a=0.17883277,b=0.28466892,c=0.55991073;
        float3 linear=select(color*color/3.0,(exp((color-c)/a)+b)/12.0,color>0.5);
        return pow(linear,float3(1.2))*(1000.0/203.0);
    }
    return select(color/4.5,pow((color+0.099)/1.099,float3(1.0/0.45)),color>=0.081);
}
inline float psVideoOETF(float luma, float transfer) {
    float v = max(luma, 0.0);
    if (transfer == 1) {
        const float m1 = 2610.0 / 16384.0, m2 = 2523.0 / 32.0, c1 = 3424.0 / 4096.0, c2 = 2413.0 / 128.0, c3 = 2392.0 / 128.0;
        float ym = pow(clamp(v * (203.0 / 10000.0), 0.0, 1.0), m1);
        return pow((c1 + c2 * ym) / (1.0 + c3 * ym), m2);
    }
    if (transfer == 2) {
        const float a = 0.17883277, b = 0.28466892, c = 0.55991073;
        float linear = pow(max(v * (203.0 / 1000.0), 0.0), 1.0 / 1.2);
        return linear <= (1.0 / 12.0) ? sqrt(3.0 * linear) : a * log(max(12.0 * linear - b, 1e-6)) + c;
    }
    return v < 0.018 ? v * 4.5 : 1.099 * pow(v, 0.45) - 0.099;
}
float3 psVideoLinearColor(float y, float2 uv, float4 range, float4 coefficients,
                                 float4 processing, float3x3 primaries) {
    y=(y-range.x)/range.y;
    uv=(uv-range.z)/range.w;
    float kr=coefficients.x,kb=coefficients.y,kg=1-kr-kb;
    float3 rgb=float3(y+2*(1-kr)*uv.y, y-2*kb*(1-kb)/kg*uv.x-2*kr*(1-kr)/kg*uv.y, y+2*(1-kb)*uv.x);
    float3 linear=primaries*psVideoEOTF(rgb,processing.x);
    if(processing.x>0) {
        // 依据当前屏幕 EDR 余量连续压缩高光，保留中低亮度和颜色比例。
        float peak=max(max(linear.r,linear.g),linear.b), limit=processing.y, knee=limit*0.75;
        if(peak>knee) { float mapped=limit-limit*0.25*exp(-(peak-knee)/(limit*0.25)); linear*=mapped/max(peak,1e-6); }
    }
    return max(linear, 0.0);
}
fragment float4 psVideoFragment(VertexOut in [[stage_in]], texture2d<float> luma [[texture(0)]], texture2d<float> chroma [[texture(1)]], sampler s [[sampler(0)]], constant VideoUniforms &u [[buffer(0)]]) {
    float y=u.processing.w>0 ? bicubic(luma,s,in.uv).r : luma.sample(s,in.uv).r;
    float2 uv=u.processing.w>0 ? bicubic(chroma,s,in.uv).rg : chroma.sample(s,in.uv).rg;
    if(u.processing.z>0) {
        float2 d=1.0/float2(luma.get_width(),luma.get_height());
        float blur=(luma.sample(s,in.uv+float2(d.x,0)).r+luma.sample(s,in.uv-float2(d.x,0)).r+luma.sample(s,in.uv+float2(0,d.y)).r+luma.sample(s,in.uv-float2(0,d.y)).r)*0.25;
        y+=clamp(y-blur,-0.08,0.08)*u.processing.z;
    }
    float3 linear = psVideoLinearColor(y, uv, u.range, u.coefficients, u.processing,
                                      float3x3(u.primary0.xyz, u.primary1.xyz, u.primary2.xyz));
    return float4(psDisplayDither(max(linear,0.0),u.deband.z,in.position.xy),1);
}
fragment float4 psVideoTextureFragment(VertexOut in [[stage_in]], texture2d<float> image [[texture(0)]], sampler s [[sampler(0)]], constant VideoUniforms &u [[buffer(0)]]) {
    float3 color=image.sample(s,in.uv).rgb;
    if(u.processing.z>0) {
        float2 delta=1.0/float2(image.get_width(),image.get_height());
        const float3 lumaCoeff=float3(0.2126,0.7152,0.0722);
        float centerLuma=max(dot(color,lumaCoeff),0.0);
        // 在与原帧一致的感知传递域做亮度锐化，消除非 MetalFX 路径下原帧与中间帧交替锐度/高光跳变。
        float p=psVideoOETF(centerLuma,u.processing.x);
        float pBlur=(psVideoOETF(max(dot(image.sample(s,in.uv+float2(delta.x,0)).rgb,lumaCoeff),0.0),u.processing.x)+
                     psVideoOETF(max(dot(image.sample(s,in.uv-float2(delta.x,0)).rgb,lumaCoeff),0.0),u.processing.x)+
                     psVideoOETF(max(dot(image.sample(s,in.uv+float2(0,delta.y)).rgb,lumaCoeff),0.0),u.processing.x)+
                     psVideoOETF(max(dot(image.sample(s,in.uv-float2(0,delta.y)).rgb,lumaCoeff),0.0),u.processing.x))*0.25;
        float sharpened=max(p+clamp(p-pBlur,-0.08,0.08)*u.processing.z,0.0);
        float targetLuma=psVideoEOTF(float3(sharpened),u.processing.x).x;
        if(centerLuma>1e-5) color=max(color*(targetLuma/centerLuma),0.0);
        else color=max(color+max(targetLuma-centerLuma,0.0),0.0);
        float peak=max(max(color.r,color.g),color.b);
        if(u.processing.x>0 && peak>u.processing.y) color*=u.processing.y/peak;
    }
    return float4(psDisplayDither(color,u.deband.z,in.position.xy),1);
}
