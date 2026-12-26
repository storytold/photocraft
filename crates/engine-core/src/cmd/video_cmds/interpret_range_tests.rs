use super::*;
use photocraft_doc::LayerId;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    s
}

#[test]
fn interpret_rate_accepts_boundaries_and_fractional_values() {
    let mut s = session();
    let id = LayerId(s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    let command = "layer.videoLayers.interpretFootage";
    for fps in [1.0, 23.976, 1000.001, 5000.0] {
        s.execute(command, json!({"fps": fps})).unwrap();
        assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().fps, fps as f32);
    }
}

#[test]
fn interpret_rate_rejects_out_of_range_without_editing() {
    let mut s = session();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    let before = s.active().unwrap();
    let (doc, history) = (before.doc.clone(), before.history.past_len());
    for fps in [0.0, 0.999, 5000.001, 1e39] {
        assert!(s.execute("layer.videoLayers.interpretFootage", json!({"fps": fps})).is_err(), "{fps}");
        let after = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&after.doc, &doc));
        assert_eq!(after.history.past_len(), history);
    }
}

#[test]
fn interpret_rate_rounds_to_three_decimals() {
    let mut s = session();
    let id = LayerId(s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    for (fps, expected) in [(17.123456, 17.123_f32), (17.1236, 17.124_f32)] {
        s.execute("layer.videoLayers.interpretFootage", json!({"fps": fps})).unwrap();
        assert_eq!(s.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().fps, expected);
    }
}

#[test]
fn timeline_rate_limits_remain_unchanged() {
    let mut s = session();
    for fps in [0.5, 1000.0] {
        assert!(s.execute("timeline.create", json!({"fps": fps})).is_ok());
    }
    assert!(s.execute("timeline.create", json!({"fps": 1000.001})).is_err());
}

#[test]
fn new_video_file_rate_limits_remain_unchanged() {
    let mut s = session();
    let dir = std::env::temp_dir().join(format!("pc-interpret-range-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("frame.png");
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "png", &photocraft_io::ExportOptions::default()).unwrap().bytes;
    std::fs::write(&path, bytes).unwrap();
    let path = path.to_str().unwrap();
    let cmd = "layer.videoLayers.newVideoLayerFromFile";
    for fps in [0.5, 1000.0] {
        s.execute(cmd, json!({"path": path, "fps": fps})).unwrap();
    }
    let before = s.active().unwrap();
    let (doc, history) = (before.doc.clone(), before.history.past_len());
    assert!(s.execute(cmd, json!({"path": path, "fps": 1000.001})).is_err());
    let after = s.active().unwrap();
    assert_eq!(after.doc, doc);
    assert_eq!(after.history.past_len(), history);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy_out_of_range_rates_open_unchanged() {
    let mut s = session();
    let id = LayerId(s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap());
    for fps in [0.5_f32, 6000.0] {
        let mut doc = s.active().unwrap().doc.as_ref().clone();
        doc.layer_mut(id).unwrap().video.as_mut().unwrap().fps = fps;
        let bytes = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
        let mut reopened = crate::session();
        crate::cmd::file_cmds::open_bytes_as(&mut reopened, "legacy.pcraft", &bytes, None, None).unwrap();
        assert_eq!(reopened.active().unwrap().doc.layer(id).unwrap().video.as_ref().unwrap().fps, fps);
    }
}

#[test]
fn invalid_interpret_rate_preserves_floating_selection() {
    let mut s = session();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 1, "y": 1, "width": 5, "height": 5})).unwrap();
    s.execute("select.float", json!({"dx": 2, "dy": 0})).unwrap();
    let before = s.active().unwrap();
    let (doc, history) = (before.doc.clone(), before.history.past_len());
    assert_eq!(crate::float_cmds::floating(before).unwrap().offset, (2, 0));
    assert!(s.execute("layer.videoLayers.interpretFootage", json!({"fps": 0.5})).is_err());
    let after = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&after.doc, &doc));
    assert_eq!(after.history.past_len(), history);
    assert_eq!(crate::float_cmds::floating(after).unwrap().offset, (2, 0));
}
