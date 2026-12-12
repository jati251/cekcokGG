// ============================================================================
// rage_diet_sky_fog.hlsl
// Super-Lightweight RAGE 9 Analytical Height Fog & Horizon Scattering
// Replaces RAGE 9 3D Froxel Volumetric Fog + Volumetric Clouds.
// Target: cs_6_0 (Shader Model 6.0, pure FP32 for 1:1 Pascal GP107 ALU rate
// and maximum throughput on RTX 20/30/40 Lite).
// ============================================================================

cbuffer RageDietSkyFogParams : register(b0)
{
    float4x4 InvViewProj;
    float3   CameraPosWS;
    float    FogDensity;

    float3   SunDirectionWS;       // Normalized direction toward the sun
    float    FogHeightFalloff;     // Exponential height falloff (e.g. 0.015)

    float3   FogBaseColor;         // Ambient fog in-scattering color
    float    FogBaseHeightWS;      // World-space reference sea-level height

    float3   SunInscatterColor;    // Warm directional Mie horizon scatter tint
    float    FogMaxOpacity;        // Upper clamp (e.g. 0.85)

    float3   SkyZenithColor;       // Analytical sky dome zenith color
    float    FogStartDistanceM;    // Fog start distance in meters

    float3   SkyHorizonColor;      // Analytical sky dome horizon color
    float    MieAnisotropyG;       // Henyey-Greenstein g (e.g. 0.72)

    uint2    OutputDimensions;
    float    ReverseZFarEpsilon;   // Threshold below which depth is sky (e.g. 1e-5)
    float    HorizonHazePower;     // Exponent shaping horizon band (e.g. 4.0)
};

Texture2D<float4>   SceneColorTex  : register(t0);
Texture2D<float>    SceneDepthTex  : register(t1);
RWTexture2D<float4> OutputColorTex : register(u0);

static const float PI = 3.14159265f;

// Reconstruct world-space position from pixel UV and reverse-Z hardware depth.
float3 ReconstructWorldPos(float2 uv, float depth)
{
    float2 ndc = float2(uv.x * 2.0f - 1.0f, (1.0f - uv.y) * 2.0f - 1.0f);
    float4 clipPos = float4(ndc, depth, 1.0f);
    float4 worldPos = mul(InvViewProj, clipPos);
    return worldPos.xyz / max(abs(worldPos.w), 1e-6f);
}

// Fast Henyey-Greenstein phase function (pure FP32).
float PhaseHG(float cosTheta, float g)
{
    float g2 = g * g;
    float denom = max(1.0f + g2 - 2.0f * g * cosTheta, 1e-4f);
    return (1.0f - g2) / (4.0f * PI * denom * sqrt(denom));
}

// Analytical sky gradient + sun glow replacing volumetric cloud raymarching.
float3 EvaluateAnalyticalSky(float3 rayDirWS)
{
    float up = saturate(rayDirWS.y);
    float horizonFactor = pow(1.0f - up, max(HorizonHazePower, 1.0f));
    float3 sky = lerp(SkyZenithColor, SkyHorizonColor, horizonFactor);

    float sunCos = saturate(dot(rayDirWS, SunDirectionWS));
    float sunHalo = pow(sunCos, 16.0f) * 0.35f + pow(sunCos, 256.0f) * 1.50f;
    return sky + SunInscatterColor * sunHalo;
}

// Closed-form exponential height fog optical depth along ray segment [0, dist].
float ComputeAnalyticalHeightFog(float3 camPosWS, float3 rayDirWS, float distM)
{
    float effectiveDist = max(distM - FogStartDistanceM, 0.0f);
    if (effectiveDist <= 0.0f || FogDensity <= 0.0f)
    {
        return 0.0f;
    }

    float falloff = max(FogHeightFalloff, 1e-5f);
    float h0 = (camPosWS.y - FogBaseHeightWS);
    float dy = rayDirWS.y;

    // Guard against near-horizontal rays (dy ~ 0) where (1 - exp(-x)) / x -> 1.
    float raySlope = dy * effectiveDist * falloff;
    float heightIntegral;
    if (abs(raySlope) > 1e-4f)
    {
        heightIntegral = (1.0f - exp(-raySlope)) / raySlope;
    }
    else
    {
        heightIntegral = 1.0f - 0.5f * raySlope;
    }

    float baseDensity = FogDensity * exp(-clamp(h0 * falloff, -20.0f, 20.0f));
    float opticalDepth = baseDensity * effectiveDist * heightIntegral;
    float fogFactor = 1.0f - exp(-max(opticalDepth, 0.0f));
    return clamp(fogFactor, 0.0f, FogMaxOpacity);
}

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    if (dispatchThreadId.x >= OutputDimensions.x || dispatchThreadId.y >= OutputDimensions.y)
    {
        return;
    }

    int2 pixel = int2(dispatchThreadId.xy);
    float2 uv = (float2(pixel) + 0.5f) / float2(OutputDimensions);

    float4 sceneColor = SceneColorTex.Load(int3(pixel, 0));
    float  depth      = SceneDepthTex.Load(int3(pixel, 0));

    // Reconstruct view ray direction using a mid-plane point for numerical stability.
    float3 worldFar = ReconstructWorldPos(uv, max(depth, 0.01f));
    float3 rayDirWS = normalize(worldFar - CameraPosWS);

    // Reverse-Z sky pixel: render analytical sky gradient + horizon haze directly.
    if (depth <= ReverseZFarEpsilon)
    {
        float3 skyColor = EvaluateAnalyticalSky(rayDirWS);
        OutputColorTex[pixel] = float4(skyColor, sceneColor.a);
        return;
    }

    float3 worldPosWS = ReconstructWorldPos(uv, depth);
    float  distM      = length(worldPosWS - CameraPosWS);

    float fogFactor = ComputeAnalyticalHeightFog(CameraPosWS, rayDirWS, distM);

    // Directional horizon in-scattering (Mie-like forward scatter toward sun).
    float sunCos = dot(rayDirWS, SunDirectionWS);
    float mie    = saturate(PhaseHG(sunCos, clamp(MieAnisotropyG, 0.0f, 0.92f)) * 2.5f);
    float3 fogColor = lerp(FogBaseColor, SunInscatterColor, saturate(mie * 0.65f));

    float3 finalRgb = lerp(sceneColor.rgb, fogColor, fogFactor);
    OutputColorTex[pixel] = float4(finalRgb, sceneColor.a);
}
