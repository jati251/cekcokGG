//! Software Velocity-Stencil Checkerboard VRS for Pascal GP107 (GTX 1050 Ti 4GB).
//!
//! Pascal GPUs lack hardware Variable Rate Shading (VRS Tier 1/2). This crate
//! emulates foveated + velocity-driven VRS using an 8-bit stencil mask pass
//! (`stencil_vrs_mask.hlsl`) combined with checkerboard pixel culling and a
//! bilateral depth-aware reconstruction pass (`bilateral_reconstruct.hlsl`).
//!
//! All shader math is strictly FP32 to avoid GP107's 1/64-rate FP16 penalty.

pub mod bilateral;
pub mod controller;
pub mod profile;
pub mod stencil;

pub use bilateral::{BilateralReconstructParams, GBufferSample, reconstruct_checkerboard_cpu};
pub use controller::{CameraMotionState, FrameVrsPlan, SoftwareVrsController, VrsGpuConstants};
pub use profile::{ShadingRateTier, VelocityVrsProfile};
pub use stencil::{ExclusionRect, StencilMaskGrid, TileVrsStats};
