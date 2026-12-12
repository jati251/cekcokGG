// ============================================================================
// rage_swap_postfx_bypass.hlsl
// Super-Lightweight RAGE 9 Method Swap: 1-Pass Linear Passthrough & Clamp
// Replaces 7-mip bloom downsample/upsample, chromatic aberration, lens flare,
// and film grain with a single full-rate FP32 sanitize + exposure + clamp pass.
// Target: cs_6_0 (Shader Model 6.0, pure FP32 for 1:1 Pascal GP107 ALU rate).
// ============================================================================

cbuffer RageSwapPostFxBypassParams : register(b0)
{
    uint2 OutputDimensions;
    float ExposureScale;       // Linear exposure multiplier (default 1.0)
    float MaxLinearValue;      // Upper linear energy clamp before output (e.g. 12.0)

    float MinLinearValue;      // Lower clamp floor (default 0.0)
    uint  EnableTonemap;       // 0 = pure linear passthrough/clamp, 1 = fast ACES-fitted curve
    uint  OutputSrgb;          // 0 = linear output, 1 = fast piecewise sRGB encode
    float _Pad0;
};

Texture2D<float4>   SceneHdrTex    : register(t0);
RWTexture2D<float4> OutputColorTex : register(u0);

// Sanitize NaN/Inf pixels so bypassed post-FX never propagates poison values.
float3 SanitizeFinite(float3 c)
{
    bool3 finiteMask = isfinite(c);
    return float3(
        finiteMask.x ? c.x : 0.0f,
        finiteMask.y ? c.y : 0.0f,
        finiteMask.z ? c.z : 0.0f
    );
}

// Fast Krzysztof Narkowicz ACES filmic approximation (pure FP32).
float3 TonemapAcesFast(float3 x)
{
    const float a = 2.51f;
    const float b = 0.03f;
    const float c = 2.43f;
    const float d = 0.59f;
    const float e = 0.14f;
    return saturate((x * (a * x + b)) / max(x * (c * x + d) + e, 1e-5f));
}

// Exact sRGB transfer function (pure FP32).
float3 LinearToSrgb(float3 linearRgb)
{
    float3 c = saturate(linearRgb);
    float3 lo = c * 12.92f;
    float3 hi = 1.055f * pow(max(c, 1e-6f), 1.0f / 2.4f) - 0.055f;
    return float3(
        (c.x <= 0.0031308f) ? lo.x : hi.x,
        (c.y <= 0.0031308f) ? lo.y : hi.y,
        (c.z <= 0.0031308f) ? lo.z : hi.z
    );
}

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    if (dispatchThreadId.x >= OutputDimensions.x || dispatchThreadId.y >= OutputDimensions.y)
    {
        return;
    }

    int2 pixel = int2(dispatchThreadId.xy);
    float4 src = SceneHdrTex.Load(int3(pixel, 0));

    float3 rgb = SanitizeFinite(src.rgb) * max(ExposureScale, 0.0f);
    rgb = clamp(rgb, MinLinearValue.xxx, max(MaxLinearValue, MinLinearValue).xxx);

    if (EnableTonemap != 0u)
    {
        rgb = TonemapAcesFast(rgb);
    }

    if (OutputSrgb != 0u)
    {
        rgb = LinearToSrgb(rgb);
    }

    float alpha = isfinite(src.a) ? saturate(src.a) : 1.0f;
    OutputColorTex[pixel] = float4(rgb, alpha);
}
