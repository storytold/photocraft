use super::{HistoryLog, LogDetail};
use serde_json::json;

#[test]
fn history_log_detail_defaults_to_sessions_only() {
    assert_eq!(HistoryLog::default().detail, LogDetail::SessionsOnly);
    assert_eq!(LogDetail::default(), LogDetail::SessionsOnly);
    let empty: HistoryLog = serde_json::from_value(json!({})).unwrap();
    assert_eq!(empty.detail, LogDetail::SessionsOnly);
}

#[test]
fn stored_history_log_detail_is_kept() {
    let concise: HistoryLog = serde_json::from_value(json!({"detail": "concise"})).unwrap();
    assert_eq!(concise.detail, LogDetail::Concise);
    let detailed: HistoryLog = serde_json::from_value(json!({"detail": "detailed"})).unwrap();
    assert_eq!(detailed.detail, LogDetail::Detailed);
}
