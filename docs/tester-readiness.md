# Tester Readiness and Field Report

> **Status: experimental source preview published — not a validated runtime or Legacy-D3D12 release.** The current source snapshot and tester instructions are available in [Early-Access Tester Preview](early-access-tester-release.md). No prebuilt binary is included or certified here. The Legacy selector is reserved and currently fails closed. Do not use this branch as evidence that RX 5000 / RX 5700 XT, RTX 20-series, or GTX compatibility is complete.

This guide is the field-test contract for the first controlled BrokeBoys test builds. It borrows the practical reporting pattern used by [larp-amd](https://github.com/iceboerg00/larp-amd): state the exact hardware and driver, keep a useful startup log, distinguish first-run shader compilation from later launches, and collect a reproducible report. Its AMD-specific fixes are not assumed to be portable. BrokeBoys now includes a narrowly scoped AMD pixel-shader descriptor-index workaround: it is enabled automatically when the D3D12 device reports AMD, and can be overridden with `VICTORY_HEAP_FIRST_LANE=0|1`. It does not alter compute shaders or explicitly non-uniform descriptor accesses. Leave the default enabled for baseline reports; use an override only for a controlled A/B comparison and record it in the report. This change has source-level regression tests but has not yet passed Windows CI or hardware validation.

## 1. What can be tested now

- Source-level descriptor planning, source provenance, cache preservation, root-signature validation, and memory-residency changes are in progress.
- The current original SM 6.6 renderer remains the only intended runtime path.
- `-D3D12Path Auto` or `-D3D12Path Original` may be used only with a build that has passed the Windows CI and build gates below.
- `-D3D12Path Legacy` is **not implemented as a supported renderer**. It must remain disabled and is not a tester option. The internal `VICTORY_D3D12_RENDERER=legacy` switch only exercises experimental draw-time variant construction on a device that already passes the Original SM 6.6 gate; it is not an older-GPU test path.
- A passing CI build is not proof of in-game compatibility. Hardware testing is still required.

## 2. Release gates before inviting external testers

| Gate | Required evidence | Current status |
|---|---|---|
| Rust quality | Windows CI: workspace Clippy, default tests, diagnostics tests all pass | Not verified for the latest branch head |
| Build | Release and diagnostics binaries build from the pinned toolchain with locked dependencies | Not verified for the latest branch head |
| Original-path smoke test | Launch, reach gameplay, render, exit cleanly on a known supported GPU | Not recorded here |
| Memory baseline | Record process private bytes, system committed memory, dedicated/shared GPU memory at fixed checkpoints | Needs hardware run |
| Regression checks | Distant objects, indoor lighting, texture streaming, pipeline warm-up, frame capture/watchdog | Needs hardware run |
| Legacy path | Second-pass shader remapping, exact heap/revision worker selection, generation heap/root binding, raw-twin provenance, sampler/title-table migration, mesh fallback, and fence-retired lifetime | Partially connected in source; unsupported and do not test |
| Package | Reproducible build package with matching executable, shaders, scripts, config, and docs | Not verified |

Do not label a build tester-ready until the gates relevant to that build have evidence attached to its commit.

## 3. Hardware coverage matrix

Record the exact adapter name and driver; architecture labels alone are not enough.

| GPU family | Why it matters | Current expectation |
|---|---|---|
| AMD RX 5000 / RDNA 1 (including RX 5700 XT) | Primary older-AMD compatibility target | Not supported by the unfinished Legacy path; mesh-shader fallback is still missing |
| AMD RX 6000 / RDNA 2 | AMD wave behavior and descriptor lifetime coverage | Useful comparison target; no BrokeBoys validation claimed |
| AMD RX 7000 / RDNA 3 and newer | Modern AMD baseline | Useful comparison target; no BrokeBoys validation claimed |
| NVIDIA RTX 20-series / Turing | Older D3D12 capability baseline | Not validated |
| Selected GTX cards | Feature levels vary significantly by model | Must be checked individually; no blanket support claim |
| Newer SM 6.6-capable cards | Preserve the current high-end direct-indexing path | Original-path regression baseline |

**Reference-repository finding:** larp-amd's README explicitly lists RX 5000, Vega, and GTX 10 as unsupported because its implementation requires mesh shaders. That is an important warning, not a solution for our RDNA1 target. Its RX 6000-specific fixes, wave-width workarounds, and AMD driver behavior must be audited against BrokeBoys' shader translator before any port. See [larp-amd README](https://github.com/iceboerg00/larp-amd#something-goes-wrong) and [its changelog](https://github.com/iceboerg00/larp-amd/blob/main/CHANGELOG.md).

## 4. Controlled smoke-test sequence

Only use a build whose release notes identify the exact commit and whose CI/build status is green.

1. Record Windows version/build, CPU, installed RAM, exact GPU, VRAM, and driver version.
2. Start with the default `Auto` path. If diagnosing selection only, compare with `Original`; do not select `Legacy`.
3. Record whether this is the first launch after a shader/cache reset. First-run pipeline compilation can stutter; record duration and whether later launches improve.
4. Confirm the title reaches its normal menu and gameplay. Record any crash, black frame, device-removed error, or watchdog exit.
5. Visit one repeatable outdoor scene and observe distant trees, signs, and other far objects.
6. Enter and leave an indoor area; record lighting changes and whether low-light areas remain visible.
7. Move into an area with previously unseen textures; record whether textures appear late or remain missing.
8. If frame capture/recording is part of the test, record whether it triggers the title watchdog. Do not repeatedly reproduce a crash on a system that is unstable.
9. Record memory at startup, menu, gameplay entry, after 10 minutes, and after 30 minutes if stable. Use the same scene and settings for comparisons.
10. Exit normally, then relaunch once to distinguish first-run work from persistent regressions.

Do not change several environment variables at once. If an override is needed, record the exact name and value.

## 5. Required report fields

A useful report includes:

- BrokeBoys commit SHA and build type (`diag` or `release`)
- Windows edition and build
- CPU model and installed RAM
- Exact GPU model, dedicated VRAM, and driver version
- Selected path (`Auto` or `Original`), launch switches, and any environment overrides
- Whether the shader/pipeline cache was warm or cold
- Scene/location and concise reproduction steps
- Expected result versus actual result
- Approximate time to failure and whether it reproduces after a clean relaunch
- Memory readings with units and the checkpoint at which each was taken
- Relevant log excerpt and crash/device-removed code, if present

Use the GitHub **Tester report** issue form. Attach only logs produced by the application and screenshots that do not expose private information.

## 6. Privacy and safe sharing

Before attaching logs, inspect them and remove Windows account names, personal folder names, machine names, email addresses, access tokens, and unrelated file paths. Never attach game files, copyrighted game assets, executables, memory dumps containing personal data, or account credentials. Never run commands or scripts copied from issue comments; only use code reviewed in the repository.

## 7. What the reference project teaches us

The useful transferable practices from larp-amd are operational and diagnostic:

- A quick-start path with explicit first-run shader compilation expectations.
- Exact hardware/driver reporting and a reproducible log bundle.
- Changelog entries that identify the affected GPU generation and whether a change was measured by a tester.
- Careful lifetime handling for descriptor heaps until submitted command lists have completed.
- AMD-specific wave and shader workarounds treated as narrowly scoped fixes, not universal GPU rules.

We should not copy its RX 6000 workaround blindly or claim its RX 6000+ support covers RX 5000. Our goal still requires a genuine descriptor-table legacy path and a separate mesh fallback.

## 8. Current blocker list

1. Complete the binding-aware second shader translation pass using the immutable descriptor generation.
2. Remap raw-twin descriptor indices and the separate address/stride metadata safely.
3. Integrate sampler generation and typed descriptor tables into graphics/compute root signatures and command-list binding.
4. Retain descriptor/remap/resource generations until the corresponding GPU submission completes.
5. Implement a supported mesh-shader fallback or explicitly reject workloads that cannot be translated.
6. Run the Windows CI/build gates, then perform controlled hardware tests on each target GPU family.

Until these are complete, the repository is **not ready for a Legacy-path tester handoff**. This document makes the eventual handoff reproducible; it does not substitute for the missing implementation or hardware evidence.

## Legacy-path status update — 2026-12-07

> The implementation notes below are a chronological development log. Older entries intentionally describe the incomplete state at the time they were written; the current status and remaining blockers are summarized at the top of this document.

The shader crate now has an explicit, validated `LegacyShaderBindings` contract for a future second translation pass. It ties every dynamic resource operation to a remap word range and a typed CBV/SRV/UAV table range, and fails closed on missing operations, class mismatches, overflow, and dynamic sampler operations that do not yet have a legacy sampler-table implementation.

This is groundwork, not a working legacy renderer. The contract is not yet consumed by `Lower::handle`, the live descriptor generation is not yet paired with a second-pass shader, and command-list heap/root-table binding plus submission-safe retirement are still outstanding. The Legacy launch selector must remain disabled. Do not recruit testers for Legacy mode yet; existing Original/SM 6.6 testing remains a separate path.

The new regression tests are authored but have not been run. No build, DXIL validation, Windows launch, or GPU test is claimed.

### Second-pass shader binding progress — 2026-12-07

The shader translator now exposes `emit_with_legacy_bindings` for a second pass, and dynamic resource operations can emit remapped typed descriptor-table handles using their original title-side slot values. The GPU planner now has a conversion method that produces the shader-side contract from a validated complete generation plan. Dynamic sampler operations still fail closed.

This is not runtime integration or tester readiness. The pipeline does not yet capture and freeze a live descriptor snapshot, create/copy the native shader-visible resource heap, construct/bind the matching root signature and descriptor tables, bind the remap root SRV, or retain each generation until GPU completion. Legacy mode remains disabled. The new conversion regression assertions and existing shader-contract tests are authored but not executed; no build or GPU validation is claimed.

### Root-signature layout groundwork — 2026-12-07

The GPU-side planner can now assign the four additional root parameters needed by a legacy generation: one root SRV for the remap buffer and three typed descriptor tables. The planner accounts for the five-DWORD cost and rejects layouts exceeding D3D12's 64-DWORD root-signature limit. This is planning data only; the native pipeline root-signature builder and command-list binding do not consume it yet. Legacy remains disabled and is not ready for testers.

The second-pass binding contract now carries all three typed table layouts, including classes a shader does not directly use, so a future native root signature can be constructed without guessing missing table ranges. The host pipeline still does not consume this metadata; no Legacy-mode tester handoff is appropriate yet.

A container-level `translate_with_legacy_bindings` entry point is now available in the shader crate. It uses the same wave/control-flow and first-half/mask retry paths as the original translation flow, rather than dropping back to the SM 6.6 path during retries. The GPU runtime does not yet call it, and the native root signature/command binding path is still missing. Legacy remains disabled and is not tester-ready.

The native pipeline layer now has an isolated helper that can append the legacy remap root SRV and three typed descriptor tables, and the root-signature serializer can omit direct-indexing flags when a future legacy variant uses it. The current high-end pipeline still explicitly uses the original directly-indexed signature. The helper is not wired into pipeline creation or command-list binding, so Legacy remains disabled and not tester-ready.

An atomic `build_legacy_shader_generation` path now constructs the typed resource heap, operation-remap upload, and shader binding contract while the same descriptor-write barrier is held. It keeps the generation's cloned resource references with the returned object. This closes an important snapshot-consistency gap, but the builder is not called by the runtime yet; native root-signature/pipeline variants, command-list binding, dynamic sampler handling, and submission retirement remain incomplete. Legacy is still not tester-ready.

The combined legacy generation now owns its provenance records and can be retained by a `HostList`. Each list deduplicates retained generation references and releases them only in reset after its submissions have completed. The retention hook is not yet called by a legacy draw/pipeline path, so this is a lifetime-safety foundation rather than proof of working command binding. Legacy remains disabled and not tester-ready.

Graphics and compute command-list helpers can now bind the legacy resource heap, remap root SRV, and typed descriptor tables. The `HostList` wrappers retain the combined generation only after successful binding and release it at reset after submissions finish. These helpers are not yet invoked by a legacy pipeline because the native legacy root signature and pipeline variant are not wired into runtime. Legacy remains disabled and not tester-ready.

The legacy binding planner now requires a dedicated remap root-register space and distinct CBV/SRV/UAV table spaces; the atomic generation builder reserves the remap namespace before selecting table spaces. This reduces root-signature collision risk but does not replace native pipeline integration or testing. Legacy remains disabled.

A source review also tightened Windows GPU descriptor-handle initialization and completed owned-plan lifetime annotations. These are compile-safety corrections only; no build or tests have run.

Pipeline-level groundwork now merges dynamic descriptor operations from all shader stages into one checked operation-index space and can reconstruct each stage's local provenance view for a future second translation pass. This is still a CPU-side planning primitive: the pipeline cache does not yet create a legacy PSO, and draw-time heap selection/binding is not connected. Legacy remains disabled and not tester-ready. The provenance ownership declaration was also corrected; no tests/build were executed.

The pipeline-wide descriptor plan can now project a validated second-pass binding contract back to each individual shader stage. A regression test covers two stages sharing one remap generation while retaining local operation indices. This closes a metadata bridge only; pipeline cache integration, draw-time descriptor generation selection, actual second-pass translation, native legacy PSO creation, and sampler support remain outstanding. Legacy remains disabled and not tester-ready; tests have not been executed.

The GPU host now exposes a generation-scoped second-pass shader translation entry point. It preserves the original translation's thread/store/resource metadata but deliberately avoids the ordinary per-shader cache because remap offsets and table bounds are specific to one immutable descriptor generation. This does not yet create or bind a legacy PSO. Legacy remains disabled and not tester-ready; no build or shader validation was run.

A generation-specific `HostPipeline::new_legacy` construction path now accepts second-pass translated stages, appends the legacy remap SRV and typed CBV/SRV/UAV root tables, checks the root-signature DWORD budget, and creates the native PSO with direct indexing disabled. The original `HostPipeline::new` path still uses direct indexing. This entry point is not wired into the existing pipeline cache or draw/dispatch path, and no build or GPU validation has run. Legacy remains disabled and not tester-ready.

The native host pipeline constructor can now create a legacy-specific PSO from generation-scoped stage translations. It appends the remap SRV and typed tables after existing root parameters, checks root-signature DWORD budget, disables direct-indexing flags for the legacy PSO, and retains each stage's matching translated metadata. The original PSO constructor remains on the original directly-indexed path. This constructor is not yet called by the runtime pipeline cache or draw/dispatch path; no build or GPU validation has run. Legacy remains disabled and not tester-ready.

Each native legacy descriptor generation now owns the pipeline-wide operation/provenance inventory and can derive each stage's local second-pass binding contract directly from its own remap plan. This keeps stage boundaries and remap offsets tied to one generation. Runtime draw/dispatch integration and generation-keyed pipeline caching are still outstanding; Legacy remains disabled and not tester-ready.

Legacy shader bindings now carry a shape-compatible typed-null index per operation. Out-of-range source slots and corrupt remap results select that exact null instead of assuming one generic descriptor zero can safely represent every buffer/texture shape. This closes a correctness gap in the fallback path, but does not make Legacy tester-ready; no tests/build/DXIL validation have been executed.

Additional regression coverage now verifies that each operation's binding points to the exact null descriptor matching its complete descriptor shape, and that removing this null makes the plan invalid. The test is authored but has not been executed.

A heap-binding conflict was addressed in the legacy PSO/draw groundwork: legacy pipelines no longer use bounded root SRV/UAV one-view tables allocated in the original title heap. Those root views bind through root descriptors instead, while the original renderer keeps its existing optimization. This is not a substitute for actual generation binding; no build/GPU validation has run.

An end-to-end `HostPipeline::new_legacy_generation` helper now derives every stage's binding contract from one retained generation, performs the generation-scoped second translation, creates the legacy PSO, and stores the generation with that PSO. Stages with no dynamic descriptor operations are supported through validated empty contracts. This helper is not yet called by the runtime draw path; descriptor-shape contract discovery and PSO caching remain incomplete. Legacy remains disabled and not tester-ready.

The generation-to-stage helper now also verifies that every projected shader contract uses the same remap root register and register space stored with the GPU generation. A mismatched caller cannot silently create shader bytecode that reads a different root SRV binding.

A regression case now includes a graphics pipeline stage with no dynamic descriptor operations, verifying it can still receive a valid empty binding contract while sharing the same legacy generation. The test is authored but not executed.

The remaining runtime blockers are now explicitly documented: the current draw `TablePlan` path still binds static tables through the original host heap; legacy PSOs need a generation-aware cache/lifetime policy; and descriptor operation shape contracts must be discovered from authoritative metadata rather than guessed from resource class. Until these are solved, the native legacy generation/PSO helpers are groundwork only and must not be handed to testers as a functioning renderer.
