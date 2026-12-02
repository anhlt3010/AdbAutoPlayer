mod support;

use std::sync::{Arc, Barrier};
use std::thread;

use support::{capture_logs, capture_records};
use tracing::Level;

fn emit() {
    tracing::info!("log capture probe");
}

fn emit_record(tag: usize) {
    tracing::warn!("record probe {tag}");
}

#[test]
fn an_event_first_seen_on_a_thread_without_capture_is_still_captured() {
    let (logs, _guard) = capture_logs();
    thread::spawn(emit).join().unwrap();
    emit();
    assert_eq!(
        logs.text().matches("log capture probe").count(),
        1,
        "{}",
        logs.text()
    );
}

#[test]
fn records_of_a_callsite_first_seen_elsewhere_are_captured() {
    let ((), records) = capture_records(|| {
        thread::spawn(|| emit_record(0)).join().unwrap();
        emit_record(1);
    });
    assert_eq!(
        records.all(),
        vec![(Level::WARN, "record probe 1".to_string())]
    );
}

#[test]
fn parallel_captures_only_see_their_own_thread() {
    let barrier = Arc::new(Barrier::new(4));
    let handles: Vec<_> = (0..4)
        .map(|tag| {
            let barrier = barrier.clone();
            thread::spawn(move || {
                capture_records(|| {
                    barrier.wait();
                    for _ in 0..50 {
                        emit_record(tag);
                    }
                    barrier.wait();
                })
                .1
                .all()
            })
        })
        .collect();
    for (tag, handle) in handles.into_iter().enumerate() {
        let records = handle.join().unwrap();
        assert_eq!(
            records,
            vec![(Level::WARN, format!("record probe {tag}")); 50]
        );
    }
}
