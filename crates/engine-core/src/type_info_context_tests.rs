//! The query scope is per-session, restores through every exit, and never targets edits.
use super::*;
use serde_json::json;

fn fixture() -> (Session, LayerId, LayerId) {
    let mut session = crate::session();
    session.execute("file.new", json!({"width":64,"height":48})).unwrap();
    let retained = session.active().unwrap().active_layer.unwrap();
    let worker = LayerId(session.execute("type.create", json!({"text":"WORKER"})).unwrap()["layer"].as_u64().unwrap());
    session.execute("layer.setProps", json!({"layer":worker.0,"visible":false})).unwrap();
    session.select_layer(retained).unwrap();
    (session, retained, worker)
}

#[test]
fn query_scope_is_lazy_and_restores_after_result_and_error() {
    let (mut session, _, worker) = fixture();
    assert!(session.type_info_context.is_none());
    assert!(session.execute("type.info", json!({})).is_err());
    assert!(session.type_info_context.is_none());
    session
        .with_type_info_target(worker, |session| {
            assert_eq!(session.execute("type.info", json!({}))?["text"], "WORKER");
            Ok(())
        })
        .unwrap();
    assert!(session.type_info_default_layer().is_none());
    let result: Result<()> = session.with_type_info_target(worker, |_| Err(crate::EngineError::Other("fixture error".into())));
    assert!(result.is_err());
    assert!(session.type_info_default_layer().is_none());
    assert!(session.execute("type.info", json!({})).is_err());
}

#[test]
fn nested_query_scope_and_unwind_restore_the_previous_target() {
    let (mut session, retained, first) = fixture();
    let second = LayerId(session.execute("type.create", json!({"text":"SECOND"})).unwrap()["layer"].as_u64().unwrap());
    session.execute("layer.setProps", json!({"layer":second.0,"visible":false})).unwrap();
    session.select_layer(retained).unwrap();
    session
        .with_type_info_target(first, |session| {
            session.with_type_info_target(second, |session| {
                assert_eq!(session.execute("type.info", json!({}))?["text"], "SECOND");
                Ok(())
            })?;
            assert_eq!(session.type_info_default_layer(), Some(first));
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _: Result<()> = session.with_type_info_target(second, |_| panic!("fixture unwind"));
            }));
            assert!(unwound.is_err());
            assert_eq!(session.type_info_default_layer(), Some(first));
            Ok(())
        })
        .unwrap();
    assert!(session.type_info_default_layer().is_none());
}

#[test]
fn query_scope_never_changes_explicit_selectors_or_mutation_targets() {
    let (mut session, retained, worker) = fixture();
    session
        .with_type_info_target(worker, |session| {
            assert_eq!(session.execute("type.info", json!({"layer":null}))?["text"], "WORKER");
            assert!(session.execute("type.info", json!({"layer":retained.0})).is_err());
            assert!(session.execute("type.info", json!({"layer":true})).is_err());
            let before = session.active().unwrap().doc.clone();
            assert!(session.execute("type.setStyle", json!({"size":24})).is_err());
            assert!(Arc::ptr_eq(&before, &session.active().unwrap().doc));
            assert_eq!(session.active().unwrap().active_layer, Some(retained));
            Ok(())
        })
        .unwrap();
}

#[test]
fn query_scope_cannot_cross_documents_or_revive_after_returning() {
    let (mut session, _, worker) = fixture();
    let original = session.active().unwrap().doc.clone();
    session
        .with_type_info_target(worker, |session| {
            let mut other = (*session.active().unwrap().doc).clone();
            other.id = DocId::fresh();
            // The other document deliberately has the same worker and retained layer IDs.
            session.add_document(other, None);
            assert!(session.type_info_default_layer().is_none());
            // Admission selects the clone's top Type layer. Its own ordinary query is valid.
            session.execute("type.edit", json!({"layer":worker.0,"text":"OTHER"}))?;
            assert_eq!(session.execute("type.info", json!({}))?["text"], "OTHER");
            session.set_active(0);
            assert!(Arc::ptr_eq(&original, &session.active().unwrap().doc));
            assert!(session.type_info_default_layer().is_none());
            assert!(session.execute("type.info", json!({})).is_err());
            Ok(())
        })
        .unwrap();
}

#[test]
fn invalid_worker_scopes_keep_ordinary_fallback_and_restore_a_valid_outer_scope() {
    let (mut session, retained, worker) = fixture();
    session
        .with_type_info_target(retained, |session| {
            assert!(session.type_info_context.is_none());
            assert!(session.execute("type.info", json!({})).is_err());
            Ok(())
        })
        .unwrap();
    session
        .with_type_info_target(worker, |session| {
            session.with_type_info_target(retained, |session| {
                assert!(session.type_info_default_layer().is_none());
                assert!(session.execute("type.info", json!({})).is_err());
                Ok(())
            })?;
            assert_eq!(session.type_info_default_layer(), Some(worker));
            Ok(())
        })
        .unwrap();
}
