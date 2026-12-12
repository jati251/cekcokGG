// ============================================================================
// rage_swap_sss_wrapped.hlsl
// Super-Lightweight RAGE 9 Method Swap: 1-Pass Wrapped Diffuse & Hair Sheen
// Replaces multi-pass separable screen-space SSS and hair-strand transmittance.
// Target: cs_6_0 (Shader Model 6.0, pure FP32 for 1:1 Pascal GP107 ALU rate).
// ============================================================================

cbuffer RageSwapSssWrappedParams : register(b0)
{
    float4x4 InvViewProj;
    float3   CameraPosWS;
    float    WrapFactor;            // Wrapped diffuse terminator extension (e.g. 0.45)

    float3   SunDirectionWS;        // Normalized primary key light direction
    float    ScatterBandWidth;      // Width of warm subsurface terminator lobe (e.g. 0.35)

    float3   SunColor;              // Key light irradiance
    float    ScatterIntensity;      // Subsurface bleed multiplier (e.g. 0.40)

    float3   ScatterTint;           // Subsurface skin hemoglobin tint (e.g. 0.95, 0.32, 0.18)
    float    HairSheenStrength;     // Simplified Kajiya-Kay hair sheen weight (e.g. 0.35)

    float3   AmbientSkyColor;       // Upper hemisphere fill
    float    HairSheenPower;        // Hair specular exponent (e.g. 24.0)

    float3   AmbientGroundColor;    // Lower hemisphere fill
    float    ReverseZFarEpsilon;    // Sky depth threshold (e.g. 1e-5)

    uint2    OutputDimensions;
    float    MaxLuminanceClamp;     // Energy ceiling to avoid hot specular fireflies
    float    _Pad0;
};

Texture2D<float4>   BaseAlbedoTex    : register(t0); // .rgb = albedo, .a = SSS/hair weight
Texture2D<float4>   GBufferNormalTex : register(t1); // .xyz = world normal [0,1], .w = material tag (>0.5 = hair)
Texture2D<float>    SceneDepthTex    : register(t2); // Reverse-Z hardware depth
Texture2D<float>    ShadowMaskTex    : register(t3); // Primary key light shadow visibility [0..1]

RWTexture2D<float4> OutputColorTex   : register(u0);

float3 ReconstructWorldPos(float2 uv, float depth)
{
    float2 ndc = float2(uv.x * 2.0f - 1.0f, (1.0f - uv.y) * 2.0f - 1.0f);
    float4 clipPos = float4(ndc, depth, 1.0f);
    float4 worldPos = mul(InvViewProj, clipPos);
    return worldPos.xyz / max(abs(worldPos.w), 1e-6f);
}

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    if (dispatchThreadId.x >= OutputDimensions.x || dispatchThreadId.y >= OutputDimensions.y)
    {
        return;
    }

    int2 pixel = int2(dispatchThreadId.xy);
    float depth = SceneDepthTex.Load(int3(pixel, 0));
    float4 albedoSample = BaseAlbedoTex.Load(int3(pixel, 0));

    if (depth <= ReverseZFarEpsilon)
    {
        OutputColorTex[pixel] = albedoSample;
        return;
    }

    float2 uv = (float2(pixel) + 0.5f) / float2(max(OutputDimensions, uint2(1, 1)));
    float3 worldPosWS = ReconstructWorldPos(uv, depth);
    float3 viewDirWS = normalize(CameraPosWS - worldPosWS);

    float4 normalSample = GBufferNormalTex.Load(int3(pixel, 0));
    float3 rawNormal = normalSample.xyz * 2.0f - 1.0f;
    float normalLenSq = dot(rawNormal, rawNormal);
    float3 normalWS = (normalLenSq > 1e-5f) ? (rawNormal * rsqrt(normalLenSq)) : float3(0.0f, 1.0f, 0.0f);

    float shadowVis = saturate(ShadowMaskTex.Load(int3(pixel, 0)));
    float sssWeight = saturate(albedoSample.a);
    float isHair = step(0.5f, normalSample.w);

    // 1-pass wrapped Lambertian diffuse with energy-conserving denominator.
    float wrap = clamp(WrapFactor * sssWeight, 0.0f, 1.0f);
    float ndotl = dot(normalWS, SunDirectionWS);
    float wrappedDiffuse = saturate((ndotl + wrap) / ((1.0f + wrap) * (1.0f + wrap)));

    // Warm subsurface terminator band peaking near NdotL ~ 0 (replaces multi-pass blur SSS).
    float bandWidth = max(ScatterBandWidth, 0.05f);
    float scatterBell = exp(-((ndotl * ndotl) / (bandWidth * bandWidth)));
    float3 scatterTerm = ScatterTint * (scatterBell * ScatterIntensity * sssWeight * (1.0f - isHair));

    // Simplified single-lobe Kajiya-Kay hair sheen (replaces multi-pass hair strands).
    float3 tangentWS = normalize(cross(normalWS, float3(0.0f, 1.0f, 0.001f)));
    float3 halfVec = normalize(SunDirectionWS + viewDirWS);
    float tdoth = dot(tangentWS, halfVec);
    float sinTH = sqrt(saturate(1.0f - tdoth * tdoth));
    float hairSheen = pow(sinTH, max(HairSheenPower, 4.0f)) * HairSheenStrength * isHair;

    // Analytical hemisphere ambient fill.
    float upFactor = saturate(normalWS.y * 0.5f + 0.5f);
    float3 ambient = lerp(AmbientGroundColor, AmbientSkyColor, upFactor);

    float3 directLit = (albedoSample.rgb * (wrappedDiffuse + scatterTerm) + hairSheen.xxx) * SunColor * shadowVis;
    float3 finalRgb = directLit + albedoSample.rgb * ambient;

    // Soft luminance ceiling.
    float luma = dot(finalRgb, float3(0.2126f, 0.7152f, 0.0722f));
    if (MaxLuminanceClamp > 0.0f && luma > MaxLuminanceClamp)
    {
        finalRgb *= (MaxLuminanceClamp / max(luma, 1e-5f));
    }

    OutputColorTex[pixel] = float4(max(finalRgb, 0.0f), 1.0f);
}
