// PascalForge (GTX 1050 Ti / GP107) — SM 6.0 Pure-FP32 Compute Shader
// Sparse World-Space 3D Irradiance Clipmap (32x16x32 Toroidal SH L1 RGB Grid)
// with Amortized 1/8-Slice Per-Frame Update (4 Z-layers = 2048 probes/frame).
//
// NOTE: Strictly FP32 (`float`) — no `min16float` / `float16_t`.

struct ShL1Rgb
{
    float4 r; // [L0, L1y, L1z, L1x]
    float4 g;
    float4 b;
};

cbuffer ClipmapUpdateParams : register(b0)
{
    int3   gOriginCell;
    float  gVoxelSize;
    uint   gZSliceStart;     // 0, 4, 8, ..., 28
    uint   gZSliceCount;     // 4 (1/8 of 32)
    float  gHysteresis;      // e.g. 0.85
    uint   gFrameIndex;
    float3 gSunDirection;
    float  gSunIntensity;
    float3 gSunColor;
    float  gSkyIntensity;
    float3 gSkyColor;
    float  gGroundBounceScale;
    float3 gGroundColor;
    float  gPad0;
};

RWStructuredBuffer<ShL1Rgb> gClipmapProbes : register(u0);

static const uint  GRID_X = 32u;
static const uint  GRID_Y = 16u;
static const uint  GRID_Z = 32u;
static const float PI     = 3.14159265359f;
static const float SH_C0  = 0.28209479177f;
static const float SH_C1  = 0.48860251190f;

uint WorldToToroidalIndex(int3 cell)
{
    uint tx = (uint)(cell.x & (int)(GRID_X - 1u));
    uint ty = (uint)(cell.y & (int)(GRID_Y - 1u));
    uint tz = (uint)(cell.z & (int)(GRID_Z - 1u));
    return (tz * GRID_Y + ty) * GRID_X + tx;
}

ShL1Rgb ProjectDirectionalL1(float3 dir, float3 radiance)
{
    float3 d = normalize(dir);
    float4 basis = float4(SH_C0, SH_C1 * d.y, SH_C1 * d.z, SH_C1 * d.x) * (4.0f * PI);
    ShL1Rgb sh;
    sh.r = radiance.r * basis;
    sh.g = radiance.g * basis;
    sh.b = radiance.b * basis;
    return sh;
}

ShL1Rgb ProjectHemisphereL1(float3 skyRgb, float3 groundRgb)
{
    // Analytic projection of upper (+Y) sky and lower (-Y) ground hemispheres into L1 SH.
    float3 avg = 0.5f * (skyRgb + groundRgb);
    float3 diff = 0.5f * (skyRgb - groundRgb);
    float invC0 = 1.0f / SH_C0;
    float l1Scale = (PI * SH_C1);

    ShL1Rgb sh;
    sh.r = float4(avg.r * invC0, diff.r * l1Scale, 0.0f, 0.0f);
    sh.g = float4(avg.g * invC0, diff.g * l1Scale, 0.0f, 0.0f);
    sh.b = float4(avg.b * invC0, diff.b * l1Scale, 0.0f, 0.0f);
    return sh;
}

[numthreads(8, 8, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    uint localX = dispatchThreadId.x;
    uint localY = dispatchThreadId.y;
    uint sliceOffset = dispatchThreadId.z;

    if (localX >= GRID_X || localY >= GRID_Y || sliceOffset >= gZSliceCount)
    {
        return;
    }

    uint localZ = gZSliceStart + sliceOffset;
    if (localZ >= GRID_Z)
    {
        return;
    }

    int3 worldCell = gOriginCell + int3((int)localX, (int)localY, (int)localZ);
    uint flatIndex = WorldToToroidalIndex(worldCell);

    // Height-attenuated sky visibility approximation for zero-DXR world bounce
    float heightFactor = saturate((float)localY / (float)(GRID_Y - 1u));
    float3 skyContrib = gSkyColor * gSkyIntensity * lerp(0.55f, 1.0f, heightFactor);
    float3 groundContrib = gGroundColor * gGroundBounceScale * lerp(1.0f, 0.4f, heightFactor);

    ShL1Rgb target = ProjectHemisphereL1(skyContrib, groundContrib);
    ShL1Rgb sunSh = ProjectDirectionalL1(gSunDirection, gSunColor * gSunIntensity * 0.25f);
    target.r += sunSh.r;
    target.g += sunSh.g;
    target.b += sunSh.b;

    ShL1Rgb prev = gClipmapProbes[flatIndex];
    // Cold-start detection: if probe was just cleared by toroidal recenter, snap immediately
    float prevEnergy = abs(prev.r.x) + abs(prev.g.x) + abs(prev.b.x);
    float h = (prevEnergy < 1e-5f) ? 0.0f : clamp(gHysteresis, 0.0f, 0.95f);

    ShL1Rgb blended;
    blended.r = lerp(target.r, prev.r, h);
    blended.g = lerp(target.g, prev.g, h);
    blended.b = lerp(target.b, prev.b, h);

    gClipmapProbes[flatIndex] = blended;
}
