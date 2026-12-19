//! Idle early-out predicates and memos behind the reactive epoch.
//!
//! Wired as a child module of `crate::ui` (see `src/ui/mod.rs`), so the
//! private `FlushMemo` / `flush_key` are reachable through `super::`.

use super::*;
use crate::anim::PropertyAnimationPool;
use crate::core::reactive::{Effect, Signal};
use crate::core::resource::wake::TaskWake;
use crate::ecs::World;
use alloc::rc::Rc;
use core::cell::Cell;

#[test]
fn wake_set_is_ready_peeks_without_consuming() {
    let task = TaskWake::new();
    // Fresh sets start ready; peeking must not clear the flag.
    assert!(task.is_ready());
    assert!(task.is_ready());
    assert!(task.take_ready());
    assert!(!task.is_ready());

    task.schedule();
    assert!(task.is_ready());
    assert!(task.is_ready());
    assert!(task.take_ready());
    assert!(!task.is_ready());
}

#[test]
fn style_has_pending_tracks_member_and_rule_work() {
    use super::style::classes::{has_pending, install_classes, reconcile_classes};

    let mut world = World::new();
    assert!(!has_pending(&world));

    let entity = world.spawn_empty();
    world.insert(entity, Style::default());
    world.insert(
        entity,
        ComputedRect(crate::types::Rect::new(0, 0, 24, 24)),
    );
    install_classes(&mut world, entity, "card", 0);
    assert!(has_pending(&world), "queued member must read as pending");

    reconcile_classes(&mut world);
    assert!(!has_pending(&world));

    world
        .resource_mut::<StyleSheet>()
        .expect("sheet installed by install_classes")
        .set("card", StylePreset::<()>::default());
    assert!(has_pending(&world), "changed rule must read as pending");

    reconcile_classes(&mut world);
    assert!(!has_pending(&world));
}

#[test]
fn pool_has_pending_enters_tracks_queue_and_flush() {
    let mut world = World::new();
    assert!(!PropertyAnimationPool::has_pending_enters(&world));

    let entity = world.spawn_empty();
    PropertyAnimationPool::queue_pending_enter(&mut world, entity);
    assert!(PropertyAnimationPool::has_pending_enters(&world));

    PropertyAnimationPool::flush_pending_enters(&mut world);
    assert!(!PropertyAnimationPool::has_pending_enters(&world));
}

#[test]
fn flush_bindings_memo_skips_only_while_key_is_current() {
    let signal = Signal::new(0);
    let runs = Rc::new(Cell::new(0usize));
    let seen_in_effect = signal.clone();
    let runs_in_effect = Rc::clone(&runs);
    let _effect = Effect::new(move || {
        let _ = seen_in_effect.get();
        runs_in_effect.set(runs_in_effect.get() + 1);
    });
    assert_eq!(runs.get(), 1, "effect runs once on creation");

    let mut world = World::new();
    signal.set(1);
    flush_bindings(&mut world);
    assert_eq!(runs.get(), 2, "queued effect must flush");
    assert_eq!(
        world.resource::<FlushMemo>().map(|memo| memo.key),
        Some(Some(flush_key(&world))),
        "flush stores the post-flush key"
    );

    // Signal publication bumps the reactive epoch...
    let epoch_before = crate::core::reactive::schedule::epoch();
    signal.set(2);
    assert!(
        crate::core::reactive::schedule::epoch() > epoch_before,
        "publishing to a subscriber must bump the epoch"
    );

    // ...so a memo key forged to the current value skips the flush...
    world
        .resource_mut::<FlushMemo>()
        .expect("memo")
        .key = Some(flush_key(&world));
    flush_bindings(&mut world);
    assert_eq!(runs.get(), 2, "current key must skip queued work");

    // ...and clearing the memo flushes it (positive control).
    world
        .resource_mut::<FlushMemo>()
        .expect("memo")
        .key = None;
    flush_bindings(&mut world);
    assert_eq!(runs.get(), 3);
}
