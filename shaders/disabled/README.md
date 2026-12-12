# Disabled replacements

These hand-written mesh shaders shipped in v0.4.6–v0.4.8 and are not built or shipped since v0.4.9,
because they cause vertex explosions on palms, plants and ground cover (issue #16). The layer uses
its own translated shader for these hashes instead.

- `adc5c689b0552cc2` rigid prop foliage, `89a622617919c92a` skinned prop foliage (both use `foliage_mesh_common.hlsli`)
- `a6a6702e5c2a8ba9` ground cover
- `b7a81f5b96f4ca93` PBR meshlet shader (removed with the others in the user test that cleared the bug; not shown to be faulty)

Status & promotion blockers (audited):
1. **FIXED — `packShift != 0` packed meshlet group unpacking (`foliage_mesh_common.hlsli`, `a6a6702e5c2a8ba9.mesh.hlsl`):**
   - Separated vertex-side (`subV`, `meshletSlotV`, `mDescV`, `mVertCountV`) and primitive-side (`subP`, `meshletSlotP`, `mDescP`, `mPrimCountP`, `mVertCountP`, `primListIdxP`, including indirect list lookup for `meshletSlotP` in rigid foliage) paths so `packV != packP` packs never read triangles from the wrong sub-meshlet.
   - Switched `outV`/`outP`, `localV`/`localP`, and `primVertBase` to use group-uniform pack strides (`packV`/`packP`), eliminating `gs_meshCounts` and the group barrier while enforcing per-sub-meshlet `mVertCountV`/`mPrimCountP`/`mVertCountP` bounds checks and guarding `(packedCmd & 0x08000000u) == 0` when `packShift != 0`.
   - Verified clean SM 6.6 DXIL compilation (`dxc.exe -T ms_6_6 -E main -O3`) with 0 warnings/errors for all four shaders.
2. **BLOCKED (kept disabled) — NVIDIA `USER_ZERO` root-constant hazard (LarpCity #2811, `crates/larp-gpu/src/shader_replace.rs` `RETIRED`):**
   - All four parked mesh shaders (including `b7a81f5b96f4ca93`) read root constants via static constant-row `ud[...]` indexing in `cbuffer UserData : register(b0, space0)`, bypassing the translator's `USER_ZERO` dynamic-row workaround for NVIDIA graphics-stage mesh pipelines (black objects / red foliage flicker / tree model swapping on NVIDIA).
   - All four hashes remain listed in `RETIRED` in `crates/larp-gpu/src/shader_replace.rs` and require live GPU capture verification (gas station with plants, including NVIDIA hardware) before removing from `RETIRED` and promoting back to `../replace/`.
