# Legacy D3D12 compatibility work

Status: **design and audit in progress; no legacy renderer is enabled**.

This document is the implementation and tester plan for making the current renderer usable on
older D3D12 adapters and runtimes. It is not a claim that a GPU family is supported.

## Work sequence

1. **Descriptor binding**
   - Preserve the current title-slot descriptor model as the source of truth.
   - Build compact per-class CBV, SRV and UAV descriptor regions, with an explicit mapping from
     each title slot to its class-local index. Keep samplers in their own heap and mapping.
   - Translate every dynamic descriptor access through the mapping. The shader operation's
     resource kind must agree with the descriptor class; unknown or incompatible kinds must
     fail closed to a null descriptor or an explicit unsupported result.
   - Keep null/unwritten slots deterministic. Preserve raw-buffer twin semantics and the
     title-address/stride metadata used by shaders.
   - Version mapping data per in-flight submission. A descriptor remap must not overwrite a
     mapping or descriptor region still referenced by submitted GPU work.
   - Check D3D12 per-heap descriptor limits before allocating regions. Do not assume tripling
     the current heap fits on every adapter.

2. **Legacy shader model**
   - Derive the target shader model from the selected device/runtime capability snapshot.
   - Add a separate legacy emitter/binding path. It must replace SM 6.6
     `createHandleFromHeap` usage with typed descriptor-table bindings and correct index
     translation; changing only the DXIL target metadata is not sufficient.
   - Audit all emitted operations and feature flags against the selected shader model and
     runtime. Refuse unsupported instructions rather than emitting invalid DXIL.
   - Include the selected binding model and shader model in shader/pipeline cache identity.

3. **Mesh-shader fallback**
   - Keep the native mesh path unchanged where mesh shaders are supported.
   - For supported workloads, use compute to generate conventional vertex/index data and
     then issue ordinary graphics draws (potentially indirect).
   - Preserve workgroup behavior, payload/shared-memory semantics, barriers, culling,
     primitive ordering, and per-primitive outputs. A workload that cannot be represented
     correctly must be rejected; never silently approximate it.
   - Start with a deliberately limited, measurable subset rather than claiming universal
     mesh-shader translation.

4. **Capability and fallback selection**
   - Base selection on queried device and runtime capabilities, not GPU marketing names or
     a user override that pretends a feature exists.
   - Report adapter, runtime path, shader model, mesh tier, wave range, binding model and the
     reason a path was selected or refused.
   - Keep `Auto`, `Original` and `Legacy` semantics explicit. Until the legacy path is
     complete, `Legacy` must continue to fail clearly.

## Descriptor audit: current constraints

- The current view heap mirrors title descriptor order because SM 6.6 shaders index
  `ResourceDescriptorHeap[]` directly. The sampler heap is separate.
- Dynamic view descriptors can be CBV, SRV or UAV. D3D12 descriptor tables need typed
  ranges; a single mixed title heap cannot simply be rebound as one untyped table.
- The current shader emitter uses `createHandleFromHeap` for dynamically selected resource
  and sampler descriptors. Fixed/root views use `createHandleFromBinding` and have a
  different binding path.
- Shader lowering has multiple dynamic-index shapes (constant, selected, phi, lane and
  per-lane forms). All must preserve index semantics, including raw-buffer twins, nonuniform
  accesses, null slots and out-of-range clamping.
- Host descriptor mirroring owns resource lifetime and protects slots that may still be
  referenced by submitted work. A mapping buffer alone does not solve descriptor lifetime.
- The sampler heap has its own size and null-slot rules. It must be mapped and synchronized
  independently from CBV/SRV/UAV views.
- The current renderer root signature unconditionally requests directly indexed CBV/SRV/UAV
  and sampler heaps. Legacy root signatures must omit those flags and declare the actual
  typed descriptor ranges used by each pipeline.


## Current source integration checkpoint (2026-12-04)

The host descriptor mirror now records the logical descriptor class beside each mirrored
title slot. It classifies constant, shader-resource, unordered-access, sampler, console
sampler and placed SRV/UAV records. Explicit nullification and disappearance of a mirrored
record clear the class. Deferred records retain their class while the existing mirror path
uses its typed null. Dynamic CBV/UAV helper writes annotate the class when the index lies
inside the title-slot region.

`HostHeap::legacy_map()` creates a CPU-only mapping snapshot from that sidecar and the
existing raw-twin presence bits. Raw twins are represented as distinct SRV entries; the
planner exports five dwords per source slot (CBV, ordinary SRV, UAV, sampler and raw-twin
SRV). This prevents the raw byte-address view of a buffer from aliasing its original typed
or structured descriptor in the mapping model.

The sidecar does not own resources and does not change existing descriptor resource holds
or submission-retirement behavior. This is still **not** the legacy descriptor-table
implementation: compact shader-visible D3D12 heaps are not populated, the remap words are
not uploaded to a GPU buffer, shaders do not consume them, and the snapshot is not safe for
in-flight GPU use. The class and twin bits are sampled separately; the next stage must
capture a consistent immutable generation, copy its descriptors and mapping together, and
retain that generation until every referencing submission has completed.

## Automated checks to add

- Mapping tests: every source slot maps to exactly one class-local destination; reverse
  lookup returns the source slot; empty slots map to the class's null descriptor; class
  counters are stable and bounds-checked.
- Dynamic-index tests: constant, select, phi, lane and per-lane index forms preserve the
  source slot after mapping; test nonuniform and clamped indices.
- Resource-kind tests: CBV/SRV/UAV/sampler accesses cannot cross into another class.
- Lifetime tests: a mapping generation cannot be recycled while a submission references it.
- Capability tests: unknown feature-query results never count as support; legacy selection
  requires every feature the chosen shader/binding path actually uses.
- CI: run Windows Clippy and default/diagnostics test suites. Hardware tests remain separate.

## Tester matrix

| Test group | Example adapters | What it tells us |
|---|---|---|
| AMD RDNA1 | Radeon RX 5700 XT | Older AMD D3D12 feature and driver path |
| AMD RDNA2 | Radeon RX 6000 series | Mid-generation comparison |
| NVIDIA Turing | GeForce RTX 2060/2070/2080 | Older NVIDIA feature and driver path |
| NVIDIA GTX | Selected GTX 10- or 16-series models | Feature differences within GTX generations |
| Current baseline | Radeon RX 6700 XT, RX 7900 XTX or RTX 30-series | Compare against the current renderer path |

The examples are test targets, not a promise that every listed model supports every fallback.
Record the exact GPU model and driver; a family name is not enough.

### Tester report template

Copy this for each machine:

```text
GPU model:
GPU vendor/device ID (if available):
Driver version:
Windows version/build:
CPU:
System RAM:
Game/build version or commit:
Launch mode: Auto / Original / Legacy
Ray tracing: on / off
Result: launched / failed before launch / crashed during play / rendering issue
Exact error text:
Relevant log excerpt:
Where it happened (menu, loading, scene, etc.):
Visual issue or missing feature:
Approximate time until issue:
```

Please test only legally obtained game files. Do not change undocumented settings or force
unsupported feature levels. Start with the default launch mode; test explicit modes only when
the build says they are available.

## Validation status

- Descriptor class tracking in the live host mirror: **implemented as CPU metadata**.
- Compact typed D3D12 heaps, raw-twin remapping and submission-safe GPU map generations: **not implemented**.
- Descriptor-table implementation: **not implemented**.
- Legacy shader emitter: **not implemented**.
- Mesh-shader fallback: **not implemented**.
- Hardware compatibility matrix: **awaiting testers**.
- A source-level design/audit is useful progress, but it does not establish runtime support.
