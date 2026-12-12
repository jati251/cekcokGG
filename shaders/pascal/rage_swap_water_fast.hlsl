// ============================================================================
// rage_swap_water_fast.hlsl
// Super-Lightweight RAGE 9 Method Swap: Fast Analytical Water Surface
// Dual scrolling normal maps + Schlick Fresnel + cubemap reflection + depth
// absorption, replacing FFT ocean simulation, underwater caustics, and SSR.
// Target: cs_6_0 (Shader Model 6.0, pure FP32 for 1:1 Pascal GP107 ALU rate).
// ============================================================================

cbuffer RageSwapWaterFastParams : register(b0)
{
    float4x4 InvViewProj;
    float3   CameraPosWS;
    float    TimeSec;

    float3   SunDirectionWS;        // Normalized direction toward the sun
    float    WaterPlaneHeightWS;    // Reference water surface world Y

    float3   SunColor;              // Directional specular highlight color
    float    NormalTilingA;         // Primary wave UV scale (e.g. 0.08)

    float3   ShallowWaterTint;      // Shallow absorption tint
    float    NormalTilingB;         // Secondary wave UV scale (e.g. 0.17)

    float3   DeepWaterTint;         // Deep water absorption tint
    float    NormalStrength;        // Tangent-space normal perturbation scale (e.g. 0.55)

    float2   ScrollVelocityA;       // Primary scroll speed (UV/sec)
    float2   ScrollVelocityB;       // Secondary opposing scroll speed (UV/sec)

    uint2    OutputDimensions;
    float    DepthAbsorptionRate;   // Exponential Beer-Lambert depth falloff (e.g. 0.35)
    float    FresnelF0;             // Dielectric water F0 (default 0.02)

    float    SpecularPower;         // Blinn-Phong sun glint sharpness (e.g. 160.0)
    float    CubemapMipLevel;       // Pre-filtered cubemap LOD for crisp/soft reflection
    float    ReverseZFarEpsilon;    // Sky depth threshold (e.g. 1e-5)
    float    _Pad0;
};

Texture2D<float4>   SceneColorTex   : register(t0); // Underwater / refracted scene color
Texture2D<float>    SceneDepthTex   : register(t1); // Scene reverse-Z depth behind water
Texture2D<float>    WaterMaskTex    : register(t2); // Water surface coverage mask [0..1]
Texture2D<float4>   WaterNormalTex  : register(t3); // Tileable tangent-space water normal map
TextureCube<float4> EnvCubemapTex   : register(t4); // Pre-filtered sky/environment cubemap

SamplerState        LinearWrapSamp  : register(s0);
SamplerState        LinearClampSamp : register(s1);

RWTexture2D<float4> OutputColorTex  : register(u0);

float3 ReconstructWorldPos(float2 uv, float depth)
{
    float2 ndc = float2(uv.x * 2.0f - 1.0f, (1.0f - uv.y) * 2.0f - 1.0f);
    float4 clipPos = float4(ndc, depth, 1.0f);
    float4 worldPos = mul(InvViewProj, clipPos);
    return worldPos.xyz / max(abs(worldPos.w), 1e-6f);
}

// Fast UDN-style dual-normal blend in world space (Y-up water plane).
float3 SampleDualScrollingNormalWS(float2 worldXZ)
{
    float2 uvA = worldXZ * NormalTilingA + ScrollVelocityA * TimeSec;
    float2 uvB = worldXZ * NormalTilingB + ScrollVelocityB * TimeSec;

    float3 nA = WaterNormalTex.SampleLevel(LinearWrapSamp, uvA, 0.0f).xyz * 2.0f - 1.0f;
    float3 nB = WaterNormalTex.SampleLevel(LinearWrapSamp, uvB, 0.0f).xyz * 2.0f - 1.0f;

    float2 combinedSlope = (nA.xy + nB.xy) * NormalStrength;
    // Map tangent-space (x, y, z) onto world-space Y-up plane (x, up=y, z).
    return normalize(float3(combinedSlope.x, 1.0f, combinedSlope.y));
}

// Schlick Fresnel approximation (pure FP32).
float FresnelSchlick(float cosTheta, float f0)
{
    float m = saturate(1.0f - cosTheta);
    float m2 = m * m;
    return f0 + (1.0f - f0) * (m2 * m2 * m);
}

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    if (dispatchThreadId.x >= OutputDimensions.x || dispatchThreadId.y >= OutputDimensions.y)
    {
        return;
    }

    int2 pixel = int2(dispatchThreadId.xy);
    float2 uv = (float2(pixel) + 0.5f) / float2(max(OutputDimensions, uint2(1, 1)));

    float4 sceneColor = SceneColorTex.Load(int3(pixel, 0));
    float  waterMask  = WaterMaskTex.Load(int3(pixel, 0));

    if (waterMask <= 1e-3f)
    {
        OutputColorTex[pixel] = sceneColor;
        return;
    }

    float sceneDepth = SceneDepthTex.Load(int3(pixel, 0));
    float3 worldRayPoint = ReconstructWorldPos(uv, max(sceneDepth, 0.01f));
    float3 rayDirWS = normalize(worldRayPoint - CameraPosWS);

    // Intersect camera ray with analytical water plane Y = WaterPlaneHeightWS.
    float denom = rayDirWS.y;
    float hitT = (abs(denom) > 1e-5f) ? ((WaterPlaneHeightWS - CameraPosWS.y) / denom) : 50.0f;
    hitT = clamp(hitT, 0.1f, 4000.0f);
    float3 waterPosWS = CameraPosWS + rayDirWS * hitT;
    float3 viewDirWS = -rayDirWS;

    // Dual scrolling normal perturbation (replaces FFT wave synthesis).
    float3 normalWS = SampleDualScrollingNormalWS(waterPosWS.xz);

    // Cubemap reflection (replaces screen-space reflections).
    float3 reflDirWS = reflect(-viewDirWS, normalWS);
    reflDirWS.y = max(reflDirWS.y, 0.01f);
    float3 envReflect = EnvCubemapTex.SampleLevel(LinearClampSamp, reflDirWS, CubemapMipLevel).rgb;

    // Analytical depth absorption (replaces underwater caustics & volumetric water).
    float waterColumnDepth = 10.0f;
    if (sceneDepth > ReverseZFarEpsilon)
    {
        float3 bedPosWS = ReconstructWorldPos(uv, sceneDepth);
        waterColumnDepth = max(waterPosWS.y - bedPosWS.y, 0.0f);
    }
    float absorb = 1.0f - exp(-waterColumnDepth * max(DepthAbsorptionRate, 0.01f));
    float3 waterBodyColor = lerp(ShallowWaterTint, DeepWaterTint, saturate(absorb));
    float3 refractedColor = lerp(sceneColor.rgb * ShallowWaterTint, waterBodyColor, saturate(absorb));

    // Schlick Fresnel blend between refracted water body and cubemap reflection.
    float ndotv = saturate(dot(normalWS, viewDirWS));
    float fresnel = FresnelSchlick(ndotv, clamp(FresnelF0, 0.01f, 0.25f));
    float3 shadedWater = lerp(refractedColor, envReflect, fresnel);

    // Single directional sun specular lobe.
    float3 halfVec = normalize(SunDirectionWS + viewDirWS);
    float spec = pow(saturate(dot(normalWS, halfVec)), max(SpecularPower, 8.0f)) * fresnel;
    shadedWater += SunColor * spec;

    float3 finalRgb = lerp(sceneColor.rgb, shadedWater, saturate(waterMask));
    OutputColorTex[pixel] = float4(finalRgb, sceneColor.a);
}
