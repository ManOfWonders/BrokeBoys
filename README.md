# BrokeBoys — making VIctory work on lower-end PCs

<p align="center">
  <img src="docs/assets/brokeboys-mood.jpg" alt="BrokeBoys mascot mood" width="180" />
</p>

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

- Connected classification and raw-twin tracking to `HostHeap::mirror` and `HostHeap::legacy_map()`. This remains an immutable CPU snapshot only: compact shader-visible D3D12 heaps, GPU mapping-buffer allocation/upload, shader-side remapping and submission-retained GPU generations are not implemented yet.

See [the legacy D3D12 compatibility plan and tester matrix](docs/legacy-d3d12-compatibility.md)
for the source audit, automated-check plan, target GPU generations and a copyable tester
report template. The listed GPU models are test targets, not confirmed compatibility claims.

The legacy descriptor planner also enforces D3D12's 1,000,000-descriptor limit for the combined CBV/SRV/UAV heap, counting each typed-null entry. This is a CPU-side safety check, not an implemented legacy renderer. It now also produces a single checked resource-generation plan joining bounded source copies, compact destination offsets, raw twins, and view shapes; actual D3D12 heap creation and shader binding remain unfinished.

Operation-remap planning now validates that every packed operation slice fits the 32-bit GPU word-index space, and rechecks slice bounds and duplicate operation contracts before upload. Malformed or truncated plans are rejected instead of being exposed to a shader. This is a planner/upload safety improvement only; it does not yet connect DXIL operations to remap lookups or create the legacy resource heap.

The typed descriptor-table planner can also reserve register spaces already used by user data, root descriptors, or static samplers, rejecting conflicts before root-signature construction. Native root-signature serialization and actual table binding are still outstanding.

The shader translation boundary now carries each lowered dynamic descriptor-heap operation into `HostShader` as `HostHeapOperation`, preserving sampler/resource class, non-uniform and bounded-index flags, and the original two DXIL resource-property words. This closes the metadata hand-off gap without guessing a native descriptor format from incomplete DXIL properties. It is metadata transport only: the emitted DXIL still uses the original SM 6.6 heap operations, and no legacy remap lookup or descriptor-table rewrite is active yet.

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

## Recent development: complete work inventory (2026-11-28 to 2026-12-04)

This section records the work carried out during the recent BrokeBoys optimization and compatibility pass. It distinguishes implemented source changes from design work and items that still need a Windows build or a real game session.

### Project direction and documentation

- Reworked this README around the actual purpose of the fork: reduce CPU overhead, system RAM and VRAM use, improve rendering/loading, and widen hardware compatibility while keeping the existing fast renderer intact.
- Kept the Windows setup steps, pinned Rust/MSVC build instructions, launcher examples, diagnostics/DRED options, safe mode, ray-tracing switch, FSR setup, hybrid-adapter selection, shader translation and pipeline-warm commands.
- Removed old benchmark claims from the README and made clear that measurements from a high-end reference PC are not evidence of lower-end performance.
- Added and expanded `docs/findings.md` with memory root-cause notes, compatibility design, and the rendering-issue investigation. The detailed attribution and upstream history remain in the project documentation.

### System RAM, commit pressure and VRAM

- Added the opt-in `VICTORY_RESIDENCY=1` policy for periodic system-RAM and commit-pressure checks. On hosts with 32 GiB RAM or less, it selects smaller-PC retention targets; it is not enabled by default.
- On smaller hosts using that policy, idle scratch retention is reduced from a 1 GiB allowance to 128 MiB, and empty staging-pool retention is reduced as memory pressure rises. At critical commit pressure, the staging spare target can fall to zero.
- Throttled texture prefetch under memory pressure instead of allowing prefetch to compete without limits with the game and operating system.
- Shortened the idle timeout for unused staging/cache entries on smaller hosts with residency enabled.
- On GPUs with 12 GiB or less of local memory, eligible idle title-filled textures begin reclamation earlier as local-memory use rises.
- Added a smaller-host budget for idle title-memory window copies while RAM pressure is present: up to 512 MiB in the normal pressure state and a smaller target at high pressure. Copies still referenced by command lists or descriptor slots are protected.
- Preserved explicit environment-variable overrides for the relevant memory budgets and sweep policies. These changes trade cache retention for memory headroom; later use can require a resource to be recreated, recopied or reuploaded.
- Documented why some memory remains live: host command-list/allocator backing, staging uploads retained until safe, and GPU-side texture copies still referenced by lists or descriptors. The measured figures in `docs/findings.md` are observations from their stated test machine, not expected values for every PC.
- Kept diagnostic switches for memory maps and card accounting so future runs can identify host-memory and GPU-resource ownership rather than relying on guesses.

### D3D12 hardware capability groundwork

- Added a per-device D3D12 capability snapshot in `crates/victory-gpu/src/host.rs`. It records the highest confirmed shader model, mesh-shader tier, and wave-lane minimum/maximum when the corresponding feature queries succeed.
- The runtime logs the snapshot and derives mesh-shader and wave32 decisions from that device's own results. This replaces a process-wide cached mesh-shader answer that could be wrong if another adapter/device was created later.
- Added tests for unknown feature-query results, Shader Model 6.6 without mesh support, and confirmed mesh support.
- Added fail-fast Shader Model 6.6 validation to the current high-performance adapter path, including explicit adapter selection and default-adapter fallback. This avoids pretending that lowering a feature check alone would make SM 6.6 shaders work on older cards.
- Added `D3D12Path Auto|Original|Legacy` to the PowerShell launcher and `VICTORY_D3D12_PATH` to the runtime selector. `Auto` uses the current capability path; `Original` requests the existing fast renderer; `Legacy` deliberately reports unsupported until its real implementation exists.
- Kept the original renderer's Shader Model 6.6, directly indexed descriptor heaps and mesh-shader requirements unchanged. No RX 5700 XT, RTX 20-series or GTX generation is claimed as supported by the unfinished legacy path.

### Renderer and world-rendering changes

- Changed the default indirect-record budget behavior in `crates/victory-gpu/src/indirect.rs`: a record that does not fit is rejected individually, and later records may still use remaining budget. The hard per-list work cap remains. `VICTORY_INDIRECT_REST=1` restores the former fail-stop behavior. This is a plausible fix for some distant-object flicker, not yet confirmed in-game.
- Adjusted the default indoor-light transition response in `crates/victory-gpu/src/ambient.rs` to `VICTORY_AMBIENT_SETTLE=250,3,1`. Abrupt estimated-light changes are followed immediately; stale title probe history is capped for one second before the cap eases back. Setting the third value to zero restores the old uncapped behavior.
- Added parsing tests for the ambient settling options, including defaults, the explicit zero setting, missing values and invalid numeric values.
- Documented the limit of the ambient approximation: it cannot invent off-screen indirect illumination that the screen-space estimate never observes. Dark rooms with little direct light may still need the title's ray-traced lighting.

### Diagnostic capture and investigation tools

- Changed diagnostic PNG capture so the present thread copies the half-resolution RGB bytes into CPU-owned memory, then queues PNG compression and file writing on a dedicated worker.
- The image queue is deliberately bounded to two pending captures. If it fills, the newest capture is dropped and a warning is logged instead of blocking the title to compress it or building an unbounded memory backlog.
- The worker receives no D3D12 objects; the readback buffer is mapped and copied before the worker sees the image bytes. This keeps GPU-resource lifetime and fence rules separate from CPU encoding.
- This change reduces synchronous CPU compression and file-I/O work. The GPU readback still has to complete before its bytes can be copied, so this is a mitigation—not proof that frame capture no longer triggers the title watchdog.
- Kept the texture-latency buckets in `texlate.rs` for memory-arrival, waited memory, first visibility, sharper-level arrival, full-mip arrival and late-noticed uploads. The next optimization should use these measurements to decide whether title streaming, detection, detiling/upload or GPU completion is the actual bottleneck.
- Kept pipeline creation on worker threads and the used-pipeline recording/warm workflow. A new build or driver can change the pipeline fingerprint, so the warm set must be regenerated and checked; compiling every possible pipeline blindly is not the goal.

### Work still not implemented or verified

- The legacy D3D12 renderer is not implemented: lower shader-model code generation, descriptor-table resource binding, and a correct mesh-workload fallback are still required. The proposed direction is compute-shader lowering to ordinary vertex/index buffers and conventional indirect draws for workloads that can be represented correctly.
- Texture streaming has not yet received a speculative larger prefetch budget; the existing timing counters should first identify the slow stage, because more prefetch can worsen RAM/VRAM pressure.
- Pipeline warm coverage still needs measurement on a new build and driver.
- Frame capture still performs a GPU readback and can synchronize with submission. The asynchronous encoder only removes PNG compression and disk writing from the title's present thread.
- The flicker and lighting adjustments need repeatable in-game comparisons. No claim is made that all five reported rendering issues are fixed.
- No Windows build, CI run, runtime launch, GPU benchmark or in-game validation has been completed for this work batch. Source changes and documentation commits are published, but hardware compatibility and performance remain unverified.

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


### Automatic adapter selection validation (2026-12-04)

The automatic high-performance adapter search now validates the complete original-renderer requirements before accepting a device: Shader Model 6.6 **and** successful serialization of the directly indexed CBV/SRV/UAV and sampler heap root-signature flags. A device/runtime pair that exposes SM 6.6 but rejects those flags is skipped while the search continues to another hardware adapter. Explicit adapter selection still reports the requirement failure directly. This fixes an inconsistency in adapter selection; it does not add the legacy renderer or make older GPUs compatible.


### Legacy descriptor-binding architecture checkpoint (2026-12-04)

The descriptor-binding source audit is documented in `docs/findings.md`. The legacy path needs more than replacing `createHandleFromHeap`: the title's mirrored CBV/SRV/UAV heap has mixed descriptor types at arbitrary indices, while D3D12 descriptor-table ranges are typed and only one CBV/SRV/UAV heap can be bound at once. The implementation therefore needs a single compatibility heap with per-class regions, a lifetime-safe title-slot-to-region map, shader-side index remapping for uniform and non-uniform descriptor accesses, and typed root descriptor-table ranges. The current emitter and runtime do not implement that system. Legacy remains disabled and unsupported; Auto/Original continue to use the SM 6.6 path.


### Legacy typed-descriptor copy planning (2026-12-04)

The CPU descriptor planner now exposes a deterministic copy plan for each typed legacy range. Each operation identifies the original title slot, compact destination index, descriptor class, and whether the source is the separate raw-buffer twin slot. Null destination zero is intentionally excluded and must be initialized with a correctly typed null descriptor by the future GPU-generation builder. This is still planning metadata only: no D3D12 heap is created or populated, no remap upload is bound, and shader translation does not consume it. Legacy remains disabled.


#### Legacy descriptor copy-source resolution (2026-12-04)

The CPU-side legacy copy plan now resolves each copy's source index in the existing mixed host heap. Ordinary descriptors use their title slot; raw-buffer twins use the separately tracked raw-twin base plus that slot, with checked addition. A missing raw-twin region or an overflowing index is rejected instead of wrapping into another descriptor. This is still planning metadata only: it does not create typed D3D12 heaps, upload the remap table, bind descriptor tables, or enable the Legacy renderer.


#### Legacy shader-remap word layout (2026-12-04)

The CPU remap planner now exposes a checked word-index contract for its five-dword-per-source-slot upload record: CBV, ordinary SRV, UAV, sampler, and raw-twin SRV. Shader-side work can use the same class lane and raw-twin lane without duplicating magic offsets. Out-of-range source slots and arithmetic overflow are rejected. This is still CPU metadata; no GPU remap buffer or shader rewrite is connected yet.


#### Unified legacy resource-heap range layout (2026-12-04)

The CPU-side legacy descriptor planner now calculates non-overlapping CBV, SRV and UAV regions inside one combined shader-visible resource heap. Each region retains its own typed-null descriptor at local index zero; its base offset lets a descriptor table address the corresponding typed range without binding multiple CBV/SRV/UAV heaps. Samplers remain in their separate heap. The layout rejects empty typed ranges and checked-arithmetic overflow, and it validates class-local indices before converting them to combined-heap indices. This is still layout metadata only: no D3D12 heap is allocated or copied, no root descriptor tables are emitted, and no shader remap is connected.


The legacy descriptor planner's whole-heap metadata snapshot now takes the host heap's striped slot-write locks in a stable order before reading descriptor classes and raw-twin state. This prevents those sidecars from being sampled across concurrent slot updates. It is not yet a GPU-safe descriptor generation: the locks are released after metadata capture, so the future generation builder must keep an equivalent barrier while copying source descriptors and retaining their resources.


### Legacy descriptor-generation source requirement

The CPU copy planner now bounds-checks every planned source descriptor index, including raw-twin offsets. The current mirrored host heap is shader-visible, so it cannot be used as the source of CPU-timeline D3D12 descriptor copies. A persistent CPU-visible descriptor mirror (or another valid source strategy) must be synchronized with title-slot and raw-twin writes before immutable legacy descriptor generations can be built. The per-thread staging descriptors are temporary scratch storage, not a generation-wide source heap. Legacy remains disabled until this and submission-safe generation ownership, shader remapping, typed root tables and mesh fallback are implemented.


### Legacy descriptor CPU mirror (2026-12-04)

The host descriptor heap can allocate a same-sized, non-shader-visible CPU mirror when `VICTORY_LEGACY_DESCRIPTOR_MIRROR=1` is set. Null initialization, staged descriptor writes, raw-twin writes, and list-local descriptor copies populate that mirror alongside the existing shader-visible heap. The feature is off by default, so the existing renderer pays no extra descriptor-memory or copy cost. If the optional allocation fails, the original renderer continues unchanged. The mirror is not bound to command lists; it is intended as a legal CPU-timeline descriptor-copy source for future immutable legacy generations. Its existence alone does not make snapshots submission-safe or enable legacy rendering.


The host also exposes a lock-held source-snapshot callback for future generation construction. It keeps title-slot writes blocked while the class/raw-twin map is captured, resource references are cloned, and the caller copies descriptors from the CPU-only mirror. The callback must finish the copies and retain the resource clones before returning. This is not yet an active legacy generation or a supported Legacy launch mode.


### Legacy descriptor generation preparation

The opt-in persistent CPU-visible descriptor mirror now exposes its raw-twin region base to the generation callback, alongside the source heap, descriptor increment, coherent map and cloned resource holds. The planner also provides `checked_copy_plan`, which resolves every normal and raw-twin source index against the actual source heap length and rejects the whole plan if any entry is invalid. These are generation-builder prerequisites only; no typed shader-visible generation is bound by the renderer yet.


Selecting `-D3D12Path Legacy` now automatically requests the persistent non-shader-visible descriptor source mirror needed by the legacy generation builder. `VICTORY_LEGACY_DESCRIPTOR_MIRROR=1` can also request that mirror while testing the Original path. This only prepares source descriptors; Legacy still fails closed until typed shader-visible heaps, descriptor-table shader remapping, root-signature integration and mesh fallback are complete.


### First shader-visible legacy generation: sampler heap (2026-12-04)

Added an initial real D3D12 generation builder for the sampler path. It allocates a shader-visible sampler heap, initializes typed slot zero with the project's point/clamp null sampler, validates the full copy plan against the persistent CPU-visible mirror, copies each sampler descriptor into its compact destination index, and carries cloned resource references in the returned generation. Construction runs inside `with_legacy_source`, so all title-visible descriptor write stripes remain held through the copies. The returned `LegacySamplerGeneration` owns the heap and must be retained by every command list that binds it until GPU completion. It is currently an unused building block: command-list binding, generation caching/retirement, and the combined CBV/SRV/UAV resource heap are not yet wired into the renderer.


The sampler-generation builder now also allocates a mapped D3D12 upload buffer and writes the exact five-dword-per-title-slot remap snapshot into it. The generation owns that buffer and exposes its GPU virtual address alongside the sampler heap. This pairs the future shader remapping input with the same descriptor snapshot; it is not yet bound to a command list or consumed by translated shaders.


The legacy descriptor planner now produces a single validated copy plan for the combined shader-visible CBV/SRV/UAV heap. It translates each class-local destination index into a disjoint absolute heap offset, includes raw-twin SRVs, excludes samplers, and rejects the whole plan if any source index is outside the persistent CPU-visible mirror. The actual resource heap builder is still gated on shape-correct null descriptors and shader/table binding integration.


The legacy descriptor planner now has a view-shape metadata model that preserves format and D3D12 view dimension for CBV/SRV/UAV source records, distinguishes buffer views, and leaves missing descriptions explicitly unknown. This is groundwork for initializing compatible typed null descriptors; it does not yet populate the live descriptor snapshot or create the combined GPU-visible resource heap.


Legacy descriptor shape metadata is now captured alongside descriptor classes for every title-visible slot. The snapshot is taken under the same all-slot write barrier as descriptor copying and resource retention, and includes explicit CBV and raw-buffer UAV metadata from the renderer helper paths. Shape data is exposed to generation builders by original title slot; dynamic scratch slots remain outside this title-heap snapshot. The combined GPU-visible resource heap and shader binding are still not enabled.


Legacy descriptor metadata now tracks raw-twin SRV shapes independently from each slot's original view shape. Buffer-view and CBV raw twins are explicitly described as R32_TYPELESS buffer SRVs, while the original CBV/SRV/UAV shape remains in its own sidecar. Nullification clears both records. The generation snapshot lends both arrays under the same all-slot write barrier. This completes the metadata distinction needed for raw-twin null initialization; it does not yet build or bind the combined resource heap.


### Legacy resource-shape validation (2026-12-04)

The descriptor planner now validates the captured normal and raw-twin shape sidecars against every CBV/SRV/UAV copy operation before a resource generation can be built. It rejects sidecar length mismatches, missing shape records, SRV/UAV records without format or view dimension, non-buffer CBV metadata, and raw twins that do not match the canonical raw-buffer SRV shape. Tests cover valid mixed descriptors and each rejection case.

This closes a metadata-validation gap but does not yet initialize the combined heap or solve typed-null selection for missing/wrong-class shader accesses. Those nulls must be chosen from the shader operation's required view shape, not guessed from an unrelated source slot. The new validation is not wired into command recording; Legacy remains disabled. No Windows build or GPU tests were run.


#### Legacy descriptor-shape validation (2026-12-04)

The CPU resource-copy planner now validates D3D12 view dimensions and buffer/dimension consistency before a future generation builder can use the captured shape metadata. It rejects unsupported SRV/UAV dimensions and invalid buffer flags instead of passing malformed metadata into descriptor creation. This is a validation safeguard only; operation-specific typed-null selection, the shader-visible CBV/SRV/UAV generation, descriptor-table binding, shader remapping and submission retirement are still unfinished. Legacy remains disabled.

### Full D3D12 view metadata for legacy typed-null planning

Legacy descriptor shape snapshots now preserve the complete ten-dword SRV/UAV
view description in addition to format, dimension and buffer classification.
This is necessary because valid null views also depend on fields such as mip
ranges, array sizes, plane slices, sample counts and flags. The checked
resource-generation planner now rejects SRV/UAV entries whose complete view
description is unavailable, rather than accepting a shape that cannot safely
reconstruct a compatible typed null descriptor. CBV and canonical raw-buffer
twin metadata remain explicitly represented.

This is still a prerequisite, not a working legacy renderer. The next blocking
work remains shape-correct typed-null population (including operation-specific
null shapes for missing or wrong-class indices), the shader-visible resource
heap builder, descriptor-table shader lowering and root-signature integration,
and submission-safe generation binding/retirement. Legacy remains fail-closed;
no Windows build, Rust tests, or GPU validation were run for this change.


### Legacy typed-null planning

The CPU descriptor planner now builds a deterministic, deduplicated catalogue of shape-compatible CBV/SRV/UAV null descriptors from one coherent descriptor snapshot. Null entries are appended after ordinary descriptors in their own typed ranges, preserving index zero and sharing an entry only when both descriptor class and the complete ten-dword view shape match. Raw-buffer twins are planned independently from their original CBV/SRV/UAV view. The expanded per-class counts are checked against the D3D12 shader-visible heap limit before allocation. This is still planning only: shader operations must supply their expected view shape, and no GPU null descriptors, resource heap, remap binding, or runtime legacy path is enabled.


The typed-null planner also accepts explicit shader-operation shape requirements via `checked_typed_null_plan_with_requirements`. This lets the generation plan reserve compatible null entries even when no live source descriptor in the snapshot has that shape. Requirements are validated by descriptor class and D3D12 view dimension, deduplicated against snapshot-derived entries, and included in the expanded heap-limit check. The shader translator must still derive and pass the exact requirements; this API does not guess them or wire them into shader remapping yet.


The legacy descriptor planner now has operation-specific remap planning in addition to typed-null planning. Each shader-operation contract (descriptor class, complete view shape, and raw-twin selection) gets a packed source-slot remap; slots with missing, wrong-class, unknown, or mismatched shapes are redirected to that operation's compatible typed null. Identical contracts share a packed slice. The immutable plan can be uploaded to a GPU-readable upload buffer. A complete resource-generation planner now reserves all typed null entries first, computes the expanded combined CBV/SRV/UAV heap layout, validates every source descriptor, and calculates copy destinations against that expanded layout. These are source-side building blocks only: the shader translator does not yet derive operation contracts or consume the uploaded remap, and the native resource heap/root tables are not yet bound to command lists.


The DXIL lowering stage now records a deduplicated inventory of dynamic descriptor-heap operations, preserving sampler/resource class, non-uniform indexing, bounded-index state, and the exact two-word DXIL resource-properties annotation. The inventory is returned with the lowered shader for subsequent legacy translation work. The GPU-side legacy planner now has a matching signature inventory and a typed CBV/SRV/UAV descriptor-table layout plan with caller-supplied, collision-checked register spaces. Remap upload rejects empty plans and checks word, operation, and byte counts before allocation. These pieces do not yet translate `createHandleFromHeap` into descriptor-table lookups or create/bind the native resource heap.

The CPU planner now also produces a combined shader-generation plan: source descriptor copies, shape-compatible null entries, and operation-specific remaps are validated against the same source snapshot and null catalogue. Raw-twin operations are restricted to the canonical raw-buffer SRV contract, preventing a raw SRV index from being used as a CBV or UAV. Regression tests cover these planner contracts. This remains planning only; native resource-heap creation, shader-side remap emission, root-table binding, and submission retirement are still required before Legacy can be enabled.

The GPU descriptor host now contains a native combined CBV/SRV/UAV generation builder. It creates a shader-visible heap from a coherent descriptor snapshot, copies live descriptors into their typed ranges, initializes all three index-zero null sentinels, creates appended shape-specific null descriptors with sanitized resource ranges, preserves format/dimension/stride/flags, and retains the snapshot's referenced resources. The canonical raw-buffer twin shape includes the correct D3D12 RAW flag and element count. This builder is not yet wired into pipeline creation or command recording; shader-side remap emission, root-table binding, fence-safe retirement, and runtime validation remain blocking.

The shader operation inventory now has an explicit, checked bridge to resource-remap contracts. Every non-sampler operation must receive a caller-supplied descriptor class and full view shape; sampler operations remain assigned to their separate heap. The combined generation plan carries stable shader-operation-to-remap IDs. DXIL property words are not guessed into formats or dimensions. The shader emitter does not yet consume this bridge, so Legacy remains disabled.

The shader host now also has a native legacy root-signature builder. It omits directly-indexed-heap flags and accepts caller-defined CBV/SRV/UAV and sampler descriptor-table ranges, preserves existing root views/static samplers, and adds a root SRV for the remap upload. The ranges and register spaces must be supplied by the generation/pipeline planner. Shader-side remap loads and command-list heap/root-table binding are still outstanding; this builder alone does not enable Legacy.

The operation-ID bridge now also resolves each non-sampler operation to the exact word offset of its packed source-slot remap slice. It rejects mismatched or malformed packed plans and keeps sampler operations separate. This provides the CPU-side offset table needed by shader remap loads, but the emitter still does not consume it; source-slot bounds checks and actual descriptor-table handle construction remain unimplemented.
The shader IR now has a dedicated `descriptor_table_handle` primitive that emits DXIL `createHandleFromBinding` with caller-supplied register bounds, register space, resource class, non-uniform flag, and resource properties. It rejects invalid static ranges/classes and tracks non-uniform handles. This is a handle-construction primitive only: callers must still load a remapped descriptor index from the generation's remap buffer and enforce source-slot bounds before invoking it. No existing shader path calls it yet.
