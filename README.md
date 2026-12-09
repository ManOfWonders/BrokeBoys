# BrokeBoys — making VIctory work on lower-end PCs

<p align="center">
  <a href="docs/d3d12-hardware-capability-groundwork.md"><strong>📘 RECENT DEVELOPMENTS — COMPLETE CODE & PROJECT CHANGE LOG</strong></a>
</p>
<p align="center">
  <a href="https://manofwonders.github.io/BrokeBoys-Web/"><strong>🌐 VISIT MY WEBSITE</strong></a>
</p>

**🚧 EARLY-ACCESS TESTER PREVIEW:** [Release notes, changes, setup instructions, disclaimers, and tester reporting guide](docs/early-access-tester-release.md). This is a source preview, not a certified binary release; Legacy D3D12 is unfinished and unsupported.

**🧪 Tester readiness:** Read the [Tester Readiness and Field Report](docs/tester-readiness.md) before attempting a test build. Legacy D3D12 remains unavailable until implementation and validation gates pass.

<p align="center">
  <img src="docs/assets/brokeboys-mood.jpg" alt="BrokeBoys mascot mood" width="180" />
</p>

## Recent Developments

### Dynamic sampler shader-emitter routing (2026-12-09)

- Added separate sampler-remap/table binding metadata and routed dynamic sampler lowering through a dedicated checked sampler-table handle emitter. It preserves comparison-sampler properties and falls back to the sampler null descriptor for invalid indices.
- Added tests for normal/comparison sampler handles and invalid remap/table inputs; tests are authored, not executed.
- The GPU pipeline planner still rejects dynamic samplers and does not yet produce these bindings. Sampler root-table construction, sampler heap binding alongside the resource heap, and submission-safe retention remain incomplete. Legacy is still unsupported.


The complete development log is maintained in the separate **[Recent Developments document](docs/d3d12-hardware-capability-groundwork.md)**. It records the project's implementation history and every new meaningful code change, feature, fix, test, documentation update, and verification status. Check it for the detailed technical record; this main README stays focused on the project, setup, launch instructions, credits, and license.

**Latest Legacy-D3D12 groundwork (Dec 8):** the explicit generation path performs a second shader translation using compact typed descriptor-table lookups, and the legacy root/draw path preserves the original-slot `SLOT_STRIDES`/`VIEW_ADDRESSES` plus `SLOT_MEMORY` address-translation ABI. A dedicated low-priority worker now builds exact pipeline/heap/revision variants, validates the returned revision, and deduplicates requests; shader inventory and raw-twin discovery stay off the draw-recording thread. Raw-buffer twin requirements are derived from shader lowering provenance rather than caller guesses. The shader-side checked descriptor-table primitive accepts sampler class 3, and the sampler-generation builder now uploads a dense one-word-per-source-slot sampler remap (rather than the incompatible interleaved five-word record); sampler operation-plan wiring, the separate sampler root table, combined heap binding, and command-list retention remain unimplemented, so dynamic samplers are still rejected. Direct draws, compute dispatch, and indirect draw/dispatch now enqueue/poll the exact variant under the internal `VICTORY_D3D12_RENDERER=legacy` opt-in; the existing bind path validates generation freshness, binds the generation heap/root tables, and forces ordinary heaps to be restored before a later Original pipeline. **This is not the public Legacy renderer:** `VICTORY_D3D12_PATH=legacy` remains intentionally rejected, and device selection still requires the Original SM 6.6/direct-indexing contract. The internal override is only for development on an Original-capable device. Dynamic samplers, complete title-table migration, broader descriptor-shape coverage, mesh fallback, lower-shader-model DXIL emission and device selection, Windows builds/tests and GPU validation remain blockers.


BrokeBoys is a work-in-progress fork of fxceless’s fork of victory + [VIctory by Marvisak](https://github.com/Marvisak/VIctory). Our goal is to optimize VIctory so more people can run and play Grand Theft Auto 6 on lower-end computers—not just high-end gaming PCs.

We are working on reducing CPU overhead, system RAM use, and video-memory use while improving rendering and keeping the game stable. The long-term goal is to make the game accessible to as many people as possible across a wider range of PC hardware.

**Project status: IN PROGRESS.** The changes in this fork are experimental. They have not yet been validated across lower-end target PCs, and the memory/performance policies still need testing on real hardware. Do not treat this README as a claim that the game currently runs well on every PC or that a particular frame rate is guaranteed.

This repository contains no game files, code or assets. You need your own copy of the game and the files required by VIctory. BrokeBoys is an independent community project and is not affiliated with or endorsed by the game's developer or publisher.

## What we are trying to improve

- **Lower system-RAM use:** reduce large allocations, release unused caches sooner, and respond to memory pressure instead of retaining everything.
- **Lower video-memory use:** reclaim eligible idle textures sooner and avoid keeping unnecessary GPU resources resident.
- **Less CPU overhead:** make command recording, resource tracking, and submission work more efficient and use multiple CPU threads where it is safe.
- **Smoother loading and rendering:** improve shader/pipeline preparation and texture uploads to reduce avoidable stalls.
- **More hardware flexibility:** keep optional features such as ray tracing configurable and provide lower-resolution/profile options where supported.


## Project priorities

The work is ordered around the biggest blockers to making the project usable on more PCs:

1. **Legacy D3D12 compatibility** — build a real alternative to the current Shader Model 6.6/direct-indexing renderer so selected older GPUs can be supported without weakening the fast path.
2. **Rendering correctness** — investigate distant trees/signs flicker, indoor lighting transitions, late textures, pipeline stutter and frame-capture watchdog behavior.
3. **RAM and VRAM use** — reduce unnecessary retention and respond to memory pressure without releasing resources still used by the GPU.
4. **CPU and loading performance** — improve command recording, submission, shader preparation and texture streaming.

The internal `VICTORY_D3D12_RENDERER=legacy` switch is a development-only experiment that asks draw recording to request a generation-specific variant while the device still passes the Original renderer's capability gate. It does not enable older adapters and is not part of the tester instructions. The public `VICTORY_D3D12_PATH=legacy` selection remains fail-closed.
 
The legacy renderer is a major compatibility goal, but it is **not finished**. The current `Legacy` selector exits with an unsupported message; the existing `Auto` and `Original` paths still require their current D3D12 features. No older GPU family is claimed as supported yet.


## Legacy D3D12 compatibility work

Older-GPU compatibility is being developed as a separate renderer path, not as a relaxed
feature check. The current renderer still requires Shader Model 6.6, directly indexed
descriptor heaps and mesh-shader support where mesh pipelines are used. The reserved
`Legacy` selection remains unsupported until a real alternate shader/binding path and
mesh fallback are implemented.

The implementation order is descriptor-table binding, a legacy shader-model emitter, then
a limited compute-generated vertex/index fallback for supported mesh workloads. The design
must preserve dynamic descriptor indexing, resource kinds, null slots, raw-buffer views,
resource lifetime and in-flight GPU synchronization. Unsupported shader or mesh features
must be rejected rather than approximated.

- Added a CPU-side compact typed-range planner in `crates/victory-gpu/src/descriptor/legacy.rs`. It assigns separate CBV/SRV/UAV/sampler indices, reserves index zero as each range's typed null, and resolves missing or mismatched classes to null. The host mirror records each title slot's logical class and whether its raw-buffer twin was actually made. The planner now emits a five-dword-per-slot remap layout (CBV, ordinary SRV, UAV, sampler, raw-twin SRV), with raw twins receiving distinct SRV indices rather than aliasing the title's original view.

- Connected classification and raw-twin tracking to `HostHeap::mirror` and `HostHeap::legacy_map()`. This was the initial CPU-side stage; later work added compact shader-visible D3D12 resource generations, GPU remap uploads, an explicit second-pass shader translation, generation-specific PSOs, and command-list retention. Those pieces are now reachable through a dedicated low-priority, generation-keyed worker and direct/indirect draw/dispatch selection behind the internal `VICTORY_D3D12_RENDERER=legacy` development opt-in. The public `VICTORY_D3D12_PATH=legacy` launcher path remains disabled.

See [the legacy D3D12 compatibility plan and tester matrix](docs/legacy-d3d12-compatibility.md)
for the source audit, automated-check plan, target GPU generations and a copyable tester
report template. The listed GPU models are test targets, not confirmed compatibility claims.

The legacy descriptor planner also enforces D3D12's 1,000,000-descriptor limit for the combined CBV/SRV/UAV heap, counting each typed-null entry. This limit check began as CPU-side planning. Later work added the atomic D3D12 resource-generation builder, compact descriptor copies, remap uploads, second-pass shader binding, and generation-aware command-list binding. Dynamic samplers, complete title-table migration, broader shape support and lower-shader-model device selection are still unfinished.

Operation-remap planning now validates that every packed operation slice fits the 32-bit GPU word-index space, and rechecks slice bounds and duplicate operation contracts before upload. Malformed or truncated plans are rejected instead of being exposed to a shader. This was an intermediate planner/upload milestone. The current experimental path consumes the operation map in the second shader translation and creates the generation-owned resource heap; the remaining gaps are listed in the latest status above.

The typed descriptor-table planner can also reserve register spaces already used by user data, root descriptors, or static samplers, rejecting conflicts before root-signature construction. Native root-signature serialization and actual table binding are still outstanding.

The shader translation boundary carries each lowered dynamic descriptor-heap operation into `HostShader` as `HostHeapOperation`, preserving sampler/resource class, non-uniform and bounded-index flags, and the original two DXIL resource-property words. The explicit legacy-generation path consumes this inventory in a second translation pass: dynamic resource handles are rewritten to checked compact typed descriptor-table lookups, with invalid source slots and out-of-range mappings selecting a shape-compatible typed null. The operation inventory is now consumed by the dedicated legacy variant worker and draw/dispatch selector under the internal development opt-in. The complete pipeline operation plan now preserves sampler-operation offsets separately from resource-remap offsets and validates that the two namespaces cannot overlap; sampler bindings and command-list binding are still not implemented. Dynamic sampler runtime support, title descriptor-table migration, heterogeneous shape resolution, broader shader coverage and old-adapter device selection remain incomplete.

## Current status

The project is actively being optimized. Some changes are already in the source and launch options; others remain experimental or need runtime validation. **Lower-end hardware validation is still untested and remains in progress.** We will update this README as changes are verified.

### Renderer patches (experimental; off by default)

| Switch | What it does |
|---|---|
| `VICTORY_PORT_CONSTANTS=1` | Lets the card read the title's constants heap where the title writes it, avoiding the usual upload/fill path |
| `VICTORY_PORT_DESCRIPTORS=1` | Tracks title descriptor-table writes (with byte checks) instead of repeatedly scanning the full table |
| `VICTORY_PORT_CBV=1` | Lets translated shaders read constant buffers in place as raw bytes, avoiding repeated fills |
| `VICTORY_PORT_GUARD=1` | Shares write-guard coordination between faults and refreshes, tracks claims by 64 KiB block, and moves submission planning alongside that work |
| `VICTORY_PORT_JOURNAL=1` | Collects heap records at submission and splits journal tracking into independently locked parts |

### Other switches

| Switch | What it does |
|---|---|
| `--console series-s` | The Series S profile: 1080p output and a softer picture |
| `VICTORY_OUTPUT=1920x1080` | The title renders to that output size itself (Series X profile) |
| `VICTORY_FRAME_INTERVAL_MS=16.667` | Lets the title go above 30 fps (menus and videos reach 60; the game's clock stays right) |
| `VICTORY_AMBIENT_SETTLE` | Indoor-light transition response (default `250,3,1`; set the third value to `0` for the previous uncapped transition) |
| `VICTORY_HEAP_FIRST_LANE` (0 or 1) | AMD pixel-shader descriptor-index workaround (default auto-enabled on AMD; override only for controlled diagnosis) |
| `VICTORY_TEXTURE_STORE=1` | Converted textures kept between runs (about 8 ms a frame for now: off) |
| `VICTORY_RESIDENCY=1` | Enables once-per-second system-RAM/commit-pressure checks; on PCs with 32 GB RAM or less, uses the smaller-PC budgets and releases idle scratch/staging memory under pressure |
| `VICTORY_KBM_GTA=1` | Optional GTA V PC-style keyboard and mouse mapping on the stand-in pad: `F2` or `` ` `` (`~`) toggles mouse-look and auto-hides the cursor while locked (`Esc`/`P`/focus loss unlocks and restores it), LMB/RMB = RT/LT, MMB/`C` = R3, `Shift` = A, `Space` = X, `R` = B, `F` = Y, `Tab` = LB, `Q` = RB, `Ctrl` = L3, `E` = D-pad Right, `V` = View. Tune with `VICTORY_MOUSE_SENS` (default `1.0`) and `VICTORY_MOUSE_INVERT_Y=1` (or pass via `scripts\play.ps1 -More @{VICTORY_KBM_GTA='1'}`) |

## Known issues and work still in progress

- **Distant trees, signs and far objects:** a targeted indirect-draw budget fix is implemented in `crates/victory-gpu/src/indirect.rs`. It skips an oversized record without suppressing later draws in the same list. This is a plausible fix for the flicker, but it is **awaiting in-game tester confirmation** and remains an open issue until verified.
- Lighting is too bright or too dark after walking indoors, until the title has
  run for a while; rooms with little direct light are too dark without `-RayTracing`.
- Textures of what just came into view appear late while the title streams.
- The first run of a new build stutters while the driver makes pipelines
  (`victory warm` makes them ahead).
- Recording a frame in the world makes the title's own watchdog end it.

## Memory optimization work

Memory reduction is a major focus of BrokeBoys. The following controls and source changes are included in this fork:

- `VICTORY_RESIDENCY=1` enables periodic system-RAM and commit-pressure checks. It is opt-in and off by default.
- On systems with 32 GiB of RAM or less, the smaller-PC policy limits idle scratch retention, reduces the empty staging-pool allowance under pressure, and throttles texture prefetch as memory headroom falls.
- Unused staging/cache allocations on smaller hosts can be released after a shorter idle period.
- On GPUs with 12 GiB or less, eligible idle title-filled textures begin reclaiming sooner as local video-memory use rises.
- When RAM pressure rises on a host with 32 GiB or less and `VICTORY_RESIDENCY=1` is enabled, the policy targets up to 512 MiB of idle title-memory window copies (and a smaller target at critical pressure). Copies still referenced by command lists or descriptor slots are protected.
- The diagnostics options below can report host-memory, texture-copy, and card-accounting information to help identify what is using memory.

These policies trade some caching for lower memory retention. A resource may need to be recreated or copied again when used later, which can affect stutter or frame time. **The size of any real-world RAM/VRAM reduction is not yet established on lower-end PCs.** We need Windows builds and repeatable in-game tests before claiming measured improvements.

For a memory investigation, use a diagnostics build and capture the host-memory and texture-copy accounting lines in the log:

```powershell
scripts\play.ps1 -Exe <path of your copy's executable> -Build diag -More @{VICTORY_RESIDENCY='1'; VICTORY_MEMORY_MAP='1'; VICTORY_CARD_ACCOUNTING='1'}
```

The accounting switches can add diagnostic work. Compare the same scene and play time between runs; see [the memory root-cause audit](docs/findings.md).

## How to run it

You need Windows 10/11 x64, a CPU with AVX2, a Direct3D 12 GPU with shader
model 6.6 and mesh shaders, Rust (the toolchain is pinned), the MSVC build
tools, and your own dump of the title.

```powershell
git clone https://github.com/ManOfWonders/BrokeBoys.git
cd BrokeBoys
copy victory.example.toml victory.toml      # then set your paths, outside this folder
cargo build --locked --profile diag -p victory --features diagnostics
scripts\play.ps1 -Exe <path of your copy's executable> -More @{VICTORY_RESIDENCY='1'}
# Choose the renderer path explicitly when needed:
scripts\play.ps1 -Exe <path> -D3D12Path Original
```

The launch example enables the smaller-PC memory policy; omit
`-More @{VICTORY_RESIDENCY='1'}` on a system where you want the default memory
policy. The launcher requests light device removal diagnostics (DRED) by default
with `-Build diag`. DRED requires `--features diagnostics`. For a release binary
built with that feature, request DRED with
`-Build release -More @{VICTORY_D3D12_DRED='light'}`.

`scripts\play.ps1 -Safe` leaves out the newest, faster ways; try it first when
something is wrong. `-RayTracing` turns the title's ray-traced indirect light on.

For PC FSR 4.1.2, set `[paths].fidelityfx_dir` in `victory.toml` or
`VICTORY_FIDELITYFX_DIR` to the folder containing AMD's signed
`amd_fidelityfx_upscaler_dx12.dll`. Use the DirectX 12 upscaler in
`Kits/FidelityFX/signedbin`. [AMD FSR SDK 2.4.0](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/tree/v2.4.0/Kits/FidelityFX/signedbin)

`scripts\play.ps1 -Exe <path> -Fsr4K quality` selects 2560×1440 input for
the retail 1.0.2.1 Series X 4K SDR profile. `balanced` selects 2258×1270
and `performance` selects 1920×1080. All three output 3840×2160. With
`victory run` directly, set `VICTORY_FSR_4K` to the preset name.
AMD's SDK offers FSR 4.1.2 for some cards only. Where it does not, the
newest FSR 3.1 it offers is used in its place and the log says so; its
picture differs from FSR 4's. Where it offers neither, the run stops
before the title starts and names the versions that were offered.
The log reports the provider at context creation and the actual input and
output sizes at the first successful temporal dispatch. The title profile
and PC FidelityFX bridge were ported from [DexNom/VIctory](https://github.com/DexNom/VIctory/commit/ab34a8b21477c94da2a6cf07249138e8bc84602e).

On a hybrid-graphics PC, the runtime and offline pipeline checks prefer a
high-performance adapter with Shader Model 6.6. The runtime logs its adapter
name, PCI vendor and device IDs, and dedicated VRAM. Set
`VICTORY_D3D12_ADAPTER` to a zero-based DXGI index or part of the adapter's
name to select it explicitly. With the launcher, pass
`-More @{VICTORY_D3D12_ADAPTER='NVIDIA'}`.

The runtime records the selected device's shader model, mesh-shader tier,
and wave-lane range in one capability snapshot. Explicit adapter selection and
the default-adapter fallback both check for Shader Model 6.6 before using the
current renderer, so an older adapter fails early with a clear explanation
rather than failing later during pipeline creation. The current translated-
shader and descriptor-heap paths still require Shader Model 6.6, and mesh-shader
pipelines still require mesh-shader support. Older-GPU compatibility is in
progress; no legacy fallback is available yet.

The launcher exposes `-D3D12Path Auto|Original|Legacy` (also available as
`VICTORY_D3D12_PATH=auto|original|legacy` through `-More`). `Auto` uses the
current automatic high-performance selection; `Original` explicitly requests
the existing high-performance path. `Legacy` is reserved and currently exits
with a clear unsupported message because the older-GPU shader, descriptor-table,
and mesh fallbacks are not implemented yet. A manual selection never bypasses
the device's actual feature requirements.

Before the first run, ahead of time (both can be stopped and go on later):

```powershell
target\diag\victory.exe shaders <the shader archives>   # every shader translated, minutes
target\diag\victory.exe warm --used                     # pipelines earlier runs drew with, for a new driver or build
```

Commands, debugging switches and upstream's own description:
[docs/README-fxceless.md](docs/README-fxceless.md). Every `VICTORY_...` switch is
described in a comment where it is read.

## What this fork adds to VIctory

The following are the main implementation areas this fork works on or carries forward. Some ideas and components come from upstream VIctory and other credited community forks; see [Credits](#credits) and [docs/findings.md](docs/findings.md) for attribution and technical details. This list describes included work, not a claim that every item is finished or fully tested on lower-end hardware.

- **List calls are written down, not carried out, on the title's threads**
  (`VICTORY_THIN`): eight threads of ours translate them.
- **Submissions are prepared by a thread of ours and joined**
  (`VICTORY_ASYNC_SUBMIT`, `VICTORY_JOIN_PARTS`), with what can be spread over
  threads spread: refreshes, compares (AVX2), descriptor records, landings.
- **What shaders wrote comes back beside the write guards**, by the dwords that
  changed, on a thread of its own (`VICTORY_RELAY`, `VICTORY_LAND`).
- **Buffer fills that need bytes still on the card are done on the card**
  (`VICTORY_CARD_STEPS`) instead of waiting for it.
- **The title's writes are caught more cheaply**: one view opened at a fault,
  blocks that rest, places in the title's code that look before they write.
- **Textures go up on a copy queue of their own** and a slot shows one only after
  its upload ran, which also ended a device loss that came every 15 minutes or so.
- **Boats float**: textures that shaders write and the title's CPU reads go back
  to title memory (from fxceless and Geckomacabre, on by default here).
- **Frame record and replay** with per-pass times and shader variants compared
  turn by turn ([docs/replay.md](docs/replay.md)).
- **Memory-pressure handling for smaller PCs** (`VICTORY_RESIDENCY`): periodic RAM/commit checks, smaller scratch and staging retention targets, texture-prefetch throttling, and earlier cleanup of eligible idle resources.
- **Idle title-memory window budgeting:** on smaller hosts with the residency policy enabled, idle copies are limited during RAM pressure while copies still referenced by GPU work remain protected.
- **Small-GPU texture residency policy:** eligible idle title-filled textures are considered for reclamation earlier on GPUs with 12 GiB or less.
- **Memory diagnostics:** optional memory-map and card-accounting switches help investigate host RAM and GPU-resource usage.
- **Indirect draw safety:** oversized records are skipped individually by default so one bad record does not suppress later world draws; `VICTORY_INDIRECT_REST=1` restores fail-stop behavior.


## D3D12 hardware paths

Older-GPU compatibility is being developed as a separate capability-selected path,
not by weakening the existing high-performance renderer. The launcher exposes
`-D3D12Path Auto|Original|Legacy` (also available as
`VICTORY_D3D12_PATH=auto|original|legacy`). `Auto` follows the current
capability checks; `Original` explicitly requests the existing high-performance
path; `Legacy` currently exits with a clear unsupported message.

The original path keeps Shader Model 6.6, directly indexed descriptor heaps and
mesh shaders. The proposed mesh fallback for older adapters is to lower supported
mesh workloads into compute shaders that write ordinary vertex/index buffers,
then issue conventional indirect draws. This is more general than pretending a
mesh shader is a vertex or geometry shader: mesh workgroups can generate and cull
geometry dynamically. The lowering must preserve group semantics, payloads,
primitive and vertex outputs, resource access and synchronization. Workloads that
cannot be translated correctly must remain unsupported on the legacy path.

The legacy path also needs its own lower shader-model output and descriptor-table
resource binding. None of those fallback pieces is complete yet, and no older GPU
family is claimed as supported. A manual path choice never bypasses real feature
requirements. The two paths will be tested independently so the original path
does not take a compatibility penalty on newer GPUs.

## Renderer feature requirements and what each option means

The current renderer is the **Original / high-performance D3D12 path**. It was written around modern D3D12 features. The compatibility work is intended to add a second implementation for older GPUs; it is not a switch that makes the current shaders run on older hardware.

| Feature | What it means | Is it required? |
|---|---|---|
| **Direct3D 12** | The Windows graphics API used to submit rendering work to the GPU. | Yes, for this project. |
| **Shader Model 6.6 (SM 6.6)** | The shader instruction/feature level targeted by the current translated shaders. It includes the shader-side support used by directly indexed descriptor heaps. | Yes, for the current Original path. Merely changing the reported shader-model number to 6.0/6.5 would not convert the shaders. |
| **Directly indexed descriptor heaps** | Lets shaders look up resources and samplers by index in large shader-visible descriptor heaps. This is part of the current resource-binding design. | Yes, for the current shader path. A real Legacy path needs descriptor tables and compatible shader code instead. |
| **Mesh shaders** | A modern programmable geometry stage that can create groups of vertices and primitives without the traditional vertex-input pipeline. | Required by mesh-shader pipelines that the current renderer uses. The device must expose a mesh-shader tier; SM 6.6 by itself does not guarantee mesh-shader support. |
| **Wave operations / wave-lane range** | Lets groups of GPU shader lanes cooperate using wave-level operations. The runtime records the adapter's supported lane range and uses it for feature decisions. | Queried as a capability; it is not the same requirement as SM 6.6 or mesh-shader support. |
| **Ray tracing** | The title's ray-traced indirect-lighting option, enabled with `-RayTracing`. | Optional. It is not needed to start the normal renderer, but it can improve indirect lighting in dark interiors. |

### Choosing a renderer

Use the launcher option:

```powershell
scripts\play.ps1 -Exe <path-to-your-executable> -D3D12Path Auto
scripts\play.ps1 -Exe <path-to-your-executable> -D3D12Path Original
scripts\play.ps1 -Exe <path-to-your-executable> -D3D12Path Legacy
```

The same setting can be passed as `VICTORY_D3D12_PATH=auto|original|legacy`.

- **Auto** (default): uses the current capability-checked path. It does not currently switch to a working older-GPU renderer.
- **Original**: explicitly requests the existing high-performance path. It still requires SM 6.6 and the features used by the pipelines it creates.
- **Legacy**: reserved for the future compatibility renderer. It currently stops with an unsupported error. It does not silently turn off mesh shaders, lower the shader model, or fake support.

The runtime checks capabilities on the selected D3D12 device and logs the shader model, mesh-shader tier and wave-lane range. It keeps the result per device, rather than reusing a result from another adapter. A device that does not expose SM 6.6 is rejected before the current shader path is used. Mesh-shader availability is checked separately before mesh pipelines are used.

**Do all parts of the project need SM 6.6 and mesh shaders? No.** The capability-query code, launcher, memory management, diagnostics and many ordinary D3D12 operations do not inherently need mesh shaders. The restriction comes from the current translated-shader/resource-binding design and the mesh-shader pipelines used by the Original renderer. A separate Legacy implementation can use lower shader models and conventional graphics pipelines, but it must also replace directly indexed heap access and correctly lower supported mesh workloads. Those replacements are not implemented yet.

### What a real Legacy renderer still needs

1. **Lower shader-model generation:** emit shader code compatible with the actual shader model reported by the adapter, rather than generating SM 6.6 code and changing only a feature check.
2. **Descriptor-table resource binding:** replace direct heap indexing and `createHandleFromHeap`-style access with descriptor tables, typed ranges and correct resource/sampler index mapping and lifetime tracking.
3. **Mesh-workload fallback:** translate supported mesh workloads into compute work that writes conventional vertex/index buffers, then draw those buffers through ordinary indirect graphics pipelines. Preserve workgroup behavior, payloads, shared memory, barriers, generated vertices/primitives, culling and synchronization. Workloads that cannot be represented correctly must remain unsupported.
4. **Capability-based selection and clear errors:** Auto must select only a path whose complete requirements are satisfied; manual selection must never bypass a missing feature.
5. **Separate validation:** test the Original and Legacy paths independently on representative GPUs and drivers before claiming support.

The proposed compute-to-vertex/index fallback is a design direction, not code that is already working. In particular, an RX 5700 XT, RTX 20-series card or any GTX model is **not yet confirmed supported** by this unfinished path.

### Source-code map for the recent work

| File / area | What the code does |
|---|---|
| `crates/victory-gpu/src/host.rs` | Queries and stores per-device D3D12 capabilities (shader model, mesh tier and wave-lane range); logs them; makes mesh/wave decisions from that device's results. Also contains the host-side memory and residency policies described above. |
| `crates/victory-shader/src/emit/host.rs` | Reads the renderer-path selection, checks the Original path's SM 6.6 requirement, and returns a clear unsupported error for the unimplemented Legacy path. |
| `scripts/play.ps1` | Exposes `-D3D12Path Auto|Original|Legacy`, passes it to the runtime, and applies the launcher's other documented settings. |
| `crates/victory-gpu/src/indirect.rs` | Skips an indirect draw record that exceeds the remaining list budget without suppressing every later record; `VICTORY_INDIRECT_REST=1` restores the previous fail-stop behavior. |
| `crates/victory-gpu/src/ambient.rs` | Parses `VICTORY_AMBIENT_SETTLE` and bounds abrupt ambient-light transition behavior; the default is `250,3,1`. |
| `crates/victory-gpu/src/capture.rs` | Copies readback pixels into CPU-owned image data, then queues PNG compression and disk writes on a bounded background worker. The GPU readback wait still exists. |
| `crates/victory-gpu/src/texture.rs`, `texture/ahead.rs`, `texlate.rs` | Track texture staging, pre-upload behavior and timing buckets used to separate memory-arrival, visibility, detiling/upload and mip-level delays. More aggressive prefetch is intentionally not enabled without measurements. |
| `crates/victory-gpu/src/pipeline/make.rs` and the `victory warm --used` workflow | Create pipelines on workers and prewarm pipelines recorded as used by a prior run. A new build or driver can change the pipeline set/fingerprint, so it must be warmed again. |
| `crates/victory-gpu/src/pool.rs` and related residency code | Apply smaller-PC scratch/staging retention limits and memory-pressure responses when `VICTORY_RESIDENCY=1` is enabled. |
| `docs/findings.md` | Holds the deeper source audit, memory observations, compatibility design, rendering investigations and caveats behind the shorter README summaries. |

The file list describes the recent changes and the main code locations, not every line of the upstream VIctory codebase. Existing switches remain documented near the code that reads them; the upstream command/reference guide is linked above.

### Renderer selection and feature requirements (important)

The renderer selector is **not** a stand-alone mesh-shader on/off switch. It selects a D3D12 implementation path. Mesh shaders, Shader Model 6.6, descriptor indexing and wave operations are separate hardware/runtime capabilities that the selected path must actually support.

| Setting / capability | What it means in this codebase |
|---|---|
| `-D3D12Path Auto` / `VICTORY_D3D12_PATH=auto` | Current default. At present it uses the existing high-performance renderer; it does **not** switch to a working legacy renderer because that renderer has not been implemented. |
| `-D3D12Path Original` / `VICTORY_D3D12_PATH=original` | Explicitly requests the existing high-performance renderer. It still requires the real device/runtime features below. |
| `-D3D12Path Legacy` / `VICTORY_D3D12_PATH=legacy` | Reserved for the future compatibility renderer. It deliberately exits with an unsupported error today; it does not enable older GPUs. |
| Shader Model 6.6 | Required by the current translated-shader output. The current path uses shader features and dynamic heap handles that cannot be made compatible by merely changing the reported minimum shader model. |
| Mesh Shader Tier | Required for pipelines that use mesh shaders. The runtime queries the actual tier; it must not assume mesh-shader support from a GPU name or series. |
| Directly indexed CBV/SRV/UAV and sampler heaps | Required by the current root signatures and translated shaders. These let shaders index descriptor heaps directly. The legacy path needs a different descriptor-table binding implementation. |
| Wave-lane minimum/maximum | Reports the wave sizes the device supports. The translator uses this information for wave-size-sensitive shader decisions; it is not the same thing as mesh-shader support. |

**How to choose the current renderer:**

```powershell
# Current automatic selection (same implemented high-performance path today)
scripts\play.ps1 -Exe <path> -D3D12Path Auto

# Explicitly request the existing SM 6.6 / direct-indexing renderer
scripts\play.ps1 -Exe <path> -D3D12Path Original

# Reserved: prints an unsupported message until the legacy renderer exists
scripts\play.ps1 -Exe <path> -D3D12Path Legacy
```

You can also set `VICTORY_D3D12_PATH=auto|original|legacy` through
`-More @{...}` or directly in the environment. The PowerShell launcher
accepts only `Auto`, `Original` or `Legacy`. An explicit choice never
pretends a missing feature exists.

### Legacy renderer implementation status (2026-12-04)

The first runtime-side improvement is now implemented: before the original
renderer accepts a hardware device, it checks both Shader Model 6.6 and
whether the active D3D12 runtime can serialize a root signature with the
directly indexed CBV/SRV/UAV and sampler heap flags. This moves a known
Windows-runtime incompatibility from first pipeline creation to device
selection and gives a clearer error that identifies the missing legacy path.

This is **not yet the legacy renderer**. The current shader emitter still
generates SM 6.6 DXIL using `createHandleFromHeap`, and the runtime still
creates root signatures with directly indexed heaps. No SM 6.0/6.2/6.5
shader-emission mode, descriptor-table remapping, or mesh-shader fallback has
been enabled. `Auto` and `Original` therefore remain on the original path;
`Legacy` continues to fail explicitly. This guard must not be mistaken for
support on RX 5700 XT, RTX 20-series or GTX hardware.

### What code implements these checks

| Source file | What it does | Why it is needed |
|---|---|---|
| `crates/victory-shader/src/emit/host.rs` | Reads the path selection, creates/selects the D3D12 device, checks Shader Model 6.6, and returns a clear unsupported error for `Legacy`. | Prevents the current shader emitter and root-signature layout from being sent to a device that cannot support them. |
| `crates/victory-gpu/src/host.rs` | Queries and stores a per-device capability snapshot: shader model, mesh-shader tier and wave-lane range. Mesh-shader and wave32 decisions use the selected device's results. | Avoids guessing from adapter names and avoids accidentally reusing another device's capability result. |
| `scripts/play.ps1` | Exposes `-D3D12Path Auto|Original|Legacy` and passes the selected value as `VICTORY_D3D12_PATH`. | Gives the user a manual selection control while keeping the runtime as the authority on real support. |
| `crates/victory-shader/src/emit/` and translated shader/pipeline code | Emits the current shader model, uses directly indexed resource/sampler heaps, and creates the pipeline types required by translated programs. | These pieces are why the current path has real SM 6.6, descriptor-indexing and mesh-pipeline requirements. |

These pieces belong together: the launcher option, device checks, capability
queries and pipeline requirements serve different jobs. Removing one check
would not create compatibility; it would only let unsupported work fail later
or produce incorrect output. The capability snapshot is groundwork, not a
complete legacy implementation.

### What remains to make Legacy real

1. Add a separate shader-emission mode targeting the shader model actually
   supported by the selected adapter.
2. Replace direct heap indexing with descriptor tables while preserving
   dynamic/non-uniform indexing, sampler selection, descriptor bounds and
   resource lifetimes.
3. Implement and validate a mesh-workload fallback. The proposed direction is
   compute-shader lowering that writes ordinary vertex/index buffers followed
   by conventional indirect draws, but only for mesh workloads whose group
   behavior, payloads, synchronization, culling and outputs can be preserved.
4. Select the legacy path automatically only when every feature needed by the
   workload has a working fallback, and retain the manual selector for
   troubleshooting.
5. Validate on actual RX 5700 XT, RTX 20-series and individually selected GTX
   models. None of those families is currently certified by this unfinished
   path.

## Rendering issues under investigation

The first targeted source change addresses one plausible cause of distant
trees/signs/far-geometry flicker: an oversized indirect record used to consume
the remainder of a command list's draw budget, making later draws in that list
empty. The default now skips only that record while retaining the hard list
budget; set `VICTORY_INDIRECT_REST=1` to restore the previous behavior. This
still needs in-game confirmation.

Indoor-light transitions now default to
`VICTORY_AMBIENT_SETTLE=250,3,1`: large changes in estimated scene light are
followed immediately, and stale title probe history is capped for one second
before the cap eases back. Set the third value to `0` to restore the old
uncapped behavior. This helps abrupt room transitions but cannot recreate
off-screen indirect light that the screen-space estimate never sees.

Texture streaming still needs its existing timing buckets used to identify
whether memory arrival, detiling/upload, or visibility is the bottleneck.
Pipeline workers and `victory warm --used` reduce first-use compilation but
need coverage checked after each build. Frame capture still needs a completed
GPU readback, but PNG compression and disk writes now run on a bounded
background worker. If its two-image queue is full, the newest capture is
dropped with a warning rather than stalling the title to encode it. This
reduces present-thread CPU work but does not remove the GPU wait or prove the
watchdog issue fixed. The investigation and next steps are in
[docs/findings.md](docs/findings.md).

## Recent development summary

The complete development inventory for 2026-11-28 through 2026-12-04 has been moved into the dedicated [Recent Developments](docs/d3d12-hardware-capability-groundwork.md#recent-developments) section of the D3D12 hardware capability and legacy renderer document. The main README keeps the project overview, launch guidance, credits and license.

## Credits

This is a tree of other people's work with more on top. The history is kept, and
commits taken from elsewhere name the commit and its author.

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors: the loader, the runtime services, the Direct3D 12 back end and
  the shader recompiler.
- **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)**: the fork
  this one started from, and the people whose pull requests it carries.
- **[DexNom/VIctory](https://github.com/DexNom/VIctory)**: ray tracing fixes,
  cube gradients, sparse textures.
- **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**:
  the ambient light idea, pipeline workers, and work by romainhedouin.
- **[FQY55kai/ZJOU-VICTORY](https://github.com/FQY55kai/ZJOU-VICTORY)**.
- **[myokex/victory-amd](https://github.com/myokex/victory-amd)**: the guard over
  every view of a page (with Spexivus, joroyt and tightfall), and Joshua Odom's
  reads into title memory.
- **Geckomacabre** and **cxy0072019-sketch**: the texture read-back.
- **[XCL](https://github.com/ivall/xcl)** (GPL-2.0-only) was read for how the same
  title behaves under another layer; no code of it is here.
- This fork's changes were made with [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later, as VIctory. See [LICENSE](LICENSE); the one file that is not
covered is named in [docs/asset-policy.md](docs/asset-policy.md).
