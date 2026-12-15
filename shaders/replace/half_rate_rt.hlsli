// half_rate_rt.hlsli: shared RT tuning macros for Half-Rate RT and Zero-RT Lightweight shaders.
// When none of LARP_NO_RT_LIGHTWEIGHT / LARP_HALF_RATE_RT_REFLECTIONS / LARP_HALF_RATE_RT_SHADOWS
// is defined, every macro expands to the exact original expression so base shaders remain bit-exact.
#ifndef LARP_HALF_RATE_RT_HLSLI
#define LARP_HALF_RATE_RT_HLSLI

#ifdef LARP_NO_RT_LIGHTWEIGHT
// Zero-RT Lightweight mode: compile-time dead-code-eliminates all RayQuery / TraceRayInline
// loops and candidate alpha-test bodies, leaving only clean miss outputs (SSR/cubemap +
// sky/hemisphere ambient + raster shadow maps).
#define LARP_RT_REFL_TMAX(orig) 0.0f
#define LARP_RT_REFL_CAP(orig) 0u
#define LARP_RT_SHADOW_CAP 0u
#define LARP_RT_SHADOW_TMAX(orig) 0.0f
#define LARP_HR_SHADOW_BEGIN(valid_expr) if (false)
#define LARP_HR_SHADOW_END()
#define LARP_SP_TRACE_GUARD(expr) if (false)
#else

#ifdef LARP_HALF_RATE_RT_REFLECTIONS
#define LARP_RT_REFL_TMAX(orig) min((orig), 250.0f)
#define LARP_RT_REFL_CAP(orig) min((orig), 12u)
#else
#define LARP_RT_REFL_TMAX(orig) (orig)
#define LARP_RT_REFL_CAP(orig) (orig)
#endif

#ifdef LARP_HALF_RATE_RT_SHADOWS
// Raised from 8u -> 16u to stop foliage leaf-edge alpha-test shadow crawling.
#define LARP_RT_SHADOW_CAP 16u
#define LARP_RT_SHADOW_TMAX(orig) min((orig), 384.0f)
// Tightened from 25 cm (0.0625) / 0.992 -> 5 cm (0.0025) / 0.9985, plus:
// 1. Near-field `rq_tmin` floor (`LARP_HR_SHADOW_MIN_TMIN`, default 0.02):
//    RAGE 9's shadow `rq_tmin` is depth-scaled bias, so very small `rq_tmin`
//    corresponds to close-up player/foreground contact shadows — keep them 100% full-rate.
// 2. Partner `rq_tmin` parity (<= 15% delta): rejects depth discontinuities,
//    object silhouettes, and foliage leaf-edge boundaries.
// 3. Ray-axis co-planarity (`abs(dot(hrDOrg, rq_direction)) < 0.015f`):
//    rejects grazing step edges (character terminators, trash bins, EV chargers).
#ifndef LARP_HR_SHADOW_MIN_TMIN
#define LARP_HR_SHADOW_MIN_TMIN 0.02f
#endif
#define LARP_HR_SHADOW_BEGIN(valid_expr) \
    uint hrLane = WaveGetLaneIndex(); \
    uint hrPartner = hrLane ^ 1u; \
    uint4 hrActive = WaveActiveBallot(true); \
    bool hrPartnerActive = ((hrActive[hrPartner >> 5u] >> (hrPartner & 31u)) & 1u) != 0u; \
    uint hrSafePartner = hrPartnerActive ? hrPartner : hrLane; \
    bool hrValid = (valid_expr); \
    float3 hrPOrg = WaveReadLaneAt(rq_origin, hrSafePartner); \
    float3 hrPDir = WaveReadLaneAt(rq_direction, hrSafePartner); \
    float hrPTMin = WaveReadLaneAt(rq_tmin, hrSafePartner); \
    bool hrPValid = WaveReadLaneAt(hrValid, hrSafePartner); \
    float3 hrDOrg = rq_origin - hrPOrg; \
    bool hrNearFullRate = (rq_tmin < LARP_HR_SHADOW_MIN_TMIN); \
    bool hrTMinMatch = abs(rq_tmin - hrPTMin) <= max(rq_tmin * 0.15f, 0.002f); \
    bool hrCoplanar = abs(dot(hrDOrg, rq_direction)) < 0.015f; \
    bool hrSkip = ((hrLane & 1u) != 0u) && hrPartnerActive && hrPValid && hrValid \
        && !hrNearFullRate && hrTMinMatch && hrCoplanar \
        && (dot(hrDOrg, hrDOrg) < 0.0025f) && (dot(rq_direction, hrPDir) > 0.9985f); \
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
// Tuned stock RT shadow cap & horizon tmax:
// - 16u matches `trace_shadow_rays.hlsli` (`SHADOW_RAY_CANDIDATE_CAP = 16u`),
//   cutting worst-case foliage/fence alpha-test warp divergence by 33% with
//   zero leaf-edge crawling (issues only appeared below 16u).
// - 512m horizon tmax trims ultra-far sun-shadow ray traversal where CSM
//   already covers distant geometry.
#define LARP_RT_SHADOW_CAP 16u
#define LARP_RT_SHADOW_TMAX(orig) min((orig), 512.0f)
#define LARP_HR_SHADOW_BEGIN(valid_expr) if (valid_expr)
#define LARP_HR_SHADOW_END()
#endif

#define LARP_SP_TRACE_GUARD(expr) if (expr)

#endif
#endif
