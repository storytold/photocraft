//! Face detection (#3603): `image.detectFaces` reports the faces in the document, with their box and
//! five landmarks, to scripts and agents. [`photocraft_engine_core::faces`] finds them.

use photocraft_algo::faces::{self, Face};
use photocraft_engine_core::faces::{UNAVAILABLE, in_document};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

pub use photocraft_engine_core::faces::MIN_SCORE;

fn face_json(f: &Face) -> Value {
    let pt = |i: usize| json!([f.landmarks[i][0], f.landmarks[i][1]]);
    json!({
        "score": f.score,
        "rect": f.rect,
        "landmarks": {"rightEye": pt(0), "leftEye": pt(1), "nose": pt(2), "mouthRight": pt(3), "mouthLeft": pt(4)},
    })
}

fn detect_faces(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "image.detectFaces";
    let bad = |msg: &str| EngineError::BadParams { cmd: CMD.into(), msg: msg.into() };
    let min_score = match p.get("minScore") {
        None => MIN_SCORE,
        Some(v) => v.as_f64().filter(|v| (0.0..=1.0).contains(v)).ok_or_else(|| bad("minScore must be a number in 0..1"))? as f32,
    };
    let all_layers = match p.get("sampleAllLayers") {
        None => true,
        Some(v) => v.as_bool().ok_or_else(|| bad("sampleAllLayers must be true or false"))?,
    };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let found = in_document(&d.doc, d.active_layer, all_layers, min_score)?;
    Ok(json!({ "faces": found.iter().map(face_json).collect::<Vec<_>>() }))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "image.detectFaces",
        label: "Detect Faces",
        menu: &[],
        shortcut: None,
        params: r##"{"minScore":0..1=0.5,"sampleAllLayers":bool=true} → {"faces":[{"score","rect":[x,y,w,h],"landmarks":{"rightEye","leftEye","nose","mouthRight","mouthLeft"}: [x,y] each},…]} (best first; "rightEye" is the one on the image's left)"##,
        enabled: |s| {
            if !faces::AVAILABLE {
                return Err(UNAVAILABLE.into());
            }
            s.active().map(|_| ()).ok_or_else(|| "no document open".into())
        },
        run: detect_faces,
        journal: false,
    }]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn detect_faces_reports_no_faces_on_a_plain_image_and_validates_params() {
        let mut s = crate::session();
        assert!(s.execute("image.detectFaces", json!({})).is_err(), "no document");
        assert!(!s.is_enabled("image.detectFaces"));
        s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
        assert!(s.is_enabled("image.detectFaces"));
        s.execute("select.all", json!({})).unwrap();
        assert_eq!(s.execute("image.detectFaces", json!({})).unwrap(), json!({"faces": []}));
        assert_eq!(s.execute("image.detectFaces", json!({"minScore": 0, "sampleAllLayers": false})).unwrap(), json!({"faces": []}));
        // No history step of its own: Undo undoes the Select All before it.
        s.execute("edit.undo", json!({})).unwrap();
        assert!(s.active().unwrap().doc.selection.is_none());
        for bad in [json!({"minScore": 2}), json!({"minScore": "high"}), json!({"sampleAllLayers": 1})] {
            assert!(s.execute("image.detectFaces", bad.clone()).is_err(), "{bad}");
        }
    }
}
