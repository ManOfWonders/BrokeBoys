### Sampler remap heap-bound regression coverage (2026-12-15)

- Added a focused regression test for the sampler planner's native-heap bounds guard. It creates valid sampler source slots, then simulates a truncated/empty sampler descriptor range and verifies that planning rejects remap indices that would address beyond that range.
- This covers the CPU planning boundary only; it does not create native D3D12 heaps or validate shader indexing at runtime.
- Code commits: `84e1046c7d1c8986a238feb29ac438dc182c7083`, `da9ff96f0cb271cc4e53e617c3966561fc340261`.
- The test has been authored but not executed. No Rust build, Windows CI, DXIL translation, runtime launch, or GPU validation was performed.

# Recent Developments

### Regression guard for independent resource/sampler stage domains (2026-12-11)

- Extracted the coordinated stage source-domain invariant into `legacy_resource_binding_domain_matches`. It requires the translated stage source count to match the resource remap's count, and independently requires both resource and sampler domains to be nonzero; it deliberately does not require their capacities to be equal.
- Routed `LegacyCoordinatedPairedGeneration::stage_bindings` through this shared predicate so the runtime validation and regression test exercise the same rule.
- Added unit coverage for unequal valid capacities in both directions, a resource-stage count mismatch, and zero-sized domains.
- Code commits: `8dc366d4a8f0bd901ab3f44b0107d9666a7d559c`, `1e291cd7b4a25b83df8552cc4f74a26d78d8b5c2`.
- Tests are authored but have not been executed. No Rust build, Windows CI, DXIL validation, runtime launch, or GPU validation was performed.


### Coordinated stage binding uses the resource remap domain (2026-12-11)

- Fixed a namespace mix-up in `LegacyCoordinatedPairedGeneration::stage_bindings`: the translated resource binding's `source_count` was being compared with the sampler remap upload's source count.
- The binding contract's `source_count` comes from the resource operation plan, so it must be checked against `remaps.resource.source_count`. The sampler upload retains its independent source domain and is validated separately by the coordinated remap and sampler-table checks.
- This prevents valid mixed pipelines with different resource-heap and sampler-heap capacities from being rejected at stage-binding construction, while preserving fail-closed validation.
- Code commit: `3e856db8046abd07015048d232df6297693bde75`.
- No Rust build, unit tests, Windows CI, DXIL translation, runtime launch, or GPU validation was run. This is a source-level correction, not proof of a working legacy renderer.


### HostList paired-generation lifetime retention (2026-12-09)

- Extended `HostList` with a separate Arc-retention collection for `LegacySamplerGeneration`, alongside its existing `LegacyShaderGeneration` collection. Both collections are cleared only in `HostList::reset`, whose contract is that every submission using the list has completed.
- Added graphics and compute `HostList` bind entry points for paired resource/sampler generations. They call the combined one-call dual-heap binders and retain both Arc generations after binding succeeds; duplicate references are deduplicated independently.
- This closes the command-list lifetime gap for callers that already possess a valid paired generation. It does **not** yet establish that the two generations came from the same source snapshot: the sampler-generation constructor currently uses the older single-heap callback and does not record source heap identity/revision. The new coordinated two-heap snapshot helper still needs to be used to construct a unified generation and provide an enforceable pairing token. Dynamic sampler generation remains disabled in the pipeline builder.
- No tests, build, Windows CI, DXIL validation, runtime launch, or GPU validation were performed.
- Code commit: `4718109`.


### Combined resource/sampler command-list binding groundwork (2026-12-09)

- Added graphics and compute binding helpers that issue one `SetDescriptorHeaps` call with both the compact CBV/SRV/UAV heap and the separate sampler heap, then set both remap root SRVs and all descriptor tables. This avoids the D3D12 pitfall where a second heap-bind call replaces the first heap instead of adding to it.
- `LegacySamplerGeneration` now records its exact descriptor count; the paired binder rejects a sampler table whose declared range does not exactly match that heap's descriptor count, as well as mismatched source counts and invalid root-parameter plans.
- These are low-level bind helpers only. They are not wired into `HostList` submission retention or the live pipeline/root-signature builder; the generation builder still rejects dynamic samplers, and the paired source snapshot is not yet consumed to construct one combined pipeline generation. Do not enable dynamic samplers or advertise Legacy renderer support.
- No tests, build, Windows CI, DXIL validation, runtime launch, or GPU validation were performed.
- Code commits: `9b156e4`, `a908265`.


### Coordinated resource/sampler source snapshots (2026-12-09)

- Added `HostHeap::with_legacy_resource_sampler_sources`, which requires distinct resource and sampler heaps and holds both title-slot write barriers for the entire generation-building callback. The lock order is fixed by role (resource heap, then sampler heap); each heap's class, shape, raw-shape, resource-hold, and revision metadata is captured while both barriers remain held.
- Added `legacy_resource_sampler_revisions_current` to revalidate both heap identities and revisions together under the same two-heap barrier order before a paired generation can be accepted or published.
- This closes the previously identified race where resource and sampler generations could be copied from different moments. It is a snapshot primitive only: no paired `LegacyShaderGeneration` currently owns both native generations, the pipeline builder does not yet call this helper, and sampler root binding/dual-heap binding/submission retention are not integrated.
- No tests, build, Windows CI, DXIL validation, runtime launch, or GPU validation were performed.
- Code commits: `b2b096f`, `a0d0c31`.


### Separate sampler root-parameter reservation (2026-12-09)

- Added a dedicated `LegacySamplerRootParameterPlan` for the sampler remap root SRV and sampler descriptor table. It validates unique contiguous parameter indices, overflow, and the D3D12 64-DWORD root-signature budget (three additional DWORDs).
- Added a fail-closed root-signature append helper for the sampler namespace. It validates sampler operation presence, remap/table metadata, register-space separation from resource tables, existing-root collisions, and the sampler descriptor-range bounds before adding the SRV and sampler table.
- Added a unit test for sampler root-parameter index integrity and DWORD-budget boundaries. The test is authored but has not been run.
- **Snapshot integration remains blocked:** resource and sampler descriptors are owned by separate `HostHeap` instances, each with its own write stripes, source mirror, and revision. Building them independently and pairing the results would not prove a coherent cross-heap snapshot. The next integration step must coordinate both heaps' write barriers in a fixed lock order and capture their revisions together before a combined generation can be published.
- No build, test, Windows CI, DXIL validation, runtime launch, or GPU validation was performed.
- Code commits: `a382717`, `baf1879`, `1545eba`.


### Stage-local sampler binding-plan bridge (2026-12-09)

- Added `LegacyPipelineHeapOperations::shader_bindings_for_stage_with_sampler` to construct stage-local resource and sampler operation records from the same pipeline-wide checked plan. Sampler operation IDs are rebased to stage-local indices while their dense remap offsets remain tied to the pipeline-wide sampler map; resource operations retain their existing typed-table mapping.
- The sampler remap root-SRV and sampler table are explicit inputs. A stage containing sampler operations cannot produce a valid binding contract unless both are supplied, and the final shader binding contract still performs its complete operation-coverage and register-space checks.
- The existing resource-only method remains fail-closed by forwarding no sampler metadata. This is a planning bridge only: no current generation owns a sampler heap/remap alongside the resource generation, the pipeline builder still rejects dynamic samplers, and root-signature creation, dual-heap command binding, and submission-safe sampler retention remain incomplete.
- No tests or builds were run. No Windows CI, DXIL validation, runtime launch, or GPU validation was performed.
- Code commit: `ce3bc64`.


This is the project's central development log. It records the technical history and, going forward, every meaningful code change, implementation added, test authored or run, documentation change, and verification result. Entries distinguish source-level work from builds, tests, and real-hardware validation; an implementation is never described as complete merely because its scaffolding exists. The main README provides the project overview, a prominent link to this log, getting-started and launch information, credits, and license.

**Status note:** the Legacy renderer remains unfinished and unsupported unless a later entry explicitly records a verified change. Source-level groundwork is not proof of Windows build or hardware compatibility.

### Carry sampler offsets through the complete operation plan (2026-12-09)

- Integrated the sampler-only offset vector into `LegacyCompleteShaderOperationPlan`. Every dynamic sampler operation now carries offset zero into the separate dense sampler source-slot map; resource operations are required to have no sampler offset and retain their existing typed resource-remap offset.
- The combined plan validator now checks both namespaces together and rejects cross-class offset leakage, missing sampler offsets, or sampler offsets attached to resource operations.
- This closes a gap where the sampler plan existed independently but was discarded while assembling the full pipeline operation plan. It still does **not** upload/bind the sampler generation alongside the resource generation, expose sampler bindings to the shader emitter, or add the sampler root table/dual-heap command binding. Dynamic sampler runtime operations remain rejected.
- Tests authored in the prior step cover the sampler-plan mapping and malformed offsets; they have not been executed. No Rust build, Windows CI, DXIL validation, runtime launch, or GPU test was performed.
- Code commit: `4d48bff`.

### Separate sampler-operation planning groundwork (2026-12-09)

- Added `LegacySamplerOperationPlan` in `crates/victory-gpu/src/descriptor/legacy.rs`. It carries the dense sampler-only source-slot words and a pipeline-operation-indexed offset vector; sampler operations point at the sampler map while resource operations are explicitly `None`.
- Added structural validation and a unit test covering mixed resource/sampler operation inventories, shared sampler-map offsets, accidental resource-to-sampler association, and truncated source-slot maps.
- This deliberately remains a CPU-side planning primitive. It is not wired into `LegacyShaderBindings`, DXIL sampler-handle rewriting, a sampler root descriptor table, simultaneous resource+sampler heap binding, or submission-retained sampler generations. Runtime dynamic sampler operations remain rejected.
- Tests authored but not executed. No Rust build, Windows CI, DXIL validation, runtime launch, or GPU test was performed.
- Code commits: `fb5e749`, `cf7a572`.

### Dense sampler remap upload groundwork (2026-12-09)

- Added `LegacyDescriptorMap::sampler_operation_words`, which emits one class-local sampler descriptor index per original title source slot. Missing or non-sampler slots resolve to initialized sampler index zero.
- Updated `HostHeap::build_legacy_sampler_generation` to upload this dense sampler-only remap beside the separate shader-visible sampler heap. This fixes a layout mismatch in the earlier scaffold: the five-dword interleaved resource-slot map cannot be read with the shader emitter's contiguous `word_offset + source_slot` addressing.
- Added a unit test proving the dense sampler words remain correctly aligned to source slots while the five-dword resource map retains its independent layout.
- This still does **not** connect sampler operation IDs to the remap buffer, add sampler fields/root tables to `LegacyShaderBindings`, combine view and sampler heap snapshots, bind both heaps/root tables on command lists, or retain sampler generations through submission retirement. Runtime dynamic sampler operations remain rejected.
- Tests authored but not executed. No Rust build, Windows CI, DXIL validation, runtime launch, or GPU test was performed.
- Code commits: `8b1e88d`, `e89b265`.

### Sampler descriptor-handle primitive groundwork (2026-12-08)

- Extended the checked second-pass shader legacy descriptor-table-handle primitive to accept descriptor class 3 (sampler), matching DXIL's sampler class used by createHandleFromBinding. Resource classes 0–2 retain their existing CBV/SRV/UAV behavior.
- Added a focused unit assertion that a sampler-class table handle can be formed only through the same bounded source-slot remap, table-count, typed-null-index, register-range and non-uniform handle validation as the resource classes.
- Updated the public binding metadata comment to document class 3.
- This is deliberately **not dynamic sampler support**: LegacyShaderBindings, operation-plan sampler offsets, the separate sampler heap/root table, sampler-generation ownership in LegacyShaderGeneration, root-signature creation, and command-list binding are still not integrated. The runtime continues to reject sampler operations.
- Tests authored but not executed. No Rust build, DXIL validation, Windows CI, runtime launch, or GPU test was performed.
- Code commits: 1eb4236, 3b7e09c.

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

---


### Exact title-heap resolution for legacy pipeline construction (2026-12-08)

Added a Windows-only `Pending::make_legacy_generation_pipeline_for_title_heap` entry point in `crates/victory-gpu/src/pipeline/make.rs`. It accepts the exact title view-heap handle captured by command-list state and resolves it through `descriptor::with_view_host_heap` before invoking the existing generation-specific builder. The registry read guard keeps the registered title heap and its `HostHeap` alive throughout descriptor snapshotting and pipeline construction; it never substitutes the largest or a different heap. This provides a lifetime-safe exact-heap entry for a future worker request and avoids passing borrowed host-heap references across threads.

This is **not yet normal pipeline-worker queue integration**: the queue still schedules ordinary `Pending` builds, and no caller currently enqueues this legacy-specific work item. Semantic contract discovery, dynamic sampler migration, title descriptor-table migration, raw address/stride remapping, path selection, and submission-safe binding remain blockers. No tests or Windows build were run for this change.


### README website header link (2026-12-08)

- Replaced the plain-text website heading and stray closing paragraph in the root `README.md` with a centered, clickable bold link to https://manofwonders.github.io/BrokeBoys-Web/.
- The existing centered Recent Developments link and project image remain unchanged.
- Tests: documentation-only change; no build or test run required. The README markup was verified by re-fetching the committed file.
- Commit: `79df68e64a2139fa5ba706ebc0e2eee33a558e43`.


### Centralized DXIL descriptor-class decoding (2026-12-08)

- Added `DescriptorKind::from_dxil_resource_props` in `crates/victory-gpu/src/descriptor/legacy.rs` as the single checked mapping for the three resource-class encodings already accepted by the legacy shader binding contract: CBV (13), SRV (11), and UAV (0x100B). Unknown encodings return `None` rather than falling through to a guessed table.
- Updated `LegacyPipelineHeapOperations::shader_bindings_for_stage` to use that shared decoder instead of maintaining a second independent mapping. Sampler binding remains explicitly unsupported in this resource-table emitter.
- Added unit coverage for the three supported encodings and representative unknown values.
- Tests authored: `dxil_resource_props_map_only_supported_legacy_descriptor_classes`. Tests executed: none; no Rust build or test run was performed. No Windows build, CI run, title launch, or GPU validation was performed.
- Scope: this removes duplicated class-decoding logic and provides a safe primitive for future shader-semantic contract discovery. It does **not** infer descriptor shape/format/dimension, connect legacy work to the normal pipeline worker, migrate samplers/title tables, or complete raw address/stride remapping. Legacy remains fail-closed and not tester-ready.
- Code commits: `0cad04b`, `0a09716`, `9f42e1d`.


### Legacy semantic-hint class consistency (2026-12-08)

- Extended the shared `DescriptorKind::from_dxil_resource_props` decoder to the heap-shape contract resolver and the generation-wide shader-binding builder. All three legacy contract/binding paths now use one checked resource-class mapping rather than maintaining separate numeric matches.
- `checked_uniform_operation_contracts` now verifies that each caller-provided semantic hint's descriptor class agrees with the class encoded in its shader operation properties. Hints can choose a candidate shape/raw-twin contract, but cannot relabel an SRV operation as a CBV or UAV. Contradictory metadata fails before descriptor snapshot planning.
- Added a regression assertion that an SRV operation paired with a UAV hint is rejected. Existing class-decoder coverage still verifies supported and unknown encodings.
- Files changed: `crates/victory-gpu/src/descriptor/legacy.rs`.
- Tests authored: contradictory semantic-hint rejection and shared class-decoding cases. Tests executed: none; no Rust build or test run. No Windows build, CI result, title launch, or GPU validation was performed.
- Limitation: this validates the descriptor *class* but does not infer heterogeneous view format/dimension from resource-consuming shader semantics. It does not add worker queue scheduling, dynamic sampler binding, title-table migration, raw address/stride remapping, or mesh fallback. Legacy remains fail-closed and not tester-ready.
- Code commits: `00dcced` and `9c9a088`.


### Shader-operation-derived legacy descriptor classes (2026-12-08)

- Added `LegacyHeapOperationInventory::checked_contract_hints` in `crates/victory-gpu/src/descriptor/legacy.rs`. It derives CBV/SRV/UAV class from each operation's retained DXIL resource-property encoding through the shared checked decoder, then emits deduplicated contract hints in stable operation order.
- The caller supplies a parallel raw-twin decision from the shader-lowering stage that has access to title resource-layout semantics. The helper validates exact vector lengths, inventory/order consistency, rejects unknown resource-property encodings, rejects raw-twin flags on samplers, and rejects repeated signatures with conflicting raw-twin decisions. It deliberately does not guess view format/dimension or infer raw-twin behavior from descriptor index values.
- Added regression coverage for successful SRV class derivation, missing/extra raw-twin metadata, unknown class encodings, and conflicting metadata for repeated signatures.
- Tests authored: `inventory_derives_contract_classes_and_rejects_conflicting_raw_twins`. Tests executed: none; no Rust build or test run was performed. No Windows CI run, D3D12 runtime launch, or GPU validation was performed.
- Scope limitation: this is a checked semantic-contract construction primitive, not yet connected to `Pending`'s ordinary worker or the live lowering-to-host pipeline. Full format/dimension inference from resource-consuming IR operations, heterogeneous heap support, sampler binding, title-table migration, raw address/stride remapping, and mesh fallback remain open. Legacy remains fail-closed and is not tester-ready.
- Code commit: `cd69fbc2624524073e31b37195bf9853bb422f0f`.


### Experimental early-access source preview published (2026-12-08)

- Added [Early-Access Tester Preview](early-access-tester-release.md), a public-facing release note for the current `a-publier` source snapshot. It includes an explicit experimental/not-certified disclaimer, a categorized summary of implemented source changes, current build/launch guidance, supported-vs-unsupported path distinctions, known issues, tester report requirements, privacy guidance, and project links.
- Added a prominent early-access preview link near the top of the root `README.md` and clarified `docs/tester-readiness.md`: the source preview is published, but it is not a validated runtime release and does not include a certified prebuilt binary.
- Release scope is deliberately honest: `Auto` and `Original` are the only intended current paths, subject to the existing SM 6.6/direct-indexing/mesh requirements. `Legacy` remains fail-closed and is not a usable tester feature. No RX 5000/RX 5700 XT, RTX 20-series, or GTX support is claimed.
- No binary/installer artifact was created or uploaded. The documented PowerShell build and launch commands are instructions, not evidence that this branch head has built or run successfully. Windows CI and physical GPU validation must be checked against the exact commit before runtime testing.
- Tests: documentation-only updates; no Rust tests, Windows build, CI run, game launch, or GPU test was executed as part of publishing these notes.
- Files: `docs/early-access-tester-release.md`, `README.md`, and `docs/tester-readiness.md`.

## Additional implementation checkpoints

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

---

## Complete work inventory (2026-11-28 to 2026-12-04)

This section records the work carried out during the recent BrokeBoys optimization and compatibility pass. It distinguishes implemented source changes from design work and items that still need a Windows build or a real game session.

### Project direction and documentation

- Reworked the project documentation around the actual purpose of the fork: reduce CPU overhead, system RAM and VRAM use, improve rendering/loading, and widen hardware compatibility while keeping the existing fast renderer intact.
- Kept the Windows setup steps, pinned Rust/MSVC build instructions, launcher examples, diagnostics/DRED options, safe mode, ray-tracing switch, FSR setup, hybrid-adapter selection, shader translation and pipeline-warm commands.
- Removed old benchmark claims and made clear that measurements from a high-end reference PC are not evidence of lower-end performance.
- Added and expanded `docs/findings.md` with memory root-cause notes, compatibility design, and the rendering-issue investigation. Detailed attribution and upstream history remain in the project documentation.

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



## Recent implementation updates (2026-12-05 to 2026-12-07)

This section continues the permanent change log. The entries below describe code that was added during this period and explicitly identify the remaining integration or validation work.

### Native legacy resource-generation builder

- Added a host-side builder in `crates/victory-gpu/src/descriptor/host.rs` for a shader-visible combined CBV/SRV/UAV heap. It builds from a coherent legacy source snapshot, copies live descriptors into planned typed ranges, initializes the three typed-null index-zero entries, creates appended shape-specific null SRV/UAV descriptors, and retains referenced resources in the returned generation.
- Corrected and tested the canonical raw-buffer SRV shape metadata in `crates/victory-gpu/src/descriptor/legacy.rs`, including the RAW flag and element-count fields.
- The builder remains unused by pipeline creation and command recording. Descriptor generation binding, shader remapping, submission-safe retirement, Windows compilation, and runtime validation remain outstanding.

### Operation inventory and remap contract bridge

- Added a checked mapping from lowered dynamic heap operations to stable remap IDs. Each non-sampler operation requires an explicit descriptor class and complete view-shape contract; samplers remain assigned to their separate heap.
- Added a combined shader-binding generation plan that pairs descriptor-generation planning with operation IDs.
- Added checked offsets from operation IDs into packed remap words. The bridge rejects malformed plans, missing or mismatched contracts, duplicate requests, and invalid slices; sampler operations intentionally have no resource-remap word offset.
- These are CPU-side contracts only. Shader emission does not yet consume the operation offsets.

### Native legacy root-signature construction

- Added `Host::root_signature_for_legacy` in `crates/victory-shader/src/emit/host.rs`. It builds a root signature without directly-indexed-heap flags, accepts caller-provided resource and sampler descriptor-table ranges, preserves existing user constants/root views/static samplers, and adds a root SRV for the remap upload.
- The builder validates range classes/counts and register-space collisions. It is not yet connected to pipeline selection or command-list root-table binding; parameter indices and generation ownership still need to be carried through the pipeline binding plan.

### Legacy descriptor-table handle primitive

- Added `Shader::descriptor_table_handle` in `crates/victory-shader/src/emit/shader.rs`. It emits DXIL `createHandleFromBinding` with caller-supplied register index/bounds, register space, resource class, non-uniform flag, and resource properties.
- The primitive rejects invalid register ranges and resource classes and tracks non-uniform handles. A regression test covers valid and invalid ranges/classes and non-uniform accounting.
- This is only handle construction. It does not load a remapped descriptor index, enforce dynamic source-slot bounds, or connect any existing lowering path to descriptor tables.

### Verification status for these updates

- Regression tests were authored for planner contracts, operation-ID/word-offset mapping, root/handle validation, and the descriptor handle primitive.
- No Windows build, Rust test run, D3D12 runtime test, or in-game hardware validation is recorded for these updates. The Legacy selector therefore remains fail-closed and unsupported.
- The next work must safely load remap entries from the GPU-visible remap buffer, cover or explicitly reject every relevant lowered descriptor-source form (including raw twins and non-uniform paths), then integrate pipeline/root-signature/heap binding and submission-fence retirement before enabling the path.

### Bounds-checked legacy remap-buffer load primitive (2026-12-07)

- Added `Shader::legacy_remap_word` in `crates/victory-shader/src/emit/shader.rs`. It constructs a fixed-register raw SRV handle for the legacy remap root binding, emits a DXIL `rawBufferLoad` of the operation's packed remap word, and returns the loaded descriptor index only when the dynamic source slot is below the immutable snapshot's source count.
- The source-slot bounds check selects slot zero before issuing the remap-buffer load, so an invalid slot cannot trigger an out-of-range memory access; after the safe load, the result selects the caller-provided operation-specific typed-null index. The helper rejects an empty source snapshot and checked-multiplication overflow in the static packed-word offset.
- Added a regression test covering valid emission, zero source-count rejection, and packed-offset overflow rejection.
- This is a shader-emission primitive, not yet a complete legacy translation path. The `Lower::handle` call sites do not yet pass operation IDs/offsets into it; descriptor-source variants, raw-twin mapping, non-uniform/waterfall behavior, descriptor-table handle construction, pipeline/root-signature binding, and submission-safe generation retirement still need integration. Legacy remains disabled.
- Tests were authored but not executed. No Windows build, DXIL validation, D3D12 runtime test, or in-game test was run for this change.


### Complete remap-buffer byte-range validation (2026-12-07)

- Tightened `Shader::legacy_remap_word` in `crates/victory-shader/src/emit/shader.rs` to validate the last possible source-slot word offset, not only the operation's base offset. The full address calculation must fit the 32-bit byte-offset domain used by DXIL `rawBufferLoad`; otherwise shader emission fails closed before generating the load.
- Added a regression case where the base word offset is representable but the source-slot span would overflow the 32-bit byte address.
- Tests were authored but not executed. This closes a static arithmetic gap only; the remap emitter is still not connected to `Lower::handle`, and descriptor-table binding, pipeline integration, submission retirement, compilation, and runtime validation remain outstanding.


### Composed legacy remap-to-table emitter primitive (2026-12-07)

- Added `Shader::legacy_descriptor_table_handle` in `crates/victory-shader/src/emit/shader.rs`. It composes the bounded remap-buffer read with a legacy `createHandleFromBinding` descriptor-table handle.
- The helper treats remap words as class-local indices, validates the table range arithmetic, and selects local descriptor zero (the typed null) when the remap word is outside that class's table. It rejects empty tables, invalid resource classes, and absolute-register overflow.
- Added regression coverage for a valid table and invalid/empty/overflowing table contracts.
- This is an emitter building block only. Existing `Lower::handle` does not call it; operation IDs, descriptor shapes, raw-twin mapping, non-uniform source variants, pipeline root tables, command-list binding, and submission-retained generation ownership are not integrated.
- Tests were authored but not executed. No Rust build, shader validation, Windows runtime, or hardware test was performed.


### Legacy root-signature register collision checks (2026-12-07)

- Hardened `Host::root_signature_for_legacy` in `crates/victory-shader/src/emit/host.rs` before root-signature serialization.
- It now rejects zero-length/overflowing register ranges, overlapping ranges of the same descriptor class and register space, resource-table collisions with shader root views or the user-data constants, SRV-table collisions with the remap root SRV, and sampler-table collisions with static samplers.
- These checks catch register namespace conflicts before D3D12 serialization and provide targeted errors instead of relying on a later opaque serializer failure. The half-open register-range arithmetic is checked, with regression cases for overlap, adjacency, and integer overflow. Descriptor-table heap offsets are also checked for zero-sized ranges, overlap, APPEND progression, and offset overflow, with regression coverage.
- This validates only the root-signature layout supplied by a future pipeline builder; it does not yet construct or bind a legacy pipeline. Tests were authored but not executed; no build or D3D12 serialization was run in this environment.


### Descriptor-source inventory and lowering preflight (2026-12-07)

- Added public `resource::HeapAccess` and `Source::heap_accesses()` in `crates/victory-shader/src/resource.rs`. The inventory preserves each scalar-load or vector-load leaf and its source dword while traversing Phi, Select, Lanes, and LanePhi trees in source order. Built and immediate-constant descriptors are explicitly not heap-slot sources.
- `Lower::handle()` in `crates/victory-shader/src/emit/lower.rs` now preflights dynamic source trees before emitting DXIL, rejecting empty or non-memory-backed dynamic source inventories. The existing lowering match remains responsible for preserving control-flow and per-lane semantics; this preflight does not flatten or replace those semantics.
- Added regression coverage for mixed scalar/vector leaves, nested lane-phi branches, and rejection of built/immediate descriptors as heap slots.
- This is the first source-inventory connection to `Lower::handle()`, not the final remap integration: no operation-specific remap word is loaded here yet, and raw-twin address/stride remapping, descriptor-table handles, and Legacy pipeline binding remain outstanding. Tests were authored but not executed; no build or hardware validation was performed.


### Shader-lowering descriptor operation provenance (2026-12-07)

- Added `HeapOperationSource` to `crates/victory-shader/src/emit/lower.rs` and exposed `Lowered::heap_operation_sources`. Each record pairs a stable first-use operation ID (an index into `Lowered::heap_operations`) and the exact dynamic heap-operation signature (sampler/resource class, uniformity, raw-twin bounded state, and DXIL properties) with the originating IR instruction site and the complete title-side `Source` tree. The host planner can now join operation provenance to its operation inventory without inferring order from flattened source leaves.
- Routed the dynamic descriptor cases in `Lower::handle()`—Loaded, Phi, Select, Fetched, Lanes, and LanePhi—through one helper that emits the existing SM 6.6 heap handle unchanged while retaining its provenance. Duplicate provenance records are suppressed.
- Keeping the original source tree, rather than just flattening leaf loads, is intentional: a future legacy emitter must reproduce branch and per-lane selection semantics, and must not confuse a scalar source with a non-uniform vector source.
- This creates the shader-side metadata bridge for the legacy planner, but does not yet emit the operation-specific remap lookup or descriptor-table handle. Sampler operations, built/root descriptors, title-memory helper handles, raw-twin address/stride lookup, and root/command binding still need separate treatment. Tests/builds and GPU validation were not executed in this environment.


### Export and validate descriptor-source provenance across the shader/GPU boundary (2026-12-07)

- `crates/victory-shader/src/emit/mod.rs`: added public `HostHeapOperationSource` records and exposed them on `HostShader`. Lowering now returns operation IDs, instruction sites, and complete source trees to the GPU host instead of dropping that information after DXIL generation. Updated shader test fixtures for the new result field.
- `crates/victory-gpu/src/descriptor/legacy.rs`: added `checked_shader_operation_sources`, which rejects missing provenance, stale operation IDs, empty/non-memory-backed sources, and incomplete operation coverage before the legacy planner consumes the metadata. Added `LegacyShaderOperationPlan` and `checked_shader_binding_plan` to keep the validated source records paired with the stable operation-to-remap mapping. Added regression tests for valid, stale, empty, missing, and provenance-backed binding plans.
- The public bridge is now available to host-side generation code, but it does not yet derive native descriptor shapes or build a generation from a live heap snapshot. It also does not emit the legacy remap lookup, bind descriptor tables, retain generations through submission completion, or enable Legacy mode.
- Tests were authored but not executed. No Windows build, shader validation, runtime launch, or GPU test is claimed.



### Provenance-complete shader operation binding contract (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs`: added `LegacyCompleteShaderOperationPlan` and `checked_complete_shader_operation_plan`. The checked builder joins validated source provenance, stable shader operation IDs, the immutable resource/remap generation, exact packed remap word offsets, source-slot bounds, and the typed CBV/SRV/UAV table plan in one result.
- The builder derives table ranges from the same expanded resource-heap layout used by descriptor copies and null descriptors. Caller-supplied register spaces must be distinct and must not collide with reserved spaces. It rejects incomplete provenance, mismatched contracts, malformed remap plans, missing resource offsets, sampler/resource offset confusion, and source-count disagreement.
- Added `complete_shader_operation_plan_joins_provenance_offsets_and_tables` to exercise a one-operation SRV contract through the combined planner.
- This closes a CPU planning gap only. It does not emit remap loads in `Lower::handle`, derive shapes automatically from a live title operation, build/bind the sampler generation, remap `heap_view_address` address/stride lookups, install root parameters on command lists, or retain generations until submission fences complete. The shader lowering stage still emits the original SM 6.6 handle path; Legacy remains disabled.
- Test authored: the new regression test. Tests executed: none. No Rust build, DXIL validation, Windows runtime, or GPU test was performed.



### Bind source provenance to the exact DXIL heap-operation signature (2026-12-07)

- `crates/victory-shader/src/emit/mod.rs`: extended public `HostHeapOperationSource` with the exact operation contract (sampler/resource class, non-uniform flag, bounded-index flag, and original DXIL properties). The lowering-to-host conversion preserves that signature alongside the source tree and instruction site.
- `crates/victory-gpu/src/descriptor/legacy.rs`: `checked_shader_operation_sources` now verifies that each provenance record's operation signature exactly equals the operation at its stable ID. A stale ID, mismatched signature, missing source, or non-memory-backed source fails closed.
- Added regression coverage for a source record whose operation ID is valid but whose DXIL properties disagree with the shader's operation inventory.
- This closes a metadata-integrity gap in the CPU bridge; it does not make dynamic resource indices safe to lower by itself. Full source-tree semantics, raw-twin remapping, `heap_view_address` address/stride metadata, sampler remapping, shader emission, command-list binding, and fence retirement remain outstanding.
- Tests authored: signature-mismatch regression and the earlier complete-operation-plan regression. Tests executed: none. No build, DXIL validation, Windows runtime, or GPU test was performed.



### Revalidate the complete legacy binding contract at consumption time (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs`: added `LegacyCompleteShaderOperationPlan::is_well_formed`. It rechecks operation/source coverage and exact signatures, sampler/resource separation, operation-to-remap IDs, packed word offsets and source bounds, and that all three typed table bases/counts still match the resource generation layout.
- The combined builder now runs this validation before returning its result. The regression test verifies a valid plan and rejects a deliberately altered operation word offset. The bounds check uses the repository's compatible `map_or` form rather than newer Option convenience APIs.
- This is a defensive CPU-side validation boundary, not runtime binding. The shader still emits SM 6.6 heap handles; Legacy remains disabled. The independent raw-twin address/stride lookup, two-phase shader translation, sampler generation integration, command-list root binding, and submission-fence ownership remain incomplete.
- Tests authored: valid/mutated combined-plan regression. Tests executed: none. No build or runtime validation was performed.



### Gate GPU remap upload on the complete shader binding contract (2026-12-07)

- `crates/victory-gpu/src/descriptor/host.rs`: added `LegacyOperationRemapBuffer::upload_shader_plan`. The upload entry point first revalidates the combined shader plan against the shader's operation inventory, including provenance signatures, source coverage, remap IDs/offsets, source count, and typed table layout; only then does it allocate and populate the immutable upload buffer.
- The lower-level remap-only upload helper remains available for isolated planner tests/internal uses, but the complete-plan entry point is the safe integration seam for future pipeline setup.
- This still does not bind the upload's GPU virtual address to the legacy root SRV, bind descriptor heaps/tables to command lists, or retain the buffer/resource heap as a single fence-retired generation. No live shader path calls the new helper yet; Legacy remains disabled.
- Tests authored: none for the Windows host upload wrapper in this change. Tests executed: none. No build, DXIL validation, Windows runtime, or GPU test was performed.



### Audit original-slot versus raw-twin address metadata (2026-12-07)

- `crates/victory-shader/src/emit/lower.rs`: documented two distinct index domains that a future legacy lowering must not conflate. The `raw_twin` helper transforms a title source slot into a physical slot in the current SM 6.6 host mirror; a legacy remap must instead consume the original title slot and carry the raw-twin choice as a separate operation contract.
- The `heap_view_address` helper indexes `VIEW_ADDRESSES` and `SLOT_STRIDES` sidecar arrays by the original title source slot. These sidecars are not class-local descriptor-table indices and must not be rewritten through the CBV/SRV/UAV remap. Applying either transformation would select the wrong view metadata.
- This is a source audit/documentation safeguard, not an address-remap implementation. A real legacy emitter still needs to carry the unmodified slot alongside the raw-twin flag and preserve the sidecar lookup semantics. No tests were added or executed; no build or runtime validation was performed.



### Preserve descriptor operation provenance across the shader cache (2026-12-07)

- `crates/victory-gpu/src/shader_cache.rs`: upgraded the cache entry format from VSH2/format 2 to VSH3/format 3 and now serializes/deserializes the dynamic heap-operation inventory plus each source-provenance record's exact operation signature, instruction site, and recursive `Source` tree.
- The source codec preserves Loaded, Fetched, Built, Constant, Phi, Select, Lanes, and LanePhi nodes, including optional LanePhi edges and dynamic address values. Recursive decode has a depth limit and validates boolean tags and collection sizes. The special CODE and MEMORY address sentinels are preserved explicitly.
- Updated the cache round-trip fixture to include a non-uniform LanePhi source with scalar and vector leaves, and added explicit rejection coverage for the prior VSH2 format. This is necessary because a cached HostShader must carry the same provenance as a freshly translated one; otherwise the legacy planner would see missing source trees after cache hits.
- Tests authored: recursive provenance cache round-trip and old-format rejection. Tests executed: none. No Rust build, cache test run, DXIL validation, Windows runtime, or GPU test was performed.
- The cache now preserves metadata but the normal translation still happens before a live descriptor snapshot exists. A true two-phase or binding-configured translation pass is still required before `Lower::handle` can emit operation-specific remap lookups.



### Map the two-phase shader translation boundary (2026-12-07)

- Audited `crates/victory-gpu/src/pipeline.rs` and `crates/victory-gpu/src/shader_cache.rs`: the current pipeline first-use path obtains a cached `HostShader` through `shader_cache::host_shader`, which calls `victory_shader::emit::translate`. That translation completes before a live descriptor-heap snapshot or its native typed generation is captured.
- This ordering means the GPU planner cannot safely provide operation-specific remap offsets to the existing lowering pass after the fact. The correct integration is a two-phase path: (1) preflight translation to obtain operation/source provenance; (2) capture one coherent descriptor snapshot and build the typed resource/remap generation; (3) re-translate with an explicit shader-crate-owned legacy binding config; (4) cache that bound DXIL using a key that includes the binding model/configuration. A post-hoc byte rewrite of the existing DXIL is not an acceptable substitute.
- The current cache codec now preserves preflight provenance, so it can support phase one. It does not yet encode a legacy binding config or bound DXIL variant. The current pipeline still requests the original translation and must remain unchanged until the second pass, pipeline root signature, and generation lifetime are implemented together.
- No source behavior changed in this audit. No tests were added or executed; no build or runtime validation was performed.

## Change-log policy

Every future meaningful code change in this repository is to be recorded in this document. Each entry should name the affected files or subsystems, explain the behavior added or changed, list tests authored and tests actually executed separately, and state any remaining limitations. README changes should keep the top-level Recent Developments link pointing here. Never report an unrun build, test, or hardware check as successful.


### Add controlled tester readiness and AMD reference findings (2026-12-07)

- Added `docs/tester-readiness.md` with release gates, a GPU-family coverage matrix, controlled smoke-test sequence, memory checkpoints, required report fields, privacy rules, and the outstanding Legacy blockers.
- Added `.github/ISSUE_TEMPLATE/tester-report.yml` so reports capture the exact commit, build type, Windows build, CPU/RAM, GPU/VRAM/driver, selected D3D12 path, cache state, reproduction steps, and sanitized logs.
- Linked the guide near the top of the main README. This adapts useful operational practices from [iceboerg00/larp-amd](https://github.com/iceboerg00/larp-amd): first-run shader-build expectations, precise hardware/driver reports, issue-ready logs, and GPU-specific changelog discipline.
- Important compatibility finding: larp-amd's README says RX 5000, Vega, and GTX 10 are unsupported in that implementation because it requires mesh shaders. Its RX 6000-specific AMD fixes therefore do not solve BrokeBoys' RX 5700 XT target. Its descriptor-lifetime and wave-width work are reference material only and must be audited before porting.
- Tests authored/executed: no code tests were added or run in this documentation-only step. The existing Windows CI workflow has Clippy, default workspace tests, and all-features diagnostics tests, but no successful run for the current branch head has been verified here.
- Limitation: this prepares the eventual reporting process; it does not complete the Legacy shader pass, native heap/root binding, raw-twin address mapping, mesh fallback, release packaging, or hardware validation. The repository is not yet ready for a Legacy-path tester handoff.


### Strengthen Windows CI with explicit release builds (2026-12-07)

- `.github/workflows/ci.yml`: added a Windows CI job that builds the complete workspace in release mode and builds the `victory` diagnostics executable with the repository's `diag` profile and `diagnostics` feature.
- Made the aggregate `check` job require this build job alongside Clippy, default tests, and all-features diagnostics tests. This prevents a test-only green result from being treated as sufficient build evidence for a tester package.
- Tests authored/executed: no Rust tests were added or run in this workflow-edit step. GitHub Actions must execute the updated workflow before its result can be reported; no successful run is claimed here.
- Limitation: this verifies compilation only. It does not package runtime dependencies, validate a real game launch, test GPU compatibility, or enable the incomplete Legacy renderer.


### AMD pixel-shader descriptor-index compatibility reference and port (2026-12-07)

Reviewed the public GPL-3.0-or-later reference fork [iceboerg00/larp-amd](https://github.com/iceboerg00/larp-amd), based on the same Xbox-to-Windows D3D12 compatibility-layer family. The reference README and shader emitter document an AMD Windows-driver issue in pixel shaders: a descriptor index that is uniform by D3D12 rules can be mishandled when its handle is formed inside divergent quad code. Its workaround reads the first lane's value before creating the descriptor handle. The reference reports tester measurements on RX 6750 XT and later AMD cards. This is a narrowly scoped driver workaround, not a general legacy-renderer implementation.

Adapted the guarded workaround into BrokeBoys:

- `crates/victory-gpu/src/host.rs`: determine AMD vendor identity independently of the OPTIONS1 wave-query result and pass it to the shader translator.
- `crates/victory-shader/src/emit/lower.rs`: add the AMD host flag, the `VICTORY_HEAP_FIRST_LANE=0|1` override, and include the effective setting in the translator host-settings fingerprint.
- `crates/victory-shader/src/emit/mod.rs`: export the AMD host setter.
- `crates/victory-shader/src/emit/shader.rs`: on AMD by default, scalarize only dynamic, non-uniform-unmarked **pixel-shader** descriptor indices with DXIL `waveReadLaneFirst` before the existing heap clamp and handle creation. Compute shaders, constant indices, and explicitly non-uniform accesses are unchanged.
- `crates/victory-gpu/src/shader_cache.rs`: the existing host-settings loop automatically incorporates the new fifth fingerprint word, preventing AMD-workaround DXIL from being confused with translations made with the workaround disabled.

Added source-level tests for AMD-default detection, explicit enable/disable overrides, and the scalarization predicate (AMD-only, pixel-only, dynamic-only, and never for explicitly non-uniform indices). These tests were authored but not executed. No Windows build, shader validator run, CI run, GPU launch, or hardware measurement was performed.

**Reference-driven compatibility warning:** the larp-amd README explicitly lists RX 5000/Vega/GTX 10 as unsupported by its current mesh-shader-dependent path. Therefore this pixel-index workaround does not solve the RX 5700 XT target. BrokeBoys still needs a real mesh-workload fallback (or a clear fail-closed unsupported report) as part of legacy readiness. Do not infer RX 5000 support from this change. The original SM 6.6 renderer remains unchanged, and the unfinished Legacy selector remains disabled.

Reference reviewed: `iceboerg00/larp-amd` main tree `122dec1db720927111fadbdeb671ebb90efc19de`; relevant reference implementation: `crates/larp-shader/src/emit/shader.rs` and `crates/larp-shader/src/emit/lower.rs`. Both projects identify GPL-3.0-or-later licensing; this entry records the source of the compatibility technique.

### Validated shader-side legacy binding contract (2026-12-07)

- Added `LegacyDescriptorBinding` and `LegacyShaderBindings` in `crates/victory-shader/src/emit/mod.rs`. The contract is owned by the shader crate and carries no D3D12 objects: it identifies the immutable remap source count/register/space and gives each dynamic resource operation its packed remap-word offset, typed table register/count/space, and CBV/SRV/UAV class.
- Added complete-contract validation before future second-pass emission. It rejects missing or duplicate operation IDs, stale IDs, sampler operations (until the separate legacy sampler table is implemented), zero-sized snapshots/tables, invalid resource classes, operation/class mismatches, remap/table address overflow, and SRV register overlap between the remap root binding and typed SRV table.
- Added regression tests for complete coverage, missing/duplicate operations, wrong descriptor classes, arithmetic overflow, empty snapshots, and fail-closed sampler handling.
- This is the first explicit shader-crate API boundary for the second pass, not yet a connected translation pass. `Lower::handle` still emits the existing SM 6.6 heap handle; no second-pass DXIL is emitted, no generation is bound to a command list, and Legacy remains disabled.
- Tests were authored but not executed. No Rust build, DXIL validation, Windows build, or GPU runtime validation was performed.

### Legacy second-pass lowering integration (2026-12-07)

- `crates/victory-shader/src/emit/shader.rs`: made the existing operation-registration helper crate-visible so the legacy lowering path can preserve the same first-use operation IDs as the original SM 6.6 translation.
- `crates/victory-shader/src/emit/lower.rs`: added `lower_with_legacy_bindings` and an optional immutable binding contract on `Lower`. Dynamic `Loaded`, `Phi`, `Select`, `Fetched`, `Lanes`, and `LanePhi` descriptor sources now pass their original title-side slot value to `legacy_descriptor_table_handle`; the existing raw-twin transformation is not used as the remap key. The raw-twin contract bit is retained for host generation planning. Each operation must find its exact first-pass binding, and the completed operation inventory is checked against the complete binding contract before the DXIL is returned. Dynamic sampler operations fail closed because the separate sampler table is not connected yet.
- `crates/victory-shader/src/emit/mod.rs`: added `emit_with_legacy_bindings` for a second pass over already parsed shader stages. It preserves the existing first-half and mask retry paths, passes the immutable contract into lowering, and leaves all existing `emit`/`translate` call sites on the unchanged SM 6.6 path. Updated the emitter test helper for the optional internal argument.
- The second-pass API is now connected inside the shader crate, but the GPU host does not yet call it. The host still needs to capture one coherent descriptor generation, build the operation bindings from that exact snapshot, retain/bind the remap buffer and typed descriptor heaps, and keep the generation alive until submission retirement. Legacy mode remains disabled.
- Tests authored in the previous binding-contract change remain in place. No new integration test was executed, and no Rust build, DXIL validator, Windows build, or GPU runtime test was run. The legacy-bound emitter currently handles the established retry forms only; wave64 retry parity and full host integration remain outstanding.

Code commits for this stage: `05f7839db7fd0fdeddeab897e22ad53eb35920d3`, `ef413429625069703f2def27a29a586feeaf0fd2`, `28fd7858a819c5447765a11c909b8b6f003b4d03`, `f68f3c21a03af9bcbbd1f2b22cf059fb79faa9b7`, `9cc2e4afc22fbb787e747861ccbf37981f3a4ff1`, and `6503eefa5c0b46cfe423ba88e2ba71e91b4b710b`.

### GPU-plan to shader-binding bridge (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs`: added `LegacyCompleteShaderOperationPlan::shader_bindings`. It converts the validated GPU-side generation into the shader crate's immutable `LegacyShaderBindings`, preserving per-operation remap offsets and typed table counts/register spaces. Shader register base is explicitly zero; GPU heap bases remain separate metadata for native heap-copy/root-table setup. Dynamic sampler operations are rejected until their separate second-pass table path exists.
- Extended `complete_shader_operation_plan_joins_provenance_offsets_and_tables` to cover the conversion, all emitted operation/table fields, shader-side validation, and rejection when the remap root SRV overlaps the typed SRV table register range.
- Together with the preceding second-pass lowering API, this now provides a source-level route from the GPU planner's complete generation plan to the shader emitter's second-pass binding contract. It is not yet invoked by the runtime pipeline: live descriptor snapshot capture, descriptor heap creation/copying, root-signature construction, SetDescriptorHeaps/root-table binding, remap-root binding, and submission-safe generation retention remain unimplemented.
- The new regression assertions were authored but not executed. No Rust build, Windows build, DXIL validation, or GPU test was run.

Code commits for this bridge: `4f441fe190ce60f8fb7bbbd94634268f3997bc8e` and `cae0781f0bf1c81e69d85cceb64c42293ebe47c5`.

### Side-effect-free raw-twin selection in legacy lowering (2026-12-07)

- `crates/victory-shader/src/emit/lower.rs`: split raw-twin eligibility detection into `raw_twin_needed`, a side-effect-free query. The SM 6.6 path still applies the physical raw-twin index transform. The legacy path now uses the original title slot directly and only carries the raw-twin eligibility bit into its operation contract; it no longer emits an unused SM 6.6 clamp/offset transform during the second pass.
- All four dynamic-source lowering shapes (Loaded, Phi, Select, and per-lane Fetched/Lanes/LanePhi) use this branch consistently. Existing source-tree semantics and nonuniform classification are retained.
- This is a source-level refactor; no build or tests were executed. The GPU plan-to-shader binding bridge and second-pass API remain unconnected to the live runtime pipeline.

Code commit: `b3791861d27acf8519c4cbd360f2b3551a41e003`.

### Legacy root-parameter allocation plan (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs`: added `LegacyRootParameterPlan`, allocating the remap root SRV followed by CBV, SRV, and UAV descriptor-table parameters after existing pipeline root parameters. It explicitly accounts for the D3D12 root-signature cost (two DWORDs for the root SRV plus one per descriptor table), enforces the 64-DWORD limit, and checks parameter-index arithmetic.
- Added regression assertions for the parameter ordering, parameter count, five-DWORD cost, root-signature cost rejection, and index overflow rejection.
- This is a CPU-side root-layout plan only. `pipeline/host.rs` does not yet consume it to construct the native root signature, and command-list binding is not implemented. Tests are authored but not executed; no build or Windows/GPU validation was run.

Code commits: `4643e90ba2db5e8118ad68e7d6e624e512d802aa` and `b9734cff6ba333df040979800604535962b32f95`.

### Complete typed-table metadata for native root-signature construction (2026-12-07)

- `crates/victory-shader/src/emit/mod.rs`: extended `LegacyShaderBindings` with all three typed table layouts (CBV, SRV, UAV), including each table's register base, descriptor count, and register space. Validation now checks all three table ranges, the remap root-SRV collision, and that each operation's per-operation binding exactly matches its class's canonical table layout. Keeping unused classes in the contract lets the native host build one complete, stable root signature rather than inferring absent tables.
- `crates/victory-gpu/src/descriptor/legacy.rs`: `LegacyCompleteShaderOperationPlan::shader_bindings` now exports all three table layouts from the generation plan, with shader register base zero kept distinct from descriptor-heap base offsets.
- Updated shader contract fixtures to cover the complete table metadata and class-specific spaces. The GPU-to-shader conversion test continues to verify the SRV table metadata and collision rejection.
- These are authored tests only; they have not been run. Native root-signature construction and command-list binding remain outstanding. Code commits: `79ea868cb77a940ecebf0e3137143e6de95d2df2`, `f1c6cb21b90f48c71b43dc442c9e6401bd939300`, and `178875204e334d610608b47a9d033725666bd4ab`.

### Container-level legacy translation and retry parity (2026-12-07)

- `crates/victory-shader/src/emit/mod.rs`: added `translate_with_legacy_bindings`, a container-level entry point for the host's future second pass. It rebuilds the normal native program, spill IR, structured control flow, resource tracking, and IO metadata before invoking legacy-bound emission.
- Refactored normal and legacy emission through one internal path so the second pass preserves the existing wave64 fallback sequence, including early-out/skipped-code variants, local-wave modes, wave-wide branch retries, and constant-edge threading. The wave-wide retry helper now carries the same immutable legacy binding contract instead of silently reverting to SM 6.6.
- Preserved the first-half interpolation and lane-mask retry behavior at the container-level API, matching the existing `translate` wrapper.
- Existing `translate`/`emit` calls still pass no legacy binding contract and retain the original SM 6.6 behavior. The new API is not yet called by `victory-gpu`; descriptor generation creation, root-signature construction, command-list binding, and generation retirement remain outstanding.
- These changes were source-reviewed only. No Rust build, test execution, DXIL validation, Windows build, or GPU test was run.

Code commits: `f74fca391ccb05e09e2d430c496e7c23bcfd8bbb`, `68d780dd9c26b6e95c0a24d79c891699c96ec37c`, `1a8880bdfb9c34c86b39e531683e27c94978719c`, and `bb553384fcddaa280185924270aa2f09a1952296`.

### Native D3D12 legacy root-parameter builder groundwork (2026-12-07)

- `crates/victory-gpu/src/pipeline/host.rs`: added a native root-parameter append helper that constructs the remap root SRV plus CBV/SRV/UAV descriptor-table parameters from the complete shader binding metadata. Descriptor-range boxes are retained for pointer stability through root-signature serialization. The root-signature helper now accepts a `directly_indexed` switch; the existing pipeline creation path explicitly passes `true`, preserving the original SM 6.6 root-signature flags.
- Added a Windows-side regression test that checks parameter order/types and each typed descriptor range's class and descriptor count.
- This helper is deliberately not wired into `HostPipeline::new`: the runtime still only caches/translates the original SM 6.6 shader and has no coherent per-generation pipeline variant or command-list binding. Legacy root signatures must be created with direct indexing disabled, but the existing pipeline path remains unchanged. The new test was authored but not executed; no Windows build or GPU test was run.

Code commits: `bed68fbb197651c6bab4fe7f9ab37a3fb551a16a`, `a44e5f8c431c5c29b8c21bbdd3a9d21d23ab0b8f`, and `b665cc7704056cc43ad10bb2eb986f5a241bd2f1`.

### Atomic legacy shader-generation construction (2026-12-07)

- `crates/victory-gpu/src/descriptor/host.rs`: added `LegacyShaderGeneration` and `HostHeap::build_legacy_shader_generation`. Under one `with_legacy_source` write barrier, the method captures the descriptor class/raw-twin/shape/resource snapshot, builds the provenance-complete operation plan, derives the shader binding contract, uploads that exact plan's remap buffer, creates the shader-visible typed CBV/SRV/UAV heap, initializes typed nulls, copies the planned source descriptors, and transfers the cloned resource holds into the returned generation.
- The returned object keeps the resource heap, remap upload, CPU plan, and shader binding contract together. This avoids independently capturing a second descriptor snapshot for the remap and typed heap, which could otherwise pair mismatched descriptor contents.
- This builder is not yet called by the pipeline or command-list runtime. Root-signature integration, SetDescriptorHeaps/root-table/root-SRV calls, sampler generation support, and submission-safe retirement remain outstanding. Dynamic sampler operations are rejected by the current shader binding conversion.
- Source code was reviewed only. No Rust build, Windows build, descriptor-copy test, or GPU execution was run.

Code commits: `df99de3a825344e6f1c9ca4237cc23a783e41137` (generation owner type) and `7e1f5ab3bb79a5499cd5da22fa72fca266aa478a` (atomic builder).

### Submission-safe ownership of legacy generations (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs`: changed `LegacyCompleteShaderOperationPlan` to own cloned shader source-provenance records instead of borrowing them. This allows a completed generation to be retained independently of a pipeline's temporary translation buffers.
- `crates/victory-gpu/src/descriptor/host.rs`: removed the generation's borrowed lifetime so the combined resource heap/remap/plan/bindings object can be reference-counted and held by a command list.
- `crates/victory-gpu/src/host.rs`: added a per-`HostList` collection for `Arc<LegacyShaderGeneration>`, a deduplicating retention method, and release during `HostList::reset`. Reset is already restricted to after every submission of that list has completed, so this provides the correct ownership hook for descriptor heaps, remap uploads, and cloned source resources.
- The retention hook is not yet called by a Legacy draw path because pipeline translation and command-list binding are still not integrated. No runtime test, Rust build, Windows build, or GPU validation was performed.

Code commits: `770753bfdda86df0d2ad71a332eaa4b60794d894`, `39eaafdb02ca1aca40b3ac6ff96281a38dd3ac00`, `c9405be45eacd7bfb6bd20f04638fea687179c54`, and `6518124512f7ce26ea8b96ef98102fa5927bda18`.

### Command-list binding and generation retention hooks (2026-12-07)

- `crates/victory-gpu/src/descriptor/host.rs`: added graphics and compute binding helpers for a `LegacyShaderGeneration`. They bind the resource heap, set the remap buffer as a root SRV, and set CBV/SRV/UAV root descriptor tables at the generation's typed heap offsets. Before binding, they validate remap/source-count agreement, typed table counts, and root-parameter allocation metadata. Dynamic samplers remain unsupported and are rejected earlier by generation planning.
- `crates/victory-gpu/src/host.rs`: added `HostList::bind_legacy_graphics_generation` and `bind_legacy_compute_generation`. These record the bindings through the list's barrier-aware `Rec` wrapper and retain the `Arc<LegacyShaderGeneration>` only after successful binding. The generation is released by `HostList::reset`, after all submissions using that list have completed.
- These are callable native binding primitives, but no pipeline currently supplies a legacy root signature or invokes them. The runtime still translates/caches the original SM 6.6 shader; the Legacy selector remains disabled. No Windows build, command-list validation, or GPU test was run.

Code commits: `9e61043982f621829e7c8d63c78218d3a96cf799` and `e1c781f5eae6160258ec02396729ff4c48351c36`.

### Owned-plan lifetime correction (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs` and `crates/victory-gpu/src/descriptor/host.rs`: completed the transition from borrowed provenance to owned `LegacyCompleteShaderOperationPlan` values, including the remap-upload API signature. This lets a generation outlive the translated shader object while retaining its own provenance records.
- Corrected the final stale lifetime annotation in `checked_complete_shader_operation_plan` after source review. This is a compile-oriented correction; no build or tests were executed.

Code commits: `997c05d7e56d661e215a120a439c2313c946eb96` and `744a6626b77d651382bb5d3eaae2bed8bcc169a9`.

### Legacy root-register namespace collision checks (2026-12-07)

- `crates/victory-shader/src/emit/mod.rs`: tightened `LegacyShaderBindings::is_well_formed` so the remap root SRV uses a dedicated register space and the CBV/SRV/UAV table spaces are mutually distinct. Each operation must still exactly match its class's canonical table metadata.
- Added regression assertions for remap/table space collision and duplicate typed-table register spaces.
- `crates/victory-gpu/src/descriptor/host.rs`: the atomic generation builder now rejects a remap space already listed as occupied and reserves it when choosing the three table spaces, preventing the planner from assigning a typed table to the remap namespace.
- Tests were authored but not executed. No build or GPU validation was run.

Code commits: `691ff6e9d2a1c4d719612357e875a080fab88deb`, `d484a3f1cce71ac738b3bdb9a21aa4a0470cf5aa`, and `815a4d06ae407d0082e7a17c284fde35245e3eef`.

### Explicit GPU handle initialization correction (2026-12-07)

- `crates/victory-gpu/src/descriptor/host.rs`: initialized the three typed-table GPU handles with explicit zero handles before checked offset assignment, avoiding reliance on a generated `Default` implementation for the Windows SDK handle wrapper.
- Source-level portability correction only. No build or test was executed.

Code commit: `7fc4d851b1c762770bfaa612540cb34e9d13ab8c`.

### Provenance ownership compile correction (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs`: corrected the `LegacyCompleteShaderOperationPlan::sources` field to store owned `HostHeapOperationSource` values, matching the constructor's cloned provenance records and allowing a generation to outlive temporary translated-shader metadata.
- This fixes a stale borrowed-lifetime declaration left behind during the earlier ownership conversion. Source-level correction only; no build or test was executed.

Code commit: `d4fa178ceda64c3a28b155351345d45daaac48b9`.

### Pipeline-wide shader-stage descriptor inventory (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs`: added `LegacyPipelineHeapOperations`, which combines dynamic descriptor operations and source provenance from every shader stage into one stable pipeline-wide operation-index namespace. It validates each stage's complete source provenance, rebases operation IDs with checked arithmetic, preserves per-stage operation ranges, and can reconstruct each stage's local operation/provenance view for second-pass shader translation.
- Added regression tests for multi-stage index rebasing/restoration, missing provenance, mismatched operation contracts, and empty inventories. Corrected the test's `Site` tuple typing during source review.
- Also corrected the stale borrowed provenance field in `LegacyCompleteShaderOperationPlan` to own cloned records, matching the plan constructor and allowing the plan to be retained independently.
- These are CPU-side integration primitives. They are not yet connected to pipeline construction, descriptor heap selection at draw time, second-pass stage translation, or native pipeline caching. Tests were authored but not executed; no build or GPU validation was run.

Code commits: `d4fa178ceda64c3a28b155351345d45daaac48b9`, `c4a453c0f31671df748de0730d4f41365244d7f3`, and `84b8d9c955f59b1c6c752554e6eb751199003dd1`.

### Stage-local second-pass binding projection (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs`: added `LegacyPipelineHeapOperations::shader_bindings_for_stage`. Given the validated pipeline-wide remap plan, it projects the correct global remap word offsets into each shader's local operation-index namespace and constructs a complete `LegacyShaderBindings` contract using the same three typed table layouts.
- Extended the complete-plan regression test with a two-stage case: both stages use one shared pipeline remap plan, while each stage receives local operation index zero and the matching global remap word offset. Existing pipeline-inventory tests cover provenance rebasing and reconstruction.
- This now supplies a concrete per-stage binding-contract bridge, but pipeline creation still does not call it or invoke the second shader translation pass. The descriptor snapshot still needs to be selected at draw/dispatch time, and sampler handling remains incomplete. Tests authored, not executed; no build or GPU validation was run.

Code commits: `e109a2e4e04e349326069435250f1e8992fec579` and `88411d09a63158129ebb53dd73191883f58242a6`.

### Generation-scoped second-pass shader translation in the GPU host (2026-12-07)

- `crates/victory-gpu/src/pipeline.rs`: added `Shader::translated_legacy` and a dedicated `translate_legacy` path. It calls `victory_shader::emit::translate_with_legacy_bindings`, then reconstructs the same host-side native-program metadata used by the original translation (thread dimensions, stores/store-by-address classification, used resources, and table plan).
- The legacy result is deliberately not inserted into the shader's ordinary `OnceLock`: remap word offsets and table bounds belong to one immutable descriptor generation, so caching a variant without a generation-aware key could pair stale shader code with a different heap/remap buffer. Translation failures are logged with shader stage/hash and fail closed.
- This exposes the real second-pass translator to the GPU host but does not yet create a legacy PSO or connect it to the draw/dispatch path. No build, shader validation, or GPU test was run.

Code commits: `1fa356dd210b455aa641495bd18d0315696e4cae` and `91587e2c2e0fc14cb8dd4b76344352ae5f148da2`.

### Generation-specific native pipeline construction path (2026-12-07)

- `crates/victory-gpu/src/pipeline/host.rs`: refactored `HostPipeline::new` through a shared internal constructor and added `HostPipeline::new_legacy`, which accepts generation-scoped second-pass stage translations plus their typed binding contract. The legacy branch appends the remap root SRV and three typed descriptor tables after the pipeline's existing user-data/root-view parameters, calculates the existing root-signature DWORD cost, rejects a plan that exceeds the 64-DWORD budget, and serializes the root signature with direct-indexing flags disabled. The original constructor continues to serialize the original directly-indexed root signature.
- `Stage` can now retain its generation-specific `Translated` metadata through an `Arc`, so pipeline consumers see the same resource/thread/store metadata that corresponds to the legacy DXIL rather than falling back to the ordinary shader translation. `HostPipeline` records the allocated legacy root-parameter indices for later command-list binding.
- The shared PSO creation path uses the selected translation's DXIL for compute, mesh, and graphics pipeline bytecode. The rectangle helper also consumes the selected generation's vertex/pixel bytecode. Root-signature test call sites were updated for the explicit direct-indexing argument.
- This creates the native PSO construction entry point, but it is not called by the runtime's existing pipeline cache/draw path. Descriptor-generation selection, generation-keyed PSO caching, actual draw/dispatch binding, and dynamic samplers remain outstanding. No Windows build, DXIL validation, or GPU test was run.

Code commits: `1fd0b9e6642e39433e3e6c345695cc436c6535e0`, `1e36f106e64cb5b458c05899a91720386ddf4336`, `d2031818891118d12809d3a6b10a3cbccbe3413f`, and `85ffd2820e2cff76abcf47ce94311d506eff9f8d`.

### Per-stage binding validation for legacy PSO construction (2026-12-07)

- `crates/victory-gpu/src/pipeline/host.rs`: strengthened `HostPipeline::new_legacy` to accept one optional binding contract per translated stage. Every provided contract is validated against that stage's exact `HostShader::heap_operations`; stages with no dynamic descriptor operations must explicitly have no legacy contract. Root-signature construction selects a validated stage contract for the shared remap/table layout. This supports pipelines where only one graphics stage performs dynamic heap accesses without falsely requiring every stage to have operations.
- The shared constructor continues to leave the original SM 6.6 pipeline path unchanged. No build, test execution, Windows PSO creation, or GPU validation was performed.

Code commit: `c80c1a47a3f3480c549b055ce8098726b0dcda12`.

### Native legacy PSO constructor wiring and stage metadata ownership (2026-12-07)

- `crates/victory-gpu/src/pipeline/host.rs`: the existing `HostPipeline::new` now delegates to a shared constructor with no legacy inputs, preserving its original directly-indexed behavior. Added `HostPipeline::new_legacy`, which consumes a stage-ordered vector of generation-scoped translations and optional per-stage binding contracts. Each supplied contract is checked against that exact stage's dynamic operation inventory; a stage with no dynamic operations must have no contract.
- The shared constructor appends the legacy remap SRV and typed descriptor tables after the ordinary per-stage user-data/root-view parameters. It calculates the existing root parameter DWORD cost and checks the remaining 64-DWORD budget before serializing a non-directly-indexed root signature. The allocated root parameter indices are retained in `HostPipeline::legacy_root`.
- `Stage` now owns an optional `Arc<Translated>` for the legacy variant, and `Stage::translated()` selects it instead of the ordinary shader-wide translation. Compute, mesh, and graphics PSO bytecode comes from the selected generation's translations; the rectangle geometry helper also uses the selected generation's vertex/pixel bytecode. Original PSOs continue to use the original translation and direct-index flags.
- The new constructor is not yet invoked by the runtime pipeline cache or draw/dispatch path. No descriptor generation is selected at draw time yet, and no Windows build, PSO creation, DXIL validation, or GPU test was run.

Code commits: `1fd0b9e6642e39433e3e6c345695cc436c6535e0`, `1e36f106e64cb5b458c05899a91720386ddf4336`, `d2031818891118d12809d3a6b10a3cbccbe3413f`, `85ffd2820e2cff76abcf47ce94311d506eff9f8d`, and `c80c1a47a3f3480c549b055ce8098726b0dcda12`.

### Stage inventory retained by the native descriptor generation (2026-12-07)

- `crates/victory-gpu/src/descriptor/host.rs`: `LegacyShaderGeneration` now owns the complete `LegacyPipelineHeapOperations` inventory in addition to the remap plan and typed resource heap. The builder accepts the validated pipeline-wide inventory as one object rather than separate operation/source slices, preserving stage boundaries through generation construction.
- Added `LegacyShaderGeneration::stage_bindings`, which projects a validated stage-local `LegacyShaderBindings` contract from the exact generation's retained inventory and remap plan. This removes the need for callers to reconstruct or separately retain stage ranges and helps prevent mismatching stage operation indices with another generation's remap offsets.
- This completes the generation-to-stage binding metadata handoff, but it still does not call the second-pass translator or pipeline constructor from the runtime draw path. Tests/builds were not run.

Code commits: `a1b389dbe9e44799690d6f343ec84e5d762375f4` and `ee404bea1cfd9102cab97628f3113c17468530c5`.

### Shape-compatible null fallback for every shader operation (2026-12-07)

- `crates/victory-shader/src/emit/mod.rs`: `LegacyDescriptorBinding` now carries an explicit class-local `typed_null_index`; binding validation rejects indices outside the operation's typed table.
- `crates/victory-shader/src/emit/shader.rs` and `emit/lower.rs`: the legacy descriptor-table emitter now uses that operation-specific null index both when the source slot is outside the captured title heap and when a remapped value is outside the typed table. It no longer silently falls back to descriptor zero, which may have an incompatible texture/buffer shape.
- `crates/victory-gpu/src/descriptor/legacy.rs`: complete plans resolve each operation's null from the exact remap request `(DescriptorKind, LegacyDescriptorShape)`, project it into global and stage-local binding contracts, and reject plans where the matching null is missing or out of table bounds.
- Added/updated shader binding and emitter assertions for null-index bounds. Tests were authored but not executed; no DXIL validator, Rust build, or GPU test was run.

Code commits: `86d592bb56c3cef985db90b46ee78d72011da289`, `21dfebb720756b717e6ddc6b751a72d6c7d82743`, `370f7c1a74db8e3c5bfcaa076949f4b9debb123b`, `4c7179dc31b492d5f3a5291131b13c7460e2ebce`, `037dbcdb63d73728282bc62c50f4ead3b1ec0482`, `d59279297b53836399986e15b8694a863ca9a4dd`, and `8540b84252e7d0e698f94164b4b679a2fa0adb3b`.

### Typed-null contract documentation correction (2026-12-07)

- `crates/victory-shader/src/emit/shader.rs` and `emit/mod.rs`: updated API comments to describe the per-operation shape-compatible null fallback and clarify that typed table counts include reserved null entries, rather than implying every operation uses class-local descriptor zero.
- Documentation-only clarification; no tests or builds were run.

Code commits: `8c5c896a6e2a367065227937c56b88817a53eb23` and `445a7b95dda236b496dbe64a7e486692e87a8e60`.

### Regression coverage for shape-specific null catalogues (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs`: extended the complete shader-operation plan test to assert that the emitted binding selects the exact null entry matching its descriptor kind and full shape. A cloned plan with that required null removed is now asserted malformed.
- Test authored only; not executed.

Code commit: `bc65ef9c11e52895a4483db37f34147f4319cb14`.

### Root-view binding compatibility with the legacy resource heap (2026-12-07)

- `crates/victory-gpu/src/pipeline/host.rs`: legacy root-signature construction now deliberately avoids the existing bounded one-view descriptor-table optimization for title root SRV/UAV views. Those one-view tables are allocated in the original title-mirroring heap, but a legacy draw must bind its own combined typed resource heap; retaining the optimization would leave those root tables pointing at a heap that is no longer bound.
- `crates/victory-gpu/src/draw.rs`: for a pipeline carrying `legacy_root`, root SRVs bind as root descriptors rather than one-view tables, and root UAVs take the existing direct-root-descriptor path. The original renderer continues to use the configurable bounded-table optimization unchanged.
- This prevents a known heap-binding conflict for root views, but does not yet bind the generation from the draw path or validate the full set of `Translated::tables` against the new heap. No build or GPU test was run.

Code commits: `a0d8ccd1686297a34982b44f6ca2102228ec5d87` and `0ed5fec62b076b177414a3005be533667300e550`.

### End-to-end generation-to-PSO construction helper (2026-12-07)

- `crates/victory-shader/src/emit/mod.rs`: binding contracts now permit an empty operation list when a shader stage has no dynamic descriptor-heap accesses. The typed table/remap layout is still validated, so that stage can use the same legacy root signature without inventing a fake operation.
- `crates/victory-gpu/src/descriptor/legacy.rs`: stage binding projection now emits a valid empty binding contract for such stages, while still rejecting sampler-only or unsupported dynamic operations.
- `crates/victory-gpu/src/pipeline/host.rs`: added `HostPipeline::new_legacy_generation`. It takes one immutable `Arc<LegacyShaderGeneration>`, derives each stage's contract from that generation, invokes the generation-scoped second-pass translator for every stage, creates the legacy native PSO, and retains the generation on the resulting `HostPipeline`. This reduces the risk of accidentally mixing translations from one generation with another generation's heap/remap.
- The helper is not yet called by `Pending`/the runtime draw path; generation construction still requires explicit operation-shape contracts, and no generation-keyed PSO cache or command-list handoff is wired. Tests/builds were not executed.

Code commits: `8850b43756af6e629b042db10de6b56e2ceb2010`, `6f1f276044a22adc6eb3956d02f8750a4eaf1762`, `516e78ee00ea82fc8a67f92122d79266b32da1b9`, `fb34980a3e52a36c9661bf6044b0890ca59159f1`, and `e4e03491fae66c0af01c806aefacb40cb271e41a`.

### Generation root-register consistency check (2026-12-07)

- `crates/victory-gpu/src/descriptor/host.rs`: `LegacyShaderGeneration::stage_bindings` now rejects remap register/space arguments that differ from the values stored in the generation's original shader binding contract. This prevents second-pass stage DXIL from reading a root SRV register/space different from the one the generation was planned to bind.
- Source-level validation correction; no build or test was executed.

Code commit: `da4c626aae35ddbf52948a05bce4be24cae63e36`.

### Empty shader-stage binding regression coverage (2026-12-07)

- `crates/victory-gpu/src/descriptor/legacy.rs`: expanded the shared-remap two-stage regression case with a third stage containing no dynamic heap operations. It verifies that the empty stage receives a valid zero-operation binding contract while sharing the same generation's typed tables and remap root.
- Test authored but not executed.

Code commit: `c03f7300f6eef3677d94e903ba9338b8ab3459e8`.

### Runtime draw-path integration blockers identified (2026-12-07)

Source inspection of `crates/victory-gpu/src/draw.rs` and `pipeline/make.rs` found three remaining integration constraints that must be resolved before calling the new generation-to-PSO helper:

1. **One bound resource heap:** `Draw::tables` still allocates/binds static descriptor-table groups through the original title-mirroring `HostHeap`. Binding the current separate compact legacy resource heap would displace that heap, leaving those static table handles invalid. Root SRV/UAV one-view tables were switched to root descriptors for legacy pipelines, but the static `TablePlan` path also needs to be migrated into the legacy heap or the generation architecture must allocate typed ranges in the same heap.
2. **Generation-aware pipeline lifetime/cache:** `pipeline::make::Pending` currently stores one `OnceLock<Option<HostPipeline>>` for the original pipeline. Legacy PSOs are generation-specific and need a bounded cache/key that includes descriptor-generation identity and the per-stage binding contract, with pipeline and generation lifetimes retained safely by submitted lists.
3. **Operation shape contracts:** `HostHeapOperation.props` is intentionally preserved verbatim and is not treated as a complete D3D12 descriptor shape. `build_legacy_shader_generation` therefore still requires explicit `LegacyOperationRemapRequest` contracts. Runtime contract discovery must derive/validate the expected view shape from authoritative shader metadata and observed descriptors, or fail closed; guessing from a resource class is unsafe.

These are blockers, not completed work. The existing original pipeline remains unchanged; Legacy remains disabled. No tests or builds were executed for this source inspection.


### Legacy root-signature register collision checks (2026-12-08)

- Audited the existing second-pass translation contract and its legacy root-signature builder. The root signature combines per-stage user-data root constants at `b0, space 0`, title root CBV/SRV/UAV views in `ROOT_CBV_SPACE`, descriptor-table ranges, and static samplers.
- Added register-class/space-aware overlap checks before root-signature serialization. Resource table ranges are rejected when they overlap a stage's user-data CBV root constants or any title root view of the same class. Sampler table ranges are rejected when they overlap a stage's static sampler registers.
- Added a focused regression test for overlapping and non-overlapping class/space combinations. Existing direct-indexed Original root-signature construction is unchanged; these checks run only in the legacy root-signature builder.
- Files changed: `crates/victory-shader/src/emit/host.rs`.
- Tests authored: `legacy_table_registers_cannot_alias_root_constants_or_views`.
- Tests executed: none. No Rust build, Windows pipeline creation, or GPU validation was run in this environment.
- Limitation: this closes a root-signature layout hazard but does not complete descriptor-table binding, raw-twin address/stride remapping, dynamic sampler support, command-list generation retirement, or mesh-shader fallback. Legacy remains disabled and is not ready for tester handoff.


### Legacy second-pass root binding audit and collision hardening (2026-12-08)

- Audited the existing shader-side `LegacyShaderBindings` contract, `translate_with_legacy_bindings` second-pass entry point, GPU-side `LegacyShaderGeneration` helpers, and the pipeline translation helper. The second-pass shader API and host binding helpers exist, but this audit did not find proof that the full legacy generation is wired into normal pipeline creation/submission; the helper alone is not an enabled renderer.
- Hardened `root_signature_for_legacy` in `crates/victory-shader/src/emit/host.rs` to reject descriptor-table register ranges that alias the per-stage user-data root constants, title root CBV/SRV/UAV views, or static samplers. It also rejects a resource SRV table that aliases the remap root SRV register.
- Added a class-and-register-space-aware overlap helper and expanded `legacy_table_registers_cannot_alias_root_constants_or_views` to cover overlapping and non-overlapping ranges.
- Files changed: `crates/victory-shader/src/emit/host.rs` and this development log.
- Tests authored: root binding collision regression coverage. Tests executed: none. No Windows build, root-signature serialization, CI workflow, runtime launch, or GPU validation was performed.
- Remaining integration blockers: prove full pipeline creation calls the second-pass translator with a generation from the exact same descriptor snapshot; complete heap-view address/stride remapping; wire root parameter/table binding into actual graphics and compute command-list recording; retain each generation through submission retirement; implement dynamic sampler tables; and provide a correct mesh fallback or explicitly reject unsupported mesh workloads.
- Tester status: not ready. Keep `VICTORY_D3D12_PATH=legacy` fail-closed until those integration points and Windows validation are complete.


### Runtime Legacy activation gate made explicit (2026-12-08)

- `crates/victory-shader/src/emit/host.rs`: extracted the device-creation path check into `require_supported_d3d12_path`. Auto and Original continue; Legacy returns a precise unsupported error naming the missing connection between generation-specific pipelines, the runtime pipeline cache, and draw/dispatch recording.
- Added `legacy_path_fails_closed_until_runtime_pipeline_binding_is_connected`, covering the accepted Auto/Original modes and the explicit Legacy refusal. This protects against accidentally enabling Legacy based only on adapter feature detection.
- This is a fail-closed guard and regression test, not activation of the renderer. The pipeline factory still creates ordinary pipelines in the live path; no generation selection/binding is claimed.
- Tests authored: `legacy_path_fails_closed_until_runtime_pipeline_binding_is_connected`. Tests executed: none. No build, CI, Windows runtime, or GPU validation was run.

### Explicit mesh-stage rejection in the legacy pipeline (2026-12-08)

- `crates/victory-gpu/src/pipeline/host.rs`: added a legacy-only stage gate before second-pass translation. Any mesh stage is refused with a specific warning until the planned mesh-to-compute/vertex fallback exists.
- This closes a compatibility hole in the generation-specific constructor: a mesh-capable high-end adapter could previously proceed into a mesh PSO while `VICTORY_D3D12_PATH=legacy` was selected. A mesh-capable adapter is not evidence that the legacy path can execute that workload on older hardware.
- The original high-end mesh-shader path is unchanged. No mesh fallback is claimed; unsupported mesh workloads remain fail-closed rather than silently using the high-end feature path.
- Tests authored: `legacy_pipeline_stage_gate_rejects_mesh_until_fallback_exists`. Tests executed: none. No build, CI, Windows runtime, or GPU validation was run.

### Pipeline root-parameter collision validation (2026-12-08)

- `crates/victory-gpu/src/pipeline/host.rs`: hardened the actual generation-specific pipeline root-parameter append path. Before adding legacy descriptor tables, it checks each typed table range against the root constants and root CBV/SRV/UAV parameters already assembled for that pipeline, using matching descriptor class and register space. Overflowed ranges fail closed.
- The same preflight rejects a remap root SRV that aliases an existing root SRV, and rejects a typed SRV table range that aliases the remap root SRV register. This is separate from the shader-side root-signature helper because the live pipeline constructor builds its own root parameter vector.
- Added `legacy_table_ranges_reject_aliases_with_root_parameters` covering user-data CBV constants, root SRV overlap, class mismatch, and register-space mismatch.
- Files changed: `crates/victory-gpu/src/pipeline/host.rs` and this log.
- Tests authored: root-parameter collision regression test. Tests executed: none. No Windows build, root-signature serialization, CI, runtime, or GPU validation was performed.
- Limitation: this hardens the legacy PSO constructor's layout checks; the runtime pipeline cache/draw path still does not select and submit these generation-specific PSOs. Dynamic sampler support and full GPU validation remain outstanding. Legacy remains disabled for tester use.

### Guarded legacy generation binding in draw/dispatch recording (2026-12-08)

- `crates/victory-gpu/src/draw.rs`: connected a `HostPipeline` that already owns a `LegacyShaderGeneration` to the existing graphics/compute `HostList` generation-binding helpers. The command recorder now binds the generation's typed resource heap, remap root SRV, and CBV/SRV/UAV tables after setting the matching pipeline root signature.
- Added a strict preflight: this first integration refuses a legacy draw if any stage still needs title-mirrored descriptor tables, if the generation contains dynamic sampler operations, or if the pipeline has no legacy root-parameter plan. Those cases still need additional heap migration and are not safe to bind alongside the compact resource heap.
- The list retains the exact generation through submission completion using the existing reset-after-retirement lifetime. After binding the compact heap, the recorder invalidates its cached title-heap state so a later Original pipeline restores the ordinary resource/sampler heaps before use.
- Added `legacy_binding_requires_root_plan_and_excludes_unmigrated_heaps` for the binding gate.
- Tests authored: the legacy draw-binding precondition regression test. Tests executed: none. No Rust build, Windows command-list validation, runtime launch, or GPU test was run.
- Limitation: the normal `Pending` pipeline factory still creates only Original pipelines and does not yet build or cache a generation from live heap-operation shape contracts. This change wires the command-list half for a correctly constructed generation; it does not activate `VICTORY_D3D12_PATH=legacy`. Dynamic samplers, title-table migration, raw view-address/stride remapping, generation-keyed pipeline caching, and mesh fallback remain outstanding. Legacy is not tester-ready.

### Exact shader-provenance validation for legacy pipeline generations (2026-12-08)

- `crates/victory-gpu/src/pipeline/host.rs`: before a generation-specific PSO is created, each stage's second-pass translation is now compared against the exact pipeline-wide operation signatures and source trees captured by that generation. The check restores stage-local operation indices from the pipeline's rebased ranges and compares the complete source records, not just operation counts.
- This rejects a stale or mismatched generation even when its stage count and operation signatures happen to look compatible. The PSO can no longer silently pair remap words with a different shader's descriptor-source provenance.
- Added `legacy_stage_inventory_requires_exact_signatures_and_provenance`, covering a valid rebased stage and mismatched operation/source records.
- Tests authored: exact stage-provenance regression test. Tests executed: none. No Rust build, Windows root-signature/PSO creation, runtime launch, or GPU validation was run.
- Limitation: this validates a generation supplied to the generation-specific constructor; the normal `Pending` factory still does not construct/cache generations from live descriptor heaps. Descriptor-shape contracts, generation-keyed caching, dynamic samplers, title-table migration, raw view-address/stride remapping, and mesh fallback remain outstanding. Legacy remains disabled and not tester-ready.

### Pipeline-stage shader operation inventory extraction (2026-12-08)

- `crates/victory-gpu/src/pipeline/make.rs`: added `Pending::legacy_operation_inventory`. It obtains each shader's existing translated host metadata, extracts dynamic heap-operation signatures and their source-provenance records, and merges them into the pipeline-wide inventory consumed by the descriptor-generation planner.
- Added one canonical stage-order validator matching the generation-specific PSO constructor: compute-only, or vertex followed by optional pixel. Duplicate, unknown, mixed compute/graphics, and mesh stages are rejected. This prevents the source-operation ranges from being associated with a different stage order during second-pass translation.
- The method is metadata groundwork only. It does not yet resolve operation view shapes, create a descriptor generation, populate a generation-keyed PSO cache, or activate Legacy in the runtime pipeline factory.
- Tests authored: `legacy_stage_order_matches_the_pipeline_stage_contract`, including reversed input order, optional pixel stage, duplicate stages, unknown stages, mesh, and mixed compute/graphics.
- Tests executed: none. No Rust build, Windows translation, CI workflow, PSO creation, runtime launch, or GPU validation was run.
- Safety limitation: descriptor shape contracts remain explicit. The implementation does not infer a texture/buffer dimension or raw-twin requirement from DXIL props alone; ambiguous or unsupported contracts must continue to fail closed. Legacy remains disabled and not tester-ready.

Code commit: `13d811a66b3b8613ca32c9672f0f48e610acc77c`.


### Explicit Pending-to-generation legacy PSO construction bridge (2026-12-08)

- `crates/victory-gpu/src/pipeline/make.rs`: added `Pending::make_legacy_generation_pipeline`. It now joins the pending pipeline's canonical stage-ordered operation/provenance inventory to `HostHeap::build_legacy_shader_generation`, then passes the immutable generation to `HostPipeline::new_legacy_generation`.
- The generation builder still captures descriptor copies, resource holds, and operation-remap words from one coherent `HostHeap` snapshot. The resulting `HostPipeline` owns the generation, preserving the existing list/submission lifetime mechanism.
- The API requires explicit per-operation descriptor-shape contracts and root-register-space reservations. It refuses empty inventories and dynamic sampler operations. It intentionally does not infer descriptor class, texture/buffer shape, or raw-twin requirements from DXIL props.
- Tests authored: none in this change; existing inventory, shape-contract, and stage-provenance tests remain the relevant regression coverage. Tests executed: none. No Rust build, Windows compilation, D3D12 PSO creation, runtime launch, CI workflow, or GPU validation was run.
- Limitation: this is an explicit construction bridge, not yet the normal worker-factory path. Adapter/path selection, sound automatic contract discovery, generation-keyed cache/invalidation, sampler migration, title-table migration, raw view-address/stride remapping, and mesh fallback remain incomplete. Legacy remains disabled and is not tester-ready.

Code commit: `8cfffb6b1014fc65657e3140019264a2f43c5cbe`.


### Legacy planning module visibility for pipeline integration (2026-12-08)

- `crates/victory-gpu/src/descriptor.rs`: changed the legacy planning module to crate visibility so the pipeline factory can name its operation-signature and remap-contract types. This is required for the new Pending-to-generation bridge and the existing cross-module inventory integration.
- Tests authored: none. Tests executed: none. No Rust build was available in this work session, so compile validation of the visibility correction and bridge remains outstanding.
- Code commit: `708aee014504e351c33940f2ff06bf63571a7694`.


### Snapshot-backed descriptor-shape contract resolution (2026-12-08)

- `crates/victory-gpu/src/descriptor/legacy.rs`: added `LegacyOperationContractHint`. Callers now identify only the shader operation signature, descriptor class, and whether the operation requires a raw twin; they no longer supply a guessed native view shape.
- Added `LegacyDescriptorMap::checked_uniform_operation_contracts`. It resolves the exact shape while the live heap snapshot's write barrier is held. A normal resource operation is accepted only when every slot of the requested class has known, valid metadata and all those shapes agree. Heterogeneous or incomplete classes are rejected rather than mapped under an arbitrary null shape.
- Raw-twin contracts are accepted only for SRV operations when every available twin has the canonical raw-buffer SRV shape. Missing twins remain null through the existing remap builder; an unexpected twin shape rejects the generation.
- `crates/victory-gpu/src/descriptor/host.rs`: moved contract resolution into `build_legacy_shader_generation`, inside the same `with_legacy_source` snapshot that copies descriptors, clones resource holds, and uploads operation remaps. This closes the gap where shape decisions could otherwise be made against a different heap generation.
- `crates/victory-gpu/src/pipeline/make.rs`: changed the explicit pending-pipeline bridge to accept semantic class/raw-twin hints instead of caller-authored descriptor shapes.
- Tests authored: `uniform_contract_resolution_requires_complete_homogeneous_shapes` covers consistent, mixed, and incomplete shape metadata; `raw_twin_contract_requires_the_canonical_raw_srv_shape` covers canonical and rejected raw-twin metadata. Tests executed: none.
- Limitations: homogeneous-class inference is intentionally conservative and will reject real workloads whose same-class heap contains multiple valid view shapes. Supporting those requires deriving the expected view shape from shader resource semantics (including format/dimension), not loosening this check. Samplers, ordinary worker-factory integration, generation-keyed caching, title descriptor-table migration, heap address/stride remapping, and mesh fallback remain incomplete. Legacy remains disabled and is not tester-ready.
- No Rust build, Windows compilation, CI workflow, D3D12 runtime, or GPU validation was run.

Code commits:
- `2719a1648e09ac67623ed4386e25aff6e73c90c6` — snapshot-backed shape resolver.
- `9be8011bec7049f400419f76a59c046da575cd9a` — use resolver during atomic generation creation.
- `096b3ba484a0acc70eb4cdee7c8104e8ece5af7f` — pass semantic contract hints from Pending.
- `981117e0a450df120ad6c85f99ad7462bd08a713` — resolver regression tests.
- `5fef7e1836458552705b21af5ea4674c09393fb8` — clarify integration contract.

### Legacy root-parameter binding validation (2026-12-08)

- Hardened `LegacyRootParameterPlan` with a reusable structural validator. It verifies the four reserved root indices are contiguous, distinct, and non-overflowing, and that the declared parameter count and DWORD cost match the actual remap-root-SRV plus three-table layout.
- Both graphics and compute descriptor-generation bind helpers now revalidate the plan immediately before issuing D3D12 root-binding calls. Previously they checked only the declared count and DWORD cost, which would not detect a copied or malformed plan with aliased indices.
- Added regression coverage for a valid generated plan, aliased table indices, a truncated parameter count, and an overflowing final index.
- Files changed: `crates/victory-gpu/src/descriptor/legacy.rs` and `crates/victory-gpu/src/descriptor/host.rs`.
- Tests authored: root-plan structural validation cases. Tests executed: none; no Rust build or test run was available in this session. No Windows build, runtime launch, or GPU validation was performed.
- This is a defensive binding-contract fix only. It does not connect the legacy generation to the normal pipeline worker/cache or command recorder, add dynamic sampler translation, solve heterogeneous descriptor-shape inference, or enable the Legacy path. Legacy remains unsupported and not tester-ready.
- Commits: [`4f03836`](https://github.com/ManOfWonders/BrokeBoys/commit/4f038369f48262424fa8f9b56068114652a5a1f1), [`619db40`](https://github.com/ManOfWonders/BrokeBoys/commit/619db404a5145ca03d069561ef669cc41b301489).

### Root-signature allocation preflight hardening (2026-12-08)

- The native legacy root-signature builder now calls the shared `LegacyRootParameterPlan::is_well_formed()` validator before appending any root parameters. This closes a gap where the descriptor bind helpers rejected malformed plans but the root-signature construction helper only compared the declared count and DWORD cost.
- Added regression coverage proving the builder rejects aliased table indices and a truncated parameter count before mutating the root-parameter/range vectors.
- Files changed: `crates/victory-gpu/src/pipeline/host.rs`.
- Tests authored: malformed allocation rejection in `legacy_root_parameter_builder_appends_remap_srv_and_three_typed_tables`. Tests executed: none; no Rust build/test environment was run. No CI, Windows build, title launch, or GPU validation was performed.
- This hardening does not make the legacy path available through the normal `Pending` worker/cache. The generation-specific constructor still requires caller-supplied semantic descriptor contracts and a live `HostHeap`; dynamic samplers and mesh-stage fallback remain unsupported, and the automatic adapter path still fails closed for Legacy.
- Commit: [`1e4c6e6`](https://github.com/ManOfWonders/BrokeBoys/commit/1e4c6e68d4865383335c6d346019653338385e15).


### Legacy source-heap snapshot identity and revision tags (2026-12-08)

- Added a per-host-view-heap identity and monotonic logical-descriptor revision to the coherent legacy snapshot callback. The snapshot callback captures both while the existing all-slot write barrier is held, alongside the typed descriptor map, shapes, raw-twin metadata, and retained resource references.
- `LegacyShaderGeneration` now carries the exact source heap identity and captured revision. This supplies the essential identity component for a future generation-aware pipeline cache and prevents callers from treating generations built from different title heaps as interchangeable.
- The revision advances whenever the legacy descriptor sidecar is updated, including typed-null transitions and raw-twin contract changes. The ordinary resource-only generation builder accepts but intentionally ignores the additional snapshot key.
- Files changed: `crates/victory-gpu/src/descriptor/host.rs`.
- Tests authored: none in this change; existing descriptor planner and snapshot validation tests remain the relevant coverage. Tests executed: none. No Rust build, CI, Windows launch, or GPU validation was performed.
- Limitations: this adds cache-key provenance, not the cache itself. The normal `Pending` worker still does not select the exact heap for each draw, generation invalidation/rebuild is not wired, heterogeneous shape inference and dynamic samplers remain unsupported, and Legacy remains fail-closed. Heap identity/revision tags must not be interpreted as proof that a legacy pipeline is tester-ready.
- Commits: code `7e30da9` and callback compatibility fix `42faa15`.


### Snapshot revision lock-order correction (2026-12-08)

- Tightened the snapshot revision protocol: all three legacy metadata sidecars are now held together until after the revision counter advances. Snapshot creation acquires those same sidecar locks in the same order before reading the revision. This covers metadata updates that do not pass through a Made stripe and prevents a revision value from being observed separately from the sidecar update it represents.
- File changed: `crates/victory-gpu/src/descriptor/host.rs`.
- Tests authored: none. Tests executed: none; no Rust build, CI, Windows launch, or GPU validation was performed.
- This is a consistency correction to the snapshot provenance work, not the missing worker/cache integration. Legacy remains fail-closed.
- Commit: `7c51390`.


### Exact title view-heap lookup for legacy generation construction (2026-12-08)

- Added `descriptor::with_view_host_heap`, which resolves the exact shader-visible title view-heap handle supplied by command-list state to its own lazily-created host mirror. The registry read lock keeps the title heap alive for the callback, and sampler heaps are rejected.
- This avoids the unsafe behavior of selecting `with_view_heap`'s largest already-created view heap when the draw actually uses another heap. It is the correct lookup primitive for a future draw-time generation builder.
- File changed: `crates/victory-gpu/src/descriptor.rs`.
- Tests authored: none. Tests executed: none; no Rust build, CI, Windows launch, or GPU validation was performed.
- Limitations: this adds exact lookup but does not yet invoke the legacy pipeline constructor from draw/dispatch. Pipeline variant caching, descriptor revision invalidation, heterogeneous descriptor inference, dynamic samplers, and raw-address remapping remain outstanding. Legacy stays fail-closed.
- Commit: `80177bb`.


### Legacy generation freshness check (2026-12-08)

- Added `HostHeap::legacy_generation_is_current`. It verifies both the exact host-heap identity and captured descriptor revision while holding the same Made barrier and metadata sidecar locks used by snapshot construction. A future cache can reject a generation after any logical descriptor update instead of reusing stale mappings.
- The check intentionally does not mutate or rebuild generations, and it does not claim the GPU-visible descriptors can be updated in place. Callers must build a new immutable generation when the check fails and retain old generations until their submitted lists retire.
- File changed: `crates/victory-gpu/src/descriptor/host.rs`.
- Tests authored: none. Tests executed: none; no Rust build, CI, Windows launch, or GPU validation was performed.
- Outstanding: normal draw/dispatch pipeline variant creation and cache wiring, semantic shape resolution for heterogeneous heaps, dynamic samplers, title-table migration, raw address/stride mapping, and mesh fallback. Legacy remains disabled/fail-closed.
- Commit: `48e1162`.


### Draw-time stale-generation rejection (2026-12-08)

- Connected the exact title-heap lookup and generation freshness check to the legacy branch of `State::bind` in `crates/victory-gpu/src/draw.rs`.
- Before a legacy PSO binds its compact descriptor heap, the recorder now verifies that the generation belongs to the exact view heap currently bound in that command-list state and that the source descriptor revision is unchanged. If the heap was switched, destroyed, unavailable, or rewritten, the draw is rejected rather than binding stale descriptor copies.
- This is a safety gate, not automatic regeneration: the normal pipeline worker/cache still does not construct or replace a generation for each heap/revision. Existing in-flight submissions continue to retain their immutable generation through the command-list retention path.
- Tests authored: none. Tests executed: none; no Rust build, CI, Windows launch, or GPU validation was performed.
- Remaining readiness blockers include normal worker/cache generation creation, descriptor-shape inference for heterogeneous heaps, dynamic samplers, complete title-table/raw-address migration, mesh fallback, and hardware validation. Legacy remains fail-closed unless a valid generation is explicitly supplied.
- Commit: `13dfcc8`.


### Descriptor-revision-keyed legacy PSO variant cache (2026-12-08)

- Added `HostHeap::legacy_snapshot_key`, which captures exact host-heap identity and descriptor revision under the same Made/sidecar barriers used by generation construction.
- `Pending` now owns a separate legacy-variant cache keyed by heap identity, descriptor revision, and a digest of register-space allocation plus semantic operation hints. The explicit `make_legacy_generation_pipeline` entry point returns shared `Arc<HostPipeline>` variants and reuses a cache hit only after revalidating the generation against the live heap snapshot.
- A descriptor write changes the revision and therefore selects a different variant. A generation that becomes stale during construction is not inserted. Cache ownership is bounded to eight entries; clearing cache ownership does not invalidate variants retained elsewhere by command-list/submission ownership.
- Added a unit test for key separation across heap identities, descriptor revisions, and binding-contract digests: `legacy_variant_keys_separate_heap_revisions_and_contracts`.
- Files changed: `crates/victory-gpu/src/descriptor/host.rs`, `crates/victory-gpu/src/pipeline/make.rs`.
- Tests authored: the cache-key regression test above. Tests executed: none; no Rust build, CI, Windows launch, or GPU validation was performed.
- Important limitation: this makes the explicit legacy-generation factory cacheable but does not yet connect it to the ordinary pipeline worker or automatically discover descriptor-shape hints from arbitrary shader operations. Dynamic sampler support, heterogeneous descriptor inference, full title-table/raw-address migration, mesh fallback, and hardware validation remain outstanding. Legacy stays fail-closed for unsupported inputs.
- Commits: `a31fe41`, `3a3fc6f`, `fb2b886`, `8db939e`, `40541b6`.


### Legacy pipeline cache contract hashing hardening (2026-12-08)

- `crates/victory-gpu/src/pipeline/make.rs`: replaced the legacy variant cache's ad-hoc concatenated contract hash with a versioned, length-prefixed digest. The digest now encodes the reserved register-space count and operation-hint count, in addition to the fixed register spaces, remap register/space, and every hint's sampler/nonuniform/bounded flags, descriptor class, raw-twin flag, and DXIL props.
- This prevents ambiguous sequence boundaries from causing distinct caller-supplied binding contracts to share the same serialized hash input. The digest version tag also makes future contract-format changes explicit.
- Added `legacy_contract_digest_length_prefixes_variable_sequences`, covering deterministic hashing and distinct sequence boundaries / operation-hint counts.
- Tests authored: the cache-contract digest regression test. Tests executed: none. No Rust build, unit-test run, CI workflow, Windows compilation, D3D12 runtime, or GPU validation was performed.
- Limitation: this hardens identity for the explicit legacy-variant cache only. It does not connect that cache to ordinary worker selection, infer heterogeneous descriptor shapes, migrate dynamic samplers/title tables/raw-address stride mapping, or implement mesh fallback. Legacy remains fail-closed and is not tester-ready.
- Code commits: `d1e42fe` (digest format) and `e0dd8f9` (test signature type correction).


### Legacy runtime-integration dependency audit (2026-12-08)

- Audited the ordinary pipeline worker in `crates/victory-gpu/src/pipeline/make.rs` against command-list selection/binding in `crates/victory-gpu/src/draw.rs`. The worker's `Pending::make` creates the ordinary `HostPipeline` from translated shaders and graphics state; it has no command-list state or exact title view/sampler heap handle. The exact view heap becomes available later in `State::bind`, where the command-list state also knows the paired sampler heap.
- This confirms that simply calling `make_legacy_generation_pipeline` from `Pending::make` would be incorrect: it could select no heap or the wrong heap, and it would build a generation before the draw's actual heap/revision is known. The next integration must enqueue a generation-specific worker request keyed by the exact view-heap identity/revision plus sampler-heap identity/revision, then let draw/dispatch binding select only a completed matching variant. It must not block the title recording thread on descriptor copying or driver compilation.
- The current draw recorder explicitly rejects generations that still need title descriptor tables or dynamic samplers. That is intentional: binding a compact resource heap replaces the title's single shader-visible resource heap, so table offsets and samplers cannot continue to refer to the old heaps. The ordinary table allocator also still runs after the generation bind and must be migrated or bypassed for each legacy stage before this guard can be relaxed.
- The shader lowering metadata preserves operation IDs, DXIL resource-property words, instruction sites, and complete source trees (`Loaded`, `Fetched`, `Phi`, `Select`, `Lanes`, and `LanePhi`). The source tree proves where descriptor indices originate, but it does not by itself prove the native D3D12 view dimension/format/stride. The current class mapping recognizes only the existing resource-property class encodings; shape selection must be tied to the actual resource-consuming IR/DXIL operation and all paths to that operation, not guessed from the index source or from one property word.
- Sampler operations are retained in the operation inventory but are rejected by the current second-pass emitter. A separate immutable sampler generation already exists at the host layer, but its remap and heap are not yet attached to the pipeline root contract or retained/bound alongside the resource generation.
- Mesh-stage pipelines remain outside the current legacy stage-order contract. A real fallback needs a compute translation that preserves mesh workgroup behavior and outputs, plus conventional vertex/index output buffers and indirect graphics draws. Unsupported payload, shared-memory/barrier, output, or primitive-culling semantics must return an explicit unsupported result rather than silently substituting a different shader.
- Files audited: `crates/victory-gpu/src/pipeline/make.rs`, `crates/victory-gpu/src/draw.rs`, `crates/victory-gpu/src/descriptor/host.rs`, `crates/victory-gpu/src/descriptor/legacy.rs`, `crates/victory-shader/src/emit/mod.rs`, and `crates/victory-shader/src/resource.rs`.
- Tests authored: none in this audit. Tests executed: none. No Windows build, automated test run, CI run, runtime launch, or GPU compatibility test was performed.
- Status: this is an architecture/dependency audit, not implementation completion. All seven requested items remain open; Legacy remains fail-closed and is not tester-ready.


### Legacy variant-cache worker contention reduction (2026-12-08)

- Updated `crates/victory-gpu/src/pipeline/make.rs` so the per-`Pending` legacy-variant cache mutex is held only for lookup and insertion, not while copying a descriptor generation or compiling the generation-specific host PSO.
- The builder now revalidates the descriptor generation before insertion, then performs a second cache lookup under the mutex. If another worker already published a still-current variant for the same exact heap ID, revision, and contract digest, the duplicate builder returns that existing variant. Stale entries are removed; cache bounds and submission-held `Arc` lifetimes remain unchanged.
- This removes one avoidable serialization point when multiple worker requests converge on the same pending pipeline. It does not itself add legacy work items to the ordinary queue, schedule generation construction, or select variants from draw recording; those remain open integration work.
- Tests authored: none. Tests executed: none. No Windows build, CI run, runtime launch, or GPU validation was performed.

### Windows validation gate confirmed (2026-12-08)

- Verified that `.github/workflows/ci.yml` already runs on pushes to `a-publier` using `windows-latest` and the pinned Rust toolchain.
- The workflow covers workspace Clippy with default and all features, default and diagnostics workspace tests, a locked release workspace build, and the diagnostics launcher build. Its final gate fails unless all four validation jobs pass.
- No duplicate workflow was added. The next validation step is to use the existing push-triggered workflow on this branch and inspect its actual run result; the presence of a workflow is not evidence that the current branch passes it.
- This CI cannot prove adapter compatibility, runtime descriptor correctness, mesh fallback behavior, or performance on RX 5700 XT / RTX 20-series / GTX hardware. Those remain separate runtime validation requirements.
- Files inspected: `.github/workflows/ci.yml`, `crates/victory-gpu/src/pipeline/make.rs`, `crates/victory-gpu/src/draw.rs`, `crates/victory-gpu/src/descriptor/host.rs`, `crates/victory-gpu/src/descriptor/legacy.rs`, and `crates/victory-shader/src/emit/lower.rs`.
- Tests authored: none in this audit. Tests executed: none locally. A branch push will trigger the repository's existing Windows CI; results must be checked before claiming a pass.
- Status: this confirms the automated validation gate, not completion of legacy worker scheduling, heterogeneous descriptor inference, dynamic sampler binding, title-table/raw-address migration, or mesh fallback. Legacy remains unsupported and not tester-ready.


### Preserve descriptor-consuming instruction semantics (2026-12-08)

- Extended shader-lowering provenance for each dynamic descriptor use with the consuming instruction family: image versus buffer.
- The classification is taken from the actual instruction at the recorded IR site. Uses that do not resolve to a recognized image/buffer instruction are rejected rather than assigned a guessed family.
- Carried this field into the host-facing shader metadata without changing the existing DXIL operation signature or deduplicated operation IDs.
- This is an intermediate semantic constraint, not full heterogeneous-shape support: image/buffer family does not determine texture dimension, array/mip layout, format, or structured/raw stride. The host must still resolve those from the exact live descriptor snapshot and reject any operation whose candidate set is ambiguous or incompatible.
- Tests authored: none. Tests executed: none. No local build, Windows CI, runtime launch, or GPU validation was performed.
- Status: semantic provenance groundwork committed; Legacy remains fail-closed and is not tester-ready.


### Use shader access family to narrow heterogeneous descriptor candidates (2026-12-08)

- Extended the host-side semantic contract hint with the image-versus-buffer access family recorded at the exact shader instruction site.
- Shape resolution now partitions descriptors of the expected CBV/SRV/UAV class by the live shape's buffer flag. Image operations consider non-buffer views; buffer operations consider buffer views. A missing shape still rejects the candidate set because it cannot safely be assigned to either family.
- Mixed buffer/texture SRV heaps can now resolve independently when each operation's family has one homogeneous exact shape. Different dimensions or formats within the selected family remain rejected. Raw-twin contracts are accepted only for buffer operations and still require the canonical raw SRV shape.
- Added regression coverage for a mixed SRV heap where an image operation resolves the texture shape and a buffer operation resolves the buffer shape.
- Bumped the legacy pipeline contract digest domain to v3 and included the access-family field so cache entries cannot alias across different shader-use semantics.
- Files changed: `crates/victory-gpu/src/descriptor/legacy.rs`, `crates/victory-gpu/src/pipeline/make.rs`.
- Tests authored: mixed buffer/image shape-family resolution. Tests executed: none; no Rust build, CI, Windows launch, runtime, or GPU validation was performed.
- Status: this narrows one dimension of heterogeneous-shape ambiguity; exact texture dimensions/formats and multiple buffer formats/strides still need stronger per-operation metadata. Legacy remains fail-closed and is not tester-ready.


### Reject conflicting semantics on deduplicated operation IDs (2026-12-08)

- Hardened shader source-provenance validation so every use site associated with one deduplicated dynamic operation ID must agree on the image-versus-buffer access family.
- This is required because operation remap contracts are currently keyed by the deduplicated DXIL operation signature. If identical signatures appear at both image and buffer use sites, selecting either family would misdescribe at least one use; the complete operation is therefore rejected until the lowering/remap model can split those semantics safely.
- Added a regression test for conflicting access families and updated test fixtures for the expanded public provenance record.
- No build or tests were executed. Legacy remains fail-closed and unsupported.


### Derive pipeline access contracts from lowering provenance (2026-12-08)

- Added `LegacyHeapOperationInventory::checked_contract_hints_from_sources`. It validates the complete operation/source bridge, derives image-versus-buffer semantics from each `HostHeapOperationSource`, and refuses missing or contradictory per-operation provenance.
- Wired the explicit legacy pipeline-generation entry point to use those derived hints. It no longer accepts an independently supplied access-family list, eliminating a mismatch opportunity between shader lowering metadata and caller-provided contract hints.
- The caller still supplies one raw-twin policy flag per operation. That policy depends on title resource-layout guarantees and cannot safely be inferred from the instruction family alone.
- Added a focused regression test for successful derivation and rejection of contradictory source metadata.
- This remains an explicit construction path, not normal pipeline-worker/renderer selection. No build or tests were executed; Legacy remains unsupported.

### Reject same-family heterogeneous image shapes (2026-12-08)

- Extended the descriptor-contract regression coverage to include two image SRVs with the same dimension but different formats. Image-versus-buffer provenance cannot distinguish those views, so the resolver must reject the operation rather than choose the first matching descriptor or build a potentially incompatible typed-null/remap contract.
- This confirms the current boundary: the live heap snapshot supplies exact ten-dword descriptor shapes, and shader lowering supplies image-versus-buffer use family, but neither source proves which of multiple image formats (or texture dimensions) a dynamic descriptor index can select.
- No format/dimension inference was fabricated from the DXIL resource-property words. Supporting these cases requires stronger operation-level typing or a safe runtime strategy that preserves all possible view shapes; until then the generation remains fail-closed.
- File changed: `crates/victory-gpu/src/descriptor/legacy.rs`.
- Test authored: same-family image SRVs with differing formats are rejected. Tests executed: none; no local Rust build, Windows CI, runtime launch, or GPU validation was performed.
- Status: this is a safety regression test, not broader heterogeneous-shape support. Legacy remains unsupported and not tester-ready.

### Trace raw-buffer stride and address side tables (2026-12-08)

- Inspected the existing view-heap metadata path in `crates/victory-gpu/src/descriptor/host.rs` and the shader ABI in `crates/victory-shader/src/emit/shader.rs`.
- The existing `SLOT_STRIDES` root SRV is not just a stride array: its upload contains one dword per original title heap slot (stride plus integer-format flags), followed by a two-dword-per-slot `VIEW_ADDRESSES` table. The address table stores original title buffer-view addresses and ray-tracing-structure addresses.
- The normal renderer binds this metadata through the existing `heap_buffers` path and retains its upload resource on the command list. The legacy descriptor-generation binder currently binds only its remap root SRV and typed descriptor tables; no separate legacy-owned metadata snapshot or address-translation contract is carried by `LegacyShaderGeneration`.
- Important distinction: descriptor remap indices and the original source-slot indices used by `SLOT_STRIDES`/`VIEW_ADDRESSES` are different namespaces. Reindexing the descriptor alone does not translate title addresses to host-copy addresses. A raw-twin operation must preserve the original source-slot association for stride/format metadata while selecting the raw SRV lane for descriptor lookup.
- No speculative address rewriting was added. The safe next implementation is to make the legacy generation explicitly own a coherent source-slot metadata snapshot (or prove and enforce reuse of the original live table), bind the corresponding root SRV through the legacy root plan, and retain it through submission retirement. Any pointer-address translation must then use the same host-memory mapping contract as the existing `SLOT_MEMORY` path; copying title addresses unchanged is not equivalent to host GPU addresses.
- Status: investigation only; no runtime behavior changed. Legacy remains unsupported. No Rust tests/build, Windows build, CI run, D3D12 launch, or GPU validation was performed.


### Reconcile legacy raw-buffer metadata with the existing address ABI (2026-12-08)

- Rechecked the root-signature builder in `crates/victory-shader/src/emit/host.rs`, the legacy draw binder and root-view loop in `crates/victory-gpu/src/draw.rs`, the view-heap metadata allocator/writer in `crates/victory-gpu/src/descriptor/host.rs`, and the shader ABI in `crates/victory-shader/src/emit/shader.rs`.
- Correction to the earlier investigation: the legacy root-signature builder already preserves all stage-declared root CBV/SRV/UAV views, including the special `SLOT_STRIDES` and `SLOT_MEMORY` SRVs. At draw time, the existing special-root handling binds `SLOT_STRIDES` through `heap_buffers` and binds `SLOT_MEMORY` through `memory_ready`; the command list retains the stride upload resource. The address side table deliberately contains original title addresses, while `SLOT_MEMORY` maps title addresses to host memory copies. Therefore a separate generation-owned metadata upload is not automatically required and should not be added without proving a missing lifetime or snapshot guarantee.
- The actual unresolved task is shader-side integration: legacy descriptor operations must preserve original source-slot identity for stride/address metadata while selecting the correct compact descriptor lane (including raw twins), and address-consuming translated code must continue to resolve title addresses through the existing `SLOT_MEMORY` directory. The descriptor-remap index and source-slot metadata index must never be conflated.
- No code behavior changed in this audit. No tests, Rust build, Windows CI, D3D12 launch, or GPU validation were performed. Legacy remains unsupported and not tester-ready.


### Verify the explicit legacy second-pass shader path (2026-12-08)

- Traced `HostPipeline::new_legacy_generation` in `crates/victory-gpu/src/pipeline/host.rs` through `Shader::translated_legacy`, `emit_with_legacy_bindings`, and `Lower::descriptor_heap_handle` in `crates/victory-shader/src/emit/lower.rs`.
- Confirmed the explicit generation builder does run a second shader translation against the immutable `LegacyShaderGeneration`: each stage receives its operation binding, dynamic resource handles are rewritten through the compact typed descriptor-table lookup, and the resulting stage inventory/provenance is checked against the generation before the native PSO is created. The pipeline retains the generation, and draw binding retains it through command-list submission ownership.
- This corrects older README wording that described remapping as metadata-only or the GPU generation as unimplemented. Those statements described an earlier intermediate stage and are no longer current.
- The verified path is still only an explicit factory, not normal worker scheduling/selection. It rejects dynamic samplers, and draw-time preconditions reject pipelines that still require title descriptor tables. Mesh fallback is also explicitly rejected. Descriptor-shape ambiguity and real Windows/GPU validation remain open.
- No code changed in this audit. No tests, Rust build, Windows CI, runtime launch, or GPU validation were performed.


### Trace the normal pipeline-worker integration boundary (2026-12-08)

- Followed `Pending::new`, `pipeline::ready`, `start`, the worker queue and `Pending::make` in `crates/victory-gpu/src/pipeline/make.rs`, plus the normal `HostPipeline::new` and draw selection path in `crates/victory-gpu/src/pipeline/host.rs` and `crates/victory-gpu/src/draw.rs`.
- The normal queue currently schedules one heap-independent `Pending` job. Its worker calls `Pending::make`, which invokes `HostPipeline::new` and stores one result in `Pending::made`. The ordinary ready path returns that single result; it has no title descriptor-heap identity or descriptor revision.
- The explicit legacy factory is correctly keyed by `(heap_id, revision, binding_contract)` and rechecks the generation against the live heap. However, its caller currently must provide a live `HostHeap`, raw-twin decisions, register-space allocation and remap registers. The title heap is only known to the draw recorder's current command-list state. Passing a borrowed registry heap into the existing asynchronous queue would outlive the registry guard, while caching one legacy PSO in `Pending::made` would incorrectly share it across heaps/revisions.
- Safe integration therefore requires a separate worker job/request carrying a stable heap identity and an owned lifetime-safe heap handle or a snapshot captured under the descriptor registry's guard, plus resolved binding configuration. Completion must populate a per-`LegacyVariantKey` result rather than `Pending::made`; draw selection must request the variant for its exact bound heap and revision, then retain it through command-list submission. If the descriptor revision changes while the job runs, the result must be discarded and retried/queued for the new revision.
- No code behavior changed in this audit. This is a concrete architecture blocker, not a completed integration. No Rust tests/build, Windows CI, runtime launch, or GPU validation were performed. Legacy remains unsupported and not tester-ready.



### Confirm draw-time heap identity and variant-selection boundary (2026-12-08)

- Re-audited the current command-list path in `crates/victory-gpu/src/draw.rs`. `State::bind` receives an already-selected `HostPipeline`, and the command-list state carries the exact title heap handles in `self.heaps`. The draw binder checks a legacy generation against `self.heaps[0]` through `with_view_host_heap`, rejects a stale heap/revision, and retains a successfully bound generation through the command-list binding path.
- This confirms exact-heap validation exists at bind time, but it is not variant selection: the ordinary pipeline lookup/worker has already produced the `HostPipeline` before `State::bind` is called. The draw binder cannot currently ask the ordinary worker for a legacy variant and then safely wait for its completion.
- The ordinary worker queue in `pipeline/make.rs` carries only `Arc<Pending>`; workers call `Pending::make` and populate the single `Pending::made` slot. A generation-specific request must be a distinct work item carrying an owned request identity (title view heap handle plus descriptor revision and binding contract), and completion must be stored independently from `Pending::made`. Draw selection must choose only a completed variant matching its currently bound heap/revision.
- The existing registry callback is lifetime-safe for synchronous construction because it holds the registry read guard while resolving the title handle and building the generation. It is not an owned asynchronous heap handle. Do not move a borrowed `HostHeap` reference into a worker or assume that a numeric handle alone pins the heap's lifetime. The worker design must either capture a genuinely owned heap/snapshot object under the registry guard or arrange a registry-mediated build that holds the guard for the complete snapshot operation without blocking title recording on PSO compilation.
- The current binder's preconditions still reject title descriptor tables and dynamic samplers. Even after a worker variant exists, selection must not enable Legacy for these cases until their heaps and root bindings are migrated. A legacy bind replaces the shader-visible resource heap, so any later ordinary pipeline on the same list must restore the title heap before use.
- No code behavior changed in this audit. No tests, Rust build, Windows CI, runtime launch, or GPU validation were performed. Legacy remains unsupported and not tester-ready.



### Refine safe heap-registry handoff for legacy workers (2026-12-08)

- Inspected the descriptor registry in `crates/victory-gpu/src/descriptor.rs`. The title `Heap` owns its optional `HostHeap` in a `OnceLock`; it is not an independently reference-counted `Arc<HostHeap>`. The `SHADER_HEAPS` registry stores title heap address ranges and raw `Heap` pointers. Its read lock prevents `Heap::drop` from unregistering/freeing a heap while a registry callback uses it.
- The existing `Pending::make_legacy_generation_pipeline_for_title_heap` already resolves the exact captured title-heap handle through `with_view_host_heap`. A worker can therefore capture the numeric title-heap handle and resolve it on the worker thread; it must not capture a borrowed `&HostHeap` or treat the number as an owning reference.
- Important lock-duration issue: the current helper invokes the complete generation builder and `HostPipeline::new_legacy_generation` inside the registry callback. That means the registry read lock remains held during native PSO creation, which can take seconds and would unnecessarily block heap destruction/registry writers if moved directly to the worker queue.
- Safer two-phase design: (1) on the worker, resolve the exact heap under the registry read lock and build an immutable descriptor/resource generation plus its captured heap ID/revision/contract key; (2) release the registry lock before native PSO compilation; (3) re-enter the registry callback briefly to confirm that the exact heap handle still resolves to the same heap identity/revision before publishing the result in the per-variant cache. A changed or destroyed heap discards the compiled result. The generation's own resource/descriptor ownership must remain valid independently through PSO creation and command-list submission.
- This gives a concrete safe handoff without inventing an `Arc<HostHeap>`, but the two-phase worker job, queue scheduling, completion notification, and draw-time matching selection are not implemented by this audit. Legacy remains unsupported and fail-closed.
- No code behavior changed. No tests, Rust build, Windows CI, runtime launch, or GPU validation were performed.


### Split the registry lifetime from legacy PSO compilation (2026-12-08)

- Inspected the exact registry callback in `descriptor.rs`, the immutable-generation builder in `descriptor/host.rs`, and the explicit legacy factory in `pipeline/make.rs`.
- Confirmed the registry stores raw title-heap pointers protected by `SHADER_HEAPS`' read lock. The title heap's `HostHeap` is held in a `OnceLock`, not an independently owned `Arc`. The lock is therefore a lifetime guard, not a transferable worker handle.
- The current title-heap helper calls the full explicit factory from inside `with_view_host_heap`. That callback includes generation construction **and** `HostPipeline::new_legacy_generation`, so native driver PSO compilation currently happens while the registry read lock is held. Moving this helper directly onto the worker queue would risk holding the registry lock across slow driver compilation and blocking heap registration/removal.
- Refined the safe worker boundary to two phases: capture an immutable descriptor/resource generation while the exact title heap is protected; release the registry lock before translating/compiling the PSO; then reacquire the registry briefly and verify the same title heap still resolves to the generation's source heap ID and revision before publishing. A changed or destroyed heap must discard the result. The immutable generation must independently own every descriptor/resource needed after the lock is released.
- No source behavior was changed in this audit: the two-phase API, separate legacy queue/completion state, and draw-time variant request are not implemented yet. No Rust tests/build, Windows CI, runtime launch, or GPU validation was performed. Legacy remains fail-closed and unsupported.


### Separate legacy generation capture from native PSO compilation (2026-12-08)

- Refactored `Pending::make_legacy_generation_pipeline_for_title_heap` into a three-phase operation. Phase one resolves the exact title heap under the descriptor registry read guard, checks the per-heap/revision/contract cache, and builds an immutable descriptor/resource generation. Phase two releases the registry guard before second-pass shader translation and native PSO compilation. Phase three resolves the exact title heap again and verifies that the generation's source heap identity and revision are still current before publishing it into the per-variant cache.
- The generation itself owns the copied descriptor heap, remap upload, and resource holds, so it can survive beyond the registry callback. If the title heap disappears or its descriptor revision changes during compilation, the completed PSO is discarded rather than cached.
- This makes the title-heap factory safe to call from a worker without holding the global descriptor registry lock during slow driver compilation. It does **not** yet enqueue this operation on the normal pipeline worker queue, notify waiting draw threads, or request/select a matching variant from draw recording. Dynamic samplers, title descriptor tables, shape ambiguity, mesh fallback, and hardware validation remain blockers.
- File changed: `crates/victory-gpu/src/pipeline/make.rs`.
- Tests authored: none. Tests executed: none; no local Rust build, Windows CI, runtime launch, or GPU validation was performed. Legacy remains unsupported and not tester-ready.




### Provenance-derived raw twins and draw-time legacy variant selection (2026-12-08)

- Fixed the source-contract validation call to use the actual `checked_contract_hints_from_sources(operations, sources)` API, then explicitly compare each derived `raw_twin` bit with the worker request. This prevents a caller-supplied twin policy from disagreeing with the lowering provenance.
- Removed raw-twin guesses from the draw-facing request API. `Pending::legacy_raw_twins` now derives the complete per-operation twin vector from the shader's retained operation/source inventory and rejects missing, sampler, or incomplete contracts. The draw thread now computes only a lightweight key from the Pending shader/state identity, title heap ID/revision, and fixed binding spaces; source inventory, translation metadata access, and raw-twin derivation all run on the low-priority worker.
- Added an audited register-space contract for the experimental variant: user-data/static-sampler space 0 and root-view space 1 remain reserved; typed CBV/SRV/UAV tables use spaces 2, 3, and 4; the remap root SRV uses register 0 in space 5.
- Connected `draw::State::prepare_for` to the exact-heap enqueue/poll API when the developer-only `VICTORY_D3D12_RENDERER=legacy` opt-in is set. A pending, stale, or unsupported variant drops that draw rather than falling back to an unrelated Original PSO. The existing `State::bind` generation path then checks heap freshness, binds the generation-owned descriptor heap/root tables, and marks ordinary heaps dirty so they are restored before a later Original pipeline.
- Important limitation: this does **not** enable the launcher's `VICTORY_D3D12_PATH=legacy`. The shader-host device selector still deliberately rejects that path and enforces the Original SM 6.6/direct-indexing device requirements. The new environment override is only an internal experimental path on a device that already passes the Original device gate; it is not an older-GPU compatibility mode or a tester instruction.
- Dynamic sampler remapping/binding, title descriptor-table migration, broader descriptor-shape support, mesh fallback, lower-shader-model DXIL emission and device selection, Windows build/tests, and actual GPU validation remain open. Legacy is not tester-ready.
- Source changes: `crates/victory-gpu/src/pipeline/make.rs`, `pipeline.rs`, `host.rs`, and `draw.rs`. No Rust build or test run was performed.

### Add an independent, deduplicated legacy-variant worker queue (2026-12-08)

- Added a dedicated legacy worker and queue in `crates/victory-gpu/src/pipeline/make.rs`. It does not consume or reorder the ordinary pipeline worker queues; its thread runs at Windows lowest priority so title recording/streaming work retains priority.
- A request identity is computed before enqueueing from the originating pending pipeline's shader/state identity, exact registered title heap ID, descriptor revision, and a versioned digest of register spaces, reserved spaces, remap register/space, and source-derived operation contracts. This prevents two different title PSOs with identical descriptor signatures from incorrectly sharing one native pipeline. The worker catches per-job panics so one malformed variant cannot terminate the queue, and it moves the strong `Pending` reference out of the job after compilation to avoid pinning old shader/state caches. The worker calls the existing capture/compile/revalidate factory, so descriptor snapshotting and native PSO compilation remain outside the registry lock.
- Requests with the same heap/revision/contract share one in-flight job. The worker rechecks the returned generation's heap ID and revision against the enqueue-time key, so a heap change while queued cannot return a newer generation under an older key. The queue distinguishes pending from completed success; failed or stale builds are removed so a later draw can retry. Completed job-registry entries are bounded. Successful worker records hold only weak pipeline references, so the `Pending`-owned eight-entry cache remains the bounded strong owner; an expired worker record can be rebuilt without pinning old descriptor generations.
- Exposed the queue through `pipeline::request_legacy_variant_for_title_heap`. Direct draws, mesh-dispatch preparation, compute dispatch, and indirect draw/dispatch now use the same enqueue/poll selection when the internal opt-in is enabled. The selected generation PSO is retained in `draw::State` for post-draw work such as buffer-write and probe tracking. `None` means pending or rejected, and callers fail closed rather than substituting another pipeline.
- Draw/dispatch selection and generation binding are now connected behind the internal opt-in. The draw recorder checks the exact title heap/revision before binding, uses the generation-owned descriptor heap/root tables, retains the generation through submission, and marks ordinary heaps dirty so they are restored before subsequent Original work. Raw-twin requirements are derived from lowering provenance. Successful queue records use weak PSO references and release their `Pending` owner after compilation, leaving the `Pending`-owned eight-entry cache as the bounded strong owner.
- No Rust build or tests were run for this change; no Windows runtime or GPU validation was performed. Legacy remains unsupported for testers.

### Trace pipeline identity through the title-pipeline and draw boundary (2026-12-08)

- Audited `pipeline::Pipeline`, `pipeline::host_pipeline`, `make::Pending`, and `draw::State::bind`.
- The title-side `Pipeline` owns `Arc<make::Pending>`, which is the correct long-lived identity for ordinary and future legacy work. However, `pipeline::host_pipeline(this)` currently calls `make::ready(&pipeline(this).host)` and returns only `Option<&HostPipeline>`. By the time `draw::State::bind` runs, it receives that selected `HostPipeline`, not the originating `Pending`.
- The title-side `Pipeline` owns `Arc<make::Pending>`, and `pipeline::pending_pipeline(this)` clones that owned identity for command recording. `draw::State` retains it alongside the raw title handle when `set_pipeline` (or `reset`) is called. It also captures the structure-builder classification while the title handle is known to be live.
- Draw/dispatch preparation now resolves the ordinary ready pipeline through the retained pending handle. The state keeps that Arc alive in a local variable across mutable recording calls, and its internal pipeline lookups no longer need to dereference the title pipeline object. The state also knows the exact bound view heap in `self.heaps[0]` at this preparation boundary. The ordinary path remains the only selected path; this change does not yet request or bind a legacy variant.
- The normal queue's `Queue` and worker still carry only ordinary `Arc<Pending>` jobs and complete through `Pending::made`/the global `DONE` condition variable. A legacy queue needs a distinct request key and completion state so one heap/revision/contract cannot satisfy another request. The immutable generation capture/compile/revalidate factory is suitable as the worker's build operation, but queue scheduling, per-key completion, and actual variant selection/binding remain unimplemented.
- Source changes: `crates/victory-gpu/src/pipeline.rs` and `crates/victory-gpu/src/draw.rs`. Tests authored: none. Tests executed: none; no local Rust build, Windows CI, runtime launch, or GPU validation was performed. Legacy remains unsupported.


### Define independent shader-side sampler bindings (2026-12-09)

- Added `LegacySamplerDescriptorBinding` and separate sampler-remap/table fields to `victory_shader::emit::LegacyShaderBindings`. The contract now distinguishes resource operations from sampler operations and validates each against its own operation ID, dense source-slot remap offset, descriptor-table range, and register space.
- Validation requires sampler operations to use the sampler DXIL resource class (14), requires the sampler remap SRV and sampler descriptor table to use distinct register spaces, and prevents either from aliasing the resource remap or CBV/SRV/UAV table spaces. Mixed resource/sampler inventories must be completely and uniquely covered.
- The current GPU-side stage-plan adapter explicitly supplies no sampler binding yet, and the legacy generation builder still rejects dynamic samplers. This commit defines and tests the shader contract only; it does not emit sampler handles, create/bind the sampler root table, bind both D3D12 heaps together, or retain a sampler generation through submission.
- Added a focused unit test covering a valid mixed contract plus wrong register-space, wrong operation identity, and remap-offset overflow cases. The test is authored but not executed. No Rust build, Windows CI, DXIL validation, runtime launch, or GPU validation was performed. Legacy remains unsupported and not tester-ready.


### Dynamic sampler shader-emitter routing (2026-12-09)

- Added `Shader::legacy_sampler_table_handle`, which loads a sampler's dense source-slot remap from its separate root SRV, bounds-checks the mapped sampler index against the sampler table, uses sampler descriptor class 3, and selects initialized null sampler index 0 for invalid source slots or corrupt remap values.
- Wired the second-pass lowerer to select `LegacyShaderBindings.sampler_operations` for dynamic sampler operations and `LegacyShaderBindings.operations` for resource operations. It verifies the sampler binding's table metadata against the separate sampler-table contract before emitting the handle.
- Comparison samplers are supported by validating the sampler resource class while preserving the comparison flag in the annotated DXIL properties.
- Added a focused shader-emitter unit test for ordinary and comparison sampler handles, out-of-range remap offsets, invalid table bounds, and non-sampler properties.
- Important limitation: the GPU-side pipeline planner still rejects dynamic sampler operations and does not yet construct the sampler root SRV/table bindings. Therefore this emitter path is not reachable through the active Legacy pipeline generation yet. D3D12 sampler-heap creation/binding and submission retention are still missing. The test is authored but not executed; no Rust build, Windows/DXIL validation, runtime launch, or GPU validation was performed. Legacy remains unsupported and not tester-ready.


## 2026-12-09 — Legacy sampler source identity

- Legacy sampler generations now retain the exact source title-heap identity and metadata revision captured while the sampler heap's slot-write barrier is held.
- The low-level graphics and compute paired binders reject a sampler generation whose source heap identity is missing, whose revision is zero, or whose source heap is the same heap as the resource generation.
- This is an identity guard, **not** proof that independently captured resource and sampler generations belong to one atomic snapshot. The unified two-heap generation builder still needs to consume `with_legacy_resource_sampler_sources` and validate both revisions together before publication.
- Dynamic sampler operations remain disabled in the active pipeline path. No older-GPU support claim is made.
- Verification in this change was source inspection and GitHub file read-back only. No Rust build, tests, Windows runtime, or GPU validation was performed.


## 2026-12-09 — Stage-local sampler binding bridge

- Added `LegacyShaderGeneration::stage_bindings_with_sampler` in `crates/victory-gpu/src/descriptor/host.rs`. It derives stage-local resource and sampler operation bindings from the generation's existing pipeline-wide plan, preserving stage-local operation IDs while keeping remap offsets pipeline-global.
- The bridge requires the resource remap register/space to match the generation's immutable shader contract and validates the supplied sampler table range before producing bindings.
- This is a binding-contract bridge only. It does not create a unified resource/sampler snapshot, prove two separately built generations are paired, install the sampler root signature, or enable dynamic samplers in the active renderer. Dynamic sampler handling remains fail-closed.
- Verification: source edit committed to `a-publier`; no Rust build, tests, Windows runtime, or GPU validation was run.


## 2026-12-09 — Reject independently captured sampler heaps

- Tightened both graphics and compute paired binders: a sampler generation must now carry the resource heap identity and revision from the exact same paired snapshot as the resource generation.
- The existing standalone sampler-generation builder marks its result as unpaired. Such a generation is retained as a useful construction primitive, but the paired binders now reject it rather than accepting an unrelated sampler heap merely because its source heap ID differs.
- This deliberately closes an unsafe acceptance gap; it does not yet add the paired generation builder. Dynamic sampler support remains disabled until that builder, root-signature integration, and active pipeline wiring are complete.
- Verification: source and documentation commits were pushed; no Rust build, tests, Windows runtime, or GPU validation was run.



## 2026-12-09 — Pair-validated stage binding contract

- Added `LegacyShaderGeneration::stage_bindings_for_sampler_pair`. It accepts the sampler generation directly and checks that it carries the exact resource heap identity and revision owned by the resource shader generation before deriving stage-local sampler bindings.
- The helper also rejects missing sampler source identity/revision, an aliased source heap, a missing sampler remap GPU address, and a sampler table count that differs from the sampler heap's actual descriptor count.
- This closes a caller-side validation gap between the previously added stage binding bridge and the low-level paired command-list binders. It does **not** build the two heaps from one snapshot or wire the path into active pipeline creation; those remain the next integration tasks.
- Dynamic sampler operations remain disabled in the active renderer. No Rust build, tests, Windows runtime, or GPU validation was performed.


## 2026-12-09 — Sampler generation tied to the resource snapshot

- Added `HostHeap::build_legacy_sampler_generation_for_resource`. It uses the paired resource/sampler snapshot helper and refuses to build unless the already-created resource shader generation still matches the resource heap identity and revision captured under both heaps' write barriers.
- The sampler descriptor copies, dense sampler remap upload, and resource holds are completed while both source heaps remain write-locked. The resulting sampler generation records `paired_resource_source` from that exact snapshot, allowing the pair-validated stage-binding helper and command-list binders to accept it.
- This is a guarded two-step construction: the resource generation must be built first, and if its source heap changes before the paired sampler snapshot, sampler construction rejects. The resource heap is not recopied here; matching identity plus unchanged revision proves it still represents the captured resource snapshot.
- The older standalone sampler builder remains unpaired and is rejected by paired binders. Dynamic samplers are still not enabled in the active pipeline path; root-signature and pipeline construction integration remain outstanding.
- Verification was source read-back only. No Rust build, tests, Windows runtime, or GPU validation was performed.


## 2026-12-09 — Centralize paired sampler-generation validation

- Extracted a pure validator for the shared safety contract used by stage binding and both graphics/compute command-list binders: nonzero resource/sampler heap identities and revisions, distinct heaps, exact paired resource identity/revision, a valid remap GPU address, and a matching nonzero sampler table/heap count within the D3D12 sampler-heap limit.
- Routed the three call sites through that one validator so their acceptance rules cannot drift independently.
- Added focused unit coverage for missing identities/revisions, stale resource revisions, absent pairing, zero remap addresses, zero/oversized counts, aliased heaps, and table-count mismatches. Tests are authored but have not been run.
- This is validation consolidation only. Dynamic samplers remain rejected by the active pipeline factory; sampler-heap discovery, generation ownership in the pipeline object, root-signature construction, and active stage binding are still not integrated. No legacy or older-GPU support claim is made.
- No Rust build, tests, Windows CI, runtime launch, or GPU validation was performed.


## 2026-12-09 — Exact sampler-heap registry resolution

- Added Windows-only `descriptor::with_sampler_host_heap`, the sampler-class counterpart to the existing exact view-heap resolver. It resolves only the caller-supplied registered heap handle, rejects a view heap, and holds the shader-heap registry read lock while obtaining and using the host mirror.
- This gives the next pipeline-integration step a lifetime-safe way to resolve the exact title sampler heap rather than guessing from heap size or selecting a different registered heap.
- This is a registry primitive only. The active legacy pipeline factory still rejects sampler operations; it does not yet request the sampler handle, include sampler heap identity/revision in its cache key, build the paired generation, append sampler root parameters, or bind it during draws. Dynamic samplers and older-GPU legacy rendering remain unsupported.
- Source read-back is the only verification. No Rust build, tests, Windows CI, runtime launch, or GPU validation was performed.

## 2026-12-09 — Exercise sampler root-signature assembly

- Added focused host-side unit coverage for appending the separate sampler remap root SRV and sampler descriptor table after the resource remap and CBV/SRV/UAV tables.
- The test checks the final root-parameter ordering and sampler range type/count, and verifies rejection when the sampler table overlaps a resource register space or the sampler remap aliases the resource remap SRV.
- Updated the existing resource-root test fixture to initialize the sampler fields added to `LegacyShaderBindings`, avoiding a stale struct literal after the sampler contract expansion.
- This validates root-parameter construction in isolation only. The active Legacy pipeline factory still rejects dynamic sampler operations; sampler-generation ownership, root-plan storage in `HostPipeline`, sampler-aware second-pass translation, and draw/compute binding remain unintegrated.
- Verification: source change committed and queued for read-back. Tests/builds, Windows CI, runtime, and GPU validation were not run.

## 2026-12-09 — Conditional sampler root-signature assembly in HostPipeline

- Connected the separate sampler root-parameter append helper to native host pipeline root-signature construction. When generation-specific stage bindings contain dynamic sampler operations, the builder now reserves the sampler remap root SRV and sampler descriptor table after the resource-generation parameters and includes their three-DWORD cost in the root-signature budget.
- The pipeline builder checks that every stage which supplies sampler metadata agrees on the same pipeline-wide sampler remap register/space and sampler table layout. A disagreement fails pipeline creation rather than serializing a root signature with conflicting bindings.
- Added HostPipeline::legacy_sampler_root to retain the checked sampler root-parameter indices alongside the existing resource root plan. The field is intentionally not consumed by draw binding yet.
- This is a root-signature integration step, not dynamic sampler enablement. Pending still rejects sampler operations before generation construction; it does not yet capture the exact bound sampler heap, build a paired sampler generation, pass sampler-aware bindings into stage translation, or bind/retain both generations on the active draw/compute path. Dynamic samplers and the Legacy renderer remain unsupported.
- Source read-back and commit verification only. Rust tests/builds, Windows CI, DXIL validation, runtime launch, and GPU validation were not run.
- Code commits: c7634e7, 85f9415.


### Exact paired title-heap resolution (2026-12-09)

- Added `with_view_sampler_host_heaps` to resolve the exact resource/view heap and sampler heap captured by command-list state under one shared descriptor-registry read guard.
- The resolver rejects zero handles, identical handles, missing/unregistered heaps, and swapped or incorrect descriptor classes. Both title heap objects remain alive for the full callback; it never substitutes a heap selected by size.
- This is the registry/lifetime half of paired worker integration only. The callback must still use the coordinated two-heap source snapshot helper, and the pipeline worker, cache key, translation, root binding, and command-list binding still do not consume a paired sampler generation. Dynamic sampler operations remain rejected.
- No build, tests, Windows CI, DXIL validation, runtime launch, or GPU validation was performed.
- Code commit: `b8b8ba4`.


## 2026-12-09 — Include the exact sampler heap in legacy job identity

- Threaded the sampler heap handle captured by command-list state through the legacy request API and worker job record.
- The enqueue-time key now snapshots both the exact resource heap and, when one is bound, the exact sampler heap identity/revision using the paired registry resolver. A sampler-heap change can no longer share an in-flight job key with a request made against a different sampler heap.
- Direct, compute, and indirect draw/dispatch request sites now pass the sampler heap captured by command-list state. The worker revalidates that exact sampler heap identity/revision after the resource-only build and discards the result if it changed or was destroyed while the job was queued/compiled.
- An absent sampler heap is represented explicitly as the zero identity; a nonzero but unregistered, aliased, or wrong-class sampler handle is rejected.
- This is request deduplication and identity groundwork only. The worker still builds resource-only generations, sampler operations are still rejected by the active factory, and no sampler-aware PSO translation or draw/compute binding is enabled.
- No Rust build, tests, Windows CI, runtime launch, or GPU validation was performed.


## 2026-12-09 — Make the Pending variant cache sampler-aware

- Extended the immutable legacy PSO cache key with sampler heap identity and revision, matching the enqueue-time job key. Resource-only construction uses an explicit zero sampler identity.
- The exact-title-heap worker now carries the sampler handle into generation preparation and publication. When a sampler heap is bound, both exact heaps are resolved together for cache lookup/preparation and again after PSO compilation; publication is rejected if either snapshot changed.
- This closes a cache-aliasing gap before dynamic sampler generation is enabled. The operation inventory still rejects sampler operations, and the worker still builds a resource-only shader generation. No runtime sampler binding is enabled by this change.
- No Rust build, tests, Windows CI, runtime launch, or GPU validation was performed.


## 2026-12-09 — Paired sampler pipeline integration audit

- Re-read the exact worker factory, generation builder, stage translator, and root-signature constructor before attempting to activate dynamic samplers.
- The current boundary is now explicit in source: `Pending::make_legacy_generation_pipeline_for_title_heap` rejects any operation inventory containing a sampler; `HostHeap::build_legacy_shader_generation` also creates only a resource generation, and its resource remap planner rejects sampler-class remap requests. The existing paired sampler-generation builder is a separate operation that validates a resource generation captured earlier; it is not yet a single constructor for a mixed resource/sampler shader generation.
- `HostPipeline::new_legacy_generation` still calls the resource-only `stage_bindings` bridge. Although the sampler-aware stage bridge and conditional sampler root-signature assembly exist, no sampler generation is owned by `HostPipeline`, no sampler remap/table binding is passed into second-pass translation, and the active draw/compute path therefore cannot safely select the paired binders for these pipelines.
- The sampler heap identity/revision in the worker and PSO cache keys is defensive deduplication/revalidation only. It must not be interpreted as evidence that dynamic sampler operations are enabled.
- The next integration must introduce one checked mixed-operation generation contract: partition resource and sampler operations without changing their original pipeline/stage operation IDs; capture resource descriptors and sampler descriptors/remap from one coordinated two-heap snapshot; retain both generations in the PSO; allocate sampler root bindings using the already-validated register-space rules; translate every stage through `stage_bindings_for_sampler_pair`; then bind both shader-visible heaps in one `SetDescriptorHeaps` call and retain both generations through submission. Until all of those pieces are connected, the current fail-closed sampler rejection is intentional.
- Verification for this audit: GitHub source read-back only. No Rust build, tests, Windows CI, DXIL validation, runtime launch, or GPU validation was performed. Dynamic samplers and the Legacy renderer remain unsupported for testers.


## 2026-12-09 — Preserve operation identity across resource/sampler partitioning

- Added a metadata-only partition for the pipeline-wide dynamic descriptor operation inventory. It produces separate resource and sampler operation-ID lists, plus per-stage lists, while retaining the original pipeline-global IDs.
- The partition validates that stage ranges are contiguous, ordered, in-bounds, and cover the complete operation inventory. Malformed or truncated ranges fail closed.
- Added focused unit tests for interleaved resource/sampler operations across stages and malformed stage-range rejection.
- This is the bookkeeping foundation for building two descriptor namespaces without accidentally renumbering operations that shader lowering still identifies by their original stage-local IDs. It does not yet build a mixed generation, enable sampler operations, or change the active fail-closed factory.
- Verification: GitHub source read-back only. No Rust tests/builds, Windows CI, DXIL validation, runtime launch, or GPU validation were performed.
- Code commit: `caf1324`.


## 2026-12-09 — Explicit compact namespace index maps

- Commit: `cafd64a40b7ca0e474b14707d527694634b9dae5` — added `resource_local_by_pipeline_id` and `sampler_local_by_pipeline_id` to `LegacyPipelineHeapOperationPartition`.
- Each pipeline-global operation ID now has an explicit optional index into its compact resource-only or sampler-only namespace. The maps are generated in pipeline order and are checked by the partition unit test against a mixed two-stage inventory.
- This removes a future integration ambiguity: stage membership and global IDs remain stable, while generation builders can address compact namespace-local operation arrays without guessing or re-deriving offsets.
- Scope remains planning metadata only. It does not capture either descriptor heap, create a coordinated mixed generation, enable dynamic samplers, alter renderer selection, or establish runtime readiness. No build, test suite, Windows CI, DXIL translation, or GPU validation was run for this commit.


## 2026-12-09 — Validate the namespace index bridge

- Commit: `fbb6126d711080bf7f87520569deddf557db69ef` — added `LegacyPipelineHeapOperationPartition::is_well_formed` and made partition creation validate its own output.
- The validator checks that every pipeline-global operation appears exactly once, resource and sampler local indices are mutually exclusive and sequential, reverse ID lists agree with those indices, and per-stage lists match the original stage ranges.
- Added negative unit-test cases for a corrupted sampler local index, altered stage membership, and a reordered reverse map. These tests are authored but have not been executed in this environment.
- This is still a checked metadata bridge, not mixed descriptor-generation integration. Dynamic sampler operations remain unsupported by the active Legacy pipeline path; no build, test suite, Windows CI, DXIL translation, or GPU validation was run.


## 2026-12-09 — Stage-local compact namespace projection

- Commit: `98951c3f15e1629046d6c304727487d692b978d5` — added `LegacyPipelineHeapOperationPartition::stage_local_namespace_ids`.
- The helper projects one stage's pipeline-global resource and sampler operation IDs through the validated forward maps and returns compact namespace-local indices in the original per-namespace stage order. It returns `None` for an invalid stage or an unmapped operation.
- Extended the partition unit test to assert the compact resource/sampler indices for both stages and reject an out-of-range stage index.
- This gives generation-planning consumers a direct stage-local bridge without renumbering the shader's original stage-local operation sequence. It does not yet construct or bind a mixed generation. No build, tests, Windows CI, DXIL translation, or GPU validation was run.


## 2026-12-10 — Coordinated resource/sampler operation plan

- Commit: `ba0513da7d0bf7f798ca2afeca6cb1d6e8d8eebf` — added `LegacyCoordinatedShaderOperationPlan` in `crates/victory-gpu/src/descriptor/legacy.rs`.
- The constructor joins an already-validated resource operation plan with a sampler-only dense remap plan and the pipeline-global namespace partition. It checks source-slot domain equality, namespace exclusivity for every operation, and that resource/sampler word offsets are present only in their corresponding namespace.
- The joined plan exposes the validated per-stage compact namespace indices. It is CPU planning/validation only: it does not capture native heaps, construct a mixed native generation, enable sampler operations in `Pending`, or bind command lists.
- This is a narrow integration bridge; the existing fail-closed sampler rejection remains in place until native generation and pipeline wiring are completed. No build, tests, Windows CI, DXIL translation, or GPU validation was run.

- Follow-up commit: `8c5f567ea784b67cfa3d90ac0b20259c41ba65ef` — added `LegacyCoordinatedShaderOperationPlan::is_well_formed` and made construction validate the joined plan before returning it. The validator rechecks both component plans, the bidirectional namespace partition, source-count agreement, and per-operation exclusivity/offset placement.

- Follow-up correctness fix: `15d61747168d8acc6e554e50354a30c7ce4e0893` — removed an invalid assumption that resource and sampler source heaps have equal descriptor-slot counts. They are distinct D3D12 heap namespaces and may have different capacities; the coordinated plan now validates each remap against its own source count instead of requiring equality. This preserves independent bounds domains for the shader's resource and sampler source indices.


## 2026-12-10 — Paired-snapshot coordinated operation planning

- Commit: `b544d305c328dc2e6e7ec63e1c756c4ef53463a5` — added `HostHeap::plan_legacy_coordinated_shader_operations` and `LegacyCoordinatedShaderOperationSnapshot`.
- The new entry point takes the resource and sampler title heaps together and uses `with_legacy_resource_sampler_sources` so both heaps remain write-locked while it resolves resource descriptor contracts, builds the resource operation plan, builds the independent sampler remap, and joins them through `LegacyCoordinatedShaderOperationPlan`.
- The result carries both exact source heap identities and revisions alongside the validated plan. The method is CPU planning only: it does not allocate or copy native descriptor heaps, upload both remaps, create root signatures, or enable dynamic samplers in the renderer. A later native builder must consume this snapshot contract and reject changed revisions.
- Independent source-slot counts are intentionally permitted for resource and sampler heaps. No build, tests, Windows CI, DXIL translation, or GPU validation was run.

- Commit: `12795835b70fdd51d87a478f55e83d3458f32d78` — added `LegacyCoordinatedShaderOperationSnapshot::is_current` in `crates/victory-gpu/src/descriptor/host.rs`.
- The paired CPU planner now returns a snapshot that can directly revalidate both source heap identities and revisions before a later native-generation builder consumes it. The check delegates to the existing paired-lock revision validator, so resource and sampler freshness are checked together rather than independently.
- This is a fail-closed freshness guard only. It does not allocate either shader-visible heap, upload the coordinated remaps, copy descriptors, create a root signature/PSO, or wire the generation into command submission. The unified native paired-generation constructor remains outstanding.

- Commit: `2d8ba2f8cc261d3bcd3cb7ab6c46f8e811f07df6` — hardened `build_legacy_sampler_generation_for_resource` in `crates/victory-gpu/src/descriptor/host.rs`.
- Paired sampler-generation construction now rejects a zero GPU virtual address for its remap upload and invalid CPU/GPU descriptor-heap start handles before copying descriptors. This prevents returning a generation whose shader-visible sampler heap or remap buffer cannot be addressed.
- This is defensive validation around the existing separate sampler builder; it does not make resource and sampler construction one atomic native-generation operation or enable sampler translation in the pipeline.

## 2026-12-10 — Paired native descriptor-generation aggregate

- Commit: `19aeda90c280de0535d979d74c762c9f00b06cd0` — added `HostHeap::build_legacy_paired_descriptor_generations` and `LegacyPairedDescriptorGeneration` in `crates/victory-gpu/src/descriptor/host.rs`.
- The new entry point accepts a resource-only pipeline inventory, builds its immutable resource heap/remap generation, then builds the sampler heap/remap only if the sampler builder can revalidate the exact resource heap identity and revision while both title heaps are write-locked. If sampler construction fails, the unpublished resource generation is dropped rather than returned on its own.
- The returned aggregate rechecks the paired source identities/revisions and required GPU handles, and provides one ownership unit for retaining both native generations through submission retirement.
- Important boundary: this is paired native descriptor-generation orchestration, not yet a mixed resource-plus-sampler shader pipeline. The current resource inventory must contain no sampler operations; sampler operation translation, coordinated remap upload, root-signature/PSO construction, and command-list submission retention are still not fully connected. No build, tests, Windows CI, DXIL translation, or GPU validation was run for this commit.

## 2026-12-10 — Paired-generation command-list retention

- Commit: `1f53845102c8162464f00edca8d374ba161ea801` — added aggregate-aware graphics and compute binders to `HostList` in `crates/victory-gpu/src/host.rs`.
- The new binders validate the paired aggregate, issue the existing single-call resource-plus-sampler heap binding and root bindings, then retain the aggregate as one `Arc` ownership unit. The list clears these references only in its existing reset path, which runs after all submissions of that list complete.
- Existing separate-generation binders remain available; the new path does not silently change current renderer behavior. It also does not yet construct sampler-aware shader bindings or connect the aggregate to `Pending`/PSO creation. No build, tests, Windows CI, DXIL translation, or GPU validation was run.

## 2026-12-10 — Combined resource/sampler root-parameter allocation

- Commit: `0f072854c085932516d03eb71a7e122ad0ec9644` — added `LegacyPairedRootParameterPlan` and CPU-only validation tests in `crates/victory-gpu/src/descriptor/legacy.rs`.
- The planner allocates the four resource parameters followed immediately by the two sampler parameters, rejects index overflow/aliasing, and accounts for the combined eight-DWORD cost against D3D12's 64-DWORD root-signature limit. It revalidates the full six-parameter span before use.
- This provides the shared root-index contract needed by a future paired root-signature/PSO builder. It does not create the native root signature or change pipeline creation. Tests were added but not executed; no build, Windows CI, DXIL translation, or GPU validation was run.

## 2026-12-10 — Paired-generation stage binding bridge

- Commit: `2379569d478ed2e59d8e8d0e8f3362893b9a70d0` — added `LegacyPairedDescriptorGeneration::stage_bindings` in `crates/victory-gpu/src/descriptor/host.rs`.
- The bridge accepts the combined six-parameter root allocation, validates it and the paired heap identities/revisions, derives the sampler descriptor-table count from the captured sampler heap, and delegates to the existing resource-generation sampler-pair validator before producing stage-local shader bindings.
- This removes a caller-controlled table-count mismatch at the stage-binding boundary. It still does not feed the paired bindings through `HostPipeline::new_legacy_generation`, nor does it attach the paired aggregate to a returned PSO or integrate it with the Pending cache/worker. No build, tests, Windows CI, DXIL translation, or GPU validation was run.

## 2026-12-10 — Paired-generation PSO construction bridge

- Commits: `bcc825a3e9a8753ea1b10418d1c25a235738458c` and `3c3c5b7d95d100cf032fd51ac30f07581974ceac` — added `HostPipeline::new_legacy_paired_generation` and explicit paired-generation ownership in `crates/victory-gpu/src/pipeline/host.rs`.
- The constructor translates each selected stage against the supplied paired descriptor aggregate, checks the translated operation/source provenance against the resource generation's stage inventory, and builds the native PSO through the existing legacy pipeline constructor.
- Before returning the PSO, it verifies that the resource and sampler root-parameter plans actually installed by root-signature construction exactly equal the caller's combined `LegacyPairedRootParameterPlan`. The pipeline then retains the paired aggregate as one ownership unit.
- Important boundary: this is a callable construction bridge, not yet active renderer integration. The paired aggregate builder still accepts resource-only operation inventories; it does not yet upload the coordinated mixed resource/sampler operation remap. Consequently this does not yet enable dynamic sampler shader operations or older-GPU Legacy selection. The constructor is currently unused by the live Pending worker/draw path.
- No build, tests, Windows CI, DXIL translation, or GPU validation was run for these commits. Runtime and hardware readiness remain unverified.

## 2026-12-10 — Coordinated mixed-operation remap uploads

- Commit: `8fa78a02d36005c2bc671015f539785b54d142c2` — added `LegacyCoordinatedOperationRemapBuffers` and its validated upload path in `crates/victory-gpu/src/descriptor/host.rs`.
- The upload entry point accepts the coordinated resource/sampler operation plan plus the exact pipeline operation inventory. It revalidates the namespace partition and both operation plans, checks their shared source-slot domain, then uploads the resource remap and the separate dense sampler remap into independent GPU-readable buffers.
- The returned owner keeps both upload resources together and records each namespace's source count, operation count, word count, byte count, and GPU address. Resource and sampler remaps remain separate; this does not interleave sampler words into the five-dword resource-slot map.
- Important boundary: this is the GPU-upload half of coordinated planning, not yet the complete paired native generation. The current paired aggregate builder still constructs a resource-only generation and a separate sampler descriptor generation; it does not yet combine these two operation-remap buffers with the paired native descriptor heaps, shader bindings, command-list root SRVs, and submission retirement. The Pending worker/live draw path remains unconnected.
- No build, tests, Windows CI, DXIL translation, or GPU validation was run. Runtime and older-adapter support remain unverified.

- Follow-up commit: `eaae5c3e69e3f675cfcb49f3ce4f214fc5a2f53d` — added `LegacyCoordinatedShaderOperationSnapshot::upload_operation_remaps_if_current`. It checks both heap identities/revisions before upload and again before returning the paired remap owner, so an intervening title-heap mutation discards the newly allocated uploads. Native descriptor publication must still perform its own final revision check.


## 2026-12-10 — Coordinated remap binding boundary audit

- Follow-up inspection of the paired binders and stage-binding bridge confirms that the coordinated upload owner is not yet consumed by the live paired binding path. LegacyPairedDescriptorGeneration::stage_bindings and the graphics/compute paired binders currently source the sampler remap GPU address from LegacySamplerGeneration::remap_gpu; the separately uploaded sampler buffer in LegacyCoordinatedOperationRemapBuffers is therefore not the address currently translated and bound.
- The next integration must select one canonical sampler remap buffer and use that exact GPU address in all three places: stage-local LegacyShaderBindings, the paired command-list root-SRV binder, and the retained generation owner. It must also ensure the buffer's words were produced from the same coordinated plan and the same resource/sampler heap ID+revision pair as the native descriptor heaps.
- Do not simply replace sampler.remap_gpu with the coordinated upload address in the binder: the current paired builder rejects sampler operations, and the resource shader generation's operation plan is still resource-only. First extend the generation builder to accept and validate the mixed coordinated inventory, then make the canonical remap owner part of the paired aggregate and retain it through submission retirement.
- This audit changes no runtime behavior. No build, tests, Windows CI, DXIL translation, or GPU validation was run.


## 2026-12-10 — Coordinated remap upload validation

- Commit: `d6efb90a09e7fbd0f7e6592db49bccfaf7f5e5f2` — added `LegacyCoordinatedOperationRemapBuffers::is_well_formed` in `crates/victory-gpu/src/descriptor/host.rs`.
- The validator checks both GPU addresses, source-slot domains, exact uploaded word/byte lengths against the coordinated CPU plan, and the sampler operation count against the pipeline inventory. This prevents a stale, truncated, or unrelated remap-upload owner from being treated as the upload for a coordinated plan.
- This is an integrity check only. It does not yet build mixed-operation native resource generations, bind the coordinated sampler-remap GPU address in the shader/root path, or connect the owner to Pending/PSO construction and submission retirement. Source heap revision checks remain a separate required publication guard.
- No build, tests, Windows CI, DXIL translation, or GPU validation was run.


## 2026-12-10 — Coordinated paired owner and sampler-root binding

- Commits `dbc5bbe`, `eac351c`, and `42a7250` add `LegacyCoordinatedPairedGeneration`, a single owner for the paired native descriptor heaps, coordinated resource/sampler remap uploads, and the exact coordinated CPU plan. Construction rejects mismatched source heap IDs/revisions or upload dimensions.
- The owner now exposes stage-local bindings derived from the paired descriptor generation and validates that the sampler operation namespace and source-slot domain match the coordinated upload.
- Added graphics and compute command-list binder entry points for this owner. They bind the paired descriptor heaps/tables through the existing checked binders, then install the coordinated sampler-remap GPU address at the sampler root SRV. The aggregate must be retained through submission retirement by its caller.
- Important remaining limitation: this owner composes an already-built `LegacyPairedDescriptorGeneration` with a coordinated snapshot/upload. It does not yet create the native resource/sampler generations from a mixed inventory, and it does not yet connect this owner to the Pending worker or live draw path. The resource and sampler root parameter plan must also be the exact plan used to create the native root signature.
- No build, tests, Windows CI, DXIL translation, or GPU validation was run.


## 2026-12-10 — Mixed-operation stage contract and canonical remap roots

- Commit `89e0920` updates `LegacyCoordinatedPairedGeneration` to retain the exact `LegacyPipelineHeapOperations` inventory and build stage bindings through `shader_bindings_for_stage_with_sampler` using the coordinated resource plan, sampler table, and stage-local operation ranges. This avoids routing mixed operations through the resource-only paired-generation stage helper.
- The coordinated owner now revalidates the coordinated plan and both uploaded remap buffers before stage translation. The sampler table's register space is explicit in the stage-binding API.
- Commit `801b8c2` updates the coordinated graphics and compute binders to install both canonical remap upload GPU addresses (resource and sampler) at their respective root SRVs after paired heap/table setup.
- This remains an integration boundary, not an end-to-end live pipeline: the native descriptor builder still does not produce its resource generation directly from the mixed inventory; the coordinated owner is not yet retained by HostPipeline/HostList through submission retirement; and the root-signature construction path still needs to consume exactly the same paired root plan. No build, tests, Windows CI, shader translation, or GPU validation was run.


## 2026-12-10 — Pipeline ownership slot reserved for coordinated generations

- Commit `51b23e5` adds an explicit `legacy_coordinated_generation` ownership field to `HostPipeline` and initializes it to `None` in existing constructors. This is deliberately only an ownership slot: the existing `new_legacy_paired_generation` still translates using `LegacyPairedDescriptorGeneration`, not the coordinated mixed-operation owner, so this field is not populated and must not be mistaken for live integration.
- Inspection confirms the next safe step is a coordinated `HostPipeline` constructor that translates each stage from `LegacyCoordinatedPairedGeneration::stage_bindings`, validates the same stage operation provenance, and verifies that the root signature generated by `new_internal` exactly matches the supplied paired root plan. Until that constructor exists, do not pass a coordinated owner to the current paired constructor or claim mixed sampler support.
- The command-list binder still needs an explicit HostList retention method for `LegacyCoordinatedPairedGeneration`; the pipeline ownership slot alone does not establish GPU submission lifetime.
- No build, tests, Windows CI, shader translation, or GPU validation was run.


## 2026-12-10 — Coordinated generation command-list retention

- Commit `8be4233` adds a dedicated `HostList` ownership collection for `LegacyCoordinatedPairedGeneration`, initializes it with each list, and clears it only in the existing list-reset path after the list's submissions have completed.
- Adds graphics and compute entry points that call the coordinated binders and retain the aggregate `Arc` once per list. This closes the aggregate's command-list lifetime boundary when these entry points are used; it does not yet route normal title draws through them.
- The pipeline still has no coordinated constructor and does not populate `HostPipeline::legacy_coordinated_generation`. The existing coordinated native-generation builder also still composes a resource-only descriptor generation with mixed remap planning; exact descriptor-content derivation from the mixed plan remains unresolved.
- The coordinated low-level binders currently call paired binders and then replace the remap root SRVs with coordinated upload addresses. This leaves a transient earlier root assignment to the legacy per-generation remap addresses in the recorded command stream; a follow-up should factor a single binding helper that receives the canonical coordinated addresses directly.
- No build, tests, Windows CI, DXIL translation, or GPU validation was run.


## 2026-12-10 — Coordinated binders use canonical remap addresses directly

- Commit `c93db7c` removes the coordinated graphics/compute binders' call through the resource-only paired binders. Each coordinated binder now validates the paired heap identities/revisions and sampler table contract, resolves the native descriptor tables, binds both shader-visible heaps together, and installs the coordinated resource and sampler remap GPU addresses directly.
- This removes the prior redundant root-SRV assignments to the resource-only remap uploads from the recorded command stream. It also checks that the resource remap's source domain matches the translated binding's source count and that the sampler table count matches the captured sampler heap.
- This is still a callable infrastructure path, not normal draw-path integration. Coordinated descriptor content derivation, coordinated pipeline construction/ownership, Pending worker publication, and end-to-end validation remain outstanding.
- No build, tests, Windows CI, DXIL translation, or GPU validation was run.


## 2026-12-10 — Coordinated mixed-operation PSO construction bridge

- Commit: `48b81d81049fe3265e4d27b551fdfeec776558c4` — added `HostPipeline::new_legacy_coordinated_generation` in `crates/victory-gpu/src/pipeline/host.rs`.
- The constructor accepts the coordinated paired-generation owner and the combined resource/sampler root plan. For each selected shader stage it requests bindings from that same coordinated owner, performs the second-pass translation, and compares the translated operation signatures and source provenance against the matching stage range in the retained pipeline-wide mixed inventory.
- It then creates the native legacy PSO through the existing root-signature path, verifies that the compiled resource and sampler root parameter indices exactly match the supplied combined plan, and retains the coordinated generation on the resulting `HostPipeline`. The older resource-only paired owner is explicitly left unset.
- This closes the callable coordinated PSO-construction bridge only. It does not connect the constructor to the Pending worker or normal draw path, and it does not fix the remaining native descriptor-generation issue: the coordinated owner still composes a resource-only native descriptor generation with mixed operation/remap planning. Stages with no sampler operations may also still be rejected by the current stage-binding helper; that contract needs a dedicated mixed-stage audit before enabling this constructor in live code.
- No Rust build, tests, Windows CI, DXIL translation, or GPU validation was run. Runtime and older-adapter support remain unverified.


## 2026-12-10 — Sampler-free stages in coordinated pipelines

- Commits `ee94b19` and `fed8198` correct the coordinated stage-binding contract for pipelines where only some shader stages use dynamic samplers.
- The stage-local binding builder now omits both sampler-remap and sampler-table metadata when a particular stage has no sampler operations, matching `LegacyShaderBindings::is_well_formed`. The coordinated owner validates that empty-stage contract rather than requiring every stage to contain a sampler operation.
- This avoids rejecting otherwise valid mixed pipelines solely because a vertex, pixel, or compute stage does not itself access the sampler heap. It does not resolve the separate native descriptor-generation mismatch or connect coordinated PSO construction to Pending/live draws.
- No build, tests, Windows CI, DXIL translation, or GPU validation was run.


## 2026-12-10 — Live source-revision guard on coordinated generations

- Commit `168396b` adds `LegacyCoordinatedPairedGeneration::is_current`.
- The guard validates the retained descriptor aggregate, coordinated operation plan, both remap uploads, and the exact resource/sampler heap identity and revision pair against the live `HostHeap` objects.
- This gives the future Pending worker and command-list integration one shared final-currentness check. It is not yet called by the worker or live draw path, so it does not itself prevent stale publication until those call sites are wired.
- The coordinated native resource descriptor content still needs to be generated directly from the same mixed snapshot; this guard checks freshness, not descriptor-content equivalence.
- No build, tests, Windows CI, DXIL translation, or GPU validation was run.

## 2026-12-10 — Exact coordinated descriptor-plan equivalence

- Commit `f7a0fa1e430525a5961ee422b9d992d5c0a0a1b3` hardens `LegacyCoordinatedPairedGeneration` construction and currentness checks.
- The aggregate now requires the native resource generation's complete operation plan and retained pipeline operation inventory to equal the resource half and full inventory of the coordinated mixed plan. Matching only source-slot counts and heap layout was insufficient: a resource heap built for a different operation inventory could otherwise be paired with unrelated coordinated remap uploads.
- This is a fail-closed correctness guard, not the missing mixed native-generation builder. The existing resource-only paired builder still cannot produce a valid aggregate for a mixed resource/sampler inventory; the next implementation must construct the resource descriptors directly from the same paired locked snapshot as the coordinated plan and uploads.
- No build, tests, Windows CI, shader translation, or GPU validation was run.

## 2026-12-10 — Stage-time coordinated descriptor guard

- Commit `8fff8e5f81f67aff57cf5b748904f549827ad3ac` adds a fail-closed check at `LegacyCoordinatedPairedGeneration::stage_bindings`.
- Before producing stage-local shader bindings, it now requires the retained native resource generation's complete resource plan and pipeline operation inventory to exactly match the coordinated mixed plan. This duplicates the key invariant at the point where translation obtains its bindings, rather than relying only on construction/currentness checks.
- This does not solve the missing same-snapshot mixed native-generation builder or wire revision checks into Pending publication. No build, tests, Windows CI, shader translation, or GPU validation was run.


## 2026-12-10 — Coordinated pipeline integration audit

- Re-inspected the coordinated PSO constructor, command-list binders, and generation owners. The coordinated constructor validates stage provenance and retains its generation on `HostPipeline`; the `HostList` graphics/compute binders retain the aggregate through list reset after submission completion.
- These are still callable infrastructure entry points only. The normal pipeline worker/draw path does not yet publish or bind the coordinated owner, and the constructor currently has no live source-heap handles with which to call `LegacyCoordinatedPairedGeneration::is_current`. Therefore the new currentness guard is not a publication or draw-time guarantee yet.
- The remaining native-builder blocker is unchanged and explicit: the resource descriptor heap, sampler descriptor heap, resource remap, and sampler remap must all be created from one `with_legacy_resource_sampler_sources` callback. The callback must derive the resource plan from the mixed pipeline inventory, copy both descriptor heaps while both write barriers are held, and attach the exact source heap IDs/revisions to the returned owner. Reusing the resource-only builder and attaching mixed remaps remains rejected by the exact-plan checks.
- No renderer selection behavior was changed. Legacy remains opt-in and unvalidated; no build, tests, Windows CI, DXIL translation, or GPU validation was run.


## 2026-12-11 — Shared coordinated-generation validation

- Added one immutable `LegacyCoordinatedPairedGeneration::is_well_formed` gate. It verifies exact resource-plan equivalence, exact pipeline-operation inventory, both coordinated remap uploads, and the sampler generation's paired resource heap identity/revision.
- Both coordinated graphics and compute command-list binders now call that same gate before binding. Previously the graphics binder checked only the paired descriptor owner while the compute binder did not perform the same aggregate check; both now reject a malformed or mismatched coordinated owner consistently.
- The coordinated PSO constructor also uses the shared validator rather than maintaining a weaker duplicate set of checks. Live heap revision validation remains a separate requirement: `is_current(resource_heap, sampler_heap)` must still be called by the future publication/draw integration.
- This is validation hardening only. The coordinated native-generation builder and normal Pending/draw-path integration remain unfinished; no build, tests, CI, or GPU validation was run.


## 2026-12-11 — Sampler-free stage binding

- Coordinated graphics and compute command-list binders now validate each supplied `LegacyShaderBindings` against the coordinated pipeline-wide operation inventory using the shader binding contract's own well-formedness check.
- A stage with no dynamic sampler operations may now bind the coordinated resource tables without being rejected merely because its stage-local sampler remap/table fields are absent. The paired sampler heap remains installed alongside the resource heap; sampler root parameters are written only for stages that actually carry sampler bindings.
- Stages with sampler operations still require a complete sampler remap/table pair whose table count matches the retained sampler heap. Malformed partial pairs fail closed.
- This removes a stage-local binding restriction; it does not complete the mixed native-generation builder or connect coordinated generations to the normal pipeline worker/draw path. No build, tests, Windows CI, or GPU validation was run.


## 2026-12-11 — Corrected stage-local validation scope

- Follow-up review found that the coordinated command-list binders were passing the pipeline-wide operation inventory to `LegacyShaderBindings::is_well_formed`. That validator expects operation indices and descriptors for one translated shader stage, while coordinated stage bindings intentionally rebase operation indices to stage-local numbering.
- Removed that mismatched global-inventory call from the graphics and compute binders. The coordinated stage-binding builder still derives each binding from the exact pipeline plan and stage range, and shader translation performs the operation-level binding validation against that stage's own operation list. The binders continue to enforce native generation pairing, source-slot count, remap handles, and sampler table consistency.
- This avoids rejecting valid multi-stage pipelines because a local operation index was interpreted as a pipeline-global index. It does not relax the provenance checks in the coordinated PSO constructor.
- No build or test suite was run; compile/runtime behavior remains unverified.

### Independent legacy resource and sampler heap domains (2026-12-11)

- Removed an invalid equality requirement between the resource-heap and sampler-heap source-slot counts in coordinated planning and remap upload. D3D12 resource and sampler heaps are separate objects with independent capacities; their source-slot domains do not need matching lengths.
- Kept the safety checks that matter: each namespace validates its own nonzero source count, dense remap length, operation offsets, and pipeline partition. Resource remap upload still verifies its own source count against its resource plan, while sampler upload verifies its own word count against its sampler source count.
- This fixes false rejection of valid mixed pipelines whose title resource and sampler heaps have different sizes. It does not complete native mixed-generation construction or live pipeline publication, and it does not enable the legacy renderer.

### Independent sampler-domain regression coverage (2026-12-11)

- Added a focused unit test proving the sampler remap plan retains its own five-slot source domain, including empty source slots, rather than inheriting a resource-heap size assumption.
- This covers the sampler planner's local invariant. The coordinated mixed-generation builder and full GPU submission path remain outstanding; no claim of end-to-end validation is made.

### Sampler planner rejects resource-heap maps (2026-12-11)

- Commit `3a7f534ad904046bc0a68292a09cb7a82b2091b3` hardens `LegacySamplerOperationPlan::build`: every populated source slot must be a sampler descriptor. A CBV/SRV/UAV map can no longer be accidentally passed into the sampler planner and silently turn its non-sampler entries into null sampler remaps.
- Added a regression test that supplies a mixed sampler/resource map and confirms the sampler planner rejects it. This protects the namespace boundary before native heap construction; it does not implement the still-missing same-snapshot mixed native-generation builder or connect coordinated generations to Pending/live draws.
- No build, tests, CI, DXIL translation, or GPU validation was run.


### Pending worker integration audit (2026-12-11)

- Traced the live pipeline creation path in `pipeline/make.rs`. The ordinary worker still publishes `HostPipeline::new(...)`; it does not inspect the active resource/sampler descriptor pair or attempt a coordinated legacy variant.
- The existing explicit title-heap legacy factory is resource-only: it rejects any operation inventory containing sampler operations, derives a resource-only cache key, builds `LegacyShaderGeneration`, and publishes only after checking the resource heap revision. It is not a safe place to bolt on sampler support because its cache identity and publication predicate omit the paired sampler revision.
- The coordinated PSO constructor in `pipeline/host.rs` already translates each stage from one `LegacyCoordinatedPairedGeneration`, validates stage provenance and root allocation, and retains the aggregate. It remains unreachable from the normal `Pending` worker.
- The descriptor layer already exposes the necessary lower-level pieces: a paired locked-source callback, a coordinated operation snapshot, independent resource/sampler remap uploads, a paired-generation owner, and a live two-heap currentness check. The missing builder must perform native resource-heap copies, native sampler-heap copies, and both remap uploads inside that one callback, then construct the aggregate from the exact captured identities/revisions. Building resource descriptors through the existing resource-only builder and attaching mixed remaps is invalid and is rejected by exact-plan checks.
- The next implementation must add a sampler-aware Pending variant key containing both heap identities/revisions and the full shader/root contract; build outside the variant-cache lock; construct the coordinated PSO; then reacquire the exact paired heap registry entry and call `is_current(resource_heap, sampler_heap)` immediately before caching. Any missing heap, changed revision, unsupported stage, failed translation, or failed allocation must leave the ordinary pipeline path unchanged.
- Command-list binders already retain the coordinated aggregate through submission retirement. This is necessary but not sufficient: until the paired builder and Pending publication route exist, ordinary draws/dispatches do not acquire coordinated variants.
- This commit records the verified integration boundary only. It does not change renderer selection or enable the legacy path. No build, tests, CI, DXIL translation, or GPU validation was run.


### Sampler remap target bounds (2026-12-14)

- Commit `a78d5bef31bb1c28c686bf830fc92fd140c843c2` hardens `LegacySamplerOperationPlan::build`: in addition to checking that the dense map belongs to the sampler namespace and covers the sampler source-slot domain, it now checks every remap target against the sampler descriptor range captured by that same map.
- A malformed or stale class-local target is rejected during CPU planning rather than being allowed to reach shader descriptor indexing beyond the native sampler heap. Null target zero remains valid because the sampler range includes its initialized null descriptor.
- This is a planning-time bounds guard only. It does not implement the same-snapshot mixed native-generation builder, connect coordinated generations to the Pending worker/draw path, or establish runtime compatibility. No Rust tests, Windows build/CI, DXIL translation, or GPU validation was run.


### Mixed planner namespace correction (2026-12-14)

- Commit `a5ff4911580c012b6b7dfddba02ff44b3dec684f` corrects the resource-side complete operation planner: it now records sampler operation markers without trying to build the sampler remap from the resource heap's descriptor map. The coordinated planner remains responsible for validating the separate sampler map and joining both namespaces.
- Commit `c5a14a1880d6ca3cb05a60c0cde8180c8595e8e5` makes the existing resource-only native generation builder reject mixed resource/sampler operation inventories. Mixed inventories must use the coordinated paired-generation path; silently routing them through the resource-only builder would omit the sampler heap and bindings.
- This removes a planning-boundary contradiction and closes an unsafe fallback, but the coordinated native mixed-generation builder and Pending/draw integration are still not implemented. No tests/build/CI/GPU validation was run.
