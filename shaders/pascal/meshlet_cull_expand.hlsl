// PascalForge (GTX 1050 Ti / GP107) — SM 6.0 Pure-FP32 Compute Shader
// Two-Phase Meshlet Culling (Frustum + Backface Normal Cone + Hi-Z) &
// Atomic DrawIndexedIndirectArgs Emission (emulating DispatchMesh).
//
// NOTE: Strictly FP32 (`float`) — no `min16float` / `float16_t` because
// Pascal GP107 has 1:64 FP16 throughput.

struct MeshletBounds
{
    float3 center;
    float  radius;
    float3 coneApex;
    float  coneCutoff;
    float3 coneAxis;
    uint   flags;
};

struct MeshletDrawDesc
{
    uint indexCount;
    uint startIndexLocation;
    int  baseVertexLocation;
    uint instanceId;
    uint materialId;
    uint lodLevel;
    uint triangleCount;
    uint vertexCount;
};

// Matches D3D12_DRAW_INDEXED_ARGUMENTS (20 bytes).
struct DrawIndexedIndirectArgs
{
    uint IndexCountPerInstance;
    uint InstanceCount;
    uint StartIndexLocation;
    int  BaseVertexLocation;
    uint StartInstanceLocation;
};

cbuffer MeshletCullParams : register(b0)
{
    float4   gFrustumPlanes[6];
    float4x4 gViewProj;
    float3   gCameraPos;
    float    gHiZDepthBias;
    uint2    gHiZDimensions;
    uint     gHiZMipCount;
    uint     gMeshletCount;
    uint     gMaxIndirectDraws;
    uint     gCullPhase;      // 0 = Phase 1 (Prev Hi-Z), 1 = Phase 2 (Current Hi-Z)
    uint     gEnableFlags;    // bit0=Frustum, bit1=Cone, bit2=HiZ, bit3=ReversedZ
    uint     gPad0;
};

StructuredBuffer<MeshletBounds>             gMeshletBounds    : register(t0);
StructuredBuffer<MeshletDrawDesc>           gMeshletDescs     : register(t1);
Texture2D<float>                            gHiZPyramid       : register(t2);
StructuredBuffer<uint>                      gPhase2InputIds   : register(t3);

RWStructuredBuffer<DrawIndexedIndirectArgs> gIndirectArgs     : register(u0);
RWStructuredBuffer<uint>                    gDrawCount        : register(u1); // [0] = emitted draws
RWStructuredBuffer<uint>                    gPhase2Candidates : register(u2);
RWStructuredBuffer<uint>                    gPhase2Count      : register(u3); // [0] = candidate count

static const uint MESHLET_FLAG_DOUBLE_SIDED = 1u << 0;
static const uint ENABLE_FRUSTUM            = 1u << 0;
static const uint ENABLE_CONE               = 1u << 1;
static const uint ENABLE_HIZ                = 1u << 2;
static const uint FLAG_REVERSED_Z           = 1u << 3;

bool FrustumIntersectsSphere(float3 center, float radius)
{
    [unroll]
    for (uint i = 0; i < 6; ++i)
    {
        float4 p = gFrustumPlanes[i];
        if (dot(p.xyz, center) + p.w < -radius)
        {
            return false;
        }
    }
    return true;
}

bool IsBackfaceConeCulled(MeshletBounds b)
{
    if ((b.flags & MESHLET_FLAG_DOUBLE_SIDED) != 0u || b.coneCutoff >= 1.0f)
    {
        return false;
    }
    float3 viewVec = b.coneApex - gCameraPos;
    float lenSq = dot(viewVec, viewVec);
    if (lenSq <= 1e-12f)
    {
        return false;
    }
    float invLen = rsqrt(lenSq);
    return (dot(viewVec, b.coneAxis) * invLen) >= b.coneCutoff;
}

bool IsHiZOccluded(float3 center, float radius, bool reversedZ)
{
    float4 clipCenter = mul(gViewProj, float4(center, 1.0f));
    if (clipCenter.w <= 1e-4f)
    {
        return false;
    }

    float2 minNdc = float2(1e30f, 1e30f);
    float2 maxNdc = float2(-1e30f, -1e30f);
    float closestZ = reversedZ ? -1e30f : 1e30f;

    [unroll]
    for (int sx = -1; sx <= 1; sx += 2)
    {
        [unroll]
        for (int sy = -1; sy <= 1; sy += 2)
        {
            [unroll]
            for (int sz = -1; sz <= 1; sz += 2)
            {
                float3 corner = center + float3((float)sx, (float)sy, (float)sz) * radius;
                float4 c = mul(gViewProj, float4(corner, 1.0f));
                if (c.w <= 1e-4f)
                {
                    return false;
                }
                float invW = 1.0f / c.w;
                float2 ndc = c.xy * invW;
                float nz = saturate(c.z * invW);

                minNdc = min(minNdc, ndc);
                maxNdc = max(maxNdc, ndc);
                closestZ = reversedZ ? max(closestZ, nz) : min(closestZ, nz);
            }
        }
    }

    float2 minUv = saturate(float2(minNdc.x * 0.5f + 0.5f, 0.5f - maxNdc.y * 0.5f));
    float2 maxUv = saturate(float2(maxNdc.x * 0.5f + 0.5f, 0.5f - minNdc.y * 0.5f));

    float2 rectPx = max((maxUv - minUv) * float2(gHiZDimensions), float2(1.0f, 1.0f));
    float maxDim = max(rectPx.x, rectPx.y);
    uint mip = min((uint)ceil(log2(maxDim)), gHiZMipCount - 1u);

    uint2 mipDims = max(gHiZDimensions >> mip, uint2(1u, 1u));
    uint2 p0 = min(uint2(floor(minUv * float2(mipDims))), mipDims - 1u);
    uint2 p1 = min(uint2(floor(maxUv * float2(mipDims))), mipDims - 1u);

    float d00 = gHiZPyramid.Load(int3(p0.x, p0.y, mip));
    float d10 = gHiZPyramid.Load(int3(p1.x, p0.y, mip));
    float d01 = gHiZPyramid.Load(int3(p0.x, p1.y, mip));
    float d11 = gHiZPyramid.Load(int3(p1.x, p1.y, mip));

    float hizDepth = reversedZ
        ? min(min(d00, d10), min(d01, d11))
        : max(max(d00, d10), max(d01, d11));

    return reversedZ
        ? ((closestZ + gHiZDepthBias) < hizDepth)
        : ((closestZ - gHiZDepthBias) > hizDepth);
}

[numthreads(64, 1, 1)]
void CSMain(uint3 dispatchThreadId : SV_DispatchThreadID)
{
    uint workIndex = dispatchThreadId.x;
    if (workIndex >= gMeshletCount)
    {
        return;
    }

    uint meshletId = (gCullPhase == 0u) ? workIndex : gPhase2InputIds[workIndex];
    MeshletBounds bounds = gMeshletBounds[meshletId];

    if ((gEnableFlags & ENABLE_FRUSTUM) != 0u)
    {
        if (!FrustumIntersectsSphere(bounds.center, bounds.radius))
        {
            return;
        }
    }

    if ((gEnableFlags & ENABLE_CONE) != 0u)
    {
        if (IsBackfaceConeCulled(bounds))
        {
            return;
        }
    }

    if ((gEnableFlags & ENABLE_HIZ) != 0u)
    {
        bool reversedZ = (gEnableFlags & FLAG_REVERSED_Z) != 0u;
        if (IsHiZOccluded(bounds.center, bounds.radius, reversedZ))
        {
            if (gCullPhase == 0u)
            {
                uint candSlot;
                InterlockedAdd(gPhase2Count[0], 1u, candSlot);
                if (candSlot < gMaxIndirectDraws)
                {
                    gPhase2Candidates[candSlot] = meshletId;
                }
            }
            return;
        }
    }

    MeshletDrawDesc desc = gMeshletDescs[meshletId];
    if (desc.indexCount == 0u)
    {
        return;
    }

    uint drawSlot;
    InterlockedAdd(gDrawCount[0], 1u, drawSlot);
    if (drawSlot < gMaxIndirectDraws)
    {
        DrawIndexedIndirectArgs cmd;
        cmd.IndexCountPerInstance = desc.indexCount;
        cmd.InstanceCount         = 1u;
        cmd.StartIndexLocation    = desc.startIndexLocation;
        cmd.BaseVertexLocation    = desc.baseVertexLocation;
        cmd.StartInstanceLocation = desc.instanceId;
        gIndirectArgs[drawSlot]   = cmd;
    }
}
