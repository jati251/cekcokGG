//! A DXIL vertex, pixel, compute or mesh shader under construction: the module,
//! the `dx.op` declarations it calls, its signatures and bound resources,
//! and the metadata and container that wrap it up (SM 6.6, validator 1.6).

use super::bitcode::{Attr, Md, Module, Ty, V};
use super::container::{self, Binding, Psv, SigElement};

#[cfg(test)]
thread_local! {
    /// `(sampler, nonuniform)` of each view-heap handle made on this thread
    /// ([`Shader::heap_handle`]), for tests.
    pub(crate) static HEAP_HANDLES: std::cell::RefCell<Vec<(bool, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Where the shader reads its user data: `b0` in this space.
pub const USER_DATA_SPACE: u32 = 0;
/// Where immediate samplers are bound: `s<n>` in this space.
pub const SAMPLER_SPACE: u32 = 0;
/// Where root CBVs and SRVs are bound: `b<root parameter index>` and
/// `t<root parameter index>` in this space.
pub const ROOT_CBV_SPACE: u32 = 1;

/// The root SRV `t<SLOT_STRIDES>` in [`ROOT_CBV_SPACE`] of a shader that
/// reads buffers through descriptors it picks from the view heap at an
/// index it computes (SM 6.6 dynamic resources): a raw buffer of
/// [`SLOT_STRIDES_COUNT`] dwords the host keeps, dword `i` the bytes per
/// element of the buffer view at heap slot `i` (0: none or not a buffer).
/// The console's descriptor holds that stride and its hardware multiplies
/// the element index by it; the program's code does not say it, and the
/// used-resource list only names what tables hold. A shader that has this
/// root SRV also tells the host that the buffer views of the whole heap
/// must be ready when it runs, not only those its tables name.
pub const SLOT_STRIDES: u8 = 255;
/// Dwords of the [`SLOT_STRIDES`] buffer: heap indices are clamped to it.
pub const SLOT_STRIDES_COUNT: u32 = 1 << 21;
/// Low bits of each [`SLOT_STRIDES`] dword holding the element stride.
pub const VIEW_STRIDE_BITS: u32 = (1 << 30) - 1;
/// High bit of a [`SLOT_STRIDES`] dword: typed integer buffer view (`UINT`/`SINT`).
pub const VIEW_INTEGER: u32 = 1 << 31;
/// With [`VIEW_INTEGER`]: a signed (`SINT`) integer buffer format.
pub const VIEW_SIGNED: u32 = 1 << 30;

/// The root SRV `t<SLOT_SHIFTS>` in [`ROOT_CBV_SPACE`] of a shader that
/// reads a buffer through a descriptor from a table or the view heap: a raw
/// buffer of [`SLOT_STRIDES_COUNT`] dwords the host keeps, dword `i` the
/// bytes (0, 4, 8 or 12) by which the raw view at host view heap slot `i`
/// begins before the console's view it was made from (0 for any other
/// kind of view). D3D12 requires a raw view to begin on 16 bytes; the
/// console's untyped views (structured and raw) begin on any dword (the
/// instance culling's index lists), so the host makes each from
/// the 16 bytes at or below its start. The shader adds the dword to every
/// byte offset through such a view, except where the sum passes 2^32 (an
/// offset the console finds outside the view stays outside it), and takes
/// it from the bytes a size query reports. Root views have their own
/// dword for it ([`USER_VIEW_BIAS`]).
///
/// A slot that shows a host ray-tracing structure has [`SHIFT_STRUCTURE`]
/// there instead.
pub const SLOT_SHIFTS: u8 = 253;

/// The [`SLOT_SHIFTS`] dword of a host view heap slot that shows a host
/// ray-tracing structure (`larp_gpu::rt::show`), and of no other slot. A
/// replacement that picks a structure from the view heap by a slot it reads
/// from memory (a light record's) traces only a slot with it
/// (`shaders/replace/trace_shadow_rays.hlsli` `shows_structure`): any other
/// descriptor read as a structure is undefined, and on AMD RDNA 2 the walk
/// took its bytes as a node address, page-faulted in the descriptor range
/// and removed the device, or never ended and hung the GPU, at the world's
/// first frames. No raw read goes through such a slot, so no offset takes it.
pub const SHIFT_STRUCTURE: u32 = 0x80;

/// `t<SLOT_TABLES>` in [`ROOT_CBV_SPACE`] is a raw buffer of host view
/// slots the host binds for the stage: a view table's user-data dword is
/// the byte offset of the table's list there times 8, and the descriptor at
/// byte `b` of the table (its address as the console code computes it) is
/// the view at the heap slot in dword `b / 32` of the list. A stage that
/// reads a view table's descriptor lists the slot in
/// [`super::HostShader::root_srvs`]. Sampler tables are not read through
/// lists.
///
/// The dword of a constant view says where its constants lie, and the
/// shader reads them as raw bytes: with [`CONSTANTS_IN_HEAP`] set, at the
/// offset in its low 28 bits, in units of 16 bytes, of the raw view at
/// heap slot [`heap_view_slot`]; otherwise at byte 0 of the raw view at the
/// heap slot the dword names.
///
/// The dword of a buffer view may say the same of the view's bytes
/// ([`BYTES_IN_HEAP`]), except where the shader takes the dword as a slot
/// alone ([`super::HostShader::slot_views`]): the host then makes no view
/// of them.
pub const SLOT_TABLES: u8 = 252;

/// The bit of a constant view's dword in a table's list ([`SLOT_TABLES`])
/// that says its constants lie in title memory the card reads in place.
pub const CONSTANTS_IN_HEAP: u32 = 1 << 31;

/// The bit of a buffer view's dword in a table's list ([`SLOT_TABLES`])
/// that says its bytes lie in title memory the card reads in place, in the
/// form of [`CONSTANTS_IN_HEAP`]: the view's first byte is at the offset in
/// the dword's low 28 bits, in units of 16 bytes, of the raw view at heap
/// slot [`heap_view_slot`]. The view has no end there: a read past its
/// bytes reads what lies after them in the title's memory. At no entry of
/// [`super::HostShader::slot_views`].
pub const BYTES_IN_HEAP: u32 = CONSTANTS_IN_HEAP;

/// The most bytes the view at [`heap_view_slot`] may show: a list's dword
/// names an offset in 28 bits of 16 bytes ([`CONSTANTS_IN_HEAP`]), and the
/// translation keeps the byte offset of every raw load below 2^31 - 64.
pub const CONSTANTS_REACH: u64 = 0x7fff_0000;

/// The view-heap slot of the raw view of the title memory the card reads
/// in place (the title's graphics heap), which a table's constants are
/// read through by offset ([`CONSTANTS_IN_HEAP`]): the first slot past the
/// null slot that ends the title's slots ([`view_title_limit`]), the same
/// in every shader translated under one limit. The host makes the view
/// there once and never again.
pub fn heap_view_slot() -> u32 {
    view_title_limit() + 1
}

/// Entries of the loop report's buffer ([`loop_report_slot`]), a power of
/// two; an entry is four dwords.
pub const LOOP_REPORT_ENTRIES: u32 = 1 << 16;

/// The view-heap slot of the loop report's buffer ([`super::loop_report`]):
/// the slot after [`heap_view_slot`], the same in every shader translated
/// under one limit. The host shows the buffer there, writable; where it
/// does not, the slot is null and the stores do nothing.
pub fn loop_report_slot() -> u32 {
    heap_view_slot() + 1
}

/// What the loop at console offset `offset` of program `hash` stores when a
/// lane of it is stopped by the iteration limit: the entry it stores to,
/// and the entry's dwords (the hash's halves, the offset, and the three
/// exclusive-ored with a mark, by which [`loop_report_read`] tells an entry
/// two programs wrote at once from a whole one).
pub fn loop_report_entry(hash: u64, offset: u32) -> (u32, [u32; 4]) {
    let (hi, lo) = ((hash >> 32) as u32, hash as u32);
    let entry = (lo ^ offset.wrapping_mul(0x9e37_79b1)) & (LOOP_REPORT_ENTRIES - 1);
    (entry, [hi, lo, offset, hi ^ lo ^ offset ^ LOOP_REPORT_MARK])
}

const LOOP_REPORT_MARK: u32 = 0x4c4f_4f50;

/// The program and loop offset of a loop report entry, if it is whole
/// ([`loop_report_entry`]).
pub fn loop_report_read(d: [u32; 4]) -> Option<(u64, u32)> {
    (d[3] == d[0] ^ d[1] ^ d[2] ^ LOOP_REPORT_MARK).then(|| (u64::from(d[0]) << 32 | u64::from(d[1]), d[2]))
}

/// Buckets of the mesh count report's buffer ([`mesh_report_slot`]): a
/// group adds to bucket `group id & 63`, which keeps the atomics apart.
pub const MESH_REPORT_BUCKETS: u32 = 64;
/// Dwords of one bucket of the mesh count report: the cells of
/// [`mesh_report_cell`], the rest unused.
pub const MESH_REPORT_DWORDS: u32 = 16;

/// The cells of a bucket of the mesh count report (`LARP_MESH_EXACT=report`
/// or `verify`, [`super::mesh_exact`]): dword offsets in the bucket, each a
/// running sum (u32, wrapping) the host reads and differences.
pub mod mesh_report_cell {
    /// Groups of programs with a count plan, thread 0 of each.
    pub const GROUPS: u32 = 0;
    /// The program's own vertex count (clamped to the declared maximum).
    pub const VERTICES: u32 = 1;
    /// The declared maximum vertex count (what the host is told today).
    pub const VERTICES_DECLARED: u32 = 2;
    /// The program's own primitive count (clamped).
    pub const PRIMITIVES: u32 = 3;
    /// The declared maximum primitive count.
    pub const PRIMITIVES_DECLARED: u32 = 4;
    /// Verify: a count above the declared maximum before the clamp.
    pub const OVER_MAX: u32 = 5;
    /// Verify: a host wave whose lanes hold different counts.
    pub const UNEQUAL: u32 = 6;
    /// Verify: a lane at or past the primitive count exported a primitive that is not culled.
    pub const CUT_PRIMITIVES: u32 = 7;
    /// Verify: a lane at or past the vertex count exported a position.
    pub const CUT_VERTICES: u32 = 8;
    /// Verify: a primitive that is not culled names a vertex at or past the vertex count.
    pub const CUT_INDICES: u32 = 9;
    /// Groups of mesh programs without a count plan (the fallback class).
    pub const FALLBACK_GROUPS: u32 = 10;
    /// Cells in use.
    pub const USED: u32 = 11;
}

/// The view-heap slot of the mesh count report's buffer: two past
/// [`heap_view_slot`] (the slot after the loop report's), the same in every
/// shader translated under one limit. The host shows the buffer there,
/// writable; where it does not, the slot is null and the adds do nothing.
pub fn mesh_report_slot() -> u32 {
    heap_view_slot() + 2
}

/// Title memory by address (`resource::MEMORY`): console code reads and
/// writes through raw 40-bit addresses it takes from root constants,
/// descriptors and other memory (the ray-tracing structure builder and the
/// programs that walk its structures). The host keeps copies of the title
/// memory shaders use; a shader with such an access finds the copy by the
/// address:
///
/// - the root SRV `t<SLOT_MEMORY>` in [`ROOT_CBV_SPACE`] is a directory of
///   [`MEMORY_PAGES`] entries of two dwords, one per 64 KiB of title
///   address space: the number of the host copy holding that page (0: none
///   yet) and the page's byte offset in that copy;
/// - copy `n` is the raw buffer view at view-heap slot `base + n`, `base`
///   the user-data dword of kind [`USER_MEMORY_BASE`]; slot `base` itself
///   reads zeros and drops writes;
/// - the root UAV `u<SLOT_FAULTS>` takes the page numbers of accesses that
///   found no copy ([`MEMORY_FAULTS`] dwords, dword 0 a sink), which the
///   host reads afterwards to make those copies for the frames to come.
pub const SLOT_MEMORY: u8 = 254;
/// See [`SLOT_MEMORY`].
pub const SLOT_FAULTS: u8 = 253;
/// Entries of the [`SLOT_MEMORY`] directory: title addresses below 128 GiB.
pub const MEMORY_PAGES: u32 = 1 << 21;
/// Dwords of the [`SLOT_FAULTS`] buffer.
pub const MEMORY_FAULTS: u32 = 4096;
/// `RootType::Other` code of a user-data dword the host computes: the view
/// heap slot of the memory copies' views ([`SLOT_MEMORY`]).
pub const USER_MEMORY_BASE: u32 = 0x100;
/// `RootType::Other` code of a user-data dword the host computes: the low
/// 32 bits of the title address of the buffer view at dword `dword` of the
/// descriptor table of root parameter `slot`; [`USER_VIEW_ADDRESS`] + 1:
/// its bits from 32 up. (Console code reads the address out of a buffer
/// descriptor and uses it as a pointer.)
pub const USER_VIEW_ADDRESS: u32 = 0x101;
/// `RootType::Other` code of a user-data dword the host computes: the
/// bytes (0 to 15) by which the raw view the host binds for the root view
/// of root parameter `slot` begins before the title's address. A raw view
/// begins on 16 bytes of its host buffer; the console's root views begin
/// anywhere (the structure builder's counters sit at addresses ending in
/// 4 and c). The shader adds the dword to every byte offset through that
/// view. Asked for every root UAV, and for the root SRVs of programs with
/// a spilled user-data table.
pub const USER_VIEW_BIAS: u32 = 0x103;
/// `RootType::Other` code of a user-data dword the host sets: the number of
/// the first thread group in x. The console dispatches any number of groups
/// in one dimension; the host at most 65,535, so a larger dispatch runs in
/// parts, each with the groups before it here. Asked for by compute programs
/// that are told the x number alone (the one-dimensional ones).
pub const USER_GROUP_BASE: u32 = 0x104;
/// `RootType::Other` code of a user-data dword the host sets: the pixels of
/// a 2 x 2 quad the draw enables (the title's quad sample mask), bit
/// `(x & 1) | (y & 1) << 1` for the pixel at window position (x, y). Asked
/// for by the quad mask variant of a pixel program
/// (`super::translate_quad_masked`) and by the pixel stage a pipeline
/// without one gets in its variant (`super::quad_mask_ps`).
/// (`sites::USER_RTAS` takes 0x105 to 0x108.)
pub const USER_QUAD_MASK: u32 = 0x109;
/// `RootType::Other` code of a user-data dword the host sets to 0. On NVIDIA,
/// every other user-data read of a graphics stage adds it to its row
/// (`lower.rs` `user_at`, `user_zero_wanted`), so the
/// row is one the driver cannot know when it compiles the program: NVIDIA
/// drivers (seen on generations 20 to 50, drivers 566 to 621) return stale
/// values for some reads of root constants at a row the code names, in pixel
/// programs of mesh-shader pipelines (objects drawn black or flashing). The
/// same rows read at an unknown row are always right. Ported from LarpCity #2811.
pub const USER_ZERO: u32 = 0x10a;

/// `ShaderFlags` bits (metadata) and their `SFI0` feature bits.
pub(crate) mod flags {
    pub const RAW_BUFFERS: u64 = 1 << 4;
    pub const DOUBLES: u64 = 1 << 2;
    /// ForceEarlyDepthStencil (no `SFI0` bit).
    pub const EARLY_DEPTH: u64 = 1 << 3;
    pub const STENCIL_REF: u64 = 1 << 11;
    pub const TYPED_UAV_LOADS: u64 = 1 << 13;
    pub const WAVE_OPS: u64 = 1 << 19;
    pub const BARYCENTRICS: u64 = 1 << 22;
    pub const INT64: u64 = 1 << 20;
    pub const ATOMIC_TYPED64: u64 = 1 << 27;
    pub const ATOMIC_HEAP64: u64 = 1 << 32;
    /// Inline ray queries (`crate::emit::sites`).
    pub const RAYTRACING_TIER_1_1: u64 = 1 << 25;
    /// Rasterizer-ordered views (`Shader::ordered_views`).
    pub const ROVS: u64 = 1 << 18;
    pub const RESOURCE_HEAP: u64 = 1 << 30;
    pub const SAMPLER_HEAP: u64 = 1 << 31;
}

pub(crate) struct Types {
    pub void: Ty,
    pub i1: Ty,
    pub i32: Ty,
    pub f32: Ty,
    pub handle: Ty,
    pub props: Ty,
    pub bind: Ty,
    pub cbuf_ret: Ty,
    pub res_ret: Ty,
}

/// What a mesh shader declares beyond its thread-group size.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mesh {
    pub max_vertices: u32,
    pub max_primitives: u32,
    /// 1 lines, 2 triangles.
    pub topology: u8,
}

/// What a geometry shader declares: triangles in, triangle strips out on
/// stream 0, one instance.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Geometry {
    pub max_vertices: u32,
}

/// The null slot every host view heap keeps at its end (0: no limit). Shaders translated while
/// it is set read that slot for any view index at or past it. A read past a heap's end is
/// undefined: a host that caps its heap (NVIDIA at 1 000 000 views; a retail game's heap is
/// larger) hung its GPU (GPU-based validation: "descriptor heap index out of bounds"), and AMD
/// RDNA3 took a page fault and removed the device.
static VIEW_LIMIT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// See [`VIEW_LIMIT`]: `null_slot` is the last slot of the host's view heap, kept null.
pub fn set_view_heap_limit(null_slot: u32) {
    VIEW_LIMIT.store(null_slot, std::sync::atomic::Ordering::Relaxed);
}

/// See [`VIEW_LIMIT`]: the null slot shaders translated now clamp view indices to (0: none).
pub fn view_heap_limit() -> u32 {
    VIEW_LIMIT.load(std::sync::atomic::Ordering::Relaxed)
}

/// The end of the title's slots in the host's view heap, itself a null
/// slot (0: none). The host's own regions lie past it,
/// so an index a program computes into the heap (root type `ResourceHeap`)
/// is clamped to it; indices read from a table's list are not.
static TITLE_LIMIT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// See [`TITLE_LIMIT`].
pub fn set_view_title_limit(null_slot: u32) {
    TITLE_LIMIT.store(null_slot, std::sync::atomic::Ordering::Relaxed);
}

/// See [`TITLE_LIMIT`].
pub fn view_title_limit() -> u32 {
    TITLE_LIMIT.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) struct Shader {
    pub m: Module,
    pub t: Types,
    pub pixel: bool,
    pub inputs: Vec<SigElement>,
    pub outputs: Vec<SigElement>,
    /// A mesh shader's per-primitive outputs.
    pub prims: Vec<SigElement>,
    /// A mesh shader (`threads` is its thread-group size).
    pub mesh: Option<Mesh>,
    /// A geometry shader (the rectangle stage, `rect.rs`); `pixel` is false.
    pub geometry: Option<Geometry>,
    /// Dwords of user data the shader reads (0: no user-data buffer).
    pub user_data: u32,
    /// Immediate samplers, bound as `s0..` in [`SAMPLER_SPACE`].
    pub samplers: u32,
    /// Bit n: immediate sampler n is a comparison sampler.
    pub cmp_samplers: u64,
    /// Root CBVs read, by root parameter index, with their handles.
    pub root_cbvs: Vec<(u8, V)>,
    /// Root SRVs (raw buffers) read, likewise.
    pub root_srvs: Vec<(u8, V)>,
    /// Root UAVs (raw buffers) read or written, likewise.
    pub root_uavs: Vec<(u8, V)>,
    pub flags: u64,
    /// Every UAV heap handle is rasterizer ordered (`by_hash::ORDERED_VIEWS`).
    pub ordered_views: bool,
    /// A compute shader with this thread-group size.
    pub threads: Option<[u32; 3]>,
    /// The wave size a compute shader requires (`WaveSize`).
    pub wave_size: Option<u32>,
    /// Thread-group shared memory, in dwords.
    pub lds_dwords: u32,
    /// Additional thread-group shared memory allocated for translator-internal
    /// arrays (e.g. mesh culling position/primitive caches), in dwords.
    pub extra_lds_dwords: u32,
    lds: Option<V>,
    main: V,
    pub entry: usize,
}

impl Shader {
    /// Whether a compute shader's thread group is declared as one row (see
    /// [`Shader::host_threads`]).
    pub fn flat_group(&self) -> bool {
        match (self.threads, self.wave_size, self.mesh) {
            (Some(t), Some(wave), None) => {
                wave != 0 && t[0] % wave != 0 && t.iter().product::<u32>() % wave == 0
            }
            _ => false,
        }
    }

    /// The thread group the DXIL declares: the console's, except that a
    /// compute shader requiring a wave size its group's width is not a
    /// multiple of (8x4 threads in waves of 32) declares the same threads
    /// in one row, and takes each thread's place in the console's group
    /// from its flat index.
    ///
    /// Such a shader takes a host wave to hold a wave-aligned run of the
    /// group's flat thread indices (`Lower::thread_id`). D3D12 drivers form
    /// waves that way. Vulkan promises full subgroups only to a compute
    /// shader whose group width is a multiple of the subgroup size, and
    /// vkd3d-proton asks for them only then (`state.c`: `cs_workgroup_size[0]
    /// % subgroup_size_alignment`); otherwise the lanes of a wave are the
    /// driver's choice, two threads can take the same place in the group,
    /// and the title's ray-tracing programs, which keep a stack per thread
    /// in shared memory, never finish (seen
    /// under Proton on an NVIDIA GPU: the submission stood on
    /// the card until the title's watchdog ended the run).
    pub fn host_threads(&self) -> Option<[u32; 3]> {
        let t = self.threads?;
        Some(if self.flat_group() { [t.iter().product(), 1, 1] } else { t })
    }

    pub fn new(pixel: bool) -> Self {
        let mut m = Module::default();
        let void = m.void();
        let i1 = m.int(1);
        let i8 = m.int(8);
        let i32 = m.int(32);
        let f32 = m.float();
        let i8p = m.ptr(i8);
        let handle = m.named_struct("dx.types.Handle", vec![i8p]);
        let props = m.named_struct("dx.types.ResourceProperties", vec![i32, i32]);
        let bind = m.named_struct("dx.types.ResBind", vec![i32, i32, i32, i8]);
        let cbuf_ret = m.named_struct("dx.types.CBufRet.i32", vec![i32, i32, i32, i32]);
        let res_ret = m.named_struct("dx.types.ResRet.f32", vec![f32, f32, f32, f32, i32]);
        let main_ty = m.func_ty(void, vec![]);
        m.ptr(main_ty);
        let main = m.function("main", main_ty, None, true);
        let entry = m.new_block();
        Shader {
            m,
            t: Types {
                void,
                i1,
                i32,
                f32,
                handle,
                props,
                bind,
                cbuf_ret,
                res_ret,
            },
            pixel,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh: None,
            geometry: None,
            user_data: 0,
            samplers: 0,
            cmp_samplers: 0,
            root_cbvs: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            flags: 0,
            ordered_views: false,
            threads: None,
            wave_size: None,
            lds_dwords: 0,
            extra_lds_dwords: 0,
            lds: None,
            main,
            entry,
        }
    }

    /// A compute shader written for waves of 64 lanes, rewritten for host waves of 32 whose
    /// threads each carry console lanes `n` and `n + 32` ([`super::bitcode`]'s lane pairs): it
    /// then requires waves of 32 and declares half the console's threads, in one row (a
    /// width that is a multiple of the wave size, so the host fills its waves). A group of
    /// several console waves gets one dword of group memory, from which its host waves take
    /// their console wave's number behind a group barrier of `mode` in the entry block.
    pub fn pair_lanes(&mut self, mode: u32) -> Result<(), &'static str> {
        let threads = self.threads.map(|t| t.iter().product::<u32>());
        let group = match (threads, self.wave_size, self.mesh) {
            (Some(g), Some(64), None) if g % 64 == 0 && self.lds_dwords == 0 && self.lds.is_none() => g,
            _ => return Err("lane pairs: not a compute program of whole 64-lane waves without group memory"),
        };
        let counter = if group > 64 {
            self.lds_dwords = 1;
            Some((self.lds(), 0, mode))
        } else {
            None
        };
        self.m.pair_lanes(counter)?;
        self.threads = Some([group / 2, 1, 1]);
        self.wave_size = Some(32);
        self.flags |= flags::WAVE_OPS;
        Ok(())
    }

    /// The thread-group shared memory: `[lds_dwords x i32]` in address
    /// space 3.
    pub fn lds(&mut self) -> V {
        if let Some(g) = self.lds {
            return g;
        }
        let arr = self.m.array(self.lds_dwords, self.t.i32);
        let g = self.m.global("lds", arr, 3);
        self.lds = Some(g);
        g
    }

    /// Allocates an additional thread-group shared array `[count x ty]` in address
    /// space 3 for 4-byte elements (`i32` / `f32`), accounting for its size in
    /// `PSV0` mesh shared-memory bytes.
    pub fn alloc_extra_lds(&mut self, name: &str, count: u32, ty: Ty) -> V {
        let arr = self.m.array(count, ty);
        self.extra_lds_dwords += count;
        self.m.global(name, arr, 3)
    }

    /// Declares `SV_CullPrimitive` as a per-primitive mesh output if it fits within
    /// D3D12's 32 KiB mesh output budget (`MESH_OUTPUT_LIMIT`), returning its
    /// primitive-signature element ID.
    pub fn add_cull_primitive(&mut self) -> Option<u32> {
        let mesh = self.mesh?;
        if let Some(id) = self.prims.iter().position(|e| e.kind == 30) {
            return Some(id as u32);
        }
        let next_bytes = container::mesh_output_bytes(
            &self.outputs,
            &self.prims,
            mesh.max_vertices,
            mesh.max_primitives,
        ) + 4 * u64::from(mesh.max_primitives).next_multiple_of(32);
        if next_bytes > container::MESH_OUTPUT_LIMIT {
            return None;
        }
        let id = self.prims.len() as u32;
        self.prims.push(SigElement {
            name: "SV_CullPrimitive".into(),
            index: 0,
            kind: 30,
            comp: 1,
            interp: 1,
            row: None,
            col: 0,
            cols: 1,
            usage: 1,
            half: false,
        });
        Some(id)
    }

    /// Emits `dx.op.storePrimitiveOutput.i32` for `SV_CullPrimitive` (`culled_i32` is 0 or 1).
    pub fn store_cull_primitive(&mut self, block: usize, sig_id: u32, prim_index: V, culled_i32: V) {
        let sig = self.m.i32(sig_id);
        let row = self.m.i32(0);
        let col = self.m.i8(0);
        let void = self.t.void;
        self.op(
            block,
            "storePrimitiveOutput.i32",
            Attr::NoUnwind,
            void,
            172,
            &[sig, row, col, culled_i32, prim_index],
        );
    }

    /// Calls `dx.op.<name>` (class and overload) with `opcode` and `args`.
    pub fn op(
        &mut self,
        block: usize,
        name: &str,
        attr: Attr,
        ret: Ty,
        opcode: u32,
        args: &[V],
    ) -> V {
        // A buffer offset or element index stays below 2 GiB of bytes.
        // Offsets the title computes from data wrap to near 2^32 (a record
        // before the first, `(x - 1) * stride`); the console reads zeros
        // there and so does a host that bounds the access, but NVIDIA's
        // card under vkd3d-proton adds such an offset to the buffer's
        // address without bounding it: an MMU fault on memory that is no
        // buffer's, a submission that never ends, and the title's watchdog
        // (its breadcrumbs named a different program every run; the base
        // project's pull requests 526 and 542 measured the same on an RTX
        // 5090). Clamped, the access is still past every host buffer, which
        // is bounded as before.
        let mut bounded_stack = [V::Const(0); 16];
        let bounded_heap: Vec<V>;
        let args = match opcode {
            // rawBufferLoad, rawBufferStore: bytes. bufferLoad, bufferStore:
            // elements of at most 16 bytes. atomicCompareExchange, atomicBinOp:
            // the first coordinate.
            139 | 140 | 68 | 69 | 79 | 78 => {
                let at = if opcode == 78 { 2 } else { 1 };
                let most = if matches!(opcode, 68 | 69) { 0x07ff_ffff } else { 0x7fff_ffc0 };
                let i32t = self.t.i32;
                if args.len() > at && self.m.type_of(args[at]) == i32t {
                    let last = self.m.i32(most);
                    let v = self.op(block, "binary.i32", Attr::ReadNone, i32t, 40, &[args[at], last]);
                    if args.len() <= bounded_stack.len() {
                        bounded_stack[..args.len()].copy_from_slice(args);
                        bounded_stack[at] = v;
                        &bounded_stack[..args.len()]
                    } else {
                        let mut all = args.to_vec();
                        all[at] = v;
                        bounded_heap = all;
                        &bounded_heap[..]
                    }
                } else {
                    args
                }
            }
            _ => args,
        };
        let f = if let Some(f) = self.m.existing_dx_op(name, ret, self.t.i32, args) {
            f
        } else {
            let mut params = Vec::with_capacity(1 + args.len());
            params.push(self.t.i32);
            params.extend(args.iter().map(|&a| self.m.type_of(a)));
            let fty = self.m.func_ty(ret, params);
            self.m.ptr(fty);
            self.m
                .function(&format!("dx.op.{name}"), fty, Some(attr), false)
        };
        let mut all = Vec::with_capacity(1 + args.len());
        all.push(self.m.i32(opcode));
        all.extend_from_slice(args);
        self.m.call(block, f, all)
    }

    /// The handle of the user-data constant buffer, made in the entry block.
    pub fn user_data_handle(&mut self) -> V {
        let bind = [
            self.m.i32(0),
            self.m.i32(0),
            self.m.i32(USER_DATA_SPACE),
            self.m.i8(2), // CBV
        ];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let block = self.entry;
        let (i, f) = (self.m.i32(0), self.m.bool(false));
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, i, f],
        );
        // The size is known in `finish`, which fixes this placeholder.
        self.annotate(block, h, 13, u32::MAX)
    }

    /// The handle of the root CBV of root parameter `slot`, made in the
    /// entry block.
    pub fn root_cbv_handle(&mut self, slot: u8) -> V {
        if let Some(&(_, h)) = self.root_cbvs.iter().find(|r| r.0 == slot) {
            return h;
        }
        let r = self.m.i32(u32::from(slot));
        let bind = [r, r, self.m.i32(ROOT_CBV_SPACE), self.m.i8(2)];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let f = self.m.bool(false);
        let block = self.entry;
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, r, f],
        );
        let h = self.annotate(block, h, 13, 65536);
        self.root_cbvs.push((slot, h));
        h
    }

    /// The handle of the root SRV (a raw buffer) of root parameter `slot`.
    pub fn root_srv_handle(&mut self, slot: u8) -> V {
        if let Some(&(_, h)) = self.root_srvs.iter().find(|r| r.0 == slot) {
            return h;
        }
        let r = self.m.i32(u32::from(slot));
        let bind = [r, r, self.m.i32(ROOT_CBV_SPACE), self.m.i8(0)];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let f = self.m.bool(false);
        let block = self.entry;
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, r, f],
        );
        let h = self.annotate(block, h, 11, 0);
        self.flags |= flags::RAW_BUFFERS;
        self.root_srvs.push((slot, h));
        h
    }

    /// The handle of the host ray-tracing structure `t<slot>` in [`ROOT_CBV_SPACE`]
    /// (`crate::emit::sites::SLOT_RTAS`), made in the entry block.
    pub fn rtas_handle(&mut self, slot: u8) -> V {
        if let Some(&(_, h)) = self.root_srvs.iter().find(|r| r.0 == slot) {
            return h;
        }
        let r = self.m.i32(u32::from(slot));
        let bind = [r, r, self.m.i32(ROOT_CBV_SPACE), self.m.i8(0)];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let f = self.m.bool(false);
        let block = self.entry;
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, r, f],
        );
        // (shape 16: a ray-tracing structure)
        let h = self.annotate(block, h, 16, 0);
        self.flags |= flags::RAW_BUFFERS | flags::RAYTRACING_TIER_1_1;
        self.root_srvs.push((slot, h));
        h
    }

    /// The handle of the root UAV (a raw buffer) of root parameter `slot`:
    /// `u<slot>` in [`ROOT_CBV_SPACE`].
    pub fn root_uav_handle(&mut self, slot: u8) -> V {
        if let Some(&(_, h)) = self.root_uavs.iter().find(|r| r.0 == slot) {
            return h;
        }
        let r = self.m.i32(u32::from(slot));
        let bind = [r, r, self.m.i32(ROOT_CBV_SPACE), self.m.i8(1)];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let f = self.m.bool(false);
        let block = self.entry;
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, r, f],
        );
        let h = self.annotate(block, h, 11 | 0x1000, 0);
        self.flags |= flags::RAW_BUFFERS;
        self.root_uavs.push((slot, h));
        h
    }

    /// The handle of immediate sampler `n` (a comparison sampler when its
    /// bit in `cmp_samplers` is set).
    pub fn sampler_handle(&mut self, block: usize, n: u32) -> V {
        let bind = [
            self.m.i32(n),
            self.m.i32(n),
            self.m.i32(SAMPLER_SPACE),
            self.m.i8(3), // sampler
        ];
        let bind = self.m.aggregate(self.t.bind, &bind);
        let (i, f) = (self.m.i32(n), self.m.bool(false));
        let h = self.op(
            block,
            "createHandleFromBinding",
            Attr::ReadNone,
            self.t.handle,
            217,
            &[bind, i, f],
        );
        let cmp = if self.cmp_samplers >> n & 1 != 0 {
            0x8000
        } else {
            0
        };
        self.annotate(block, h, 14 | cmp, 0)
    }

    pub fn annotate(&mut self, block: usize, h: V, props0: u32, props1: u32) -> V {
        let p = [self.m.i32(props0), self.m.i32(props1)];
        let p = self.m.aggregate(self.t.props, &p);
        self.op(
            block,
            "annotateHandle",
            Attr::ReadNone,
            self.t.handle,
            216,
            &[h, p],
        )
    }

    /// A descriptor heap handle, annotated with `props`; `nonuniform` when
    /// the index may differ between lanes (`NonUniformResourceIndex`).
    pub fn heap_handle(
        &mut self,
        block: usize,
        index: V,
        sampler: bool,
        nonuniform: bool,
        props: (u32, u32),
    ) -> V {
        // a view index past the host heap (`set_view_heap_limit`) reads its null slot instead
        let limit = VIEW_LIMIT.load(std::sync::atomic::Ordering::Relaxed);
        // (as `dx.op.binary` UMin: a compare and select emitted here made the bitcode invalid)
        let index = if !sampler && limit != 0 {
            let null = self.m.i32(limit);
            let i32t = self.t.i32;
            self.op(block, "binary.i32", Attr::ReadNone, i32t, 40, &[index, null])
        } else if sampler {
            // A sampler heap has at most 2,048 samplers on any host: an
            // index past that (a number read from memory the host has not
            // got yet) stays inside the largest heap there is.
            // shortcut: not the bound heap's own count, which a title
            // heap smaller than 2,048 would need.
            let last = self.m.i32(2047);
            let i32t = self.t.i32;
            self.op(block, "binary.i32", Attr::ReadNone, i32t, 40, &[index, last])
        } else {
            index
        };
        self.flags |= if sampler {
            flags::SAMPLER_HEAP
        } else {
            flags::RESOURCE_HEAP
        };
        #[cfg(test)]
        HEAP_HANDLES.with(|h| h.borrow_mut().push((sampler, nonuniform)));
        let (s, n) = (self.m.bool(sampler), self.m.bool(nonuniform));
        let h = self.op(
            block,
            "createHandleFromHeap",
            Attr::ReadNone,
            self.t.handle,
            218,
            &[index, s, n],
        );
        // a UAV (bit 12) of a program of ordered views: rasterizer ordered (bit 13)
        let props0 = if self.ordered_views && props.0 & 0x1000 != 0 {
            self.flags |= flags::ROVS;
            props.0 | 0x2000
        } else {
            props.0
        };
        self.annotate(block, h, props0, props.1)
    }

    /// Stores, in `block`, the loop report's entry of the loop at console
    /// offset `offset` of program `hash` ([`loop_report_entry`]) through the
    /// view at [`loop_report_slot`]. Every lane that gets here stores the
    /// same dwords.
    pub fn report_loop(&mut self, block: usize, hash: u64, offset: u32) {
        let (entry, d) = loop_report_entry(hash, offset);
        let slot = self.m.i32(loop_report_slot());
        let (s, n) = (self.m.bool(false), self.m.bool(false));
        let h = self.op(block, "createHandleFromHeap", Attr::ReadNone, self.t.handle, 218, &[slot, s, n]);
        // (a raw buffer, writable)
        let h = self.annotate(block, h, 11 | 0x1000, 0);
        self.flags |= flags::RESOURCE_HEAP | flags::RAW_BUFFERS;
        let at = self.m.i32(entry * 16);
        let undef = self.m.undef(self.t.i32);
        let [d0, d1, d2, d3] = d.map(|x| self.m.i32(x));
        let (all, align) = (self.m.i8(15), self.m.i32(4));
        let void = self.t.void;
        self.op(block, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[h, at, undef, d0, d1, d2, d3, all, align]);
    }

    /// The mesh count report's buffer ([`mesh_report_slot`]) as a writable
    /// raw buffer, made in `block`.
    pub fn mesh_report_handle(&mut self, block: usize) -> V {
        let slot = self.m.i32(mesh_report_slot());
        let (s, n) = (self.m.bool(false), self.m.bool(false));
        let h = self.op(block, "createHandleFromHeap", Attr::ReadNone, self.t.handle, 218, &[slot, s, n]);
        // (a raw buffer, writable)
        let h = self.annotate(block, h, 11 | 0x1000, 0);
        self.flags |= flags::RESOURCE_HEAP | flags::RAW_BUFFERS;
        h
    }

    /// Kills the pixel in `block` when its bit of `mask` (a [`USER_QUAD_MASK`]
    /// dword) is clear: bit `(x & 1) | (y & 1) << 1` of its window position,
    /// read from input element `position` (`SV_Position`, the pixel's
    /// centre). A killed pixel goes on as a helper of its quad: it writes no
    /// target, no depth or stencil and stores nothing.
    pub fn kill_by_quad_mask(&mut self, block: usize, position: usize, mask: V) {
        use super::bitcode::{Bin, Cast, pred};
        self.inputs[position].usage |= 0b11;
        let one = self.m.i32(1);
        let parity = |s: &mut Self, col: u8| {
            let args = [s.m.i32(position as u32), s.m.i32(0), s.m.i8(col), s.m.undef(s.t.i32)];
            let f = s.op(block, "loadInput.f32", Attr::ReadNone, s.t.f32, 4, &args);
            let i = s.m.cast(block, Cast::FpToUi, f, s.t.i32);
            s.m.bin(block, Bin::And, i, one)
        };
        let x = parity(self, 0);
        let y = parity(self, 1);
        let y = self.m.bin(block, Bin::Shl, y, one);
        let bit = self.m.bin(block, Bin::Or, x, y);
        let shifted = self.m.bin(block, Bin::LShr, mask, bit);
        let keep = self.m.bin(block, Bin::And, shifted, one);
        let zero = self.m.i32(0);
        let kill = self.m.cmp(block, pred::EQ, keep, zero);
        self.op(block, "discard", Attr::NoUnwind, self.t.void, 82, &[kill]);
    }

    /// The finished container.
    pub fn finish(mut self) -> Vec<u8> {
        let ud_size = (self.user_data * 4).next_multiple_of(16);
        self.fix_user_data_size(ud_size);
        // The clean-up, before anything is declared about the code: a
        // feature whose last use it removed must not be declared (the
        // validator compares the flags with what the code uses).
        let fast_fp = super::shader_opt() & super::FAST_FP != 0;
        self.m.set_fast_fp(fast_fp);
        let strict_outputs: Vec<u32> = self
            .outputs
            .iter()
            .enumerate()
            .filter(|(_, el)| matches!(el.kind, 3 | 4 | 5 | 17 | 18 | 19))
            .map(|(id, _)| id as u32)
            .collect();
        self.m.set_strict_outputs(strict_outputs);
        self.m.set_allow_fmad_contract(fast_fp);
        let passes = super::shader_opt() & super::bitcode::opt::MODULE;
        if passes != 0 {
            self.m.optimise(passes);
            let used = self.m.usage();
            for (flag, used) in [
                (flags::ROVS, used.rovs),
                (flags::WAVE_OPS, used.wave_ops),
                (flags::INT64, used.int64),
                (flags::TYPED_UAV_LOADS, used.typed_uav_loads),
                (flags::RESOURCE_HEAP, used.heap_views),
                (flags::SAMPLER_HEAP, used.heap_samplers),
                (flags::ATOMIC_TYPED64 | flags::ATOMIC_HEAP64, used.atomic64),
            ] {
                if !used {
                    self.flags &= !flag;
                }
            }
            if used.wave_ops {
                self.flags |= flags::WAVE_OPS;
            }
        }
        let mut resources = None;
        let mut bindings = Vec::new();
        let i32c = |s: &mut Self, v: u32| {
            let c = s.m.i32(v);
            s.m.md_value(c)
        };
        if self.user_data > 0
            || self.samplers > 0
            || !self.root_cbvs.is_empty()
            || !self.root_srvs.is_empty()
            || !self.root_uavs.is_empty()
        {
            let empty = self.m.md_str("");
            let mut cbvs = None;
            let mut cbv_list = Vec::new();
            if self.user_data > 0 {
                let arr = self.m.array(self.user_data.next_multiple_of(4), self.t.i32);
                let ty = self.m.named_struct("UserData", vec![arr]);
                let p = self.m.ptr(ty);
                let u = self.m.undef(p);
                let ops = vec![
                    Some(i32c(&mut self, 0)),
                    Some(self.m.md_value(u)),
                    Some(empty),
                    Some(i32c(&mut self, USER_DATA_SPACE)),
                    Some(i32c(&mut self, 0)),
                    Some(i32c(&mut self, 1)),
                    Some(i32c(&mut self, ud_size)),
                    None,
                ];
                cbv_list.push(Some(self.m.md_node(ops)));
                bindings.push(Binding {
                    kind: 2,
                    space: USER_DATA_SPACE,
                    register: 0,
                    dxil_kind: 13,
                });
            }
            let blob = self.m.array(16384, self.t.i32);
            let ty = self.m.named_struct("RootCbv", vec![blob]);
            let p = self.m.ptr(ty);
            let u = self.m.undef(p);
            for (slot, _) in self.root_cbvs.clone() {
                let ops = vec![
                    Some(i32c(&mut self, cbv_list.len() as u32)),
                    Some(self.m.md_value(u)),
                    Some(empty),
                    Some(i32c(&mut self, ROOT_CBV_SPACE)),
                    Some(i32c(&mut self, u32::from(slot))),
                    Some(i32c(&mut self, 1)),
                    Some(i32c(&mut self, 65536)),
                    None,
                ];
                cbv_list.push(Some(self.m.md_node(ops)));
                bindings.push(Binding {
                    kind: 2,
                    space: ROOT_CBV_SPACE,
                    register: u32::from(slot),
                    dxil_kind: 13,
                });
            }
            if !cbv_list.is_empty() {
                cbvs = Some(self.m.md_node(cbv_list));
            }
            let mut srvs = None;
            if !self.root_srvs.is_empty() {
                let ty = self
                    .m
                    .named_struct("struct.ByteAddressBuffer", vec![self.t.i32]);
                let p = self.m.ptr(ty);
                let u = self.m.undef(p);
                let mut list = Vec::new();
                for (n, (slot, _)) in self.root_srvs.clone().into_iter().enumerate() {
                    // A host ray-tracing structure (`crate::emit::sites`): shape 16, its element
                    // type (tag 0) i32 (4), as the HLSL compiler declares one.
                    let rtas = super::sites::is_rtas_slot(slot);
                    let (u, shape, extra) = if rtas {
                        let ty = self.m.named_struct("struct.RaytracingAccelerationStructure", vec![self.t.i32]);
                        let p = self.m.ptr(ty);
                        let extra = vec![Some(i32c(&mut self, 0)), Some(i32c(&mut self, 4))];
                        (self.m.undef(p), 16, Some(self.m.md_node(extra)))
                    } else {
                        (u, 11, None)
                    };
                    let ops = vec![
                        Some(i32c(&mut self, n as u32)),
                        Some(self.m.md_value(u)),
                        Some(empty),
                        Some(i32c(&mut self, ROOT_CBV_SPACE)),
                        Some(i32c(&mut self, u32::from(slot))),
                        Some(i32c(&mut self, 1)),
                        Some(i32c(&mut self, shape)),
                        Some(i32c(&mut self, 0)),
                        extra,
                    ];
                    list.push(Some(self.m.md_node(ops)));
                    bindings.push(Binding {
                        kind: 4,
                        space: ROOT_CBV_SPACE,
                        register: u32::from(slot),
                        dxil_kind: shape,
                    });
                }
                srvs = Some(self.m.md_node(list));
            }
            let mut uavs = None;
            if !self.root_uavs.is_empty() {
                let ty = self
                    .m
                    .named_struct("struct.RWByteAddressBuffer", vec![self.t.i32]);
                let p = self.m.ptr(ty);
                let u = self.m.undef(p);
                let no = self.m.bool(false);
                let no = self.m.md_value(no);
                let mut list = Vec::new();
                for (n, (slot, _)) in self.root_uavs.clone().into_iter().enumerate() {
                    // Id, variable, name, space, lower bound, range size,
                    // shape (11: raw buffer), globally coherent, counter,
                    // rasterizer ordered, no extra properties.
                    let ops = vec![
                        Some(i32c(&mut self, n as u32)),
                        Some(self.m.md_value(u)),
                        Some(empty),
                        Some(i32c(&mut self, ROOT_CBV_SPACE)),
                        Some(i32c(&mut self, u32::from(slot))),
                        Some(i32c(&mut self, 1)),
                        Some(i32c(&mut self, 11)),
                        Some(no),
                        Some(no),
                        Some(no),
                        None,
                    ];
                    list.push(Some(self.m.md_node(ops)));
                    bindings.push(Binding {
                        kind: 7,
                        space: ROOT_CBV_SPACE,
                        register: u32::from(slot),
                        dxil_kind: 11,
                    });
                }
                uavs = Some(self.m.md_node(list));
            }
            let mut samplers = None;
            if self.samplers > 0 {
                let ty = self.m.named_struct("struct.SamplerState", vec![self.t.i32]);
                let p = self.m.ptr(ty);
                let u = self.m.undef(p);
                let mut list = Vec::new();
                for n in 0..self.samplers {
                    let kind = (self.cmp_samplers >> n & 1) as u32;
                    let ops = vec![
                        Some(i32c(&mut self, n)),
                        Some(self.m.md_value(u)),
                        Some(empty),
                        Some(i32c(&mut self, SAMPLER_SPACE)),
                        Some(i32c(&mut self, n)),
                        Some(i32c(&mut self, 1)),
                        // Sampler kind: 1 comparison.
                        Some(i32c(&mut self, kind)),
                        None,
                    ];
                    list.push(Some(self.m.md_node(ops)));
                    bindings.push(Binding {
                        kind: 1,
                        space: SAMPLER_SPACE,
                        register: n,
                        dxil_kind: 14,
                    });
                }
                samplers = Some(self.m.md_node(list));
            }
            resources = Some(self.m.md_node(vec![srvs, uavs, cbvs, samplers]));
            // PSV0 lists them as the module does: CBVs, samplers, SRVs, UAVs.
            bindings.sort_by_key(|b| match b.kind {
                2 => 0,
                1 => 1,
                7 => 3,
                _ => 2,
            });
        }
        if let Some(r) = resources {
            self.m.named_md("dx.resources", vec![r]);
        }

        let graphics = self.threads.is_none() || self.mesh.is_some();
        let in_to_out = if graphics {
            let (view, deps) = self.view_id_state();
            let arr = self.m.array(view.len() as u32, self.t.i32);
            let elems: Vec<V> = view.iter().map(|&v| self.m.i32(v)).collect();
            let arr = self.m.aggregate(arr, &elems);
            let arr = self.m.md_value(arr);
            let view_node = self.m.md_node(vec![Some(arr)]);
            self.m.named_md("dx.viewIdState", vec![view_node]);
            deps
        } else {
            Vec::new()
        };

        let sigs = if graphics {
            let ins = self.signature_md(self.inputs.clone());
            let outs = self.signature_md(self.outputs.clone());
            let prims = self.signature_md(self.prims.clone());
            Some(self.m.md_node(vec![ins, outs, prims]))
        } else {
            None
        };
        // A pixel shader with an SV_StencilRef output (as DXC collects it).
        if self.pixel && self.outputs.iter().any(|o| o.kind == 20) {
            self.flags |= flags::STENCIL_REF;
        }
        // Entry properties: shader flags (tag 0), geometry state (1),
        // thread-group size (4), wave size (11).
        let mut props = Vec::new();
        if self.flags != 0 {
            props.push(i32c(&mut self, 0));
            let i64t = self.m.int(64);
            let f = self.m.int_const(i64t, self.flags as i64);
            props.push(self.m.md_value(f));
        }
        if let Some(g) = self.geometry {
            // Input primitive (3: triangles), maximum vertices, stream
            // mask, output topology (5: triangle strips), instances.
            props.push(i32c(&mut self, 1));
            let state = [3, g.max_vertices, 1, 5, 1].map(|n| Some(i32c(&mut self, n)));
            props.push(self.m.md_node(state.to_vec()));
        }
        if let Some(threads) = self.host_threads() {
            let t = threads.map(|n| Some(i32c(&mut self, n)));
            let t = self.m.md_node(t.to_vec());
            match self.mesh {
                // Mesh state (tag 9): threads, maximum vertices and
                // primitives, topology, payload bytes.
                Some(mesh) => {
                    props.push(i32c(&mut self, 9));
                    let state = [
                        mesh.max_vertices,
                        mesh.max_primitives,
                        mesh.topology.into(),
                        0,
                    ]
                    .map(|n| Some(i32c(&mut self, n)));
                    let mut node = vec![Some(t)];
                    node.extend(state);
                    props.push(self.m.md_node(node));
                }
                None => {
                    props.push(i32c(&mut self, 4));
                    props.push(t);
                }
            }
        }
        if let Some(n) = self.wave_size {
            props.push(i32c(&mut self, 11));
            let n = Some(i32c(&mut self, n));
            props.push(self.m.md_node(vec![n]));
        }
        let props =
            (!props.is_empty()).then(|| self.m.md_node(props.into_iter().map(Some).collect()));
        let main = self.m.md_value(self.main);
        let name = self.m.md_str("main");
        let entry = self
            .m
            .md_node(vec![Some(main), Some(name), sigs, resources, props]);

        let ident = self.m.md_str("larp");
        let ident = self.m.md_node(vec![Some(ident)]);
        self.m.named_md("llvm.ident", vec![ident]);
        let one = i32c(&mut self, 1);
        let six = i32c(&mut self, 6);
        let version = self.m.md_node(vec![Some(one), Some(six)]);
        self.m.named_md("dx.version", vec![version]);
        self.m.named_md("dx.valver", vec![version]);
        // Program kinds: 0 pixel, 1 vertex, 2 geometry, 5 compute, 13 mesh.
        let (name, kind) = match (self.threads, self.pixel) {
            _ if self.mesh.is_some() => ("ms", 13u32),
            _ if self.geometry.is_some() => ("gs", 2),
            (Some(_), _) => ("cs", 5u32),
            (None, true) => ("ps", 0),
            (None, false) => ("vs", 1),
        };
        let name = self.m.md_str(name);
        let sm = self.m.md_node(vec![Some(name), Some(six), Some(six)]);
        self.m.named_md("dx.shaderModel", vec![sm]);
        self.m.named_md("dx.entryPoints", vec![entry]);

        // dxil-spirv's structurizer (vkd3d-proton v3.1-83 and later) takes
        // the module as the lowering made it, once every loop has one latch.
        self.m.single_latches();
        let bitcode = self.m.write();
        let mut dxil = Vec::with_capacity(24 + bitcode.len());
        dxil.extend((kind << 16 | 0x66).to_le_bytes());
        dxil.extend((((24 + bitcode.len()) / 4) as u32).to_le_bytes());
        dxil.extend(b"DXIL");
        dxil.extend(0x106u32.to_le_bytes());
        dxil.extend(16u32.to_le_bytes());
        dxil.extend((bitcode.len() as u32).to_le_bytes());
        dxil.extend(&bitcode);

        let mut features = 0u64;
        if self.flags & flags::DOUBLES != 0 {
            features |= 0x1;
        }
        if self.flags & flags::STENCIL_REF != 0 {
            features |= 0x200;
        }
        if self.flags & flags::TYPED_UAV_LOADS != 0 {
            features |= 0x800;
        }
        if self.flags & flags::ROVS != 0 {
            features |= 0x1000;
        }
        if self.flags & flags::WAVE_OPS != 0 {
            features |= 0x4000;
        }
        if self.flags & flags::INT64 != 0 {
            features |= 0x8000;
        }
        if self.flags & flags::BARYCENTRICS != 0 {
            features |= 0x2_0000;
        }
        if self.flags & flags::RESOURCE_HEAP != 0 {
            features |= 0x200_0000;
        }
        if self.flags & flags::SAMPLER_HEAP != 0 {
            features |= 0x400_0000;
        }
        if self.flags & flags::ATOMIC_TYPED64 != 0 {
            features |= 0x40_0000;
        }
        if self.flags & flags::ATOMIC_HEAP64 != 0 {
            features |= 0x1000_0000;
        }
        if self.flags & flags::RAYTRACING_TIER_1_1 != 0 {
            features |= 0x10_0000;
        }
        let sfi0 = features.to_le_bytes();
        let isg1 = program_signature(&self.inputs, true);
        let osg1 = program_signature(&self.outputs, false);
        let flag = if self.pixel {
            self.outputs.iter().any(|o| (17..=19).contains(&o.kind))
        } else {
            self.outputs.iter().any(|o| o.kind == 3)
        };
        let psv0 = container::psv(&Psv {
            stage: kind as u8,
            flag: flag && self.threads.is_none(),
            inputs: &self.inputs,
            outputs: &self.outputs,
            prims: &self.prims,
            in_to_out: &in_to_out,
            mesh: self
                .mesh
                .map(|m| (m, (self.lds_dwords + self.extra_lds_dwords) * 4)),
            geometry: self.geometry.map(|g| g.max_vertices),
            bindings: &bindings,
            threads: self.host_threads().unwrap_or_default(),
            wave_size: self.wave_size,
        });
        let hash = [0u8; 20];
        let psg1 = program_signature(&self.prims, false);
        let mut parts: Vec<(&[u8; 4], &[u8])> =
            vec![(b"SFI0", &sfi0), (b"ISG1", &isg1), (b"OSG1", &osg1)];
        if self.mesh.is_some() {
            parts.push((b"PSG1", &psg1));
        }
        parts.extend([(b"PSV0", &psv0[..]), (b"HASH", &hash), (b"DXIL", &dxil)]);
        container::build(&parts)
    }

    /// Computes the exact `dx.viewIdState` metadata words and the underlying
    /// per-input-scalar output dependency bitmasks (also written into `PSV0`).
    fn view_id_state(&self) -> (Vec<u32>, Vec<u128>) {
        let scalars = |els: &[SigElement]| {
            els.iter()
                .filter_map(|e| e.row.map(|r| r * 4 + u32::from(e.col + e.cols)))
                .max()
                .unwrap_or(0)
        };
        let (ni, no) = (scalars(&self.inputs), scalars(&self.outputs));
        let mut view = vec![ni, no];
        // Mesh shaders have no inputs: then the primitive outputs' count.
        if self.mesh.is_some() {
            view.push(scalars(&self.prims));
        }
        let deps = self.m.view_id_deps(&self.inputs, &self.outputs, ni, no);
        let words_per_input = no.div_ceil(32);
        for i in 0..ni as usize {
            let mask = deps.get(i).copied().unwrap_or(0);
            for k in 0..words_per_input {
                let word = if k < 4 {
                    (mask >> (32 * k)) as u32
                } else {
                    let bits = (no - 32 * k).min(32);
                    if bits == 32 {
                        u32::MAX
                    } else {
                        (1 << bits) - 1
                    }
                };
                view.push(word);
            }
        }
        // A geometry shader lists four streams: the other three have
        // no outputs.
        if self.geometry.is_some() {
            view.extend([0, 0, 0]);
        }
        (view, deps)
    }

    /// The user-data buffer's annotation carries its size, known only now.
    fn fix_user_data_size(&mut self, size: u32) {
        let old = [self.m.i32(13), self.m.i32(u32::MAX)];
        let old = self.m.aggregate(self.t.props, &old);
        let new = [self.m.i32(13), self.m.i32(size)];
        let new = self.m.aggregate(self.t.props, &new);
        self.m.replace_const(old, new);
    }

    fn signature_md(&mut self, elements: Vec<SigElement>) -> Option<Md> {
        if elements.is_empty() {
            return None;
        }
        let mut list = Vec::new();
        for (id, e) in elements.iter().enumerate() {
            let c32 = |s: &mut Self, v: u32| {
                let c = s.m.i32(v);
                Some(s.m.md_value(c))
            };
            let c8 = |s: &mut Self, v: u8| {
                let c = s.m.i8(v);
                Some(s.m.md_value(c))
            };
            let idx = c32(self, e.index);
            let indices = Some(self.m.md_node(vec![idx]));
            let usage = if e.usage != 0 {
                let (tag, mask) = (c32(self, 3), c32(self, u32::from(e.usage)));
                Some(self.m.md_node(vec![tag, mask]))
            } else {
                None
            };
            let ops = vec![
                c32(self, id as u32),
                Some(self.m.md_str(&e.name)),
                c8(self, e.comp),
                c8(self, e.kind),
                indices,
                c8(self, e.interp),
                c32(self, 1),
                c8(self, e.cols),
                c32(self, e.row.unwrap_or(u32::MAX)),
                c8(self, if e.row.is_some() { e.col } else { u8::MAX }),
                usage,
            ];
            list.push(Some(self.m.md_node(ops)));
        }
        Some(self.m.md_node(list))
    }
}

fn program_signature(elements: &[SigElement], input: bool) -> Vec<u8> {
    let mut signature = container::signature(elements, input);
    const HEADER_SIZE: usize = 8;
    const ROW_SIZE: usize = 32;
    let rows = &mut signature[HEADER_SIZE..HEADER_SIZE + elements.len() * ROW_SIZE];
    let (rows, []) = rows.as_chunks_mut::<ROW_SIZE>() else {
        unreachable!()
    };
    // The validator orders elements packed in the same register by their
    // semantic-name offsets. The names themselves stay in metadata order.
    rows.sort_by_key(|row| {
        let field = |start| u32::from_le_bytes(row[start..start + 4].try_into().unwrap());
        (field(20), field(4))
    });
    signature
}

#[cfg(test)]
#[test]
fn packed_signature_rows_follow_semantic_name_offsets() {
    let element = |name: &str, row, col| SigElement {
        name: name.into(),
        index: 0,
        kind: 0,
        comp: 9,
        interp: 2,
        row: Some(row),
        col,
        cols: 1,
        usage: 1,
        half: false,
    };
    let elements = [
        element("COLUMN_Y", 1, 1),
        element("LATER_REGISTER", 2, 0),
        element("COLUMN_X", 1, 0),
    ];
    for input in [true, false] {
        let sig = program_signature(&elements, input);
        let name_start = 8 + 32 * elements.len();
        let mask = |row: usize| sig[8 + 32 * row + 24];
        let name_offset = |row: usize| {
            let at = 8 + 32 * row + 4;
            u32::from_le_bytes(sig[at..at + 4].try_into().unwrap()) as usize
        };
        assert_eq!([mask(0), mask(1), mask(2)], [2, 1, 1]);
        assert_eq!(name_offset(0), name_start);
        assert_eq!(name_offset(1), name_start + 9 + 15);
        assert_eq!(name_offset(2), name_start + 9);
        assert_eq!(&sig[name_start..], b"COLUMN_Y\0LATER_REGISTER\0COLUMN_X\0");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::bitcode::{Bin, Term};

    fn slow_op(
        s: &mut Shader,
        block: usize,
        name: &str,
        attr: Attr,
        ret: Ty,
        opcode: u32,
        args: &[V],
    ) -> V {
        let mut params = vec![s.t.i32];
        params.extend(args.iter().map(|&a| s.m.type_of(a)));
        let fty = s.m.func_ty(ret, params);
        s.m.ptr(fty);
        let f = s.m.function(&format!("dx.op.{name}"), fty, Some(attr), false);
        let mut all = vec![s.m.i32(opcode)];
        all.extend(args);
        s.m.call(block, f, all)
    }

    fn build_shader(use_fast: bool) -> Vec<u8> {
        let mut s = Shader::new(false);
        s.threads = Some([64, 1, 1]);
        let b = s.entry;
        let h_srv = s.root_srv_handle(0);
        let h_uav = s.root_uav_handle(1);
        let zero = s.m.i32(0);
        let one = s.m.i32(1);
        let undef = s.m.undef(s.t.i32);
        let four = s.m.i32(4);
        let mask = s.m.i8(15);
        let i32t = s.t.i32;
        let res_ret = s.t.res_ret;
        let voidt = s.t.void;
        let mut acc = zero;
        for step in 0..16u32 {
            let off = s.m.i32(step * 4);
            let loaded = if use_fast {
                s.op(b, "rawBufferLoad.i32", Attr::ReadOnly, res_ret, 139, &[h_srv, off, undef, mask, four])
            } else {
                let last = s.m.i32(0x7fff_ffc0);
                let clamped = slow_op(&mut s, b, "binary.i32", Attr::ReadNone, i32t, 40, &[off, last]);
                slow_op(&mut s, b, "rawBufferLoad.i32", Attr::ReadOnly, res_ret, 139, &[h_srv, clamped, undef, mask, four])
            };
            let v0 = s.m.extract(b, loaded, 0);
            let sum = if use_fast {
                s.op(b, "binary.i32", Attr::ReadNone, i32t, 40, &[v0, acc])
            } else {
                slow_op(&mut s, b, "binary.i32", Attr::ReadNone, i32t, 40, &[v0, acc])
            };
            acc = s.m.bin(b, Bin::Add, sum, one);
        }
        let store_off = s.m.i32(64);
        if use_fast {
            s.op(b, "rawBufferStore.i32", Attr::NoUnwind, voidt, 140, &[h_uav, store_off, undef, acc, acc, acc, acc, mask, four]);
        } else {
            let last = s.m.i32(0x7fff_ffc0);
            let clamped = slow_op(&mut s, b, "binary.i32", Attr::ReadNone, i32t, 40, &[store_off, last]);
            slow_op(&mut s, b, "rawBufferStore.i32", Attr::NoUnwind, voidt, 140, &[h_uav, clamped, undef, acc, acc, acc, acc, mask, four]);
        }
        s.m.terminate(b, Term::Ret);
        s.finish()
    }

    #[test]
    fn shader_op_fast_path_matches_slow_path_bit_exact() {
        assert_eq!(build_shader(true), build_shader(false));
    }

    fn sig_el(name: &str, index: u32, kind: u8, interp: u8, row: u32, cols: u8) -> SigElement {
        SigElement {
            name: name.into(),
            index,
            kind,
            comp: 9, // f32
            interp,
            row: Some(row),
            col: 0,
            cols,
            usage: (1u8 << cols) - 1,
            half: false,
        }
    }

    fn load_in_f32(s: &mut Shader, block: usize, id: u32, row: V, col: u8) -> V {
        let undef = s.m.undef(s.t.i32);
        let args = [s.m.i32(id), row, s.m.i8(col), undef];
        s.op(block, "loadInput.f32", Attr::ReadNone, s.t.f32, 4, &args)
    }

    fn store_out_f32(s: &mut Shader, block: usize, id: u32, row: V, col: u8, val: V) {
        let args = [s.m.i32(id), row, s.m.i8(col), val];
        s.op(block, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &args);
    }

    fn validate_if_available(dxil: &[u8]) {
        if let Ok(mut v) = crate::emit::validator::Validator::load(
            crate::emit::validator::Validator::default_path().as_deref(),
        ) {
            let mut copy = dxil.to_vec();
            v.validate(&mut copy)
                .unwrap_or_else(|e| panic!("DXIL validation failed: {e}"));
        }
    }

    #[test]
    fn arcp_reciprocal_validates_with_dxil() {
        use crate::emit::bitcode::Bin;
        let mut s = Shader::new(true);
        s.m.set_fast_fp(true);
        s.m.set_allow_fmad_contract(true);
        s.inputs.push(sig_el("TEXCOORD", 0, 0, 0, 0, 2));
        s.outputs.push(sig_el("SV_Target", 0, 16, 0, 0, 4));
        let b = s.entry;
        let z = s.m.i32(0);
        let x = load_in_f32(&mut s, b, 0, z, 0);
        let y = load_in_f32(&mut s, b, 0, z, 1);
        let one = s.m.f32(1.0f32.to_bits());
        let rcp = s.m.bin(b, Bin::SDiv, one, x);
        let prod = s.m.bin(b, Bin::Mul, rcp, y);
        let diff = s.m.bin(b, Bin::Sub, prod, x);
        store_out_f32(&mut s, b, 0, z, 0, rcp);
        store_out_f32(&mut s, b, 0, z, 1, diff);
        store_out_f32(&mut s, b, 0, z, 2, y);
        store_out_f32(&mut s, b, 0, z, 3, one);
        s.m.terminate(b, Term::Ret);
        let dxil = s.finish();
        validate_if_available(&dxil);
    }

    #[test]
    fn view_id_passthrough_sparse_and_psv0_exact() {
        let mut s = Shader::new(false);
        s.inputs.push(sig_el("TEXCOORD", 0, 0, 0, 0, 2));
        s.outputs.push(sig_el("SV_Position", 0, 3, 4, 0, 4));
        let b = s.entry;
        let zero_i = s.m.i32(0);
        let in0 = load_in_f32(&mut s, b, 0, zero_i, 0);
        let in1 = load_in_f32(&mut s, b, 0, zero_i, 1);
        let f0 = s.m.f32(0.0f32.to_bits());
        let f1 = s.m.f32(1.0f32.to_bits());
        store_out_f32(&mut s, b, 0, zero_i, 0, in0);
        store_out_f32(&mut s, b, 0, zero_i, 1, in1);
        store_out_f32(&mut s, b, 0, zero_i, 2, f0);
        store_out_f32(&mut s, b, 0, zero_i, 3, f1);
        s.m.terminate(b, Term::Ret);

        let (view, deps) = s.view_id_state();
        // Exact sparse masks: in0 -> out0 only, in1 -> out1 only (not 0b1111!).
        assert_eq!(view, vec![2, 4, 0b0001, 0b0010]);
        assert_eq!(deps, vec![0b0001, 0b0010]);

        let dxbc = s.finish();
        // Verify PSV0's trailing InputToOutputTable matches exact sparse masks.
        let c = crate::dxbc::Container::parse(&dxbc).expect("parse dxbc");
        let psv = c.part(crate::dxbc::FourCC::PSV0).expect("PSV0").data;
        let tail: Vec<u32> = psv[psv.len() - 16..]
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
            .collect();
        assert_eq!(tail, vec![0b0001, 0b0010, 0, 0]);
        validate_if_available(&dxbc);
    }

    #[test]
    fn view_id_multi_input_arithmetic() {
        let mut s = Shader::new(false);
        s.inputs.push(sig_el("TEXCOORD", 0, 0, 0, 0, 2));
        s.outputs.push(sig_el("SV_Position", 0, 3, 4, 0, 4));
        let b = s.entry;
        let zero_i = s.m.i32(0);
        let in0 = load_in_f32(&mut s, b, 0, zero_i, 0);
        let in1 = load_in_f32(&mut s, b, 0, zero_i, 1);
        let sum = s.m.bin(b, Bin::Add, in0, in1);
        let f0 = s.m.f32(0.0f32.to_bits());
        let f1 = s.m.f32(1.0f32.to_bits());
        store_out_f32(&mut s, b, 0, zero_i, 0, sum);
        store_out_f32(&mut s, b, 0, zero_i, 1, in1);
        store_out_f32(&mut s, b, 0, zero_i, 2, f0);
        store_out_f32(&mut s, b, 0, zero_i, 3, f1);
        s.m.terminate(b, Term::Ret);

        let (view, _) = s.view_id_state();
        // in0 -> out0; in1 -> out0 and out1.
        assert_eq!(view, vec![2, 4, 0b0001, 0b0011]);
        let dxbc = s.finish();
        validate_if_available(&dxbc);
    }

    #[test]
    fn view_id_dynamic_row_index_is_conservative() {
        let mut s = Shader::new(false);
        s.inputs.push(sig_el("TEXCOORD", 0, 0, 0, 0, 2));
        s.inputs.push(sig_el("TEXCOORD", 1, 0, 0, 1, 2));
        s.outputs.push(sig_el("SV_Position", 0, 3, 4, 0, 4));
        let b = s.entry;
        let zero_i = s.m.i32(0);
        // Non-constant row index from a root CBV load.
        let h = s.root_cbv_handle(0);
        let cbuf = s.op(
            b,
            "cbufferLoadLegacy.i32",
            Attr::ReadOnly,
            s.t.cbuf_ret,
            59,
            &[h, zero_i],
        );
        let dyn_row = s.m.extract(b, cbuf, 0);
        let dyn_val = load_in_f32(&mut s, b, 0, dyn_row, 0);
        let f1 = s.m.f32(1.0f32.to_bits());
        store_out_f32(&mut s, b, 0, zero_i, 0, dyn_val);
        store_out_f32(&mut s, b, 0, zero_i, 1, f1);
        store_out_f32(&mut s, b, 0, zero_i, 2, f1);
        store_out_f32(&mut s, b, 0, zero_i, 3, f1);
        s.m.terminate(b, Term::Ret);

        let (view, _) = s.view_id_state();
        // ni = 1*4 + 2 = 6, no = 4. Dynamic row read conservatively taints all
        // 6 input scalars for out0, while constant outputs 1..3 remain 0.
        assert_eq!(view, vec![6, 4, 1, 1, 1, 1, 1, 1]);
    }

    #[test]
    fn view_id_memory_roundtrip_is_conservative() {
        use crate::emit::bitcode::Cast;

        let mut s = Shader::new(false);
        s.lds_dwords = 4;
        s.inputs.push(sig_el("TEXCOORD", 0, 0, 0, 0, 2));
        s.outputs.push(sig_el("SV_Position", 0, 3, 4, 0, 4));
        let b = s.entry;
        let zero_i = s.m.i32(0);
        let one_i = s.m.i32(1);
        let in0 = load_in_f32(&mut s, b, 0, zero_i, 0);
        let in1 = load_in_f32(&mut s, b, 0, zero_i, 1);
        let lds = s.lds();
        let p0 = s.m.element(b, lds, zero_i);
        let in0_bits = s.m.cast(b, Cast::Bitcast, in0, s.t.i32);
        s.m.store(b, p0, in0_bits);
        // Load from a different element pointer; conservative memory taint must
        // still propagate in0 into out0 without tainting independent out1.
        let p1 = s.m.element(b, lds, one_i);
        let loaded_bits = s.m.load(b, p1);
        let loaded_f = s.m.cast(b, Cast::Bitcast, loaded_bits, s.t.f32);
        let f0 = s.m.f32(0.0f32.to_bits());
        store_out_f32(&mut s, b, 0, zero_i, 0, loaded_f);
        store_out_f32(&mut s, b, 0, zero_i, 1, in1);
        store_out_f32(&mut s, b, 0, zero_i, 2, f0);
        store_out_f32(&mut s, b, 0, zero_i, 3, f0);
        s.m.terminate(b, Term::Ret);

        let (view, _) = s.view_id_state();
        assert_eq!(view, vec![2, 4, 0b0001, 0b0010]);
    }

    #[test]
    fn view_id_control_flow_conditional_store_and_phi() {
        use crate::emit::bitcode::pred;

        // Conditional `storeOutput` of constants AND phi of constants controlled by in0.
        let mut s = Shader::new(false);
        s.inputs.push(sig_el("TEXCOORD", 0, 0, 0, 0, 2));
        s.outputs.push(sig_el("SV_Position", 0, 3, 4, 0, 4));
        let entry = s.entry;
        let then_b = s.m.new_block();
        let else_b = s.m.new_block();
        let merge_b = s.m.new_block();
        let zero_i = s.m.i32(0);
        let f0 = s.m.f32(0.0f32.to_bits());
        let f1 = s.m.f32(1.0f32.to_bits());
        let f2 = s.m.f32(2.0f32.to_bits());
        let in0 = load_in_f32(&mut s, entry, 0, zero_i, 0);
        let in1 = load_in_f32(&mut s, entry, 0, zero_i, 1);
        let cond = s.m.cmp(entry, pred::OGT, in0, f0);
        s.m.terminate(entry, Term::CondBr(cond, then_b, else_b));

        store_out_f32(&mut s, then_b, 0, zero_i, 0, f1);
        s.m.terminate(then_b, Term::Br(merge_b));
        store_out_f32(&mut s, else_b, 0, zero_i, 0, f2);
        s.m.terminate(else_b, Term::Br(merge_b));

        let phi = s.m.phi(merge_b, s.t.f32);
        s.m.set_phi(phi, vec![(f1, then_b), (f2, else_b)]);
        store_out_f32(&mut s, merge_b, 0, zero_i, 1, in1);
        store_out_f32(&mut s, merge_b, 0, zero_i, 2, phi);
        store_out_f32(&mut s, merge_b, 0, zero_i, 3, f1);
        s.m.terminate(merge_b, Term::Ret);

        let (view, _) = s.view_id_state();
        // in0 controls out0 (conditional store) AND out2 (phi of constants);
        // in1 feeds ONLY out1; out3 is constant.
        assert_eq!(view, vec![2, 4, 0b0101, 0b0010]);
        let dxbc = s.finish();
        validate_if_available(&dxbc);
    }

    #[test]
    fn view_id_pixel_shader_with_discard_and_attribute_at_vertex_validates() {
        use crate::emit::bitcode::pred;

        let mut s = Shader::new(true);
        s.inputs.push(sig_el("TEXCOORD", 0, 0, 2, 0, 2));
        s.inputs.push(sig_el("TEXCOORD", 1, 0, 1, 1, 1));
        s.outputs.push(SigElement {
            name: "SV_Target".into(),
            index: 0,
            kind: 16,
            comp: 9,
            interp: 0,
            row: Some(0),
            col: 0,
            cols: 4,
            usage: 0b1111,
            half: false,
        });
        s.flags |= flags::BARYCENTRICS;
        let b = s.entry;
        let zero_i = s.m.i32(0);
        let one_i = s.m.i32(1);
        let f0 = s.m.f32(0.0f32.to_bits());
        let f1 = s.m.f32(1.0f32.to_bits());
        let in0 = load_in_f32(&mut s, b, 0, zero_i, 0);
        let in1 = load_in_f32(&mut s, b, 0, zero_i, 1);
        let vtx_args = [one_i, zero_i, s.m.i8(0), s.m.i8(0)];
        let attr_vtx = s.op(b, "attributeAtVertex.f32", Attr::ReadNone, s.t.f32, 137, &vtx_args);
        let kill = s.m.cmp(b, pred::OLT, in0, f0);
        s.op(b, "discard", Attr::NoUnwind, s.t.void, 82, &[kill]);
        store_out_f32(&mut s, b, 0, zero_i, 0, in1);
        store_out_f32(&mut s, b, 0, zero_i, 1, attr_vtx);
        store_out_f32(&mut s, b, 0, zero_i, 2, f0);
        store_out_f32(&mut s, b, 0, zero_i, 3, f1);
        s.m.terminate(b, Term::Ret);

        let (view, _) = s.view_id_state();
        // ni = 1*4 + 1 = 5 (scalars 0,1 = TEXCOORD0.xy; scalar 4 = TEXCOORD1.x)
        // in0 (scalar 0) -> discard only (0); in1 (scalar 1) -> out0 (1);
        // TEXCOORD1.x (scalar 4 via attributeAtVertex) -> out1 (2).
        assert_eq!(view, vec![5, 4, 0, 0b0001, 0, 0, 0b0010]);
        let dxbc = s.finish();
        validate_if_available(&dxbc);
    }

    #[test]
    fn view_id_wide_outputs_over_32_scalars() {
        let mut s = Shader::new(false);
        s.inputs.push(sig_el("TEXCOORD", 0, 0, 0, 0, 2));
        s.outputs.push(sig_el("SV_Position", 0, 3, 4, 0, 4));
        s.outputs.push(sig_el("TEXCOORD", 8, 0, 2, 8, 4));
        let b = s.entry;
        let zero_i = s.m.i32(0);
        let f0 = s.m.f32(0.0f32.to_bits());
        let f1 = s.m.f32(1.0f32.to_bits());
        let in0 = load_in_f32(&mut s, b, 0, zero_i, 0);
        let in1 = load_in_f32(&mut s, b, 0, zero_i, 1);
        store_out_f32(&mut s, b, 0, zero_i, 0, in0);
        store_out_f32(&mut s, b, 0, zero_i, 1, f0);
        store_out_f32(&mut s, b, 0, zero_i, 2, f0);
        store_out_f32(&mut s, b, 0, zero_i, 3, f1);
        store_out_f32(&mut s, b, 1, zero_i, 0, f0);
        store_out_f32(&mut s, b, 1, zero_i, 1, f0);
        store_out_f32(&mut s, b, 1, zero_i, 2, f0);
        store_out_f32(&mut s, b, 1, zero_i, 3, in1);
        s.m.terminate(b, Term::Ret);

        let (view, _) = s.view_id_state();
        // ni = 2, no = 8*4 + 4 = 36 (2 u32 words per input):
        // in0 -> out0 (word0 = 1, word1 = 0)
        // in1 -> out35 (word0 = 0, word1 = 1 << 3 = 8)
        assert_eq!(view, vec![2, 36, 1, 0, 0, 8]);
        let dxbc = s.finish();
        validate_if_available(&dxbc);
    }

    #[test]
    fn mesh_shader_with_sv_cull_primitive_and_lds_validates() {
        use crate::emit::bitcode::{Bin, Cast, pred};

        let mut s = Shader::new(false);
        s.threads = Some([32, 1, 1]);
        s.mesh = Some(Mesh {
            max_vertices: 32,
            max_primitives: 32,
            topology: 2,
        });
        s.outputs.push(sig_el("SV_Position", 0, 3, 4, 0, 4));
        let cull_sig = s.add_cull_primitive().expect("SV_CullPrimitive fits");
        assert_eq!(cull_sig, 0);
        // Idempotent when called a second time.
        assert_eq!(s.add_cull_primitive(), Some(0));

        let pos_lds = s.alloc_extra_lds("cull_pos", 32 * 3, s.t.f32);
        let prim_lds = s.alloc_extra_lds("cull_prim", 32, s.t.i32);
        assert_eq!(s.extra_lds_dwords, 32 * 3 + 32);

        let b = s.entry;
        let void = s.t.void;
        let i32t = s.t.i32;
        let k3 = s.m.i32(3);
        let k1 = s.m.i32(1);
        let k0 = s.m.i32(0);
        let k2 = s.m.i32(2);
        let f0 = s.m.f32(0);
        let f1 = s.m.f32(1.0f32.to_bits());

        let flat = s.op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
        s.op(b, "setMeshOutputCounts", Attr::NoUnwind, void, 168, &[k3, k1]);

        // Write vertex position and mirror into cull_pos LDS without altering SV_Position.
        let v_sig = s.m.i32(0);
        let row0 = s.m.i32(0);
        for (col, val) in [(0u8, f0), (1, f0), (2, f0), (3, f1)] {
            let c8 = s.m.i8(col);
            s.op(
                b,
                "storeVertexOutput.f32",
                Attr::NoUnwind,
                void,
                171,
                &[v_sig, row0, c8, val, flat],
            );
        }
        let base = s.m.bin(b, Bin::Mul, flat, k3);
        let p_ptr = s.m.element(b, pos_lds, base);
        s.m.store(b, p_ptr, f0);
        let pr_ptr = s.m.element(b, prim_lds, flat);
        s.m.store(b, pr_ptr, k0);

        let mode = s.m.i32(1 | 8);
        s.op(b, "barrier", Attr::NoDuplicate, void, 80, &[mode]);

        // Emit primitive 0 with SV_CullPrimitive = 1 (culled).
        let is_p0 = s.m.cmp(b, pred::EQ, flat, k0);
        let p0_blk = s.m.new_block();
        let end_blk = s.m.new_block();
        s.m.terminate(b, Term::CondBr(is_p0, p0_blk, end_blk));

        s.op(p0_blk, "emitIndices", Attr::NoUnwind, void, 169, &[k0, k0, k1, k2]);
        let loaded = s.m.load(p0_blk, pr_ptr);
        let is_zero = s.m.cmp(p0_blk, pred::EQ, loaded, k0);
        let cull_i32 = s.m.cast(p0_blk, Cast::ZExt, is_zero, i32t);
        s.store_cull_primitive(p0_blk, cull_sig, k0, cull_i32);
        s.m.terminate(p0_blk, Term::Br(end_blk));
        s.m.terminate(end_blk, Term::Ret);

        // SV_CullPrimitive is unallocated (row = None), so viewIdState primitive count stays 0.
        let (view, _) = s.view_id_state();
        assert_eq!(view, vec![0, 4, 0]);
        let dxbc = s.finish();
        validate_if_available(&dxbc);
    }

    #[test]
    fn add_cull_primitive_respects_32k_budget() {
        let mut s = Shader::new(false);
        s.threads = Some([128, 1, 1]);
        s.mesh = Some(Mesh {
            max_vertices: 256,
            max_primitives: 256,
            topology: 2,
        });
        // 8 float4 vertex outputs * 256 vertices * 4 bytes = 32,768 bytes (exact 32 KiB limit).
        for row in 0..8 {
            s.outputs.push(sig_el("TEXCOORD", row, 0, 2, row, 4));
        }
        // Adding SV_CullPrimitive would push output size to 32,768 + 1,024 > 32,768 -> refused.
        assert_eq!(s.add_cull_primitive(), None);
        assert!(s.prims.is_empty());
    }

    #[test]
    fn guarded_table_shift_load_validates_with_dxil() {
        use crate::emit::bitcode::pred;
        let mut s = Shader::new(false);
        s.threads = Some([64, 1, 1]);
        let b = s.entry;
        let t252 = s.root_srv_handle(SLOT_TABLES);
        let t253 = s.root_srv_handle(SLOT_SHIFTS);
        let u0 = s.root_uav_handle(0);
        let z = s.m.i32(0);
        let iu = s.m.undef(s.t.i32);
        let m1 = s.m.i8(1);
        let al4 = s.m.i32(4);
        let res_i32 = s.m.named_struct("dx.types.ResRet.i32", vec![s.t.i32; 5]);

        let tid = s.op(b, "threadId.i32", Attr::ReadNone, s.t.i32, 93, &[z]);
        let k2 = s.m.i32(2);
        let tbyte = s.m.bin(b, Bin::Shl, tid, k2);
        let r_entry = s.op(b, "rawBufferLoad.i32", Attr::ReadOnly, res_i32, 139, &[t252, tbyte, iu, m1, al4]);
        let entry_w = s.m.extract(b, r_entry, 0);
        let in_heap = s.m.cmp(b, pred::SLT, entry_w, z);
        let k4 = s.m.i32(4);
        let heap_off = s.m.bin(b, Bin::Shl, entry_w, k4);
        let last = s.m.i32(SLOT_STRIDES_COUNT - 1);
        let slot = s.op(b, "binary.i32", Attr::ReadNone, s.t.i32, 40, &[entry_w, last]);
        let sbyte = s.m.bin(b, Bin::Shl, slot, k2);
        let r_shift = s.op(b, "rawBufferLoad.i32", Attr::ReadOnly, res_i32, 139, &[t253, sbyte, iu, m1, al4]);
        let shift_w = s.m.extract(b, r_shift, 0);
        let chosen = s.m.select(b, in_heap, heap_off, shift_w);
        let void = s.t.void;
        s.op(
            b,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void,
            140,
            &[u0, tbyte, iu, chosen, iu, iu, iu, m1, al4],
        );
        s.m.terminate(b, Term::Ret);
        s.m.optimise(super::super::bitcode::opt::ALL);
        let dxbc = s.finish();
        validate_if_available(&dxbc);
    }
}
