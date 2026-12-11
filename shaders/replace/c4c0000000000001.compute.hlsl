// c4c0000000000001, compute: ChronoRT no-op replacement for caf96a3229145fa6 (CollisionRaytraced).
//
// Active only when `console::is_chrono_rt()` is true (LARP_CHRONO_RT=1, default ON under
// Console::Handheld). Skips GPU particle-vs-TLAS raytraced collision queries on weak RT
// hardware (MSI Claw 7 Intel Arc RTUs, RTX 2060/3050) with zero lighting impact and zero
// uninitialized outputs (particle records retain their existing positions and velocities).

[WaveSize(32)]
[numthreads(64, 1, 1)]
void main()
{
}
