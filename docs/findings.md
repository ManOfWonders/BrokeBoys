# What was learned on the RX 7900 XTX (2026-11-23 to 2026-11-25)

One PC: i9-12900K (8 fast cores, 8 slow ones, 24 threads), 64 GB, Radeon RX 7900 XTX
24 GB, Windows 11, 1440p, Series X profile. Figures are of diagnostics builds with a
screenshot a second. Scenes are not the same from run to run, so read differences
under about 5 % as nothing. What a switch does is in the comment where it is read.

## Where a frame goes

Median of whole runs, same part of the prologue: 280 ms, then 124, 103, 75, now 46-65.
On the water (first boat mission) 46-53 ms.

The title needs 33 ms. Of a 55 ms frame on the water:

- **The thread that prepares submissions: 48 ms.** It is the wall. Steps of the lists
  18 (refreshes of host copies 10), steps done on the card 7, waiting for descriptor
  records 6, asking the write watch 5, copies in the card's memory 4, the title's bytes
  under shader writes 4.
- **The card: about 41 ms busy**, the next wall.
- **List calls: 36,000 a frame, 230 ms of work** spread over eight threads. In a street
  chase 67,000 calls and 430 ms.
- Descriptor records copied as plain bytes: 400,000 slots looked at, 40,000 mirrored a
  frame, most of them empty.
- Landing what shaders wrote: 16 MB a frame put as dwords, on a thread of its own.

## The one idea behind most of it

On the console the CPU and the graphics processor share memory. Here they do not, so
everything one writes and the other reads must be noticed and moved. Every large cost
is one of four: **noticing** writes of the title (write watch, guards), **noticing**
writes of shaders (hashes on the card, compares on the CPU), **moving** them, and
**waiting** until an order is safe. Gains came from making each of them narrower
(dwords, not pages), wider (threads, AVX2) or later (on the card, behind the frame),
in that order of size:

| What | Frame before | after |
|---|---|---|
| Descriptor records of draws' tables left to the draws | 280 ms | about 124 |
| Our hash passes over card copies, 64 threads a piece | card 79 ms | 66 |
| Preparing on a thread of its own, refreshes and records spread | 103 | 75 |
| List calls written down and translated by eight threads (`VICTORY_THIN`) | 75 | 68 |
| Submissions joined, card steps, textures sent ahead | 68 | about 63 |
| Title bytes under shader writes compared with AVX2 on six threads | 14 ms of it | 4-7 |
| Stores into guarded memory looked at first, fewer guards reset | 69 ms of threads' time | about 6 |

(Each figure is from the run in which it was measured; they overlap and do not add up.)

## Faults found, and what they were

- **Boats sank, the sea plane went under.** The ocean's height and displacement maps are
  textures that compute passes write and the title's physics sample on the CPU. They were
  never brought back to title memory. Fixed by Geckomacabre's read-back as merged in
  fxceless/victory-fork f5c03f3b; on by default here (`VICTORY_TEXTURE_BACK=0`: off).
  With it the boat stays up through a whole run; without it sank in every one.
- **A device loss about every 16 minutes**: a page fault inside a texture made in the same
  tenth of a second. A slot showed it before its upload had run.
  `VICTORY_SHOW_AFTER=1`; none in the sessions since (likely fixed, not proven).
- **A rare lost write** (6 of 200 runs of a stress test): a view was mapped between our
  look at its guards and our lock, and views were opened one after another. None in 603
  runs after.
- **Blocky patches**: indirect dispatches cut at 65,535 groups.
- **Square holes and dashed edges in shadows**: pixel shaders that read their quad's
  neighbours with wave reads; on AMD helper lanes take no part in them.
- **Cube reflections too blurred, wrong materials**: DXIL's `Log` is base 2, and
  normalized buffer codes were one step off.
- **Every ray missed**: the dispatch flag that says counts are threads, not groups.

## Measured and not worth it

- Unordered early pipelines for everything (AMD's compiler crashed).
- Series S profile, smaller textures, a second drawing queue, `ASYNC_SUBMIT` off.
- Mapping pages on sixteen threads: no more pages mapped, frames longer.
- Scalar buffer loads four dwords a call (`VICTORY_SHADER_OPT=127`): no gain on this card.
- Wave sizes, fused multiply-adds, fast reciprocals, raw picked buffers, leaving out
  barriers: nothing to 0.1 ms each. Exact RDNA float rules (`VICTORY_RDNA_FLOAT`): 0.8 ms.
- Running the console's shader code natively on the card: the Windows driver takes no raw
  code, the two generations differ, and a Vulkan host layer ends at the same compiler. What
  is left to gain from shader code was guessed at under 1 ms.
- An on-screen panel of numbers (`VICTORY_PANEL`): it helps finding where a frame goes but
  costs some, so it is off and F3 shows it.

## What is next

1. The preparing thread: split what one submission does over two threads in a row; ask
   for the next submission while this one is sent; view the card's own buffers where fills
   copy them now.
2. The card: small buffers' copies in its own memory (`VICTORY_CARD_BUFFERS_MIN_KB=64`,
   after fxceless c36971b2, wins over `VICTORY_CARD_BUFFERS_MIN_MB`; not measured here
   yet), and the passes that run for nothing
   without rays.
3. Stalls: 270-660 s of a session were full of frames over 200 ms, almost all while new
   pipelines were made. `victory warm`, and a quarter of the workers for the slow ones.
4. Outdoor flicker: suspected to be one bad indirect record that uses up its list's
   budget, so that every later draw of it is empty. The log's frame line counts them;
   `VICTORY_INDIRECT_REST=0` is the experiment.
5. Memory, 40-46 GB private: lists' allocators 9 GB, windows 7, uploads 4
   (`VICTORY_MEMORY_MAP=1` lists it). The allocator figure is driver-managed command
   memory attributed to the host lists, not simply Rust heap capacity. One run measured
   about 0.68 MB of private-memory growth per host list (431 MB for 632 lists). The
   optional second allocator/list pair used for a prelude is already created lazily by
   default (`VICTORY_LAZY_PRELUDE`); making it eager is available only as an explicit
   experiment (`VICTORY_LAZY_PRELUDE=0`). The remaining main allocator is needed for
   command recording. Reusing or pooling it across list lifetimes would require proving
   that every GPU submission has finished before reuse, so do not change that lifetime
   based on the aggregate 9 GB number alone.

## The other repositories, compared

Read up to 2026-11-25: Marvisak/VIctory, fxceless/victory-fork, DexNom/VIctory,
Belobug/VIctory-Belobug-AMD, FQY55kai/ZJOU-VICTORY. What was taken is in the history,
each commit naming its source. In short:

- Marvisak's commits hardly apply any more; nearly all of what they fix is here, often
  another way. Taken: nearest normalized codes, d16 views, shader model flags.
- fxceless: the base. Newest taken: texture read-back, small buffers on the card, hashes
  over a buffer's own bytes.
- DexNom: thread counts of ray dispatches, cube gradients, joined sparse ranges.
- Belobug: pipeline workers for screen passes, the ambient stand-in's idea, pipeline and
  constant buffer bookkeeping (romainhedouin).
- ZJOU: render targets not set again; some shader corrections are being looked at.


## Smaller-system-memory testing

`VICTORY_RESIDENCY=1` enables the existing once-per-second system-memory and commit-pressure checks. On machines with 32 GB of RAM or less, this selects the smaller-PC budgets; idle scratch/staging memory is trimmed under pressure and texture prefetch is limited as headroom falls. It is opt-in and should be compared against the default using the same scene, with private bytes, working set, available physical memory, frame time and device-removal logs recorded. For a host with 32 GB RAM or less, the existing scratch-chunk spare cap becomes 128 MiB (instead of 1 GiB); staging-pool retention falls to one 64 MiB block under pressure and zero at critical commit pressure. The normal staging spare cap is eight 64 MiB blocks. It is a mitigation to test, not evidence that the title's peak working set will fit in 16 GB.

## Memory root-cause audit (2026-11-28)

This is a source audit, not a new runtime measurement. It separates allocations that
live in system RAM from resources that occupy the GPU's local memory. The follow-up
source changes below are policy changes only; their real-world memory and frame-time
effects still need a same-scene runtime comparison.

### System RAM

- **Texture staging** (texture.rs): a staging buffer is kept so an unchanged
  texture does not need to be detiled and uploaded again. Lists that have recorded
  its use keep it alive until reset; otherwise the table's idle sweep releases it.
  A prior run recorded 2,246 idle texture staging buffers holding 2.1 GB. This is
  a concrete retained-RAM target, not proof that the same amount is live in every run.
- **Upload pools** (pool.rs): 64 MiB blocks are shared by texture staging. The
  normal spare cap is eight empty blocks (512 MiB); with
  VICTORY_RESIDENCY=1, pressure reduces this to one block and critical commit
  pressure to zero. A block being made over time is not the same as that amount
  being live now; use the live counters, not cumulative allocation totals.
- **Command-list allocators** (host.rs): the measured 0.68 MB/list and 431 MB
  for 632 lists are process-private growth attributed to the driver while lists
  are created. This remains a separate, potentially expensive category. The
  optional prelude allocator is already lazy by default; the main allocator is
  needed for command recording.

### GPU local memory (VRAM)

- **Host copies of title-filled textures** (resource.rs): these are GPU textures
  created so shaders can sample data the title writes. A prior run recorded
  18,639 such host copies, about 2.5 GB after nine minutes. Idle copies can be
  released only when no command list or descriptor slot still holds them. Their
  next use may require making and uploading the copy again.
- **Texture allocation pools** (pool.rs): texture allocations are suballocated
  from 64 MiB blocks. Empty blocks are retained for reuse; the normal cap is two
  blocks, and the higher cap is allowed only while the adapter has room. This
  retained pool space must be distinguished from live texture bytes.
- **Other GPU allocations** include render targets, depth/color twins, indirect
  buffers, and other resources. The existing texture-copy budget explicitly
  reserves room for render targets, so the texture-copy counter alone is not total
  VRAM usage.

### What to capture next

Use a diagnostics build and the same reproducible scene/time window for every
comparison. Record the adapter's dedicated-memory budget and current use, process
private bytes, working set, available physical RAM, commit headroom, and the
runtime's per-category memory line. Enable VICTORY_MEMORY_MAP=1 for the host
memory breakdown and VICTORY_CARD_ACCOUNTING=1 for the texture-copy/VRAM
accounting line. Compare a default run with
VICTORY_RESIDENCY=1; do not change pool sizes or resource lifetimes until the
counters show which category remains live and whether it is actually idle.

No allocator or texture-lifetime optimization is claimed by this audit. A change
must be checked for both peak memory and re-upload/recreation cost, and must keep
resources alive until all recorded GPU work and descriptor references are finished.

### Follow-up source changes (2026-11-28)

- On hosts of 32 GiB RAM or less with `VICTORY_RESIDENCY=1`, idle system-RAM
  staging/cache entries now use a 5-second normal idle timeout instead of 10
  seconds. Existing 5-second and 2-second pressure bands remain. The sweep still
  requires the staging entry to be held only by its table; command lists keep
  their references until reset.
- On GPUs reporting 12 GiB or less of local-memory budget, the idle host-copy
  policy starts reclaiming title-filled textures at 75% use (targeting 70%) and
  uses a shorter 3-second sweep at 90% or more (targeting 80%). Larger GPUs keep
  the prior 85% / 93% thresholds. The existing list and descriptor reference
  checks remain unchanged.
- The measured command-list allocator cost is not changed: the main allocator is
  still required for recording, and safely reusing it depends on proving that all
  GPU work using it has completed. The optional prelude allocator is already lazy.
  Without a runtime fence/lifetime test, pooling or shortening allocator lifetime
  would risk device loss or corrupted submissions, so that part remains an
  explicitly unmodified investigation target.
- These changes add unit coverage for the small-card VRAM thresholds and limited
  host-RAM idle timeout. A Windows D3D12 build and in-game memory comparison are
  still required before claiming measured RAM/VRAM reductions.


## Follow-up RAM audit (2026-11-28)

- **Loose title-memory windows:** the source records 648 windows (2.8 GB) at one cutscene and 974 (4.3 GB) eight minutes later in an earlier run. These are 4 MiB host copies for title memory outside buffer objects. The existing sweep already checks that only the table owns a copy and that no descriptor slot or list holds it. With `VICTORY_RESIDENCY=1`, hosts at or below 32 GiB now default to a 512 MiB retention target in the Watch band and 256 MiB in the High band (half the target); Calm is unchanged. `VICTORY_WINDOW_BUDGET_MB` still overrides the default, and an explicit `0` disables the cap. Evicted windows are recreated on later use, so this trades some copying work for lower RAM retention.
- **Texture staging:** the existing five-second small-host idle sweep and the pool's eight-block (512 MiB) normal empty-block cap already provide bounded reclamation. Staging held by a list is intentionally not released. The remaining 2.1 GB observation cannot be safely reduced further from source inspection alone without knowing how much is actively sampled or held by in-flight lists.
- **GPU texture copies:** the existing policy reclaims only title-filled host textures that are idle and held by no list or descriptor slot. Render targets and textures the host has written are deliberately excluded because their contents cannot necessarily be reconstructed from title memory. Further changes need per-category runtime accounting and a GPU test.
- **Command-list allocators:** the main allocator is required by each live host list; the optional prelude allocator/list pair is already lazy. Pooling, resetting, or shortening allocator lifetimes without a proven fence-completion relationship could let the GPU read reused command memory. No allocator-lifetime change was made.
- **Validation status:** this is a source change and source audit, not a Windows build or runtime measurement. Unit tests were added for the window-budget policy, but have not been run here. Compare default and `VICTORY_RESIDENCY=1` runs on the same scene, recording private bytes, working set, available RAM, GPU memory, frame times and device-removal logs before making further lifetime changes.


## Older D3D12 GPU compatibility (in progress)

The compatibility target is NVIDIA RTX 20-series, selected GTX generations,
and AMD RX 5000-series (including RX 5700 XT). Adapter names alone are not a
support test: the runtime must report the shader model, wave operations and
mesh-shader tier actually available, and the active D3D12 runtime must accept
the root-signature flags the shaders use.

The current path still requires Shader Model 6.6 and directly indexed
CBV/SRV/UAV and sampler heaps. Mesh-shader pipelines additionally require
mesh-shader support. There is no legacy shader-model/resource-binding path or
mesh-shader lowering fallback yet. Lowering the device check by itself would
not make those pipelines valid.

The runtime now stores one per-device `D3D12Capabilities` snapshot:
shader model, mesh-shader tier, and wave-lane range. Mesh-shader checks consume
that snapshot instead of a process-wide `OnceLock`, which could accidentally
reuse the first device's answer if a second device is created (for example in
tests). Missing feature queries remain unknown/unsupported rather than being
guessed. Explicit adapter selection and the default-adapter fallback both
validate Shader Model 6.6 before returning a device, so an older adapter fails
early with a clear message instead of reaching pipeline creation and failing
later.

This is capability groundwork only. It does not add a legacy shader emitter,
descriptor-table binding, or mesh-shader lowering fallback, and does not claim
older GPU support.


### Preserve a separate high-performance D3D12 path

Compatibility work must not turn the current renderer into a lowest-common-
denominator implementation. Keep the existing Shader Model 6.6, directly indexed
resource/sampler heaps, and mesh-shader pipeline path as the preferred fast path
whenever the runtime and adapter support it. The legacy path is a separate
translation/binding/pipeline choice, selected from queried capabilities.

The shader emitter currently writes Shader Model 6.6 metadata and uses
`createHandleFromHeap` for dynamically indexed resource and sampler heaps. The
host pipeline path also sets both directly-indexed root-signature flags, while
mesh programs are emitted as mesh shaders and dispatched through mesh pipelines.
These are linked requirements: merely changing the device's minimum shader
model or removing root-signature flags cannot make the existing DXIL work on a
legacy runtime.

The legacy implementation therefore needs a distinct shader-emission mode that
uses supported shader-model metadata and a binding model compatible with
root-signature descriptor tables. Resource indexing, non-uniform indexing,
sampler selection, descriptor lifetime, and heap bounds must be preserved. Mesh
shaders need a separately validated lowering strategy; where the console mesh
program cannot be represented correctly as a vertex/geometry/compute sequence,
that workload must remain unsupported on the legacy path rather than produce
incorrect output.

Selection rules:

- Query shader model, mesh-shader tier, wave-operation limits, and whether the
  active runtime can serialize the required root-signature flags.
- Choose the high-performance path when its complete requirements are met.
- Otherwise choose the legacy path only when all features required by that
  workload are available and the relevant fallback exists.
- The launcher now exposes `-D3D12Path Auto|Original|Legacy`, backed by
  `VICTORY_D3D12_PATH=auto|original|legacy`. `Auto` follows the current automatic
  selection; `Original` explicitly selects the existing high-performance path.
  `Legacy` currently fails with an explicit not-implemented error. It must not
  become selectable as a working path until legacy shader emission, descriptor
  tables, and mesh fallback exist. A forced choice never bypasses hard feature
  requirements.
- Key translated-shader and pipeline caches by the selected path so artifacts
  from one binding model cannot be reused by the other.

Validation must compare both paths independently. For the fast path, confirm
that the same shader model, descriptor indexing, mesh pipeline, and performance
behavior remain in use. For the legacy path, validate representative compute,
vertex/pixel, dynamic resource-indexing, sampler, and mesh workloads on each
claimed GPU generation. Current status: this is an implementation plan based on
source inspection, not completed legacy support or hardware validation.

## Diagnostic capture follow-up (2026-12-04)

The PNG path now separates GPU readback from CPU encoding and disk I/O. The present path still records and waits for the D3D12 copy, maps the readback resource, and copies a half-resolution RGB image into CPU-owned memory. It then uses a dedicated `victory-capture-encode` worker to compress and write the PNG. The worker receives no D3D12 objects, so the mapped resource can be unmapped before background work begins.

The queue holds at most two pending images. If it is full, the newest capture is dropped with a warning; if the worker cannot start, captures are disabled with a warning. This prevents diagnostic PNG compression or disk writes from extending the title's present-thread work and prevents an unbounded image backlog. It does **not** remove the GPU readback/fence wait, the target-dump submissions, or synchronous per-operation text logging. The title-watchdog report therefore remains open until the remaining synchronous costs are measured and the new path is tested in-game.

## World-rendering follow-up (2026-12-04)

These are source-level findings and targeted investigations, not a claim that
all visual issues are fixed. The next validation should use repeatable scenes
and compare frame captures and the existing per-category timing counters.

- **Distant geometry flicker:** `indirect.rs` clamps each list to a hard
  work budget. Previously, the first record that did not fit could consume
  the rest of that list's budget, causing every later draw in that list to
  run empty. An oversized or uninitialized record could therefore hide
  unrelated later geometry, and the offending record could vary by frame.
  The default is now to reject only the record that does not fit and let
  later records use any remaining budget. The hard budget is unchanged;
  `VICTORY_INDIRECT_REST=1` restores the former fail-stop behavior. This is
  a targeted source fix for the flicker hypothesis, not yet confirmed in-game.

- **Indoor indirect lighting:** the launcher sets `VICTORY_AMBIENT=0.8`
  unless overridden. `ambient.rs` estimates diffuse light from visible
  surfaces and screen-space depth, then temporally settles that estimate.
  It is a stand-in for the title's ray-traced diffuse lighting, not a full
  global-illumination solution; it has limited off-screen information and
  approximates occlusion. The room transition, low-light and long-run
  brightness behavior need a controlled comparison against the title's
  ray-traced path. The default temporal transition now uses
  `VICTORY_AMBIENT_SETTLE=250,3,1`: a greater-than-3x change in estimated
  scene light is followed immediately, and for one second the title's old
  resolve is capped by the new estimate before the cap eases back to 4x.
  This targets stale bright/dark probe history after a room transition. Set
  the third value to 0 to restore the previous uncapped transition behavior.
  The low-light estimate still depends on visible radiance, so rooms whose
  indirect light is entirely off-screen may remain too dark.

- **Textures appearing late while streaming:** `texture.rs` notes that
  changed textures are detiled and uploaded as whole textures, and that
  only descriptor-table reads are currently refreshed (not arbitrary
  directly indexed views). `texture/ahead.rs` pre-uploads only fresh,
  unused host copies under a bounded byte budget. `texlate.rs` already
  measures memory-arrival, first-visible, sharper-level and full-mip delays.
  The next step is to use those timing buckets to separate late title-memory
  arrival from late detection, detiling/upload cost, and waiting for the
  upload to finish; expanding prefetch without those measurements risks
  extra RAM/VRAM pressure.

- **First-run pipeline stutter:** `pipeline/make.rs` makes pipelines on
  workers, but a first use can still wait within the per-frame budget.
  `victory warm --used` precompiles the pipelines recorded as used by an
  earlier run, while the driver pipeline library is tied to the adapter,
  driver and pipeline description. After a build or driver change, run the
  warm step again and check its fingerprint and completion report. The
  remaining question is which first-use pipelines are not in the warm list
  or are refused/slow, not whether to compile everything on the title's
  first world frame.

- **Frame capture triggering the title watchdog:** capture uses D3D12
  readback buffers and maps them only after the copy submission has
  completed; target dumps can add further readbacks. The host's submission
  path waits for work to finish, so capture can add a synchronization and
  CPU image-encoding cost to the present path. The safer direction is a
  bounded asynchronous readback/encoding queue with explicit dropped-capture
  reporting, not increasing the title's watchdog timeout. The exact call
  path and its measured contribution still need to be traced before changing
  synchronization or resource lifetimes.


## Legacy renderer implementation checkpoint (2026-12-04)

The original-path device guard now validates two independent requirements at
device selection: Shader Model 6.6 and D3D12 runtime serialization of a root
signature carrying both directly-indexed descriptor-heap flags. This avoids
waiting until the first workload pipeline to discover a runtime that rejects
the binding model.

This is only an early-validation improvement. Shader emission still uses
SM 6.6 and `createHandleFromHeap`; pipeline root signatures still require
direct heap indexing; there is no descriptor-table rewrite or mesh fallback.
The Auto and Original selections therefore remain on the original renderer,
and Legacy must continue to fail closed. Do not lower the shader-model guard
until the complete alternate emitter and binding implementation exists.



### Automatic adapter selection guard (2026-12-04)

Source audit found that the default high-performance adapter enumeration accepted a device after checking only Shader Model 6.6, while explicit adapter selection and the final default-device fallback also checked whether the active runtime could serialize the directly-indexed descriptor-heap root-signature flags. That could select an SM 6.6-capable adapter/runtime pair whose runtime still rejects every pipeline's binding model. Automatic enumeration now calls the same complete `require_original_shader_model` guard before accepting a candidate and continues searching when the guard fails. This is an adapter-selection correctness fix, not a legacy renderer implementation. The SM 6.6 emitter, `createHandleFromHeap` operations, directly-indexed root signatures, and mesh-shader requirements remain unchanged.


### Legacy descriptor-table binding audit (2026-12-04)

The first concrete blocker for a real legacy binding path is now traced through the shader emitter and host pipeline:

- `crates/victory-shader/src/emit/shader.rs` emits opcode 218 (`createHandleFromHeap`) for dynamically indexed resource and sampler descriptors. The emitter's existing opcode 217 (`createHandleFromBinding`) is used for fixed root views and immediate samplers, but it does not yet provide a legacy dynamic-heap binding scheme.
- `crates/victory-shader/src/emit/lower.rs` routes loaded, selected, phi-merged, and per-lane descriptor indices through `heap_handle_at`. A compatible implementation must preserve uniform and non-uniform indexing, raw-view twins, bounds/clamping, and the handle annotations used by typed/raw/texture operations.
- `crates/victory-gpu/src/pipeline/host.rs` currently builds root descriptors and one-view descriptor tables for title root views, then unconditionally enables both directly-indexed heap flags. Its existing one-view tables are not a replacement for the dynamically indexed title heaps.
- `crates/victory-gpu/src/descriptor/host.rs` mirrors the title's CBV/SRV/UAV descriptor heap in title slot order and holds resources alive by slot. A normal D3D12 descriptor table requires typed descriptor ranges. The title heap can contain CBV, SRV, and UAV descriptors at arbitrary slots, so a single typed range cannot represent it faithfully. Binding separate descriptor heaps is also not a solution: D3D12 binds one CBV/SRV/UAV heap at a time.

**Required implementation direction:** create a single shader-visible compatibility heap with deterministic per-class regions (CBV, SRV, UAV), maintain a title-slot-to-class-region mapping as descriptors are mirrored/rewritten, and translate each dynamic heap handle to the mapped region while preserving per-lane indices and null-slot behavior. The root signature then exposes typed descriptor-table ranges over those regions. Samplers need their own corresponding table mapping. Root views, internal stride/memory/fault buffers, and descriptor lifetime protection must remain correct. The mapping must be updated atomically with descriptor contents and held alive through GPU completion.

This is a source-audit/design checkpoint only. No legacy binding code is enabled by this note. In particular, do not switch opcode 218 to opcode 217, remove the direct-index flags, or claim SM 6.0-6.5 support until the mapping, runtime descriptor updates, shader remapping, and tests land together. Mesh-shader workloads remain a separate compatibility blocker.

## Legacy D3D12 compatibility audit and implementation plan (2026-12-04)

The current descriptor and shader paths are not made compatible by lowering the advertised
shader model. The shader emitter uses SM 6.6 `createHandleFromHeap` for dynamically indexed
resource/sampler descriptors; those accesses depend on directly indexed descriptor heaps.
The host view heap mirrors the title's mixed CBV/SRV/UAV slot order, while D3D12 legacy
descriptor tables require typed ranges. Fixed/root views take a separate path through
`createHandleFromBinding` and root parameters.

The design direction is a compact per-class mapping (CBV, SRV, UAV, and sampler) from each
title slot to a class-local descriptor index, with typed descriptor tables and shader-side
index translation. It must retain null-slot behavior, raw-buffer twin views, stride/address
metadata, nonuniform dynamic indexing and the host's descriptor/resource lifetime rules.
The map and descriptor storage need submission-safe generations; recycling a map while an
in-flight list reads it would be a correctness bug. Simply tripling heap capacity is not a
safe assumption because D3D12 descriptor-heap limits vary and the current host already caps
some view heaps.

The shader lowering audit must cover constant, selected, phi, lane and per-lane descriptor
indices. Samplers are a separate heap and require their own mapping. Legacy root signatures
must omit the directly-indexed flags and declare only the typed ranges needed by a pipeline.
The current root signature requests both directly-indexed heap flags unconditionally.

Mesh fallback is a separate compiler/runtime problem. The candidate path is compute-generated
vertex/index buffers followed by ordinary graphics draws, potentially indirect. It is not a
universal rewrite: workgroup payloads, group-shared memory, barriers, primitive culling and
per-primitive outputs must be preserved, and unsupported patterns must be refused.

No legacy descriptor mapping, legacy shader emitter or mesh fallback is enabled by this audit.
The implementation/test plan and hardware report template are in
`docs/legacy-d3d12-compatibility.md`. Hardware targets include RX 5700 XT/RDNA1, selected
RTX 20/Turing and GTX models, plus a newer baseline; exact models and drivers must be recorded.

### First CPU-only descriptor planner scaffold (2026-12-04)

Added `crates/victory-gpu/src/descriptor/legacy.rs` and its module declaration. The pure
planner assigns compact class-local indices for CBV, SRV, UAV and sampler entries, reserves
index zero in every typed range for a null descriptor, and resolves missing, out-of-range or
wrong-class accesses to that typed null. Tests cover independent class numbering, mismatch
and missing-slot behavior, empty maps and separate sampler/view maps.

This is intentionally only the deterministic mapping primitive. It does not yet classify
live title descriptors, copy descriptors into D3D12 heaps, upload a mapping buffer, rewrite
shader indices, or manage map generations across in-flight submissions. It is not used by
the active renderer and does not make the Legacy path available. The existing capability
snapshot tests also verify that unknown feature-query results do not count as support; they
remain a separate gate from this mapping primitive.

### Descriptor mirror class tracking (2026-12-04)

The next integration step adds a logical-class sidecar to each host view/sampler heap.
`HostHeap::mirror` classifies the actual title record (CBV, SRV, UAV or sampler) and updates
the sidecar at the same point the corresponding host descriptor is made. Placed views use
their recorded unordered flag to distinguish SRV from UAV. Deferred buffer/texture views
retain their logical class while the host slot shows the typed null made by the existing
mirror path. When a slot is explicitly nullified or its title view record disappears, the
sidecar class is cleared. Dynamic CBV/UAV helper writes also annotate their logical type
where they fall within the title-slot portion of the heap.

`HostHeap::legacy_map()` produces a point-in-time CPU mapping snapshot from this metadata
and the existing raw-twin presence bits. `LegacyDescriptorMap` now assigns raw twins distinct
SRV entries and exports a five-dword-per-source-slot remap layout (CBV, ordinary SRV, UAV,
sampler, raw-twin SRV). A source slot can therefore resolve both to its original typed view
and to a separate raw byte-address view. Tests cover mixed descriptor kinds, null behavior,
sampler separation, twin allocation and the serialized remap-word layout.

The sidecar owns no D3D12 resources and does not change `kept`, list-held resources, descriptor
retirement or submission waits. This remains CPU planning only: no compact typed D3D12 heaps
are populated, no mapping buffer is uploaded, and shaders do not consume the snapshot. The
class and twin sidecars are sampled separately, so this is not yet a consistent GPU generation.
The next correctness gate remains an immutable descriptor/map generation whose lifetime is
tied to submissions; a snapshot must not be treated as safe for GPU use while title slots can
change.


## Legacy typed-descriptor copy-plan primitive (2026-12-04)

`crates/victory-gpu/src/descriptor/legacy.rs` now exposes `copy_plan(kind)` for CBV, SRV, UAV and sampler ranges. The plan is ordered by compact destination index and records source title slot, destination index, class and raw-twin status. This removes ambiguity for the future generation builder: normal descriptors copy from the source slot, while raw-buffer twins copy from the separate twin region into their own SRV entries. Destination zero is deliberately not in the plan; the generation builder must initialize a class-correct null descriptor there. A focused unit test checks normal SRVs, CBVs, separate raw twins and sampler behavior.

This is a CPU planning primitive only. It does not create shader-visible D3D12 heaps, copy descriptors, upload or bind the remap buffer, retain generation resources through submission completion, or alter shader translation. No Windows build or test was run here. Legacy remains disabled.


### Legacy descriptor copy-source resolution (2026-12-04)

The LegacyDescriptorCopy::source_heap_index helper now translates a planned source slot into the actual source-heap index. Ordinary copies resolve to the title slot; raw-twin copies resolve to raw_base + source_slot. A missing raw-twin region and integer overflow return None, preventing a bad plan from silently addressing an unrelated descriptor.

This remains a CPU planning primitive. The runtime still lacks immutable typed descriptor heap generations, GPU remap-buffer upload/binding, submission-retained generation ownership, and shader-side index translation. The Legacy renderer remains disabled and no Windows build or GPU validation was performed.


### Legacy shader-remap word indexing (2026-12-04)

The descriptor planner now defines LegacySlotRemap::WORDS_PER_SLOT and checked word-index calculation for each class lane, with a distinct fifth lane for raw-twin SRVs. LegacyDescriptorMap::mapping_word_index additionally rejects source slots outside the captured map. Tests cover all four class lanes, the raw lane, out-of-range source slots, and integer overflow.

This establishes the CPU/shader data-layout contract only. The shader emitter does not consume it yet, and there is still no uploaded remap buffer, descriptor-table root binding, immutable GPU heap generation, or submission-retained generation ownership. Legacy remains disabled; no Windows build or GPU test has been run.


### Unified legacy resource descriptor heap layout (2026-12-04)

D3D12 allows only one CBV/SRV/UAV descriptor heap to be bound at a time. The legacy planner therefore now includes `LegacyResourceHeapLayout`, which places the compact CBV, SRV and UAV ranges consecutively in one resource heap. Each range includes its own typed-null descriptor at local index zero. The per-class table base is the corresponding region offset; class-local remap indices remain valid when paired with that table base. Samplers are intentionally excluded because they occupy the separate sampler heap.

The layout checks that all three resource ranges include at least their null entry, uses checked addition for region boundaries, and rejects local indices outside their class range. Unit tests cover non-overlap, combined indices, sampler separation, null slots, invalid indices and overflow. This is still CPU planning only: it does not allocate or populate GPU-visible heaps, create root signatures, upload remap data, or establish submission-safe descriptor generations. The source descriptor snapshot and mutation synchronization remain unresolved prerequisites.


### Legacy descriptor generation synchronization audit (2026-12-04)

The new combined-resource-heap layout is not sufficient to build a safe live generation. The current host descriptor sidecars do not yet provide one atomic snapshot boundary:

- `HostHeap::mirror` serializes a title-slot update with its striped `made` lock, but writes the descriptor, raw twin, retained resource and `legacy_kinds` sidecar at different points in that operation.
- `legacy_kinds` has its own mutex, while raw-twin presence is stored in separate atomics. `HostHeap::legacy_map` holds the kinds mutex while it samples the twin atomics, but it does not acquire the slot locks or prevent a descriptor rewrite between those reads.
- Other descriptor-writing helpers, including the list-local copy path and constant-buffer helpers, update descriptors and/or twin state through different code paths. They must be included in any common generation protocol rather than assuming the mirror path is the only writer.
- A map and its copy plan also need the exact source descriptor contents and referenced resources to remain valid until the typed heap copies complete. A stable class map alone cannot guarantee that.

Do not submit a map made by the current `legacy_map` to GPU work. The next implementation prerequisite is a shared per-heap/per-slot write protocol that covers every descriptor write, class update, raw-twin update and resource hold, followed by immutable generation construction and submission retirement. Taking the existing kinds mutex alone, sampling the atomics twice, or adding an epoch that some writer paths do not increment would create a false sense of consistency. This audit intentionally adds no speculative synchronization or runtime behavior.


### Coherent legacy descriptor metadata snapshot (2026-12-04)

`HostHeap::legacy_map` now takes every striped `Made` lock in stable order before reading the logical descriptor-kind sidecar and raw-twin flags. Title-visible descriptor mutations already pass through those stripes, so the map's class and twin metadata are now sampled against one quiescent slot state instead of reading the two sidecars at unrelated moments. Ordinary writes still take only their existing stripe; the all-stripe barrier is limited to the rare whole-heap snapshot path.

This is deliberately not called a descriptor generation. The locks are released when `legacy_map` returns, so a subsequent source-heap descriptor copy could race with a new write. The actual generation builder must hold an equivalent barrier across map capture, descriptor copies and resource-reference capture, then retain the immutable heaps and remap upload until all submissions using them retire. The current method remains CPU metadata only and is not safe to submit.


### Legacy descriptor copy-source bounds (2026-12-04)

The descriptor-copy planner now has `source_heap_index_in(raw_base, source_heap_count)`, which checks both raw-twin base arithmetic and the final index against the declared source heap length. Tests cover the last valid descriptor, the first invalid descriptor, raw-twin boundary crossing, missing twin storage and overflow. This prevents a future generation builder from passing an out-of-range CPU descriptor handle to D3D12.

A further API constraint was confirmed during the runtime audit: the existing `HostHeap::heap` is created with `D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE`. Microsoft documents that CPU-timeline `ID3D12Device::CopyDescriptors[Simple]` requires source descriptors to come from a non-shader-visible heap. The per-thread `staged()` descriptors are CPU-visible, but are temporary scratch slots reused by threads; they are not a persistent, index-stable source heap for a whole generation. Therefore the current shader-visible host heap cannot be the CPU copy source for the legacy generation builder. The next implementation step must provide a persistent CPU-visible mirror (or another valid source strategy), keep it synchronized with every title-slot and raw-twin write, and retain the copied generation through GPU completion. No live heap generation or legacy renderer was enabled; no Windows build or GPU tests were run.


### Persistent CPU-visible descriptor mirror (2026-12-04)

The host view and sampler heaps can have a same-sized companion heap created with no shader-visible flag when `VICTORY_LEGACY_DESCRIPTOR_MIRROR=1` is set. This companion is a legal source for CPU-timeline descriptor copies; the active shader-visible heap remains the bound heap. Initialization fills both heaps with the same typed null pattern. Ordinary staged writes are copied into the CPU mirror and then the active heap; when per-thread staging is unavailable, descriptor creation writes directly into the CPU mirror and the normal `put` step copies it to the active heap. Raw twins follow the same rule, and the list-local descriptor-copy path updates both heaps from its CPU-visible scratch source. The setting is off by default, avoiding additional memory and descriptor-copy work on the current renderer.

The additional allocation is optional and failure leaves the existing renderer's original path intact. It is not yet a legacy generation: no atomic lease spans the source copy and resource-reference capture, no compact typed destination heaps are populated, no remap buffer is uploaded/bound, and no shader emitter or root signature consumes the mapping. The next step is a lock-held generation builder that copies from this mirror and captures the resources required by the copied descriptors before releasing the per-slot write barrier. No Windows build or GPU test was run for this change.


### Lock-held legacy source snapshot callback (2026-12-04)

`HostHeap::with_legacy_source` now provides the next generation-builder boundary. It acquires all title-slot `Made` stripes, builds the class/raw-twin map while those writers are excluded, clones the title slots' retained resource references, and invokes the supplied builder callback before releasing the barrier. The callback receives the persistent CPU-only source heap, its CPU start handle, the source descriptor count, the immutable map and resource clones. A generation builder must perform its descriptor copies and move the cloned resource references into the generation within that callback; returning only a map or deferring copies until after the callback would reintroduce the race.

The callback deliberately covers the title-visible slot range only; dynamically allocated slots are a separate lifetime/binding problem. The CPU mirror remains opt-in with `VICTORY_LEGACY_DESCRIPTOR_MIRROR=1`. This is a synchronization API, not yet the generation itself: no typed shader-visible destination heaps are allocated/populated, no remap upload is bound, and shaders/root signatures still use the original path. Windows compilation and GPU validation remain outstanding.


### Validated legacy descriptor generation inputs (2026-12-04)

The CPU-visible source mirror is now available to a generation-construction callback together with its descriptor increment, actual source-heap length, optional raw-twin base, coherent class/twin map and cloned resource references. The callback runs while all title-slot write stripes remain locked, so it can issue the descriptor copies before any title slot changes. Dynamic slots remain outside this title-visible snapshot by design and must be handled through their own allocation/lifetime model.

The pure planner now offers `checked_copy_plan(kind, raw_base, source_heap_count)`. It resolves every planned source index, including raw twins, and rejects the entire copy plan if any index is missing, overflows or falls outside the CPU mirror. Tests cover valid mixed SRV/twin plans and rejection of missing twin storage and truncated source heaps. This establishes safe inputs for the D3D12 generation builder; it does not yet allocate typed shader-visible heaps, initialize all shape-correct null descriptors, upload remap data, bind descriptor tables, or retain a generation on a submitted list.


### Legacy mirror activation and complete copy-plan validation (2026-12-04)

The persistent CPU-visible source mirror is now requested automatically when `VICTORY_D3D12_PATH=legacy`; it remains opt-in for Original through `VICTORY_LEGACY_DESCRIPTOR_MIRROR=1`. This avoids requiring testers to know a second internal setting once the Legacy path becomes selectable, while keeping Original's additional heap allocation disabled by default.

The generation callback now receives the optional raw-twin source-region base as well as the source heap, descriptor increment, source-heap length, coherent map and cloned resource references. `LegacyDescriptorMap::checked_copy_plan` validates every source index for a complete typed-range plan before copying, and refuses the entire plan if a raw-twin region is missing or any source index exceeds the mirror. This is still preparation, not a live generation: typed GPU heap creation, shape-correct null descriptors, remap-buffer upload, root-table binding, shader translation and submission ownership remain outstanding.


### First shader-visible legacy generation: sampler heap (2026-12-04)

The legacy descriptor work now has its first D3D12 GPU-visible generation builder for sampler heaps. It creates a shader-visible sampler heap, initializes index zero with a point/clamp sampler, validates every source slot against the CPU mirror, copies the planned sampler descriptors, and returns an owner that holds the heap plus cloned resource references. The entire build occurs while the source mirror's descriptor write barrier remains held. This builder is not yet consumed by command recording: the generation still needs to be bound on command lists and retained through their fence completion. Resource CBV/SRV/UAV generation, shader remapping, root-signature integration and mesh fallback remain outstanding. No Windows build or runtime validation was performed.


### Legacy remap GPU upload (2026-12-04)

Extended the sampler generation owner with a persistent mapped upload resource and GPU virtual address for the exact five-dword-per-source-slot remap. The remap words are materialized from the immutable `LegacyDescriptorMap` inside the same `with_legacy_source` callback as sampler descriptor copying, so source-slot writes remain excluded while both generation components are captured. The upload resource is owned by the generation object and therefore can be retained with the sampler heap. The upload is not yet bound as a root SRV or referenced by emitted shader code.

The next resource-heap step must not assume one universal null SRV/UAV descriptor is correct for every title resource: the current planner tracks CBV/SRV/UAV class, but not the SRV/UAV view dimension and format needed for shape-correct typed null descriptors. Track that shape before making the combined resource heap usable for arbitrary title shaders. Dynamic descriptors also remain outside the current title-slot snapshot.


### Combined legacy resource heap copy plan (2026-12-04)

Added `LegacyDescriptorMap::resource_copy_plan`. It consumes the checked per-class plans and `LegacyResourceHeapLayout`, translates CBV/SRV/UAV class-local destination indices to non-overlapping absolute indices in the one resource heap D3D12 can bind, retains raw-twin SRVs as separate entries, sorts by destination index and excludes the sampler class. Tests exercise mixed CBV/SRV/UAV descriptors, raw-twin source offsets, absolute destination ranges, and rejection of absent/out-of-bounds raw-twin storage.

This is a planner/API milestone, not a GPU heap generation. The next blocking requirement is shape-correct typed null descriptor handling: existing runtime helpers already know how to make null CBVs, raw buffer SRVs, dimension-matched texture SRVs and dimension-matched UAVs from a `View`, but the current generation snapshot retains only descriptor class, not the view description needed to create null descriptors for missing/wrong-class accesses. A single generic null SRV/UAV is not safe for all shader resource dimensions. Before creating/binding the resource heap, capture the needed per-slot view shape and define how shader operations select compatible null entries. Root descriptor-table integration and submission-safe generation retention also remain outstanding. No Windows build or hardware tests were run.


### Legacy null-descriptor shape model (2026-12-04)

Added `LegacyDescriptorShape` to the CPU planner. It preserves the format and D3D12 view-dimension words from explicit SRV/UAV descriptions, identifies buffer views from the buffer dimension, marks placed buffer views from their resource description, and represents absent descriptions as unknown instead of silently treating them as 2D textures. Unit coverage checks explicit buffer, texture and unknown-shape records.

This model is deliberately not yet wired into `HostHeap` slot metadata: doing so requires updating every successful descriptor write and nullification path under the same per-slot write barrier, including raw twins, CBV raw twins, deferred views and the special constant/placed record paths. Until that sidecar is coherent, the resource heap builder must remain disabled. The next safe step is to add and populate the sidecar at the single successful mirror commit point, while explicitly handling the direct CBV/UAV helper paths.


### Legacy descriptor shape sidecar capture (2026-12-04)

Added `HostHeap::legacy_shapes`, indexed by original title descriptor slot, and update it at the same successful mirror/nullification points as `legacy_kinds`. The mirror path derives the shape from the exact `View` record. Direct dynamic helper paths record the known CBV or raw-buffer UAV shape (dynamic slots are beyond the title snapshot and therefore do not enter a title-heap generation). `with_legacy_source` now holds the all-stripe write barrier while it captures the descriptor map, shape sidecar, raw-twin state and resource references, and lends the shape slice to the generation callback for its full duration.

This closes the previous gap where the builder could see a class map but not the corresponding title-slot shape metadata. It does not yet create typed null descriptors: the sidecar currently has one optional shape per source slot, while a CBV slot with a raw twin can represent two different typed views (CBV and raw SRV). The eventual heap builder must explicitly produce compatible null entries for each typed range and raw-twin lane, and must reject unknown shapes where it cannot construct a safe null. Descriptor-table shader translation, root-signature layout, command-list binding and submission retirement remain unfinished. No Windows build or GPU tests were run.


### Independent raw-twin descriptor shapes (2026-12-04)

Added `legacy_raw_shapes`, separate from the original `legacy_shapes`, because a CBV's original typed range and its raw-twin SRV have different view descriptions. The canonical raw twin is represented as `DXGI_FORMAT_R32_TYPELESS` (`39`) and `D3D12_SRV_DIMENSION_BUFFER` (`1`). The normal mirror path records this only when `twinned(view)` is true; the direct CBV helper paths record it alongside the CBV shape. Nullification clears both sidecars. `with_legacy_source` lends both arrays while holding the all-slot write barrier, keeping the two shape descriptions coherent with the raw-twin flags and source descriptor contents.

Added a unit test confirming the raw-twin shape is distinct from the original CBV shape. This is still metadata only: actual per-shape typed-null descriptor creation, combined resource-heap generation, shader remap consumption, root-table binding and submission retirement are not implemented. No build or GPU validation was run.


### Legacy resource-shape validation checkpoint (2026-12-04)

`LegacyDescriptorMap::checked_resource_shapes` validates normal and raw-twin sidecars against every planned resource copy. It rejects incomplete sidecars, unknown SRV/UAV format or dimension, invalid CBV buffer metadata, and raw-twin shapes that differ from the canonical R32_TYPELESS buffer SRV. Unit tests cover the accepted mixed CBV/SRV/UAV plus raw-twin plan and each rejection path.

This does not provide the null descriptor required when shader indexing lands on a missing or wrong-class slot: that null must match the shader operation's expected view dimension/format, which is not inferable from the source slot alone. The next integration still needs compiler-provided operation shape, typed-null entries/remap selection, GPU resource heap construction, root-table binding and submission-safe ownership. No build or hardware tests were run.


### Legacy D3D12 descriptor-shape validation (2026-12-04)

The CPU legacy resource-copy planner now rejects descriptor shapes that cannot represent the requested D3D12 view class and dimension. CBVs must be buffer-backed; SRVs must have a recognized SRV dimension (including the acceleration-structure dimension) and agree with the buffer flag; UAVs are restricted to D3D12's supported buffer, 1D, 1D-array, 2D, 2D-array and 3D dimensions. This catches malformed sidecar metadata before a future generation builder attempts descriptor creation. Unit tests cover invalid dimensions and buffer/dimension mismatches.

This is input validation only. It does not create typed-null descriptors or shader-visible resource heaps, solve operation-specific null shapes, bind descriptor tables, or retain generations through submission completion. Legacy remains disabled. No Windows build or hardware test was run.


## Legacy descriptor heap bounds

The CPU-side legacy descriptor planner now rejects a combined shader-visible
CBV/SRV/UAV heap larger than D3D12's 1,000,000-descriptor limit, in addition
to rejecting empty typed ranges and arithmetic overflow. The three typed
ranges each reserve their own null descriptor, and those null entries count
toward the limit. This is a planner guard only: it does not allocate a D3D12
heap, create compatible typed null descriptors, upload the slot-remap buffer,
or make descriptor generations safe across in-flight submissions.


## Unified legacy resource-generation planning

The legacy descriptor planner now has a single checked resource-generation
entry point. It joins the compact CBV/SRV/UAV heap layout, bounded source-heap
indices (including raw-buffer twin sources), destination heap offsets, and
per-entry view shapes into one immutable plan. If any source index, raw-twin
region, shape, or typed destination is incomplete, the entire plan is rejected
rather than returning a partial copy list.

This closes a consistency gap between the earlier independent copy-plan and
shape-validation calls. It is still CPU-side planning: the D3D12 resource heap,
typed null descriptor creation, GPU remap upload/binding, and submission
retention are not implemented by this plan.

## Full descriptor-word preservation for legacy typed nulls

The legacy descriptor shape sidecar now retains the full ten-dword SRV/UAV view description alongside format, dimension and buffer classification. The previous three-field shape was not enough to reconstruct a D3D12 descriptor safely: array extents, mip ranges, plane slices, sample counts and flags can affect descriptor validity and semantics. The planner requires complete descriptor words for SRV/UAV shapes and rejects missing descriptions. Canonical raw-buffer twins carry an explicit R32_TYPELESS buffer-SRV description; CBVs remain buffer-shaped without pretending they are SRV/UAV descriptors. This still does not solve shader-operation-specific nulls for missing or wrong-class indices, nor does it build/bind the resource heap. No Windows build or Rust tests were run.


### Shape-compatible legacy typed-null catalogue (2026-12-05)

`LegacyDescriptorMap::checked_typed_null_plan` now builds a deterministic catalogue of null entries keyed by descriptor class plus the complete `LegacyDescriptorShape`. It consumes the same validated normal/raw-twin shape plan used by resource-generation planning, deduplicates identical shapes, and assigns appended indices after the ordinary descriptors in each typed range. It returns expanded range counts and rejects a result that exceeds the D3D12 resource-heap descriptor limit. Tests cover duplicate 2D shapes sharing one entry, distinct array dimensions receiving separate entries, class separation, and a CBV's raw-twin SRV being planned independently.

This closes the CPU-side catalogue gap only. It does not infer a shader operation's expected view shape, rewrite the five-dword source-slot remap to select these null indices, create D3D12 null descriptors, allocate/bind a resource heap, or retain a generation through GPU completion. Until those pieces are connected, index zero remains the only shader fallback and the Legacy path stays unavailable. No Rust tests, Windows build, or GPU validation were run.


### Explicit shader-operation null requirements (2026-12-05)

Added `LegacyDescriptorMap::checked_typed_null_plan_with_requirements`. In addition to shapes found in the coherent host descriptor snapshot, callers can provide operation-derived `(DescriptorKind, LegacyDescriptorShape)` requirements. The planner validates each required shape against the requested class, deduplicates it against both snapshot-derived entries and other requirements, assigns a stable appended index, and validates the final per-class counts against the D3D12 heap limit. It rejects sampler requirements here because sampler null handling is separate from resource view descriptions. Regression tests cover a required texture-array null absent from the source heap, invalid dimensions, and rejection of sampler shapes.

This is the next CPU-side contract needed by shader translation: the translator must derive exact expected view shapes and pass them into the plan. It is not yet wired to DXIL operation lowering, remap generation, native null descriptor creation, or GPU generation binding. No Rust tests or Windows build were run.


### Operation-specific remaps and complete resource-generation planning (2026-12-05)

Added `checked_operation_mapping_words`, which builds a per-operation source-slot table. A source descriptor is retained only when its logical class and full `LegacyDescriptorShape` match the operation; otherwise the operation-specific typed-null index is written. Raw-twin operations read the independent raw shape and raw twin map. Inputs with incomplete sidecar lengths, samplers, invalid operation shapes, or missing typed-null entries are rejected.

Added `LegacyOperationRemapPlan`, which packs these per-operation tables into one immutable word vector, deduplicates identical contracts, exposes stable operation lookup and checked `(operation, source_slot)` indexing, and rejects invalid requests. `LegacyOperationRemapBuffer::upload` copies a validated plan into an upload-heap resource and exposes its GPU virtual address and counts; caller must retain it through all GPU submissions that read it.

Added `checked_complete_resource_generation_plan`, which first reserves all source-derived and shader-required null shapes, then computes the expanded combined resource-heap layout, then validates/captures every source copy and its absolute destination. This avoids calculating descriptor destinations before null entries have expanded the typed ranges. Regression tests cover wrong-class/shape fallback, raw-twin mapping, packed-operation deduplication and bounds, invalid requirements, expanded layout offsets, and incomplete source rejection.

Remaining integration: shader lowering must derive exact operation contracts from DXIL and load the corresponding remap slice; native resource heap creation must initialize index-zero safety descriptors and every planned null entry, copy live descriptors, create class-specific root-table handles, and retain the heap/remap/resources until submissions retire. The original renderer remains unchanged and Legacy is not enabled. No Rust tests or Windows build were run.


### DXIL heap-operation inventory and typed root-table planning (2026-12-05)

Added `HeapOperation` recording to the DXIL `Shader` emitter. Every dynamic heap handle records the exact `(sampler, nonuniform, bounded, props)` signature; identical signatures are deduplicated in first-use order. `Lowered` carries this inventory alongside the DXIL bytes. The original `props` pair is retained verbatim because it does not uniquely encode every native D3D12 view dimension/format and must not be used to fabricate a descriptor shape.

Added `LegacyHeapOperationInventory` on the GPU side to preserve and deduplicate these signatures with separate resource/sampler counts and stable operation lookup. Added `LegacyDescriptorTablePlan`, which derives disjoint CBV/SRV/UAV table bases and counts from the final combined heap layout, requires distinct caller-selected register spaces, and deliberately excludes the separate sampler heap. Added a count accessor for typed ranges.

Hardened `LegacyOperationRemapBuffer::upload`: empty plans are rejected rather than requesting a zero-byte D3D12 allocation, and word count, operation count, and byte size are checked before copying. The buffer records those sizes for future binding/bounds validation.

Tests cover exact-signature deduplication, preservation of differing props and indexing modes, stable operation IDs, typed table offsets, sampler separation, and register-space collisions. Integration remains outstanding: the lowered inventory is not yet consumed by GPU heap-generation construction; descriptor operation signatures still need a proven mapping to full view shapes, and native root tables/heap binding plus submission retirement remain unimplemented. No Rust tests or Windows build were run.

## Legacy remap-plan safety follow-up (2026-12-05)

The packed operation-remap builder now checks the complete appended range against
the 32-bit GPU word-index limit before extending the plan. It also checks that
each operation's source-slot slice remains in bounds when resolving an index.
Before GPU upload, the plan is revalidated for non-empty contents, representable
word count, complete per-operation slices, and duplicate operation contracts.
Regression coverage exercises truncated plans, duplicate entries, and out-of-range
lookups.

This closes a CPU-side bounds/integrity gap in the remap staging work. It does
**not** implement shader-side lookup, a shader-visible resource heap, native
descriptor-table binding, or submission retirement. Those remain blocking
integration tasks; no Windows build, Rust test run, or GPU validation is claimed.

## Legacy descriptor-table register-space isolation (2026-12-06)

The typed CBV/SRV/UAV table planner now has a constructor that accepts
register spaces already occupied by the shader's user-data, root-descriptor,
or static-sampler bindings. It rejects any candidate table space that collides
with those reserved spaces, in addition to rejecting collisions among the
three table classes themselves. The original constructor remains available
for callers with no pre-existing bindings to reserve.

This is root-signature planning validation only. It does not serialize or bind
a native legacy root signature, and no descriptor-table shader translation is
claimed. Regression coverage checks both rejected collisions and a valid
non-overlapping layout.


## Legacy shader operation metadata hand-off (2026-12-07)

The DXIL lowering layer already records each distinct `createHandleFromHeap`
operation, including whether it addresses the sampler heap, whether its index
is non-uniform, whether it carries a bounded-index contract, and the original
two resource-property words. Those signatures previously stopped at the
internal lowering result.

`HostShader` now exposes that inventory as `HostHeapOperation` in first-use
order. The original property words are deliberately preserved rather than
interpreted as a complete D3D12 view shape: the shape must come from the
descriptor/source metadata and operation requirements, not a guessed decode.
This gives the future legacy pipeline builder a stable hand-off point for
mapping each dynamic operation to a typed descriptor-table/remap contract.

This change does **not** rewrite the generated DXIL, lower its shader model,
bind descriptor tables, or make `Legacy` selectable. It is an explicit
metadata-transport step. Native descriptor-table integration and shader-side
index remapping remain outstanding.


## Legacy complete shader-generation contract (2026-12-07)

The CPU-side legacy planner now exposes one combined generation plan that
validates source descriptor copies, shape-compatible typed nulls, and every
operation-specific remap against the same coherent source snapshot. The
operation requests supply the exact class/shape requirements used to expand
the null catalogue; the remap builder then consumes that same catalogue.
This prevents callers from accidentally pairing a resource heap layout with
remaps built against a different set of null descriptors.

Raw-twin requests are now restricted to the canonical raw-buffer SRV contract.
A raw twin is never a CBV or UAV table entry, and a non-canonical shape is
rejected before mapping. Regression coverage checks invalid raw-twin requests
and a mixed SRV/UAV generation whose operation remaps resolve live descriptors
and incompatible slots to the correct typed nulls.

This is still CPU planning, not native heap creation or renderer activation.
The next blockers are native creation/population of the combined CBV/SRV/UAV
heap (including all null entries), a shader-side lowering pass that consumes
the operation remaps, native root-signature table serialization and command
binding, and fence-safe generation retirement. No Rust tests, Windows build,
or GPU validation were run for this change.


## Native legacy resource-heap generation (2026-12-07)

Added the first native CBV/SRV/UAV generation builder. Under the descriptor
mirror's all-slot write barrier it validates a complete source-copy plan,
creates one shader-visible combined resource heap, copies each live descriptor
from the persistent CPU-visible mirror into its checked typed-range destination,
and retains the cloned resources represented by that snapshot. It initializes
index zero in all three typed ranges and creates each appended shape-specific
null SRV/UAV from the preserved ten-dword view description, sanitizing
resource-dependent mip/slice/element ranges while preserving the view format,
dimension, buffer stride and flags; CBV nulls use a zero-address
constant-buffer view. The canonical raw-buffer twin SRV shape now preserves
the default component mapping, one-element count and D3D12 RAW flag in their
correct descriptor-word positions.

The builder returns an immutable heap generation and GPU heap handle, but it
is not yet called by pipeline construction or command recording. It does not
create/bind a root signature, upload/bind operation remaps, or retire the
generation against submission fences. The caller must retain the generation
through GPU completion. No Rust tests, Windows build, or GPU validation were
run; the native API code is source-authored but remains uncompiled here.


## Legacy shader operation-to-remap contract (2026-12-07)

Added an explicit bridge from the first-use-ordered `HostShader` heap
operation inventory to resource-remap requests. It verifies the inventory
matches the shader metadata exactly, requires an explicit descriptor
class/shape contract for every resource operation, preserves sampler
operations as separate-heap entries, and emits a stable operation-ID to
remap-ID table. DXIL property words remain opaque matching data: the bridge
does not guess format or dimension from them. A combined generation helper
now returns the resource heap/remap plan together with that operation-ID
table. Regression coverage checks stable IDs and rejects missing contracts.

The shader emitter still does not consume this table. The next shader-side
work must bind the remap upload as a root SRV, emit per-operation remap loads,
and replace dynamic heap handles with descriptor-table handles while
preserving non-uniform/waterfall semantics. Native root-signature layout and
command-list binding must be coordinated with that translation.


The shader-to-remap bridge now also validates the operation inventory against
the shader's first-use IDs and maps each resource operation to a stable packed
remap ID. Sampler operations are deliberately left for their separate heap.
This still does not change emitted shader instructions.


## Legacy descriptor-table root signature builder (2026-12-07)

Added `Host::root_signature_for_legacy` and its `LegacyRootTables` input
contract in `victory-shader`. It serializes a root signature without either
directly-indexed-heap flag, preserving stage user constants and existing root
CBV/SRV/UAV views, then adds one combined CBV/SRV/UAV descriptor-table
parameter, one separate sampler-table parameter, and a root SRV for the
immutable operation-remap upload. Descriptor ranges, offsets, register spaces,
and remap register are caller supplied; the builder rejects empty ranges,
zero-sized ranges, invalid append offsets, and a remap/root-SRV register
collision in the same register space. Static samplers remain supported.

This is the native root-signature construction layer only. No shader yet emits
the corresponding descriptor-table bindings or remap loads, and no command
list binds the returned root signature/heaps. The root signature's parameter
indices must be carried into the future pipeline binding plan. No Windows
compile or D3D12 serialization/runtime validation was run.

## Legacy operation remap word-offset bridge (2026-12-07)

The operation-ID binding plan now resolves each resource operation to the word offset of its corresponding packed source-slot remap slice. Resolution validates the packed plan, requires a one-to-one request/entry set, rejects missing contracts and leaves sampler operations as `None` for their separate generation. The returned offsets are bases only: the shader must still add a dynamic source slot after checking it against the source-count bound. A regression test covers resource/sampler/resource ordering and rejects a mismatched packed request.

This is still CPU-side planning. No shader remap load, dynamic-index bounds check in DXIL, descriptor-table handle construction, command-list binding, or submission retirement was added. No Rust tests or Windows build were run.

## Legacy shader descriptor-table handle primitive (2026-12-07)

`victory-shader` now exposes a dedicated shader-IR primitive for creating a descriptor handle through `createHandleFromBinding` (DXIL opcode 217). The caller supplies the binding's lower/upper register bounds, register space, DXIL resource class, non-uniform flag and original resource-properties annotation. Invalid static ranges and resource-class values are rejected; non-uniform use is reflected in the shader's non-uniform handle count. The method intentionally takes an already-resolved absolute register index and does not reinterpret a source heap index.

This does **not** yet emit the remap-buffer load or source-slot bounds check, nor does it connect the primitive to `Lower::handle`, pipeline construction, root-signature parameter indices or command-list descriptor-table binding. It is not used by the current shader translation path. No Rust tests, Windows build or runtime validation were run.
