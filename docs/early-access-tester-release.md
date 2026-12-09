# BrokeBoys Early-Access Tester Preview

> **RELEASE STATUS: EXPERIMENTAL SOURCE PREVIEW — NOT A FINISHED OR CERTIFIED BUILD.**
>
> This release makes the current development source and its tester instructions available for controlled evaluation. It is not a promise that the project launches, runs reliably, improves performance, or supports older GPUs. The Legacy D3D12 renderer is incomplete and must not be selected. No prebuilt tester binary is included or certified by this release note.

## Release identity

- Repository: [ManOfWonders/BrokeBoys](https://github.com/ManOfWonders/BrokeBoys)
- Branch: `a-publier`
- Release type: rolling source-code preview for volunteer evaluation
- Current recorded source checkpoint: see the latest commit on the branch
- Runtime validation: not established for this checkpoint
- Binary package: none published with this document

Use the exact commit SHA from GitHub when reporting a result. Do not report a test against the branch name alone because the branch can change.

## Important disclaimer

BrokeBoys is a work-in-progress community fork of VIctory. The source contains experimental changes and incomplete compatibility work. Testers may encounter startup failures, crashes, device-removal errors, visual corruption, stuttering, increased memory use, or other unexpected behavior. Save work and use a system where experimental software is acceptable.

- **Legacy D3D12 is not implemented as a usable renderer.** The public `VICTORY_D3D12_PATH=legacy` option intentionally fails closed. An internal `VICTORY_D3D12_RENDERER=legacy` development switch exists for source-level bring-up on an Original-capable device only; do not set it for tester runs. Neither switch establishes RX 5000, RX 5700 XT, RTX 20-series, or GTX support.
- **Auto and Original are not a universal compatibility guarantee.** The current renderer still requires Shader Model 6.6, directly indexed descriptor heaps, and mesh-shader features for workloads that use them.
- **No target GPU family is certified by this preview.** An adapter's marketing name is not proof of required feature support.
- **Performance and memory improvements are not quantified or guaranteed.** Source-level memory policies need repeatable measurements on real hardware.
- **The Windows CI and build gates must be checked for the exact commit before a tester treats a build as suitable for runtime testing.** A passing CI run is not the same as in-game validation.
- This repository does not include the game, game executable, game dump, or copyrighted game assets. Testers must supply their own legally obtained game files and follow the upstream VIctory setup requirements.

## What has changed in the project

This is a source-level summary of work recorded in the repository. It does not imply that every item has passed runtime validation.

### D3D12 capability and renderer safety

- Added a per-device capability snapshot for shader model, mesh-shader tier, and wave-lane range, based on D3D12 feature queries.
- Added early validation for the current high-performance renderer's Shader Model 6.6 and directly indexed root-signature requirements.
- Added `Auto`, `Original`, and reserved `Legacy` renderer selection through `scripts/play.ps1` and `VICTORY_D3D12_PATH`.
- Kept the original renderer's requirements intact rather than pretending a feature check alone creates older-GPU support.
- Added fail-closed legacy descriptor planning and shader-binding groundwork: typed CBV/SRV/UAV ranges, typed null slots, source-slot remapping plans, descriptor shape checks, root-parameter validation, generation freshness checks, and bounded legacy pipeline-variant caching.
- Added exact-title-heap resolution groundwork for legacy generation construction.
- Added shared DXIL descriptor-class decoding and checked shader-operation-derived contract hints. Unknown or contradictory metadata is rejected.
- Added shader provenance and generation identity checks so a future legacy variant cannot be paired with unrelated heap metadata.

### Memory and residency work

- Added opt-in `VICTORY_RESIDENCY=1` pressure-aware behavior for smaller-memory hosts.
- Tightened selected idle staging/cache retention behavior on systems with 32 GiB RAM or less when the residency policy is enabled.
- Added earlier reclamation targets for eligible idle title-filled textures on GPUs with 12 GiB local memory or less.
- Added pressure-aware limits for eligible idle title-memory window copies while protecting resources still referenced by command lists or descriptor slots.
- Preserved conservative lifetime rules: resources still in use by submitted GPU work are not safe to release merely because a CPU-side cache is idle.

### Rendering, streaming, and diagnostics work

- Changed indirect-record budget handling so an oversized record can be skipped without automatically suppressing later records in the same list; this is awaiting in-game confirmation for distant-object flicker.
- Adjusted indoor ambient-light transition response; this does not create missing off-screen indirect light.
- Added/maintained texture-streaming timing and accounting paths to help separate memory arrival, upload/detiling, and visibility delays.
- Moved PNG compression and disk writes for frame capture to a bounded background worker; GPU readback synchronization remains.
- Retained pipeline warm-up support to reduce first-use compilation stalls; the warm set may need refreshing after builds or driver changes.

### Documentation and operations

- Added the Recent Developments log as the detailed code and project change record.
- Added tester-readiness guidance, hardware coverage cautions, controlled smoke-test steps, reporting fields, and privacy guidance.
- Added a centered website link to the main README.

## What testers can and cannot test

### Suitable for controlled source/build evaluation

Only attempt runtime evaluation after checking the exact commit's Windows CI and successfully building it on a supported development setup. The intended current runtime paths are:

- `Auto`: current capability-checked renderer; it does not automatically provide an implemented older-GPU renderer.
- `Original`: explicitly requests the current high-performance renderer and its actual feature requirements.

### Do not test as a working feature

- `Legacy`: reserved and intentionally unsupported.
- RX 5000 / RX 5700 XT, RTX 20-series, and GTX compatibility claims: not established.
- Mesh-shader conversion fallback: not complete.
- Dynamic sampler remapping/binding, complete title-table migration, and raw-buffer address/stride remapping: not complete end-to-end.

## Build and launch notes

This is a source preview, not a prebuilt installer. On Windows 10/11 x64, the current README lists the prerequisites: AVX2-capable CPU, D3D12 GPU meeting the current renderer requirements, pinned Rust toolchain, MSVC build tools, and the tester's own game dump.

From PowerShell:

```powershell
git clone https://github.com/ManOfWonders/BrokeBoys.git
cd BrokeBoys
git checkout a-publier
copy victory.example.toml victory.toml
# Edit victory.toml with the paths required by your own VIctory setup.
cargo build --locked --profile diag -p victory --features diagnostics
scripts\play.ps1 -Exe <path-to-your-own-game-executable> -Build diag -D3D12Path Auto
```

For a controlled explicit original-path comparison:

```powershell
scripts\play.ps1 -Exe <path-to-your-own-game-executable> -Build diag -D3D12Path Original
```

Do **not** use `-D3D12Path Legacy` as a test mode; it is expected to report unsupported. For additional launch settings, consult the main README and `scripts/play.ps1`. Run from a normal, non-administrator terminal as recommended by the launcher comments. Do not run unreviewed commands from issue comments.

The build command above is an instruction, not evidence that this checkpoint has built successfully. Check CI and compile locally before attempting a runtime test.

## Required tester report

Include:

1. Exact commit SHA and build type (`diag` or `release`).
2. Windows edition/build.
3. CPU model and installed RAM.
4. Exact GPU model, dedicated VRAM, and driver version.
5. Selected renderer path (`Auto` or `Original`) and every launch switch/environment override.
6. Whether the shader/pipeline cache was cold or warm.
7. Scene and concise reproduction steps.
8. Expected behavior versus observed behavior.
9. Approximate time to failure and whether it repeats after a clean relaunch.
10. RAM and dedicated/shared GPU memory readings with units and checkpoints.
11. Relevant application log excerpts and device-removed/crash codes.

Use the repository's Tester report issue form when available. Before sharing logs, remove account names, personal folder paths, machine names, email addresses, tokens, and unrelated private data. Do not upload game files, copyrighted assets, credentials, or memory dumps containing personal information.

## Known issues and unfinished work

- Legacy shader-model emission and complete descriptor-table binding are not integrated end-to-end.
- Heterogeneous descriptor shape discovery from resource-consuming shader semantics remains incomplete.
- Normal pipeline-worker scheduling of exact-heap legacy generation requests remains incomplete.
- Dynamic sampler generation/remapping/root binding and submission-safe retention remain incomplete.
- Full title descriptor-table migration remains incomplete.
- Raw-buffer twin address and stride remapping remains incomplete.
- Mesh workloads need a correct supported-subset fallback or explicit rejection.
- Indoor lighting, late texture appearance, first-run pipeline stutter, and frame-capture watchdog behavior need controlled hardware confirmation.
- The indirect draw budget change needs tester confirmation for the distant-object flicker issue.
- Windows CI, local build, runtime launch, and physical GPU validation must be checked against the exact commit being tested.

## Project links

- [Main README and build instructions](../README.md)
- [Recent Developments — detailed implementation log](d3d12-hardware-capability-groundwork.md)
- [Tester Readiness and Field Report](tester-readiness.md)
- [Memory and rendering findings](findings.md)
- [GitHub repository](https://github.com/ManOfWonders/BrokeBoys)
- [Project website](https://manofwonders.github.io/BrokeBoys-Web/)

---
**Please treat all reports as experimental feedback, not as evidence of guaranteed compatibility or performance.**
