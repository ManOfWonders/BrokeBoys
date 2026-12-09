//! Host pipelines are made by workers, not by the title thread that first
//! records a draw with them. Translating a shader and the host driver's
//! compile take from milliseconds to seconds each (structurisation of the
//! biggest compute programs ~0.4 s, some driver compiles 3.4 s), and
//! the title's first world frame wants over 1,200 new pipelines: made
//! on its recording threads, that frame took more than 30 s and the
//! title's GPU watchdog ended the run (decision 0007, "Pipelines made off
//! the title's threads").
//!
//! A first use queues the pipeline and waits for it within a budget per
//! frame, so the cheap ones (menus, one-off passes such as a colour-grading
//! bake) are there at once as before; past the budget a draw or dispatch
//! whose pipeline is not ready is dropped, as an untranslated one is.
//!
//! The default budget is half a second per title frame. A pass the title
//! runs only once and whose pipeline takes longer is lost. Passes over the
//! screen (no vertex input, no depth) have workers and a longer budget of
//! their own ([`screen_budget`]): the title fills its lighting tables with
//! such draws once, at the world's first frame, and behind a world's worth of
//! pipelines they were dropped; that run had no lamps and no diffuse light to
//! its end (run textures-d2, the first after a new translation; Belobug
//! 18e57db8 found the same).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use super::Shader;
use super::host::{GraphicsState, HostPipeline};

/// Identity of one immutable legacy pipeline variant. The descriptor
/// revision prevents reuse after title heap writes; the contract digest covers
/// root-register allocation and semantic operation hints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct LegacyVariantKey {
    /// Pipeline shader/state identity; two different Pending pipelines must
    /// never share a PSO merely because their heap contracts happen to match.
    pipeline: [u8; 32],
    heap_id: usize,
    revision: u64,
    sampler_heap_id: usize,
    sampler_revision: u64,
    contract: [u8; 32],
}

/// Lightweight enqueue-time identity. It intentionally avoids shader
/// translation on the draw-recording thread; the full operation contract is
/// resolved by the worker and included in the Pending-owned variant cache.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct LegacyJobKey {
    pipeline: [u8; 32],
    heap_id: usize,
    revision: u64,
    sampler_heap_id: usize,
    sampler_revision: u64,
    register_spaces: [u32; 3],
    reserved_spaces: Vec<u32>,
    remap_register: u32,
    remap_space: u32,
}

/// A deduplicated asynchronous build for one exact legacy heap generation.
struct LegacyJob {
    key: LegacyJobKey,
    pending: Mutex<Option<Arc<Pending>>>,
    title_heap: usize,
    sampler_heap: usize,
    register_spaces: [u32; 3],
    reserved_spaces: Vec<u32>,
    remap_register: u32,
    remap_space: u32,
    /// None while running; Some(None) on failure/stale heap; Some(Some(_)) on success.
    result: Mutex<Option<Option<Weak<HostPipeline>>>>,
}

static LEGACY_JOBS: OnceLock<Mutex<HashMap<LegacyJobKey, Arc<LegacyJob>>>> = OnceLock::new();
static LEGACY_QUEUE: OnceLock<(Mutex<VecDeque<Arc<LegacyJob>>>, Condvar)> = OnceLock::new();
static LEGACY_WORKER: OnceLock<bool> = OnceLock::new();

fn legacy_jobs() -> &'static Mutex<HashMap<LegacyJobKey, Arc<LegacyJob>>> {
    LEGACY_JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn legacy_queue() -> &'static (Mutex<VecDeque<Arc<LegacyJob>>>, Condvar) {
    LEGACY_QUEUE.get_or_init(|| (Mutex::new(VecDeque::new()), Condvar::new()))
}

/// Starts a dedicated low-priority worker for legacy variants. It does not
/// consume ordinary-pipeline workers or their priority queues.
fn legacy_worker() -> bool {
    *LEGACY_WORKER.get_or_init(|| {
        std::thread::Builder::new()
            .name("victory-legacy-pipelines".to_owned())
            .spawn(|| {
                // Keep generation work below title recording/streaming work.
                unsafe {
                    use windows::Win32::System::Threading::*;
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
                }
                loop {
                    let (lock, available) = legacy_queue();
                    let job = {
                        let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while queue.is_empty() {
                            queue = available.wait(queue).unwrap_or_else(|e| e.into_inner());
                        }
                        queue.pop_front().expect("legacy queue was checked nonempty")
                    };
                    // The job registry may outlive this build. Move the
                    // Pending identity out of the job so completed records do
                    // not pin its shader/state cache after compilation.
                    let pending = job.pending.lock().unwrap_or_else(|e| e.into_inner()).take();
                    let result = pending.as_ref().and_then(|pending| {
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let raw_twins = pending.legacy_raw_twins()?;
                            pending.make_legacy_generation_pipeline_for_title_heap(
                                job.title_heap,
                                job.sampler_heap,
                                &raw_twins,
                                job.register_spaces,
                                &job.reserved_spaces,
                                job.remap_register,
                                job.remap_space,
                            )
                        }))
                        .unwrap_or_else(|_| {
                            tracing::error!("legacy pipeline worker panicked while discovering or building a variant");
                            None
                        })
                    })
                    .filter(|pipeline| {
                        // Neither exact title heap may have changed while this
                        // request waited in the queue. The sampler snapshot is
                        // part of request identity, although sampler generation
                        // construction remains fail-closed for now.
                        let resource_current = pipeline.legacy_generation.as_ref().is_some_and(|generation| {
                            generation.source_heap_id == job.key.heap_id
                                && generation.source_revision == job.key.revision
                        });
                        let sampler_current = if job.sampler_heap == 0 {
                            job.key.sampler_heap_id == 0 && job.key.sampler_revision == 0
                        } else {
                            crate::descriptor::with_view_sampler_host_heaps(
                                job.title_heap,
                                job.sampler_heap,
                                |_, sampler| sampler.legacy_snapshot_key()
                                    == (job.key.sampler_heap_id, job.key.sampler_revision),
                            ).unwrap_or(false)
                        };
                        resource_current && sampler_current
                    });
                    *job.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(result.as_ref().map(Arc::downgrade));
                    if result.is_none() {
                        let mut jobs = legacy_jobs().lock().unwrap_or_else(|e| e.into_inner());
                        if jobs.get(&job.key).is_some_and(|current| Arc::ptr_eq(current, &job)) {
                            jobs.remove(&job.key);
                        }
                    }
                }
            })
            .is_ok()
    })
}

/// The identity and completion state are shared by every draw requesting the
/// same heap revision and binding contract. A pending or failed job is never
/// mistaken for a ready variant.
pub(crate) fn request_legacy_variant(
    pending: &Arc<Pending>,
    title_heap: usize,
    sampler_heap: usize,
    register_spaces: [u32; 3],
    reserved_spaces: &[u32],
    remap_register: u32,
    remap_space: u32,
) -> Option<Arc<HostPipeline>> {
    if !legacy_worker() {
        return None;
    }
    let key = pending.legacy_job_key(
        title_heap, sampler_heap, register_spaces, reserved_spaces, remap_register, remap_space,
    )?;
    let mut jobs = legacy_jobs().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(job) = jobs.get(&key).cloned() {
        let mut expired = false;
        {
            let result = job.result.lock().unwrap_or_else(|e| e.into_inner());
            match result.as_ref() {
                Some(Some(pipeline)) => {
                    if let Some(pipeline) = pipeline.upgrade() {
                        return Some(pipeline);
                    }
                    // The Pending-owned bounded cache evicted this variant.
                    expired = true;
                }
                Some(None) | None => return None,
            }
        }
        if expired {
            // Allow the factory to rebuild an evicted variant.
            jobs.remove(&key);
        }
    }
    // Keep completed success entries bounded; in-flight jobs remain registered
    // so identical requests still deduplicate while descriptor heaps churn.
    if jobs.len() >= 128 {
        jobs.retain(|_, job| {
            job.result.lock().unwrap_or_else(|e| e.into_inner()).is_none()
        });
        if jobs.len() >= 128 {
            return None;
        }
    }
    let job = Arc::new(LegacyJob {
        key: key.clone(),
        pending: Mutex::new(Some(pending.clone())),
        title_heap,
        sampler_heap,
        register_spaces,
        reserved_spaces: reserved_spaces.to_vec(),
        remap_register,
        remap_space,
        result: Mutex::new(None),
    });
    jobs.insert(key, job.clone());
    drop(jobs);
    let (queue, available) = legacy_queue();
    queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(job);
    available.notify_one();
    None
}

/// What a host pipeline is made from, and the host pipeline once made.
pub(crate) struct Pending {
    shaders: Vec<Arc<Shader>>,
    pub(crate) graphics: Option<Box<GraphicsState>>,
    queue_state: AtomicU8,
    /// Taken by a worker from [`Queue::slow`].
    was_slow: AtomicBool,
    made: OnceLock<Option<HostPipeline>>,
    /// What identifies it across runs (shader containers and state), and
    /// whether a draw or dispatch has requested it yet.
    key: String,
    used: AtomicBool,
    /// A pass over the screen ([`GraphicsState::screen_pass`]).
    screen: bool,
    /// Explicit legacy variants keyed by exact heap snapshot and binding contract.
    /// Old variants remain alive through external Arcs held by submitted lists.
    legacy_variants: Mutex<HashMap<LegacyVariantKey, Arc<HostPipeline>>>,
}

// SAFETY: D3D12 objects are free-threaded; the graphics state (whose input
// elements point into its own names) is only read after creation.
unsafe impl Send for Pending {}
// SAFETY: as above.
unsafe impl Sync for Pending {}

impl Pending {
    pub(crate) fn new(shaders: Vec<Arc<Shader>>, graphics: Option<Box<GraphicsState>>) -> Pending {
        let mut key = blake3::Hasher::new();
        for s in &shaders {
            key.update(s.stage.as_bytes());
            key.update(s.hash.as_bytes());
        }
        key.update(graphics.as_ref().map(|g| g.describe()).unwrap_or_default().as_bytes());
        Pending {
            screen: graphics.as_ref().is_some_and(|g| g.screen_pass()),
            shaders,
            graphics,
            queue_state: AtomicU8::new(NOT_QUEUED),
            was_slow: AtomicBool::new(false),
            made: OnceLock::new(),
            key: key.finalize().to_hex()[..32].to_owned(),
            used: AtomicBool::new(false),
            legacy_variants: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn key(&self) -> &str {
        &self.key
    }

    /// Captures the exact dynamic descriptor-operation inventory from the
    /// shader stages in the same order used by the legacy PSO constructor.
    /// This deliberately uses the ordinary translation only as a metadata
    /// source; no legacy DXIL or descriptor generation is produced here.
    /// A pipeline with no dynamic heap operations, an unsupported stage, or
    /// incomplete source provenance is rejected.
    pub(crate) fn legacy_operation_inventory(
        &self,
    ) -> Option<crate::descriptor::legacy::LegacyPipelineHeapOperations> {
        let names: Vec<&str> = self.shaders.iter().map(|shader| shader.stage).collect();
        let order = legacy_stage_order(&names)?;
        let translated: Vec<&super::Translated> = order
            .iter()
            .map(|index| self.shaders.get(*index)?.translated())
            .collect::<Option<_>>()?;
        let stages: Vec<_> = translated
            .iter()
            .map(|shader| (
                shader.host.heap_operations.as_slice(),
                shader.host.heap_operation_sources.as_slice(),
            ))
            .collect();
        crate::descriptor::legacy::LegacyPipelineHeapOperations::from_stages(&stages)
    }

    /// Derives raw-buffer twin requirements exclusively from the shader
    /// lowering provenance. Callers never infer them from descriptor class,
    /// DXIL resource properties, or adapter type.
    fn legacy_raw_twins(&self) -> Option<Vec<bool>> {
        let operations = self.legacy_operation_inventory()?;
        if operations.operations.is_empty()
            || operations.operations.iter().any(|operation| operation.sampler)
        {
            return None;
        }
        let inventory = crate::descriptor::legacy::LegacyHeapOperationInventory::from_signatures(
            operations.operations.iter().map(|operation| crate::descriptor::legacy::LegacyHeapOperationSignature {
                sampler: operation.sampler,
                nonuniform: operation.nonuniform,
                bounded: operation.bounded,
                props: operation.props,
            }),
        )?;
        let hints = inventory.checked_contract_hints_from_sources(
            &operations.operations, &operations.sources,
        )?;
        if hints.len() != operations.operations.len() {
            return None;
        }
        Some(hints.into_iter().map(|hint| hint.raw_twin).collect())
    }

    /// Computes a lightweight queue identity without translating shaders.
    /// The full descriptor-operation contract is resolved on the worker.
    fn legacy_job_key(
        &self,
        title_heap: usize,
        sampler_heap: usize,
        register_spaces: [u32; 3],
        reserved_spaces: &[u32],
        remap_register: u32,
        remap_space: u32,
    ) -> Option<LegacyJobKey> {
        let (heap_id, revision) =
            crate::descriptor::with_view_host_heap(title_heap, |heap| heap.legacy_snapshot_key())?;
        // A bound sampler heap is part of the in-flight request identity even
        // while sampler migration remains fail-closed. This prevents a request
        // recorded with one sampler heap from deduplicating against another.
        let (sampler_heap_id, sampler_revision) = if sampler_heap == 0 {
            (0, 0)
        } else {
            crate::descriptor::with_view_sampler_host_heaps(title_heap, sampler_heap, |_, heap| {
                heap.legacy_snapshot_key()
            })?
        };
        Some(LegacyJobKey {
            pipeline: *blake3::hash(self.key.as_bytes()).as_bytes(),
            heap_id,
            revision,
            sampler_heap_id,
            sampler_revision,
            register_spaces,
            reserved_spaces: reserved_spaces.to_vec(),
            remap_register,
            remap_space,
        })
    }

    /// Computes the exact cache/job identity without compiling a PSO.
    /// Descriptor revision and every shader/root binding hint participate.
    fn legacy_variant_key(
        &self,
        title_heap: usize,
        raw_twins: &[bool],
        register_spaces: [u32; 3],
        reserved_spaces: &[u32],
        remap_register: u32,
        remap_space: u32,
    ) -> Option<LegacyVariantKey> {
        let operations = self.legacy_operation_inventory()?;
        if operations.operations.is_empty()
            || operations.operations.iter().any(|operation| operation.sampler)
            || raw_twins.len() != operations.operations.len()
        {
            return None;
        }
        let inventory = crate::descriptor::legacy::LegacyHeapOperationInventory::from_signatures(
            operations.operations.iter().map(|operation| crate::descriptor::legacy::LegacyHeapOperationSignature {
                sampler: operation.sampler,
                nonuniform: operation.nonuniform,
                bounded: operation.bounded,
                props: operation.props,
            }),
        )?;
        let hints = inventory.checked_contract_hints_from_sources(
            &operations.operations, &operations.sources,
        )?;
        if hints.iter().map(|hint| hint.raw_twin).ne(raw_twins.iter().copied()) {
            return None;
        }
        let contract = legacy_contract_digest(
            register_spaces, reserved_spaces, remap_register, remap_space, &hints,
        );
        crate::descriptor::with_view_host_heap(title_heap, |heap| {
            let (heap_id, revision) = heap.legacy_snapshot_key();
            Some(LegacyVariantKey {
                pipeline: *blake3::hash(self.key.as_bytes()).as_bytes(),
                heap_id,
                revision,
                sampler_heap_id: 0,
                sampler_revision: 0,
                contract,
            })
        })?
    }

    /// Builds a generation-specific legacy PSO from this pending pipeline and
    /// one live title descriptor heap. The caller supplies only semantic
    /// descriptor-class/raw-twin hints; exact shapes are resolved inside the
    /// coherent heap snapshot and require complete, homogeneous metadata.
    /// The method never guesses a view shape from DXIL props. The HostHeap
    /// builder captures descriptors, resource
    /// holds, and remap words under one write barrier. The returned pipeline
    /// owns the immutable generation through its existing submission lifetime.
    ///
    /// This is an explicit construction entry point, not the normal worker
    /// factory: adapter/path selection, contract discovery, generation-keyed
    /// caching, sampler migration, and recorder heap restoration remain the
    /// caller's responsibilities. Any incomplete inventory, unsupported
    /// contract, allocation failure, or shader-stage mismatch fails closed.
    pub(crate) fn make_legacy_generation_pipeline(
        &self,
        heap: &crate::descriptor::host::HostHeap,
        raw_twins: &[bool],
        register_spaces: [u32; 3],
        reserved_spaces: &[u32],
        remap_register: u32,
        remap_space: u32,
    ) -> Option<Arc<HostPipeline>> {
        let operations = self.legacy_operation_inventory()?;
        if operations.operations.is_empty()
            || operations.operations.iter().any(|operation| operation.sampler)
            || raw_twins.len() != operations.operations.len()
        {
            return None;
        }
        let inventory = crate::descriptor::legacy::LegacyHeapOperationInventory::from_signatures(
            operations.operations.iter().map(|operation| crate::descriptor::legacy::LegacyHeapOperationSignature {
                sampler: operation.sampler,
                nonuniform: operation.nonuniform,
                bounded: operation.bounded,
                props: operation.props,
            }),
        )?;
        let contract_hints = inventory.checked_contract_hints_from_sources(
            &operations.operations,
            &operations.sources,
        )?;
        if contract_hints.iter().map(|hint| hint.raw_twin).ne(raw_twins.iter().copied()) {
            return None;
        }

        // Every input that changes generated DXIL, root layout, or copied
        // descriptors participates in the variant key. The heap revision is
        // captured coherently with the sidecar metadata before cache lookup.
        let (heap_id, revision) = heap.legacy_snapshot_key();
        let contract = legacy_contract_digest(
            register_spaces,
            reserved_spaces,
            remap_register,
            remap_space,
            &contract_hints,
        );
        let key = LegacyVariantKey {
            pipeline: *blake3::hash(self.key.as_bytes()).as_bytes(),
            heap_id,
            revision,
            sampler_heap_id: 0,
            sampler_revision: 0,
            contract,
        };

        // Never hold the variant-cache mutex while copying descriptors or
        // compiling a driver pipeline. Multiple workers may race to build the
        // same immutable snapshot; the second lookup below selects the first
        // still-current result and drops the duplicate safely.
        {
            let mut cache = self.legacy_variants.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pipeline) = cache.get(&key) {
                let current = pipeline.legacy_generation.as_ref()
                    .is_some_and(|generation| heap.legacy_generation_is_current(generation));
                if current {
                    return Some(pipeline.clone());
                }
                cache.remove(&key);
            }
        }

        let generation = Arc::new(heap.build_legacy_shader_generation(
            &operations,
            &contract_hints,
            register_spaces,
            reserved_spaces,
            remap_register,
            remap_space,
        )?);
        // Descriptor writes racing generation construction invalidate this
        // attempt; do not cache a PSO built from a mixed/obsolete snapshot.
        if !heap.legacy_generation_is_current(&generation) {
            return None;
        }
        let pipeline = Arc::new(HostPipeline::new_legacy_generation(
            &self.shaders,
            self.graphics.as_deref(),
            generation,
            remap_register,
            remap_space,
        )?);

        let mut cache = self.legacy_variants.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = cache.get(&key) {
            let current = existing.legacy_generation.as_ref()
                .is_some_and(|generation| heap.legacy_generation_is_current(generation));
            if current {
                return Some(existing.clone());
            }
            cache.remove(&key);
        }
        // Keep the cache bounded across both heap churn and descriptor
        // revisions. Clearing cache ownership never invalidates a variant
        // already retained by a command list or caller.
        if cache.len() >= 8 {
            cache.clear();
        }
        cache.retain(|old, _| old.heap_id != heap_id || old.revision == revision);
        cache.insert(key, pipeline.clone());
        Some(pipeline)
    }

    /// Resolves the exact title view heap and captures its immutable descriptor
    /// generation while the registry protects the title heap. Native shader
    /// translation and PSO compilation happen only after that registry guard is
    /// released. Before publishing the result, the exact heap and revision are
    /// checked again under the registry guard. A changed/destroyed heap discards
    /// the completed PSO. Callers must pass the handle captured from command-list
    /// state, never a guessed or merely largest heap.
    #[cfg(windows)]
    pub(crate) fn make_legacy_generation_pipeline_for_title_heap(
        &self,
        title_heap: usize,
        sampler_heap: usize,
        raw_twins: &[bool],
        register_spaces: [u32; 3],
        reserved_spaces: &[u32],
        remap_register: u32,
        remap_space: u32,
    ) -> Option<Arc<HostPipeline>> {
        enum Prepared {
            Ready(Arc<HostPipeline>),
            Build(LegacyVariantKey, Arc<crate::descriptor::host::LegacyShaderGeneration>),
        }

        let operations = self.legacy_operation_inventory()?;
        if operations.operations.is_empty()
            || operations.operations.iter().any(|operation| operation.sampler)
            || raw_twins.len() != operations.operations.len()
        {
            return None;
        }
        let inventory = crate::descriptor::legacy::LegacyHeapOperationInventory::from_signatures(
            operations.operations.iter().map(|operation| crate::descriptor::legacy::LegacyHeapOperationSignature {
                sampler: operation.sampler,
                nonuniform: operation.nonuniform,
                bounded: operation.bounded,
                props: operation.props,
            }),
        )?;
        let contract_hints = inventory.checked_contract_hints_from_sources(
            &operations.operations,
            &operations.sources,
        )?;
        if contract_hints.iter().map(|hint| hint.raw_twin).ne(raw_twins.iter().copied()) {
            return None;
        }
        let contract = legacy_contract_digest(
            register_spaces,
            reserved_spaces,
            remap_register,
            remap_space,
            &contract_hints,
        );

        // Phase one: capture descriptors/resources into an independently owned
        // immutable generation while the exact title heap is registry-protected.
        let prepare = |heap: &crate::descriptor::host::HostHeap, sampler_key: (usize, u64)| {
            let (heap_id, revision) = heap.legacy_snapshot_key();
            let key = LegacyVariantKey {
                pipeline: *blake3::hash(self.key.as_bytes()).as_bytes(),
                heap_id,
                revision,
                sampler_heap_id: sampler_key.0,
                sampler_revision: sampler_key.1,
                contract,
            };
            {
                let mut cache = self.legacy_variants.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(pipeline) = cache.get(&key) {
                    let current = pipeline.legacy_generation.as_ref()
                        .is_some_and(|generation| heap.legacy_generation_is_current(generation));
                    if current {
                        return Some(Prepared::Ready(pipeline.clone()));
                    }
                    cache.remove(&key);
                }
            }
            let generation = Arc::new(heap.build_legacy_shader_generation(
                &operations,
                &contract_hints,
                register_spaces,
                reserved_spaces,
                remap_register,
                remap_space,
            )?);
            if generation.source_heap_id != heap_id || generation.source_revision != revision {
                return None;
            }
            Some(Prepared::Build(key, generation))
        };
        let prepared = if sampler_heap == 0 {
            crate::descriptor::with_view_host_heap(title_heap, |heap| prepare(heap, (0, 0)))?
        } else {
            crate::descriptor::with_view_sampler_host_heaps(title_heap, sampler_heap, |heap, sampler| {
                prepare(heap, sampler.legacy_snapshot_key())
            })?
        }?;

        let (key, generation) = match prepared {
            Prepared::Ready(pipeline) => return Some(pipeline),
            Prepared::Build(key, generation) => (key, generation),
        };

        // Phase two: no descriptor-registry lock is held while shader
        // translation and native driver PSO compilation run.
        let pipeline = Arc::new(HostPipeline::new_legacy_generation(
            &self.shaders,
            self.graphics.as_deref(),
            generation.clone(),
            remap_register,
            remap_space,
        )?);

        // Phase three: briefly resolve the same title heap and reject the PSO
        // if descriptor writes or heap destruction/replacement raced compilation.
        let publish = |heap: &crate::descriptor::host::HostHeap, sampler_key: (usize, u64)| {
            if !heap.legacy_generation_is_current(&generation)
                || sampler_key != (key.sampler_heap_id, key.sampler_revision)
            {
                return None;
            }
            let mut cache = self.legacy_variants.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = cache.get(&key) {
                let current = existing.legacy_generation.as_ref()
                    .is_some_and(|generation| heap.legacy_generation_is_current(generation));
                if current {
                    return Some(existing.clone());
                }
                cache.remove(&key);
            }
            if cache.len() >= 8 {
                cache.clear();
            }
            cache.retain(|old, _| old.heap_id != key.heap_id || old.revision == key.revision);
            cache.insert(key, pipeline.clone());
            Some(pipeline)
        };
        if sampler_heap == 0 {
            crate::descriptor::with_view_host_heap(title_heap, |heap| publish(heap, (0, 0)))?
        } else {
            crate::descriptor::with_view_sampler_host_heaps(title_heap, sampler_heap, |heap, sampler| {
                publish(heap, sampler.legacy_snapshot_key())
            })?
        }?
    }

    fn make(&self) {
        // Not through `OnceLock::get_or_init`: a worker the driver's compiler
        // crashed under stays inside the call for good (see [`guard_start`]),
        // and anyone else asking would wait for it forever.
        if self.made.get().is_none() {
            let made = if is_bad_key(&self.key) {
                SKIPPED_BAD.fetch_add(1, Ordering::Relaxed);
                tracing::warn!(key = self.key, shaders = ?self.shaders, "not made: the driver's compiler crashed on it before");
                None
            } else {
                let _building = crate::timeline::span("pipeline: build a host pipeline");
                let began = Instant::now();
                let made = HostPipeline::new(&self.shaders, self.graphics.as_deref());
                super::library::note_time(&self.key, began.elapsed().as_millis() as u64);
                made
            };
            let _ = self.made.set(made);
        }
        let (lock, done) = &DONE;
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        done.notify_all();
    }
}


/// Hash the full legacy binding contract with explicit sequence lengths
/// and a versioned domain. Length-prefixing prevents different partitions
/// of the reserved-space and operation-hint sequences from sharing a cache key.
fn legacy_contract_digest(
    register_spaces: [u32; 3],
    reserved_spaces: &[u32],
    remap_register: u32,
    remap_space: u32,
    hints: &[crate::descriptor::legacy::LegacyOperationContractHint],
) -> [u8; 32] {
    let mut hash = blake3::Hasher::new();
    hash.update(b"victory-legacy-pipeline-contract-v3");
    for space in register_spaces {
        hash.update(&space.to_le_bytes());
    }
    hash.update(&(reserved_spaces.len() as u64).to_le_bytes());
    for space in reserved_spaces {
        hash.update(&space.to_le_bytes());
    }
    hash.update(&remap_register.to_le_bytes());
    hash.update(&remap_space.to_le_bytes());
    hash.update(&(hints.len() as u64).to_le_bytes());
    for hint in hints {
        hash.update(&[
            hint.signature.sampler as u8,
            hint.signature.nonuniform as u8,
            hint.signature.bounded as u8,
            hint.raw_twin as u8,
            hint.kind as u8,
            hint.access as u8,
        ]);
        hash.update(&hint.signature.props.0.to_le_bytes());
        hash.update(&hint.signature.props.1.to_le_bytes());
    }
    *hash.finalize().as_bytes()
}

/// Stage order shared with HostPipeline's legacy constructor. Duplicate or
/// unknown stages are rejected rather than letting metadata and PSO stages
/// silently refer to different shaders.
fn legacy_stage_order(stages: &[&str]) -> Option<Vec<usize>> {
    let unique = |name: &str| {
        let mut found = stages.iter().enumerate().filter(|(_, stage)| **stage == name);
        let index = found.next().map(|(index, _)| index)?;
        found.next().is_none().then_some(index)
    };
    if stages.len() == 1 && stages[0] == "compute" {
        return Some(vec![0]);
    }
    if stages.iter().any(|stage| !matches!(*stage, "vertex" | "pixel")) {
        return None;
    }
    let vertex = unique("vertex")?;
    let mut order = vec![vertex];
    if let Some(pixel) = unique("pixel") {
        order.push(pixel);
    }
    (order.len() == stages.len()).then_some(order)
}

/// Pipelines not made for being on the list of those the driver's compiler
/// crashes on.
static SKIPPED_BAD: AtomicU64 = AtomicU64::new(0);

/// The keys of the pipelines the driver's compiler crashed or hung on
/// (`warm-bad.txt` beside the pipeline library). Recorded entries use
/// `<key> fp=<fingerprint> ...` so older binaries still see the key in
/// column one while driver or translator changes retry them automatically;
/// bare `<key> ...` lines remain compatible and `#` begins a comment.
/// Loaded on first use; `VICTORY_WARM_BAD=0` leaves the file unread.
static BAD_KEYS: Mutex<Option<std::collections::HashSet<String>>> = Mutex::new(None);

fn bad_keys<R>(f: impl FnOnce(&mut std::collections::HashSet<String>) -> R) -> R {
    let mut keys = BAD_KEYS.lock().unwrap_or_else(|e| e.into_inner());
    let keys = keys.get_or_insert_with(|| {
        if super::known::bad_list_disabled() {
            return Default::default();
        }
        let listed = super::library::folder()
            .and_then(|d| std::fs::read_to_string(d.join(super::known::WARM_BAD_FILE)).ok())
            .unwrap_or_default();
        if listed.is_empty() {
            return Default::default();
        }
        super::known::parse_bad_keys(&listed, &super::known::fingerprint())
    });
    f(keys)
}

fn is_bad_key(key: &str) -> bool {
    bad_keys(|keys| keys.contains(key))
}

/// Whether the driver's compiler crashes are caught
/// (`VICTORY_COMPILER_GUARD=0`: not).
fn guard_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_COMPILER_GUARD").is_none_or(|v| v != "0"))
}

/// Worker threads that can be told apart by the guard, over the run.
const MAX_SLOTS: usize = 128;
/// Per worker slot: its compile crashed (set in the handler), where.
static CRASHED: [AtomicBool; MAX_SLOTS] = [const { AtomicBool::new(false) }; MAX_SLOTS];
static FAULT_ADDR: [AtomicU64; MAX_SLOTS] = [const { AtomicU64::new(0) }; MAX_SLOTS];
static FAULT_RIP: [AtomicU64; MAX_SLOTS] = [const { AtomicU64::new(0) }; MAX_SLOTS];
static NEXT_SLOT: AtomicUsize = AtomicUsize::new(0);
/// The event the handler signals (a Win32 handle).
static CRASH_EVENT: AtomicUsize = AtomicUsize::new(0);
/// What each slot's worker is making, and whether it takes passes over the
/// screen alone. Never locked by the handler.
static ACTIVE_JOBS: Mutex<Vec<Option<(Arc<Pending>, bool)>>> = Mutex::new(Vec::new());

thread_local! {
    /// This worker's slot (`usize::MAX`: none).
    static WORKER_SLOT: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
    /// Whether this thread is inside the compile of a pipeline.
    static COMPILING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A worker's compile of `p`: noted for the guard while it lasts.
struct Compile {
    slot: usize,
}

impl Compile {
    fn begin(slot: usize, p: &Arc<Pending>, screens_only: bool) -> Compile {
        if slot < MAX_SLOTS && guard_on() {
            let mut jobs = ACTIVE_JOBS.lock().unwrap_or_else(|e| e.into_inner());
            if jobs.len() < MAX_SLOTS {
                jobs.resize(MAX_SLOTS, None);
            }
            jobs[slot] = Some((p.clone(), screens_only));
            COMPILING.set(true);
        }
        Compile { slot }
    }
}

impl Drop for Compile {
    fn drop(&mut self) {
        if COMPILING.replace(false) && self.slot < MAX_SLOTS {
            let mut jobs = ACTIVE_JOBS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(job) = jobs.get_mut(self.slot) {
                *job = None;
            }
        }
    }
}

/// Installs the handler for the driver's compiler crashing (AMD's does on an
/// RX 9070 XT, and not on the same pipelines in every run: an access of the
/// first pages in `amdxc64.dll`) and the thread that deals with what it
/// left. The handler does the least there is: it notes where, signals, and
/// leaves the worker asleep for good. No allocation, no lock, no file: the
/// crash may have been under any of them. The watcher puts the pipeline on
/// the list of those left out (`warm-bad.txt`), says it is not made, gives
/// the worker's place in the counts back and starts another worker.
fn guard_start() {
    use windows_sys::Win32::System::Diagnostics::Debug::AddVectoredExceptionHandler;
    use windows_sys::Win32::System::Threading::CreateEventW;
    static ONCE: std::sync::Once = std::sync::Once::new();
    if !guard_on() {
        return;
    }
    ONCE.call_once(|| {
        // SAFETY: an unnamed auto-reset event, no security attributes.
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if event.is_null() {
            tracing::warn!("no event for the driver's compiler crashes: they are not caught");
            return;
        }
        CRASH_EVENT.store(event as usize, Ordering::Release);
        let spawned = std::thread::Builder::new().name("victory-pipeline-watch".into()).spawn(watch);
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "no thread for the driver's compiler crashes: they are not caught");
            return;
        }
        // SAFETY: a handler that lives as long as the process.
        unsafe {
            AddVectoredExceptionHandler(1, Some(compiler_crashed));
        }
        tracing::info!("the driver's compiler crashing on a worker is caught (VICTORY_COMPILER_GUARD=0: not)");
    });
}

/// The handler: a worker inside a compile read or wrote one of the first
/// pages. See [`guard_start`].
unsafe extern "system" fn compiler_crashed(
    info: *mut windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS,
) -> i32 {
    use windows_sys::Win32::System::Threading::{SetEvent, Sleep};
    const ACCESS_VIOLATION: i32 = 0xc000_0005_u32 as i32;
    const CONTINUE_SEARCH: i32 = 0;
    // SAFETY: the system passes a live record.
    let record = unsafe { &*(*info).ExceptionRecord };
    if record.ExceptionCode != ACCESS_VIOLATION || record.NumberParameters < 2 || record.ExceptionInformation[1] >= 0x10000 {
        return CONTINUE_SEARCH;
    }
    if !COMPILING.try_with(|c| c.get()).unwrap_or(false) {
        return CONTINUE_SEARCH;
    }
    let slot = WORKER_SLOT.try_with(|s| s.get()).unwrap_or(usize::MAX);
    if slot >= MAX_SLOTS {
        return CONTINUE_SEARCH;
    }
    let _ = COMPILING.try_with(|c| c.set(false));
    FAULT_ADDR[slot].store(record.ExceptionInformation[1] as u64, Ordering::Relaxed);
    #[cfg(target_arch = "x86_64")]
    // SAFETY: the system passes a live context.
    FAULT_RIP[slot].store(unsafe { (*(*info).ContextRecord).Rip }, Ordering::Relaxed);
    CRASHED[slot].store(true, Ordering::Release);
    let event = CRASH_EVENT.load(Ordering::Acquire);
    if event != 0 {
        // SAFETY: the event lives as long as the process.
        unsafe { SetEvent(event as windows_sys::Win32::Foundation::HANDLE) };
    }
    loop {
        // SAFETY: a plain sleep.
        unsafe { Sleep(u32::MAX - 1) };
    }
}

/// The thread that deals with the workers the compiler crashed under.
fn watch() {
    use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
    loop {
        let event = CRASH_EVENT.load(Ordering::Acquire);
        // SAFETY: the event lives as long as the process.
        unsafe { WaitForSingleObject(event as windows_sys::Win32::Foundation::HANDLE, INFINITE) };
        for slot in 0..MAX_SLOTS {
            if CRASHED[slot].swap(false, Ordering::AcqRel) {
                lost(slot);
            }
        }
    }
}

/// The worker at `slot` is gone with the pipeline it was making.
fn lost(slot: usize) {
    let job = {
        let mut jobs = ACTIVE_JOBS.lock().unwrap_or_else(|e| e.into_inner());
        jobs.get_mut(slot).and_then(Option::take)
    };
    let Some((p, screens_only)) = job else {
        return;
    };
    tracing::error!(
        key = p.key,
        shaders = ?p.shaders,
        rip = format_args!("{:#x}", FAULT_RIP[slot].load(Ordering::Relaxed)),
        address = format_args!("{:#x}", FAULT_ADDR[slot].load(Ordering::Relaxed)),
        "the driver's compiler crashed making a pipeline: it is left out, the worker is replaced"
    );
    let known = bad_keys(|keys| !keys.insert(p.key.clone()));
    if !known && let Some(dir) = super::library::folder() {
        use std::io::Write;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(super::known::WARM_BAD_FILE));
        if let Ok(mut f) = file {
            let fingerprint = super::known::fingerprint();
            let reason = format!("ended the compiler in a run: {:?}", p.shaders);
            let _ = writeln!(f, "{}", super::known::format_bad_entry(&p.key, &fingerprint, &reason));
        }
    }
    let _ = p.made.set(None);
    if p.was_slow.swap(false, Ordering::Relaxed) {
        let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        queue.slow_now = queue.slow_now.saturating_sub(1);
        AVAILABLE.notify_all();
    }
    {
        let (lock, done) = &DONE;
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        done.notify_all();
    }
    if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
        drained();
    }
    if !spawn_worker(screens_only) {
        tracing::warn!("no worker to take the place of the one the compiler crashed under");
    }
}

/// Why a pipeline has no host pipeline (diagnostics): its shaders that do
/// not translate, else "refused" or "being made"; `None` if it has one.
#[cfg(feature = "diagnostics")]
pub(crate) fn missing(p: &Pending) -> Option<String> {
    match p.made.get() {
        Some(Some(_)) => None,
        None => Some("being made".into()),
        Some(None) => {
            let failed: Vec<String> = p
                .shaders
                .iter()
                .filter(|s| matches!(s.translated.get(), Some(None)))
                .map(|s| format!("{} {}", s.stage, s.hash))
                .collect();
            Some(if failed.is_empty() {
                format!("refused {:?}", p.shaders)
            } else {
                failed.join(" + ")
            })
        }
    }
}

/// The hashes of the shaders `p` is made of.
pub(crate) fn hashes(p: &Pending) -> String {
    let hashes: Vec<&str> = p.shaders.iter().map(|s| s.hash.as_str()).collect();
    hashes.join("+")
}

/// Signalled whenever a worker has made a pipeline.
static DONE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// Waiting allowed per title frame, over all threads.
fn wait_budget() -> Duration {
    static BUDGET: OnceLock<Duration> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let millis = std::env::var("VICTORY_PIPELINE_WAIT_MS")
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(500);
        tracing::info!(millis, "host pipeline wait budget per frame");
        Duration::from_millis(millis)
    })
}

/// As [`wait_budget`], for passes over the screen (`VICTORY_SCREEN_WAIT_MS`,
/// 10 s; 0: like the others). Below the title's 30 s watchdog.
fn screen_budget() -> Duration {
    static BUDGET: OnceLock<Duration> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        let millis = std::env::var("VICTORY_SCREEN_WAIT_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(10_000);
        Duration::from_millis(millis)
    })
}

/// Whether passes over the screen go before the others.
fn screens_first() -> bool {
    !screen_budget().is_zero()
}

/// Pipelines queued and not made yet.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Pipelines queued and not made yet (for the frame line).
pub(crate) fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// The host pipeline if it is made (or is made within the frame's budget);
/// queues it on first use.
pub(crate) fn ready(p: &Arc<Pending>) -> Option<&HostPipeline> {
    // A still-pending pipeline was requested by the title too. Prewarm it
    // on the next launch, even if this run never got to use it.
    if !p.used.load(Ordering::Relaxed) && !p.used.swap(true, Ordering::Relaxed) {
        super::library::note_used(&p.key);
    }
    if p.made.get().is_none() {
        start(p, REQUESTED);
        wait(p, crate::frame::current());
    }
    p.made.get()?.as_ref()
}

/// Makes `p` on this thread if it is not made yet (waiting for a worker
/// that is making it); whether it has a host pipeline.
pub(crate) fn now(p: &Arc<Pending>) -> bool {
    p.make();
    p.made.get().is_some_and(|made| made.is_some())
}

/// At the title's creation of a pipeline: starts it at once if an earlier
/// run drew with it (during loading, so the world's first frames find it).
pub(crate) fn early(p: &Arc<Pending>) {
    if !p.shaders.is_empty() && super::library::wanted_early(&p.key) {
        super::library::EARLY.fetch_add(1, Ordering::Relaxed);
        start(p, EARLY);
    }
}

/// Whether the frame's budget is one for all threads together: a thread
/// that waits takes what is left of it and gives back what it did not
/// use. Counted only when a wait had ended, the budget was one per thread:
/// each of the title's five recording threads began its first wait of a
/// frame with nothing counted yet and waited the whole half second, 2.5 s
/// of waiting in every frame in which pipelines were being made (runs
/// 34-49: "2504 ms waiting for pipelines" in each such frame).
/// On by default; `VICTORY_PIPELINE_WAIT_SHARED=0` counts as before.
fn shared_budget() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_PIPELINE_WAIT_SHARED").is_none_or(|v| v != "0"))
}

/// Waits for `p` while frame `frame` has budget left.
fn wait(p: &Pending, frame: u64) {
    let screen = p.screen && screens_first();
    let budget = if screen { screen_budget() } else { wait_budget() };
    if budget.is_zero() {
        return;
    }
    // The frame the budget belongs to, and what was waited of it (or is
    // taken by a thread waiting now); of the passes over the screen too.
    static SPENT: [Mutex<(u64, Duration)>; 2] = [const { Mutex::new((u64::MAX, Duration::ZERO)) }; 2];
    let spent_of = &SPENT[usize::from(screen)];
    let shared = shared_budget();
    let left = {
        let mut spent = spent_of.lock().unwrap_or_else(|e| e.into_inner());
        if spent.0 != frame {
            *spent = (frame, Duration::ZERO);
        }
        let left = budget.saturating_sub(spent.1);
        if shared {
            spent.1 += left;
        }
        left
    };
    if left.is_zero() {
        return;
    }
    let waiting = crate::timeline::span("pipeline: first use waits for a host pipeline");
    let started = Instant::now();
    let (lock, done) = &DONE;
    let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
    while p.made.get().is_none() {
        let rest = left.saturating_sub(started.elapsed());
        if rest.is_zero() {
            break;
        }
        held = done.wait_timeout(held, rest).unwrap_or_else(|e| e.into_inner()).0;
    }
    drop(held);
    let waited = started.elapsed().min(left);
    waiting.end();
    if screen && waited > Duration::from_millis(500) {
        tracing::info!(
            ms = waited.as_millis() as u64,
            made = p.made.get().is_some(),
            shaders = ?p.shaders,
            "a pass over the screen was waited for (VICTORY_SCREEN_WAIT_MS=0: dropped past half a second a frame)"
        );
    }
    {
        let mut spent = spent_of.lock().unwrap_or_else(|e| e.into_inner());
        // A frame that began meanwhile has its own budget.
        if spent.0 == frame {
            if shared {
                spent.1 = spent.1.saturating_sub(left - waited);
            } else {
                spent.1 += waited;
            }
        }
    }
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(
        crate::copystat::C::PipelineWaitUs,
        started.elapsed().as_micros() as u64,
    );
}

const NOT_QUEUED: u8 = 0;
const EARLY: u8 = 1;
const REQUESTED: u8 = 2;
const MAKING: u8 = 3;

/// How many workers may make pipelines at once that are known to take long
/// and that no draw has asked for: a quarter of them. On a fresh cache (a
/// change of the translator or the driver) the early list begins with
/// programs that take tens of seconds each: all 16 workers were in them
/// through the whole of the title's loading, 97 pipelines made in 20 s, and
/// the first minute and a half of the world ran at 0.5 to 1.6 s a frame,
/// dropping up to 2,900 draws a frame (run shaders-1).
/// `VICTORY_PIPELINE_SLOW=0`: in the order the title creates them, as before.
fn slow_limit() -> usize {
    static LIMIT: OnceLock<usize> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        if std::env::var_os("VICTORY_PIPELINE_SLOW").is_some_and(|v| v == "0") {
            usize::MAX
        } else {
            (worker_count(None, std::thread::available_parallelism().map_or(2, |n| n.get())) / 4).max(1)
        }
    })
}

struct Queue {
    /// Requested passes over the screen: before all others, and the only ones
    /// [`SCREEN_WORKERS`] take.
    screen: VecDeque<Arc<Pending>>,
    early: VecDeque<Arc<Pending>>,
    /// Those of the early ones known to take long, and how many of them are
    /// being made ([`slow_limit`]).
    slow: VecDeque<Arc<Pending>>,
    slow_now: usize,
    requested: VecDeque<Arc<Pending>>,
}

impl Queue {
    const fn new() -> Self {
        Self {
            screen: VecDeque::new(),
            early: VecDeque::new(),
            slow: VecDeque::new(),
            slow_now: 0,
            requested: VecDeque::new(),
        }
    }

    /// Queues an unrequested pipeline or promotes one queued at creation.
    /// Returns whether it is new to the queue, or `None` if nothing changed.
    fn push(&mut self, p: &Arc<Pending>, priority: u8) -> Option<bool> {
        self.push_as(p, priority, slow_limit() != usize::MAX && super::library::slow(&p.key))
    }

    fn push_as(&mut self, p: &Arc<Pending>, priority: u8, slow: bool) -> Option<bool> {
        let prev = p.queue_state.load(Ordering::Relaxed);
        if prev >= priority {
            return None;
        }
        p.queue_state.store(priority, Ordering::Relaxed);
        if priority == REQUESTED && p.screen && screens_first() {
            self.screen.push_back(p.clone());
        } else if priority == REQUESTED {
            self.requested.push_back(p.clone());
        } else if slow {
            self.slow.push_back(p.clone());
        } else {
            self.early.push_back(p.clone());
        }
        Some(prev == NOT_QUEUED)
    }

    fn pop(&mut self, screens_only: bool, slow_limit: usize) -> Option<Arc<Pending>> {
        // An early entry can have been promoted and claimed already.
        let unclaimed = |list: &mut VecDeque<Arc<Pending>>| {
            std::iter::from_fn(|| list.pop_front()).find(|p| p.queue_state.load(Ordering::Relaxed) == EARLY)
        };
        let mut p = self.screen.pop_front();
        if p.is_none() && !screens_only {
            p = self.requested.pop_front().or_else(|| unclaimed(&mut self.early));
            if p.is_none() && self.slow_now < slow_limit {
                p = unclaimed(&mut self.slow);
                if let Some(p) = &p {
                    p.was_slow.store(true, Ordering::Relaxed);
                    self.slow_now += 1;
                }
            }
        }
        let p = p?;
        p.queue_state.store(MAKING, Ordering::Relaxed);
        Some(p)
    }
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());
static AVAILABLE: Condvar = Condvar::new();

/// Start or promote work for a draw without waiting behind the entire early
/// list. Queue changes and worker claims happen under the same lock.
fn start(p: &Arc<Pending>, priority: u8) {
    if p.queue_state.load(Ordering::Relaxed) >= priority {
        return;
    }
    if !workers() {
        if p.queue_state.swap(MAKING, Ordering::Relaxed) == NOT_QUEUED {
            p.make();
        }
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(new) = queue.push(p, priority) {
        if new {
            PEAK.fetch_max(WAITING.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
        // (One woken could be a worker that takes passes over the screen
        // alone: it would leave the pipeline to nobody.)
        AVAILABLE.notify_all();
    }
}

/// Workers that make passes over the screen alone, besides the others.
const SCREEN_WORKERS: usize = 2;

fn next(screens_only: bool) -> Arc<Pending> {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(p) = queue.pop(screens_only, slow_limit()) {
            return p;
        }
        queue = AVAILABLE.wait(queue).unwrap_or_else(|e| e.into_inner());
    }
}

/// How many workers make pipelines: `asked` (`VICTORY_PIPELINE_WORKERS`, 1 to
/// 64), else two thirds of the logical processors, 2 to 16. They run below the
/// title's own threads, and a cold cache queues hundreds at once.
fn worker_count(asked: Option<usize>, processors: usize) -> usize {
    match asked {
        Some(n) => n.clamp(1, 64),
        None => (processors * 2 / 3).clamp(2, 16),
    }
}

/// Starts the workers ([`worker_count`]) on first use.
fn workers() -> bool {
    static RUNNING: OnceLock<bool> = OnceLock::new();
    *RUNNING.get_or_init(|| {
        let mut running = false;
        let workers = worker_count(
            std::env::var("VICTORY_PIPELINE_WORKERS")
                .ok()
                .and_then(|v| v.trim().parse().ok()),
            std::thread::available_parallelism().map_or(2, |n| n.get()),
        );
        tracing::info!(workers, "pipeline workers");
        let screens = if screens_first() { SCREEN_WORKERS } else { 0 };
        guard_start();
        for i in 0..workers + screens {
            if spawn_worker(i >= workers) {
                running = true;
            }
        }
        running
    })
}

/// Starts one worker: one for passes over the screen alone, or one of the
/// others.
fn spawn_worker(screens_only: bool) -> bool {
    let slot = NEXT_SLOT.fetch_add(1, Ordering::Relaxed);
    let spawned = std::thread::Builder::new()
        .name(format!("victory-pipelines-{slot}"))
        .spawn(move || {
            WORKER_SLOT.set(slot);
            // Below the title's own threads (loading, recording),
            // and the streaming one, which is below normal itself
            // (`VICTORY_PIPELINE_LOWEST=0`: level with it, as before).
            let lowest = !screens_only && std::env::var_os("VICTORY_PIPELINE_LOWEST").is_none_or(|v| v != "0");
            // SAFETY: a plain call on our own thread.
            unsafe {
                use windows::Win32::System::Threading::*;
                let priority = if lowest { THREAD_PRIORITY_LOWEST } else { THREAD_PRIORITY_BELOW_NORMAL };
                let _ = SetThreadPriority(GetCurrentThread(), priority);
            }
            loop {
                let p = next(screens_only);
                {
                    // (If the compiler crashes in here this thread never
                    // returns: `lost` does what follows for it.)
                    let _compile = Compile::begin(slot, &p, screens_only);
                    p.make();
                }
                if p.was_slow.load(Ordering::Relaxed) {
                    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                    queue.slow_now -= 1;
                    AVAILABLE.notify_all();
                }
                if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
                    drained();
                } else {
                    super::library::save(false);
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "no pipeline worker");
        false
    } else {
        true
    }
}

/// The most pipelines waiting at once since the workers last ran out.
static PEAK: AtomicU64 = AtomicU64::new(0);

/// The workers ran out of work: logged after a batch of 10 or more, and
/// the cache saved (at most every 20 s).
fn drained() {
    use super::library::{EARLY, LOADED, MADE};
    if PEAK.swap(0, Ordering::Relaxed) >= 10 {
        tracing::info!(
            made = MADE.load(Ordering::Relaxed),
            loaded = LOADED.load(Ordering::Relaxed),
            started_early = EARLY.load(Ordering::Relaxed),
            "host pipelines all made"
        );
    }
    super::library::save(false);
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn legacy_stage_order_matches_the_pipeline_stage_contract() {
        assert_eq!(legacy_stage_order(&["compute"]), Some(vec![0]));
        assert_eq!(legacy_stage_order(&["pixel", "vertex"]), Some(vec![1, 0]));
        assert_eq!(legacy_stage_order(&["vertex", "pixel"]), Some(vec![0, 1]));
        assert_eq!(legacy_stage_order(&["vertex"]), Some(vec![0]));
        assert_eq!(legacy_stage_order(&["mesh"]), None);
        assert_eq!(legacy_stage_order(&["vertex", "vertex"]), None);
        assert_eq!(legacy_stage_order(&["compute", "pixel"]), None);
        assert_eq!(legacy_stage_order(&["vertex", "geometry"]), None);
    }

    #[test]
    fn worker_count_follows_the_processors_and_the_switch() {
        assert_eq!(worker_count(None, 1), 2);
        assert_eq!(worker_count(None, 24), 16);
        assert_eq!(worker_count(None, 64), 16);
        assert_eq!(worker_count(Some(0), 24), 1);
        assert_eq!(worker_count(Some(20), 24), 20);
    }

    /// A first use queues the pipeline and, within the budget, gets the
    /// worker's answer (here: no host pipeline for no shaders).
    #[test]
    fn legacy_variant_keys_separate_heap_revisions_and_contracts() {
        let base = super::LegacyVariantKey {
            pipeline: [2; 32],
            heap_id: 7,
            revision: 11,
            sampler_heap_id: 9,
            sampler_revision: 13,
            contract: [3; 32],
        };
        assert_eq!(base, super::LegacyVariantKey { ..base });
        assert_ne!(base, super::LegacyVariantKey { revision: 12, ..base });
        assert_ne!(base, super::LegacyVariantKey { heap_id: 8, ..base });
        assert_ne!(base, super::LegacyVariantKey { sampler_heap_id: 10, ..base });
        assert_ne!(base, super::LegacyVariantKey { sampler_revision: 14, ..base });
        assert_ne!(base, super::LegacyVariantKey { contract: [4; 32], ..base });
        assert_ne!(base, super::LegacyVariantKey { pipeline: [5; 32], ..base });
    }

    #[test]
    fn legacy_contract_digest_length_prefixes_variable_sequences() {
        use crate::descriptor::legacy::{DescriptorKind, LegacyHeapOperationSignature, LegacyOperationContractHint};
        let hint = LegacyOperationContractHint {
            signature: LegacyHeapOperationSignature {
                sampler: false,
                nonuniform: true,
                bounded: false,
                props: (11, 0),
            },
            kind: DescriptorKind::Srv,
            access: victory_shader::emit::HeapOperationAccess::Image,
            raw_twin: false,
        };
        let base = super::legacy_contract_digest([1, 2, 3], &[4, 5], 6, 7, &[hint]);
        assert_ne!(base, super::legacy_contract_digest([1, 2, 3], &[4], 5, 6, &[hint]));
        assert_ne!(base, super::legacy_contract_digest([1, 2, 3], &[4, 5, 6], 7, 0, &[]));
        assert_ne!(base, super::legacy_contract_digest([1, 2, 3], &[4, 5], 6, 7, &[]));
        assert_eq!(base, super::legacy_contract_digest([1, 2, 3], &[4, 5], 6, 7, &[hint]));
    }

    #[test]
    fn first_use_is_made_by_a_worker() {
        let p = Arc::new(Pending::new(Vec::new(), None));
        assert!(ready(&p).is_none());
        assert_ne!(p.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        let started = Instant::now();
        while p.made.get().is_none() && started.elapsed() < Duration::from_secs(10) {
            std::thread::yield_now();
        }
        assert!(matches!(p.made.get(), Some(None)));
    }

    /// A pipeline the compiler crashed on is not made again: no compile.
    #[test]
    fn a_pipeline_on_the_bad_list_is_not_compiled() {
        let mut p = Pending::new(Vec::new(), None);
        p.key = "bad-pipeline-test".to_owned();
        bad_keys(|keys| keys.insert(p.key.clone()));
        let before = SKIPPED_BAD.load(Ordering::Relaxed);
        p.make();
        assert!(matches!(p.made.get(), Some(None)));
        assert!(SKIPPED_BAD.load(Ordering::Relaxed) > before);
    }

    #[test]
    fn pending_pipeline_is_recorded_for_the_next_launch() {
        let mut p = Pending::new(Vec::new(), None);
        p.key = "pending-pipeline-test".to_owned();
        // Simulate a worker that has taken the job but cannot finish it yet.
        p.queue_state.store(MAKING, Ordering::Relaxed);
        let p = Arc::new(p);

        assert!(!super::super::library::wanted_early(&p.key));
        assert!(ready(&p).is_none());
        assert!(p.made.get().is_none());
        assert!(super::super::library::wanted_early(&p.key));
    }

    #[test]
    fn draws_promote_early_pipelines_without_claiming_them_twice() {
        let earlier = Arc::new(Pending::new(Vec::new(), None));
        let promoted = Arc::new(Pending::new(Vec::new(), None));
        let requested = Arc::new(Pending::new(Vec::new(), None));
        let mut queue = Queue::new();

        assert_eq!(queue.push(&earlier, EARLY), Some(true));
        assert_eq!(queue.push(&promoted, EARLY), Some(true));
        assert_eq!(queue.push(&requested, REQUESTED), Some(true));
        assert_eq!(queue.push(&promoted, REQUESTED), Some(false));
        assert_eq!(queue.push(&promoted, REQUESTED), None);

        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &requested));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &promoted));
        assert_eq!(queue.push(&promoted, REQUESTED), None);
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &earlier));
        assert!(queue.pop(false, 1).is_none());
    }

    #[test]
    fn pipelines_known_to_take_long_leave_workers_for_the_others() {
        let new = || Arc::new(Pending::new(Vec::new(), None));
        let (long, longer, asked, quick) = (new(), new(), new(), new());
        let mut queue = Queue::new();
        for p in [&long, &longer, &asked] {
            assert_eq!(queue.push_as(p, EARLY, true), Some(true));
        }
        assert_eq!(queue.push_as(&quick, EARLY, false), Some(true));
        // The quick one first, then one long one at a time; one a draw asks
        // for waits for nobody.
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &quick));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &long));
        assert!(queue.pop(false, 1).is_none());
        assert_eq!(queue.push_as(&asked, REQUESTED, true), Some(false));
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &asked));
        assert!(!asked.was_slow.load(Ordering::Relaxed));
        assert!(queue.pop(false, 1).is_none());
        queue.slow_now -= 1;
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &longer));
        assert!(queue.pop(false, 1).is_none());
    }

    /// Passes over the screen go before all others, and workers of their own
    /// take nothing else.
    #[test]
    fn passes_over_the_screen_go_first() {
        let of = |screen| {
            let mut p = Pending::new(Vec::new(), None);
            p.screen = screen;
            Arc::new(p)
        };
        let (world, screen) = (of(false), of(true));
        let mut queue = Queue::new();
        assert_eq!(queue.push(&world, REQUESTED), Some(true));
        assert_eq!(queue.push(&screen, REQUESTED), Some(true));
        assert!(Arc::ptr_eq(&queue.pop(true, 1).unwrap(), &screen));
        assert!(queue.pop(true, 1).is_none());
        assert!(Arc::ptr_eq(&queue.pop(false, 1).unwrap(), &world));
    }
}
