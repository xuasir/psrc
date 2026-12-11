#include <metal_stdlib>
using namespace metal;

// 同一 Metal 库链接 PSVideo.metal 中的原帧色彩转换。
float3 psVideoLinearColor(float y, float2 uv, float4 range, float4 coefficients, float4 processing, float3x3 primaries);

// MARK: - iOS 纯 Metal 轻量双向光流帧生成管线（兼容 8-bit NV12 与 10-bit P010 HDR）

struct PSFGPyramidParams {
    float2 yRange;
    float2 padding;
};

struct PSFGOpticalFlowParams {
    float2 coarseToFineScale;
    int radius;
    int hasCoarse;
};

struct PSFGSceneCutState {
    float meanAbsDiff;
    float changedRatio;
    uint isSceneCut;
    uint padding;
};

struct PSFGWarpUniforms {
    float4 range;
    float4 coefficients;
    float4 processing;
    float4 primary0;
    float4 primary1;
    float4 primary2;
    float2 flowToUvScale;
    float2 padding;
};

// 直接从 8-bit NV12 或 10-bit P010 的 Y 平面做 2x2 抗混叠降采样，按有效码值范围归一化到 [0, 1]。
kernel void psFGPyramidFromY(
    texture2d<float, access::sample> sourceY [[texture(0)]],
    texture2d<half, access::write> output [[texture(1)]],
    constant PSFGPyramidParams& params [[buffer(0)]],
    uint2 gid [[thread_position_in_grid]]) {
    uint outW = output.get_width();
    uint outH = output.get_height();
    if (gid.x >= outW || gid.y >= outH) return;
    constexpr sampler s(coord::normalized, address::clamp_to_edge, filter::linear);
    float2 invOut = 1.0 / float2(outW, outH);
    float2 base = (float2(gid) + 0.5) * invOut;
    float2 d = 0.25 * invOut;
    float rawY = 0.25 * (
        sourceY.sample(s, base + float2(-d.x, -d.y)).r +
        sourceY.sample(s, base + float2( d.x, -d.y)).r +
        sourceY.sample(s, base + float2(-d.x,  d.y)).r +
        sourceY.sample(s, base + float2( d.x,  d.y)).r);
    float yNorm = saturate((rawY - params.yRange.x) / max(params.yRange.y, 1e-5f));
    output.write(half4(half(yNorm), 0, 0, 0), gid);
}

// 金字塔逐级 4-tap 抗混叠降采样（L0 -> L1 -> L2 -> L3）。
kernel void psFGPyramidDownsample(
    texture2d<half, access::sample> source [[texture(0)]],
    texture2d<half, access::write> output [[texture(1)]],
    uint2 gid [[thread_position_in_grid]]) {
    uint outW = output.get_width();
    uint outH = output.get_height();
    if (gid.x >= outW || gid.y >= outH) return;
    constexpr sampler s(coord::normalized, address::clamp_to_edge, filter::linear);
    float2 invOut = 1.0 / float2(outW, outH);
    float2 base = (float2(gid) + 0.5) * invOut;
    float2 d = 0.25 * invOut;
    float y = 0.25 * (
        float(source.sample(s, base + float2(-d.x, -d.y)).r) +
        float(source.sample(s, base + float2( d.x, -d.y)).r) +
        float(source.sample(s, base + float2(-d.x,  d.y)).r) +
        float(source.sample(s, base + float2( d.x,  d.y)).r));
    output.write(half4(half(y), 0, 0, 0), gid);
}

// 在最粗层 L3 上单线程组归约检测场景切换（切镜/黑屏/菜单瞬切），零 CPU 往返。
kernel void psFGSceneCutReduce(
    texture2d<half, access::read> prevL3 [[texture(0)]],
    texture2d<half, access::read> currL3 [[texture(1)]],
    device PSFGSceneCutState* state [[buffer(0)]],
    uint2 lid [[thread_position_in_threadgroup]],
    uint2 tsize [[threads_per_threadgroup]]) {
    threadgroup float diffAccum[64];
    threadgroup float changeAccum[64];
    uint width = currL3.get_width();
    uint height = currL3.get_height();
    uint tid = lid.y * tsize.x + lid.x;
    float sumDiff = 0.0;
    float sumChanged = 0.0;
    for (uint y = lid.y; y < height; y += tsize.y) {
        for (uint x = lid.x; x < width; x += tsize.x) {
            float d = abs(float(currL3.read(uint2(x, y)).r) - float(prevL3.read(uint2(x, y)).r));
            sumDiff += d;
            sumChanged += (d > 0.14) ? 1.0 : 0.0;
        }
    }
    diffAccum[tid] = sumDiff;
    changeAccum[tid] = sumChanged;
    threadgroup_barrier(mem_flags::mem_threadgroup);
    for (uint stride = 32; stride > 0; stride >>= 1) {
        if (tid < stride) {
            diffAccum[tid] += diffAccum[tid + stride];
            changeAccum[tid] += changeAccum[tid + stride];
        }
        threadgroup_barrier(mem_flags::mem_threadgroup);
    }
    if (tid == 0) {
        float total = max(1.0, float(width * height));
        float meanDiff = diffAccum[0] / total;
        float changed = changeAccum[0] / total;
        state->meanAbsDiff = meanDiff;
        state->changedRatio = changed;
        state->isSceneCut = (meanDiff > 0.24 && changed > 0.55) ? 1u : 0u;
        state->padding = 0u;
    }
}

inline float psFGPatchCost(
    thread const float patch[9],
    texture2d<half, access::sample> target,
    sampler s,
    float2 center,
    float2 invSize) {
    float c = 0.0;
    int k = 0;
    for (int py = -1; py <= 1; ++py) {
        for (int px = -1; px <= 1; ++px) {
            float b = float(target.sample(s, (center + float2(px, py)) * invSize).r);
            float d = patch[k++] - b;
            c += d * d;
        }
    }
    return c;
}

// 粗层（L3/L2/L1）使用 threadgroup 缓存参考块，执行局部搜索并附带亚像素抛物线拟合。
// 计算从 source 指向 target 的位移 flow：target(p + flow) ≈ source(p)。
kernel void psFGOpticalFlowCoarse(
    texture2d<half, access::read> source [[texture(0)]],
    texture2d<half, access::sample> target [[texture(1)]],
    texture2d<half, access::sample> coarseFlow [[texture(2)]],
    texture2d<half, access::write> outputFlow [[texture(3)]],
    constant PSFGOpticalFlowParams& params [[buffer(0)]],
    uint2 gid [[thread_position_in_grid]],
    uint2 lid [[thread_position_in_threadgroup]],
    uint2 tgid [[threadgroup_position_in_grid]]) {
    threadgroup half tile[10][10];
    int w = int(source.get_width());
    int h = int(source.get_height());
    int2 origin = int2(tgid) * 8 - int2(1, 1);
    uint linear = lid.y * 8 + lid.x;
    for (uint idx = linear; idx < 100; idx += 64) {
        int ty = int(idx / 10);
        int tx = int(idx % 10);
        int2 sp = clamp(origin + int2(tx, ty), int2(0), int2(w - 1, h - 1));
        tile[ty][tx] = source.read(uint2(sp)).r;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    if (int(gid.x) >= w || int(gid.y) >= h) return;

    constexpr sampler s(coord::normalized, address::clamp_to_edge, filter::linear);
    float2 invSize = 1.0 / float2(w, h);
    float2 seed = float2(0.0);
    if (params.hasCoarse != 0) {
        float2 uv = (float2(gid) + 0.5) * invSize;
        seed = float2(coarseFlow.sample(s, uv).xy) * params.coarseToFineScale;
    }

    int lx = int(lid.x) + 1;
    int ly = int(lid.y) + 1;
    float patch[9];
    patch[0] = float(tile[ly - 1][lx - 1]);
    patch[1] = float(tile[ly - 1][lx]);
    patch[2] = float(tile[ly - 1][lx + 1]);
    patch[3] = float(tile[ly][lx - 1]);
    patch[4] = float(tile[ly][lx]);
    patch[5] = float(tile[ly][lx + 1]);
    patch[6] = float(tile[ly + 1][lx - 1]);
    patch[7] = float(tile[ly + 1][lx]);
    patch[8] = float(tile[ly + 1][lx + 1]);

    float2 center = float2(gid) + 0.5;
    float bestCost = 1e9;
    float2 bestFlow = 0;
    int radius = params.radius;
    // 重复纹理在最粗层可能别名成很大的流。细层同时校验原点附近的匹配，
    // 让真实的小位移能推翻错误的粗层预测，低纹理平局时优先保留较短的向量。
    bool checkOrigin = params.hasCoarse != 0 && length(seed) > float(radius) + 0.5;
    for (int search = 0; search < (checkOrigin ? 2 : 1); ++search) {
        int r = radius;
        float2 base = search == 0 ? seed : float2(0.0);
        for (int dy = -r; dy <= r; ++dy) {
            for (int dx = -r; dx <= r; ++dx) {
                float2 flow = base + float2(dx, dy);
                float cost = psFGPatchCost(patch, target, s, center + flow, invSize);
                cost += dot(flow, flow) * 1e-4;
                if (cost < bestCost) {
                    bestCost = cost;
                    bestFlow = flow;
                }
            }
        }
    }

    float2 bestPos = center + bestFlow;
    float c0 = psFGPatchCost(patch, target, s, bestPos, invSize);
    float cxL = psFGPatchCost(patch, target, s, bestPos + float2(-0.5, 0.0), invSize);
    float cxR = psFGPatchCost(patch, target, s, bestPos + float2( 0.5, 0.0), invSize);
    float cyU = psFGPatchCost(patch, target, s, bestPos + float2(0.0, -0.5), invSize);
    float cyD = psFGPatchCost(patch, target, s, bestPos + float2(0.0,  0.5), invSize);
    float subX = 0.0;
    float subY = 0.0;
    float denomX = cxL + cxR - 2.0 * c0;
    if (denomX > 1e-5) subX = clamp(0.25 * (cxL - cxR) / denomX, -0.5, 0.5);
    float denomY = cyU + cyD - 2.0 * c0;
    if (denomY > 1e-5) subY = clamp(0.25 * (cyU - cyD) / denomY, -0.5, 0.5);

    float2 flow = bestFlow + float2(subX, subY);
    outputFlow.write(half4(half2(flow), 0, 0), gid);
}

// 细层（L0）2 次逆向合成亚像素 Lucas-Kanade 精化。
kernel void psFGOpticalFlowRefineLK(
    texture2d<half, access::read> source [[texture(0)]],
    texture2d<half, access::sample> target [[texture(1)]],
    texture2d<half, access::sample> coarseFlow [[texture(2)]],
    texture2d<half, access::write> outputFlow [[texture(3)]],
    constant PSFGOpticalFlowParams& params [[buffer(0)]],
    uint2 gid [[thread_position_in_grid]],
    uint2 lid [[thread_position_in_threadgroup]],
    uint2 tgid [[threadgroup_position_in_grid]]) {
    threadgroup half tile[12][12];
    int w = int(source.get_width());
    int h = int(source.get_height());
    int2 origin = int2(tgid) * 8 - int2(2, 2);
    uint linear = lid.y * 8 + lid.x;
    for (uint idx = linear; idx < 144; idx += 64) {
        int ty = int(idx / 12);
        int tx = int(idx % 12);
        int2 sp = clamp(origin + int2(tx, ty), int2(0), int2(w - 1, h - 1));
        tile[ty][tx] = source.read(uint2(sp)).r;
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    if (int(gid.x) >= w || int(gid.y) >= h) return;

    constexpr sampler s(coord::normalized, address::clamp_to_edge, filter::linear);
    float2 invSize = 1.0 / float2(w, h);
    float2 uv = (float2(gid) + 0.5) * invSize;
    float2 flow = float2(coarseFlow.sample(s, uv).xy) * params.coarseToFineScale;

    int lx = int(lid.x) + 2;
    int ly = int(lid.y) + 2;
    float srcVal[9];
    float ixVal[9];
    float iyVal[9];
    float sxx = 1e-4;
    float syy = 1e-4;
    float sxy = 0.0;
    int k = 0;
    for (int py = -1; py <= 1; ++py) {
        for (int px = -1; px <= 1; ++px) {
            int cx = lx + px;
            int cy = ly + py;
            float c = float(tile[cy][cx]);
            float gx = 0.5 * (float(tile[cy][cx + 1]) - float(tile[cy][cx - 1]));
            float gy = 0.5 * (float(tile[cy + 1][cx]) - float(tile[cy - 1][cx]));
            srcVal[k] = c;
            ixVal[k] = gx;
            iyVal[k] = gy;
            sxx += gx * gx;
            syy += gy * gy;
            sxy += gx * gy;
            k++;
        }
    }
    // 金字塔层间上采样也可能在两条运动边界之间插出错误种子。
    // 在 LK 迭代前用小运动假设检验残差，保留光度误差更低且空间连续的起点。
    if (length(flow) > 3.0) {
        float2 center = float2(gid) + 0.5;
        float bestCost = psFGPatchCost(srcVal, target, s, center + flow, invSize) + dot(flow, flow) * 1e-4;
        for (int dy = -1; dy <= 1; ++dy) for (int dx = -1; dx <= 1; ++dx) {
            float2 shortFlow = float2(dx, dy) * 2.0;
            float cost = psFGPatchCost(srcVal, target, s, center + shortFlow, invSize) + dot(shortFlow, shortFlow) * 1e-4;
            if (cost < bestCost) { bestCost = cost; flow = shortFlow; }
        }
    }
    float det = sxx * syy - sxy * sxy;
    if (det > 1e-6) {
        float invDet = 1.0 / det;
        for (int iter = 0; iter < 2; ++iter) {
            float bx = 0.0;
            float by = 0.0;
            float2 center = float2(gid) + flow + 0.5;
            int idx = 0;
            for (int py = -1; py <= 1; ++py) {
                for (int px = -1; px <= 1; ++px) {
                    float t = float(target.sample(s, (center + float2(px, py)) * invSize).r);
                    float it = srcVal[idx] - t;
                    bx += ixVal[idx] * it;
                    by += iyVal[idx] * it;
                    idx++;
                }
            }
            float2 delta = float2(
                (syy * bx - sxy * by) * invDet,
                (sxx * by - sxy * bx) * invDet);
            float mag = length(delta);
            if (mag > 1.5) delta *= (1.5 / mag);
            flow += delta;
            if (mag < 0.05) break;
        }
    }
    outputFlow.write(half4(half2(flow), 0, 0), gid);
}

// 3x3 亮度与运动向量双边边缘保持空间平滑。
kernel void psFGOpticalFlowSmooth(
    texture2d<half, access::read> flowIn [[texture(0)]],
    texture2d<half, access::read> luma [[texture(1)]],
    texture2d<half, access::write> flowOut [[texture(2)]],
    uint2 gid [[thread_position_in_grid]]) {
    int w = int(flowIn.get_width());
    int h = int(flowIn.get_height());
    if (int(gid.x) >= w || int(gid.y) >= h) return;
    float centerLuma = float(luma.read(gid).r);
    float2 centerFlow = float2(flowIn.read(gid).xy);
    float2 sumFlow = centerFlow * 1.5;
    float sumWeight = 1.5;
    for (int dy = -1; dy <= 1; ++dy) {
        for (int dx = -1; dx <= 1; ++dx) {
            if (dx == 0 && dy == 0) continue;
            uint2 p = uint2(clamp(int2(gid) + int2(dx, dy), int2(0), int2(w - 1, h - 1)));
            float dl = abs(float(luma.read(p).r) - centerLuma);
            float2 nf = float2(flowIn.read(p).xy);
            float df = length(nf - centerFlow);
            float weight = exp(-dl * 14.0 - df * 0.45);
            sumFlow += nf * weight;
            sumWeight += weight;
        }
    }
    flowOut.write(half4(half2(sumFlow / sumWeight), 0, 0), gid);
}

// 复用与 PSVideo.metal 一致的 YUV->RGB、EOTF、色域矩阵和 EDR 压缩；alpha 返回感知域归一化亮度用于遮挡/HUD 判断。
inline float4 psFGSampleLinearColor(
    float2 uv,
    texture2d<float, access::sample> luma,
    texture2d<float, access::sample> chroma,
    constant PSFGWarpUniforms& u,
    sampler s) {
    float rawY = luma.sample(s, uv).r;
    float2 rawUV = chroma.sample(s, uv).rg;
    float y = (rawY - u.range.x) / max(u.range.y, 1e-5f);
    float3 color = psVideoLinearColor(rawY, rawUV, u.range, u.coefficients, u.processing,
                                     float3x3(u.primary0.xyz, u.primary1.xyz, u.primary2.xyz));
    return float4(color, saturate(y));
}

// 单 Pass 双向 NV12/P010 直接 Warp + 前后向一致性遮挡加权 + 静态 HUD 保护，输出扩展线性 rgba16Float。
kernel void psFGOpticalFlowWarp(
    texture2d<float, access::sample> prevLuma [[texture(0)]],
    texture2d<float, access::sample> prevChroma [[texture(1)]],
    texture2d<float, access::sample> currLuma [[texture(2)]],
    texture2d<float, access::sample> currChroma [[texture(3)]],
    texture2d<half, access::sample> flowFwd [[texture(4)]],
    texture2d<half, access::sample> flowBwd [[texture(5)]],
    texture2d<half, access::write> output [[texture(6)]],
    constant PSFGWarpUniforms& u [[buffer(0)]],
    device const PSFGSceneCutState* sceneCut [[buffer(1)]],
    uint2 gid [[thread_position_in_grid]]) {
    uint outW = output.get_width();
    uint outH = output.get_height();
    if (gid.x >= outW || gid.y >= outH) return;

    constexpr sampler s(coord::normalized, address::clamp_to_edge, filter::linear);
    float2 uv = (float2(gid) + 0.5) / float2(outW, outH);

    if (sceneCut->isSceneCut != 0) {
        // Swift 侧在切镜时直接丢弃中间帧租约，此处立即早退以省去整帧色彩转换与显存写出。
        return;
    }

    float2 f0 = float2(flowFwd.sample(s, uv).xy) * u.flowToUvScale;
    float2 b0 = float2(flowBwd.sample(s, uv).xy) * u.flowToUvScale;
    float2 v0 = 0.5 * (b0 - f0);
    float t = u.processing.w;
    float2 bMid = float2(flowBwd.sample(s, clamp(uv - t * v0, 0.0, 1.0)).xy) * u.flowToUvScale;
    float2 fMid = float2(flowFwd.sample(s, clamp(uv + (1.0 - t) * v0, 0.0, 1.0)).xy) * u.flowToUvScale;

    float2 vSym = 0.5 * (bMid - fMid);
    float2 uvPrevSym = clamp(uv - t * vSym, 0.0, 1.0);
    float2 uvCurrSym = clamp(uv + (1.0 - t) * vSym, 0.0, 1.0);

    float4 prevSample = psFGSampleLinearColor(uvPrevSym, prevLuma, prevChroma, u, s);
    float4 currSample = psFGSampleLinearColor(uvCurrSym, currLuma, currChroma, u, s);

    float2 fbDiffPx = (fMid + bMid) / max(u.flowToUvScale, float2(1e-6));
    float fbErr = length(fbDiffPx);
    float photoErr = abs(prevSample.a - currSample.a);

    float motionPx = length(vSym / max(u.flowToUvScale, float2(1e-6)));
    float3 blended = mix(prevSample.rgb, currSample.rgb, t);
    if (motionPx > 0.75 && (photoErr > 0.08 || fbErr > 1.6)) {
        float4 prevStatic = psFGSampleLinearColor(uv, prevLuma, prevChroma, u, s);
        float4 currStatic = psFGSampleLinearColor(uv, currLuma, currChroma, u, s);
        float staticErr = abs(prevStatic.a - currStatic.a);
        if (staticErr + 0.03 < photoErr) {
            float keepStatic = smoothstep(0.03, 0.14, photoErr - staticErr);
            blended = mix(blended, mix(prevStatic.rgb, currStatic.rgb, t), keepStatic);
        } else if (fbErr > 1.6) {
            float4 prevB = psFGSampleLinearColor(clamp(uv - t * bMid, 0.0, 1.0), prevLuma, prevChroma, u, s);
            float4 currB = psFGSampleLinearColor(clamp(uv + (1.0 - t) * bMid, 0.0, 1.0), currLuma, currChroma, u, s);
            float4 prevF = psFGSampleLinearColor(clamp(uv + t * fMid, 0.0, 1.0), prevLuma, prevChroma, u, s);
            float4 currF = psFGSampleLinearColor(clamp(uv - (1.0 - t) * fMid, 0.0, 1.0), currLuma, currChroma, u, s);
            float errB = abs(prevB.a - currB.a);
            float errF = abs(prevF.a - currF.a);
            float3 occColor = (errB <= errF) ? prevB.rgb : currF.rgb;
            float occWeight = smoothstep(1.6, 4.0, fbErr) * 0.75;
            blended = mix(blended, occColor, occWeight);
        }
    }

    output.write(half4(half3(blended), 1.0h), gid);
}
