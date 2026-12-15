//! CPU-side descriptor-class planning for the legacy D3D12 binding path.
//!
//! D3D12 descriptor tables have typed ranges. The current renderer mirrors the
//! title's mixed CBV/SRV/UAV heap order, which is directly indexable only with
//! the SM 6.6 heap model. This module describes compact typed-range indices
//! and the source-slot remap data that a legacy shader can consume.
//!
//! The map is an immutable CPU snapshot. It does not by itself create D3D12
//! heaps, upload a GPU buffer, or make a snapshot safe to use after its source
//! heap changes. Those resources must be packaged in a submission-retained
//! generation before the legacy path can be enabled.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DescriptorKind {
    Cbv,
    Srv,
    Uav,
    Sampler,
}

impl DescriptorKind {
    const fn index(self) -> usize {
        match self {
            Self::Cbv => 0,
            Self::Srv => 1,
            Self::Uav => 2,
            Self::Sampler => 3,
        }
    }

    /// Maps the resource-class encoding retained from DXIL createHandle props
    /// to the corresponding title descriptor class. This deliberately maps
    /// only the three encodings already supported by the legacy root-table
    /// emitter; unknown encodings (including sampler operations) fail closed.
    pub(crate) const fn from_dxil_resource_props(props: u32) -> Option<Self> {
        match props {
            13 => Some(Self::Cbv),
            11 => Some(Self::Srv),
            0x100B => Some(Self::Uav),
            _ => None,
        }
    }
}

/// Classifies the title's logical view record for a typed legacy range.
pub(crate) fn kind_of_view(view: &super::View) -> DescriptorKind {
    match view {
        super::View::Constant(..) => DescriptorKind::Cbv,
        super::View::Shader(..) => DescriptorKind::Srv,
        super::View::Unordered(..) => DescriptorKind::Uav,
        super::View::Sampler(_) | super::View::ConsoleSampler(_) => DescriptorKind::Sampler,
        super::View::Placed(unordered, ..) => {
            if *unordered {
                DescriptorKind::Uav
            } else {
                DescriptorKind::Srv
            }
        }
    }
}

/// The view shape needed to initialize a compatible typed null descriptor.
/// Preserve the complete ten-dword D3D12 SRV/UAV description, not just its
/// format and dimension: array sizes, mip ranges, plane slices, sample counts,
/// and flags are part of a valid null view too. Absent descriptions remain
/// explicitly unknown rather than guessing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct LegacyDescriptorShape {
    pub(crate) format: Option<u32>,
    pub(crate) dimension: Option<u32>,
    pub(crate) buffer: bool,
    pub(crate) descriptor_words: Option<[u32; 10]>,
}

impl LegacyDescriptorShape {
    /// Canonical shape of the host's raw buffer-twin SRV.
    pub(crate) const fn raw_buffer() -> Self {
        Self {
            format: Some(39), // DXGI_FORMAT_R32_TYPELESS
            dimension: Some(1), // D3D12_SRV_DIMENSION_BUFFER
            buffer: true,
            // D3D12 SRV descriptors have a three-dword prefix. The buffer
            // union then stores FirstElement (2 dwords), NumElements,
            // StructureByteStride, Flags, and padding. Match null_buffer_view.
            descriptor_words: Some([39, 1, 5768, 0, 0, 1, 0, 1, 0, 0]),
        }
    }

    pub(crate) fn from_view(view: &super::View) -> Self {
        match view {
            super::View::Constant(..) => Self {
                buffer: true,
                ..Self::default()
            },
            super::View::Shader(_, desc) | super::View::Unordered(_, _, desc) => {
                Self::from_words(desc.as_ref(), false)
            }
            super::View::Placed(_, resource, desc) => {
                let buffer = resource[0] == 1;
                let words: Option<&[u32; 10]> = desc[..10].try_into().ok();
                Self::from_words(words, buffer)
            }
            super::View::Sampler(_) | super::View::ConsoleSampler(_) => Self::default(),
        }
    }

    /// Whether this shape can be represented by a D3D12 descriptor of
    /// the requested kind. Validate dimensions before a heap builder turns
    /// metadata into a descriptor-creation call.
    fn is_valid_for(self, kind: DescriptorKind) -> bool {
        match kind {
            DescriptorKind::Cbv => self.buffer,
            DescriptorKind::Srv => {
                let Some(dimension) = self.dimension else { return false };
                self.format.is_some()
                    && self.descriptor_words.is_some()
                    && (1..=11).contains(&dimension)
                    && self.buffer == (dimension == 1)
            }
            DescriptorKind::Uav => {
                let Some(dimension) = self.dimension else { return false };
                self.format.is_some()
                    && self.descriptor_words.is_some()
                    && matches!(dimension, 1..=5 | 8)
                    && self.buffer == (dimension == 1)
            }
            DescriptorKind::Sampler => false,
        }
    }

    fn from_words(words: Option<&[u32; 10]>, buffer: bool) -> Self {
        let Some(words) = words else {
            return Self { buffer, ..Self::default() };
        };
        Self {
            format: Some(words[0]),
            dimension: Some(words[1]),
            buffer: buffer || words[1] == 1,
            descriptor_words: Some(*words),
        }
    }
}

/// The destination slot in a typed legacy descriptor range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyDescriptorAddress {
    pub(crate) kind: DescriptorKind,
    pub(crate) index: u32,
}

/// Five dwords per title slot in the mapping upload:
/// CBV, ordinary SRV, UAV, sampler, and raw-buffer-twin SRV.
/// Zero is the typed-null descriptor in every range.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct LegacySlotRemap {
    pub(crate) cbv: u32,
    pub(crate) srv: u32,
    pub(crate) uav: u32,
    pub(crate) sampler: u32,
    pub(crate) raw_srv: u32,
}

impl LegacySlotRemap {
    pub(crate) const WORDS_PER_SLOT: usize = 5;

    /// Dword lane in the stable five-word remap record for a descriptor class.
    /// Raw buffer views use the separate raw-SRV lane.
    pub(crate) const fn lane(kind: DescriptorKind, raw_twin: bool) -> usize {
        if raw_twin {
            4
        } else {
            kind.index()
        }
    }

    /// Checked dword offset in the upload for one source slot and descriptor
    /// class. The result is None when the source slot or arithmetic is invalid.
    pub(crate) fn word_index(source_slot: u32, kind: DescriptorKind, raw_twin: bool) -> Option<usize> {
        let base = usize::try_from(source_slot).ok()?.checked_mul(Self::WORDS_PER_SLOT)?;
        base.checked_add(Self::lane(kind, raw_twin))
    }
}

/// One descriptor copy needed to populate an immutable typed legacy heap.
/// Raw twins are copied from the source heap's separate twin region.
/// One fully checked resource-heap generation plan. Each entry binds the
/// original source descriptor, compact typed-range destination and exact
/// shape needed by the eventual typed-null/copy builder. This remains CPU
/// planning data; it owns no D3D12 objects and is not safe to submit directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyResourceGenerationEntry {
    pub(crate) copy: LegacyDescriptorCopy,
    pub(crate) source_heap_index: u32,
    pub(crate) destination_heap_index: u32,
    pub(crate) shape: LegacyDescriptorShape,
}

/// One shape-specific null descriptor appended to a typed resource range.
/// Index zero remains reserved for the range's legacy fallback; these entries
/// let later shader lowering select a null whose view dimension/format matches
/// the operation rather than treating one generic SRV/UAV null as universal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyTypedNullEntry {
    pub(crate) kind: DescriptorKind,
    pub(crate) index: u32,
    pub(crate) shape: LegacyDescriptorShape,
}

/// Deterministic, deduplicated catalogue of null descriptors required by the
/// shapes present in one coherent source snapshot. This is planning only:
/// shader operations must still identify their expected shape, and a GPU heap
/// builder must create each entry before this catalogue can be consumed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyTypedNullPlan {
    pub(crate) entries: Vec<LegacyTypedNullEntry>,
    range_counts: [u32; 4],
}

/// Immutable, internally consistent plan for one combined resource heap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyResourceGenerationPlan {
    pub(crate) layout: LegacyResourceHeapLayout,
    pub(crate) entries: Vec<LegacyResourceGenerationEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyDescriptorCopy {
    pub(crate) source_slot: u32,
    pub(crate) destination_index: u32,
    pub(crate) kind: DescriptorKind,
    pub(crate) raw_twin: bool,
}

impl LegacyDescriptorCopy {
    /// Resolves the source descriptor index in the existing mixed host heap.
    /// Raw twins live at `raw_base + source_slot`; `None` means this heap has
    /// no raw-twin region. Checked addition keeps malformed/oversized heap
    /// metadata from wrapping into an unrelated descriptor slot.
    pub(crate) fn source_heap_index(&self, raw_base: Option<u32>) -> Option<u32> {
        if self.raw_twin {
            raw_base?.checked_add(self.source_slot)
        } else {
            Some(self.source_slot)
        }
    }

    /// Resolves and bounds-checks the source index against the CPU-readable
    /// source heap. This rejects both arithmetic overflow and a raw-twin
    /// address outside the heap before a descriptor-copy API is called.
    pub(crate) fn source_heap_index_in(
        &self,
        raw_base: Option<u32>,
        source_heap_count: u32,
    ) -> Option<u32> {
        let index = self.source_heap_index(raw_base)?;
        (index < source_heap_count).then_some(index)
    }
}

/// Immutable CPU snapshot of source slots and their compact typed-range
/// addresses. Raw twins are separate SRV entries: a CBV or structured/typed
/// buffer's raw twin must not be confused with the title's original view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyDescriptorMap {
    slots: Vec<Option<LegacyDescriptorAddress>>,
    raw_twins: Vec<Option<u32>>,
    counts: [u32; 4],
    sources: [Vec<Option<u32>>; 4],
}

impl LegacyDescriptorMap {
    /// Builds a compact map in source-slot order. None denotes an unwritten
    /// or unknown source slot. Use `new_with_raw_twins` when the host mirror
    /// has tracked which title slots have a raw twin.
    pub(crate) fn new(source: &[Option<DescriptorKind>]) -> Self {
        Self::new_with_raw_twins(source, &[])
    }

    /// Builds a compact map and adds raw-twin descriptors to the SRV range.
    /// `raw_twins[i]` is true only when the host mirror has actually made a
    /// raw twin for source slot i. Sampler slots never get raw twins.
    pub(crate) fn new_with_raw_twins(
        source: &[Option<DescriptorKind>],
        raw_twins: &[bool],
    ) -> Self {
        let mut counts = [1; 4];
        let mut sources: [Vec<Option<u32>>; 4] = std::array::from_fn(|_| vec![None]);
        let mut raw_map = vec![None; source.len()];
        let slots = source
            .iter()
            .enumerate()
            .map(|(source_slot, kind)| {
                kind.map(|kind| {
                    let count = &mut counts[kind.index()];
                    let address = LegacyDescriptorAddress {
                        kind,
                        index: *count,
                    };
                    sources[kind.index()].push(Some(
                        u32::try_from(source_slot).expect("descriptor map exceeds u32 slots"),
                    ));
                    *count = count.saturating_add(1);
                    address
                })
            })
            .collect::<Vec<_>>();

        for (source_slot, kind) in source.iter().enumerate() {
            if raw_twins.get(source_slot).copied().unwrap_or(false)
                && kind.is_some_and(|kind| kind != DescriptorKind::Sampler)
            {
                let index = counts[DescriptorKind::Srv.index()];
                raw_map[source_slot] = Some(index);
                sources[DescriptorKind::Srv.index()].push(Some(
                    u32::try_from(source_slot).expect("descriptor map exceeds u32 slots"),
                ));
                counts[DescriptorKind::Srv.index()] = index.saturating_add(1);
            }
        }

        Self {
            slots,
            raw_twins: raw_map,
            counts,
            sources,
        }
    }

    /// Resolves complete shape contracts only when the live snapshot is
    /// homogeneous for each requested descriptor class. Missing shape metadata
    /// on any descriptor of that class, mixed shapes, absent raw twins, or an
    /// invalid shape rejects the operation rather than guessing from DXIL props.
    pub(crate) fn checked_uniform_operation_contracts(
        &self,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
        operations: &[victory_shader::emit::HostHeapOperation],
        hints: &[LegacyOperationContractHint],
    ) -> Option<Vec<(LegacyHeapOperationSignature, LegacyOperationRemapRequest)>> {
        if shapes.len() != self.slots.len() || raw_shapes.len() != self.slots.len()
            || operations.is_empty() || hints.is_empty()
        {
            return None;
        }
        let mut expected = Vec::new();
        for operation in operations {
            let signature = LegacyHeapOperationSignature {
                sampler: operation.sampler,
                nonuniform: operation.nonuniform,
                bounded: operation.bounded,
                props: operation.props,
            };
            if !operation.sampler && !expected.contains(&signature) {
                expected.push(signature);
            }
        }
        if expected.len() != hints.len()
            || hints.iter().any(|hint| hint.signature.sampler
                || !expected.contains(&hint.signature))
        {
            return None;
        }
        let mut contracts = Vec::with_capacity(hints.len());
        for hint in hints {
            if contracts.iter().any(|(signature, _)| *signature == hint.signature) {
                return None;
            }
            // The semantic hint may select a descriptor shape and raw twin,
            // but it cannot override the resource class encoded by the shader.
            // Reject contradictory caller metadata before inspecting the heap.
            if DescriptorKind::from_dxil_resource_props(hint.signature.props.0)? != hint.kind {
                return None;
            }
            let shape = if hint.raw_twin {
                if hint.kind != DescriptorKind::Srv
                    || hint.access != victory_shader::emit::HeapOperationAccess::Buffer
                {
                    return None;
                }
                let mut found = None;
                for (slot, destination) in self.raw_twins.iter().enumerate() {
                    if destination.is_some() {
                        let shape = raw_shapes.get(slot).copied().flatten()?;
                        if shape != LegacyDescriptorShape::raw_buffer() { return None; }
                        found = Some(shape);
                    }
                }
                found?
            } else {
                let mut found = None;
                for (slot, address) in self.slots.iter().enumerate() {
                    if address.is_some_and(|address| address.kind == hint.kind) {
                        // Unknown shape metadata cannot safely be excluded from
                        // either family. Once known, the consuming instruction
                        // narrows buffers versus image resources; exact shape
                        // homogeneity is still required within that family.
                        let shape = shapes.get(slot).copied().flatten()?;
                        let family_matches = match hint.access {
                            victory_shader::emit::HeapOperationAccess::Buffer => shape.buffer,
                            victory_shader::emit::HeapOperationAccess::Image => !shape.buffer,
                        };
                        if !family_matches { continue; }
                        if !shape.is_valid_for(hint.kind) { return None; }
                        if found.is_some_and(|prior| prior != shape) { return None; }
                        found = Some(shape);
                    }
                }
                found?
            };
            contracts.push((hint.signature, LegacyOperationRemapRequest {
                kind: hint.kind,
                shape,
                raw_twin: hint.raw_twin,
            }));
        }
        Some(contracts)
    }

    /// Resolves a source slot only when its descriptor class matches the
    /// shader operation. Invalid, missing or mismatched slots use typed null 0.
    pub(crate) fn resolve(&self, source_slot: u32, expected: DescriptorKind) -> u32 {
        self.slots
            .get(source_slot as usize)
            .and_then(|address| *address)
            .filter(|address| address.kind == expected)
            .map_or(0, |address| address.index)
    }

    /// Resolves the separate raw SRV twin of a source slot, or raw null 0.
    pub(crate) fn resolve_raw_twin(&self, source_slot: u32) -> u32 {
        self.raw_twins
            .get(source_slot as usize)
            .copied()
            .flatten()
            .unwrap_or(0)
    }

    /// Checked dword offset in the stable upload layout for a source slot.
    /// Raw views select the fifth word; all other classes select their class lane.
    pub(crate) fn mapping_word_index(
        &self,
        source_slot: u32,
        kind: DescriptorKind,
        raw_twin: bool,
    ) -> Option<usize> {
        if source_slot as usize >= self.slots.len() {
            return None;
        }
        LegacySlotRemap::word_index(source_slot, kind, raw_twin)
    }

    /// Materializes the stable upload layout: five dwords per source slot.
    /// This is CPU data only; a future generation owns the GPU upload buffer.
    pub(crate) fn mapping_words(&self) -> Vec<u32> {
        let capacity = self.slots.len().checked_mul(LegacySlotRemap::WORDS_PER_SLOT)
            .expect("descriptor remap upload size overflow");
        let mut words = Vec::with_capacity(capacity);
        for (slot, raw_srv) in self.slots.iter().zip(&self.raw_twins) {
            let mut remap = LegacySlotRemap {
                raw_srv: raw_srv.unwrap_or(0),
                ..Default::default()
            };
            if let Some(address) = slot {
                match address.kind {
                    DescriptorKind::Cbv => remap.cbv = address.index,
                    DescriptorKind::Srv => remap.srv = address.index,
                    DescriptorKind::Uav => remap.uav = address.index,
                    DescriptorKind::Sampler => remap.sampler = address.index,
                }
            }
            words.extend([remap.cbv, remap.srv, remap.uav, remap.sampler, remap.raw_srv]);
        }
        words
    }

    /// Materializes a dense one-dword-per-source-slot sampler remap.
    ///
    /// Unlike mapping_words(), which is an interleaved five-dword record,
    /// this layout is directly addressable by the legacy shader emitter's
    /// checked word_offset + source_slot calculation. It belongs beside the
    /// separate shader-visible sampler heap and must not be used as a
    /// CBV/SRV/UAV resource remap.
    pub(crate) fn sampler_operation_words(&self) -> Vec<u32> {
        self.slots
            .iter()
            .map(|slot| {
                (*slot).filter(|address| address.kind == DescriptorKind::Sampler)
                    .map_or(0, |address| address.index)
            })
            .collect()
    }

/// Pipeline-wide sampler remap plan. Unlike resource operations, all dynamic
/// sampler operations address one separate sampler heap and share its dense
/// source-slot remap. The operation-indexed offsets are kept separate from the
/// resource remap plan so sampler IDs can never be interpreted as CBV/SRV/UAV
/// offsets by accident. This is CPU planning only; it does not bind a sampler
/// root table or retain a sampler heap for submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacySamplerOperationPlan {
    pub(crate) words: Vec<u32>,
    pub(crate) operation_word_offsets: Vec<Option<u32>>,
    pub(crate) source_count: u32,
}

impl LegacySamplerOperationPlan {
    pub(crate) fn build(
        map: &LegacyDescriptorMap,
        operations: &[victory_shader::emit::HostHeapOperation],
    ) -> Option<Self> {
        if operations.is_empty()
            || !operations.iter().any(|operation| operation.sampler)
            // A sampler remap is indexed in the sampler heap's own source
            // domain. Accepting a resource descriptor map here would turn
            // non-sampler source slots into silent null sampler entries and
            // conceal a mismatched heap snapshot at the planning boundary.
            || map.slots.iter().flatten().any(|address| address.kind != DescriptorKind::Sampler)
        {
            return None;
        }
        let source_count = u32::try_from(map.source_count()).ok()?;
        let words = map.sampler_operation_words();
        let sampler_descriptor_count = map.range_counts()[3];
        if words.len() != usize::try_from(source_count).ok()?
            || sampler_descriptor_count == 0
            // Every dense remap target must address the sampler heap that
            // will actually be materialized. A stale/corrupt class-local
            // index must fail planning rather than reach shader descriptor
            // indexing beyond the native heap's descriptor count.
            || words.iter().any(|index| *index >= sampler_descriptor_count)
        {
            return None;
        }
        let mut operation_word_offsets = Vec::with_capacity(operations.len());
        for operation in operations {
            // Every sampler operation uses the same dense source-slot map.
            // Resource operations remain explicitly unbound in this plan.
            operation_word_offsets.push(operation.sampler.then_some(0));
        }
        let plan = Self { words, operation_word_offsets, source_count };
        plan.is_well_formed(operations).then_some(plan)
    }

    pub(crate) fn is_well_formed(
        &self,
        operations: &[victory_shader::emit::HostHeapOperation],
    ) -> bool {
        if self.source_count == 0
            || self.words.len() != self.source_count as usize
            || self.operation_word_offsets.len() != operations.len()
            || !operations.iter().any(|operation| operation.sampler)
        {
            return false;
        }
        operations.iter().zip(&self.operation_word_offsets).all(|(operation, offset)| {
            match (operation.sampler, offset) {
                (true, Some(0)) => self.source_count.checked_sub(1).is_some_and(|last| last.checked_mul(4).is_some()),
                (false, None) => true,
                _ => false,
            }
        })
    }
}

/// Dynamic DXIL heap operation metadata, copied verbatim from lowering.
/// This is intentionally not a descriptor shape: `props` does not contain
/// enough information to synthesize every native SRV/UAV description.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct LegacyHeapOperationSignature {
    pub(crate) sampler: bool,
    pub(crate) nonuniform: bool,
    pub(crate) bounded: bool,
    pub(crate) props: (u32, u32),
}

/// Stable, deduplicated inventory of a shader's dynamic heap operations.
/// First-use ordering is retained so shader-side operation IDs can be stable.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct LegacyHeapOperationInventory {
    pub(crate) entries: Vec<LegacyHeapOperationSignature>,
    pub(crate) resource_count: u32,
    pub(crate) sampler_count: u32,
}

impl LegacyHeapOperationInventory {
    /// Builds a stable bridge from the shader's first-use operation IDs to
    /// resource-remap IDs. Descriptor shapes are supplied explicitly by the
    /// caller; DXIL props are preserved for matching but never decoded here.
    pub(crate) fn checked_binding_plan(
        &self,
        operations: &[victory_shader::emit::HostHeapOperation],
        contracts: &[(LegacyHeapOperationSignature, LegacyOperationRemapRequest)],
    ) -> Option<LegacyHeapOperationBindingPlan> {
        if operations.len() != self.entries.len() {
            return None;
        }
        let mut contract_signatures = Vec::with_capacity(contracts.len());
        for (signature, request) in contracts {
            if signature.sampler || request.kind == DescriptorKind::Sampler
                || contract_signatures.contains(signature)
            {
                return None;
            }
            contract_signatures.push(*signature);
        }
        let mut operation_to_remap = Vec::with_capacity(operations.len());
        let mut requests = Vec::new();
        for (index, operation) in operations.iter().enumerate() {
            let signature = LegacyHeapOperationSignature {
                sampler: operation.sampler,
                nonuniform: operation.nonuniform,
                bounded: operation.bounded,
                props: operation.props,
            };
            if self.entries.get(index).copied()? != signature {
                return None;
            }
            if operation.sampler {
                operation_to_remap.push(None);
                continue;
            }
            let (_, request) = contracts.iter().find(|(candidate, _)| *candidate == signature)?;
            let remap_index = if let Some(existing) = requests.iter().position(|item| item == request) {
                existing
            } else {
                requests.push(*request);
                requests.len() - 1
            };
            operation_to_remap.push(Some(u32::try_from(remap_index).ok()?));
        }
        if contract_signatures.len() != operations.iter().filter(|op| !op.sampler).count() {
            return None;
        }
        Some(LegacyHeapOperationBindingPlan { operation_to_remap, requests })
    }

    /// Derives resource descriptor classes directly from the shader's
    /// DXIL operation properties. The parallel raw-twin flags must come from
    /// the lowering pass that has the title resource-layout context; they are
    /// never inferred from descriptor indices or guessed from heap contents.
    /// Repeated operation signatures must agree on raw-twin behavior because
    /// the current remap contract is signature-keyed.
    pub(crate) fn checked_contract_hints(
        &self,
        operations: &[victory_shader::emit::HostHeapOperation],
        raw_twins: &[bool],
        accesses: &[victory_shader::emit::HeapOperationAccess],
    ) -> Option<Vec<LegacyOperationContractHint>> {
        if operations.len() != self.entries.len()
            || raw_twins.len() != operations.len()
            || accesses.len() != operations.len()
        {
            return None;
        }
        let mut hints: Vec<LegacyOperationContractHint> = Vec::new();
        for (index, ((operation, raw_twin), access)) in operations.iter().zip(raw_twins).zip(accesses).enumerate() {
            let signature = LegacyHeapOperationSignature {
                sampler: operation.sampler,
                nonuniform: operation.nonuniform,
                bounded: operation.bounded,
                props: operation.props,
            };
            if self.entries.get(index).copied()? != signature {
                return None;
            }
            if operation.sampler {
                if *raw_twin {
                    return None;
                }
                continue;
            }
            let kind = DescriptorKind::from_dxil_resource_props(operation.props.0)?;
            if let Some(existing) = hints.iter().find(|hint| hint.signature == signature) {
                if existing.kind != kind || existing.raw_twin != *raw_twin || existing.access != *access {
                    return None;
                }
                continue;
            }
            hints.push(LegacyOperationContractHint {
                signature,
                kind,
                access: *access,
                raw_twin: *raw_twin,
            });
        }
        (hints.len() == self.entries.iter().filter(|entry| !entry.sampler).count())
            .then_some(hints)
    }

    /// Derives access-family and raw-twin semantics from the original
    /// shader-lowering provenance. The raw-twin bit was computed while the
    /// translator still had the title's native resource-layout context; it
    /// must not be reconstructed from descriptor class or guessed by callers.
    /// Repeated uses of one deduplicated operation must agree on both values.
    pub(crate) fn checked_contract_hints_from_sources(
        &self,
        operations: &[victory_shader::emit::HostHeapOperation],
        sources: &[victory_shader::emit::HostHeapOperationSource],
    ) -> Option<Vec<LegacyOperationContractHint>> {
        let validated = checked_shader_operation_sources(operations, sources)?;
        let mut accesses = vec![None; operations.len()];
        let mut raw_twins = vec![None; operations.len()];
        for source in validated {
            let index = usize::try_from(source.operation_index).ok()?;
            if accesses[index].is_some_and(|access| access != source.access)
                || raw_twins[index].is_some_and(|raw_twin| raw_twin != source.raw_twin)
            {
                return None;
            }
            accesses[index] = Some(source.access);
            raw_twins[index] = Some(source.raw_twin);
        }
        let accesses: Vec<_> = accesses.into_iter().collect::<Option<_>>()?;
        let raw_twins: Vec<_> = raw_twins.into_iter().collect::<Option<_>>()?;
        self.checked_contract_hints(operations, &raw_twins, &accesses)
    }

    /// Builds the binding plan only after validating that the shader's
    /// operation IDs still have complete source provenance. Keeping the
    /// records beside the remap IDs prevents later stages from silently
    /// pairing a valid remap layout with unrelated title source trees.
    pub(crate) fn checked_shader_binding_plan<'a>(
        &self,
        operations: &[victory_shader::emit::HostHeapOperation],
        sources: &[victory_shader::emit::HostHeapOperationSource],
        contracts: &[(LegacyHeapOperationSignature, LegacyOperationRemapRequest)],
    ) -> Option<LegacyShaderOperationPlan<'a>> {
        let sources = checked_shader_operation_sources(operations, sources)?;
        let binding = self.checked_binding_plan(operations, contracts)?;
        Some(LegacyShaderOperationPlan { binding, sources })
    }

    pub(crate) fn from_signatures(
        signatures: impl IntoIterator<Item = LegacyHeapOperationSignature>,
    ) -> Option<Self> {
        let mut entries = Vec::new();
        let mut resource_count = 0u32;
        let mut sampler_count = 0u32;
        for signature in signatures {
            if entries.contains(&signature) {
                continue;
            }
            if signature.sampler {
                sampler_count = sampler_count.checked_add(1)?;
            } else {
                resource_count = resource_count.checked_add(1)?;
            }
            entries.push(signature);
        }
        Some(Self { entries, resource_count, sampler_count })
    }

    pub(crate) fn operation_index(
        &self,
        signature: LegacyHeapOperationSignature,
    ) -> Option<u32> {
        u32::try_from(self.entries.iter().position(|entry| *entry == signature)?).ok()
    }

    pub(crate) fn get(&self, operation: u32) -> Option<LegacyHeapOperationSignature> {
        self.entries.get(usize::try_from(operation).ok()?).copied()
    }
}

/// Validates the source-provenance bridge exported by shader lowering.
/// Every operation must have at least one memory-backed source record, each
/// record must point at a valid first-use operation ID, and every operation
/// must be represented by at least one source record.
pub(crate) fn checked_shader_operation_sources<'a>(
    operations: &[victory_shader::emit::HostHeapOperation],
    sources: &'a [victory_shader::emit::HostHeapOperationSource],
) -> Option<Vec<&'a victory_shader::emit::HostHeapOperationSource>> {
    if operations.is_empty() || sources.is_empty() {
        return None;
    }
    let mut seen = vec![false; operations.len()];
    let mut access_by_operation = vec![None; operations.len()];
    let mut validated = Vec::with_capacity(sources.len());
    for source in sources {
        let index = usize::try_from(source.operation_index).ok()?;
        let operation = operations.get(index)?;
        if source.operation != *operation {
            return None;
        }
        // The operation inventory deduplicates identical DXIL signatures.
        // One remap contract cannot safely serve both image and buffer
        // semantics, so reject conflicting use-site families for that ID.
        if access_by_operation[index].is_some_and(|access| access != source.access) {
            return None;
        }
        access_by_operation[index] = Some(source.access);
        if source
            .source
            .heap_accesses()
            .map_or(true, |accesses| accesses.is_empty())
        {
            return None;
        }
        validated.push(source);
        seen[index] = true;
    }
    if seen.iter().any(|present| !present) {
        return None;
    }
    Some(validated)
}

/// Provenance-backed CPU bridge from shader operation IDs to remap
/// requests. It remains CPU-only until a native generation is built.
pub(crate) struct LegacyShaderOperationPlan<'a> {
    pub(crate) binding: LegacyHeapOperationBindingPlan,
    pub(crate) sources: Vec<victory_shader::emit::HostHeapOperationSource>,
}

/// Explicit association between shader operation IDs and packed resource
/// remap IDs. Sampler operations are retained as None because their remaps
/// live in the separate sampler generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyHeapOperationBindingPlan {
    pub(crate) operation_to_remap: Vec<Option<u32>>,
    pub(crate) requests: Vec<LegacyOperationRemapRequest>,
}

impl LegacyHeapOperationBindingPlan {
    /// Resolves each stable shader-operation ID to the word offset of its
    /// source-slot remap slice. Sampler operations remain unbound here; their
    /// descriptor map belongs to the separate sampler generation.
    ///
    /// This is the final CPU-side bridge needed by an emitter that loads
    /// `remap_base + source_slot` from the GPU remap buffer. It deliberately
    /// returns offsets, not descriptor indices: the source slot is dynamic
    /// shader data and must be bounds-checked by the emitted shader.
    pub(crate) fn checked_word_offsets(
        &self,
        remaps: &LegacyOperationRemapPlan,
    ) -> Option<Vec<Option<u32>>> {
        if !remaps.is_well_formed()
            || self.requests.len() != remaps.entries.len()
            || self.requests.iter().any(|request| {
                self.requests.iter().filter(|other| *other == request).count() != 1
                    || !remaps.entries.iter().any(|entry| entry.request == *request)
            })
            || remaps.entries.iter().any(|entry| !self.requests.contains(&entry.request))
        {
            return None;
        }
        let mut offsets = Vec::with_capacity(self.operation_to_remap.len());
        for remap_id in &self.operation_to_remap {
            let Some(remap_id) = remap_id else {
                offsets.push(None);
                continue;
            };
            let request = *self.requests.get(usize::try_from(*remap_id).ok()?)?;
            let entry = remaps.entries.iter().find(|entry| entry.request == request)?;
            offsets.push(Some(entry.word_offset));
        }
        Some(offsets)
    }
}

/// One shader operation's resource view requirement. `raw_twin` selects
/// the independently mapped raw-buffer SRV view rather than the source slot's
/// ordinary descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyOperationRemapRequest {
    pub(crate) kind: DescriptorKind,
    pub(crate) shape: LegacyDescriptorShape,
    pub(crate) raw_twin: bool,
}

/// Caller-provided semantic classification for one shader operation. The
/// descriptor shape is intentionally omitted: it is resolved from the coherent
/// live heap snapshot and the operation is rejected if that snapshot is
/// heterogeneous or incomplete for the requested class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyOperationContractHint {
    pub(crate) signature: LegacyHeapOperationSignature,
    pub(crate) kind: DescriptorKind,
    pub(crate) access: victory_shader::emit::HeapOperationAccess,
    pub(crate) raw_twin: bool,
}

/// Location of one operation's contiguous source-slot remap within a packed
/// immutable operation-remap buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyOperationRemapEntry {
    pub(crate) request: LegacyOperationRemapRequest,
    pub(crate) word_offset: u32,
}

/// Packed operation-specific remap words. Each operation owns one u32 per
/// title source slot, so an absent or incompatible descriptor can resolve to
/// that operation's exact typed null without corrupting other operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyOperationRemapPlan {
    pub(crate) words: Vec<u32>,
    pub(crate) entries: Vec<LegacyOperationRemapEntry>,
    source_count: u32,
}

impl LegacyOperationRemapPlan {
    pub(crate) fn build(
        map: &LegacyDescriptorMap,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
        nulls: &LegacyTypedNullPlan,
        requests: &[LegacyOperationRemapRequest],
    ) -> Option<Self> {
        let source_count = u32::try_from(map.source_count()).ok()?;
        if shapes.len() != map.source_count() || raw_shapes.len() != map.source_count() {
            return None;
        }
        let mut words = Vec::new();
        let mut entries: Vec<LegacyOperationRemapEntry> = Vec::new();
        for &request in requests {
            if request.raw_twin
                && (request.kind != DescriptorKind::Srv
                    || request.shape != LegacyDescriptorShape::raw_buffer())
            {
                return None;
            }
            if entries.iter().any(|entry| entry.request == request) {
                // Identical operation contracts share the same immutable slice.
                continue;
            }
            let mapping = map.checked_operation_mapping_words(
                request.kind, request.shape, request.raw_twin, shapes, raw_shapes, nulls,
            )?;
            let word_offset = u32::try_from(words.len()).ok()?;
            let end = words.len().checked_add(mapping.len())?;
            // The GPU lookup uses a 32-bit word index. Keep the complete
            // packed range representable before appending any data.
            u32::try_from(end).ok()?;
            let mapping_words = u32::try_from(mapping.len()).ok()?;
            word_offset.checked_add(mapping_words)?;
            words.extend(mapping);
            entries.push(LegacyOperationRemapEntry { request, word_offset });
        }
        Some(Self { words, entries, source_count })
    }

    /// Finds the packed operation index for an exact shader-operation contract.
    pub(crate) fn operation_index(&self, request: LegacyOperationRemapRequest) -> Option<usize> {
        self.entries.iter().position(|entry| entry.request == request)
    }

    /// Whether every operation owns a complete, in-bounds source-slot slice.
    /// This is checked again at upload so a future alternate plan constructor
    /// cannot expose a truncated or overlapping remap to a GPU shader.
    pub(crate) fn is_well_formed(&self) -> bool {
        if self.words.is_empty()
            || self.entries.is_empty()
            || u32::try_from(self.words.len()).is_err()
        {
            return false;
        }
        let mut expected_offset = 0u32;
        for (i, entry) in self.entries.iter().enumerate() {
            if self.entries[..i].iter().any(|prior| prior.request == entry.request)
                || entry.word_offset != expected_offset
            {
                return false;
            }
            let Some(end) = entry.word_offset.checked_add(self.source_count) else {
                return false;
            };
            if usize::try_from(end).map_or(true, |end| end > self.words.len()) {
                return false;
            }
            expected_offset = end;
        }
        usize::try_from(expected_offset).ok() == Some(self.words.len())
    }

    /// Returns the packed-buffer word index for an operation/source-slot pair.
    pub(crate) fn word_index(&self, operation: usize, source_slot: u32) -> Option<u32> {
        if source_slot >= self.source_count {
            return None;
        }
        let entry = self.entries.get(operation)?;
        let index = entry.word_offset.checked_add(source_slot)?;
        (usize::try_from(index).ok()? < self.words.len()).then_some(index)
    }

    /// Reads a planned remapped descriptor index without permitting an
    /// out-of-range operation or source slot to alias another operation.
    pub(crate) fn resolve(&self, operation: usize, source_slot: u32) -> Option<u32> {
        let word = usize::try_from(self.word_index(operation, source_slot)?).ok()?;
        self.words.get(word).copied()
    }

    pub(crate) fn source_count(&self) -> u32 {
        self.source_count
    }
}

impl LegacyTypedNullPlan {
    /// Expanded per-class descriptor counts, including ordinary descriptors,
    /// the reserved index-zero slot, and all deduplicated shape-specific nulls.
    pub(crate) fn range_counts(&self) -> [u32; 4] {
        self.range_counts
    }

    /// Looks up the null index matching one shader operation's expected view.
    pub(crate) fn resolve(&self, kind: DescriptorKind, shape: LegacyDescriptorShape) -> Option<u32> {
        self.entries
            .iter()
            .find(|entry| entry.kind == kind && entry.shape == shape)
            .map(|entry| entry.index)
    }
}

    /// Number of entries required by each typed descriptor range, including
    /// its reserved null descriptor at index zero.
    pub(crate) fn range_counts(&self) -> [u32; 4] {
        self.counts
    }

    /// Returns the exact source-to-destination copy operations for one typed
    /// heap. Destination zero is deliberately absent: the generation builder
    /// must initialize that entry as a correctly typed null descriptor.
    /// Raw-buffer twins read from the source heap's separate twin region.
    pub(crate) fn copy_plan(&self, kind: DescriptorKind) -> Vec<LegacyDescriptorCopy> {
        let mut plan = Vec::new();
        for (source_slot, address) in self.slots.iter().enumerate() {
            if let Some(address) = address.filter(|address| address.kind == kind) {
                plan.push(LegacyDescriptorCopy {
                    source_slot: u32::try_from(source_slot).expect("descriptor map exceeds u32 slots"),
                    destination_index: address.index,
                    kind,
                    raw_twin: false,
                });
            }
        }
        if kind == DescriptorKind::Srv {
            for (source_slot, destination_index) in self.raw_twins.iter().enumerate() {
                if let Some(destination_index) = destination_index {
                    plan.push(LegacyDescriptorCopy {
                        source_slot: u32::try_from(source_slot).expect("descriptor map exceeds u32 slots"),
                        destination_index: *destination_index,
                        kind,
                        raw_twin: true,
                    });
                }
            }
        }
        plan.sort_unstable_by_key(|copy| copy.destination_index);
        plan
    }

    /// Finds the source slot for a non-null class-local descriptor index.
    /// A source can occur twice in the SRV reverse map when it has a raw twin.
    pub(crate) fn source_slot(&self, kind: DescriptorKind, index: u32) -> Option<u32> {
        self.sources.get(kind.index())?.get(index as usize).copied().flatten()
    }

    /// Produces one copy plan for the combined CBV/SRV/UAV heap.
    /// Class-local destination indices are translated into disjoint absolute
    /// offsets; sampler descriptors are intentionally excluded.
    pub(crate) fn resource_copy_plan(
        &self,
        layout: LegacyResourceHeapLayout,
        raw_base: Option<u32>,
        source_heap_count: u32,
    ) -> Option<Vec<(LegacyDescriptorCopy, u32)>> {
        let mut copies = Vec::new();
        for kind in [DescriptorKind::Cbv, DescriptorKind::Srv, DescriptorKind::Uav] {
            for (copy, source_index) in self.checked_copy_plan(kind, raw_base, source_heap_count)? {
                let destination_index = layout.heap_index(kind, copy.destination_index)?;
                copies.push((
                    LegacyDescriptorCopy { destination_index, ..copy },
                    source_index,
                ));
            }
        }
        copies.sort_unstable_by_key(|(copy, _)| copy.destination_index);
        Some(copies)
    }

    /// Resolves every copy in a typed range to a bounded source-heap index.
    /// A missing raw-twin region, arithmetic overflow, or any source index
    /// outside the persistent CPU-visible mirror rejects the entire plan.
    /// Keeping this validation here prevents a generation builder from
    /// accidentally copying a partially valid descriptor range.
    pub(crate) fn checked_copy_plan(
        &self,
        kind: DescriptorKind,
        raw_base: Option<u32>,
        source_heap_count: u32,
    ) -> Option<Vec<(LegacyDescriptorCopy, u32)>> {
        self.copy_plan(kind)
            .into_iter()
            .map(|copy| {
                let source_index = copy.source_heap_index_in(raw_base, source_heap_count)?;
                Some((copy, source_index))
            })
            .collect()
    }

    /// Validates that every resource descriptor selected for a legacy copy has
    /// the view shape required to recreate it or construct a compatible typed
    /// null. Raw twins must carry the canonical raw-buffer SRV shape. This is
    /// a metadata validation step; it does not choose the shader-operation
    /// fallback shape for a missing or wrong-class source slot.
    pub(crate) fn checked_resource_shapes(
        &self,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
    ) -> Option<Vec<(LegacyDescriptorCopy, LegacyDescriptorShape)>> {
        if shapes.len() != self.source_count() || raw_shapes.len() != self.source_count() {
            return None;
        }
        let mut result = Vec::new();
        for kind in [DescriptorKind::Cbv, DescriptorKind::Srv, DescriptorKind::Uav] {
            for copy in self.copy_plan(kind) {
                let shape = if copy.raw_twin {
                    raw_shapes.get(copy.source_slot as usize)?.as_ref().copied()?
                } else {
                    shapes.get(copy.source_slot as usize)?.as_ref().copied()?
                };
                if !shape.is_valid_for(kind) {
                    return None;
                }
                if copy.raw_twin && shape != LegacyDescriptorShape::raw_buffer() {
                    return None;
                }
                result.push((copy, shape));
            }
        }
        Some(result)
    }

    /// Plans one compatible null descriptor for each distinct resource-view
    /// shape in the coherent snapshot. Entries are appended after ordinary
    /// descriptors in each typed range, leaving index zero untouched. Equal
    /// shapes share one null entry; different dimensions/formats never alias.
    pub(crate) fn checked_typed_null_plan(
        &self,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
    ) -> Option<LegacyTypedNullPlan> {
        self.checked_typed_null_plan_with_requirements(shapes, raw_shapes, &[])
    }

    /// Extends the descriptor-derived null catalogue with shapes required by
    /// shader operations, including operations whose source slot is absent or
    /// whose runtime descriptor is not present in this snapshot. Callers must
    /// derive these requirements from the translated operation metadata; this
    /// method deliberately does not guess a view shape from a resource class.
    pub(crate) fn checked_typed_null_plan_with_requirements(
        &self,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
        required: &[(DescriptorKind, LegacyDescriptorShape)],
    ) -> Option<LegacyTypedNullPlan> {
        let shape_plan = self.checked_resource_shapes(shapes, raw_shapes)?;
        let mut range_counts = self.range_counts();
        let mut entries: Vec<LegacyTypedNullEntry> = Vec::new();

        let mut add = |kind: DescriptorKind, shape: LegacyDescriptorShape| -> Option<()> {
            if !shape.is_valid_for(kind) {
                return None;
            }
            if entries.iter().any(|entry| entry.kind == kind && entry.shape == shape) {
                return Some(());
            }
            let index = *range_counts.get(kind.index())?;
            range_counts[kind.index()] = index.checked_add(1)?;
            entries.push(LegacyTypedNullEntry { kind, index, shape });
            Some(())
        };

        for (copy, shape) in shape_plan {
            add(copy.kind, shape)?;
        }
        for &(kind, shape) in required {
            // Samplers use their own null sampler policy; the resource shape
            // descriptor model intentionally excludes sampler descriptions.
            if kind == DescriptorKind::Sampler {
                return None;
            }
            add(kind, shape)?;
        }

        // Validate the expanded shader-visible resource heap against D3D12's
        // descriptor-count limit before any native allocation is attempted.
        LegacyResourceHeapLayout::new(range_counts)?;
        Some(LegacyTypedNullPlan { entries, range_counts })
    }

    /// Builds the source-slot remap for one shader operation shape. A slot
    /// is kept only when both its descriptor class and its complete view shape
    /// match the operation; absent, wrong-class, unknown, or differently
    /// shaped slots are redirected to that operation's compatible typed null.
    /// Raw-twin operations use the independently captured raw SRV shape and
    /// raw-twin destination index. The returned table is immutable and must be
    /// uploaded/retained as part of the same descriptor generation.
    pub(crate) fn checked_operation_mapping_words(
        &self,
        kind: DescriptorKind,
        expected: LegacyDescriptorShape,
        raw_twin: bool,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
        nulls: &LegacyTypedNullPlan,
    ) -> Option<Vec<u32>> {
        if kind == DescriptorKind::Sampler
            || (raw_twin && (kind != DescriptorKind::Srv || expected != LegacyDescriptorShape::raw_buffer()))
            || !expected.is_valid_for(kind)
            || shapes.len() != self.slots.len()
            || raw_shapes.len() != self.slots.len()
        {
            return None;
        }
        let null_index = nulls.resolve(kind, expected)?;
        let mut words = Vec::with_capacity(self.slots.len());
        for slot in 0..self.slots.len() {
            let source_shape = if raw_twin {
                raw_shapes[slot]
            } else {
                shapes[slot]
            };
            let mapped = if source_shape == Some(expected) {
                if raw_twin {
                    self.raw_twins[slot]
                } else {
                    self.slots[slot]
                        .filter(|address| address.kind == kind)
                        .map(|address| address.index)
                }
            } else {
                None
            };
            words.push(mapped.unwrap_or(null_index));
        }
        Some(words)
    }

    /// Builds one resource generation plan from the same mapping and
    /// shape snapshot. Rejects the whole generation if any descriptor source,
    /// typed destination or shape is incomplete; callers never receive a
    /// partially valid list that could leave a shader-visible heap malformed.
    pub(crate) fn checked_resource_generation_plan(
        &self,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
        raw_base: Option<u32>,
        source_heap_count: u32,
    ) -> Option<LegacyResourceGenerationPlan> {
        let layout = LegacyResourceHeapLayout::new(self.range_counts())?;
        let shape_plan = self.checked_resource_shapes(shapes, raw_shapes)?;
        let copies = self.resource_copy_plan(layout, raw_base, source_heap_count)?;
        if shape_plan.len() != copies.len() {
            return None;
        }

        let mut entries = Vec::with_capacity(copies.len());
        for ((copy, source_heap_index), (shape_copy, shape)) in
            copies.into_iter().zip(shape_plan.into_iter())
        {
            if copy.source_slot != shape_copy.source_slot
                || copy.kind != shape_copy.kind
                || copy.raw_twin != shape_copy.raw_twin
            {
                return None;
            }
            entries.push(LegacyResourceGenerationEntry {
                destination_heap_index: copy.destination_index,
                copy,
                source_heap_index,
                shape,
            });
        }

        Some(LegacyResourceGenerationPlan { layout, entries })
    }

    /// Builds one complete resource heap generation from the source snapshot
    /// and shader-operation null requirements. All validation happens before
    /// a caller allocates a native heap or issues descriptor copies.
    pub(crate) fn checked_complete_resource_generation_plan(
        &self,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
        raw_base: Option<u32>,
        source_heap_count: u32,
        required_nulls: &[(DescriptorKind, LegacyDescriptorShape)],
    ) -> Option<LegacyCompleteResourceGenerationPlan> {
        let null_plan = self.checked_typed_null_plan_with_requirements(
            shapes, raw_shapes, required_nulls,
        )?;
        let layout = LegacyResourceHeapLayout::new(null_plan.range_counts())?;
        let shape_plan = self.checked_resource_shapes(shapes, raw_shapes)?;
        let copies = self.resource_copy_plan(layout, raw_base, source_heap_count)?;
        if shape_plan.len() != copies.len() {
            return None;
        }

        let mut entries = Vec::with_capacity(copies.len());
        for ((copy, source_heap_index), (shape_copy, shape)) in
            copies.into_iter().zip(shape_plan.into_iter())
        {
            if copy.source_slot != shape_copy.source_slot
                || copy.kind != shape_copy.kind
                || copy.raw_twin != shape_copy.raw_twin
            {
                return None;
            }
            // Verify every destination is inside its expanded typed region.
            let base = layout.base(copy.kind)?;
            let next_base = match copy.kind {
                DescriptorKind::Cbv => layout.base(DescriptorKind::Srv)?,
                DescriptorKind::Srv => layout.base(DescriptorKind::Uav)?,
                DescriptorKind::Uav => layout.total(),
                DescriptorKind::Sampler => return None,
            };
            if copy.destination_index < base || copy.destination_index >= next_base {
                return None;
            }
            entries.push(LegacyResourceGenerationEntry {
                destination_heap_index: copy.destination_index,
                copy,
                source_heap_index,
                shape,
            });
        }

        Some(LegacyCompleteResourceGenerationPlan {
            layout,
            copies: entries,
            nulls: null_plan.entries,
        })
    }

    /// Builds resource copies, shape-compatible nulls and all operation
    /// remaps as one indivisible CPU plan. Operation requirements are derived
    /// from the exact request contracts; callers cannot accidentally build a
    /// resource heap with one null catalogue and remaps from another.
    pub(crate) fn checked_complete_shader_generation_plan(
        &self,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
        raw_base: Option<u32>,
        source_heap_count: u32,
        requests: &[LegacyOperationRemapRequest],
    ) -> Option<LegacyCompleteShaderGenerationPlan> {
        if requests.is_empty() {
            return None;
        }
        let required_nulls: Vec<_> = requests
            .iter()
            .map(|request| (request.kind, request.shape))
            .collect();
        let nulls = self.checked_typed_null_plan_with_requirements(
            shapes, raw_shapes, &required_nulls,
        )?;
        let resources = self.checked_complete_resource_generation_plan(
            shapes, raw_shapes, raw_base, source_heap_count, &required_nulls,
        )?;
        let remaps = LegacyOperationRemapPlan::build(
            self, shapes, raw_shapes, &nulls, requests,
        )?;
        Some(LegacyCompleteShaderGenerationPlan { resources, remaps })
    }

    /// Builds the complete resource generation and operation-ID bridge
    /// from the shader's preserved metadata plus caller-validated view
    /// contracts. Missing/ambiguous contracts fail closed; props are never
    /// decoded into guessed descriptor dimensions or formats.
    pub(crate) fn checked_complete_shader_binding_generation_plan(
        &self,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
        raw_base: Option<u32>,
        source_heap_count: u32,
        operations: &[victory_shader::emit::HostHeapOperation],
        contracts: &[(LegacyHeapOperationSignature, LegacyOperationRemapRequest)],
    ) -> Option<LegacyCompleteShaderBindingGenerationPlan> {
        let signatures = operations.iter().map(|operation| LegacyHeapOperationSignature {
            sampler: operation.sampler,
            nonuniform: operation.nonuniform,
            bounded: operation.bounded,
            props: operation.props,
        });
        let inventory = LegacyHeapOperationInventory::from_signatures(signatures)?;
        let binding = inventory.checked_binding_plan(operations, contracts)?;
        let generation = self.checked_complete_shader_generation_plan(
            shapes, raw_shapes, raw_base, source_heap_count, &binding.requests,
        )?;
        Some(LegacyCompleteShaderBindingGenerationPlan {
            generation,
            operation_to_remap: binding.operation_to_remap,
        })
    }

    /// Builds a provenance-complete shader binding contract from one
    /// immutable source snapshot. Word offsets come from the exact packed
    /// remap plan, and typed tables come from that generation's heap layout.
    /// Register spaces are explicit and checked against reserved namespaces.
    pub(crate) fn checked_complete_shader_operation_plan(
        &self,
        shapes: &[Option<LegacyDescriptorShape>],
        raw_shapes: &[Option<LegacyDescriptorShape>],
        raw_base: Option<u32>,
        source_heap_count: u32,
        operations: &[victory_shader::emit::HostHeapOperation],
        sources: &[victory_shader::emit::HostHeapOperationSource],
        contracts: &[(LegacyHeapOperationSignature, LegacyOperationRemapRequest)],
        register_spaces: [u32; 3],
        reserved_spaces: &[u32],
    ) -> Option<LegacyCompleteShaderOperationPlan> {
        let signatures = operations.iter().map(|operation| LegacyHeapOperationSignature {
            sampler: operation.sampler,
            nonuniform: operation.nonuniform,
            bounded: operation.bounded,
            props: operation.props,
        });
        let inventory = LegacyHeapOperationInventory::from_signatures(signatures)?;
        let shader = inventory.checked_shader_binding_plan(operations, sources, contracts)?;
        let generation = self.checked_complete_shader_generation_plan(
            shapes, raw_shapes, raw_base, source_heap_count, &shader.binding.requests,
        )?;
        let operation_word_offsets = shader.binding.checked_word_offsets(&generation.remaps)?;
        let source_count = u32::try_from(self.source_count()).ok()?;
        if generation.remaps.source_count() != source_count
            || operation_word_offsets.len() != operations.len()
            || shader.binding.operation_to_remap.len() != operations.len()
            || shader.sources.is_empty()
        {
            return None;
        }
        // This method is invoked on the resource-heap map. It must not
        // attempt to construct the sampler remap from that map: the sampler
        // namespace belongs to a different D3D12 heap and is planned by
        // LegacyCoordinatedShaderOperationPlan::build using its own snapshot.
        // Preserve only the pipeline-global marker here so this resource plan
        // can be joined with the independently validated sampler plan.
        let sampler_operation_word_offsets = operations
            .iter()
            .map(|operation| operation.sampler.then_some(0))
            .collect::<Vec<_>>();
        for ((operation, resource_offset), sampler_offset) in operations.iter()
            .zip(&operation_word_offsets)
            .zip(&sampler_operation_word_offsets)
        {
            if operation.sampler {
                if resource_offset.is_some() || *sampler_offset != Some(0) {
                    return None;
                }
            } else if resource_offset.is_none() || sampler_offset.is_some() {
                return None;
            }
        }
        let tables = LegacyDescriptorTablePlan::new_avoiding(
            generation.resources.layout, register_spaces, reserved_spaces,
        )?;
        Some(LegacyCompleteShaderOperationPlan {
            generation,
            sources: shader.sources.into_iter().cloned().collect(),
            operation_to_remap: shader.binding.operation_to_remap,
            operation_word_offsets,
            sampler_operation_word_offsets,
            source_count,
            tables,
        }).filter(|plan| plan.is_well_formed(operations))
    }

    /// Source heap slot count represented by this mapping.
    pub(crate) fn source_count(&self) -> usize {
        self.slots.len()
    }
}


/// A typed descriptor-table binding derived from the final combined heap
/// layout. Register spaces are supplied by the shader/root-signature layer;
/// this planner does not silently choose spaces that might collide with the
/// existing root descriptors or immediate samplers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyDescriptorTableBinding {
    pub(crate) kind: DescriptorKind,
    pub(crate) heap_base: u32,
    pub(crate) descriptor_count: u32,
    pub(crate) register_space: u32,
}

/// Three disjoint typed resource tables over one combined CBV/SRV/UAV heap.
/// Samplers are deliberately excluded and remain a separate D3D12 heap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyDescriptorTablePlan {
    pub(crate) bindings: [LegacyDescriptorTableBinding; 3],
}

impl LegacyDescriptorTablePlan {
    pub(crate) fn new(
        layout: LegacyResourceHeapLayout,
        register_spaces: [u32; 3],
    ) -> Option<Self> {
        Self::new_avoiding(layout, register_spaces, &[])
    }

    /// Builds the three typed tables only when their register spaces are
    /// mutually distinct and do not collide with spaces already occupied by
    /// user data, root descriptors, or static samplers.
    pub(crate) fn new_avoiding(
        layout: LegacyResourceHeapLayout,
        register_spaces: [u32; 3],
        reserved_spaces: &[u32],
    ) -> Option<Self> {
        if register_spaces[0] == register_spaces[1]
            || register_spaces[0] == register_spaces[2]
            || register_spaces[1] == register_spaces[2]
            || register_spaces.iter().any(|space| reserved_spaces.contains(space))
        {
            return None;
        }
        let kinds = [DescriptorKind::Cbv, DescriptorKind::Srv, DescriptorKind::Uav];
        let bindings = std::array::from_fn(|index| LegacyDescriptorTableBinding {
            kind: kinds[index],
            heap_base: layout.base(kinds[index]).unwrap_or(u32::MAX),
            descriptor_count: layout.count(kinds[index]).unwrap_or(0),
            register_space: register_spaces[index],
        });
        if bindings.iter().any(|binding| {
            binding.heap_base == u32::MAX || binding.descriptor_count == 0
        }) {
            return None;
        }
        Some(Self { bindings })
    }

    pub(crate) fn binding(&self, kind: DescriptorKind) -> Option<LegacyDescriptorTableBinding> {
        self.bindings.iter().find(|binding| binding.kind == kind).copied()
    }
}

/// Complete immutable resource-generation plan: source copies and
/// shape-compatible null descriptors share one expanded heap layout. The
/// copy destinations are calculated only after null entries have been
/// reserved, so adding null variants cannot shift a live descriptor into the
/// wrong typed range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyCompleteResourceGenerationPlan {
    pub(crate) layout: LegacyResourceHeapLayout,
    pub(crate) copies: Vec<LegacyResourceGenerationEntry>,
    pub(crate) nulls: Vec<LegacyTypedNullEntry>,
}

/// Resource descriptors and operation-specific remaps validated against the
/// same source snapshot and null catalogue. A native generation builder must
/// consume these together; mixing either half with a different snapshot is
/// invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyCompleteShaderGenerationPlan {
    pub(crate) resources: LegacyCompleteResourceGenerationPlan,
    pub(crate) remaps: LegacyOperationRemapPlan,
}

/// Complete resource generation plus the stable operation-ID bridge consumed
/// by the shader emitter. Sampler operations remain None for the separate
/// sampler heap/remap generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyCompleteShaderBindingGenerationPlan {
    pub(crate) generation: LegacyCompleteShaderGenerationPlan,
    pub(crate) operation_to_remap: Vec<Option<u32>>,
}

/// Provenance-complete legacy shader binding contract. This joins one
/// Dynamic descriptor operations merged across every shader stage in one
/// pipeline. Operation indices are rebased into one pipeline-wide namespace;
/// each stage range preserves the local-to-global offset needed to construct
/// that stage's second-pass binding contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyPipelineHeapOperations {
    pub(crate) operations: Vec<victory_shader::emit::HostHeapOperation>,
    pub(crate) sources: Vec<victory_shader::emit::HostHeapOperationSource>,
    pub(crate) stage_ranges: Vec<std::ops::Range<u32>>,
}

/// Stable partition of one pipeline-wide operation inventory. The vectors
/// contain original pipeline-global operation IDs, grouped by shader stage;
/// they deliberately do not renumber operations. A generation builder can
/// use these IDs to join independently planned resource and sampler remaps
/// back to the original stage-local operation contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyPipelineHeapOperationPartition {
    pub(crate) resource_ids: Vec<u32>,
    pub(crate) sampler_ids: Vec<u32>,
    pub(crate) resource_ids_by_stage: Vec<Vec<u32>>,
    pub(crate) sampler_ids_by_stage: Vec<Vec<u32>>,
    /// Pipeline-global index -> compact resource-plan index, when this is a resource op.
    pub(crate) resource_local_by_pipeline_id: Vec<Option<u32>>,
    /// Pipeline-global index -> compact sampler-plan index, when this is a sampler op.
    pub(crate) sampler_local_by_pipeline_id: Vec<Option<u32>>,
}

impl LegacyPipelineHeapOperationPartition {
    /// Returns compact resource/sampler plan indices for one stage while
    /// preserving that stage's original operation order in each namespace.
    pub(crate) fn stage_local_namespace_ids(
        &self,
        stage_index: usize,
    ) -> Option<(Vec<u32>, Vec<u32>)> {
        let resource_globals = self.resource_ids_by_stage.get(stage_index)?;
        let sampler_globals = self.sampler_ids_by_stage.get(stage_index)?;
        let mut resources = Vec::with_capacity(resource_globals.len());
        let mut samplers = Vec::with_capacity(sampler_globals.len());
        for global in resource_globals {
            let index = usize::try_from(*global).ok()?;
            resources.push(self.resource_local_by_pipeline_id.get(index).copied().flatten()?);
        }
        for global in sampler_globals {
            let index = usize::try_from(*global).ok()?;
            samplers.push(self.sampler_local_by_pipeline_id.get(index).copied().flatten()?);
        }
        Some((resources, samplers))
    }

    /// Revalidates the bidirectional global/local ID bridge against the source
    /// operation list and stage ranges before a generation planner consumes it.
    pub(crate) fn is_well_formed(
        &self,
        operations: &[victory_shader::emit::HostHeapOperation],
        stage_ranges: &[std::ops::Range<u32>],
    ) -> bool {
        if operations.is_empty()
            || stage_ranges.is_empty()
            || self.resource_local_by_pipeline_id.len() != operations.len()
            || self.sampler_local_by_pipeline_id.len() != operations.len()
            || self.resource_ids_by_stage.len() != stage_ranges.len()
            || self.sampler_ids_by_stage.len() != stage_ranges.len()
        {
            return false;
        }
        let mut seen = vec![false; operations.len()];
        let mut expected_resource_local = 0u32;
        let mut expected_sampler_local = 0u32;
        let mut expected_start = 0u32;
        for (stage_index, range) in stage_ranges.iter().enumerate() {
            if range.start != expected_start || range.end < range.start {
                return false;
            }
            let (Ok(start), Ok(end)) = (usize::try_from(range.start), usize::try_from(range.end)) else {
                return false;
            };
            let Some(stage_operations) = operations.get(start..end) else { return false };
            let mut resource_cursor = 0usize;
            let mut sampler_cursor = 0usize;
            for (offset, operation) in stage_operations.iter().enumerate() {
                let global = start + offset;
                if seen[global] {
                    return false;
                }
                seen[global] = true;
                if operation.sampler {
                    if self.resource_local_by_pipeline_id[global].is_some()
                        || self.sampler_local_by_pipeline_id[global] != Some(expected_sampler_local)
                        || self.sampler_ids.get(expected_sampler_local as usize) != Some(&(global as u32))
                        || self.sampler_ids_by_stage[stage_index].get(sampler_cursor) != Some(&(global as u32))
                    {
                        return false;
                    }
                    expected_sampler_local = match expected_sampler_local.checked_add(1) {
                        Some(value) => value,
                        None => return false,
                    };
                    sampler_cursor += 1;
                } else {
                    if self.sampler_local_by_pipeline_id[global].is_some()
                        || self.resource_local_by_pipeline_id[global] != Some(expected_resource_local)
                        || self.resource_ids.get(expected_resource_local as usize) != Some(&(global as u32))
                        || self.resource_ids_by_stage[stage_index].get(resource_cursor) != Some(&(global as u32))
                    {
                        return false;
                    }
                    expected_resource_local = match expected_resource_local.checked_add(1) {
                        Some(value) => value,
                        None => return false,
                    };
                    resource_cursor += 1;
                }
            }
            if resource_cursor != self.resource_ids_by_stage[stage_index].len()
                || sampler_cursor != self.sampler_ids_by_stage[stage_index].len()
            {
                return false;
            }
            expected_start = range.end;
        }
        usize::try_from(expected_start).ok() == Some(operations.len())
            && seen.iter().all(|present| *present)
            && usize::try_from(expected_resource_local).ok() == Some(self.resource_ids.len())
            && usize::try_from(expected_sampler_local).ok() == Some(self.sampler_ids.len())
            && (expected_resource_local != 0 || expected_sampler_local != 0)
    }
}

impl LegacyPipelineHeapOperations {
    /// Merges per-stage metadata in pipeline order and validates complete
    /// provenance before any descriptor snapshot or DXIL emission is attempted.
    pub(crate) fn from_stages(
        stages: &[(
            &[victory_shader::emit::HostHeapOperation],
            &[victory_shader::emit::HostHeapOperationSource],
        )],
    ) -> Option<Self> {
        let mut operations = Vec::new();
        let mut sources = Vec::new();
        let mut stage_ranges = Vec::with_capacity(stages.len());
        for (stage_operations, stage_sources) in stages {
            let start = u32::try_from(operations.len()).ok()?;
            let count = u32::try_from(stage_operations.len()).ok()?;
            let end = start.checked_add(count)?;
            let mut represented = vec![false; stage_operations.len()];
            for source in *stage_sources {
                let local = usize::try_from(source.operation_index).ok()?;
                let operation = stage_operations.get(local)?;
                if source.operation != *operation
                    || source.source.heap_accesses().map_or(true, |accesses| accesses.is_empty())
                {
                    return None;
                }
                represented[local] = true;
                let mut rebased = source.clone();
                rebased.operation_index = start.checked_add(source.operation_index)?;
                sources.push(rebased);
            }
            if represented.iter().any(|present| !present) {
                return None;
            }
            operations.extend_from_slice(stage_operations);
            stage_ranges.push(start..end);
        }
        if operations.is_empty() || sources.is_empty() {
            return None;
        }
        Some(Self { operations, sources, stage_ranges })
    }

    /// Splits operation IDs by descriptor namespace while preserving each
    /// operation's original pipeline-global ID and stage membership. This
    /// is intentionally metadata-only: it does not build either heap or
    /// authorize a mixed generation until both snapshots are coordinated.
    pub(crate) fn partition_namespaces(
        &self,
    ) -> Option<LegacyPipelineHeapOperationPartition> {
        if self.operations.is_empty() || self.stage_ranges.is_empty() {
            return None;
        }
        let mut resource_ids = Vec::new();
        let mut sampler_ids = Vec::new();
        let mut resource_local_by_pipeline_id = vec![None; self.operations.len()];
        let mut sampler_local_by_pipeline_id = vec![None; self.operations.len()];
        let mut resource_ids_by_stage = Vec::with_capacity(self.stage_ranges.len());
        let mut sampler_ids_by_stage = Vec::with_capacity(self.stage_ranges.len());
        let mut expected_start = 0u32;
        for range in &self.stage_ranges {
            if range.start != expected_start || range.end < range.start {
                return None;
            }
            let start = usize::try_from(range.start).ok()?;
            let end = usize::try_from(range.end).ok()?;
            if end > self.operations.len() {
                return None;
            }
            let mut stage_resources = Vec::new();
            let mut stage_samplers = Vec::new();
            for (local, operation) in self.operations[start..end].iter().enumerate() {
                let global = range.start.checked_add(u32::try_from(local).ok()?)?;
                if operation.sampler {
                    let local_id = u32::try_from(sampler_ids.len()).ok()?;
                    sampler_ids.push(global);
                    sampler_local_by_pipeline_id[usize::try_from(global).ok()?] = Some(local_id);
                    stage_samplers.push(global);
                } else {
                    let local_id = u32::try_from(resource_ids.len()).ok()?;
                    resource_ids.push(global);
                    resource_local_by_pipeline_id[usize::try_from(global).ok()?] = Some(local_id);
                    stage_resources.push(global);
                }
            }
            resource_ids_by_stage.push(stage_resources);
            sampler_ids_by_stage.push(stage_samplers);
            expected_start = range.end;
        }
        if usize::try_from(expected_start).ok()? != self.operations.len()
            || (resource_ids.is_empty() && sampler_ids.is_empty())
        {
            return None;
        }
        let partition = LegacyPipelineHeapOperationPartition {
            resource_ids,
            sampler_ids,
            resource_ids_by_stage,
            sampler_ids_by_stage,
            resource_local_by_pipeline_id,
            sampler_local_by_pipeline_id,
        };
        partition.is_well_formed(&self.operations, &self.stage_ranges).then_some(partition)
    }

    /// Builds the immutable shader binding contract for one stage from
    /// the pipeline-wide remap plan. The packed remap word offsets remain
    /// pipeline-global, while operation IDs are restored to stage-local
    /// indices expected by that shader's second translation pass.
    pub(crate) fn shader_bindings_for_stage(
        &self,
        stage_index: usize,
        plan: &LegacyCompleteShaderOperationPlan,
        remap_register: u32,
        remap_space: u32,
    ) -> Option<victory_shader::emit::LegacyShaderBindings> {
        self.shader_bindings_for_stage_with_sampler(
            stage_index, plan, remap_register, remap_space, None, None,
        )
    }

    /// Builds a stage-local contract for both descriptor namespaces. Sampler
    /// metadata is supplied only by a generation builder that captured the
    /// sampler heap/remap from the same title-heap snapshot as the resources.
    /// Keeping it explicit prevents a resource-only generation from silently
    /// accepting sampler operations with a fabricated table.
    pub(crate) fn shader_bindings_for_stage_with_sampler(
        &self,
        stage_index: usize,
        plan: &LegacyCompleteShaderOperationPlan,
        remap_register: u32,
        remap_space: u32,
        sampler_remap: Option<(u32, u32)>,
        sampler_table: Option<victory_shader::emit::LegacyDescriptorTable>,
    ) -> Option<victory_shader::emit::LegacyShaderBindings> {
        if !plan.is_well_formed(&self.operations)
            || plan.source_count != plan.generation.remaps.source_count()
        {
            return None;
        }
        let range = self.stage_ranges.get(stage_index)?;
        let start = usize::try_from(range.start).ok()?;
        let end = usize::try_from(range.end).ok()?;
        let stage_operations = self.operations.get(start..end)?;
        let mut bindings = Vec::with_capacity(stage_operations.len());
        let mut sampler_bindings = Vec::new();
        for (local_index, operation) in stage_operations.iter().enumerate() {
            let global_index = start.checked_add(local_index)?;
            if operation.sampler {
                let table = sampler_table?;
                let word_offset = plan.sampler_operation_word_offsets
                    .get(global_index).copied().flatten()?;
                if table.count == 0 {
                    return None;
                }
                sampler_bindings.push(victory_shader::emit::LegacySamplerDescriptorBinding {
                    operation_index: u32::try_from(local_index).ok()?,
                    word_offset,
                    table_register: table.register,
                    table_count: table.count,
                    table_space: table.space,
                });
                continue;
            }
            let kind = DescriptorKind::from_dxil_resource_props(operation.props.0)?;
            if kind == DescriptorKind::Sampler {
                return None;
            }
            let resource_class = u32::try_from(kind.index()).ok()?;
            let table = plan.tables.binding(kind)?;
            let word_offset = plan.operation_word_offsets.get(global_index).copied().flatten()?;
            bindings.push(victory_shader::emit::LegacyDescriptorBinding {
                operation_index: u32::try_from(local_index).ok()?,
                word_offset,
                table_register: 0,
                table_count: table.descriptor_count,
                typed_null_index: self.typed_null_index(global_index)?,
                table_space: table.register_space,
                resource_class,
            });
        }
        let tables = std::array::from_fn(|index| {
            let table = plan.tables.bindings[index];
            victory_shader::emit::LegacyDescriptorTable {
                register: 0,
                count: table.descriptor_count,
                space: table.register_space,
            }
        });
        let shader_bindings = victory_shader::emit::LegacyShaderBindings {
            source_count: plan.source_count,
            remap_register,
            remap_space,
            tables,
            operations: bindings,
            sampler_remap: if sampler_bindings.is_empty() { None } else { sampler_remap },
            sampler_table: if sampler_bindings.is_empty() { None } else { sampler_table },
            sampler_operations: sampler_bindings,
        };
        shader_bindings.is_well_formed(stage_operations).then_some(shader_bindings)
    }

    /// Returns a stage-local operation slice and the provenance records
    /// rebased back to that stage's local operation indices.
    pub(crate) fn stage(
        &self,
        index: usize,
    ) -> Option<(
        &[victory_shader::emit::HostHeapOperation],
        Vec<victory_shader::emit::HostHeapOperationSource>,
    )> {
        let range = self.stage_ranges.get(index)?;
        let start = usize::try_from(range.start).ok()?;
        let end = usize::try_from(range.end).ok()?;
        let operations = self.operations.get(start..end)?;
        let mut sources = Vec::new();
        for source in &self.sources {
            if source.operation_index >= range.start && source.operation_index < range.end {
                let mut local = source.clone();
                local.operation_index = local.operation_index.checked_sub(range.start)?;
                sources.push(local);
            }
        }
        if operations.is_empty() && !sources.is_empty()
            || !operations.is_empty() && sources.is_empty()
        {
            return None;
        }
        Some((operations, sources))
    }
}

/// Validated CPU-side join of the resource operation plan, the separate
/// dense sampler remap plan, and the pipeline-global namespace partition.
/// This proves the two namespaces cover the same source-slot domain and that
/// every pipeline operation belongs to exactly one compatible plan. It does
/// not claim that either native heap has been captured or bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyCoordinatedShaderOperationPlan {
    pub(crate) resource: LegacyCompleteShaderOperationPlan,
    pub(crate) sampler: LegacySamplerOperationPlan,
    pub(crate) partition: LegacyPipelineHeapOperationPartition,
}

/// Validates the source-slot domain carried by a translated resource stage
/// against the resource heap only. Sampler capacity is independently required
/// to be nonzero, but must never be compared for equality with resource capacity.
pub(crate) fn legacy_resource_binding_domain_matches(
    binding_source_count: u32,
    resource_source_count: u32,
    sampler_source_count: u32,
) -> bool {
    binding_source_count != 0
        && resource_source_count != 0
        && sampler_source_count != 0
        && binding_source_count == resource_source_count
}

impl LegacyCoordinatedShaderOperationPlan {
    pub(crate) fn build(
        operations: &LegacyPipelineHeapOperations,
        resource: LegacyCompleteShaderOperationPlan,
        sampler_map: &LegacyDescriptorMap,
    ) -> Option<Self> {
        let partition = operations.partition_namespaces()?;
        if !operations.operations.iter().any(|operation| operation.sampler)
            || !resource.is_well_formed(&operations.operations)
            || sampler_map.source_count() == 0
        {
            return None;
        }
        let sampler = LegacySamplerOperationPlan::build(sampler_map, &operations.operations)?;
        // Resource and sampler heaps are independent D3D12 objects and
        // need not contain the same number of source slots. Each namespace
        // validates its own dense remap domain above and below; only the
        // pipeline operation partition couples their operation IDs.
        if !sampler.is_well_formed(&operations.operations) {
            return None;
        }
        for (index, operation) in operations.operations.iter().enumerate() {
            let resource_local = partition.resource_local_by_pipeline_id.get(index).copied().flatten();
            let sampler_local = partition.sampler_local_by_pipeline_id.get(index).copied().flatten();
            if operation.sampler {
                if resource_local.is_some()
                    || sampler_local.is_none()
                    || resource.operation_word_offsets.get(index).copied().flatten().is_some()
                    || sampler.operation_word_offsets.get(index).copied().flatten() != Some(0)
                {
                    return None;
                }
            } else if resource_local.is_none()
                || sampler_local.is_some()
                || resource.operation_word_offsets.get(index).copied().flatten().is_none()
                || sampler.operation_word_offsets.get(index).copied().flatten().is_some()
            {
                return None;
            }
        }
        let plan = Self { resource, sampler, partition };
        plan.is_well_formed(operations).then_some(plan)
    }

    /// Revalidates the coordinated resource/sampler operation contract before
    /// a downstream translation or binding consumer uses it.
    pub(crate) fn is_well_formed(&self, operations: &LegacyPipelineHeapOperations) -> bool {
        if !self.resource.is_well_formed(&operations.operations)
            || !self.sampler.is_well_formed(&operations.operations)
            || !self.partition.is_well_formed(&operations.operations, &operations.stage_ranges)
        {
            return false;
        }
        operations.operations.iter().enumerate().all(|(index, operation)| {
            let resource_local = self.partition.resource_local_by_pipeline_id.get(index).copied().flatten();
            let sampler_local = self.partition.sampler_local_by_pipeline_id.get(index).copied().flatten();
            let resource_offset = self.resource.operation_word_offsets.get(index).copied().flatten();
            let sampler_offset = self.sampler.operation_word_offsets.get(index).copied().flatten();
            if operation.sampler {
                resource_local.is_none() && sampler_local.is_some()
                    && resource_offset.is_none() && sampler_offset == Some(0)
            } else {
                resource_local.is_some() && sampler_local.is_none()
                    && resource_offset.is_some() && sampler_offset.is_none()
            }
        })
    }

    /// Returns the validated compact namespace indices in this stage's
    /// original operation order.
    pub(crate) fn stage_local_namespace_ids(&self, stage_index: usize) -> Option<(Vec<u32>, Vec<u32>)> {
        self.partition.stage_local_namespace_ids(stage_index)
    }
}

/// coherent resource/remap generation with operation IDs, exact remap word
/// offsets, source bounds, and the typed root-table register contract. It is
/// CPU planning data; native binding and submission retirement remain host
/// responsibilities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyCompleteShaderOperationPlan {
    pub(crate) generation: LegacyCompleteShaderGenerationPlan,
    pub(crate) sources: Vec<victory_shader::emit::HostHeapOperationSource>,
    pub(crate) operation_to_remap: Vec<Option<u32>>,
    /// Resource-operation offsets into the resource remap upload.
    pub(crate) operation_word_offsets: Vec<Option<u32>>,
    /// Sampler-operation offsets into the separate dense sampler remap.
    /// This is metadata only until the sampler upload/root-table path is joined.
    pub(crate) sampler_operation_word_offsets: Vec<Option<u32>>,
    pub(crate) source_count: u32,
    pub(crate) tables: LegacyDescriptorTablePlan,
}

impl LegacyCompleteShaderOperationPlan {
    /// Finds the exact shape-compatible null descriptor reserved for one
    /// operation's remap contract. A generic per-class null is not safe for
    /// texture/buffer dimensions that differ between shader operations.
    fn typed_null_index(&self, operation_index: usize) -> Option<u32> {
        let remap_index = usize::try_from(self.operation_to_remap.get(operation_index).copied().flatten()?).ok()?;
        let request = self.generation.remaps.entries.get(remap_index)?.request;
        self.generation.resources.nulls.iter()
            .find(|entry| entry.kind == request.kind && entry.shape == request.shape)
            .map(|entry| entry.index)
    }

    /// Revalidates the combined contract at the point a future pipeline or
    /// command-binding consumer takes ownership. This catches accidental
    /// mutation or mixing of operation metadata, remap offsets and tables.
    pub(crate) fn is_well_formed(
        &self,
        operations: &[victory_shader::emit::HostHeapOperation],
    ) -> bool {
        if self.source_count == 0
            || operations.len() != self.operation_to_remap.len()
            || operations.len() != self.operation_word_offsets.len()
            || operations.len() != self.sampler_operation_word_offsets.len()
            || self.generation.remaps.source_count() != self.source_count
            || !self.generation.remaps.is_well_formed()
            || self.sources.is_empty()
        {
            return false;
        }
        let mut seen = vec![false; operations.len()];
        for source in &self.sources {
            let Ok(index) = usize::try_from(source.operation_index) else { return false };
            let Some(operation) = operations.get(index) else { return false };
            if source.operation != *operation
                || source.source.heap_accesses().map_or(true, |accesses| accesses.is_empty())
            {
                return false;
            }
            seen[index] = true;
        }
        if seen.iter().any(|present| !present) {
            return false;
        }
        for (index, operation) in operations.iter().enumerate() {
            let remap_id = self.operation_to_remap[index];
            let word_offset = self.operation_word_offsets[index];
            let sampler_word_offset = self.sampler_operation_word_offsets[index];
            if operation.sampler {
                if remap_id.is_some() || word_offset.is_some() || sampler_word_offset != Some(0) {
                    return false;
                }
            } else {
                if sampler_word_offset.is_some() {
                    return false;
                }
                let Some(remap_id) = remap_id else { return false };
                let Ok(remap_index) = usize::try_from(remap_id) else { return false };
                let Some(entry) = self.generation.remaps.entries.get(remap_index) else { return false };
                let Some(null_index) = self.typed_null_index(index) else { return false };
                let Some(table) = self.tables.binding(entry.request.kind) else { return false };
                if word_offset != Some(entry.word_offset)
                    || null_index >= table.descriptor_count
                    || entry.word_offset.checked_add(self.source_count).map_or(true, |end| {
                        usize::try_from(end).map_or(true, |end| end > self.generation.remaps.words.len())
                    })
                {
                    return false;
                }
            }
        }
        for kind in [DescriptorKind::Cbv, DescriptorKind::Srv, DescriptorKind::Uav] {
            let Some(binding) = self.tables.binding(kind) else { return false };
            if Some(binding.heap_base) != self.generation.resources.layout.base(kind)
                || Some(binding.descriptor_count) != self.generation.resources.layout.count(kind)
            {
                return false;
            }
        }
        true
    }

    /// Allocates root parameter indices for the remap root SRV and the
    /// three typed descriptor tables after the pipeline's existing params.
    pub(crate) fn root_parameters(
        &self,
        first_parameter: u32,
        existing_dword_cost: u32,
    ) -> Option<LegacyRootParameterPlan> {
        LegacyRootParameterPlan::checked(first_parameter, existing_dword_cost)
    }

    /// Converts this GPU-planned generation into the shader crate's
    /// second-pass binding contract. The shader register base for each typed
    /// table is zero; heap_base remains a descriptor-heap offset and is used
    /// only by the native descriptor-copy/root-table setup. The remap buffer
    /// is a root SRV in the explicitly supplied register/space.
    pub(crate) fn shader_bindings(
        &self,
        operations: &[victory_shader::emit::HostHeapOperation],
        remap_register: u32,
        remap_space: u32,
    ) -> Option<victory_shader::emit::LegacyShaderBindings> {
        if !self.is_well_formed(operations) {
            return None;
        }
        let mut bindings = Vec::with_capacity(operations.len());
        for (operation_index, operation) in operations.iter().enumerate() {
            // Samplers use a separate heap and are deliberately rejected
            // until the second-pass sampler-table emitter is integrated.
            if operation.sampler {
                return None;
            }
            let kind = DescriptorKind::from_dxil_resource_props(operation.props.0)?;
            let resource_class = u32::try_from(kind.index()).ok()?;
            if kind == DescriptorKind::Sampler {
                return None;
            }
            let table = self.tables.binding(kind)?;
            let word_offset = self.operation_word_offsets.get(operation_index).copied().flatten()?;
            bindings.push(victory_shader::emit::LegacyDescriptorBinding {
                operation_index: u32::try_from(operation_index).ok()?,
                word_offset,
                table_register: 0,
                table_count: table.descriptor_count,
                typed_null_index: self.typed_null_index(operation_index)?,
                table_space: table.register_space,
                resource_class,
            });
        }
        let tables = std::array::from_fn(|index| {
            let table = self.tables.bindings[index];
            victory_shader::emit::LegacyDescriptorTable {
                register: 0,
                count: table.descriptor_count,
                space: table.register_space,
            }
        });
        let shader_bindings = victory_shader::emit::LegacyShaderBindings {
            source_count: self.source_count,
            remap_register,
            remap_space,
            tables,
            operations: bindings,
        };
        shader_bindings.is_well_formed(operations).then_some(shader_bindings)
    }
}

/// Root-parameter indices reserved for one legacy shader binding generation.
/// The remap root SRV costs two DWORDs; each of the three descriptor tables
/// costs one DWORD, for five DWORDs total.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyRootParameterPlan {
    pub(crate) remap_root_srv: u32,
    pub(crate) cbv_table: u32,
    pub(crate) srv_table: u32,
    pub(crate) uav_table: u32,
    pub(crate) parameter_count: u32,
    pub(crate) dword_cost: u32,
}

impl LegacyRootParameterPlan {
    pub(crate) const DWORD_COST: u32 = 5;
    pub(crate) const PARAMETER_COUNT: u32 = 4;
    pub(crate) const MAX_ROOT_DWORDS: u32 = 64;

    /// Allocates the legacy parameters after the existing pipeline parameters.
    /// The caller supplies the current root-signature DWORD cost and next
    /// parameter index; no D3D12 object is created here.
    pub(crate) fn checked(
        first_parameter: u32,
        existing_dword_cost: u32,
    ) -> Option<Self> {
        if existing_dword_cost.checked_add(Self::DWORD_COST)? > Self::MAX_ROOT_DWORDS {
            return None;
        }
        let end = first_parameter.checked_add(Self::PARAMETER_COUNT)?;
        let plan = Self {
            remap_root_srv: first_parameter,
            cbv_table: first_parameter.checked_add(1)?,
            srv_table: first_parameter.checked_add(2)?,
            uav_table: first_parameter.checked_add(3)?,
            parameter_count: end.checked_sub(first_parameter)?,
            dword_cost: Self::DWORD_COST,
        };
        plan.is_well_formed().then_some(plan)
    }

    /// Revalidates externally carried root indices immediately before they
    /// are used with a command list. A copied or stale plan must not alias
    /// two root parameters or address an index outside its reserved span.
    pub(crate) fn is_well_formed(self) -> bool {
        self.parameter_count == Self::PARAMETER_COUNT
            && self.dword_cost == Self::DWORD_COST
            && self.remap_root_srv.checked_add(1) == Some(self.cbv_table)
            && self.cbv_table.checked_add(1) == Some(self.srv_table)
            && self.srv_table.checked_add(1) == Some(self.uav_table)
            && self.uav_table.checked_add(1).is_some()
    }
}

/// Root-parameter indices for the separate dynamic-sampler namespace.
/// The sampler remap root SRV costs two DWORDs and its descriptor table costs
/// one. These parameters are appended after the resource-generation params.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacySamplerRootParameterPlan {
    pub(crate) remap_root_srv: u32,
    pub(crate) sampler_table: u32,
    pub(crate) parameter_count: u32,
    pub(crate) dword_cost: u32,
}

/// Pure validation shared by the sampler-stage bridge and command-list binders.
/// A sampler heap is usable only when it was captured against the exact resource
/// heap generation and its remap/table metadata describes the same descriptor count.
pub(crate) fn legacy_sampler_pair_is_well_formed(
    resource_heap_id: usize,
    resource_revision: u64,
    sampler_heap_id: usize,
    sampler_revision: u64,
    paired_resource_source: Option<(usize, u64)>,
    remap_gpu: u64,
    sampler_count: u32,
    table_count: u32,
) -> bool {
    resource_heap_id != 0
        && resource_revision != 0
        && sampler_heap_id != 0
        && sampler_revision != 0
        && resource_heap_id != sampler_heap_id
        && paired_resource_source == Some((resource_heap_id, resource_revision))
        && remap_gpu != 0
        && sampler_count != 0
        && sampler_count <= 2048
        && table_count == sampler_count
}

impl LegacySamplerRootParameterPlan {
    pub(crate) const DWORD_COST: u32 = 3;
    pub(crate) const PARAMETER_COUNT: u32 = 2;
    pub(crate) const MAX_ROOT_DWORDS: u32 = 64;

    pub(crate) fn checked(first_parameter: u32, existing_dword_cost: u32) -> Option<Self> {
        if existing_dword_cost.checked_add(Self::DWORD_COST)? > Self::MAX_ROOT_DWORDS {
            return None;
        }
        let plan = Self {
            remap_root_srv: first_parameter,
            sampler_table: first_parameter.checked_add(1)?,
            parameter_count: Self::PARAMETER_COUNT,
            dword_cost: Self::DWORD_COST,
        };
        plan.is_well_formed().then_some(plan)
    }

    pub(crate) fn is_well_formed(self) -> bool {
        self.parameter_count == Self::PARAMETER_COUNT
            && self.dword_cost == Self::DWORD_COST
            && self.remap_root_srv.checked_add(1) == Some(self.sampler_table)
            && self.sampler_table.checked_add(1).is_some()
    }
}

/// One non-overlapping root-parameter allocation for both legacy
/// descriptor namespaces. The sampler parameters must immediately follow the
/// four resource parameters, and the combined DWORD cost must fit D3D12's
/// 64-DWORD root-signature limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyPairedRootParameterPlan {
    pub(crate) resource: LegacyRootParameterPlan,
    pub(crate) sampler: LegacySamplerRootParameterPlan,
    pub(crate) parameter_count: u32,
    pub(crate) dword_cost: u32,
}

impl LegacyPairedRootParameterPlan {
    pub(crate) const PARAMETER_COUNT: u32 =
        LegacyRootParameterPlan::PARAMETER_COUNT + LegacySamplerRootParameterPlan::PARAMETER_COUNT;
    pub(crate) const DWORD_COST: u32 =
        LegacyRootParameterPlan::DWORD_COST + LegacySamplerRootParameterPlan::DWORD_COST;
    pub(crate) const MAX_ROOT_DWORDS: u32 = 64;

    pub(crate) fn checked(
        first_parameter: u32,
        existing_dword_cost: u32,
    ) -> Option<Self> {
        if existing_dword_cost.checked_add(Self::DWORD_COST)? > Self::MAX_ROOT_DWORDS {
            return None;
        }
        let resource = LegacyRootParameterPlan::checked(first_parameter, existing_dword_cost)?;
        let sampler_first = resource.uav_table.checked_add(1)?;
        let sampler_cost = existing_dword_cost.checked_add(resource.dword_cost)?;
        let sampler = LegacySamplerRootParameterPlan::checked(sampler_first, sampler_cost)?;
        let plan = Self {
            resource,
            sampler,
            parameter_count: Self::PARAMETER_COUNT,
            dword_cost: Self::DWORD_COST,
        };
        plan.is_well_formed().then_some(plan)
    }

    pub(crate) fn is_well_formed(self) -> bool {
        self.resource.is_well_formed()
            && self.sampler.is_well_formed()
            && self.parameter_count == Self::PARAMETER_COUNT
            && self.dword_cost == Self::DWORD_COST
            && self.resource.uav_table.checked_add(1) == Some(self.sampler.remap_root_srv)
            && self.sampler.sampler_table.checked_add(1).is_some()
    }
}

/// Layout of the one shader-visible CBV/SRV/UAV heap used by a legacy
/// descriptor-table root signature. D3D12 binds only one resource heap at a
/// time, so the three typed ranges occupy disjoint regions in that heap.
/// Samplers remain in their separate sampler heap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyResourceHeapLayout {
    bases: [u32; 3],
    counts: [u32; 3],
    total: u32,
}

impl LegacyResourceHeapLayout {
    /// D3D12's maximum shader-visible CBV/SRV/UAV heap size. The runtime may
    /// impose a lower practical limit, but a generation larger than this
    /// cannot be created on any conforming device.
    const MAX_SHADER_VISIBLE_RESOURCE_DESCRIPTORS: u32 = 1_000_000;

    /// Builds contiguous CBV, SRV and UAV regions. Each count includes its
    /// typed-null descriptor at local index zero. Sampler count is excluded:
    /// samplers use a different D3D12 heap.
    pub(crate) fn new(range_counts: [u32; 4]) -> Option<Self> {
        let counts = [range_counts[0], range_counts[1], range_counts[2]];
        if counts.iter().any(|count| *count == 0) {
            return None;
        }
        let cbv_base = 0;
        let srv_base = cbv_base.checked_add(counts[0])?;
        let uav_base = srv_base.checked_add(counts[1])?;
        let total = uav_base.checked_add(counts[2])?;
        if total > Self::MAX_SHADER_VISIBLE_RESOURCE_DESCRIPTORS {
            return None;
        }
        Some(Self {
            bases: [cbv_base, srv_base, uav_base],
            counts,
            total,
        })
    }

    /// First descriptor of a typed table in the combined resource heap.
    /// Samplers have no base here because they live in another heap.
    pub(crate) fn base(&self, kind: DescriptorKind) -> Option<u32> {
        self.bases.get(kind.index()).copied()
    }

    /// Converts a class-local descriptor index (including null index zero)
    /// to its absolute index in the combined CBV/SRV/UAV heap.
    pub(crate) fn heap_index(&self, kind: DescriptorKind, local_index: u32) -> Option<u32> {
        let lane = kind.index();
        let count = *self.counts.get(lane)?;
        if local_index >= count {
            return None;
        }
        self.bases[lane].checked_add(local_index)
    }

    /// Number of descriptors in one typed range, including its null entries.
    pub(crate) fn count(&self, kind: DescriptorKind) -> Option<u32> {
        self.counts.get(kind.index()).copied()
    }

    /// Number of descriptors required by the combined resource heap.
    pub(crate) fn total(&self) -> u32 {
        self.total
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn resource_stage_domain_is_checked_independently_of_sampler_capacity() {
        use super::legacy_resource_binding_domain_matches;

        // Separate D3D12 heaps can have unrelated source-slot capacities.
        assert!(legacy_resource_binding_domain_matches(9, 9, 3));
        assert!(legacy_resource_binding_domain_matches(3, 3, 9));
        assert!(!legacy_resource_binding_domain_matches(8, 9, 3));
        assert!(!legacy_resource_binding_domain_matches(9, 9, 0));
        assert!(!legacy_resource_binding_domain_matches(0, 0, 3));
    }

    #[test]
    fn sampler_remap_preserves_its_independent_source_slot_domain() {
        use super::{DescriptorKind, LegacyDescriptorMap, LegacySamplerOperationPlan};
        use victory_shader::emit::HostHeapOperation;

        let sampler_map = LegacyDescriptorMap::new(&[
            Some(DescriptorKind::Sampler),
            None,
            Some(DescriptorKind::Sampler),
            None,
            Some(DescriptorKind::Sampler),
        ]);
        let operations = [HostHeapOperation {
            sampler: true,
            nonuniform: true,
            bounded: true,
            props: (0, 0),
        }];
        let plan = LegacySamplerOperationPlan::build(&sampler_map, &operations).unwrap();

        // The sampler namespace has five source slots regardless of how many
        // slots the separate resource heap happens to contain.
        assert_eq!(plan.source_count, 5);
        assert_eq!(plan.words.len(), 5);
        assert!(plan.is_well_formed(&operations));
    }

    #[test]
    fn sampler_operation_plan_rejects_a_resource_descriptor_map() {
        use super::{DescriptorKind, LegacyDescriptorMap, LegacySamplerOperationPlan};
        use victory_shader::emit::HostHeapOperation;

        let resource_map = LegacyDescriptorMap::new(&[
            Some(DescriptorKind::Sampler),
            Some(DescriptorKind::Srv),
            None,
        ]);
        let operations = [HostHeapOperation {
            sampler: true,
            nonuniform: true,
            bounded: true,
            props: (0, 0),
        }];

        // Even though the dense words could encode the sampler slot, the
        // map came from the wrong heap namespace and must not be accepted.
        assert!(LegacySamplerOperationPlan::build(&resource_map, &operations).is_none());
    }

    #[test]
    fn sampler_operation_plan_rejects_remap_targets_outside_native_heap() {
        use super::{DescriptorKind, LegacyDescriptorMap, LegacySamplerOperationPlan};
        use victory_shader::emit::HostHeapOperation;

        let mut map = LegacyDescriptorMap::new(&[
            Some(DescriptorKind::Sampler),
            Some(DescriptorKind::Sampler),
        ]);
        let operations = [HostHeapOperation {
            sampler: true,
            nonuniform: false,
            bounded: true,
            props: (0, 0),
        }];

        // The complete three-entry range (null plus two samplers) accepts
        // the generated class-local indices before we simulate truncation.
        assert!(LegacySamplerOperationPlan::build(&map, &operations).is_some());

        // The first populated sampler is assigned class-local index one.
        // If the captured native range is truncated to its null descriptor,
        // planning must reject that now-out-of-range remap target.
        map.counts[3] = 1;
        assert!(LegacySamplerOperationPlan::build(&map, &operations).is_none());

        map.counts[3] = 0;
        assert!(LegacySamplerOperationPlan::build(&map, &operations).is_none());
    }

    #[test]
    fn paired_sampler_generation_requires_exact_resource_identity_and_matching_table() {
        use super::legacy_sampler_pair_is_well_formed as valid;
        let good = (7usize, 11u64, 9usize, 13u64, Some((7usize, 11u64)), 0x1000u64, 64u32, 64u32);
        assert!(valid(good.0, good.1, good.2, good.3, good.4, good.5, good.6, good.7));
        assert!(!valid(0, good.1, good.2, good.3, good.4, good.5, good.6, good.7));
        assert!(!valid(good.0, 0, good.2, good.3, good.4, good.5, good.6, good.7));
        assert!(!valid(good.0, good.1, good.2, 0, good.4, good.5, good.6, good.7));
        assert!(!valid(good.0, good.1, good.2, good.3, Some((7, 10)), good.5, good.6, good.7));
        assert!(!valid(good.0, good.1, good.2, good.3, None, good.5, good.6, good.7));
        assert!(!valid(good.0, good.1, good.2, good.3, good.4, 0, good.6, good.7));
        assert!(!valid(good.0, good.1, good.2, good.3, good.4, good.5, 0, 0));
        assert!(!valid(good.0, good.1, good.2, good.3, good.4, good.5, 2049, 2049));
        assert!(!valid(good.0, good.1, good.2, good.3, good.4, good.5, 64, 63));
        assert!(!valid(good.0, good.1, good.0, good.3, good.4, good.5, good.6, good.7));
    }

    use super::{DescriptorKind as K, LegacyDescriptorMap};
    use crate::descriptor::View;

    #[test]
    fn dxil_resource_props_map_only_supported_legacy_descriptor_classes() {
        use super::DescriptorKind;

        assert_eq!(DescriptorKind::from_dxil_resource_props(13), Some(DescriptorKind::Cbv));
        assert_eq!(DescriptorKind::from_dxil_resource_props(11), Some(DescriptorKind::Srv));
        assert_eq!(DescriptorKind::from_dxil_resource_props(0x100B), Some(DescriptorKind::Uav));
        assert_eq!(DescriptorKind::from_dxil_resource_props(0), None);
        assert_eq!(DescriptorKind::from_dxil_resource_props(12), None);
        assert_eq!(DescriptorKind::from_dxil_resource_props(0x100D), None);
    }

    #[test]
    fn inventory_derives_contract_classes_and_rejects_conflicting_raw_twins() {
        use super::{DescriptorKind, LegacyHeapOperationInventory};
        use victory_shader::emit::HostHeapOperation;

        let operation = HostHeapOperation {
            sampler: false,
            nonuniform: true,
            bounded: true,
            props: (11, 0),
        };
        let inventory = LegacyHeapOperationInventory::from_signatures([super::LegacyHeapOperationSignature {
            sampler: false,
            nonuniform: true,
            bounded: true,
            props: (11, 0),
        }]).unwrap();
        let hints = inventory.checked_contract_hints(&[operation], &[true], &[victory_shader::emit::HeapOperationAccess::Buffer]).unwrap();
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].kind, DescriptorKind::Srv);
        assert!(hints[0].raw_twin);

        let source = victory_shader::emit::HostHeapOperationSource {
            operation_index: 0,
            operation,
            access: victory_shader::emit::HeapOperationAccess::Buffer,
            raw_twin: true,
            site: (0, 0),
            source: victory_shader::resource::Source::Loaded {
                load: (0, 0),
                first: 0,
            },
        };
        let derived = inventory.checked_contract_hints_from_sources(
            &[operation],
            &[source.clone()],
        ).unwrap();
        assert_eq!(derived, hints);
        let conflicting = victory_shader::emit::HostHeapOperationSource {
            access: victory_shader::emit::HeapOperationAccess::Image,
            ..source
        };
        assert!(inventory.checked_contract_hints_from_sources(
            &[operation],
            &[conflicting],
            &[true],
        ).is_none());

        assert!(inventory.checked_contract_hints(&[operation], &[], &[]).is_none());
        assert!(inventory.checked_contract_hints(&[operation], &[false, true], &[victory_shader::emit::HeapOperationAccess::Buffer]).is_none());

        let unknown = HostHeapOperation { props: (0xFFFF, 0), ..operation };
        let unknown_inventory = LegacyHeapOperationInventory::from_signatures([
            super::LegacyHeapOperationSignature {
                sampler: false,
                nonuniform: true,
                bounded: true,
                props: (0xFFFF, 0),
            }
        ]).unwrap();
        assert!(unknown_inventory.checked_contract_hints(&[unknown], &[false], &[victory_shader::emit::HeapOperationAccess::Image]).is_none());

        let repeated = [operation, operation];
        let repeated_inventory = LegacyHeapOperationInventory::from_signatures(
            repeated.iter().map(|op| super::LegacyHeapOperationSignature {
                sampler: op.sampler,
                nonuniform: op.nonuniform,
                bounded: op.bounded,
                props: op.props,
            })
        ).unwrap();
        assert!(repeated_inventory.checked_contract_hints(&repeated, &[false, true], &[victory_shader::emit::HeapOperationAccess::Image, victory_shader::emit::HeapOperationAccess::Buffer]).is_none());
    }

    #[test]
    fn uniform_contract_resolution_requires_complete_homogeneous_shapes() {
        use super::{
            DescriptorKind, LegacyDescriptorShape, LegacyHeapOperationSignature,
            LegacyOperationContractHint,
        };
        use victory_shader::emit::HostHeapOperation;

        let signature = LegacyHeapOperationSignature {
            sampler: false,
            nonuniform: false,
            bounded: true,
            props: (11, 0),
        };
        let operation = HostHeapOperation {
            sampler: signature.sampler,
            nonuniform: signature.nonuniform,
            bounded: signature.bounded,
            props: signature.props,
        };
        let shape = LegacyDescriptorShape {
            format: Some(28),
            dimension: Some(4),
            buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let map = LegacyDescriptorMap::new(&[
            Some(DescriptorKind::Srv),
            Some(DescriptorKind::Srv),
            Some(DescriptorKind::Uav),
        ]);
        let shapes = vec![Some(shape), Some(shape), None];
        let raw_shapes = vec![None; 3];
        let hints = [LegacyOperationContractHint {
            signature,
            kind: DescriptorKind::Srv,
            access: victory_shader::emit::HeapOperationAccess::Image,
            raw_twin: false,
        }];
        let contracts = map.checked_uniform_operation_contracts(
            &shapes, &raw_shapes, &[operation], &hints,
        ).unwrap();
        assert_eq!(contracts[0].1.shape, shape);

        // Caller hints may refine shape selection but cannot relabel an SRV
        // shader operation as a CBV or UAV.
        let mismatched_class = [LegacyOperationContractHint {
            signature,
            kind: DescriptorKind::Uav,
            access: victory_shader::emit::HeapOperationAccess::Image,
            raw_twin: false,
        }];
        assert!(map.checked_uniform_operation_contracts(
            &shapes, &raw_shapes, &[operation], &mismatched_class,
        ).is_none());

        let other = LegacyDescriptorShape {
            format: Some(10),
            dimension: Some(4),
            buffer: false,
            descriptor_words: Some([10, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };

        // The access family is not enough to choose between two texture
        // formats, even when both are image views with the same dimension.
        // Until the consuming shader operation supplies a stronger contract,
        // do not pick whichever descriptor happens to appear first.
        let mixed_image_shapes = vec![Some(shape), Some(other)];
        assert!(mixed_map.checked_uniform_operation_contracts(
            &mixed_image_shapes, &[None, None], &[operation], &hints,
        ).is_none());
        // A buffer and an image can share the same SRV class. The recorded
        // consuming instruction narrows the candidate family, but dimensions
        // and formats must still be homogeneous within that family.
        let buffer = LegacyDescriptorShape {
            format: Some(39),
            dimension: Some(1),
            buffer: true,
            descriptor_words: Some([39, 1, 5768, 0, 0, 1, 0, 1, 0, 0]),
        };
        let mixed_map = LegacyDescriptorMap::new(&[
            Some(DescriptorKind::Srv),
            Some(DescriptorKind::Srv),
        ]);
        let mixed = vec![Some(buffer), Some(shape)];
        let image_contract = mixed_map.checked_uniform_operation_contracts(
            &mixed, &[None, None], &[operation], &hints,
        ).unwrap();
        assert_eq!(image_contract[0].1.shape, shape);
        let buffer_hints = [LegacyOperationContractHint {
            signature,
            kind: DescriptorKind::Srv,
            access: victory_shader::emit::HeapOperationAccess::Buffer,
            raw_twin: false,
        }];
        let buffer_contract = mixed_map.checked_uniform_operation_contracts(
            &mixed, &[None, None], &[operation], &buffer_hints,
        ).unwrap();
        assert_eq!(buffer_contract[0].1.shape, buffer);

        let incomplete = vec![Some(shape), None, None];
        assert!(map.checked_uniform_operation_contracts(
            &incomplete, &raw_shapes, &[operation], &hints,
        ).is_none());
    }

    #[test]
    fn raw_twin_contract_requires_the_canonical_raw_srv_shape() {
        use super::{
            DescriptorKind, LegacyDescriptorShape, LegacyHeapOperationSignature,
            LegacyOperationContractHint,
        };
        use victory_shader::emit::HostHeapOperation;

        let signature = LegacyHeapOperationSignature {
            sampler: false,
            nonuniform: true,
            bounded: true,
            props: (11, 0),
        };
        let operation = HostHeapOperation {
            sampler: false,
            nonuniform: true,
            bounded: true,
            props: (11, 0),
        };
        let map = LegacyDescriptorMap::new_with_raw_twins(
            &[Some(DescriptorKind::Srv), Some(DescriptorKind::Uav)],
            &[true, false],
        );
        let shapes = vec![None, None];
        let raw_shapes = vec![Some(LegacyDescriptorShape::raw_buffer()), None];
        let hints = [LegacyOperationContractHint {
            signature,
            kind: DescriptorKind::Srv,
            access: victory_shader::emit::HeapOperationAccess::Buffer,
            raw_twin: true,
        }];
        let contracts = map.checked_uniform_operation_contracts(
            &shapes, &raw_shapes, &[operation], &hints,
        ).unwrap();
        assert_eq!(contracts[0].1.shape, LegacyDescriptorShape::raw_buffer());

        let wrong = LegacyDescriptorShape { format: Some(28), ..LegacyDescriptorShape::raw_buffer() };
        assert!(map.checked_uniform_operation_contracts(
            &shapes, &[Some(wrong), None], &[operation], &hints,
        ).is_none());
    }

    #[test]
    fn shader_binding_plan_requires_source_provenance() {
        use super::{
            DescriptorKind, LegacyDescriptorShape, LegacyHeapOperationInventory,
            LegacyHeapOperationSignature, LegacyOperationRemapRequest,
        };
        use victory_shader::emit::{HostHeapOperation, HostHeapOperationSource};

        let signature = LegacyHeapOperationSignature {
            sampler: false,
            nonuniform: false,
            bounded: false,
            props: (11, 0),
        };
        let operation = HostHeapOperation {
            sampler: signature.sampler,
            nonuniform: signature.nonuniform,
            bounded: signature.bounded,
            props: signature.props,
        };
        let source = HostHeapOperationSource {
            operation_index: 0,
            operation,
            access: victory_shader::emit::HeapOperationAccess::Image,
            raw_twin: false,
            site: (0, 0),
            source: victory_shader::resource::Source::Loaded {
                load: (0, 0),
                first: 0,
            },
        };
        let shape = LegacyDescriptorShape {
            format: Some(28),
            dimension: Some(4),
            buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let request = LegacyOperationRemapRequest {
            kind: DescriptorKind::Srv,
            shape,
            raw_twin: false,
        };
        let inventory = LegacyHeapOperationInventory::from_signatures([signature]).unwrap();
        let contracts = [(signature, request)];
        let plan = inventory
            .checked_shader_binding_plan(&[operation], &[source.clone()], &contracts)
            .unwrap();
        assert_eq!(plan.binding.operation_to_remap, vec![Some(0)]);
        assert_eq!(plan.sources.len(), 1);
        assert!(inventory
            .checked_shader_binding_plan(&[operation], &[], &contracts)
            .is_none());
    }

    #[test]
    fn shader_operation_sources_require_matching_complete_provenance() {
        use super::checked_shader_operation_sources;
        use victory_shader::emit::{HostHeapOperation, HostHeapOperationSource};

        let operation = HostHeapOperation {
            sampler: false,
            nonuniform: true,
            bounded: false,
            props: (11, 0),
        };
        let source = HostHeapOperationSource {
            operation_index: 0,
            operation,
            access: victory_shader::emit::HeapOperationAccess::Image,
            raw_twin: false,
            site: (3, 7),
            source: victory_shader::resource::Source::Loaded {
                load: (2, 4),
                first: 1,
            },
        };
        assert!(checked_shader_operation_sources(&[operation], &[source.clone()]).is_some());

        let stale = HostHeapOperationSource { operation_index: 1, ..source.clone() };
        assert!(checked_shader_operation_sources(&[operation], &[stale]).is_none());

        let mismatched = HostHeapOperationSource {
            operation: HostHeapOperation { props: (11, 1), ..operation },
            ..source.clone()
        };
        assert!(checked_shader_operation_sources(&[operation], &[mismatched]).is_none());

        let conflicting_access = HostHeapOperationSource {
            access: victory_shader::emit::HeapOperationAccess::Buffer,
            ..source.clone()
        };
        assert!(checked_shader_operation_sources(
            &[operation],
            &[source.clone(), conflicting_access],
        ).is_none());

        let empty = HostHeapOperationSource {
            source: victory_shader::resource::Source::Constant(Vec::new()),
            ..source.clone()
        };
        assert!(checked_shader_operation_sources(&[operation], &[empty]).is_none());

        assert!(checked_shader_operation_sources(&[operation], &[]).is_none());
        assert!(checked_shader_operation_sources(&[], &[source]).is_none());
    }

    #[test]
    fn pipeline_heap_operations_rebase_and_restore_stage_provenance() {
        use super::LegacyPipelineHeapOperations;
        use victory_shader::emit::{HostHeapOperation, HostHeapOperationSource};
        use victory_shader::resource::Source;

        let operation = HostHeapOperation {
            sampler: false,
            nonuniform: true,
            bounded: false,
            props: (11, 0),
        };
        let source = HostHeapOperationSource {
            operation_index: 0,
            operation,
            access: victory_shader::emit::HeapOperationAccess::Image,
            raw_twin: false,
            site: (1, 2),
            source: Source::Loaded { load: (3, 4), first: 0 },
        };
        let stage_a_ops = [operation];
        let stage_a_sources = [source.clone()];
        let stage_b_ops = [operation, operation];
        let stage_b_sources = [
            source.clone(),
            HostHeapOperationSource { operation_index: 1, site: (5, 6), ..source.clone() },
        ];
        let stages = [
            (&stage_a_ops[..], &stage_a_sources[..]),
            (&stage_b_ops[..], &stage_b_sources[..]),
        ];
        let merged = LegacyPipelineHeapOperations::from_stages(&stages).unwrap();
        assert_eq!(merged.operations.len(), 3);
        assert_eq!(merged.stage_ranges, vec![0..1, 1..3]);
        assert_eq!(merged.sources.iter().map(|s| s.operation_index).collect::<Vec<_>>(), vec![0, 1, 2]);

        let (a_ops, a_sources) = merged.stage(0).unwrap();
        assert_eq!(a_ops.len(), 1);
        assert_eq!(a_sources.iter().map(|s| s.operation_index).collect::<Vec<_>>(), vec![0]);
        let (b_ops, b_sources) = merged.stage(1).unwrap();
        assert_eq!(b_ops.len(), 2);
        assert_eq!(b_sources.iter().map(|s| s.operation_index).collect::<Vec<_>>(), vec![0, 1]);
    }

    #[test]
    fn pipeline_heap_operations_reject_missing_or_mismatched_stage_provenance() {
        use super::LegacyPipelineHeapOperations;
        use victory_shader::emit::{HostHeapOperation, HostHeapOperationSource};
        use victory_shader::resource::Source;

        let operation = HostHeapOperation {
            sampler: false,
            nonuniform: false,
            bounded: false,
            props: (11, 0),
        };
        let source = HostHeapOperationSource {
            operation_index: 0,
            operation,
            access: victory_shader::emit::HeapOperationAccess::Image,
            site: (0, 0),
            source: Source::Loaded { load: (0, 0), first: 0 },
        };
        assert!(LegacyPipelineHeapOperations::from_stages(&[
            (&[operation][..], &[][..]),
        ]).is_none());
        let stale = HostHeapOperationSource {
            operation: HostHeapOperation { props: (13, 0), ..operation },
            ..source.clone()
        };
        assert!(LegacyPipelineHeapOperations::from_stages(&[
            (&[operation][..], &[stale][..]),
        ]).is_none());
        assert!(LegacyPipelineHeapOperations::from_stages(&[
            (&[][..], &[][..]),
        ]).is_none());
    }

    #[test]
    fn canonical_raw_srv_shape_sets_the_d3d12_raw_buffer_flag() {
        let words = LegacyDescriptorShape::raw_buffer().descriptor_words.unwrap();
        assert_eq!(words[0], 39);
        assert_eq!(words[1], 1);
        assert_eq!(words[2], 5768);
        assert_eq!(words[5], 1);
        assert_eq!(words[7], 1);
    }

    #[test]
    fn resource_ranges_share_one_heap_without_overlapping() {
        use super::LegacyResourceHeapLayout;

        let map = LegacyDescriptorMap::new(&[
            Some(K::Srv),
            Some(K::Cbv),
            Some(K::Uav),
            Some(K::Srv),
        ]);
        let layout = LegacyResourceHeapLayout::new(map.range_counts()).unwrap();

        assert_eq!(layout.base(K::Cbv), Some(0));
        assert_eq!(layout.base(K::Srv), Some(2));
        assert_eq!(layout.base(K::Uav), Some(5));
        assert_eq!(layout.base(K::Sampler), None);
        assert_eq!(layout.heap_index(K::Cbv, 0), Some(0));
        assert_eq!(layout.heap_index(K::Cbv, 2), None);
        assert_eq!(layout.heap_index(K::Srv, 1), Some(3));
        assert_eq!(layout.heap_index(K::Uav, 1), Some(6));
        assert_eq!(layout.heap_index(K::Sampler, 0), None);
        assert_eq!(layout.total(), 7);
    }

    #[test]
    fn resource_shapes_reject_invalid_d3d12_view_dimensions() {
        use super::{DescriptorKind as K, LegacyDescriptorShape as S};

        let map = LegacyDescriptorMap::new(&[Some(K::Srv), Some(K::Uav)]);
        let valid_words = Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]);
        let valid_srv = S { format: Some(28), dimension: Some(4), buffer: false, descriptor_words: valid_words };
        let invalid_srv = S { dimension: Some(99), ..valid_srv };
        let valid_uav = S { format: Some(28), dimension: Some(4), buffer: false, descriptor_words: valid_words };
        let invalid_uav = S { dimension: Some(6), ..valid_uav };

        assert!(map.checked_resource_shapes(&[Some(valid_srv), Some(valid_uav)], &[None, None]).is_some());
        assert!(map.checked_resource_shapes(
            &[Some(S { descriptor_words: None, ..valid_srv }), Some(valid_uav)],
            &[None, None],
        ).is_none());
        assert!(map.checked_resource_shapes(&[Some(invalid_srv), Some(valid_uav)], &[None, None]).is_none());
        assert!(map.checked_resource_shapes(&[Some(valid_srv), Some(invalid_uav)], &[None, None]).is_none());
        assert!(map.checked_resource_shapes(
            &[Some(S { buffer: true, ..valid_srv }), Some(valid_uav)],
            &[None, None],
        ).is_none());
    }

    #[test]
    fn raw_twin_shape_is_independent_of_original_cbv_shape() {
        let original = super::LegacyDescriptorShape {
            format: None,
            dimension: None,
            buffer: true,
            ..Default::default()
        };
        let raw = super::LegacyDescriptorShape::raw_buffer();
        assert_ne!(original, raw);
        assert_eq!(raw.format, Some(39));
        assert_eq!(raw.dimension, Some(1));
        assert!(raw.buffer);
    }

    #[test]
    fn descriptor_shape_preserves_buffer_and_texture_view_metadata() {
        let buffer = super::LegacyDescriptorShape::from_view(
            &super::View::Shader(0, Some([39, 1, 0, 0, 0, 0, 0, 0, 0, 0])),
        );
        assert!(buffer.buffer);
        assert_eq!(buffer.format, Some(39));
        assert_eq!(buffer.dimension, Some(1));
        assert_eq!(buffer.descriptor_words, Some([39, 1, 0, 0, 0, 0, 0, 0, 0, 0]));

        let texture = super::LegacyDescriptorShape::from_view(
            &super::View::Shader(usize::MAX, Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0])),
        );
        assert!(!texture.buffer);
        assert_eq!(texture.format, Some(28));
        assert_eq!(texture.dimension, Some(4));
        assert_eq!(texture.descriptor_words, Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]));

        let unknown = super::LegacyDescriptorShape::from_view(
            &super::View::Shader(usize::MAX, None),
        );
        assert_eq!(unknown.format, None);
        assert_eq!(unknown.dimension, None);
        assert_eq!(unknown.descriptor_words, None);
        assert!(!unknown.buffer);
    }

    #[test]
    fn checked_resource_generation_plan_joins_shapes_and_bounded_copy_sources() {
        use super::{LegacyDescriptorShape as S, LegacyResourceGenerationPlan};

        let map = LegacyDescriptorMap::new_with_raw_twins(
            &[Some(K::Cbv), Some(K::Srv), Some(K::Uav)],
            &[true, false, false],
        );
        let shapes = [
            Some(S { format: None, dimension: None, buffer: true, ..Default::default() }),
            Some(S { format: Some(28), dimension: Some(4), buffer: false, descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]) }),
            Some(S { format: Some(42), dimension: Some(1), buffer: true, descriptor_words: Some([42, 1, 0, 0, 0, 0, 0, 0, 0, 0]) }),
        ];
        let raw_shapes = [Some(S::raw_buffer()), None, None];
        let plan: LegacyResourceGenerationPlan = map
            .checked_resource_generation_plan(&shapes, &raw_shapes, Some(8), 12)
            .unwrap();

        assert_eq!(plan.entries.len(), 4);
        assert_eq!(plan.layout.total(), 7);
        assert!(plan.entries.iter().any(|entry| {
            entry.copy.raw_twin
                && entry.copy.kind == K::Srv
                && entry.source_heap_index == 8
                && entry.destination_heap_index == entry.copy.destination_index
                && entry.shape == S::raw_buffer()
        }));
        assert!(map.checked_resource_generation_plan(&shapes, &raw_shapes, None, 12).is_none());
        assert!(map.checked_resource_generation_plan(&shapes, &raw_shapes, Some(8), 10).is_none());

        let mut incomplete = shapes;
        incomplete[1] = None;
        assert!(map.checked_resource_generation_plan(&incomplete, &raw_shapes, Some(8), 12).is_none());
    }

    #[test]
    fn combined_resource_copy_plan_uses_disjoint_heap_offsets_and_keeps_raw_twins() {
        use super::LegacyResourceHeapLayout;

        let map = LegacyDescriptorMap::new_with_raw_twins(
            &[Some(K::Srv), Some(K::Cbv), Some(K::Uav), Some(K::Srv)],
            &[true, false, false, true],
        );
        let layout = LegacyResourceHeapLayout::new(map.range_counts()).unwrap();
        let copies = map.resource_copy_plan(layout, Some(8), 12).unwrap();
        let destinations = copies.iter().map(|(copy, _)| copy.destination_index).collect::<Vec<_>>();
        let sources = copies.iter().map(|(_, source)| *source).collect::<Vec<_>>();
        assert_eq!(destinations, vec![1, 3, 4, 5, 6, 8]);
        assert_eq!(sources, vec![1, 0, 3, 8, 11, 2]);
        assert!(copies.iter().all(|(copy, _)| copy.kind != K::Sampler));

        assert!(map.resource_copy_plan(layout, None, 12).is_none());
        assert!(map.resource_copy_plan(layout, Some(8), 10).is_none());
    }

    #[test]
    fn resource_shape_plan_requires_complete_matching_metadata() {
        let map = LegacyDescriptorMap::new_with_raw_twins(
            &[Some(K::Cbv), Some(K::Srv), Some(K::Uav)],
            &[true, false, false],
        );
        let shapes = [
            Some(super::LegacyDescriptorShape { format: None, dimension: None, buffer: true, ..Default::default() }),
            Some(super::LegacyDescriptorShape { format: Some(28), dimension: Some(4), buffer: false, descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]) }),
            Some(super::LegacyDescriptorShape { format: Some(42), dimension: Some(1), buffer: true, descriptor_words: Some([42, 1, 0, 0, 0, 0, 0, 0, 0, 0]) }),
        ];
        let raw_shapes = [Some(super::LegacyDescriptorShape::raw_buffer()), None, None];
        let plan = map.checked_resource_shapes(&shapes, &raw_shapes).unwrap();
        assert_eq!(plan.len(), 4);
        assert!(plan.iter().any(|(copy, shape)| copy.raw_twin && *shape == super::LegacyDescriptorShape::raw_buffer()));

        let mut missing = shapes;
        missing[1] = None;
        assert!(map.checked_resource_shapes(&missing, &raw_shapes).is_none());
        let mut unknown_dimension = shapes;
        unknown_dimension[2] = Some(super::LegacyDescriptorShape { format: Some(42), dimension: None, buffer: true, ..Default::default() });
        assert!(map.checked_resource_shapes(&unknown_dimension, &raw_shapes).is_none());
        let mut wrong_raw = raw_shapes;
        wrong_raw[0] = Some(shapes[0].unwrap());
        assert!(map.checked_resource_shapes(&shapes, &wrong_raw).is_none());
    }

    #[test]
    fn typed_null_plan_deduplicates_exact_shapes_and_separates_dimensions() {
        use super::LegacyDescriptorShape as Shape;

        let map = LegacyDescriptorMap::new(&[
            Some(K::Srv), Some(K::Srv), Some(K::Srv), Some(K::Uav),
        ]);
        let texture_2d = Shape {
            format: Some(28), dimension: Some(4), buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let texture_array = Shape {
            format: Some(28), dimension: Some(5), buffer: false,
            descriptor_words: Some([28, 5, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let buffer_uav = Shape {
            format: Some(42), dimension: Some(1), buffer: true,
            descriptor_words: Some([42, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        };
        let shapes = [Some(texture_2d), Some(texture_2d), Some(texture_array), Some(buffer_uav)];
        let raw = [None; 4];
        let plan = map.checked_typed_null_plan(&shapes, &raw).unwrap();

        assert_eq!(plan.entries.len(), 3);
        assert_eq!(plan.resolve(K::Srv, texture_2d), Some(4));
        assert_eq!(plan.resolve(K::Srv, texture_array), Some(5));
        assert_eq!(plan.resolve(K::Srv, buffer_uav), None);
        assert_eq!(plan.resolve(K::Uav, buffer_uav), Some(2));
        assert_eq!(plan.range_counts(), [1, 6, 3, 1]);
    }

    #[test]
    fn heap_operation_inventory_deduplicates_and_preserves_first_use_order() {
        use super::{LegacyHeapOperationInventory, LegacyHeapOperationSignature as Sig};
        let resource = Sig { sampler: false, nonuniform: true, bounded: false, props: (11, 0) };
        let sampler = Sig { sampler: true, nonuniform: false, bounded: false, props: (14, 0) };
        let bounded = Sig { bounded: true, ..resource };
        let inventory = LegacyHeapOperationInventory::from_signatures(
            [resource, sampler, resource, bounded]
        ).unwrap();
        assert_eq!(inventory.entries, vec![resource, sampler, bounded]);
        assert_eq!(inventory.resource_count, 2);
        assert_eq!(inventory.sampler_count, 1);
        assert_eq!(inventory.operation_index(sampler), Some(1));
        assert_eq!(inventory.get(2), Some(bounded));
        assert_eq!(inventory.get(3), None);
    }

    #[test]
    fn heap_operation_inventory_keeps_props_verbatim_and_checks_count_overflow() {
        use super::{LegacyHeapOperationInventory, LegacyHeapOperationSignature as Sig};
        let a = Sig { sampler: false, nonuniform: false, bounded: false, props: (11, 0) };
        let b = Sig { props: (11, 1), ..a };
        let inventory = LegacyHeapOperationInventory::from_signatures([a, b]).unwrap();
        assert_eq!(inventory.entries, vec![a, b]);
        assert_eq!(inventory.resource_count, 2);
    }

    #[test]
    fn operation_mapping_routes_missing_wrong_class_and_wrong_shape_to_typed_null() {
        use super::LegacyDescriptorShape as Shape;

        let map = LegacyDescriptorMap::new_with_raw_twins(
            &[Some(K::Srv), Some(K::Uav), None, Some(K::Srv)],
            &[true, false, false, true],
        );
        let tex2d = Shape {
            format: Some(28), dimension: Some(4), buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let tex_array = Shape {
            format: Some(28), dimension: Some(5), buffer: false,
            descriptor_words: Some([28, 5, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let raw = Shape::raw_buffer();
        let shapes = [Some(tex2d), Some(Shape {
            format: Some(42), dimension: Some(1), buffer: true,
            descriptor_words: Some([42, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        }), None, Some(tex_array)];
        let raw_shapes = [Some(raw), None, None, Some(raw)];
        let nulls = map.checked_typed_null_plan_with_requirements(
            &shapes, &raw_shapes, &[(K::Srv, tex2d)]
        ).unwrap();

        let words = map.checked_operation_mapping_words(
            K::Srv, tex2d, false, &shapes, &raw_shapes, &nulls
        ).unwrap();
        let null_tex2d = nulls.resolve(K::Srv, tex2d).unwrap();
        assert_eq!(words, vec![map.resolve(0, K::Srv), null_tex2d, null_tex2d, null_tex2d]);

        let raw_words = map.checked_operation_mapping_words(
            K::Srv, raw, true, &shapes, &raw_shapes, &nulls
        ).unwrap();
        let null_raw = nulls.resolve(K::Srv, raw).unwrap();
        assert_eq!(raw_words, vec![map.resolve_raw_twin(0), null_raw, null_raw, map.resolve_raw_twin(3)]);
    }

    #[test]
    fn packed_operation_remap_plan_shares_identical_contracts_and_bounds_indices() {
        use super::{LegacyDescriptorShape as Shape, LegacyOperationRemapPlan, LegacyOperationRemapRequest};

        let map = LegacyDescriptorMap::new(&[Some(K::Srv), None]);
        let shape = Shape {
            format: Some(28), dimension: Some(4), buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let shapes = [Some(shape), None];
        let raw = [None, None];
        let nulls = map.checked_typed_null_plan_with_requirements(
            &shapes, &raw, &[(K::Srv, shape)]
        ).unwrap();
        let request = LegacyOperationRemapRequest { kind: K::Srv, shape, raw_twin: false };
        let plan = LegacyOperationRemapPlan::build(
            &map, &shapes, &raw, &nulls, &[request, request]
        ).unwrap();

        assert_eq!(plan.entries.len(), 1);
        assert_eq!(plan.words.len(), 2);
        assert_eq!(plan.operation_index(request), Some(0));
        assert_eq!(plan.resolve(0, 0), Some(map.resolve(0, K::Srv)));
        assert!(plan.is_well_formed());
        assert_eq!(plan.resolve(0, 1), Some(nulls.resolve(K::Srv, shape).unwrap()));
        assert_eq!(plan.resolve(1, 0), None);
        assert_eq!(plan.resolve(0, 2), None);
        assert_eq!(plan.word_index(0, 1), Some(1));
        assert_eq!(plan.word_index(0, u32::MAX), None);
    }

    #[test]
    fn packed_operation_remap_plan_detects_truncated_and_duplicate_slices() {
        use super::{
            LegacyDescriptorShape as Shape, LegacyOperationRemapPlan,
            LegacyOperationRemapRequest,
        };

        let map = LegacyDescriptorMap::new(&[Some(K::Srv), None]);
        let shape = Shape {
            format: Some(28),
            dimension: Some(4),
            buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let shapes = [Some(shape), None];
        let raw = [None, None];
        let nulls = map.checked_typed_null_plan_with_requirements(
            &shapes, &raw, &[(K::Srv, shape)],
        ).unwrap();
        let request = LegacyOperationRemapRequest {
            kind: K::Srv,
            shape,
            raw_twin: false,
        };
        let mut plan = LegacyOperationRemapPlan::build(
            &map, &shapes, &raw, &nulls, &[request],
        ).unwrap();
        assert!(plan.is_well_formed());

        plan.words.pop();
        assert!(!plan.is_well_formed());
        assert_eq!(plan.word_index(0, 1), None);

        let mut duplicate = LegacyOperationRemapPlan::build(
            &map, &shapes, &raw, &nulls, &[request],
        ).unwrap();
        duplicate.entries.push(duplicate.entries[0]);
        assert!(!duplicate.is_well_formed());
    }

    #[test]
    fn packed_operation_remap_plan_rejects_size_mismatch_and_invalid_request() {
        use super::{LegacyDescriptorShape as Shape, LegacyOperationRemapPlan, LegacyOperationRemapRequest};

        let map = LegacyDescriptorMap::new(&[Some(K::Srv)]);
        let shape = Shape {
            format: Some(28), dimension: Some(4), buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let shapes = [Some(shape)];
        let raw = [None];
        let nulls = map.checked_typed_null_plan(&shapes, &raw).unwrap();
        let bad = LegacyOperationRemapRequest { kind: K::Uav, shape, raw_twin: false };
        assert!(LegacyOperationRemapPlan::build(&map, &[], &raw, &nulls, &[]).is_none());
        assert!(LegacyOperationRemapPlan::build(&map, &shapes, &raw, &nulls, &[bad]).is_none());
    }

    #[test]
    fn operation_mapping_rejects_incomplete_metadata_or_missing_null_shape() {
        use super::LegacyDescriptorShape as Shape;

        let map = LegacyDescriptorMap::new(&[Some(K::Srv)]);
        let shape = Shape {
            format: Some(28), dimension: Some(4), buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let nulls = map.checked_typed_null_plan(&[Some(shape)], &[None]).unwrap();
        assert!(map.checked_operation_mapping_words(
            K::Srv, shape, false, &[], &[None], &nulls
        ).is_none());
        assert!(map.checked_operation_mapping_words(
            K::Uav, shape, false, &[Some(shape)], &[None], &nulls
        ).is_none());
        assert!(map.checked_operation_mapping_words(
            K::Sampler, shape, false, &[Some(shape)], &[None], &nulls
        ).is_none());
    }

    #[test]
    fn heap_operation_binding_plan_preserves_shader_ids_and_requires_explicit_shapes() {
        use super::{
            DescriptorKind as K, LegacyDescriptorShape as Shape,
            LegacyHeapOperationInventory, LegacyHeapOperationSignature as Sig,
            LegacyOperationRemapRequest,
        };
        use victory_shader::emit::HostHeapOperation;

        let operations = [
            HostHeapOperation { sampler: false, nonuniform: true, bounded: false, props: (11, 4) },
            HostHeapOperation { sampler: true, nonuniform: false, bounded: true, props: (0, 0) },
            HostHeapOperation { sampler: false, nonuniform: false, bounded: false, props: (11, 8) },
        ];
        let signatures = operations.iter().map(|op| Sig {
            sampler: op.sampler, nonuniform: op.nonuniform, bounded: op.bounded, props: op.props,
        });
        let inventory = LegacyHeapOperationInventory::from_signatures(signatures).unwrap();
        let srv = Shape {
            format: Some(28), dimension: Some(4), buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let uav = Shape {
            format: Some(42), dimension: Some(1), buffer: true,
            descriptor_words: Some([42, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        };
        let contracts = [
            (inventory.entries[0], LegacyOperationRemapRequest { kind: K::Srv, shape: srv, raw_twin: false }),
            (inventory.entries[2], LegacyOperationRemapRequest { kind: K::Uav, shape: uav, raw_twin: false }),
        ];
        let plan = inventory.checked_binding_plan(&operations, &contracts).unwrap();
        assert_eq!(plan.operation_to_remap, vec![Some(0), None, Some(1)]);
        assert_eq!(plan.requests, vec![contracts[0].1, contracts[1].1]);

        use super::{LegacyOperationRemapEntry, LegacyOperationRemapPlan};
        let packed = LegacyOperationRemapPlan {
            words: vec![0, 1, 2, 3, 4, 5, 6, 7],
            entries: vec![
                LegacyOperationRemapEntry { request: contracts[0].1, word_offset: 0 },
                LegacyOperationRemapEntry { request: contracts[1].1, word_offset: 4 },
            ],
            source_count: 4,
        };
        assert_eq!(plan.checked_word_offsets(&packed), Some(vec![Some(0), None, Some(4)]));
        let mismatched = LegacyOperationRemapPlan {
            entries: vec![LegacyOperationRemapEntry { request: contracts[1].1, word_offset: 0 }],
            ..packed.clone()
        };
        assert!(plan.checked_word_offsets(&mismatched).is_none());
        assert!(inventory.checked_binding_plan(&operations, &contracts[..1]).is_none());
    }

    #[test]
    fn raw_twin_operation_contract_requires_the_raw_srv_shape() {
        use super::{LegacyDescriptorShape as Shape, LegacyOperationRemapRequest};

        let map = LegacyDescriptorMap::new_with_raw_twins(&[Some(K::Cbv)], &[true]);
        let cbv = Shape { buffer: true, ..Shape::default() };
        let raw = Shape::raw_buffer();
        let nulls = map.checked_typed_null_plan(&[Some(cbv)], &[Some(raw)]).unwrap();

        assert!(map.checked_operation_mapping_words(
            K::Cbv, cbv, true, &[Some(cbv)], &[Some(raw)], &nulls,
        ).is_none());
        assert!(LegacyOperationRemapPlan::build(
            &map, &[Some(cbv)], &[Some(raw)], &nulls,
            &[LegacyOperationRemapRequest { kind: K::Cbv, shape: cbv, raw_twin: true }],
        ).is_none());
        assert!(map.checked_operation_mapping_words(
            K::Srv, cbv, true, &[Some(cbv)], &[Some(raw)], &nulls,
        ).is_none());
    }

    #[test]
    fn complete_shader_generation_plan_pairs_resource_layout_and_operation_remaps() {
        use super::{LegacyDescriptorShape as Shape, LegacyOperationRemapRequest};

        let map = LegacyDescriptorMap::new(&[Some(K::Srv), Some(K::Uav)]);
        let srv = Shape {
            format: Some(28), dimension: Some(4), buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let uav = Shape {
            format: Some(42), dimension: Some(1), buffer: true,
            descriptor_words: Some([42, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        };
        let requests = [
            LegacyOperationRemapRequest { kind: K::Srv, shape: srv, raw_twin: false },
            LegacyOperationRemapRequest { kind: K::Uav, shape: uav, raw_twin: false },
        ];
        let plan = map.checked_complete_shader_generation_plan(
            &[Some(srv), Some(uav)], &[None, None], None, 2, &requests,
        ).unwrap();

        assert_eq!(plan.resources.layout.count(K::Srv), Some(3));
        assert_eq!(plan.resources.layout.count(K::Uav), Some(3));
        assert_eq!(plan.remaps.entries.len(), 2);
        assert!(plan.remaps.is_well_formed());
        assert_eq!(plan.remaps.resolve(0, 0), Some(1));
        assert_eq!(plan.remaps.resolve(0, 1), Some(2));
        assert_eq!(plan.remaps.resolve(1, 0), Some(2));
        assert_eq!(plan.remaps.resolve(1, 1), Some(1));
        assert!(plan.resources.nulls.iter().any(|null| null.kind == K::Srv && null.shape == srv));
        assert!(plan.resources.nulls.iter().any(|null| null.kind == K::Uav && null.shape == uav));
    }

    #[test]
    fn typed_null_plan_includes_operation_shapes_not_present_in_source_heap() {
        use super::LegacyDescriptorShape as Shape;

        let map = LegacyDescriptorMap::new(&[Some(K::Srv)]);
        let source_shape = Shape {
            format: Some(28), dimension: Some(4), buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let operation_shape = Shape {
            format: Some(28), dimension: Some(5), buffer: false,
            descriptor_words: Some([28, 5, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let plan = map.checked_typed_null_plan_with_requirements(
            &[Some(source_shape)], &[None],
            &[(K::Srv, operation_shape)],
        ).unwrap();

        assert_eq!(plan.resolve(K::Srv, source_shape), Some(2));
        assert_eq!(plan.resolve(K::Srv, operation_shape), Some(3));
        assert_eq!(plan.range_counts(), [1, 4, 1, 1]);
    }

    #[test]
    fn typed_null_plan_rejects_invalid_operation_shape_requirements() {
        use super::LegacyDescriptorShape as Shape;

        let map = LegacyDescriptorMap::new(&[]);
        let invalid_srv = Shape {
            format: Some(28), dimension: Some(99), buffer: false,
            descriptor_words: Some([28, 99, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        assert!(map.checked_typed_null_plan_with_requirements(
            &[], &[], &[(K::Srv, invalid_srv)]
        ).is_none());
        assert!(map.checked_typed_null_plan_with_requirements(
            &[], &[], &[(K::Sampler, Shape::default())]
        ).is_none());
    }

    #[test]
    fn typed_null_plan_keeps_raw_twin_shape_distinct_from_original_view() {
        use super::LegacyDescriptorShape as Shape;

        let map = LegacyDescriptorMap::new_with_raw_twins(&[Some(K::Cbv)], &[true]);
        let cbv = Shape { buffer: true, ..Shape::default() };
        let raw = Shape::raw_buffer();
        let plan = map.checked_typed_null_plan(&[Some(cbv)], &[Some(raw)]).unwrap();

        assert_eq!(plan.entries.len(), 2);
        assert_eq!(plan.resolve(K::Cbv, cbv), Some(2));
        assert_eq!(plan.resolve(K::Srv, raw), Some(2));
        assert_eq!(plan.range_counts(), [3, 3, 1, 1]);
    }

    #[test]
    fn typed_descriptor_table_plan_uses_disjoint_final_heap_ranges() {
        use super::{LegacyDescriptorTablePlan, LegacyResourceHeapLayout};
        let layout = LegacyResourceHeapLayout::new([2, 4, 3, 1]).unwrap();
        let plan = LegacyDescriptorTablePlan::new(layout, [10, 11, 12]).unwrap();
        assert_eq!(plan.binding(K::Cbv).unwrap().heap_base, 0);
        assert_eq!(plan.binding(K::Srv).unwrap().heap_base, 2);
        assert_eq!(plan.binding(K::Uav).unwrap().heap_base, 6);
        assert_eq!(plan.binding(K::Srv).unwrap().descriptor_count, 4);
        assert_eq!(plan.binding(K::Sampler), None);
    }

    #[test]
    fn typed_descriptor_table_plan_rejects_existing_reserved_spaces() {
        use super::{LegacyDescriptorTablePlan, LegacyResourceHeapLayout};
        let layout = LegacyResourceHeapLayout::new([2, 4, 3, 1]).unwrap();
        assert!(LegacyDescriptorTablePlan::new_avoiding(
            layout, [10, 11, 12], &[0, 11, 20],
        ).is_none());
        assert!(LegacyDescriptorTablePlan::new_avoiding(
            layout, [10, 11, 12], &[0, 20],
        ).is_some());
    }

    #[test]
    fn typed_descriptor_table_plan_rejects_colliding_register_spaces() {
        use super::{LegacyDescriptorTablePlan, LegacyResourceHeapLayout};
        let layout = LegacyResourceHeapLayout::new([1, 1, 1, 1]).unwrap();
        assert!(LegacyDescriptorTablePlan::new(layout, [10, 10, 12]).is_none());
    }

    #[test]
    fn complete_generation_plan_places_copies_after_shape_null_reservations() {
        use super::{LegacyDescriptorShape as Shape, LegacyResourceHeapLayout};

        let map = LegacyDescriptorMap::new(&[Some(K::Srv), Some(K::Cbv), Some(K::Uav)]);
        let srv = Shape {
            format: Some(28), dimension: Some(4), buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let cbv = Shape { buffer: true, ..Shape::default() };
        let uav = Shape {
            format: Some(42), dimension: Some(1), buffer: true,
            descriptor_words: Some([42, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        };
        let shapes = [Some(srv), Some(cbv), Some(uav)];
        let raw = [None; 3];
        let required = [(K::Srv, Shape {
            format: Some(28), dimension: Some(5), buffer: false,
            descriptor_words: Some([28, 5, 0, 0, 0, 1, 0, 0, 0, 0]),
        })];
        let plan = map.checked_complete_resource_generation_plan(
            &shapes, &raw, None, 3, &required,
        ).unwrap();

        assert_eq!(plan.nulls.len(), 4);
        assert_eq!(plan.layout, LegacyResourceHeapLayout::new([3, 4, 3, 1]).unwrap());
        assert_eq!(
            plan.copies.iter().map(|entry| entry.destination_heap_index).collect::<Vec<_>>(),
            vec![1, 4, 8],
        );
        assert!(plan.copies.iter().all(|entry| {
            entry.destination_heap_index == entry.copy.destination_index
        }));
    }

    #[test]
    fn complete_generation_plan_rejects_incomplete_shapes_and_bad_sources() {
        let map = LegacyDescriptorMap::new(&[Some(K::Srv)]);
        let shape = super::LegacyDescriptorShape {
            format: Some(28), dimension: Some(4), buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        assert!(map.checked_complete_resource_generation_plan(
            &[None], &[None], None, 1, &[]
        ).is_none());
        assert!(map.checked_complete_resource_generation_plan(
            &[Some(shape)], &[None], None, 0, &[]
        ).is_none());
    }

    #[test]
    fn resource_heap_layout_rejects_counts_above_d3d12_limit() {
        use super::LegacyResourceHeapLayout;

        assert!(LegacyResourceHeapLayout::new([500_000, 500_000, 1, 1]).is_none());
        assert!(LegacyResourceHeapLayout::new([333_333, 333_333, 333_334, 1]).is_some());
        assert!(LegacyResourceHeapLayout::new([333_334, 333_333, 333_334, 1]).is_none());
    }

    #[test]
    fn resource_heap_layout_rejects_empty_ranges_and_overflow() {
        use super::LegacyResourceHeapLayout;

        assert!(LegacyResourceHeapLayout::new([1, 0, 1, 1]).is_none());
        assert!(LegacyResourceHeapLayout::new([u32::MAX, 1, 1, 1]).is_none());
        assert!(LegacyResourceHeapLayout::new([1, u32::MAX, 1, 1]).is_none());
        assert!(LegacyResourceHeapLayout::new([1, 1, u32::MAX, 1]).is_none());
    }

    #[test]
    fn classifies_every_title_view_record_by_its_declared_kind() {
        use super::kind_of_view;

        assert_eq!(kind_of_view(&View::Constant(0, 256)), K::Cbv);
        assert_eq!(kind_of_view(&View::Shader(0, None)), K::Srv);
        assert_eq!(kind_of_view(&View::Unordered(0, 0, None)), K::Uav);
        assert_eq!(kind_of_view(&View::Sampler([0; 13])), K::Sampler);
        assert_eq!(kind_of_view(&View::ConsoleSampler([0; 27])), K::Sampler);
        assert_eq!(kind_of_view(&View::Placed(false, [0; 14], [0; 16])), K::Srv);
        assert_eq!(kind_of_view(&View::Placed(true, [0; 14], [0; 16])), K::Uav);
    }

    #[test]
    fn maps_each_descriptor_class_into_its_own_compact_range() {
        let map = LegacyDescriptorMap::new(&[
            Some(K::Srv),
            Some(K::Cbv),
            Some(K::Uav),
            Some(K::Srv),
            Some(K::Cbv),
        ]);

        assert_eq!(map.resolve(0, K::Srv), 1);
        assert_eq!(map.resolve(1, K::Cbv), 1);
        assert_eq!(map.resolve(2, K::Uav), 1);
        assert_eq!(map.resolve(3, K::Srv), 2);
        assert_eq!(map.resolve(4, K::Cbv), 2);
        assert_eq!(map.range_counts(), [3, 3, 2, 1]);
        assert_eq!(map.source_count(), 5);
        assert_eq!(map.source_slot(K::Srv, 1), Some(0));
        assert_eq!(map.source_slot(K::Srv, 2), Some(3));
        assert_eq!(map.source_slot(K::Cbv, 2), Some(4));
        assert_eq!(map.source_slot(K::Uav, 0), None);
    }

    #[test]
    fn missing_and_wrong_class_slots_resolve_to_typed_null() {
        let map = LegacyDescriptorMap::new(&[Some(K::Srv), None, Some(K::Uav)]);

        assert_eq!(map.resolve(0, K::Srv), 1);
        assert_eq!(map.resolve(0, K::Cbv), 0);
        assert_eq!(map.resolve(1, K::Srv), 0);
        assert_eq!(map.resolve(2, K::Srv), 0);
        assert_eq!(map.resolve(2, K::Uav), 1);
        assert_eq!(map.resolve(99, K::Uav), 0);
    }

    #[test]
    fn empty_map_still_reserves_one_null_per_typed_range() {
        let map = LegacyDescriptorMap::new(&[]);
        assert_eq!(map.range_counts(), [1, 1, 1, 1]);
        assert_eq!(map.source_count(), 0);
        assert_eq!(map.resolve(0, K::Sampler), 0);
        assert!(map.mapping_words().is_empty());
    }

    #[test]
    fn sampler_and_view_classes_remain_separate() {
        let view_map = LegacyDescriptorMap::new(&[Some(K::Cbv), Some(K::Srv)]);
        let sampler_map = LegacyDescriptorMap::new(&[Some(K::Sampler), None]);

        assert_eq!(view_map.resolve(0, K::Cbv), 1);
        assert_eq!(view_map.resolve(0, K::Sampler), 0);
        assert_eq!(sampler_map.resolve(0, K::Sampler), 1);
        assert_eq!(sampler_map.resolve(0, K::Srv), 0);
        assert_eq!(sampler_map.range_counts(), [1, 1, 1, 2]);
    }

    #[test]
    fn raw_twins_get_distinct_srv_entries_and_remap_words() {
        let map = LegacyDescriptorMap::new_with_raw_twins(
            &[Some(K::Cbv), Some(K::Srv), Some(K::Uav), Some(K::Sampler), None],
            &[true, true, true, true, true],
        );

        assert_eq!(map.resolve(0, K::Cbv), 1);
        assert_eq!(map.resolve(1, K::Srv), 1);
        assert_eq!(map.resolve(2, K::Uav), 1);
        assert_eq!(map.resolve_raw_twin(0), 2);
        assert_eq!(map.resolve_raw_twin(1), 3);
        assert_eq!(map.resolve_raw_twin(2), 4);
        assert_eq!(map.resolve_raw_twin(3), 0);
        assert_eq!(map.resolve_raw_twin(4), 0);
        assert_eq!(map.range_counts(), [2, 5, 2, 2]);
        assert_eq!(
            map.mapping_words(),
            vec![
                1, 0, 0, 0, 2,
                0, 1, 0, 0, 3,
                0, 0, 1, 0, 4,
                0, 0, 0, 1, 0,
                0, 0, 0, 0, 0,
            ]
        );
    }

    #[test]
    fn mapping_word_indices_match_the_five_dword_shader_contract() {
        use super::LegacySlotRemap;

        let map = LegacyDescriptorMap::new_with_raw_twins(
            &[Some(K::Cbv), Some(K::Srv), Some(K::Uav), Some(K::Sampler)],
            &[true, true, true, true],
        );

        assert_eq!(LegacySlotRemap::WORDS_PER_SLOT, 5);
        assert_eq!(map.mapping_word_index(0, K::Cbv, false), Some(0));
        assert_eq!(map.mapping_word_index(1, K::Srv, false), Some(6));
        assert_eq!(map.mapping_word_index(2, K::Uav, false), Some(12));
        assert_eq!(map.mapping_word_index(3, K::Sampler, false), Some(18));
        assert_eq!(map.mapping_word_index(0, K::Srv, true), Some(4));
        assert_eq!(map.mapping_word_index(3, K::Sampler, true), Some(19));
        assert_eq!(map.mapping_word_index(4, K::Srv, false), None);
        assert_eq!(LegacySlotRemap::word_index(u32::MAX, K::Srv, false), None);
    }

    #[test]
    fn pipeline_operation_partition_preserves_global_ids_and_stage_membership() {
        use super::LegacyPipelineHeapOperations;

        let operations = vec![
            victory_shader::emit::HostHeapOperation { sampler: false, nonuniform: false, bounded: true, props: (11, 0) },
            victory_shader::emit::HostHeapOperation { sampler: true, nonuniform: true, bounded: true, props: (0, 0) },
            victory_shader::emit::HostHeapOperation { sampler: true, nonuniform: false, bounded: true, props: (0, 0) },
            victory_shader::emit::HostHeapOperation { sampler: false, nonuniform: true, bounded: true, props: (0x100B, 0) },
        ];
        let inventory = LegacyPipelineHeapOperations {
            operations,
            sources: Vec::new(),
            stage_ranges: vec![0..2, 2..4],
        };
        let partition = inventory.partition_namespaces().unwrap();
        assert_eq!(partition.resource_ids, vec![0, 3]);
        assert_eq!(partition.sampler_ids, vec![1, 2]);
        assert_eq!(partition.resource_ids_by_stage, vec![vec![0], vec![3]]);
        assert_eq!(partition.sampler_ids_by_stage, vec![vec![1], vec![2]]);
        assert_eq!(partition.resource_local_by_pipeline_id, vec![Some(0), None, None, Some(1)]);
        assert_eq!(partition.sampler_local_by_pipeline_id, vec![None, Some(0), Some(1), None]);
        assert!(partition.is_well_formed(&inventory.operations, &inventory.stage_ranges));
        assert_eq!(partition.stage_local_namespace_ids(0), Some((vec![0], vec![0])));
        assert_eq!(partition.stage_local_namespace_ids(1), Some((vec![1], vec![1])));
        assert_eq!(partition.stage_local_namespace_ids(2), None);

        let mut wrong_namespace = partition.clone();
        wrong_namespace.sampler_local_by_pipeline_id[1] = Some(1);
        assert!(!wrong_namespace.is_well_formed(&inventory.operations, &inventory.stage_ranges));

        let mut wrong_stage = partition.clone();
        wrong_stage.resource_ids_by_stage[0].clear();
        assert!(!wrong_stage.is_well_formed(&inventory.operations, &inventory.stage_ranges));

        let mut wrong_reverse_map = partition.clone();
        wrong_reverse_map.resource_ids.swap(0, 1);
        assert!(!wrong_reverse_map.is_well_formed(&inventory.operations, &inventory.stage_ranges));
    }

    #[test]
    fn pipeline_operation_partition_rejects_gaps_and_truncated_stage_ranges() {
        use super::LegacyPipelineHeapOperations;

        let operation = victory_shader::emit::HostHeapOperation {
            sampler: false, nonuniform: false, bounded: true, props: (11, 0),
        };
        let gapped = LegacyPipelineHeapOperations {
            operations: vec![operation],
            sources: Vec::new(),
            stage_ranges: vec![0..0, 1..1],
        };
        assert!(gapped.partition_namespaces().is_none());
        let truncated = LegacyPipelineHeapOperations {
            operations: vec![operation],
            sources: Vec::new(),
            stage_ranges: vec![0..0],
        };
        assert!(truncated.partition_namespaces().is_none());
    }

    #[test]
    fn sampler_operation_plan_keeps_sampler_ids_out_of_resource_remaps() {
        let map = LegacyDescriptorMap::new(&[
            Some(K::Sampler),
            Some(K::Srv),
            None,
            Some(K::Sampler),
        ]);
        let operations = [
            victory_shader::emit::HostHeapOperation {
                sampler: false,
                nonuniform: false,
                bounded: true,
                props: (11, 0),
            },
            victory_shader::emit::HostHeapOperation {
                sampler: true,
                nonuniform: true,
                bounded: true,
                props: (0, 0),
            },
            victory_shader::emit::HostHeapOperation {
                sampler: true,
                nonuniform: false,
                bounded: false,
                props: (0, 0),
            },
        ];
        let plan = LegacySamplerOperationPlan::build(&map, &operations).unwrap();
        assert_eq!(plan.words, vec![1, 0, 0, 2]);
        assert_eq!(plan.operation_word_offsets, vec![None, Some(0), Some(0)]);
        assert!(plan.is_well_formed(&operations));

        let mut malformed = plan.clone();
        malformed.operation_word_offsets[0] = Some(0);
        assert!(!malformed.is_well_formed(&operations));
        let mut truncated = plan;
        truncated.words.pop();
        assert!(!truncated.is_well_formed(&operations));
    }

    #[test]
    fn sampler_operation_words_are_dense_source_slot_remaps() {
        let map = LegacyDescriptorMap::new(&[
            Some(K::Sampler),
            Some(K::Srv),
            None,
            Some(K::Sampler),
        ]);
        // The sampler heap's local descriptor indices are independent of
        // the interleaved five-word title-slot remap record.
        assert_eq!(map.sampler_operation_words(), vec![1, 0, 0, 2]);
        assert_eq!(map.mapping_words(), vec![
            0, 0, 0, 1, 0,
            0, 1, 0, 0, 0,
            0, 0, 0, 0, 0,
            0, 0, 0, 2, 0,
        ]);
    }

    #[test]
    fn copy_sources_resolve_normal_and_raw_twin_heap_indices_safely() {
        use super::LegacyDescriptorCopy;

        let normal = LegacyDescriptorCopy {
            source_slot: 7,
            destination_index: 2,
            kind: K::Srv,
            raw_twin: false,
        };
        let twin = LegacyDescriptorCopy {
            raw_twin: true,
            ..normal
        };

        assert_eq!(normal.source_heap_index(None), Some(7));
        assert_eq!(normal.source_heap_index(Some(100)), Some(7));
        assert_eq!(twin.source_heap_index(Some(100)), Some(107));
        assert_eq!(twin.source_heap_index(None), None);
        assert_eq!(twin.source_heap_index(Some(u32::MAX)), None);
    }

    #[test]
    fn copy_source_resolution_rejects_indices_outside_the_source_heap() {
        use super::LegacyDescriptorCopy;

        let normal = LegacyDescriptorCopy {
            source_slot: 7,
            destination_index: 1,
            kind: K::Srv,
            raw_twin: false,
        };
        let twin = LegacyDescriptorCopy { raw_twin: true, ..normal };

        assert_eq!(normal.source_heap_index_in(None, 8), Some(7));
        assert_eq!(normal.source_heap_index_in(None, 7), None);
        assert_eq!(twin.source_heap_index_in(Some(16), 24), Some(23));
        assert_eq!(twin.source_heap_index_in(Some(16), 23), None);
        assert_eq!(twin.source_heap_index_in(Some(u32::MAX), u32::MAX), None);
        assert_eq!(twin.source_heap_index_in(None, 64), None);
    }

    #[test]
    fn checked_copy_plans_validate_every_source_before_generation_build() {
        let map = LegacyDescriptorMap::new_with_raw_twins(
            &[Some(K::Cbv), Some(K::Srv), Some(K::Uav)],
            &[true, true, true],
        );

        let srv = map.checked_copy_plan(K::Srv, Some(8), 11).unwrap();
        assert_eq!(srv.iter().map(|(_, source)| *source).collect::<Vec<_>>(), vec![1, 8, 9]);

        assert!(map.checked_copy_plan(K::Srv, None, 11).is_none());
        assert!(map.checked_copy_plan(K::Srv, Some(8), 10).is_none());
        assert!(map.checked_copy_plan(K::Cbv, None, 3).is_some());
        assert!(map.checked_copy_plan(K::Uav, None, 2).is_none());
    }

    #[test]
    fn copy_plans_distinguish_normal_descriptors_from_raw_twins() {
        let map = LegacyDescriptorMap::new_with_raw_twins(
            &[Some(K::Cbv), Some(K::Srv), Some(K::Uav), Some(K::Sampler)],
            &[true, true, true, true],
        );

        let srv = map.copy_plan(K::Srv);
        assert_eq!(srv.len(), 3);
        assert_eq!(srv[0].source_slot, 1);
        assert_eq!(srv[0].destination_index, 1);
        assert!(!srv[0].raw_twin);
        assert_eq!(srv[1].source_slot, 0);
        assert_eq!(srv[1].destination_index, 2);
        assert!(srv[1].raw_twin);
        assert_eq!(srv[2].source_slot, 1);
        assert_eq!(srv[2].destination_index, 3);
        assert!(srv[2].raw_twin);

        let cbv = map.copy_plan(K::Cbv);
        assert_eq!(cbv.len(), 1);
        assert_eq!(cbv[0].source_slot, 0);
        assert_eq!(cbv[0].destination_index, 1);
        assert!(!cbv[0].raw_twin);
        assert!(map.copy_plan(K::Sampler).iter().all(|copy| !copy.raw_twin));
    }

    #[test]
    fn a_source_slot_can_be_resolved_to_both_its_typed_view_and_raw_twin() {
        let map = LegacyDescriptorMap::new_with_raw_twins(&[Some(K::Srv)], &[true]);

        assert_eq!(map.resolve(0, K::Srv), 1);
        assert_eq!(map.resolve_raw_twin(0), 2);
        assert_eq!(map.source_slot(K::Srv, 1), Some(0));
        assert_eq!(map.source_slot(K::Srv, 2), Some(0));
        assert_eq!(map.range_counts()[K::Srv.index()], 3);
    }

    #[test]
    fn complete_shader_operation_plan_joins_provenance_offsets_and_tables() {
        use super::{
            DescriptorKind, LegacyDescriptorShape, LegacyHeapOperationSignature,
            LegacyOperationRemapRequest, LegacyDescriptorMap,
        };
        use victory_shader::emit::{HostHeapOperation, HostHeapOperationSource};
        use victory_shader::resource::Source;

        let shape = LegacyDescriptorShape {
            format: Some(28),
            dimension: Some(4),
            buffer: false,
            descriptor_words: Some([28, 4, 0, 0, 0, 1, 0, 0, 0, 0]),
        };
        let signature = LegacyHeapOperationSignature {
            sampler: false,
            nonuniform: false,
            bounded: false,
            props: (11, 0),
        };
        let operations = [HostHeapOperation {
            sampler: signature.sampler,
            nonuniform: signature.nonuniform,
            bounded: signature.bounded,
            props: signature.props,
        }];
        let sources = [HostHeapOperationSource {
            operation_index: 0,
            operation: operations[0],
            access: victory_shader::emit::HeapOperationAccess::Image,
            site: (0, 0),
            source: Source::Loaded { load: (0, 0), first: 0 },
        }];
        let request = LegacyOperationRemapRequest {
            kind: DescriptorKind::Srv,
            shape,
            raw_twin: false,
        };
        let map = LegacyDescriptorMap::new(&[Some(DescriptorKind::Srv)]);
        let plan = map.checked_complete_shader_operation_plan(
            &[Some(shape)],
            &[None],
            None,
            1,
            &operations,
            &sources,
            &[(signature, request)],
            [1, 2, 3],
            &[0],
        ).unwrap();

        assert_eq!(plan.source_count, 1);
        assert_eq!(plan.operation_to_remap, vec![Some(0)]);
        assert_eq!(plan.operation_word_offsets, vec![Some(0)]);
        assert_eq!(plan.sources.len(), 1);
        assert_eq!(plan.tables.binding(DescriptorKind::Srv).unwrap().register_space, 2);
        assert_eq!(plan.generation.remaps.resolve(0, 0), Some(1));
        assert!(plan.is_well_formed(&operations));

        let shader_bindings = plan.shader_bindings(&operations, 0, 9).unwrap();
        assert_eq!(shader_bindings.source_count, 1);
        assert_eq!(shader_bindings.remap_register, 0);
        assert_eq!(shader_bindings.remap_space, 9);
        assert_eq!(shader_bindings.operations.len(), 1);
        assert_eq!(shader_bindings.operations[0].operation_index, 0);
        assert_eq!(shader_bindings.operations[0].word_offset, 0);
        assert_eq!(shader_bindings.operations[0].resource_class, 1);
        assert_eq!(shader_bindings.operations[0].table_register, 0);
        assert_eq!(shader_bindings.operations[0].table_count,
            plan.tables.binding(DescriptorKind::Srv).unwrap().descriptor_count);
        assert_eq!(shader_bindings.operations[0].table_space, 2);
        let expected_null = plan.generation.resources.nulls.iter()
            .find(|entry| entry.kind == DescriptorKind::Srv && entry.shape == shape)
            .unwrap().index;
        assert_eq!(shader_bindings.operations[0].typed_null_index, expected_null);
        assert!(shader_bindings.is_well_formed(&operations));

        let mut missing_shape_null = plan.clone();
        missing_shape_null.generation.resources.nulls.clear();
        assert!(!missing_shape_null.is_well_formed(&operations));
        // A remap root SRV cannot alias the typed SRV descriptor table.
        assert!(plan.shader_bindings(&operations, 0, 2).is_none());

        let root_params = plan.root_parameters(7, 40).unwrap();
        assert_eq!(root_params.remap_root_srv, 7);
        assert_eq!(root_params.cbv_table, 8);
        assert_eq!(root_params.srv_table, 9);
        assert_eq!(root_params.uav_table, 10);
        assert_eq!(root_params.parameter_count, 4);
        assert_eq!(root_params.dword_cost, 5);
        assert!(root_params.is_well_formed());
        let mut aliased_root_params = root_params;
        aliased_root_params.srv_table = aliased_root_params.cbv_table;
        assert!(!aliased_root_params.is_well_formed());
        let mut truncated_root_params = root_params;
        truncated_root_params.parameter_count -= 1;
        assert!(!truncated_root_params.is_well_formed());
        let mut overflowing_root_params = root_params;
        overflowing_root_params.uav_table = u32::MAX;
        assert!(!overflowing_root_params.is_well_formed());
        assert!(plan.root_parameters(7, 60).is_none());
        assert!(plan.root_parameters(u32::MAX - 1, 0).is_none());

        let mut malformed = plan.clone();
        malformed.operation_word_offsets[0] = Some(1);
        assert!(!malformed.is_well_formed(&operations));

        // Two shader stages share one pipeline-wide remap plan, but each
        // second-pass shader receives its own local operation index space.
        let stage_sources = [sources[0].clone()];
        let pipeline_operations = super::LegacyPipelineHeapOperations::from_stages(&[
            (&operations[..], &stage_sources[..]),
            (&operations[..], &stage_sources[..]),
            (&[][..], &[][..]),
        ]).unwrap();
        let pipeline_sources = pipeline_operations.sources.clone();
        let pipeline_plan = map.checked_complete_shader_operation_plan(
            &[Some(shape)],
            &[None],
            None,
            1,
            &pipeline_operations.operations,
            &pipeline_sources,
            &[(signature, request)],
            [1, 2, 3],
            &[0],
        ).unwrap();
        assert_eq!(pipeline_plan.operation_word_offsets, vec![Some(0), Some(0)]);
        let vertex_bindings = pipeline_operations
            .shader_bindings_for_stage(0, &pipeline_plan, 0, 9)
            .unwrap();
        let pixel_bindings = pipeline_operations
            .shader_bindings_for_stage(1, &pipeline_plan, 0, 9)
            .unwrap();
        assert_eq!(vertex_bindings.operations[0].operation_index, 0);
        assert_eq!(pixel_bindings.operations[0].operation_index, 0);
        assert_eq!(vertex_bindings.operations[0].word_offset, 0);
        assert_eq!(pixel_bindings.operations[0].word_offset, 0);
        assert!(vertex_bindings.is_well_formed(&operations));
        assert!(pixel_bindings.is_well_formed(&operations));
        let empty_stage_bindings = pipeline_operations
            .shader_bindings_for_stage(2, &pipeline_plan, 0, 9)
            .unwrap();
        assert!(empty_stage_bindings.operations.is_empty());
        assert!(empty_stage_bindings.is_well_formed(&[]));
    }
    #[test]
    fn paired_root_parameter_plan_is_contiguous_and_respects_combined_budget() {
        let plan = super::LegacyPairedRootParameterPlan::checked(7, 20).unwrap();
        assert_eq!(plan.resource.remap_root_srv, 7);
        assert_eq!(plan.resource.uav_table, 10);
        assert_eq!(plan.sampler.remap_root_srv, 11);
        assert_eq!(plan.sampler.sampler_table, 12);
        assert_eq!(plan.parameter_count, 6);
        assert_eq!(plan.dword_cost, 8);
        assert!(plan.is_well_formed());
        assert!(super::LegacyPairedRootParameterPlan::checked(7, 57).is_none());
        assert!(super::LegacyPairedRootParameterPlan::checked(u32::MAX - 3, 0).is_none());

        let mut aliased = plan;
        aliased.sampler.remap_root_srv = aliased.resource.uav_table;
        assert!(!aliased.is_well_formed());
        let mut truncated = plan;
        truncated.parameter_count -= 1;
        assert!(!truncated.is_well_formed());
        let mut bad_cost = plan;
        bad_cost.dword_cost -= 1;
        assert!(!bad_cost.is_well_formed());
    }

    #[test]
    fn legacy_sampler_root_parameter_plan_checks_indices_and_dword_budget() {
        let plan = super::LegacySamplerRootParameterPlan::checked(12, 61).unwrap();
        assert_eq!(plan.remap_root_srv, 12);
        assert_eq!(plan.sampler_table, 13);
        assert_eq!(plan.parameter_count, 2);
        assert_eq!(plan.dword_cost, 3);
        assert!(plan.is_well_formed());
        assert!(super::LegacySamplerRootParameterPlan::checked(12, 62).is_none());
        assert!(super::LegacySamplerRootParameterPlan::checked(u32::MAX, 0).is_none());

        let mut duplicate = plan;
        duplicate.sampler_table = duplicate.remap_root_srv;
        assert!(!duplicate.is_well_formed());
        let mut truncated = plan;
        truncated.parameter_count -= 1;
        assert!(!truncated.is_well_formed());
    }

}
