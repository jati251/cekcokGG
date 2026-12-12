// PascalForge (GTX 1050 Ti / GP107) — SM 6.0 Pure-FP32 Compute Shader
// Zero-DXR 2.5D Screen-Space Radiance Cascades (4-cascade hierarchy) with
// upper-cascade bilinear merge, temporal hysteresis, and indoor energy clamp.
//
// NOTE: Strictly FP32 (`float`) — no `min16float` / `float16_t` (Pascal GP107
// has 1:64 FP16 throughput).

cbuffer RadianceCascadeParams : register(b0)
{
    uint2  gRenderSize;
    uint   gCascadeLevel;         // 0..3
    uint   gProbeSpacingPx;       // 2, 4, 8, 16
    uint   gAngularRays;          // 4, 8, 16, 32
    float  gIntervalStartPx;
    float  gIntervalLengthPx;
    float  gStepSizePx;
    float  gTemporalHysteresis;   // e.g. 0.90
    float  gActiveMaxLuminance;   // 2.5 indoors / 6.0 outdoors
    float  gDepthThicknessBias;   // 2.5D thickness tolerance
    float  gSkyFallbackIntensity;
    float3 gSkyAmbientColor;
    uint   gIsTopCascade;         // 1 for cascade 3, 0 otherwise
};

Texture2D<float>  gDepthTex        : register(t0);
Texture2D<float4> gSceneColorTex   : register(t1);
Texture2D<float4> gUpperCascadeTex : register(t2);
Texture2D<float4> gHistoryTex      : register(t3);
SamplerState      gLinearClamp     : register(s0);

RWTexture2D<float4> gOutCascadeTex : register(u0);

static const float TWO_PI = 6.28318530718f;

float3 ClampRadianceEnergy(float3 rgb, float maxLum)
{
    rgb = max(rgb, 0.0f);
    float lum = dot(rgb, float3(0.2126f, 0.7152f, 0.0722f));
    if (lum > maxLum && lum > 1e-6f)
    {
        rgb *= (maxLum / lum);
    }
    return rgb;
}

float4 TraceScreenSpaceInterval(float2 originPx, float2 dir, float originDepth)
{
    float2 invSize = 1.0f / float2(gRenderSize);
    float t = gIntervalStartPx + gStepSizePx * 0.5f;
    float tEnd = gIntervalStartPx + gIntervalLengthPx;

    [loop]
    while (t < tEnd)
    {
        float2 samplePx = originPx + dir * t;
        if (samplePx.x < 0.0f || samplePx.y < 0.0f ||
            samplePx.x >= (float)gRenderSize.x || samplePx.y >= (float)gRenderSize.y)
        {
            break;
        }

        float2 uv = (samplePx + 0.5f) * invSize;
        float sampledDepth = gDepthTex.SampleLevel(gLinearClamp, uv, 0.0f);

        // 2.5D thickness check (reversed-Z: closer surface has larger depth).
        float depthDelta = sampledDepth - originDepth;
        if (depthDelta > 1e-4f && depthDelta < gDepthThicknessBias)
        {
            float3 hitRadiance = gSceneColorTex.SampleLevel(gLinearClamp, uv, 0.0f).rgb;
            return float4(hitRadiance, 0.0f); // alpha = 0 -> occluded (no transmittance)
        }

        t += gStepSizePx;
    }

    // Ray missed within interval -> alpha = 1.0 (full transmittance to upper cascade / sky)
    return float4(0.0f, 0.0f, 0.0f, 1.0f);
}

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    uint2 probeCoord = dispatchThreadId.xy;
    uint2 probeGrid = (gRenderSize + gProbeSpacingPx - 1u) / gProbeSpacingPx;
    if (probeCoord.x >= probeGrid.x || probeCoord.y >= probeGrid.y)
    {
        return;
    }

    float2 originPx = (float2(probeCoord) + 0.5f) * (float)gProbeSpacingPx;
    float2 originUv = originPx / float2(gRenderSize);
    float originDepth = gDepthTex.SampleLevel(gLinearClamp, originUv, 0.0f);

    float3 accumRadiance = float3(0.0f, 0.0f, 0.0f);
    float accumTransmittance = 0.0f;
    float invRays = 1.0f / max((float)gAngularRays, 1.0f);

    [loop]
    for (uint r = 0u; r < gAngularRays; ++r)
    {
        float angle = ((float)r + 0.5f) * invRays * TWO_PI;
        float2 dir = float2(cos(angle), sin(angle));

        float4 trace = TraceScreenSpaceInterval(originPx, dir, originDepth);
        float3 rayRadiance = trace.rgb;
        float transmittance = trace.a;

        if (transmittance > 0.0f)
        {
            if (gIsTopCascade != 0u)
            {
                rayRadiance += gSkyAmbientColor * gSkyFallbackIntensity * transmittance;
            }
            else
            {
                float4 upper = gUpperCascadeTex.SampleLevel(gLinearClamp, originUv, 0.0f);
                rayRadiance += upper.rgb * transmittance;
            }
        }

        accumRadiance += rayRadiance;
        accumTransmittance += transmittance;
    }

    float3 resolved = accumRadiance * invRays;
    float confidence = saturate(1.0f - (accumTransmittance * invRays));

    // Indoor/outdoor bloom-prevention luminance clamp
    resolved = ClampRadianceEnergy(resolved, gActiveMaxLuminance);

    // Temporal hysteresis blend on cascade 0
    if (gCascadeLevel == 0u)
    {
        float4 hist = gHistoryTex.SampleLevel(gLinearClamp, originUv, 0.0f);
        float h = clamp(gTemporalHysteresis, 0.0f, 0.98f);
        resolved = lerp(resolved, hist.rgb, h);
    }

    gOutCascadeTex[probeCoord] = float4(resolved, confidence);
}
