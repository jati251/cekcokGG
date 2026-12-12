// ============================================================================
// rage_swap_gtao_2tap.hlsl
// Super-Lightweight RAGE 9 Method Swap: 2-Tap Depth-Cavity Ambient Occlusion
// Replaces 16-32 tap GTAO / HBAO full-screen horizon integration passes.
// Target: cs_6_0 (Shader Model 6.0, pure FP32 for 1:1 Pascal GP107 ALU rate).
// ============================================================================

cbuffer RageSwapGtao2TapParams : register(b0)
{
    float4x4 InvProj;
    uint2    OutputDimensions;
    float    SampleRadiusPx;       // Screen-space tap radius in pixels (e.g. 6.0)
    float    FalloffRadiusM;       // View-space occlusion falloff radius in meters (e.g. 1.5)

    float    AoStrength;           // Occlusion intensity multiplier (e.g. 1.15)
    float    NormalBias;           // Self-occlusion cosine bias (e.g. 0.08)
    float    MinAoClamp;           // Lower floor to prevent crushed blacks (e.g. 0.25)
    float    ReverseZFarEpsilon;   // Sky depth threshold (e.g. 1e-5)

    uint     FrameIndex;           // Temporal rotation index for 2-tap angle jitter
    float    DepthRejectionScale;  // Soft rejection for large foreground discontinuities
    float2   _Pad0;
};

Texture2D<float>    SceneDepthTex    : register(t0); // Reverse-Z hardware depth
Texture2D<float4>   GBufferNormalTex : register(t1); // View-space normal (.xyz encoded [0,1])
SamplerState        LinearClampSamp  : register(s0);
RWTexture2D<float>  OutputAoTex      : register(u0);

static const float PI = 3.14159265f;

// Reconstruct view-space position from screen UV and reverse-Z depth.
float3 ReconstructViewPos(float2 uv, float depth)
{
    float2 ndc = float2(uv.x * 2.0f - 1.0f, (1.0f - uv.y) * 2.0f - 1.0f);
    float4 clipPos = float4(ndc, depth, 1.0f);
    float4 viewPos = mul(InvProj, clipPos);
    return viewPos.xyz / max(abs(viewPos.w), 1e-6f);
}

// Interleaved gradient noise for low-discrepancy per-pixel 2-tap orientation.
float InterleavedGradientNoise(float2 pixelCoord, uint frameIdx)
{
    float2 jittered = pixelCoord + float2(float(frameIdx & 3u) * 5.588238f, float((frameIdx >> 2u) & 3u) * 3.141592f);
    return frac(52.9829189f * frac(dot(jittered, float2(0.06711056f, 0.00583715f))));
}

// Evaluate one horizon cavity tap relative to center view-space position & normal.
float EvaluateCavityTap(float2 sampleUv, float3 centerPosVS, float3 normalVS)
{
    float sampleDepth = SceneDepthTex.SampleLevel(LinearClampSamp, sampleUv, 0.0f);
    if (sampleDepth <= ReverseZFarEpsilon)
    {
        return 0.0f;
    }

    float3 samplePosVS = ReconstructViewPos(sampleUv, sampleDepth);
    float3 delta = samplePosVS - centerPosVS;
    float distSq = dot(delta, delta);
    if (distSq <= 1e-6f)
    {
        return 0.0f;
    }

    float invDist = rsqrt(distSq);
    float dist = distSq * invDist;
    float3 horizonDir = delta * invDist;

    // Cosine elevation above tangent plane with self-intersection bias.
    float ndoth = max(dot(normalVS, horizonDir) - NormalBias, 0.0f);

    // Smooth quadratic distance falloff + soft depth-discontinuity attenuation.
    float normDist = saturate(dist / max(FalloffRadiusM, 0.05f));
    float rangeAtten = (1.0f - normDist * normDist);
    float depthReject = 1.0f / (1.0f + distSq * max(DepthRejectionScale, 0.0f));

    return ndoth * rangeAtten * depthReject;
}

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    if (dispatchThreadId.x >= OutputDimensions.x || dispatchThreadId.y >= OutputDimensions.y)
    {
        return;
    }

    int2 pixel = int2(dispatchThreadId.xy);
    float2 invDim = 1.0f / float2(max(OutputDimensions, uint2(1, 1)));
    float2 uv = (float2(pixel) + 0.5f) * invDim;

    float centerDepth = SceneDepthTex.Load(int3(pixel, 0));
    if (centerDepth <= ReverseZFarEpsilon)
    {
        OutputAoTex[pixel] = 1.0f;
        return;
    }

    float3 centerPosVS = ReconstructViewPos(uv, centerDepth);
    float3 rawNormal = GBufferNormalTex.Load(int3(pixel, 0)).xyz * 2.0f - 1.0f;
    float normalLenSq = dot(rawNormal, rawNormal);
    float3 normalVS = (normalLenSq > 1e-5f) ? (rawNormal * rsqrt(normalLenSq)) : float3(0.0f, 0.0f, 1.0f);

    // Single rotated opposing pair (2 taps total) replacing 16-32 tap GTAO/HBAO.
    float angle = InterleavedGradientNoise(float2(pixel), FrameIndex) * PI;
    float2 dir = float2(cos(angle), sin(angle));

    // Scale screen-space radius gently with view distance to avoid distant aliasing.
    float viewDist = max(abs(centerPosVS.z), 0.25f);
    float radiusPx = clamp(SampleRadiusPx / sqrt(viewDist), 1.5f, max(SampleRadiusPx, 1.5f));
    float2 uvOffset = dir * radiusPx * invDim;

    float2 uvPos = clamp(uv + uvOffset, 0.0f, 1.0f);
    float2 uvNeg = clamp(uv - uvOffset, 0.0f, 1.0f);

    float occPos = EvaluateCavityTap(uvPos, centerPosVS, normalVS);
    float occNeg = EvaluateCavityTap(uvNeg, centerPosVS, normalVS);

    float occlusion = saturate(0.5f * (occPos + occNeg) * AoStrength);
    float ao = clamp(1.0f - occlusion, saturate(MinAoClamp), 1.0f);

    OutputAoTex[pixel] = ao;
}
