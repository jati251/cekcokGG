// PascalForge On-the-Fly BC7 -> BC1 (DXT1) Compute Transcoder
// Target: Shader Model 6.0 (cs_6_0) — Pure FP32 ALU safe for NVIDIA Pascal (GP107 / GTX 1050 Ti)
//
// Design notes:
// - Zero FP16 / min16float arithmetic (GP107 has 1:64 FP16 throughput; FP32 executes at full 1:1 rate).
// - Reads decoded texels from the source BC7 SRV via Load(), leveraging Pascal's fixed-function
//   TMU BC7 hardware decompression at zero shader ALU cost.
// - Each thread encodes one 4x4 texel block into an 8-byte BC1 block (uint2: endpoints + 2-bit indices).

cbuffer TranscodeParams : register(b0)
{
    uint g_SrcWidth;
    uint g_SrcHeight;
    uint g_MipLevel;
    float g_AlphaThreshold; // <= 0.0f => 4-color opaque mode; > 0.0f => 1-bit punch-through alpha mode
};

Texture2D<float4> g_SrcBc7Texture : register(t0);
RWTexture2D<uint2> g_DstBc1Blocks : register(u0);

uint PackRgb565(float3 rgb)
{
    float3 c = saturate(rgb);
    uint r5 = (uint)round(c.r * 31.0f);
    uint g6 = (uint)round(c.g * 63.0f);
    uint b5 = (uint)round(c.b * 31.0f);
    return (r5 << 11) | (g6 << 5) | b5;
}

float3 UnpackRgb565(uint packed)
{
    uint r5 = (packed >> 11) & 0x1Fu;
    uint g6 = (packed >> 5) & 0x3Fu;
    uint b5 = packed & 0x1Fu;

    float r = (float)((r5 << 3) | (r5 >> 2)) * (1.0f / 255.0f);
    float g = (float)((g6 << 2) | (g6 >> 4)) * (1.0f / 255.0f);
    float b = (float)((b5 << 3) | (b5 >> 2)) * (1.0f / 255.0f);
    return float3(r, g, b);
}

float ColorDistSq(float3 a, float3 b)
{
    float3 d = a - b;
    return dot(d, d);
}

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    uint blocksX = (g_SrcWidth + 3u) >> 2;
    uint blocksY = (g_SrcHeight + 3u) >> 2;
    if (dispatchThreadId.x >= blocksX || dispatchThreadId.y >= blocksY)
    {
        return;
    }

    uint baseX = dispatchThreadId.x * 4u;
    uint baseY = dispatchThreadId.y * 4u;

    float4 texels[16];
    float3 minRgb = float3(1.0f, 1.0f, 1.0f);
    float3 maxRgb = float3(0.0f, 0.0f, 0.0f);
    bool usePunchThrough = false;
    uint opaqueCount = 0u;

    [unroll]
    for (uint ty = 0u; ty < 4u; ++ty)
    {
        uint sy = min(baseY + ty, g_SrcHeight - 1u);
        [unroll]
        for (uint tx = 0u; tx < 4u; ++tx)
        {
            uint sx = min(baseX + tx, g_SrcWidth - 1u);
            float4 t = g_SrcBc7Texture.Load(int3((int)sx, (int)sy, (int)g_MipLevel));
            uint idx = ty * 4u + tx;
            texels[idx] = t;

            if (g_AlphaThreshold > 0.0f && t.a < g_AlphaThreshold)
            {
                usePunchThrough = true;
            }
            else
            {
                opaqueCount++;
                minRgb = min(minRgb, t.rgb);
                maxRgb = max(maxRgb, t.rgb);
            }
        }
    }

    // Fully transparent punch-through block.
    if (usePunchThrough && opaqueCount == 0u)
    {
        g_DstBc1Blocks[dispatchThreadId.xy] = uint2(0u, 0xFFFFFFFFu);
        return;
    }

    uint c0;
    uint c1;
    uint packedIndices = 0u;

    if (!usePunchThrough)
    {
        // 4-color opaque mode (c0 > c1): 1/16th bounding-box inset for higher PSNR.
        float3 inset = (maxRgb - minRgb) * (1.0f / 16.0f);
        c0 = PackRgb565(maxRgb - inset);
        c1 = PackRgb565(minRgb + inset);

        if (c0 == c1)
        {
            g_DstBc1Blocks[dispatchThreadId.xy] = uint2(c0 | (c1 << 16), 0u);
            return;
        }

        if (c0 < c1)
        {
            uint tmp = c0;
            c0 = c1;
            c1 = tmp;
        }

        float3 p0 = UnpackRgb565(c0);
        float3 p1 = UnpackRgb565(c1);
        float3 p2 = (2.0f * p0 + p1) * (1.0f / 3.0f);
        float3 p3 = (p0 + 2.0f * p1) * (1.0f / 3.0f);

        [unroll]
        for (uint i = 0u; i < 16u; ++i)
        {
            float3 rgb = texels[i].rgb;
            float d0 = ColorDistSq(rgb, p0);
            float d1 = ColorDistSq(rgb, p1);
            float d2 = ColorDistSq(rgb, p2);
            float d3 = ColorDistSq(rgb, p3);

            uint bestIdx = 0u;
            float bestDist = d0;
            if (d1 < bestDist) { bestDist = d1; bestIdx = 1u; }
            if (d2 < bestDist) { bestDist = d2; bestIdx = 2u; }
            if (d3 < bestDist) { bestIdx = 3u; }

            packedIndices |= (bestIdx << (i * 2u));
        }
    }
    else
    {
        // 3-color + 1-bit transparent mode (c0 <= c1).
        c0 = PackRgb565(minRgb);
        c1 = PackRgb565(maxRgb);
        if (c0 > c1)
        {
            uint tmp = c0;
            c0 = c1;
            c1 = tmp;
        }

        float3 p0 = UnpackRgb565(c0);
        float3 p1 = UnpackRgb565(c1);
        float3 p2 = (p0 + p1) * 0.5f;

        [unroll]
        for (uint i = 0u; i < 16u; ++i)
        {
            uint bestIdx = 3u;
            if (texels[i].a >= g_AlphaThreshold)
            {
                float3 rgb = texels[i].rgb;
                float d0 = ColorDistSq(rgb, p0);
                float d1 = ColorDistSq(rgb, p1);
                float d2 = ColorDistSq(rgb, p2);

                bestIdx = 0u;
                float bestDist = d0;
                if (d1 < bestDist) { bestDist = d1; bestIdx = 1u; }
                if (d2 < bestDist) { bestIdx = 2u; }
            }
            packedIndices |= (bestIdx << (i * 2u));
        }
    }

    g_DstBc1Blocks[dispatchThreadId.xy] = uint2(c0 | (c1 << 16), packedIndices);
}
