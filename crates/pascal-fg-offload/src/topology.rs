//! Host GPU adapter discovery, scoring, and Cross-Adapter iGPU offload selection.

/// PCI vendor classification for DXGI adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdapterVendor {
    Nvidia,
    Intel,
    Amd,
    MicrosoftBasicRender,
    Unknown(u32),
}

impl AdapterVendor {
    pub const fn from_pci_vendor_id(vendor_id: u32) -> Self {
        match vendor_id {
            0x10DE => Self::Nvidia,
            0x8086 => Self::Intel,
            0x1002 | 0x1022 => Self::Amd,
            0x1414 => Self::MicrosoftBasicRender,
            other => Self::Unknown(other),
        }
    }
}

/// Hardware class of a DXGI adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdapterClass {
    DiscreteGpu,
    IntegratedGpu,
    SoftwareWarp,
}

/// Descriptor for a single enumerated DXGI adapter.
#[derive(Debug, Clone, PartialEq)]
pub struct AdapterInfo {
    pub luid: u64,
    pub name: String,
    pub vendor: AdapterVendor,
    pub class: AdapterClass,
    pub dedicated_vram_mib: u64,
    pub shared_system_mem_mib: u64,
    pub supports_dx12_compute: bool,
    pub supports_cross_adapter_row_major: bool,
    pub supports_hw_dxr: bool,
    pub supports_mesh_shaders: bool,
    /// Current observed GPU utilization `[0.0 .. 1.0]` (0.0 = completely idle).
    pub current_utilization: f32,
}

impl AdapterInfo {
    /// Returns true if this adapter matches a 4GB Pascal-class discrete GPU
    /// (e.g. GTX 1050 Ti / GTX 1050 / GTX 1060 3GB: <= 4.5 GiB dedicated VRAM,
    /// no hardware DXR or Mesh Shaders).
    pub fn is_pascal_4gb_class(&self) -> bool {
        self.class == AdapterClass::DiscreteGpu
            && self.dedicated_vram_mib <= 4608
            && !self.supports_hw_dxr
            && !self.supports_mesh_shaders
    }
}

/// Selected frame-generation / frame-pacing execution mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OffloadMode {
    /// Offload 30 -> 60 FPS optical-flow + frame interpolation to an idle secondary
    /// Intel UHD / Iris / AMD Vega iGPU over a cross-adapter shared ring.
    CrossAdapterIgpu,
    /// Run pure-FP32 FSR 3.1 compute upscaling + frame generation on the primary
    /// Pascal GPU itself (used when no viable iGPU exists and dGPU headroom allows).
    ComputeFsr3,
    /// Lock cleanly to a rock-solid 30 FPS on the primary Pascal GPU (lowest
    /// input latency & zero frame-gen memory overhead when dGPU is saturated).
    NativeLocked30,
}

/// Policy knobs controlling how `AdapterTopology` selects an `OffloadMode`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TopologyPolicy {
    /// Allow cross-adapter iGPU offload when a qualifying idle iGPU is found.
    pub allow_cross_adapter_igpu: bool,
    /// Allow on-dGPU pure-FP32 compute FSR3 frame generation as fallback.
    pub allow_dgpu_compute_fg: bool,
    /// Minimum shared system memory (MiB) required on the iGPU for FG optical flow + history.
    pub min_igpu_shared_mem_mib: u64,
    /// Maximum existing iGPU utilization `[0..1]` to still consider it "idle".
    pub max_igpu_busy_utilization: f32,
    /// Minimum score threshold for an iGPU to be selected for cross-adapter FG.
    pub min_igpu_score: u32,
    /// Estimated dGPU frame time (ms) at base 30 FPS; if > `compute_fg_max_dgpu_ms`,
    /// fallback prefers `NativeLocked30` over `ComputeFsr3` to avoid starving rendering.
    pub estimated_dgpu_frame_ms: f32,
    pub compute_fg_max_dgpu_ms: f32,
}

impl Default for TopologyPolicy {
    fn default() -> Self {
        Self {
            allow_cross_adapter_igpu: true,
            allow_dgpu_compute_fg: true,
            min_igpu_shared_mem_mib: 1024,
            max_igpu_busy_utilization: 0.35,
            min_igpu_score: 50,
            estimated_dgpu_frame_ms: 25.0,
            compute_fg_max_dgpu_ms: 28.0,
        }
    }
}

/// Detailed score breakdown for a candidate secondary iGPU.
#[derive(Debug, Clone, PartialEq)]
pub struct IgpuCandidateScore {
    pub adapter_luid: u64,
    pub adapter_name: String,
    pub score: u32,
    pub disqualified_reason: Option<&'static str>,
}

/// Resolved dual-adapter (or single-adapter fallback) topology for PascalForge.
#[derive(Debug, Clone, PartialEq)]
pub struct AdapterTopology {
    pub primary_render: AdapterInfo,
    pub fg_offload_adapter: Option<AdapterInfo>,
    pub mode: OffloadMode,
    pub candidate_scores: Vec<IgpuCandidateScore>,
}

impl AdapterTopology {
    /// Score a single candidate secondary adapter for 30 -> 60 FPS cross-adapter FG.
    pub fn score_igpu_candidate(
        primary: &AdapterInfo,
        candidate: &AdapterInfo,
        policy: &TopologyPolicy,
    ) -> IgpuCandidateScore {
        let mut out = IgpuCandidateScore {
            adapter_luid: candidate.luid,
            adapter_name: candidate.name.clone(),
            score: 0,
            disqualified_reason: None,
        };

        if candidate.luid == primary.luid {
            out.disqualified_reason = Some("same_as_primary");
            return out;
        }
        if candidate.class == AdapterClass::SoftwareWarp
            || candidate.vendor == AdapterVendor::MicrosoftBasicRender
        {
            out.disqualified_reason = Some("software_warp_adapter");
            return out;
        }
        if !candidate.supports_dx12_compute {
            out.disqualified_reason = Some("no_dx12_compute");
            return out;
        }
        if !candidate.supports_cross_adapter_row_major {
            out.disqualified_reason = Some("no_cross_adapter_row_major");
            return out;
        }
        if candidate.shared_system_mem_mib < policy.min_igpu_shared_mem_mib {
            out.disqualified_reason = Some("insufficient_shared_memory");
            return out;
        }
        if candidate.current_utilization > policy.max_igpu_busy_utilization {
            out.disqualified_reason = Some("igpu_busy");
            return out;
        }

        let mut score = 0u32;

        // Integrated GPUs (Intel UHD / Iris / AMD Vega) are ideal low-power FG offload targets.
        score += match candidate.class {
            AdapterClass::IntegratedGpu => 40,
            AdapterClass::DiscreteGpu => 30, // Secondary dGPU also works if present.
            AdapterClass::SoftwareWarp => 0,
        };

        // Vendor compute/driver maturity bonus for cross-adapter optical flow.
        score += match candidate.vendor {
            AdapterVendor::Amd => 25,   // Radeon Vega / RDNA iGPUs have strong FP32 compute.
            AdapterVendor::Intel => 20, // Intel UHD 630/730/770 / Iris Xe widely paired with 1050 Ti.
            AdapterVendor::Nvidia => 25,
            _ => 5,
        };

        // Shared memory headroom bonus (up to +20 pts for >= 4 GiB shared).
        let mem_bonus = ((candidate.shared_system_mem_mib / 512).min(8) as u32) * 2 + 4;
        score += mem_bonus.min(20);

        // Idle headroom bonus (up to +15 pts when utilization == 0.0).
        let idle_frac = (1.0 - candidate.current_utilization.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        score += (idle_frac * 15.0).round() as u32;

        out.score = score;
        out
    }

    /// Discover the primary render GPU and best cross-adapter iGPU offload target
    /// from the enumerated adapter list.
    pub fn discover(adapters: &[AdapterInfo], policy: TopologyPolicy) -> Option<Self> {
        // Primary render GPU: prefer discrete GPU with highest dedicated VRAM;
        // fall back to any non-WARP DX12 adapter.
        let primary = adapters
            .iter()
            .filter(|a| a.class != AdapterClass::SoftwareWarp && a.supports_dx12_compute)
            .max_by_key(|a| {
                let discrete_rank = u64::from(a.class == AdapterClass::DiscreteGpu);
                (discrete_rank, a.dedicated_vram_mib, a.shared_system_mem_mib)
            })?
            .clone();

        let mut candidate_scores = Vec::new();
        let mut best_igpu: Option<(u32, AdapterInfo)> = None;

        for cand in adapters {
            if cand.luid == primary.luid {
                continue;
            }
            let scored = Self::score_igpu_candidate(&primary, cand, &policy);
            if scored.disqualified_reason.is_none() && scored.score >= policy.min_igpu_score {
                let replace = best_igpu
                    .as_ref()
                    .map(|(best_s, _)| scored.score > *best_s)
                    .unwrap_or(true);
                if replace {
                    best_igpu = Some((scored.score, cand.clone()));
                }
            }
            candidate_scores.push(scored);
        }

        let (mode, fg_offload_adapter) = if policy.allow_cross_adapter_igpu
            && let Some((_, igpu)) = best_igpu
        {
            (OffloadMode::CrossAdapterIgpu, Some(igpu))
        } else if policy.allow_dgpu_compute_fg
            && policy.estimated_dgpu_frame_ms <= policy.compute_fg_max_dgpu_ms
        {
            (OffloadMode::ComputeFsr3, None)
        } else {
            (OffloadMode::NativeLocked30, None)
        };

        Some(Self {
            primary_render: primary,
            fg_offload_adapter,
            mode,
            candidate_scores,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gtx_1050_ti() -> AdapterInfo {
        AdapterInfo {
            luid: 0x10DE_1C82,
            name: "NVIDIA GeForce GTX 1050 Ti".into(),
            vendor: AdapterVendor::Nvidia,
            class: AdapterClass::DiscreteGpu,
            dedicated_vram_mib: 4096,
            shared_system_mem_mib: 8192,
            supports_dx12_compute: true,
            supports_cross_adapter_row_major: true,
            supports_hw_dxr: false,
            supports_mesh_shaders: false,
            current_utilization: 0.85,
        }
    }

    fn intel_uhd_630(util: f32) -> AdapterInfo {
        AdapterInfo {
            luid: 0x8086_3E92,
            name: "Intel(R) UHD Graphics 630".into(),
            vendor: AdapterVendor::Intel,
            class: AdapterClass::IntegratedGpu,
            dedicated_vram_mib: 128,
            shared_system_mem_mib: 8192,
            supports_dx12_compute: true,
            supports_cross_adapter_row_major: true,
            supports_hw_dxr: false,
            supports_mesh_shaders: false,
            current_utilization: util,
        }
    }

    fn amd_vega_igpu() -> AdapterInfo {
        AdapterInfo {
            luid: 0x1002_1636,
            name: "AMD Radeon(TM) Vega 8 Graphics".into(),
            vendor: AdapterVendor::Amd,
            class: AdapterClass::IntegratedGpu,
            dedicated_vram_mib: 512,
            shared_system_mem_mib: 8192,
            supports_dx12_compute: true,
            supports_cross_adapter_row_major: true,
            supports_hw_dxr: false,
            supports_mesh_shaders: false,
            current_utilization: 0.02,
        }
    }

    fn ms_warp() -> AdapterInfo {
        AdapterInfo {
            luid: 0x1414_008C,
            name: "Microsoft Basic Render Driver".into(),
            vendor: AdapterVendor::MicrosoftBasicRender,
            class: AdapterClass::SoftwareWarp,
            dedicated_vram_mib: 0,
            shared_system_mem_mib: 8192,
            supports_dx12_compute: true,
            supports_cross_adapter_row_major: true,
            supports_hw_dxr: false,
            supports_mesh_shaders: false,
            current_utilization: 0.0,
        }
    }

    #[test]
    fn pairs_gtx_1050_ti_with_idle_intel_uhd_igpu() {
        let adapters = vec![gtx_1050_ti(), intel_uhd_630(0.03), ms_warp()];
        let topo = AdapterTopology::discover(&adapters, TopologyPolicy::default()).unwrap();

        assert!(topo.primary_render.is_pascal_4gb_class());
        assert_eq!(topo.mode, OffloadMode::CrossAdapterIgpu);
        let igpu = topo.fg_offload_adapter.expect("expected Intel UHD iGPU");
        assert_eq!(igpu.vendor, AdapterVendor::Intel);
    }

    #[test]
    fn prefers_amd_vega_over_intel_uhd_when_both_idle() {
        let adapters = vec![gtx_1050_ti(), intel_uhd_630(0.05), amd_vega_igpu()];
        let topo = AdapterTopology::discover(&adapters, TopologyPolicy::default()).unwrap();

        assert_eq!(topo.mode, OffloadMode::CrossAdapterIgpu);
        assert_eq!(topo.fg_offload_adapter.unwrap().vendor, AdapterVendor::Amd);
    }

    #[test]
    fn falls_back_cleanly_when_no_igpu_or_igpu_busy() {
        // No iGPU present (only 1050 Ti + WARP) -> falls back to ComputeFsr3 when headroom permits.
        let adapters_no_igpu = vec![gtx_1050_ti(), ms_warp()];
        let topo_fsr = AdapterTopology::discover(&adapters_no_igpu, TopologyPolicy::default()).unwrap();
        assert_eq!(topo_fsr.mode, OffloadMode::ComputeFsr3);
        assert!(topo_fsr.fg_offload_adapter.is_none());

        // Busy iGPU + saturated dGPU -> falls back to NativeLocked30.
        let adapters_busy = vec![gtx_1050_ti(), intel_uhd_630(0.80)];
        let policy_saturated = TopologyPolicy {
            estimated_dgpu_frame_ms: 31.5,
            ..TopologyPolicy::default()
        };
        let topo_locked = AdapterTopology::discover(&adapters_busy, policy_saturated).unwrap();
        assert_eq!(topo_locked.mode, OffloadMode::NativeLocked30);
        assert!(topo_locked.fg_offload_adapter.is_none());
    }
}
