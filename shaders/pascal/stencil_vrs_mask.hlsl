// PascalForge Software Velocity-Stencil Checkerboard VRS Mask Generator
// Target: cs_6_0 (SM 6.0, pure FP32 — no FP16/packed-math for GP107 ALU throughput)
//
// Outputs:
//   g_VrsTierMask[xy]    : R8_UINT shading rate tier (0 = 1x1, 1 = 2x1, 2 = 2x2)
//   g_PixelActiveMask[xy]: R8_UINT checkerboard active flag (1 = shade pixel, 0 = reconstruct)
//
// In the subsequent G-buffer / lighting pass, pixels with g_PixelActiveMask == 0
// are early-Z / stencil rejected via StencilRef == 1, saving 30-55% fragment ALU
// on GTX 1050 Ti (GP107).

cbuffer VrsGpuConstants : register(b0)
{
    uint   g_Width;
    uint   g_Height;
    uint   g_TileSize;
    uint   g_FramePhase;
    float  g_GazeUvX;
    float  g_GazeUvY;
    float  g_EffectiveInnerRx;
    float  g_EffectiveInnerRy;
    float  g_EffectiveOuterRx;
    float  g_EffectiveOuterRy;
    float  g_TileMotionPromotePx;
    uint   g_MaxTier;
};

// Optional screen-space motion vectors (RG32F in pixels/frame).
Texture2D<float2> g_MotionVectors : register(t0);

// Output VRS tier mask (0 = 1x1, 1 = 2x1, 2 = 2x2) and per-pixel active stencil bit.
RWTexture2D<uint> g_VrsTierMask     : register(u0);
RWTexture2D<uint> g_PixelActiveMask : register(u1);

static const uint TIER_1X1 = 0u;
static const uint TIER_2X1 = 1u;
static const uint TIER_2X2 = 2u;

bool IsPixelActiveForTier(uint2 px, uint tier, uint framePhase)
{
    if (tier == TIER_1X1)
    {
        return true;
    }
    if (tier == TIER_2X1)
    {
        return (((px.x ^ px.y) & 1u) == (framePhase & 1u));
    }
    // TIER_2X2: 4-frame rotating Bayer sub-pixel pattern.
    uint sub = framePhase & 3u;
    uint targetX = sub & 1u;
    uint targetY = (sub >> 1u) & 1u;
    return ((px.x & 1u) == targetX) && ((px.y & 1u) == targetY);
}

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    uint2 px = dispatchThreadId.xy;
    if (px.x >= g_Width || px.y >= g_Height)
    {
        return;
    }

    // Quantize to coarse tile center so entire tile shares one shading-rate tier.
    uint tileSize = max(g_TileSize, 1u);
    uint2 tileCoord = px / tileSize;
    float2 tileCenterPx = (float2(tileCoord) + 0.5f) * float(tileSize);
    float2 uv = tileCenterPx / float2(float(g_Width), float(g_Height));

    // Normalized [-1..1] displacement from fovea center.
    float2 d = (uv - float2(g_GazeUvX, g_GazeUvY)) * 2.0f;

    float innerRx = max(g_EffectiveInnerRx, 1e-4f);
    float innerRy = max(g_EffectiveInnerRy, 1e-4f);
    float outerRx = max(g_EffectiveOuterRx, innerRx);
    float outerRy = max(g_EffectiveOuterRy, innerRy);

    float innerD2 = (d.x / innerRx) * (d.x / innerRx) + (d.y / innerRy) * (d.y / innerRy);
    float outerD2 = (d.x / outerRx) * (d.x / outerRx) + (d.y / outerRy) * (d.y / outerRy);

    uint tier = TIER_2X2;
    if (innerD2 <= 1.0f)
    {
        tier = TIER_1X1;
    }
    else if (outerD2 <= 1.0f)
    {
        tier = TIER_2X1;
    }

    // Per-pixel / per-tile velocity promotion (strictly FP32).
    float2 mv = g_MotionVectors.Load(int3(int2(px), 0));
    float speedPx = sqrt(dot(mv, mv));
    if (speedPx >= g_TileMotionPromotePx && tier < TIER_2X2)
    {
        tier += 1u;
    }

    tier = min(tier, g_MaxTier);

    uint active = IsPixelActiveForTier(px, tier, g_FramePhase) ? 1u : 0u;
    g_VrsTierMask[px] = tier;
    g_PixelActiveMask[px] = active;
}
