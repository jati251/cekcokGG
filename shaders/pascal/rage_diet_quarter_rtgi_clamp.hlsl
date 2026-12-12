// ============================================================================
// rage_diet_quarter_rtgi_clamp.hlsl
// Lightweight Temporal Energy-Clamped GI Combiner
// Supports:
//   - RTX 20/30/40 Lite: Quarter-Res 1-Bounce ChronoRTGI with 90 m distance clamp
//   - Pascal 4 GB:       Zero-DXR Radiance Cascades input
// Target: cs_6_0 (Shader Model 6.0, pure FP32 for Pascal & RTX compatibility).
// ============================================================================

cbuffer RageDietRtgiClampParams : register(b0)
{
    float4x4 InvViewProj;
    float3   CameraPosWS;
    float    MaxGiDistanceM;       // Default 90.0 m on RTX Lite, 0.0 m => ambient/RC only

    float3   AmbientSkyColor;      // Analytical hemisphere fallback (upper)
    float    FadeWindowM;          // Smooth fade-out band before MaxGiDistanceM (e.g. 15.0 m)

    float3   AmbientGroundColor;   // Analytical hemisphere fallback (lower)
    float    TemporalBlendAlpha;   // New-frame weight (e.g. 0.12 for stable GI)

    uint2    FullResDimensions;
    uint2    QuarterResDimensions;

    float    MaxRadianceClamp;     // Firefly / energy clamp ceiling (e.g. 6.0)
    float    VarianceClipGamma;    // Neighborhood clamp tightness (e.g. 1.25)
    float    ReverseZFarEpsilon;   // Sky depth threshold (e.g. 1e-5)
    uint     ZeroDxrMode;          // 1 = Pascal Zero-DXR Radiance Cascades, 0 = RTX ChronoRTGI
};

Texture2D<float4>   QuarterGiTex     : register(t0); // Quarter-res GI or Radiance Cascades
Texture2D<float4>   PrevGiHistoryTex : register(t1); // Full-res previous frame GI
Texture2D<float>    SceneDepthTex    : register(t2); // Full-res reverse-Z depth
Texture2D<float4>   GBufferNormalTex : register(t3); // Full-res world-space normal (.xyz in [-1,1])
Texture2D<float2>   MotionVectorTex  : register(t4); // Full-res screen-space motion (UV delta)

SamplerState        LinearClampSamp  : register(s0);

RWTexture2D<float4> OutputGiTex      : register(u0);

float3 ReconstructWorldPos(float2 uv, float depth)
{
    float2 ndc = float2(uv.x * 2.0f - 1.0f, (1.0f - uv.y) * 2.0f - 1.0f);
    float4 clipPos = float4(ndc, depth, 1.0f);
    float4 worldPos = mul(InvViewProj, clipPos);
    return worldPos.xyz / max(abs(worldPos.w), 1e-6f);
}

// Analytical hemisphere ambient fallback for surfaces beyond MaxGiDistanceM.
float3 EvaluateHemisphereAmbient(float3 normalWS)
{
    float upFactor = saturate(normalWS.y * 0.5f + 0.5f);
    return lerp(AmbientGroundColor, AmbientSkyColor, upFactor);
}

// Soft luminance energy clamp to prevent single-ray fireflies from polluting history.
float3 ClampRadianceEnergy(float3 radiance, float maxLuma)
{
    float luma = dot(radiance, float3(0.2126f, 0.7152f, 0.0722f));
    if (luma > maxLuma && luma > 1e-5f)
    {
        radiance *= (maxLuma / luma);
    }
    return max(radiance, 0.0f);
}

// 3x3 quarter-res neighborhood mean & standard deviation for fast variance clamping.
void ComputeQuarterNeighborhoodStats(float2 uv, out float3 meanCol, out float3 stdDevCol)
{
    float2 qTexel = 1.0f / float2(max(QuarterResDimensions, uint2(1, 1)));
    float3 m1 = 0.0f;
    float3 m2 = 0.0f;

    [unroll]
    for (int y = -1; y <= 1; ++y)
    {
        [unroll]
        for (int x = -1; x <= 1; ++x)
        {
            float2 sampleUv = clamp(uv + float2(x, y) * qTexel, 0.0f, 1.0f);
            float3 c = QuarterGiTex.SampleLevel(LinearClampSamp, sampleUv, 0.0f).rgb;
            c = ClampRadianceEnergy(c, MaxRadianceClamp);
            m1 += c;
            m2 += c * c;
        }
    }

    meanCol = m1 * (1.0f / 9.0f);
    float3 variance = max(m2 * (1.0f / 9.0f) - meanCol * meanCol, 0.0f);
    stdDevCol = sqrt(variance);
}

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    if (dispatchThreadId.x >= FullResDimensions.x || dispatchThreadId.y >= FullResDimensions.y)
    {
        return;
    }

    int2 pixel = int2(dispatchThreadId.xy);
    float2 uv = (float2(pixel) + 0.5f) / float2(FullResDimensions);

    float depth = SceneDepthTex.Load(int3(pixel, 0));
    if (depth <= ReverseZFarEpsilon)
    {
        OutputGiTex[pixel] = float4(0.0f, 0.0f, 0.0f, 0.0f);
        return;
    }

    float3 worldPosWS = ReconstructWorldPos(uv, depth);
    float  distM      = length(worldPosWS - CameraPosWS);
    float3 normalWS   = normalize(GBufferNormalTex.Load(int3(pixel, 0)).xyz * 2.0f - 1.0f);

    // Sample quarter-res GI (ChronoRTGI on RTX Lite or Radiance Cascades on Pascal).
    float3 rawGi = QuarterGiTex.SampleLevel(LinearClampSamp, uv, 0.0f).rgb;
    rawGi = ClampRadianceEnergy(rawGi, MaxRadianceClamp);

    // Smoothly clamp GI to analytical hemisphere ambient beyond MaxGiDistanceM (90 m on RTX Lite).
    float3 ambientFallback = EvaluateHemisphereAmbient(normalWS);
    float distanceWeight = 1.0f;
    if (ZeroDxrMode == 0 && MaxGiDistanceM > 0.0f)
    {
        float fadeStart = max(MaxGiDistanceM - max(FadeWindowM, 1.0f), 0.0f);
        distanceWeight = 1.0f - smoothstep(fadeStart, MaxGiDistanceM, distM);
    }
    float3 currentGi = lerp(ambientFallback, rawGi, distanceWeight);

    // Reproject previous frame GI using screen-space motion vectors.
    float2 motion = MotionVectorTex.Load(int3(pixel, 0));
    float2 prevUv = uv - motion;

    bool validHistory = all(prevUv >= 0.0f) && all(prevUv <= 1.0f);
    float3 resolvedGi = currentGi;

    if (validHistory)
    {
        float3 prevGi = PrevGiHistoryTex.SampleLevel(LinearClampSamp, prevUv, 0.0f).rgb;

        // Variance-guided AABB clamp suppresses ghosting while keeping 1-bounce GI smooth.
        float3 meanCol, stdDevCol;
        ComputeQuarterNeighborhoodStats(uv, meanCol, stdDevCol);
        float3 minBound = max(meanCol - stdDevCol * VarianceClipGamma, 0.0f);
        float3 maxBound = min(meanCol + stdDevCol * VarianceClipGamma, MaxRadianceClamp.xxx);
        prevGi = clamp(prevGi, minBound, maxBound);

        float alpha = saturate(TemporalBlendAlpha);
        resolvedGi = lerp(prevGi, currentGi, alpha);
    }

    OutputGiTex[pixel] = float4(ClampRadianceEnergy(resolvedGi, MaxRadianceClamp), distanceWeight);
}
