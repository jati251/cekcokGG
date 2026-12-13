# RAGE 9 `IsSeriesS()` 70-Caller Audit (`title+0x00075140`)

> **Build:** Retail Xbox Series (`b99f876b74d4a77f...`)  
> **Device-Type Singleton:** `XSystemGetDeviceType()` (`title+0x55deb88`) → `IsSeriesS()` (`title+0x00075140`, caches `eax == 6` into `title+0x71b63b0`).

This clean-room audit classifies all **70 direct call sites** of `IsSeriesS()` discovered in the binary so future **PC-Hybrid** work can selectively combine Series X quality/DLAA paths with Series S lean memory/RT budgets without tripping console-specific hard asserts.

---

## 1. High-Value Memory & Pool Budget Callers (`MEM_BUDGET`)

| RVA | Observed Constants (Series S vs Series X) | Notes / Hybrid Potential |
|---|---|---|
| `title+0x00075424` | `0x2800000` (40 MiB) vs `0x4000000` (64 MiB) | Core allocator / heap pool split. |
| `title+0x02479694` | `0x40500000` (1,029 MiB) vs `0x73f00000` (1,855 MiB) | Major GPU/VRAM pool split (~826 MiB delta) — prime candidate for 8 GB Hybrid mode. |
| `title+0x0247ad3e` | `0x5200000` (82 MiB) vs `0x4000000` (64 MiB) | Back-buffer budget (already guarded by `hooks::backbuffer_budget`; do NOT alter independently — assert at `title+0x247AF2D`). |
| `title+0x0325e7da` | `0xfa00000` (250 MiB) vs `0x1f400000` (500 MiB) | 250 MiB vs 500 MiB subsystem pool — strong candidate for mid-range 8 GB VRAM trim. |
| `title+0x01e1ced4` / `0x01e1cfb0` | Page/arena sizing (`shl 0x21`, `0x3fffff`) | Memory arena / alias page count (keep aligned with `xmem`). |
| `title+0x01df5071` / `0x02bc2fb0` | Bitflag / table stride (`shl 4` / `shl 6`) | Console-tier table indexers. |

---

## 2. Capacity, Entity & Instance Tier Selectors (`SELECT_TIER`)

| RVA | Observed Constants (Series S vs Series X) | Notes / Hybrid Potential |
|---|---|---|
| `title+0x01d488a5` | `4,752` (`0x1290`) vs `11,360` (`0x2c60`) | Pool / slot capacity split (2.4× reduction on Series S). |
| `title+0x02216bf4` | `0xdc00000` (220 MiB) | Render / upscaler workspace budget (near DLAA assert `title+0x2219650` — keep paired with Series X when enabling Native/DLAA). |
| `title+0x025a8754` | `255` (`0xff`) vs `455` (`0x1c7`) | Per-frame cap / count limit. |
| `title+0x056f5d54` | `5,000` (`0x1388`) vs `10,000` (`0x2710`) | Half-density object/effect cap on Series S. |
| `title+0x056fe415` / `0x056fe429` | `10`/`20` and `25`/`50` | Dual-threshold spawning / pool caps. |
| `title+0x057000f7` / `0x0570010b` | `10`/`20` and `25`/`50` | Paired with `0x056fe415` family. |
| `title+0x05b286d4` | `5,120` (`0x1400`) vs `8,192` (`0x2000`) | Buffer/instance capacity split. |
| `title+0x05b5251f` | `24` (`0x18`) vs `30` (`0x1e`), `0xa00000` / `0x1e00000` | Queue/budget split (10 MiB / 30 MiB). |
| `title+0x05b83207` | `100,000` (`0x186a0`) vs `152,000` (`0x251c0`) | High-count drawable/instance array cap — strong CPU+VRAM lever. |
| `title+0x05d425c4` | `3,072` (`0xc00`) vs `6,144` (`0x1800`) | 2× capacity split. |

---

## 3. Float Quality / Distance Multipliers (`FLOAT_QUALITY`)

- `title+0x0067e548`, `title+0x00844b29`, `title+0x00cc3be9`, `title+0x01fb4304`, `title+0x028ef695`, `title+0x03774642`, `title+0x0402a777`
- Select scalar/SIMD float thresholds (LOD/shadow/quality multipliers) between Series S and Series X.

---

## 4. Recommended Next Step for PC-Hybrid Mode

1. **Keep `ConsoleMode = 0x64` (Series X)** for high-VRAM PCs (`>= 12 GB`) so Native/DLAA (`title+0x2219650`) and full Series X presets work natively.
2. **For 8 GB PC-Hybrid experiments:** test selectively forcing `title+0x02479694` (1,029 vs 1,855 MiB pool) and `title+0x0325e7da` (250 vs 500 MiB pool) to the Series S branch while leaving `title+0x02216bf4` and `title+0x0247ad3e` untouched.
3. **Never patch** `title+0x0247ad3e` without matching `backbuffer_budget`, and never allow `scale >= 0.98` when `title+0x02216bf4` is on the Series S branch.
