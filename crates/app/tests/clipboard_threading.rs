const CLIPBOARD: &str = include_str!("../src/clipboard.rs");
const NATIVE_PREVIEW: &str = include_str!("../../mac/src/clipboard/preview.rs");

fn body(name: &str) -> &str {
    CLIPBOARD
        .split_once(&format!("fn {name}("))
        .expect("clipboard method exists")
        .1
        .split_once("\n    }")
        .expect("clipboard method has a body")
        .0
}

#[test]
fn image_writes_and_both_bulk_clears_run_on_workers() {
    assert!(body("stage_capture").contains("stager.stage_image"));
    assert!(body("clear_history").contains("background_spawn"));
    assert!(body("apply").contains("self.clear_history("));
    assert!(body("handle").contains("self.clear_history("));
}

#[test]
fn indexed_search_runs_on_a_worker() {
    assert!(body("search").contains("background_spawn"));
    assert!(!body("search").contains(".search(query, filter)"));
}

#[test]
fn file_preview_waits_without_a_worker_and_cancels_when_replaced() {
    let preview = body("file_preview");
    assert!(!preview.contains("recv_timeout"));
    assert!(preview.contains("receiver.recv().await"));
    assert!(body("inspect").contains("self.file_preview_task.take()"));
    assert!(NATIVE_PREVIEW.contains("cancelRequest(&self.request)"));
}

#[test]
fn finder_accessibility_runs_on_workers() {
    let finder = body("route_finder");
    let image = body("save_image");
    assert!(
        finder
            .split_once("background_spawn")
            .is_some_and(|(_, work)| work.contains("mac::finder_focus"))
    );
    assert!(
        image
            .split_once("offload")
            .is_some_and(|(_, work)| work.contains("mac::finder_accepts_image"))
    );
}

#[test]
fn the_same_query_and_filter_can_run_again_after_indexed_search_finishes() {
    let dispatch = body("handle");
    assert!(dispatch.contains("requested == &query && *kind == filter"));
    assert!(dispatch.contains("if !already_requested"));

    let completed = body("search")
        .split_once("let results = task.await;")
        .expect("search waits for its worker")
        .1;
    let (release, _) = completed
        .split_once("let screen = clipboard.screen.read(cx);")
        .expect("search checks whether the results are current");
    assert!(
        release.contains("clipboard.indexed_search.take();"),
        "only an in-flight search may suppress the same query and filter"
    );
}

#[test]
fn failed_quick_look_requests_allow_the_same_entry_to_retry() {
    let preview = body("file_preview");
    let (receive, completion) = preview
        .split_once("cx.update(|cx|")
        .expect("preview completes on the main thread");
    assert!(
        !receive.contains("else { return }"),
        "a missing or timed-out image must reach cleanup"
    );
    let (_, failure) = completion
        .split_once("} else if")
        .expect("failed previews have a cleanup path");
    assert!(failure.contains("*active == id"));
    assert!(failure.contains("clipboard.file_preview_task.take();"));
}
