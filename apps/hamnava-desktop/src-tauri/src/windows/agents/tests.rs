use super::*;

use std::sync::Arc;

use hamnava_core::WorkerId;
use hamnava_llm::ImagePayload;
use tauri::PhysicalPosition;

use crate::windows::snip::{SnipOutcome, SnipState};

fn bounds(x: i32, y: i32, width: u32, height: u32) -> MonitorBounds {
    MonitorBounds {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn placement_at_scale_one_sits_in_the_top_left_corner() {
    let (pos, size) = placement(bounds(0, 0, 1920, 1080), 1.0);
    assert_eq!((pos.x, pos.y), (12, 12));
    assert_eq!((size.width, size.height), (640, 320));
}

#[test]
fn placement_scales_and_follows_a_second_monitor() {
    let (pos, size) = placement(bounds(1920, 0, 2560, 1440), 1.5);
    assert_eq!((pos.x, pos.y), (1938, 18));
    assert_eq!((size.width, size.height), (853, 480));
}

#[test]
fn placement_handles_a_monitor_at_negative_x() {
    let (pos, size) = placement(bounds(-1280, 0, 1280, 1024), 1.25);
    assert_eq!((pos.x, pos.y), (-1265, 15));
    assert_eq!(size.width, 426);
    assert_eq!(size.height, 400);
}

fn rect(x: i32, y: i32, width: u32, height: u32) -> ScreenRect {
    ScreenRect {
        x,
        y,
        width,
        height,
    }
}

fn css(id: u32, x: f64, y: f64, width: f64, height: f64) -> TabRect {
    TabRect {
        id: WorkerId(id),
        x,
        y,
        width,
        height,
    }
}

fn payload() -> ImagePayload {
    ImagePayload {
        jpeg_bytes: vec![1, 2, 3],
        width: 4,
        height: 4,
    }
}

fn snip_state() -> SnipState {
    SnipState::new(
        Arc::new(hamnava_platform::NullBackend::new("test")),
        hamnava_core::SnipSlot::new(),
    )
}

#[test]
fn a_tab_whose_centre_is_inside_the_circle_is_circled() {
    let tabs = vec![(WorkerId(1), rect(100, 100, 100, 40))];
    let circle = rect(90, 90, 130, 80);
    assert_eq!(circled(&tabs, circle), vec![WorkerId(1)]);
}

#[test]
fn a_circle_that_only_clips_a_tab_edge_does_not_circle_it() {
    let tabs = vec![(WorkerId(1), rect(100, 100, 100, 40))];
    // Circle covers x 0..110, so the tab's centre (150, 120) is outside.
    let circle = rect(0, 90, 110, 80);
    assert_eq!(circled(&tabs, circle), Vec::<WorkerId>::new());
}

#[test]
fn two_tabs_inside_one_circle_are_both_returned_in_tab_order() {
    let tabs = vec![
        (WorkerId(2), rect(100, 100, 100, 40)),
        (WorkerId(1), rect(100, 150, 100, 40)),
        (WorkerId(3), rect(900, 900, 100, 40)),
    ];
    let circle = rect(80, 80, 160, 140);
    assert_eq!(circled(&tabs, circle), vec![WorkerId(2), WorkerId(1)]);
}

#[test]
fn rectangles_scale_by_the_windows_own_monitor_and_offset_by_its_origin() {
    let screen = to_screen(
        PhysicalPosition::new(1920, 0),
        1.5,
        &css(1, 10.0, 10.0, 100.0, 30.0),
    );
    assert_eq!(screen, rect(1935, 15, 150, 45));
}

#[test]
fn a_circle_on_the_other_monitor_circles_nothing() {
    let tab = to_screen(
        PhysicalPosition::new(1932, 18),
        1.5,
        &css(1, 10.0, 10.0, 100.0, 30.0),
    );
    let tabs = vec![(WorkerId(1), tab)];
    let circle = rect(10, 10, 100, 30);
    assert_eq!(circled(&tabs, circle), Vec::<WorkerId>::new());
    let strip = rect(1932, 18, 960, 480);
    assert_eq!(classify(&tabs, circle, strip), CircleHit::Image);
}

#[test]
fn a_circle_mostly_outside_the_strip_is_not_only_tabs() {
    let tabs = vec![(WorkerId(1), rect(110, 110, 100, 40))];
    let strip = rect(100, 100, 300, 100);
    let circle = rect(100, 100, 1000, 800);
    assert!(!only_tabs(&tabs, circle, strip));
    assert_eq!(
        classify(&tabs, circle, strip),
        CircleHit::WorkersAndImage(vec![WorkerId(1)])
    );
}

#[test]
fn a_small_circle_around_a_tab_inside_the_window_is_only_tabs() {
    let tabs = vec![(WorkerId(1), rect(110, 110, 100, 40))];
    let strip = rect(100, 100, 300, 100);
    let circle = rect(105, 105, 110, 50);
    assert!(only_tabs(&tabs, circle, strip));
    assert_eq!(
        classify(&tabs, circle, strip),
        CircleHit::Workers(vec![WorkerId(1)])
    );
}

#[test]
fn tabs_state_hit_uses_the_stored_rects_and_the_given_origin() {
    let state = TabsState::default();
    state.set_tabs(vec![css(1, 10.0, 10.0, 100.0, 30.0)]);
    let origin = PhysicalPosition::new(1920, 0);
    let window = rect(1920, 0, 960, 480);
    // The tab lands at (1935, 15, 150, 45).
    let over = rect(1925, 5, 200, 80);
    assert_eq!(
        state.hit(origin, 1.5, window, over),
        CircleHit::Workers(vec![WorkerId(1)])
    );
    // The same numbers without the origin offset hit nothing.
    let elsewhere = rect(10, 10, 100, 30);
    assert_eq!(state.hit(origin, 1.5, window, elsewhere), CircleHit::Image);
}

#[test]
fn committing_a_circle_over_a_tab_stores_its_id_and_no_image() {
    let snip = snip_state();
    let tabs = TabsState::default();
    tabs.set_tabs(vec![css(1, 10.0, 10.0, 100.0, 30.0)]);
    let id = snip.begin().expect("selection opens");
    let hit = tabs.hit(
        PhysicalPosition::new(0, 0),
        1.0,
        rect(0, 0, 400, 200),
        rect(5, 5, 120, 50),
    );
    assert_eq!(hit, CircleHit::Workers(vec![WorkerId(1)]));
    assert!(settle_circle(&snip, id, hit, None));
    assert!(!snip.slot.is_filled());
    assert_eq!(snip.slot.take_circled(), vec![WorkerId(1)]);
    assert_eq!(snip.finish(id), Some(SnipOutcome::Ready));
}

#[test]
fn committing_a_large_circle_over_a_tab_and_the_screen_keeps_both() {
    let snip = snip_state();
    let tabs = TabsState::default();
    tabs.set_tabs(vec![css(1, 10.0, 10.0, 100.0, 30.0)]);
    let id = snip.begin().expect("selection opens");
    let hit = tabs.hit(
        PhysicalPosition::new(0, 0),
        1.0,
        rect(0, 0, 400, 200),
        rect(0, 0, 1600, 900),
    );
    assert_eq!(hit, CircleHit::WorkersAndImage(vec![WorkerId(1)]));
    assert!(settle_circle(&snip, id, hit, Some((None, payload()))));
    assert!(snip.slot.is_filled());
    assert_eq!(snip.slot.take_circled(), vec![WorkerId(1)]);
}

#[test]
fn a_stale_selection_stores_neither_ids_nor_image() {
    let snip = snip_state();
    let id = snip.begin().expect("selection opens");
    snip.abandon();
    let hit = CircleHit::WorkersAndImage(vec![WorkerId(1)]);
    assert!(!settle_circle(&snip, id, hit, Some((None, payload()))));
    assert_eq!(snip.slot.take_circled(), Vec::<WorkerId>::new());
    assert!(!snip.slot.is_filled());
}

#[test]
fn a_circle_around_a_tab_and_the_app_below_it_keeps_the_screenshot() {
    let state = TabsState::default();
    state.set_tabs(vec![css(1, 10.0, 4.0, 100.0, 30.0)]);
    let hit = state.hit(
        PhysicalPosition::new(0, 0),
        1.0,
        rect(0, 0, 640, 320),
        rect(0, 0, 140, 300),
    );
    assert_eq!(hit, CircleHit::WorkersAndImage(vec![WorkerId(1)]));
}

#[test]
fn a_loose_loop_around_one_tab_is_still_only_tabs() {
    let state = TabsState::default();
    state.set_tabs(vec![css(1, 10.0, 4.0, 100.0, 30.0)]);
    let hit = state.hit(
        PhysicalPosition::new(0, 0),
        1.0,
        rect(0, 0, 640, 320),
        rect(0, 0, 130, 60),
    );
    assert_eq!(hit, CircleHit::Workers(vec![WorkerId(1)]));
}

#[test]
fn the_window_hides_only_when_the_roster_is_empty() {
    assert!(super::roster_allows_hide(&[]));
    let one = hamnava_core::agents::WorkerInfo {
        id: WorkerId(1),
        name: "a".into(),
        brief: "b".into(),
        tasks: Vec::new(),
        status: hamnava_core::agents::WorkerStatus::Done,
        finished: None,
    };
    assert!(!super::roster_allows_hide(&[one]));
}
