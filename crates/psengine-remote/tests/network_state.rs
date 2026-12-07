#[path = "support/network_model.rs"]
mod network_model;
use network_model::*;
fn trace(rows: &[[u8; 8]]) -> Vec<u8> {
    rows.iter().flatten().copied().collect()
}
#[test]
fn actual_udp_reordering_duplicates_future_ack_and_wrap_keep_one_ordered_delivery() {
    let result = exercise(&trace(&[
        [1, 2, 0, 3, 0, 0, 0, 0],
        [1, 0, 0, 1, 0, 0, 0, 0],
        [1, 1, 0, 2, 0, 0, 0, 0],
        [4, 0, 0, 0, 0, 0, 0, 0],
        [2, 9, 0, 0, 0, 0, 0, 0],
    ]));
    assert_eq!(result.data, 3);
    assert!(result.duplicate > 0);
    assert!(result.rejected > 0);
    assert!(!result.failed);
}
#[test]
fn bounded_sender_pressure_and_malformed_packets_preserve_the_connection() {
    let mut rows = vec![[0, 0, 0, 1, 2, 3, 4, 5]; 8];
    rows.push([3, 0, 0, 1, 2, 3, 4, 5]);
    let result = exercise(&trace(&rows));
    assert!(result.pressure > 0);
    assert!(result.rejected > 0);
    assert!(!result.failed);
}
#[test]
fn conflicting_duplicate_and_finish_with_a_gap_close_and_release() {
    for rows in [
        vec![[1, 0, 0, 1, 0, 0, 0, 0], [1, 0, 0, 2, 0, 0, 0, 0]],
        vec![[1, 1, 0, 1, 0, 0, 0, 0], [5, 0, 0, 0, 0, 0, 0, 0]],
    ] {
        assert!(exercise(&trace(&rows)).failed);
    }
}
#[test]
fn finish_switch_and_cancel_have_distinct_terminal_outcomes() {
    let finish = exercise(&trace(&[
        [1, 0, 0, 1, 0, 0, 0, 0],
        [5, 0, 0, 0, 0, 0, 0, 0],
    ]));
    assert!(finish.finished);
    assert!(!finish.failed);
    let switch = exercise(&trace(&[
        [6, 0, 0, 0, 0, 0, 0, 0],
        [8, 1, 0, 0, 0, 0, 0, 0],
    ]));
    assert_eq!(switch.switched, 1);
    assert!(exercise(&[7, 0, 0, 0, 0, 0, 0, 0]).failed);
}
