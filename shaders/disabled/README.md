# Disabled replacements

These hand-written mesh shaders shipped in v0.4.6–v0.4.8 and are not built or shipped since v0.4.9,
because they cause vertex explosions on palms, plants and ground cover (issue #16). The layer uses
its own translated shader for these hashes instead.

- `adc5c689b0552cc2` rigid prop foliage, `89a622617919c92a` skinned prop foliage (both use `foliage_mesh_common.hlsli`)
- `a6a6702e5c2a8ba9` ground cover
- `b7a81f5b96f4ca93` PBR meshlet shader (removed with the others in the user test that cleared the bug; not shown to be faulty)

Known bugs & promotion blockers (audited):
1. **`packShift != 0` packed meshlet group unpacking (`foliage_mesh_common.hlsli` L827-969, `a6a6702e5c2a8ba9.mesh.hlsl` L411-493):**
   - `meshletSlot = baseMeshlet + subV` loads only the vertex-side meshlet descriptor (`mDesc`, `primListIdx`), yet the primitive emit path indexes that descriptor's triangle list with `localP` (from `subP = tid / packP`). Whenever `packV != packP`, triangles read from the wrong sub-meshlet and join vertices across meshlets/instances.
   - `totalVerts`, `totalPrims`, `localV`, `localP`, and `primVertBase` use per-meshlet `mVertCount`/`mPrimCount` instead of the pack stride counts `packV`/`packP` (causing index drift/underflow whenever any sub-meshlet in a pack has fewer vertices or primitives than `packV`/`packP`), and `gs_meshCounts` takes thread 0's `mVertCount`/`mPrimCount` rather than `packV`/`packP`.
   - Separate vertex (`subV` -> `meshletSlotV`, `mDescV`, bounds `localV < mVertCountV`) and primitive (`subP` -> `meshletSlotP`, `mDescP`, bounds `localP < mPrimCountP`, including indirect list lookup for `meshletSlotP`) paths are required, plus verification of `totalPacked` when `(packedCmd & 0x08000000u) == 0`.
2. **NVIDIA `USER_ZERO` root-constant hazard (LarpCity #2811, `crates/larp-gpu/src/shader_replace.rs` `RETIRED`):**
   - All four parked mesh shaders (including `b7a81f5b96f4ca93`) read root constants via static constant-row `ud[...]` indexing in `cbuffer UserData : register(b0, space0)`, bypassing the translator's `USER_ZERO` dynamic-row workaround for NVIDIA graphics-stage mesh pipelines (black objects / red foliage flicker / tree model swapping on NVIDIA).

Fix both issues, verify against the translated shader (`LARP_SHADER_SAVE`) on a live GPU capture at the gas station with plants (including NVIDIA hardware), remove the hash from `RETIRED` in `crates/larp-gpu/src/shader_replace.rs`, and only then move a file back to `../replace/`.
