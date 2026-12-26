//! Cross-subsystem diagnostics snapshot: ECS storage accounting, text
//! cache residency, walk-probe counters, and model-collection byte
//! totals in one capture.
//!
//! Capture is diagnostic-only: it allocates one `Vec` for the storage
//! list and drains the walk counters. Numbers describe *retained
//! capacity*, which is what an allocator holds — capacities never
//! shrink, so this is the steady-state footprint a heap probe sees.
//! The `model_*` fields are currently always 0: owned model
//! collections are not enumerable from a `World` or `App` (see
//! [`DiagnosticsSnapshot::capture`]).

use alloc::vec::Vec;
use core::fmt;

use crate::core::perf::{WalkProbeStats, take_walk_probe_stats};
use crate::ecs::{StorageStats, World};
use crate::text::layout::TextLayoutCache;

/// Point-in-time diagnostics capture taken from a [`World`].
#[derive(Clone, PartialEq, Eq)]
pub struct DiagnosticsSnapshot {
    /// Currently alive entities.
    pub entities_alive: usize,
    /// Bytes retained by all component storages at current capacity.
    pub storage_capacity_bytes: usize,
    /// Live payload bytes across all component storages.
    pub storage_live_bytes: usize,
    /// Text layout cache resident bytes (0 when no cache is installed).
    pub text_cache_bytes: usize,
    /// Bytes retained by owned model collections at current capacity.
    /// Always 0 in current captures; see [`DiagnosticsSnapshot::capture`].
    pub model_capacity_bytes: usize,
    /// Live bytes across owned model collections.
    /// Always 0 in current captures; see [`DiagnosticsSnapshot::capture`].
    pub model_live_bytes: usize,
    /// Per-storage accounting, largest retained capacity first.
    pub storages: Vec<StorageStats>,
    /// Walk counters drained by this capture (all zero unless the
    /// `perf` feature counted walks since the previous drain).
    pub walk: WalkProbeStats,
}

impl DiagnosticsSnapshot {
    /// Capture from a world; drains the global walk counters.
    ///
    /// The `model_*` fields are set to 0. A `World` stores each
    /// registered model as a per-type component in an erased storage,
    /// and an `App` keeps no owned-model registry, so the
    /// `ModelList`/`ModelMap` fields nested inside user models are
    /// not reachable from here without a new erased registry or
    /// generated per-model traversal. Direct per-collection totals
    /// are available via `capacity_bytes`/`live_bytes` on those types.
    pub fn capture(world: &World) -> Self {
        let storages = world.storage_snapshot();
        Self {
            entities_alive: world.alive_entity_count(),
            storage_capacity_bytes: storages.iter().map(|s| s.capacity_bytes).sum(),
            storage_live_bytes: storages.iter().map(|s| s.live_bytes).sum(),
            text_cache_bytes: world
                .resource::<TextLayoutCache>()
                .map(|cache| cache.resident_bytes())
                .unwrap_or(0),
            model_capacity_bytes: 0,
            model_live_bytes: 0,
            storages,
            walk: take_walk_probe_stats(),
        }
    }

    /// Render one `DIAG ...` summary line, one `WALK ...` counter line,
    /// and one line per storage (largest retained capacity first).
    pub fn format(&self, out: &mut dyn fmt::Write) -> fmt::Result {
        let w = &self.walk;
        writeln!(
            out,
            "DIAG entities={} storages={} live={}B cap={}B text={}B models_cap={}B models_live={}B",
            self.entities_alive,
            self.storages.len(),
            self.storage_live_bytes,
            self.storage_capacity_bytes,
            self.text_cache_bytes,
            self.model_capacity_bytes,
            self.model_live_bytes,
        )?;
        writeln!(
            out,
            "WALK cand={} anc={} full={}/{} subscan={} po={}/{}/{} ack={}/{} poack={}/{} layout={} render={}/{} skip={} paints={}",
            w.visible_dirty_candidates,
            w.visible_dirty_ancestor_steps,
            w.collect_full_calls,
            w.collect_full_nodes,
            w.collect_subtree_scan_nodes,
            w.collect_paint_only_calls,
            w.collect_paint_only_candidates,
            w.collect_paint_only_updates,
            w.ack_full_calls,
            w.ack_full_nodes,
            w.ack_paint_only_calls,
            w.ack_paint_only_updates,
            w.layout_refresh_nodes,
            w.render_regions,
            w.render_node_entries,
            w.render_skipped_nodes,
            w.render_view_paints,
        )?;
        for (i, s) in self.storages.iter().enumerate() {
            #[cfg(feature = "std")]
            writeln!(
                out,
                "  #{} entries={} live={}B cap={}B {}",
                i, s.entries, s.live_bytes, s.capacity_bytes, s.type_name
            )?;
            #[cfg(not(feature = "std"))]
            writeln!(
                out,
                "  #{} entries={} live={}B cap={}B",
                i, s.entries, s.live_bytes, s.capacity_bytes
            )?;
        }
        Ok(())
    }
}

impl<B: crate::surface::Surface, F> crate::app::App<B, F> {
    /// Capture a diagnostics snapshot of this app's world (see
    /// [`DiagnosticsSnapshot::capture`]). The `model_*` fields remain
    /// 0: `App` has no owned-model registry to iterate (models are
    /// per-type `RegisteredModel` components in the world), so owned
    /// collections nested inside user models cannot be aggregated here.
    pub fn diagnostics_snapshot(&self) -> DiagnosticsSnapshot {
        DiagnosticsSnapshot::capture(&self.world)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[crate::model]
    struct Item {
        #[observe]
        value: u16,
    }

    #[crate::model]
    impl Item {
        fn increment(&mut self) {
            self.value += 1;
        }
    }

    #[test]
    fn capture_counts_entities_and_capacity() {
        let mut world = World::default();
        let e = world.spawn_empty();
        world.insert(e, 42u32);
        let snap = DiagnosticsSnapshot::capture(&world);
        assert_eq!(snap.entities_alive, 1);
        assert!(snap.storage_live_bytes >= core::mem::size_of::<u32>());
        assert!(snap.storage_capacity_bytes >= snap.storage_live_bytes);
        assert!(!snap.storages.is_empty());
        let mut s = alloc::string::String::new();
        snap.format(&mut s).unwrap();
        assert!(s.contains("entities=1"), "unexpected output: {s}");
    }

    #[test]
    fn model_collections_report_bytes_and_snapshot_stays_zero() {
        use crate::core::model::{ModelList, ModelMap, OwnedStorage};

        let empty = ModelList::<Item>::new();
        assert_eq!(empty.capacity_bytes(), 0);
        assert_eq!(empty.live_bytes(), 0);
        let mut list = ModelList::<Item>::with_capacity(4);
        assert!(list.capacity_bytes() > 0);
        assert!(list.live_bytes() > 0);
        list.try_push(Item { value: 1 })
            .ok()
            .expect("prepared push");
        assert!(list.live_bytes() > 0);
        assert!(list.capacity_bytes() >= list.live_bytes());

        let capacity_bytes = list.capacity_bytes();
        let live_bytes = list.live_bytes();
        let storage = OwnedStorage::new(list);
        assert_eq!(storage.capacity_bytes(), capacity_bytes);
        assert_eq!(storage.live_bytes(), live_bytes);

        let map = ModelMap::<u16, Item>::with_capacity(3);
        assert!(map.capacity_bytes() > 0);
        assert!(map.live_bytes() > 0);
        assert!(map.capacity_bytes() >= map.live_bytes());

        let snap = DiagnosticsSnapshot::capture(&World::default());
        assert_eq!(snap.model_capacity_bytes, 0);
        assert_eq!(snap.model_live_bytes, 0);
        let mut out = alloc::string::String::new();
        snap.format(&mut out).unwrap();
        assert!(
            out.contains("models_cap=0B models_live=0B"),
            "unexpected output: {out}"
        );
    }
}
