// PascalForge Software VRS Bilateral Depth-Aware Checkerboard Reconstruction
// Target: cs_6_0 (SM 6.0, pure FP32 — zero FP16/min16float for GP107)
//
// Reconstructs unshaded pixels (where g_PixelActiveMask == 0) using an 8-tap
// (4 cardinal + 4 diagonal) depth-aware bilateral filter so silhouette edges
// stay crisp without haloing or background color bleed.

cbuffer BilateralReconstructParams : register(b0)
{
    uint  g_Width;
    uint  g_Height;
    float g_InvWidth;
    float g_InvHeight;
    float g_DepthSigma;
    float g_InvTwoDepthSigmaSq;
    float g_LumaSigma;
    float g_InvTwoLumaSigmaSq;
    uint  g_FramePhase;
    float g_HardDepthReject;
    float g_TemporalBlend;
    uint  g_Pad0;
};

Texture2D<float4> g_ShadedColor     : register(t0);
Texture2D<float>  g_DepthBuffer     : register(t1);
Texture2D<uint>   g_PixelActiveMask : register(t2);
Texture2D<float4> g_HistoryColor    : register(t3);

RWTexture2D<float4> g_OutputColor   : register(u0);

static const int2 kCardinalOffsets[4] = {
    int2(-1,  0),
    int2( 1,  0),
    int2( 0, -1),
    int2( 0,  1)
};

static const int2 kDiagonalOffsets[4] = {
    int2(-1, -1),
    int2( 1, -1),
    int2(-1,  1),
    int2( 1,  1)
};

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    uint2 px = dispatchThreadId.xy;
    if (px.x >= g_Width || px.y >= g_Height)
    {
        return;
    }

    int2 ipx = int2(px);
    uint active = g_PixelActiveMask.Load(int3(ipx, 0));
    float4 centerColor = g_ShadedColor.Load(int3(ipx, 0));

    // Full-rate (1x1) or checkerboard-active pixels pass directly through.
    if (active != 0u)
    {
        g_OutputColor[px] = centerColor;
        return;
    }

    float centerDepth = g_DepthBuffer.Load(int3(ipx, 0));
    float3 accum = float3(0.0f, 0.0f, 0.0f);
    float weightSum = 0.0f;

    float bestDz = 1e30f;
    float3 bestFallback = centerColor.rgb;

    // 4 cardinal neighbors (spatial weight 1.0)
    [unroll]
    for (int i = 0; i < 4; ++i)
    {
        int2 n = ipx + kCardinalOffsets[i];
        if (n.x >= 0 && n.y >= 0 && n.x < int(g_Width) && n.y < int(g_Height))
        {
            if (g_PixelActiveMask.Load(int3(n, 0)) != 0u)
            {
                float nDepth = g_DepthBuffer.Load(int3(n, 0));
                float3 nColor = g_ShadedColor.Load(int3(n, 0)).rgb;
                float dz = abs(nDepth - centerDepth);

                if (dz < bestDz)
                {
                    bestDz = dz;
                    bestFallback = nColor;
                }

                if (dz <= g_HardDepthReject)
                {
                    float wDepth = exp(-dz * dz * g_InvTwoDepthSigmaSq);
                    accum += nColor * wDepth;
                    weightSum += wDepth;
                }
            }
        }
    }

    // 4 diagonal neighbors (spatial weight 0.70710677f) — essential for 2x2 tiles.
    [unroll]
    for (int j = 0; j < 4; ++j)
    {
        int2 n = ipx + kDiagonalOffsets[j];
        if (n.x >= 0 && n.y >= 0 && n.x < int(g_Width) && n.y < int(g_Height))
        {
            if (g_PixelActiveMask.Load(int3(n, 0)) != 0u)
            {
                float nDepth = g_DepthBuffer.Load(int3(n, 0));
                float3 nColor = g_ShadedColor.Load(int3(n, 0)).rgb;
                float dz = abs(nDepth - centerDepth);

                if (dz < bestDz)
                {
                    bestDz = dz;
                    bestFallback = nColor;
                }

                if (dz <= g_HardDepthReject)
                {
                    float wDepth = 0.70710677f * exp(-dz * dz * g_InvTwoDepthSigmaSq);
                    accum += nColor * wDepth;
                    weightSum += wDepth;
                }
            }
        }
    }

    float3 reconstructed = (weightSum > 1e-6f) ? (accum / weightSum) : bestFallback;

    // Optional gentle temporal stabilization when camera velocity is low.
    if (g_TemporalBlend > 1e-4f)
    {
        float3 history = g_HistoryColor.Load(int3(ipx, 0)).rgb;
        float lumaR = dot(reconstructed, float3(0.2126f, 0.7152f, 0.0722f));
        float lumaH = dot(history, float3(0.2126f, 0.7152f, 0.0722f));
        float dl = abs(lumaR - lumaH);
        float wLuma = exp(-dl * dl * g_InvTwoLumaSigmaSq);
        float blend = g_TemporalBlend * wLuma;
        reconstructed = lerp(reconstructed, history, blend);
    }

    g_OutputColor[px] = float4(reconstructed, centerColor.a);
}
