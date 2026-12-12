//! Cross-Adapter iGPU Frame Generation Offload & FSR 3.1 Pascal Compute Config.
//!
//! On a 4GB GTX 1050 Ti (GP107), running native 60 FPS in modern RAGE 9 titles is
//! bandwidth- and ALU-bound. However, many desktop/laptop systems with a GTX 1050 Ti
//! also have an idle integrated GPU (Intel UHD 630/730/770, Iris Xe, or AMD Radeon
//! Vega iGPU). This crate:
//! 1. Discovers and scores host adapters (`AdapterTopology`) to pair the primary
//!    4GB Pascal dGPU with an idle iGPU for 30 -> 60 FPS cross-adapter frame
//!    generation (`OffloadMode::CrossAdapterIgpu`), with clean fallback to
//!    `OffloadMode::ComputeFsr3` or `OffloadMode::NativeLocked30` when no viable
//!    iGPU is present.
//! 2. Manages the 64KB-aligned `D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER` staging ring
//!    (`CrossAdapterRing`) and cross-adapter fence synchronization.
//! 3. Provides pure-FP32 FSR 3.1 compute upscaling + frame-gen presets
//!    (`Fsr3PascalConfig`) for 540p/600p -> 900p/1080p on GP107.

pub mod fsr3;
pub mod ring;
pub mod topology;

pub use fsr3::{Fsr3PascalConfig, Fsr3QualityPreset, Resolution};
pub use ring::{CrossAdapterRing, RingError, RingSlot, RingStats, SlotState};
pub use topology::{
    AdapterClass, AdapterInfo, AdapterTopology, AdapterVendor, IgpuCandidateScore, OffloadMode,
    TopologyPolicy,
};
