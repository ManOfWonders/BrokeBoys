//! CPU-side descriptor-class mapping for the future legacy D3D12 binding path.
//!
//! D3D12 descriptor tables have typed ranges. The current renderer mirrors the
//! title's mixed CBV/SRV/UAV heap order, which is only directly indexable with
//! the SM 6.6 heap model. This planner describes the compact class-local slots
//! a legacy emitter/runtime can bind. It deliberately does not create D3D12
//! descriptors or change the active renderer yet.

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
}

/// Classifies the title's logical view record for a typed legacy range.
/// This is metadata only: it does not infer a class from a host descriptor
/// byte pattern, and it does not create or copy a D3D12 descriptor.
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

/// The destination slot in a typed legacy descriptor range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyDescriptorAddress {
    pub(crate) kind: DescriptorKind,
    pub(crate) index: u32,
}

/// A source-slot to typed-range map. Index zero in every range is reserved
/// for that range's null descriptor, so missing and incompatible source
/// slots safely resolve to a typed null rather than another resource class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyDescriptorMap {
    slots: Vec<Option<LegacyDescriptorAddress>>,
    counts: [u32; 4],
    sources: [Vec<Option<u32>>; 4],
}

impl LegacyDescriptorMap {
    /// Builds a compact map in source-slot order. None denotes an unwritten
    /// or unknown source slot. Sampler and view heaps should be planned
    /// independently by passing only the kinds valid for that heap.
    pub(crate) fn new(source: &[Option<DescriptorKind>]) -> Self {
        let mut counts = [1; 4];
        let mut sources: [Vec<Option<u32>>; 4] = std::array::from_fn(|_| vec![None]);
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
            .collect();
        Self {
            slots,
            counts,
            sources,
        }
    }

    /// Resolves a source slot only when its descriptor class matches the
    /// shader operation. All invalid, missing or mismatched slots use null 0.
    pub(crate) fn resolve(&self, source_slot: u32, expected: DescriptorKind) -> u32 {
        self.slots
            .get(source_slot as usize)
            .and_then(|address| *address)
            .filter(|address| address.kind == expected)
            .map_or(0, |address| address.index)
    }

    /// Number of entries required by each typed descriptor range, including
    /// its reserved null descriptor at index zero.
    pub(crate) fn range_counts(&self) -> [u32; 4] {
        self.counts
    }

    /// Finds the source slot for a non-null class-local descriptor index.
    pub(crate) fn source_slot(&self, kind: DescriptorKind, index: u32) -> Option<u32> {
        self.sources.get(kind.index())?.get(index as usize).copied().flatten()
    }

    /// Source heap slot count represented by this mapping.
    pub(crate) fn source_count(&self) -> usize {
        self.slots.len()
    }
}

#[cfg(test)]
mod tests {
    use super::{DescriptorKind as K, LegacyDescriptorMap};

    #[test]
    fn classifies_every_title_view_record_by_its_declared_kind() {
        use super::kind_of_view;
        use crate::descriptor::View;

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
}
