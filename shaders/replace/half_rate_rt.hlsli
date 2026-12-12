// half_rate_rt.hlsli: shared Half-Rate RT tuning macros for RT reflection & directional shadow shaders.
// When neither LARP_HALF_RATE_RT_REFLECTIONS nor LARP_HALF_RATE_RT_SHADOWS is defined, every macro
// expands to the exact original expression so base shaders remain bit-exact unchanged.
#ifndef LARP_HALF_RATE_RT_HLSLI
#define LARP_HALF_RATE_RT_HLSLI

#ifdef LARP_HALF_RATE_RT_REFLECTIONS
#define LARP_RT_REFL_TMAX(orig) min((orig), 250.0f)
#define LARP_RT_REFL_CAP(orig) min((orig), 12u)
#else
#define LARP_RT_REFL_TMAX(orig) (orig)
#define LARP_RT_REFL_CAP(orig) (orig)
#endif

#ifdef LARP_HALF_RATE_RT_SHADOWS
#define LARP_RT_SHADOW_CAP 8u
#define LARP_RT_SHADOW_TMAX(orig) min((orig), 384.0f)
#define LARP_HR_SHADOW_BEGIN(valid_expr) \
    uint hrLane = WaveGetLaneIndex(); \
    uint hrPartner = hrLane ^ 1u; \
    uint4 hrActive = WaveActiveBallot(true); \
    bool hrPartnerActive = ((hrActive[hrPartner >> 5u] >> (hrPartner & 31u)) & 1u) != 0u; \
    uint hrSafePartner = hrPartnerActive ? hrPartner : hrLane; \
    bool hrValid = (valid_expr); \
    float3 hrPOrg = WaveReadLaneAt(rq_origin, hrSafePartner); \
    float3 hrPDir = WaveReadLaneAt(rq_direction, hrSafePartner); \
    bool hrPValid = WaveReadLaneAt(hrValid, hrSafePartner); \
    float3 hrDOrg = rq_origin - hrPOrg; \
    bool hrSkip = ((hrLane & 1u) != 0u) && hrPartnerActive && hrPValid && hrValid \
        && (dot(hrDOrg, hrDOrg) < 0.0625f) && (dot(rq_direction, hrPDir) > 0.992f); \
    if (hrValid && !hrSkip)
#define LARP_HR_SHADOW_END() \
    { \
        bool hrPHit = WaveReadLaneAt(rq_hit, hrSafePartner); \
        float hrPT = WaveReadLaneAt(rq_t, hrSafePartner); \
        float2 hrPBary = WaveReadLaneAt(rq_bary, hrSafePartner); \
        bool hrPFront = WaveReadLaneAt(rq_front, hrSafePartner); \
        uint hrPCount = WaveReadLaneAt(rq_count, hrSafePartner); \
        uint hrPContrib = WaveReadLaneAt(rt_contribution, hrSafePartner); \
        uint hrPGeom = WaveReadLaneAt(rt_geometry, hrSafePartner); \
        uint hrPPrim = WaveReadLaneAt(rt_primitive, hrSafePartner); \
        if (hrSkip) \
        { \
            rq_hit = hrPHit; \
            rq_t = hrPT; \
            rq_bary = hrPBary; \
            rq_front = hrPFront; \
            rq_count = hrPCount; \
            rt_contribution = hrPContrib; \
            rt_geometry = hrPGeom; \
            rt_primitive = hrPPrim; \
        } \
    }
#else
#define LARP_RT_SHADOW_CAP 24u
#define LARP_RT_SHADOW_TMAX(orig) (orig)
#define LARP_HR_SHADOW_BEGIN(valid_expr) if (valid_expr)
#define LARP_HR_SHADOW_END()
#endif

#endif
