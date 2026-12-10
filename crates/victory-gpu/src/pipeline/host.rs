//! Host pipelines for title pipelines (decision 0007, step 3): the
//! title's graphics state with the translated shaders, under a root
//! signature of our own that the translated shaders' bindings define
//! (`victory_shader::emit`): per stage one block of root constants for the
//! user data, root views for the title's root views, static samplers for
//! the immediate samplers, and directly indexed heaps.

use std::ffi::{CStr, CString};
use std::sync::Arc;

use victory_shader::emit::{ROOT_CBV_SPACE, SAMPLER_SPACE, USER_DATA_SPACE};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

use super::{Shader, Translated};
use crate::host::host;

/// A stream's graphics state, owned (the title's stream lives only for the
/// creation call). Subobjects the stream leaves out keep D3D12's defaults.
pub(crate) struct GraphicsState {
    pub(super) blend: D3D12_BLEND_DESC,
    pub(super) sample_mask: u32,
    pub(super) rasterizer: D3D12_RASTERIZER_DESC,
    pub(super) depth: D3D12_DEPTH_STENCIL_DESC,
    pub(super) depth_bounds: bool,
    /// Input elements, their names pointing into `names`.
    pub(super) inputs: Vec<D3D12_INPUT_ELEMENT_DESC>,
    pub(super) names: Vec<CString>,
    pub(super) strip_cut: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE,
    pub(crate) topology: D3D12_PRIMITIVE_TOPOLOGY_TYPE,
    pub(crate) targets: D3D12_RT_FORMAT_ARRAY,
    pub(super) depth_format: DXGI_FORMAT,
    pub(super) samples: DXGI_SAMPLE_DESC,
}

impl Default for GraphicsState {
    fn default() -> Self {
        let target = D3D12_RENDER_TARGET_BLEND_DESC {
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_ZERO,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_ZERO,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            LogicOp: D3D12_LOGIC_OP_NOOP,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let keep = D3D12_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D12_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D12_STENCIL_OP_KEEP,
            StencilPassOp: D3D12_STENCIL_OP_KEEP,
            StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS,
        };
        GraphicsState {
            blend: D3D12_BLEND_DESC {
                RenderTarget: [target; 8],
                ..Default::default()
            },
            sample_mask: u32::MAX,
            rasterizer: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_BACK,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            depth: D3D12_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D12_COMPARISON_FUNC_LESS,
                StencilReadMask: 0xff,
                StencilWriteMask: 0xff,
                FrontFace: keep,
                BackFace: keep,
                ..Default::default()
            },
            depth_bounds: false,
            inputs: Vec::new(),
            names: Vec::new(),
            strip_cut: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED,
            topology: D3D12_PRIMITIVE_TOPOLOGY_TYPE_UNDEFINED,
            targets: D3D12_RT_FORMAT_ARRAY::default(),
            depth_format: DXGI_FORMAT_UNKNOWN,
            samples: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
        }
    }
}

/// Integer render target formats: D3D12 cannot blend into them.
fn integer_format(f: DXGI_FORMAT) -> bool {
    matches!(
        f,
        DXGI_FORMAT_R32G32B32A32_UINT
            | DXGI_FORMAT_R32G32B32A32_SINT
            | DXGI_FORMAT_R32G32B32_UINT
            | DXGI_FORMAT_R32G32B32_SINT
            | DXGI_FORMAT_R16G16B16A16_UINT
            | DXGI_FORMAT_R16G16B16A16_SINT
            | DXGI_FORMAT_R32G32_UINT
            | DXGI_FORMAT_R32G32_SINT
            | DXGI_FORMAT_R10G10B10A2_UINT
            | DXGI_FORMAT_R8G8B8A8_UINT
            | DXGI_FORMAT_R8G8B8A8_SINT
            | DXGI_FORMAT_R16G16_UINT
            | DXGI_FORMAT_R16G16_SINT
            | DXGI_FORMAT_R32_UINT
            | DXGI_FORMAT_R32_SINT
            | DXGI_FORMAT_R8G8_UINT
            | DXGI_FORMAT_R8G8_SINT
            | DXGI_FORMAT_R16_UINT
            | DXGI_FORMAT_R16_SINT
            | DXGI_FORMAT_R8_UINT
            | DXGI_FORMAT_R8_SINT
    )
}

/// The title's blend state as the host takes it: blending off on integer
/// render targets. The console ignores blending there, and titles leave it
/// on (the world sets it on an `R8_UINT` target), but D3D12 does not allow
/// it: vkd3d-proton refuses such a pipeline with `E_INVALIDARG` ("using
/// integer format is not supported"), and its draws are lost. With one
/// description for every target, each target gets its own copy so the
/// others keep theirs.
fn host_blend(blend: &D3D12_BLEND_DESC, targets: &D3D12_RT_FORMAT_ARRAY) -> D3D12_BLEND_DESC {
    let count = (targets.NumRenderTargets as usize).min(8);
    let per_target = blend.IndependentBlendEnable.as_bool();
    let blends = |i: usize| {
        blend.RenderTarget[if per_target { i } else { 0 }]
            .BlendEnable
            .as_bool()
    };
    if !(0..count).any(|i| integer_format(targets.RTFormats[i]) && blends(i)) {
        return *blend;
    }
    let mut host = *blend;
    if !per_target {
        host.IndependentBlendEnable = true.into();
        host.RenderTarget = [blend.RenderTarget[0]; 8];
    }
    for i in 0..count {
        if integer_format(targets.RTFormats[i]) {
            host.RenderTarget[i].BlendEnable = false.into();
        }
    }
    host
}

impl GraphicsState {
    /// Whether the draws are a pass over the screen: no vertex input, no
    /// depth or stencil, a target. Such passes fill tables once; their shaders
    /// are few. (After Belobug/VIctory-Belobug-AMD 18e57db8.)
    pub(crate) fn screen_pass(&self) -> bool {
        self.inputs.is_empty()
            && (self.depth_format == DXGI_FORMAT_UNKNOWN
                || !self.depth.DepthEnable.as_bool() && !self.depth.StencilEnable.as_bool())
            && self.targets.NumRenderTargets > 0
            && self.topology == D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE
    }

    /// Takes in one subobject of a stream: its type, then its data at +4
    /// (+8 for those holding pointers).
    ///
    /// # Safety
    /// `at` points at a whole subobject of type `kind`.
    pub(crate) unsafe fn read(&mut self, kind: u32, at: *const u8) {
        // SAFETY: the caller passes a whole subobject.
        unsafe {
            let data = at.add(4);
            match kind {
                8 => self.blend = data.cast::<D3D12_BLEND_DESC>().read_unaligned(),
                9 => self.sample_mask = data.cast::<u32>().read_unaligned(),
                10 => self.rasterizer = data.cast::<D3D12_RASTERIZER_DESC>().read_unaligned(),
                11 => {
                    self.depth = data.cast::<D3D12_DEPTH_STENCIL_DESC>().read_unaligned();
                    self.depth_bounds = false;
                }
                21 => {
                    let d = data.cast::<D3D12_DEPTH_STENCIL_DESC1>().read_unaligned();
                    self.depth_bounds = d.DepthBoundsTestEnable.as_bool();
                    self.depth = D3D12_DEPTH_STENCIL_DESC {
                        DepthEnable: d.DepthEnable,
                        DepthWriteMask: d.DepthWriteMask,
                        DepthFunc: d.DepthFunc,
                        StencilEnable: d.StencilEnable,
                        StencilReadMask: d.StencilReadMask,
                        StencilWriteMask: d.StencilWriteMask,
                        FrontFace: d.FrontFace,
                        BackFace: d.BackFace,
                    };
                }
                12 => {
                    let layout = at.add(8).cast::<D3D12_INPUT_LAYOUT_DESC>().read_unaligned();
                    if layout.pInputElementDescs.is_null() {
                        return;
                    }
                    let elements = std::slice::from_raw_parts(
                        layout.pInputElementDescs,
                        layout.NumElements as usize,
                    );
                    self.names = elements
                        .iter()
                        .map(|e| CStr::from_ptr(e.SemanticName.0.cast()).to_owned())
                        .collect();
                    self.inputs = elements
                        .iter()
                        .zip(&self.names)
                        .map(|(e, name)| D3D12_INPUT_ELEMENT_DESC {
                            SemanticName: PCSTR(name.as_ptr().cast()),
                            Format: DXGI_FORMAT(
                                crate::resource::pc_format(e.Format.0 as u32) as i32
                            ),
                            ..*e
                        })
                        .collect();
                }
                13 => {
                    self.strip_cut =
                        D3D12_INDEX_BUFFER_STRIP_CUT_VALUE(data.cast::<i32>().read_unaligned())
                }
                14 => {
                    self.topology =
                        D3D12_PRIMITIVE_TOPOLOGY_TYPE(data.cast::<i32>().read_unaligned())
                }
                15 => {
                    self.targets = data.cast::<D3D12_RT_FORMAT_ARRAY>().read_unaligned();
                    for f in &mut self.targets.RTFormats {
                        f.0 = crate::resource::target_format(crate::resource::pc_format(
                            f.0 as u32,
                        )) as i32;
                    }
                }
                16 => {
                    let f = data.cast::<u32>().read_unaligned();
                    self.depth_format = DXGI_FORMAT(crate::resource::pc_format(f) as i32);
                }
                17 => self.samples = data.cast::<DXGI_SAMPLE_DESC>().read_unaligned(),
                _ => {}
            }
        }
    }

    /// Everything the state holds, as text: part of a pipeline's name in
    /// the library and of the key a title pipeline is started early by.
    pub(crate) fn describe(&self) -> String {
        let inputs: Vec<String> = self
            .inputs
            .iter()
            .zip(&self.names)
            .map(|(e, name)| {
                format!(
                    "{name:?} {} {} {} {} {} {}",
                    e.SemanticIndex, e.Format.0, e.InputSlot, e.AlignedByteOffset, e.InputSlotClass.0, e.InstanceDataStepRate
                )
            })
            .collect();
        let bounds = if self.depth_bounds {
            " depth-bounds"
        } else {
            ""
        };
        format!(
            "{:?} {} {:?} {:?}{bounds} {inputs:?} {} {} {:?} {} {:?}",
            self.blend,
            self.sample_mask,
            self.rasterizer,
            self.depth,
            self.strip_cut.0,
            self.topology.0,
            self.targets,
            self.depth_format.0,
            self.samples
        )
    }

    fn depth1(&self) -> D3D12_DEPTH_STENCIL_DESC1 {
        let d = &self.depth;
        D3D12_DEPTH_STENCIL_DESC1 {
            DepthEnable: d.DepthEnable,
            DepthWriteMask: d.DepthWriteMask,
            DepthFunc: d.DepthFunc,
            StencilEnable: d.StencilEnable,
            StencilReadMask: d.StencilReadMask,
            StencilWriteMask: d.StencilWriteMask,
            FrontFace: d.FrontFace,
            BackFace: d.BackFace,
            DepthBoundsTestEnable: self.depth_bounds.into(),
        }
    }

    /// The vertex buffer slots the input layout reads.
    fn slots(&self) -> u32 {
        self.inputs
            .iter()
            .fold(0, |m, e| m | 1 << e.InputSlot.min(31))
    }

    /// The input elements with their byte offsets worked out.
    fn elements(&self) -> Vec<Input> {
        let mut next = [0u32; 32];
        self.inputs
            .iter()
            .map(|e| {
                let slot = e.InputSlot.min(31) as usize;
                let format = e.Format.0 as u32;
                let bytes = crate::resource::element(format).map_or(0, |(b, _)| b as u32);
                // An appended element starts at the next multiple of
                // min(4, its size) after the previous one, where D3D12 (and
                // vkd3d) place it; the host pipeline gets the title's
                // descriptions, so the offsets read here must match.
                let offset = if e.AlignedByteOffset == D3D12_APPEND_ALIGNED_ELEMENT {
                    next[slot]
                        .checked_next_multiple_of(bytes.clamp(1, 4))
                        .unwrap_or(u32::MAX)
                } else {
                    e.AlignedByteOffset
                };
                next[slot] = offset.saturating_add(bytes);
                Input {
                    slot: slot as u32,
                    offset,
                    format,
                    per_instance: e.InputSlotClass == D3D12_INPUT_CLASSIFICATION_PER_INSTANCE_DATA,
                }
            })
            .collect()
    }
}

/// One input element: vertex buffer slot, byte offset, format.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Input {
    pub(crate) slot: u32,
    pub(crate) offset: u32,
    pub(crate) format: u32,
    pub(crate) per_instance: bool,
}

/// The console's own primitive topology types.
const RECTANGLES: i32 = 19;
const QUADS: i32 = 32;

/// Whether the title's root SRVs are bound as one-view tables of the
/// buffer's host copy, whose reads past its end return zeros, rather than
/// as root descriptors, which have no size: a mesh shader's vertex fetch
/// has no record limit, and a read past the copy reaches whatever the host
/// placed after it (memory it has freed: the device is removed, upstream
/// PR #493). `VICTORY_ROOT_SRV_DIRECT=1` goes back to root descriptors.
pub(crate) fn bounded_root_srvs() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_ROOT_SRV_DIRECT").is_none())
}

/// One stage of a host pipeline and where its bindings go.
pub(crate) struct Stage {
    pub(crate) shader: Arc<Shader>,
    /// Present only for a generation-specific legacy pipeline variant.
    legacy_translation: Option<Arc<Translated>>,
    /// The root parameter of its user data, and its size in dwords.
    pub(crate) user_data: Option<(u32, u32)>,
    /// Root parameters of its root views: (title root parameter, ours).
    pub(crate) root_cbvs: Vec<(u8, u32)>,
    pub(crate) root_srvs: Vec<(u8, u32)>,
    /// Root UAVs: one-view tables like the SRVs (or root descriptors with
    /// `VICTORY_ROOT_SRV_DIRECT=1`).
    pub(crate) root_uavs: Vec<(u8, u32)>,
}

impl Stage {
    pub(crate) fn translated(&self) -> &Translated {
        self.legacy_translation.as_deref().unwrap_or_else(|| {
            self.shader
                .translated()
                .expect("host pipelines are made from translated shaders")
        })
    }
}

pub(crate) struct HostPipeline {
    /// A compute pipeline (else graphics).
    pub(crate) compute: bool,
    /// A mesh pipeline (graphics without vertex input).
    pub(crate) mesh: bool,
    pub(crate) pso: ID3D12PipelineState,
    pub(crate) root: ID3D12RootSignature,
    /// Root parameters used by the generation-specific legacy descriptor binding.
    pub(crate) legacy_root: Option<crate::descriptor::legacy::LegacyRootParameterPlan>,
    /// Separate sampler remap/table root parameters, when this variant uses dynamic samplers.
    #[allow(dead_code)] // consumed by the paired-generation draw binder once pipeline ownership is integrated
    pub(crate) legacy_sampler_root: Option<crate::descriptor::legacy::LegacySamplerRootParameterPlan>,
    /// The immutable descriptor/remap generation paired with this PSO variant.
    pub(crate) legacy_generation: Option<Arc<crate::descriptor::host::LegacyShaderGeneration>>,
    /// Paired resource/sampler native generation retained by sampler-aware PSOs.
    #[allow(dead_code)]
    pub(crate) legacy_paired_generation: Option<Arc<crate::descriptor::host::LegacyPairedDescriptorGeneration>>,
    /// Coordinated mixed-operation descriptor/remap owner, when the PSO was
    /// constructed from its stage contracts. Retained for the PSO lifetime.
    #[allow(dead_code)]
    pub(crate) legacy_coordinated_generation: Option<Arc<crate::descriptor::host::LegacyCoordinatedPairedGeneration>>,
    /// Vertex, then pixel stage, or the compute stage.
    pub(crate) stages: Vec<Stage>,
    /// The vertex buffer slots it reads (bit per slot).
    pub(crate) slots: u32,
    pub(crate) inputs: Vec<Input>,
    /// Has the geometry stage that completes the console's rectangles
    /// (`victory_shader::emit::rect_list_gs`): its rectangle draws go out
    /// as the title gives them, three vertices a rectangle.
    pub(crate) rects: bool,
    /// Its shaders, for reports of slow submissions.
    pub(crate) name: String,
    /// Its depth, stencil, cull and blend state in short, for the frame
    /// listing (empty for compute).
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(crate) state: String,
}

/// Confirms that a stage-local second-pass translation was built from
/// the exact operation signatures and source trees recorded in the pipeline
/// generation. Pipeline-wide operation indices are rebased; restore them
/// before comparing against the shader's own lowering metadata.
fn legacy_stage_inventory_matches(
    pipeline_operations: &[victory_shader::emit::HostHeapOperation],
    pipeline_sources: &[victory_shader::emit::HostHeapOperationSource],
    range: &std::ops::Range<u32>,
    stage_operations: &[victory_shader::emit::HostHeapOperation],
    stage_sources: &[victory_shader::emit::HostHeapOperationSource],
) -> bool {
    let (Some(start), Some(end)) = (
        usize::try_from(range.start).ok(),
        usize::try_from(range.end).ok(),
    ) else {
        return false;
    };
    let Some(expected_operations) = pipeline_operations.get(start..end) else {
        return false;
    };
    if expected_operations != stage_operations {
        return false;
    }
    let mut expected_sources = Vec::new();
    for source in pipeline_sources.iter().filter(|source| range.contains(&source.operation_index)) {
        let Some(local_index) = source.operation_index.checked_sub(range.start) else {
            return false;
        };
        let mut local = source.clone();
        local.operation_index = local_index;
        expected_sources.push(local);
    }
    expected_sources == stage_sources
}

#[cfg(test)]
mod legacy_stage_inventory_tests {
    use super::legacy_stage_inventory_matches;
    use victory_shader::emit::{HostHeapOperation, HostHeapOperationSource};
    use victory_shader::resource::Source;

    fn operation() -> HostHeapOperation {
        HostHeapOperation { sampler: false, nonuniform: false, bounded: true, props: (11, 0) }
    }

    fn source(operation_index: u32) -> HostHeapOperationSource {
        HostHeapOperationSource {
            operation_index,
            operation: operation(),
            site: (2, 3),
            source: Source::Loaded { load: (2, 3), first: 1 },
        }
    }

    #[test]
    fn legacy_stage_inventory_requires_exact_signatures_and_provenance() {
        let operations = vec![operation(), operation()];
        let sources = vec![source(0), source(1)];
        let range = 1..2;
        assert!(legacy_stage_inventory_matches(&operations, &sources, &range, &[operation()], &[source(0)]));
        assert!(!legacy_stage_inventory_matches(&operations, &sources, &range, &[HostHeapOperation { props: (13, 0), ..operation() }], &[source(0)]));
        assert!(!legacy_stage_inventory_matches(&operations, &sources, &range, &[operation()], &[HostHeapOperationSource { source: Source::Loaded { load: (9, 9), first: 0 }, ..source(0) }]));
    }
}

/// Whether a legacy pipeline can use the requested shader stages.
/// Mesh shaders require a real mesh-to-compute/vertex fallback; merely
/// creating a mesh PSO on a mesh-capable adapter does not make this a legacy
/// renderer. Until that fallback exists, reject mesh stages on every adapter.
fn legacy_pipeline_stages_supported<'a>(stages: impl IntoIterator<Item = &'a str>) -> bool {
    !stages.into_iter().any(|stage| stage == "mesh")
}

/// Logs a pipeline that gets no host pipeline, once per reason.
fn refuse(reason: &'static str, shaders: &[Arc<Shader>]) -> Option<HostPipeline> {
    static SEEN: std::sync::Mutex<Vec<&str>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&reason) {
        seen.push(reason);
        tracing::warn!(?shaders, "no host pipeline: {reason} (logged once)");
    }
    None
}

impl HostPipeline {
    /// A host pipeline for vertex and pixel shaders with the graphics
    /// state `g`, or for one compute shader.
    pub(crate) fn new(shaders: &[Arc<Shader>], g: Option<&GraphicsState>) -> Option<HostPipeline> {
        Self::new_internal(shaders, g, None, None)
    }

    /// Builds a generation-specific legacy pipeline from second-pass shader
    /// translations. The caller must pass translations in the same stage
    /// order selected below and retain the resulting pipeline with its exact
    /// descriptor generation.
    pub(crate) fn new_legacy(
        shaders: &[Arc<Shader>],
        g: Option<&GraphicsState>,
        translations: &[Arc<Translated>],
        stage_bindings: &[Option<victory_shader::emit::LegacyShaderBindings>],
    ) -> Option<HostPipeline> {
        Self::new_internal(shaders, g, Some(translations), Some(stage_bindings))
    }

    /// Translates every selected stage against one immutable descriptor
    /// generation, creates the matching native PSO, and retains that
    /// generation with the pipeline variant.
    pub(crate) fn new_legacy_generation(
        shaders: &[Arc<Shader>],
        g: Option<&GraphicsState>,
        generation: Arc<crate::descriptor::host::LegacyShaderGeneration>,
        remap_register: u32,
        remap_space: u32,
    ) -> Option<HostPipeline> {
        let find = |stage| shaders.iter().find(|shader| shader.stage == stage);
        let compute = match shaders {
            [shader] if shader.stage == "compute" => Some(shader),
            _ => None,
        };
        let mesh = find("mesh");
        let ordered = if let Some(compute) = compute {
            vec![compute]
        } else {
            let first = match (mesh, find("vertex")) {
                (Some(mesh), _) => mesh,
                (None, Some(vertex)) => vertex,
                (None, None) => return refuse("no vertex or mesh shader", shaders),
            };
            let mut ordered = vec![first];
            ordered.extend(find("pixel"));
            ordered
        };
        if !legacy_pipeline_stages_supported(shaders.iter().map(|shader| shader.stage.as_str())) {
            return refuse("legacy mesh-shader fallback is not implemented; refusing mesh pipeline", shaders);
        }
        if ordered.len() != generation.pipeline_operations.stage_ranges.len() {
            return refuse("legacy generation stage inventory does not match pipeline stages", shaders);
        }
        let mut translations = Vec::with_capacity(ordered.len());
        let mut bindings = Vec::with_capacity(ordered.len());
        for (index, shader) in ordered.iter().enumerate() {
            let binding = generation.stage_bindings(index, remap_register, remap_space)?;
            let translated = shader.translated_legacy(&binding)?;
            let range = generation.pipeline_operations.stage_ranges.get(index)?;
            if !legacy_stage_inventory_matches(
                &generation.pipeline_operations.operations,
                &generation.pipeline_operations.sources,
                range,
                &translated.host.heap_operations,
                &translated.host.heap_operation_sources,
            ) {
                return refuse("legacy generation source provenance does not match the shader stage", shaders);
            }
            translations.push(Arc::new(translated));
            bindings.push(Some(binding));
        }
        let mut pipeline = Self::new_legacy(shaders, g, &translations, &bindings)?;
        pipeline.legacy_generation = Some(generation);
        Some(pipeline)
    }

    /// Builds a sampler-aware PSO from one paired native descriptor generation.
    /// The root allocation is supplied as one resource-plus-sampler plan and
    /// must exactly match the allocation produced while constructing the root
    /// signature. The aggregate is retained by the resulting pipeline.
    #[allow(dead_code)]
    pub(crate) fn new_legacy_paired_generation(
        shaders: &[Arc<Shader>],
        g: Option<&GraphicsState>,
        generation: Arc<crate::descriptor::host::LegacyPairedDescriptorGeneration>,
        roots: crate::descriptor::legacy::LegacyPairedRootParameterPlan,
        resource_remap_register: u32,
        resource_remap_space: u32,
        sampler_remap_register: u32,
        sampler_remap_space: u32,
        sampler_table_register: u32,
    ) -> Option<HostPipeline> {
        if !generation.is_well_formed() || !roots.is_well_formed() {
            return refuse("paired legacy descriptor generation or root plan is malformed", shaders);
        }
        let find = |stage| shaders.iter().find(|shader| shader.stage == stage);
        let compute = match shaders {
            [shader] if shader.stage == "compute" => Some(shader),
            _ => None,
        };
        let mesh = find("mesh");
        let ordered = if let Some(compute) = compute {
            vec![compute]
        } else {
            let first = match (mesh, find("vertex")) {
                (Some(mesh), _) => mesh,
                (None, Some(vertex)) => vertex,
                (None, None) => return refuse("no vertex or mesh shader", shaders),
            };
            let mut ordered = vec![first];
            ordered.extend(find("pixel"));
            ordered
        };
        if !legacy_pipeline_stages_supported(shaders.iter().map(|shader| shader.stage.as_str())) {
            return refuse("legacy mesh-shader fallback is not implemented; refusing mesh pipeline", shaders);
        }
        if ordered.len() != generation.resource.pipeline_operations.stage_ranges.len() {
            return refuse("paired legacy generation stage inventory does not match pipeline stages", shaders);
        }
        let mut translations = Vec::with_capacity(ordered.len());
        let mut bindings = Vec::with_capacity(ordered.len());
        for (index, shader) in ordered.iter().enumerate() {
            let binding = generation.stage_bindings(
                index,
                roots,
                resource_remap_register,
                resource_remap_space,
                sampler_remap_register,
                sampler_remap_space,
                sampler_table_register,
            )?;
            let translated = shader.translated_legacy(&binding)?;
            let range = generation.resource.pipeline_operations.stage_ranges.get(index)?;
            if !legacy_stage_inventory_matches(
                &generation.resource.pipeline_operations.operations,
                &generation.resource.pipeline_operations.sources,
                range,
                &translated.host.heap_operations,
                &translated.host.heap_operation_sources,
            ) {
                return refuse("paired legacy generation source provenance does not match the shader stage", shaders);
            }
            translations.push(Arc::new(translated));
            bindings.push(Some(binding));
        }
        let mut pipeline = Self::new_legacy(shaders, g, &translations, &bindings)?;
        if pipeline.legacy_root != Some(roots.resource)
            || pipeline.legacy_sampler_root != Some(roots.sampler)
        {
            return refuse("paired legacy root allocation differs from the compiled root signature", shaders);
        }
        pipeline.legacy_paired_generation = Some(generation);
        pipeline.legacy_coordinated_generation = None;
        Some(pipeline)
    }

    /// Builds a mixed resource/sampler PSO from one coordinated generation.
    /// Stage translations, provenance checks, root allocation, and retained
    /// ownership all refer to the same pipeline-wide operation inventory.
    #[allow(dead_code)]
    pub(crate) fn new_legacy_coordinated_generation(
        shaders: &[Arc<Shader>],
        g: Option<&GraphicsState>,
        generation: Arc<crate::descriptor::host::LegacyCoordinatedPairedGeneration>,
        roots: crate::descriptor::legacy::LegacyPairedRootParameterPlan,
        resource_remap_register: u32,
        resource_remap_space: u32,
        sampler_remap_register: u32,
        sampler_remap_space: u32,
        sampler_table_register: u32,
        sampler_table_space: u32,
    ) -> Option<HostPipeline> {
        if !roots.is_well_formed()
            || !generation.plan.is_well_formed(&generation.operations)
            || !generation.remaps.is_well_formed(&generation.plan, &generation.operations)
            || !generation.descriptors.is_well_formed()
        {
            return refuse("coordinated legacy generation or root plan is malformed", shaders);
        }
        let find = |stage| shaders.iter().find(|shader| shader.stage == stage);
        let compute = match shaders {
            [shader] if shader.stage == "compute" => Some(shader),
            _ => None,
        };
        let mesh = find("mesh");
        let ordered = if let Some(compute) = compute {
            vec![compute]
        } else {
            let first = match (mesh, find("vertex")) {
                (Some(mesh), _) => mesh,
                (None, Some(vertex)) => vertex,
                (None, None) => return refuse("no vertex or mesh shader", shaders),
            };
            let mut ordered = vec![first];
            ordered.extend(find("pixel"));
            ordered
        };
        if !legacy_pipeline_stages_supported(shaders.iter().map(|shader| shader.stage.as_str())) {
            return refuse("legacy mesh-shader fallback is not implemented; refusing mesh pipeline", shaders);
        }
        if ordered.len() != generation.operations.stage_ranges.len() {
            return refuse("coordinated legacy stage inventory does not match pipeline stages", shaders);
        }
        let mut translations = Vec::with_capacity(ordered.len());
        let mut bindings = Vec::with_capacity(ordered.len());
        for (index, shader) in ordered.iter().enumerate() {
            let binding = generation.stage_bindings(
                index,
                roots,
                resource_remap_register,
                resource_remap_space,
                sampler_remap_register,
                sampler_remap_space,
                sampler_table_register,
                sampler_table_space,
            )?;
            let translated = shader.translated_legacy(&binding)?;
            let range = generation.operations.stage_ranges.get(index)?;
            if !legacy_stage_inventory_matches(
                &generation.operations.operations,
                &generation.operations.sources,
                range,
                &translated.host.heap_operations,
                &translated.host.heap_operation_sources,
            ) {
                return refuse("coordinated legacy source provenance does not match the shader stage", shaders);
            }
            translations.push(Arc::new(translated));
            bindings.push(Some(binding));
        }
        let mut pipeline = Self::new_legacy(shaders, g, &translations, &bindings)?;
        if pipeline.legacy_root != Some(roots.resource)
            || pipeline.legacy_sampler_root != Some(roots.sampler)
        {
            return refuse("coordinated legacy root allocation differs from the compiled root signature", shaders);
        }
        pipeline.legacy_paired_generation = None;
        pipeline.legacy_coordinated_generation = Some(generation);
        Some(pipeline)
    }

    fn new_internal(
        shaders: &[Arc<Shader>],
        g: Option<&GraphicsState>,
        legacy_translations: Option<&[Arc<Translated>]>,
        legacy_bindings: Option<&[Option<victory_shader::emit::LegacyShaderBindings>]>,
    ) -> Option<HostPipeline> {
        // For the report when the host device is removed: what this thread
        // has in the library from here on.
        super::library::label(format!("{shaders:?}"));
        let find = |stage| shaders.iter().find(|s| s.stage == stage);
        let compute = match shaders {
            [cs] if cs.stage == "compute" => Some(cs),
            _ => None,
        };
        if compute.is_none()
            && shaders
                .iter()
                .any(|s| !matches!(s.stage, "vertex" | "pixel" | "mesh"))
        {
            return refuse(
                "only vertex, mesh, pixel and compute stages are translated",
                shaders,
            );
        }
        let mesh = find("mesh");
        let stages = if let Some(cs) = compute {
            vec![(cs, D3D12_SHADER_VISIBILITY_ALL)]
        } else {
            let first = match (mesh, find("vertex")) {
                (Some(ms), _) => (ms, D3D12_SHADER_VISIBILITY_MESH),
                (None, Some(vs)) => (vs, D3D12_SHADER_VISIBILITY_VERTEX),
                (None, None) => return refuse("no vertex or mesh shader", shaders),
            };
            let mut stages = vec![first];
            stages.extend(find("pixel").map(|ps| (ps, D3D12_SHADER_VISIBILITY_PIXEL)));
            stages
        };
        if mesh.is_some() && !host()?.mesh_shaders() {
            return refuse("the host GPU has no mesh shaders (or no shader model 6.6)", shaders);
        }
        if let Some(translations) = legacy_translations {
            if translations.len() != stages.len()
                || legacy_bindings.map_or(true, |bindings| bindings.len() != stages.len())
            {
                return refuse("legacy shader translation/binding count does not match pipeline stages", shaders);
            }
            for (translation, binding) in translations.iter().zip(legacy_bindings.unwrap()) {
                match binding {
                    Some(binding) if binding.is_well_formed(&translation.host.heap_operations) => {}
                    None if translation.host.heap_operations.is_empty() => {}
                    _ => return refuse("legacy stage binding does not match its translated shader", shaders),
                }
            }
        } else if legacy_bindings.is_some() {
            return refuse("legacy bindings require generation-specific translations", shaders);
        } else {
            let _shaders = crate::timeline::span("pipeline: get translated shaders");
            for (s, _) in &stages {
                s.translated()?;
            }
        }
        let host = host()?;

        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS19::default();
        // SAFETY: the feature query writes the structure of the given size.
        // Older runtimes may not recognize OPTIONS19; that means no support.
        let aniso_point_mip_supported = unsafe {
            host.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS19,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
        }
        .is_ok()
            && options.AnisoFilterWithPointMipSupported.as_bool();

        // The root signature the translated shaders' bindings define.
        let mut params: Vec<D3D12_ROOT_PARAMETER1> = Vec::new();
        // The ranges table parameters point at, alive until the root
        // signature is made.
        let mut ranges: Vec<Box<D3D12_DESCRIPTOR_RANGE1>> = Vec::new();
        let mut samplers = Vec::new();
        let mut bound = Vec::new();
        for (stage_index, &(shader, visibility)) in stages.iter().enumerate() {
            let translated = match legacy_translations {
                Some(translations) => translations.get(stage_index).map(Arc::as_ref)?,
                None => shader.translated()?,
            };
            let t = &translated.host;
            let mut stage = Stage {
                shader: shader.clone(),
                legacy_translation: legacy_translations.and_then(|translations| translations.get(stage_index).cloned()),
                user_data: None,
                root_cbvs: Vec::new(),
                root_srvs: Vec::new(),
                root_uavs: Vec::new(),
            };
            let dwords = t.user_data_dwords();
            if dwords > 0 {
                stage.user_data = Some((params.len() as u32, dwords));
                params.push(D3D12_ROOT_PARAMETER1 {
                    ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                    Anonymous: D3D12_ROOT_PARAMETER1_0 {
                        Constants: D3D12_ROOT_CONSTANTS {
                            ShaderRegister: 0,
                            RegisterSpace: USER_DATA_SPACE,
                            Num32BitValues: dwords,
                        },
                    },
                    ShaderVisibility: visibility,
                });
            }
            for (slots, kind, out) in [
                (
                    &t.root_cbvs,
                    D3D12_ROOT_PARAMETER_TYPE_CBV,
                    &mut stage.root_cbvs,
                ),
                (
                    &t.root_srvs,
                    D3D12_ROOT_PARAMETER_TYPE_SRV,
                    &mut stage.root_srvs,
                ),
                (
                    &t.root_uavs,
                    D3D12_ROOT_PARAMETER_TYPE_UAV,
                    &mut stage.root_uavs,
                ),
            ] {
                for &slot in slots {
                    let uav = kind == D3D12_ROOT_PARAMETER_TYPE_UAV;
                    // Ours, not the title's, stay root descriptors: the
                    // table of strides, the directory of title memory by
                    // address and its fault notes.
                    let ours = if uav {
                        slot == victory_shader::emit::SLOT_FAULTS
                    } else {
                        slot == victory_shader::emit::SLOT_STRIDES
                            || slot == victory_shader::emit::SLOT_MEMORY
                    };
                    if (uav || kind == D3D12_ROOT_PARAMETER_TYPE_SRV) && !ours && bounded_root_srvs() && legacy_bindings.is_none() {
                        // A one-view table: the view's size bounds the
                        // reads (and a root UAV's writes), which a root
                        // descriptor leaves unbounded.
                        // (Our own table of strides stays a descriptor.)
                        ranges.push(Box::new(D3D12_DESCRIPTOR_RANGE1 {
                            RangeType: if uav {
                                D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                            } else {
                                D3D12_DESCRIPTOR_RANGE_TYPE_SRV
                            },
                            NumDescriptors: 1,
                            BaseShaderRegister: u32::from(slot),
                            RegisterSpace: ROOT_CBV_SPACE,
                            Flags: D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE
                                | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE,
                            OffsetInDescriptorsFromTableStart: 0,
                        }));
                        let range: *const D3D12_DESCRIPTOR_RANGE1 = &**ranges.last()?;
                        out.push((slot, params.len() as u32));
                        params.push(D3D12_ROOT_PARAMETER1 {
                            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                                    NumDescriptorRanges: 1,
                                    pDescriptorRanges: range,
                                },
                            },
                            ShaderVisibility: visibility,
                        });
                        continue;
                    }
                    out.push((slot, params.len() as u32));
                    params.push(D3D12_ROOT_PARAMETER1 {
                        ParameterType: kind,
                        Anonymous: D3D12_ROOT_PARAMETER1_0 {
                            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                                ShaderRegister: u32::from(slot),
                                RegisterSpace: ROOT_CBV_SPACE,
                                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
                            },
                        },
                        ShaderVisibility: visibility,
                    });
                }
            }
            for (n, s) in t.static_samplers.iter().enumerate() {
                samplers.push(D3D12_STATIC_SAMPLER_DESC {
                    Filter: D3D12_FILTER(s.filter_for_host(aniso_point_mip_supported) as i32),
                    AddressU: D3D12_TEXTURE_ADDRESS_MODE(s.address[0] as i32),
                    AddressV: D3D12_TEXTURE_ADDRESS_MODE(s.address[1] as i32),
                    AddressW: D3D12_TEXTURE_ADDRESS_MODE(s.address[2] as i32),
                    MipLODBias: s.mip_lod_bias,
                    MaxAnisotropy: s.max_anisotropy,
                    ComparisonFunc: D3D12_COMPARISON_FUNC(s.comparison as i32),
                    BorderColor: D3D12_STATIC_BORDER_COLOR(s.border as i32),
                    MinLOD: s.min_lod,
                    MaxLOD: s.max_lod,
                    ShaderRegister: n as u32,
                    RegisterSpace: SAMPLER_SPACE,
                    ShaderVisibility: visibility,
                });
            }
            bound.push(stage);
        }
        let legacy_root = if let Some(bindings) = legacy_bindings {
            let root_bindings = bindings.iter().find_map(Option::as_ref)?;
            let cost = root_parameter_dword_cost(&params)?;
            let allocation = crate::descriptor::legacy::LegacyRootParameterPlan::checked(
                u32::try_from(params.len()).ok()?,
                cost,
            )?;
            append_legacy_root_parameters(
                &mut params,
                &mut ranges,
                root_bindings,
                allocation,
                D3D12_SHADER_VISIBILITY_ALL,
            )?;
            Some(allocation)
        } else {
            None
        };
        // Dynamic samplers use a second descriptor heap and therefore need
        // their own root SRV/table pair. Stage-local bindings share one
        // pipeline-wide sampler remap/table contract; reject any disagreement
        // before serializing a root signature that could address the wrong heap.
        let legacy_sampler_root = if let Some(bindings) = legacy_bindings {
            let stage_bindings: Vec<_> = bindings.iter().filter_map(Option::as_ref).collect();
            let sampler_contract = stage_bindings.iter()
                .find(|binding| !binding.sampler_operations.is_empty())
                .map(|binding| (binding.sampler_remap?, binding.sampler_table?));
            if let Some((sampler_remap, sampler_table)) = sampler_contract {
                if stage_bindings.iter().any(|binding| {
                    binding.sampler_remap.is_some_and(|value| value != sampler_remap)
                        || binding.sampler_table.is_some_and(|value| value != sampler_table)
                }) {
                    return refuse("legacy stages disagree on the shared sampler remap/table contract", shaders);
                }
                let root_bindings = stage_bindings.iter()
                    .find(|binding| !binding.sampler_operations.is_empty())?;
                let cost = root_parameter_dword_cost(&params)?;
                let allocation = crate::descriptor::legacy::LegacySamplerRootParameterPlan::checked(
                    u32::try_from(params.len()).ok()?,
                    cost,
                )?;
                append_legacy_sampler_root_parameters(
                    &mut params,
                    &mut ranges,
                    root_bindings,
                    allocation,
                    D3D12_SHADER_VISIBILITY_ALL,
                )?;
                Some(allocation)
            } else {
                None
            }
        } else {
            None
        };
        let (root, root_blob) = match root_signature(&host.device, &params, &samplers, compute.is_some(), legacy_bindings.is_none()) {
            Ok(root) => root,
            Err(e) => {
                tracing::warn!(error = %e, ?shaders, "host root signature refused");
                return None;
            }
        };
        let code = |i: usize| {
            let translated = match legacy_translations {
                Some(translations) => translations.get(i).map(Arc::as_ref),
                None => stages.get(i).and_then(|(shader, _)| shader.translated()),
            };
            translated.map_or(D3D12_SHADER_BYTECODE::default(), |t| D3D12_SHADER_BYTECODE {
                pShaderBytecode: t.host.dxil.as_ptr().cast(),
                BytecodeLength: t.host.dxil.len(),
            })
        };
        if compute.is_some() {
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                // SAFETY: a borrowed pointer the description never releases.
                pRootSignature: unsafe { std::mem::transmute_copy(&root) },
                CS: code(0),
                ..Default::default()
            };
            let name = super::library::name("compute", &root_blob, &[&code_bytes(&code(0))], "");
            let made = super::library::pipeline(
                &name,
                // SAFETY: the description points at live data.
                |library, name| unsafe { library.LoadComputePipeline(name, &desc) },
                // SAFETY: as above.
                || unsafe { host.device.CreateComputePipelineState(&desc) },
            );
            let pso = match made {
                Ok(pso) => pso,
                Err(e) => {
                    tracing::warn!(error = %e, ?shaders, "host pipeline refused");
                    host.log_messages();
                    return None;
                }
            };
            tracing::info!(?shaders, "host pipeline");
            crate::host::name(&pso, || format!("{shaders:?}"));
            return Some(HostPipeline {
                compute: true,
                mesh: false,
                pso,
                root,
                legacy_root,

                legacy_sampler_root,
                legacy_generation: None,
                legacy_paired_generation: None,
                legacy_coordinated_generation: None,
                stages: bound,
                name: format!("{shaders:?}"),
                slots: 0,
                inputs: Vec::new(),
                rects: false,
                state: String::new(),
            });
        }
        let Some(g) = g else {
            return refuse("graphics state not kept (plain description)", shaders);
        };
        let depth_bounds = if g.depth_bounds {
            if host.depth_bounds() {
                true
            } else {
                static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                if SEEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 4 {
                    tracing::warn!(
                        "a pipeline enables the depth bounds test, which the host GPU does not support: its draws pass at every depth"
                    );
                }
                false
            }
        } else {
            false
        };
        let state = g.describe();
        if mesh.is_some() {
            // "triangles": the stream names its topology since it did not
            // load from the library without one (see `mesh_pipeline`); a
            // new name keeps such entries, stored before, from being
            // looked up again.
            let name = super::library::name(
                "mesh triangles",
                &root_blob,
                &[&code_bytes(&code(0)), &code_bytes(&code(1))],
                &state,
            );
            let pso = match mesh_pipeline(&host.device, &root, code(0), code(1), g, depth_bounds, &name) {
                Ok(pso) => pso,
                Err(e) => {
                    tracing::warn!(error = %e, ?shaders, "host mesh pipeline refused");
                    host.log_messages();
                    return None;
                }
            };
            tracing::info!(?shaders, "host mesh pipeline");
            crate::host::name(&pso, || format!("{shaders:?}"));
            return Some(HostPipeline {
                compute: false,
                mesh: true,
                pso,
                root,
                legacy_root,

                legacy_sampler_root,
                legacy_generation: None,
                legacy_paired_generation: None,
                legacy_coordinated_generation: None,
                stages: bound,
                name: format!("{shaders:?}"),
                slots: 0,
                inputs: Vec::new(),
                rects: false,
                state: String::new(),
            });
        }

        // A pipeline the title makes for rectangles gets a geometry stage
        // that completes each one from the three vertices the vertex
        // shader made. Without it (refused here or by the host) the draws
        // fall back on what `draw` does for rectangles.
        let mut rect_gs = None;
        if g.topology.0 == RECTANGLES {
            let ps = match legacy_translations {
                Some(translations) => translations.get(1).map(|translated| &translated.host.dxil[..]),
                None => stages.get(1).and_then(|(shader, _)| shader.translated()).map(|t| &t.host.dxil[..]),
            };
            let vs = code(0);
            // The bytecode points into a translation that remains alive here.
            let vs_bytes = unsafe {
                std::slice::from_raw_parts(vs.pShaderBytecode.cast::<u8>(), vs.BytecodeLength)
            };
            match victory_shader::emit::rect_list_gs(vs_bytes, ps) {
                Ok(gs) => rect_gs = Some(gs),
                Err(e) => tracing::warn!(error = %e, ?shaders, "no rectangle geometry stage"),
            }
        }
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            // SAFETY: a borrowed pointer the description never releases.
            pRootSignature: unsafe { std::mem::transmute_copy(&root) },
            VS: code(0),
            PS: code(1),
            GS: rect_gs.as_ref().map_or(D3D12_SHADER_BYTECODE::default(), |gs| {
                D3D12_SHADER_BYTECODE {
                    pShaderBytecode: gs.as_ptr().cast(),
                    BytecodeLength: gs.len(),
                }
            }),
            BlendState: host_blend(&g.blend, &g.targets),
            SampleMask: g.sample_mask,
            RasterizerState: g.rasterizer,
            DepthStencilState: g.depth,
            InputLayout: D3D12_INPUT_LAYOUT_DESC {
                pInputElementDescs: g.inputs.as_ptr(),
                NumElements: g.inputs.len() as u32,
            },
            IBStripCutValue: g.strip_cut,
            // The console's rectangle and quad types draw as triangles on
            // the host (see `draw`).
            PrimitiveTopologyType: match g.topology.0 {
                RECTANGLES | QUADS => D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                _ => g.topology,
            },
            NumRenderTargets: g.targets.NumRenderTargets,
            RTVFormats: g.targets.RTFormats,
            DSVFormat: g.depth_format,
            SampleDesc: g.samples,
            ..Default::default()
        };
        // A pipeline with the geometry stage has a name of its own in the
        // library; the others keep theirs.
        let name = |gs: Option<&Vec<u8>>| match gs {
            Some(gs) => super::library::name(
                "graphics rectangles",
                &root_blob,
                &[&code_bytes(&code(0)), &code_bytes(&code(1)), &gs[..]],
                &state,
            ),
            None => super::library::name(
                "graphics",
                &root_blob,
                &[&code_bytes(&code(0)), &code_bytes(&code(1))],
                &state,
            ),
        };
        let make = |desc: &D3D12_GRAPHICS_PIPELINE_STATE_DESC, name: &str| {
            if depth_bounds {
                return graphics_depth_bounds_pipeline(&host.device, &root, desc, g.depth1(), name);
            }
            super::library::pipeline(
                name,
                // SAFETY: the description points at live data.
                |library, name| unsafe { library.LoadGraphicsPipeline(name, desc) },
                // SAFETY: as above.
                || unsafe { host.device.CreateGraphicsPipelineState(desc) },
            )
        };
        let mut made = make(&desc, &name(rect_gs.as_ref()));
        if made.is_err() && rect_gs.is_some() {
            // The host refused the geometry stage: once more without it.
            tracing::warn!(?shaders, "host pipeline refused with the rectangle geometry stage");
            host.log_messages();
            desc.GS = D3D12_SHADER_BYTECODE::default();
            rect_gs = None;
            made = make(&desc, &name(None));
        }
        let pso = match made {
            Ok(pso) => pso,
            Err(e) => {
                tracing::warn!(error = %e, ?shaders, "host pipeline refused");
                host.log_messages();
                return None;
            }
        };
        tracing::info!(?shaders, "host pipeline");
        crate::host::name(&pso, || format!("{shaders:?}"));
        tracing::debug!(
            ?shaders,
            depth = ?g.depth,
            depth_bounds,
            dsv = g.depth_format.0,
            targets = ?&g.targets.RTFormats[..g.targets.NumRenderTargets.min(8) as usize],
            blend = ?g.blend.RenderTarget[0],
            cull = g.rasterizer.CullMode.0,
            "host graphics state"
        );
        Some(HostPipeline {
            compute: false,
            mesh: false,
            pso,
            root,
            legacy_root,

            legacy_sampler_root,
            legacy_generation: None,
            legacy_paired_generation: None,
                legacy_coordinated_generation: None,
            stages: bound,
            name: format!("{shaders:?}"),
            slots: g.slots(),
            inputs: g.elements(),
            rects: rect_gs.is_some(),
            state: {
                let (d, r, b) = (&g.depth, &g.rasterizer, &g.blend.RenderTarget[0]);
                let face = |f: &D3D12_DEPTH_STENCILOP_DESC| {
                    format!(
                        "fail {} depth-fail {} pass {} func {}",
                        f.StencilFailOp.0, f.StencilDepthFailOp.0, f.StencilPassOp.0, f.StencilFunc.0
                    )
                };
                let bounds = if depth_bounds { " bounds true" } else { "" };
                format!(
                    "depth {} write {} func {}{bounds}; stencil {} read {:#x} write {:#x} front [{}] back [{}]; cull {} front-ccw {}; blend {} src {} dst {} op {} mask {:#x}",
                    d.DepthEnable.as_bool(),
                    d.DepthWriteMask.0,
                    d.DepthFunc.0,
                    d.StencilEnable.as_bool(),
                    d.StencilReadMask,
                    d.StencilWriteMask,
                    face(&d.FrontFace),
                    face(&d.BackFace),
                    r.CullMode.0,
                    r.FrontCounterClockwise.as_bool(),
                    b.BlendEnable.as_bool(),
                    b.SrcBlend.0,
                    b.DestBlend.0,
                    b.BlendOp.0,
                    b.RenderTargetWriteMask
                )
            },
        })
    }
}

/// A stream subobject: its type, then its description, pointer-aligned.
#[repr(C, align(8))]
struct Sub<T>(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE, T);

fn stream_pipeline<S>(
    device: &ID3D12Device,
    stream: &mut S,
    name: &str,
) -> windows::core::Result<ID3D12PipelineState> {
    use windows::core::Interface;
    let desc = D3D12_PIPELINE_STATE_STREAM_DESC {
        SizeInBytes: size_of::<S>(),
        pPipelineStateSubobjectStream: std::ptr::from_mut(stream).cast(),
    };
    let device = device.cast::<ID3D12Device2>()?;
    super::library::pipeline(
        name,
        // SAFETY: the stream holds whole subobjects pointing at live data.
        |library, name| unsafe { library.LoadPipeline(name, &desc) },
        // SAFETY: as above.
        || unsafe { device.CreatePipelineState(&desc) },
    )
}

/// A graphics pipeline enabling the depth bounds test: `D3D12_GRAPHICS_PIPELINE_STATE_DESC`
/// has no field for `DepthBoundsTestEnable`, so it is created and loaded as a
/// pipeline-state stream with `DEPTH_STENCIL1`.
fn graphics_depth_bounds_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    d: &D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    depth: D3D12_DEPTH_STENCIL_DESC1,
    name: &str,
) -> windows::core::Result<ID3D12PipelineState> {
    use windows::core::Interface;
    #[repr(C)]
    struct Stream {
        root: Sub<*mut std::ffi::c_void>,
        vs: Sub<D3D12_SHADER_BYTECODE>,
        ps: Sub<D3D12_SHADER_BYTECODE>,
        blend: Sub<D3D12_BLEND_DESC>,
        mask: Sub<u32>,
        raster: Sub<D3D12_RASTERIZER_DESC>,
        depth: Sub<D3D12_DEPTH_STENCIL_DESC1>,
        input: Sub<D3D12_INPUT_LAYOUT_DESC>,
        strip_cut: Sub<D3D12_INDEX_BUFFER_STRIP_CUT_VALUE>,
        topology: Sub<D3D12_PRIMITIVE_TOPOLOGY_TYPE>,
        targets: Sub<D3D12_RT_FORMAT_ARRAY>,
        dsv: Sub<DXGI_FORMAT>,
        samples: Sub<DXGI_SAMPLE_DESC>,
    }
    #[repr(C)]
    struct StreamGs {
        base: Stream,
        gs: Sub<D3D12_SHADER_BYTECODE>,
    }
    let targets = D3D12_RT_FORMAT_ARRAY {
        RTFormats: d.RTVFormats,
        NumRenderTargets: d.NumRenderTargets,
    };
    let base = Stream {
        root: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, root.as_raw()),
        vs: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_VS, d.VS),
        ps: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, d.PS),
        blend: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_BLEND, d.BlendState),
        mask: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_MASK, d.SampleMask),
        raster: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, d.RasterizerState),
        depth: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL1, depth),
        input: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_INPUT_LAYOUT, d.InputLayout),
        strip_cut: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_IB_STRIP_CUT_VALUE, d.IBStripCutValue),
        topology: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY, d.PrimitiveTopologyType),
        targets: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, targets),
        dsv: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT, d.DSVFormat),
        samples: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC, d.SampleDesc),
    };
    if d.GS.pShaderBytecode.is_null() {
        let mut stream = base;
        stream_pipeline(device, &mut stream, name)
    } else {
        let mut stream = StreamGs {
            base,
            gs: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_GS, d.GS),
        };
        stream_pipeline(device, &mut stream, name)
    }
}

/// A mesh pipeline from the title's graphics state: the pipeline-state
/// stream form (no input layout).
///
/// The stream names a triangle topology, which D3D12 does not need for a
/// mesh shader: without it the pipeline library refuses to load a stored
/// pipeline with the very stream it was made from (`E_INVALIDARG`; debug
/// layer message 972, "does not match the one used to create the PSO"), so
/// every mesh pipeline was compiled again, and its store then refused (970,
/// "already exists"). The translation makes triangle mesh shaders only
/// (`mesh_prologue` refuses others), and the debug layer wants the two to
/// agree (1323).
fn mesh_pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    ms: D3D12_SHADER_BYTECODE,
    ps: D3D12_SHADER_BYTECODE,
    g: &GraphicsState,
    depth_bounds: bool,
    name: &str,
) -> windows::core::Result<ID3D12PipelineState> {
    use windows::core::Interface;
    #[repr(C)]
    struct Stream<D> {
        root: Sub<*mut std::ffi::c_void>,
        ms: Sub<D3D12_SHADER_BYTECODE>,
        ps: Sub<D3D12_SHADER_BYTECODE>,
        blend: Sub<D3D12_BLEND_DESC>,
        mask: Sub<u32>,
        raster: Sub<D3D12_RASTERIZER_DESC>,
        depth: Sub<D>,
        targets: Sub<D3D12_RT_FORMAT_ARRAY>,
        dsv: Sub<DXGI_FORMAT>,
        samples: Sub<DXGI_SAMPLE_DESC>,
        topology: Sub<D3D12_PRIMITIVE_TOPOLOGY_TYPE>,
    }
    let build = |depth: Sub<_>| {
        let mut stream = Stream {
            root: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, root.as_raw()),
            ms: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, ms),
            ps: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, ps),
            blend: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_BLEND, host_blend(&g.blend, &g.targets)),
            mask: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_MASK, g.sample_mask),
            raster: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, g.rasterizer),
            depth,
            targets: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, g.targets),
            dsv: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT, g.depth_format),
            samples: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC, g.samples),
            topology: Sub(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY,
                D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            ),
        };
        stream_pipeline(device, &mut stream, name)
    };
    if depth_bounds {
        let mut stream = Stream {
            root: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE, root.as_raw()),
            ms: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS, ms),
            ps: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PS, ps),
            blend: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_BLEND, host_blend(&g.blend, &g.targets)),
            mask: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_MASK, g.sample_mask),
            raster: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER, g.rasterizer),
            depth: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL1, g.depth1()),
            targets: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS, g.targets),
            dsv: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT, g.depth_format),
            samples: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC, g.samples),
            topology: Sub(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY,
                D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            ),
        };
        stream_pipeline(device, &mut stream, name)
    } else {
        build(Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL, g.depth))
    }
}

/// The bytes of shader code (none for an absent stage).
fn code_bytes(code: &D3D12_SHADER_BYTECODE) -> Vec<u8> {
    if code.pShaderBytecode.is_null() {
        return Vec::new();
    }
    // SAFETY: a translation's own bytes, alive while its shader is.
    unsafe { std::slice::from_raw_parts(code.pShaderBytecode.cast::<u8>(), code.BytecodeLength) }.to_vec()
}

/// The heaps translated shaders index directly (shader model 6.6): every
/// host pipeline's root signature carries both flags.
pub(crate) const DIRECTLY_INDEXED: D3D12_ROOT_SIGNATURE_FLAGS = D3D12_ROOT_SIGNATURE_FLAGS(
    D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED.0
        | D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED.0,
);

/// The text of a D3D blob (the serializer's reason for a refusal).
pub(crate) fn blob_text(blob: &ID3DBlob) -> String {
    // SAFETY: the blob's own buffer, read before the blob is released.
    let text = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    String::from_utf8_lossy(text)
        .trim_end_matches(['\0', '\n'])
        .to_owned()
}

/// Why the D3D12 runtime in use refuses to serialize an empty root
/// signature with `flags`; `None` if it serializes it. It is the runtime
/// (`d3d12.dll`, or the Agility SDK's `D3D12Core.dll`), not the card or its
/// driver, that knows the flags: Windows 10's in-box runtime stops at shader
/// model 6.5 and refuses the directly indexed heap flags with "Unsupported
/// bit-flag set", so every host pipeline is refused there.
pub(crate) fn runtime_refuses(flags: D3D12_ROOT_SIGNATURE_FLAGS) -> Option<String> {
    let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
            Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                Flags: flags,
                ..Default::default()
            },
        },
    };
    let mut blob: Option<ID3DBlob> = None;
    let mut error: Option<ID3DBlob> = None;
    // SAFETY: an empty description; both blobs are owned here.
    let made = unsafe { D3D12SerializeVersionedRootSignature(&desc, &mut blob, Some(&mut error)) };
    match made {
        Ok(()) => None,
        Err(e) => Some(error.as_ref().map_or_else(|| e.to_string(), blob_text)),
    }
}

/// Checks whether a legacy descriptor-table range aliases an existing
/// root constant or root descriptor in the same register class and space.
fn legacy_range_overlaps_root_parameter(
    range: &D3D12_DESCRIPTOR_RANGE1,
    parameter: &D3D12_ROOT_PARAMETER1,
) -> bool {
    let (kind, space, base, count) = unsafe {
        if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS {
            let constants = parameter.Anonymous.Constants;
            (D3D12_DESCRIPTOR_RANGE_TYPE_CBV, constants.RegisterSpace, constants.ShaderRegister, 1)
        } else if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_CBV
            || parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_SRV
            || parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_UAV
        {
            let descriptor = parameter.Anonymous.Descriptor;
            let kind = if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_CBV {
                D3D12_DESCRIPTOR_RANGE_TYPE_CBV
            } else if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_SRV {
                D3D12_DESCRIPTOR_RANGE_TYPE_SRV
            } else {
                D3D12_DESCRIPTOR_RANGE_TYPE_UAV
            };
            (kind, descriptor.RegisterSpace, descriptor.ShaderRegister, 1)
        } else {
            return false;
        }
    };
    if range.RangeType != kind || range.RegisterSpace != space {
        return false;
    }
    let Some(range_end) = range.BaseShaderRegister.checked_add(range.NumDescriptors) else {
        return true;
    };
    let Some(binding_end) = base.checked_add(count) else {
        return true;
    };
    range.BaseShaderRegister < binding_end && base < range_end
}

/// Appends the remap root SRV and the three typed descriptor tables for a
/// legacy shader generation. `ranges` owns the boxed range descriptors for
as long as the root signature is serialized.
#[allow(dead_code)]
fn append_legacy_root_parameters(
    params: &mut Vec<D3D12_ROOT_PARAMETER1>,
    ranges: &mut Vec<Box<D3D12_DESCRIPTOR_RANGE1>>,
    bindings: &victory_shader::emit::LegacyShaderBindings,
    allocation: crate::descriptor::legacy::LegacyRootParameterPlan,
    visibility: D3D12_SHADER_VISIBILITY,
) -> Option<()> {
    if !allocation.is_well_formed()
        || u32::try_from(params.len()).ok()? != allocation.remap_root_srv
    {
        return None;
    }
    // The remap root SRV must not alias any existing root SRV.
    if params.iter().any(|parameter| {
        parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_SRV
            && unsafe {
                parameter.Anonymous.Descriptor.ShaderRegister == bindings.remap_register
                    && parameter.Anonymous.Descriptor.RegisterSpace == bindings.remap_space
            }
    }) {
        return None;
    }
    for (table, range_type, parameter_index) in [
        (bindings.tables[0], D3D12_DESCRIPTOR_RANGE_TYPE_CBV, allocation.cbv_table),
        (bindings.tables[1], D3D12_DESCRIPTOR_RANGE_TYPE_SRV, allocation.srv_table),
        (bindings.tables[2], D3D12_DESCRIPTOR_RANGE_TYPE_UAV, allocation.uav_table),
    ] {
        if table.count == 0 || table.register.checked_add(table.count - 1).is_none() {
            return None;
        }
        let range = D3D12_DESCRIPTOR_RANGE1 {
            RangeType: range_type,
            NumDescriptors: table.count,
            BaseShaderRegister: table.register,
            RegisterSpace: table.space,
            ..Default::default()
        };
        if params.iter().any(|parameter| legacy_range_overlaps_root_parameter(&range, parameter)) {
            return None;
        }
        if range_type == D3D12_DESCRIPTOR_RANGE_TYPE_SRV
            && bindings.remap_space == table.space
            && bindings.remap_register >= table.register
            && bindings.remap_register < table.register.saturating_add(table.count)
        {
            return None;
        }
    }
    params.push(D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: bindings.remap_register,
                RegisterSpace: bindings.remap_space,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
            },
        },
        ShaderVisibility: visibility,
    });
    for (table, range_type, parameter_index) in [
        (bindings.tables[0], D3D12_DESCRIPTOR_RANGE_TYPE_CBV, allocation.cbv_table),
        (bindings.tables[1], D3D12_DESCRIPTOR_RANGE_TYPE_SRV, allocation.srv_table),
        (bindings.tables[2], D3D12_DESCRIPTOR_RANGE_TYPE_UAV, allocation.uav_table),
    ] {
        if u32::try_from(params.len()).ok()? != parameter_index
            || table.count == 0
            || table.register.checked_add(table.count - 1).is_none()
        {
            return None;
        }
        ranges.push(Box::new(D3D12_DESCRIPTOR_RANGE1 {
            RangeType: range_type,
            NumDescriptors: table.count,
            BaseShaderRegister: table.register,
            RegisterSpace: table.space,
            Flags: D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE
                | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE,
            OffsetInDescriptorsFromTableStart: 0,
        }));
        let range: *const D3D12_DESCRIPTOR_RANGE1 = &**ranges.last()?;
        params.push(D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: range,
                },
            },
            ShaderVisibility: visibility,
        });
    }
    Some(())
}

/// Appends the separate sampler remap root SRV and sampler descriptor
/// table. The caller must reserve these after the resource root parameters and
/// include their DWORD cost in the final root-signature budget.
fn append_legacy_sampler_root_parameters(
    params: &mut Vec<D3D12_ROOT_PARAMETER1>,
    ranges: &mut Vec<Box<D3D12_DESCRIPTOR_RANGE1>>,
    bindings: &victory_shader::emit::LegacyShaderBindings,
    allocation: crate::descriptor::legacy::LegacySamplerRootParameterPlan,
    visibility: D3D12_SHADER_VISIBILITY,
) -> Option<()> {
    let (register, space) = bindings.sampler_remap?;
    let table = bindings.sampler_table?;
    if bindings.sampler_operations.is_empty()
        || !allocation.is_well_formed()
        || u32::try_from(params.len()).ok()? != allocation.remap_root_srv
        || table.count == 0
        || table.register.checked_add(table.count - 1).is_none()
        || space == bindings.remap_space
        || bindings.tables.iter().any(|resource| resource.space == space || resource.space == table.space)
        || table.space == bindings.remap_space
    {
        return None;
    }
    // A sampler root SRV and sampler range must not alias existing params or
    // the already-appended resource remap/table namespace.
    if params.iter().any(|parameter| {
        (parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_SRV
            && unsafe {
                parameter.Anonymous.Descriptor.ShaderRegister == register
                    && parameter.Anonymous.Descriptor.RegisterSpace == space
            })
            || legacy_range_overlaps_root_parameter(
                &D3D12_DESCRIPTOR_RANGE1 {
                    RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER,
                    NumDescriptors: table.count,
                    BaseShaderRegister: table.register,
                    RegisterSpace: table.space,
                    ..Default::default()
                },
                parameter,
            )
    }) {
        return None;
    }
    let sampler_range = D3D12_DESCRIPTOR_RANGE1 {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER,
        NumDescriptors: table.count,
        BaseShaderRegister: table.register,
        RegisterSpace: table.space,
        ..Default::default()
    };
    if params.iter().any(|parameter| legacy_range_overlaps_root_parameter(&sampler_range, parameter)) {
        return None;
    }
    params.push(D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: register,
                RegisterSpace: space,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
            },
        },
        ShaderVisibility: visibility,
    });
    if u32::try_from(params.len()).ok()? != allocation.sampler_table {
        return None;
    }
    ranges.push(Box::new(D3D12_DESCRIPTOR_RANGE1 {
        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER,
        NumDescriptors: table.count,
        BaseShaderRegister: table.register,
        RegisterSpace: table.space,
        Flags: D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE
            | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE,
        OffsetInDescriptorsFromTableStart: 0,
    }));
    let range: *const D3D12_DESCRIPTOR_RANGE1 = &**ranges.last()?;
    params.push(D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                NumDescriptorRanges: 1,
                pDescriptorRanges: range,
            },
        },
        ShaderVisibility: visibility,
    });
    Some(())
}

/// Computes the D3D12 root-signature DWORD cost for the parameters
/// already emitted by the original pipeline builder.
fn root_parameter_dword_cost(params: &[D3D12_ROOT_PARAMETER1]) -> Option<u32> {
    params.iter().try_fold(0u32, |cost, parameter| {
        let add = if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS {
            unsafe { parameter.Anonymous.Constants.Num32BitValues }
        } else if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE {
            1
        } else if parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_CBV
            || parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_SRV
            || parameter.ParameterType == D3D12_ROOT_PARAMETER_TYPE_UAV
        {
            2
        } else {
            return None;
        };
        cost.checked_add(add)
    })
}

fn root_signature(
    device: &ID3D12Device,
    params: &[D3D12_ROOT_PARAMETER1],
    samplers: &[D3D12_STATIC_SAMPLER_DESC],
    compute: bool,
    directly_indexed: bool,
) -> windows::core::Result<(ID3D12RootSignature, Vec<u8>)> {
    let input = if compute {
        D3D12_ROOT_SIGNATURE_FLAG_NONE
    } else {
        D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT
    };
    let desc = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: windows::Win32::Graphics::Direct3D12::D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
            Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                NumParameters: params.len() as u32,
                pParameters: params.as_ptr(),
                NumStaticSamplers: samplers.len() as u32,
                pStaticSamplers: samplers.as_ptr(),
                Flags: input | if directly_indexed { DIRECTLY_INDEXED } else { D3D12_ROOT_SIGNATURE_FLAG_NONE },
            },
        },
    };
    // SAFETY: the description points at live arrays; the blob is read in
    // full before it is released.
    unsafe {
        let mut blob: Option<ID3DBlob> = None;
        let mut error: Option<ID3DBlob> = None;
        if let Err(e) = D3D12SerializeVersionedRootSignature(&desc, &mut blob, Some(&mut error)) {
            if let Some(error) = error {
                tracing::warn!("root signature: {}", blob_text(&error));
            }
            return Err(e);
        }
        let blob = blob.ok_or_else(windows::core::Error::empty)?;
        let bytes =
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        Ok((device.CreateRootSignature(0, bytes)?, bytes.to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::Ordering;

    use super::*;

    #[test]
    fn legacy_pipeline_stage_gate_rejects_mesh_until_fallback_exists() {
        assert!(legacy_pipeline_stages_supported(["compute"]));
        assert!(legacy_pipeline_stages_supported(["vertex", "pixel"]));
        assert!(!legacy_pipeline_stages_supported(["mesh", "pixel"]));
    }

    #[test]
    fn legacy_table_ranges_reject_aliases_with_root_parameters() {
        let root_cbv = D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 0,
                    RegisterSpace: USER_DATA_SPACE,
                    Num32BitValues: 4,
                },
            },
            ..Default::default()
        };
        let root_srv = D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                    ShaderRegister: 3,
                    RegisterSpace: ROOT_CBV_SPACE,
                    Flags: D3D12_ROOT_DESCRIPTOR_FLAG_NONE,
                },
            },
            ..Default::default()
        };
        let range = |kind, space, base, count| D3D12_DESCRIPTOR_RANGE1 {
            RangeType: kind,
            RegisterSpace: space,
            BaseShaderRegister: base,
            NumDescriptors: count,
            ..Default::default()
        };
        assert!(legacy_range_overlaps_root_parameter(
            &range(D3D12_DESCRIPTOR_RANGE_TYPE_CBV, USER_DATA_SPACE, 0, 2),
            &root_cbv,
        ));
        assert!(legacy_range_overlaps_root_parameter(
            &range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, ROOT_CBV_SPACE, 2, 2),
            &root_srv,
        ));
        assert!(!legacy_range_overlaps_root_parameter(
            &range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, ROOT_CBV_SPACE, 2, 2),
            &root_srv,
        ));
        assert!(!legacy_range_overlaps_root_parameter(
            &range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, ROOT_CBV_SPACE + 1, 2, 2),
            &root_srv,
        ));
    }

    #[test]
    fn legacy_root_parameter_builder_appends_remap_srv_and_three_typed_tables() {
        use victory_shader::emit::{LegacyDescriptorTable, LegacyShaderBindings};
        use crate::descriptor::legacy::LegacyRootParameterPlan;

        let bindings = LegacyShaderBindings {
            source_count: 1,
            remap_register: 1,
            remap_space: 9,
            tables: [
                LegacyDescriptorTable { register: 0, count: 2, space: 5 },
                LegacyDescriptorTable { register: 0, count: 3, space: 6 },
                LegacyDescriptorTable { register: 0, count: 4, space: 7 },
            ],
            operations: Vec::new(),
            sampler_remap: None,
            sampler_table: None,
            sampler_operations: Vec::new(),
        };
        let allocation = LegacyRootParameterPlan::checked(0, 0).unwrap();
        let mut malformed = allocation;
        malformed.srv_table = malformed.cbv_table;
        assert!(append_legacy_root_parameters(
            &mut Vec::new(),
            &mut Vec::new(),
            &bindings,
            malformed,
            D3D12_SHADER_VISIBILITY_ALL,
        ).is_none());
        let mut malformed = allocation;
        malformed.parameter_count -= 1;
        assert!(append_legacy_root_parameters(
            &mut Vec::new(),
            &mut Vec::new(),
            &bindings,
            malformed,
            D3D12_SHADER_VISIBILITY_ALL,
        ).is_none());
        let mut params = Vec::new();
        let mut ranges = Vec::new();
        append_legacy_root_parameters(
            &mut params,
            &mut ranges,
            &bindings,
            allocation,
            D3D12_SHADER_VISIBILITY_ALL,
        ).unwrap();

        assert_eq!(params.len(), 4);
        assert_eq!(ranges.len(), 3);
        assert_eq!(params[0].ParameterType, D3D12_ROOT_PARAMETER_TYPE_SRV);
        assert_eq!(params[1].ParameterType, D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE);
        assert_eq!(params[2].ParameterType, D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE);
        assert_eq!(params[3].ParameterType, D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE);
        assert_eq!(ranges[0].RangeType, D3D12_DESCRIPTOR_RANGE_TYPE_CBV);
        assert_eq!(ranges[1].RangeType, D3D12_DESCRIPTOR_RANGE_TYPE_SRV);
        assert_eq!(ranges[2].RangeType, D3D12_DESCRIPTOR_RANGE_TYPE_UAV);
        assert_eq!(ranges[0].NumDescriptors, 2);
        assert_eq!(ranges[1].NumDescriptors, 3);
        assert_eq!(ranges[2].NumDescriptors, 4);
    }

    #[test]
    fn legacy_sampler_root_parameter_builder_appends_separate_remap_and_table() {
        use victory_shader::emit::{
            LegacyDescriptorTable, LegacySamplerDescriptorBinding, LegacyShaderBindings,
        };
        use crate::descriptor::legacy::{
            LegacyRootParameterPlan, LegacySamplerRootParameterPlan,
        };

        let mut bindings = LegacyShaderBindings {
            source_count: 1,
            remap_register: 1,
            remap_space: 9,
            tables: [
                LegacyDescriptorTable { register: 0, count: 2, space: 5 },
                LegacyDescriptorTable { register: 0, count: 3, space: 6 },
                LegacyDescriptorTable { register: 0, count: 4, space: 7 },
            ],
            operations: Vec::new(),
            sampler_remap: Some((2, 10)),
            sampler_table: Some(LegacyDescriptorTable { register: 0, count: 2, space: 11 }),
            sampler_operations: vec![LegacySamplerDescriptorBinding {
                operation_index: 0,
                word_offset: 0,
                table_register: 0,
                table_count: 2,
                table_space: 11,
            }],
        };
        let resource_root = LegacyRootParameterPlan::checked(0, 0).unwrap();
        let mut params = Vec::new();
        let mut ranges = Vec::new();
        append_legacy_root_parameters(
            &mut params,
            &mut ranges,
            &bindings,
            resource_root,
            D3D12_SHADER_VISIBILITY_ALL,
        ).unwrap();
        let sampler_root = LegacySamplerRootParameterPlan::checked(
            u32::try_from(params.len()).unwrap(),
            root_parameter_dword_cost(&params).unwrap(),
        ).unwrap();
        append_legacy_sampler_root_parameters(
            &mut params,
            &mut ranges,
            &bindings,
            sampler_root,
            D3D12_SHADER_VISIBILITY_ALL,
        ).unwrap();

        assert_eq!(params.len(), 6);
        assert_eq!(ranges.len(), 4);
        assert_eq!(params[4].ParameterType, D3D12_ROOT_PARAMETER_TYPE_SRV);
        assert_eq!(params[5].ParameterType, D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE);
        assert_eq!(ranges[3].RangeType, D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER);
        assert_eq!(ranges[3].NumDescriptors, 2);

        // The sampler table may not share a register namespace with resource tables.
        bindings.sampler_table = Some(LegacyDescriptorTable { register: 0, count: 2, space: 6 });
        assert!(append_legacy_sampler_root_parameters(
            &mut params.clone(),
            &mut ranges.clone(),
            &bindings,
            sampler_root,
            D3D12_SHADER_VISIBILITY_ALL,
        ).is_none());

        // A sampler remap root SRV may not alias the resource remap root SRV.
        bindings.sampler_table = Some(LegacyDescriptorTable { register: 0, count: 2, space: 11 });
        bindings.sampler_remap = Some((bindings.remap_register, bindings.remap_space));
        assert!(append_legacy_sampler_root_parameters(
            &mut params.clone(),
            &mut ranges.clone(),
            &bindings,
            sampler_root,
            D3D12_SHADER_VISIBILITY_ALL,
        ).is_none());
    }

    /// A triangle mesh shader of our own and a pixel shader for it.
    const MS: &str = "struct V { float4 p : SV_Position; };
        [outputtopology(\"triangle\")] [numthreads(1, 1, 1)]
        void main(out vertices V v[3], out indices uint3 t[1]) {
            SetMeshOutputCounts(3, 1);
            v[0].p = float4(0, 0, 0, 1);
            v[1].p = float4(1, 0, 0, 1);
            v[2].p = float4(0, 1, 0, 1);
            t[0] = uint3(0, 1, 2);
        }";
    const PS: &str = "float4 main() : SV_Target { return 1; }";

    /// The PC `dxc.exe` (`VICTORY_PC_DXC`, else the newest Windows SDK's).
    fn dxc() -> Option<PathBuf> {
        let dxc = match std::env::var_os("VICTORY_PC_DXC") {
            Some(p) => PathBuf::from(p),
            None => victory_shader::emit::validator::Validator::default_path()?
                .with_file_name("dxc.exe"),
        };
        dxc.exists().then_some(dxc)
    }

    fn compile(dxc: &Path, dir: &Path, src: &str, profile: &str) -> Vec<u8> {
        let (hlsl, out) = (
            dir.join(format!("{profile}.hlsl")),
            dir.join(format!("{profile}.dxil")),
        );
        std::fs::write(&hlsl, src).unwrap();
        let status = std::process::Command::new(dxc)
            .args(["-nologo", "-T", profile, "-E", "main", "-Fo"])
            .arg(&out)
            .arg(&hlsl)
            .status()
            .unwrap();
        assert!(status.success(), "dxc failed for {profile}");
        std::fs::read(out).unwrap()
    }

    fn code(bytes: &[u8]) -> D3D12_SHADER_BYTECODE {
        D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        }
    }

    /// A mesh pipeline made once is loaded from the library the next time,
    /// not compiled again (a stream without a topology never loads).
    #[test]
    fn a_mesh_pipeline_loads_from_the_library() {
        let Some(host) = host() else {
            return; // no host GPU here
        };
        if !host.mesh_shaders() {
            eprintln!("no host mesh shader support; skipped");
            return;
        }
        let Some(dxc) = dxc() else {
            eprintln!("no PC dxc.exe; skipped");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let ms = compile(&dxc, dir.path(), MS, "ms_6_5");
        let ps = compile(&dxc, dir.path(), PS, "ps_6_5");
        let (root, root_blob) = root_signature(&host.device, &[], &[], false, true).unwrap();
        let mut g = GraphicsState::default();
        // This pipeline has only a color target, with no depth buffer.
        g.depth.DepthEnable = false.into();
        g.targets.NumRenderTargets = 1;
        g.targets.RTFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
        let name = super::super::library::name("mesh test", &root_blob, &[&ms, &ps], &g.describe());
        mesh_pipeline(&host.device, &root, code(&ms), code(&ps), &g, false, &name).expect("made");
        let loaded = super::super::library::LOADED.load(Ordering::Relaxed);
        mesh_pipeline(&host.device, &root, code(&ms), code(&ps), &g, false, &name).expect("made again");
        assert!(
            super::super::library::LOADED.load(Ordering::Relaxed) > loaded,
            "the mesh pipeline was compiled again instead of loaded from the library"
        );
    }

    fn targets(formats: &[DXGI_FORMAT]) -> D3D12_RT_FORMAT_ARRAY {
        let mut t = D3D12_RT_FORMAT_ARRAY {
            NumRenderTargets: formats.len() as u32,
            ..Default::default()
        };
        t.RTFormats[..formats.len()].copy_from_slice(formats);
        t
    }

    fn blending(independent: bool) -> D3D12_BLEND_DESC {
        let mut b = GraphicsState::default().blend;
        b.IndependentBlendEnable = independent.into();
        for t in &mut b.RenderTarget {
            t.BlendEnable = true.into();
            t.SrcBlend = D3D12_BLEND_SRC_ALPHA;
            t.DestBlend = D3D12_BLEND_INV_SRC_ALPHA;
        }
        b
    }

    /// The runtime's refusal reads as #168's log does. A device that reports
    /// shader model 6.6 comes from a runtime that knows 6.6, so that runtime
    /// serializes the directly indexed heaps. The converse does not hold: the
    /// runtime knows the flags whatever the card supports.
    #[test]
    fn the_runtime_refuses_flags_it_does_not_know() {
        let unknown = D3D12_ROOT_SIGNATURE_FLAGS(0x80_0000);
        let why = runtime_refuses(unknown).expect("an unknown flag serialized");
        assert_eq!(
            why,
            "Unsupported bit-flag set (root signature flags 800000)."
        );
        assert_eq!(
            runtime_refuses(D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT),
            None
        );
        let Some(host) = crate::host::host() else {
            return;
        };
        let mut model = D3D12_FEATURE_DATA_SHADER_MODEL {
            HighestShaderModel: D3D_SHADER_MODEL_6_6,
        };
        // SAFETY: the query writes the structure of the given size.
        let sm66 = unsafe {
            host.device.CheckFeatureSupport(
                D3D12_FEATURE_SHADER_MODEL,
                (&raw mut model).cast(),
                size_of_val(&model) as u32,
            )
        }
        .is_ok()
            && model.HighestShaderModel.0 >= D3D_SHADER_MODEL_6_6.0;
        let flags = D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT | DIRECTLY_INDEXED;
        if sm66 {
            assert_eq!(runtime_refuses(flags), None);
        }
        if sm66 {
            assert!(root_signature(&host.device, &[], &[], false, true).is_ok());
            assert!(root_signature(&host.device, &[], &[], true, true).is_ok());
        }
    }

    #[test]
    fn integer_targets_do_not_blend() {
        let t = targets(&[
            DXGI_FORMAT_R8G8B8A8_UNORM,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            DXGI_FORMAT_R8_UINT,
        ]);
        for independent in [false, true] {
            let host = host_blend(&blending(independent), &t);
            assert!(host.IndependentBlendEnable.as_bool());
            assert!(host.RenderTarget[0].BlendEnable.as_bool());
            assert!(host.RenderTarget[1].BlendEnable.as_bool());
            assert!(!host.RenderTarget[2].BlendEnable.as_bool());
            // The rest of the target's state is the title's.
            assert_eq!(host.RenderTarget[2].SrcBlend, D3D12_BLEND_SRC_ALPHA);
            assert_eq!(host.RenderTarget[0].DestBlend, D3D12_BLEND_INV_SRC_ALPHA);
        }
    }

    #[test]
    fn blend_states_without_integer_blending_are_kept() {
        // No integer target.
        let b = blending(false);
        let t = targets(&[DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R11G11B10_FLOAT]);
        assert_eq!(host_blend(&b, &t), b);
        // An integer target that does not blend.
        let mut b = blending(true);
        b.RenderTarget[1].BlendEnable = false.into();
        let t = targets(&[DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32_UINT]);
        assert_eq!(host_blend(&b, &t), b);
        // Integer formats past the targets in use.
        let mut t = targets(&[DXGI_FORMAT_R8G8B8A8_UNORM]);
        t.RTFormats[1] = DXGI_FORMAT_R8_UINT;
        assert_eq!(host_blend(&blending(false), &t), blending(false));
    }

    const VS: &str = "float4 main(uint i : SV_VertexID) : SV_Position {
        float2 p = float2((i << 1) & 2, i & 2);
        return float4(p * 2.0 - 1.0, 0.75, 1.0);
    }";

    /// A graphics pipeline with `DepthBoundsTestEnable` loads back from the
    /// pipeline library and culls or passes fragments according to
    /// `OMSetDepthBounds` (including across a command-list cut).
    #[test]
    fn depth_bounds_pipeline_loads_and_filters_draws() {
        let Some(host) = host() else {
            return;
        };
        if !host.depth_bounds() {
            eprintln!("no host depth bounds support; skipped");
            return;
        }
        let Some(dxc) = dxc() else {
            eprintln!("no PC dxc.exe; skipped");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let vs = compile(&dxc, dir.path(), VS, "vs_6_5");
        let ps = compile(&dxc, dir.path(), PS, "ps_6_5");
        let (root, root_blob) = root_signature(&host.device, &[], &[], false, true).unwrap();

        let mut g = GraphicsState::default();
        // WARP can ignore depth bounds with DepthEnable off even when it
        // reports support. ALWAYS with writes off leaves bounds as the
        // only test that can reject the draw.
        #[repr(C, align(8))]
        struct Sub21(u32, D3D12_DEPTH_STENCIL_DESC1);
        let sub = Sub21(
            21,
            D3D12_DEPTH_STENCIL_DESC1 {
                DepthEnable: true.into(),
                DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ZERO,
                DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS,
                DepthBoundsTestEnable: true.into(),
                ..Default::default()
            },
        );
        // SAFETY: `sub` is a complete subobject 21.
        unsafe { g.read(21, (&raw const sub).cast()) };
        assert!(g.depth_bounds);
        assert!(g.describe().contains("depth-bounds"));
        g.rasterizer.CullMode = D3D12_CULL_MODE_NONE;
        g.targets.NumRenderTargets = 1;
        g.targets.RTFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
        g.depth_format = DXGI_FORMAT_D32_FLOAT;

        let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            // SAFETY: borrowed pointer, never released by the descriptor.
            pRootSignature: unsafe { std::mem::transmute_copy(&root) },
            VS: code(&vs),
            PS: code(&ps),
            BlendState: g.blend,
            SampleMask: g.sample_mask,
            RasterizerState: g.rasterizer,
            DepthStencilState: g.depth,
            IBStripCutValue: g.strip_cut,
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 1,
            RTVFormats: g.targets.RTFormats,
            DSVFormat: g.depth_format,
            SampleDesc: g.samples,
            ..Default::default()
        };
        let name = super::super::library::name(
            "graphics depth-bounds test",
            &root_blob,
            &[&vs, &ps],
            &g.describe(),
        );
        graphics_depth_bounds_pipeline(&host.device, &root, &desc, g.depth1(), &name)
            .expect("depth-bounds PSO made");
        let loaded = super::super::library::LOADED.load(Ordering::Relaxed);
        let pso = graphics_depth_bounds_pipeline(&host.device, &root, &desc, g.depth1(), &name)
            .expect("depth-bounds PSO made again");
        assert!(
            super::super::library::LOADED.load(Ordering::Relaxed) > loaded,
            "the depth-bounds pipeline was compiled again instead of loaded from the library"
        );

        // The depth bounds test reads the stored 0.5, distinct from the
        // incoming vertex depth of 0.75.
        let make_tex = |format, flags, state, clear: D3D12_CLEAR_VALUE| {
            let heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                ..Default::default()
            };
            let rd = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: 4,
                Height: 4,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Flags: flags,
                ..Default::default()
            };
            let mut out: Option<ID3D12Resource> = None;
            // SAFETY: valid heap and resource descriptions.
            unsafe {
                host.device
                    .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &rd, state, Some(&clear), &mut out)
                    .unwrap();
            }
            out.unwrap()
        };
        let color = make_tex(
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            D3D12_CLEAR_VALUE {
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                Anonymous: D3D12_CLEAR_VALUE_0 { Color: [0.0; 4] },
            },
        );
        let depth = make_tex(
            DXGI_FORMAT_D32_FLOAT,
            D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
            D3D12_RESOURCE_STATE_DEPTH_WRITE,
            D3D12_CLEAR_VALUE {
                Format: DXGI_FORMAT_D32_FLOAT,
                Anonymous: D3D12_CLEAR_VALUE_0 {
                    DepthStencil: D3D12_DEPTH_STENCIL_VALUE {
                        Depth: 0.5,
                        Stencil: 0,
                    },
                },
            },
        );
        let readback = {
            let heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_READBACK,
                ..Default::default()
            };
            let rd = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: 1024,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut out: Option<ID3D12Resource> = None;
            // SAFETY: valid readback buffer description.
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &heap,
                        D3D12_HEAP_FLAG_NONE,
                        &rd,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut out,
                    )
                    .unwrap();
            }
            out.unwrap()
        };

        // The directly indexed root signature requires both heaps.
        let heaps = [
            Some(host.fallback_view_heap().expect("CBV/SRV/UAV heap").clone()),
            Some(host.fallback_sampler_heap().expect("sampler heap").clone()),
        ];
        let run_draw = |min: f32, max: f32| -> u8 {
            let mut state = crate::draw::State::default();
            let first_list = host.new_list().unwrap();
            state.set_depth_bounds(&first_list, min, max);
            first_list.close();
            // Replay onto a second host list, exercising `State::replay`.
            let list = host.new_list().unwrap();
            state.replay(&list);
            let rtv = host.rtv(Some(&color), None);
            let dsv = host.dsv(&depth, None);
            let vp = D3D12_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: 4.0,
                Height: 4.0,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            let rect = windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: 4,
                bottom: 4,
            };
            // SAFETY: open command list, live resources and views.
            unsafe {
                list.list.ClearRenderTargetView(rtv, &[0.0; 4], None);
                list.list.ClearDepthStencilView(dsv, D3D12_CLEAR_FLAG_DEPTH, 0.5, 0, None);
                list.list.OMSetRenderTargets(1, Some(&rtv), false, Some(&dsv));
                list.list.RSSetViewports(&[vp]);
                list.list.RSSetScissorRects(&[rect]);
                list.list.SetDescriptorHeaps(&heaps);
                list.list.SetGraphicsRootSignature(&root);
                list.list.SetPipelineState(&pso);
                list.list
                    .IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                list.list.DrawInstanced(3, 1, 0, 0);
                list.list.ResourceBarrier(&[crate::host::transition(
                    &color,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                let dst = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&readback),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                                Width: 4,
                                Height: 4,
                                Depth: 1,
                                RowPitch: 256,
                            },
                        },
                    },
                };
                let src = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&color),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                list.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
                list.list.ResourceBarrier(&[crate::host::transition(
                    &color,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                )]);
            }
            list.close();
            host.execute(&[&list]);
            let mut ptr = std::ptr::null_mut();
            // SAFETY: `execute` waited for the GPU; readback holds 1024 bytes.
            unsafe {
                readback.Map(0, None, Some(&mut ptr)).unwrap();
                let pixel = *ptr.cast::<u8>();
                readback.Unmap(0, None);
                pixel
            }
        };

        assert_eq!(run_draw(0.6, 1.0), 0, "depth 0.5 outside [0.6, 1.0] must be rejected");
        assert_eq!(run_draw(0.0, 0.4), 0, "depth 0.5 outside [0.0, 0.4] must be rejected");
        assert_eq!(run_draw(0.4, 0.6), 255, "depth 0.5 inside [0.4, 0.6] must pass");
    }

    fn element(format: DXGI_FORMAT, offset: u32) -> D3D12_INPUT_ELEMENT_DESC {
        D3D12_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(c"TEXCOORD".as_ptr().cast()),
            SemanticIndex: 0,
            Format: format,
            InputSlot: 0,
            AlignedByteOffset: offset,
            InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        }
    }

    fn offsets(inputs: &[D3D12_INPUT_ELEMENT_DESC]) -> Vec<u32> {
        let state = GraphicsState {
            inputs: inputs.to_vec(),
            ..GraphicsState::default()
        };
        state.elements().iter().map(|e| e.offset).collect()
    }

    /// An appended element after one of 1 or 2 bytes started right after
    /// it; D3D12 aligns it to min(4, its size), so the rectangle expansion
    /// read its vertices from the wrong bytes.
    #[test]
    fn appended_elements_are_aligned() {
        const APPEND: u32 = D3D12_APPEND_ALIGNED_ELEMENT;
        // RG8 (2 bytes) then RG32 float: 4, not 2.
        let a = [
            element(DXGI_FORMAT_R8G8_UNORM, 0),
            element(DXGI_FORMAT_R32G32_FLOAT, APPEND),
        ];
        assert_eq!(offsets(&a), [0, 4]);
        // R8 then R16 float: 2, not 1; then R8 packs right after it.
        let b = [
            element(DXGI_FORMAT_R8_UNORM, 0),
            element(DXGI_FORMAT_R16_FLOAT, APPEND),
            element(DXGI_FORMAT_R8_UNORM, APPEND),
        ];
        assert_eq!(offsets(&b), [0, 2, 4]);
        // Already aligned layouts are unchanged.
        let c = [
            element(DXGI_FORMAT_R8G8B8A8_UNORM, 0),
            element(DXGI_FORMAT_R32G32_FLOAT, APPEND),
            element(DXGI_FORMAT_R32G32B32_FLOAT, APPEND),
        ];
        assert_eq!(offsets(&c), [0, 4, 12]);
    }

    /// An explicit offset near 4 GiB overflowed the next appended offset
    /// (a panic in debug builds).
    #[test]
    fn a_huge_explicit_offset_does_not_overflow() {
        let inputs = [
            element(DXGI_FORMAT_R32G32B32A32_FLOAT, u32::MAX - 8),
            element(DXGI_FORMAT_R32_FLOAT, D3D12_APPEND_ALIGNED_ELEMENT),
        ];
        let _ = offsets(&inputs);
    }
}
