//! File › Import › WIA Support. Windows Image Acquisition is a Windows-only API for scanners and
//! cameras; Photoshop shows this item only on Windows. We register it cross-platform and report the
//! available acquisition devices — none off Windows, where the feature is unavailable. Actual WIA
//! device enumeration/transfer needs the Windows COM API plus hardware (not exercised here).

use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{Result, Session};

fn wia(_s: &mut Session, _p: &Value) -> Result<Value> {
    #[cfg(target_os = "windows")]
    {
        // A real implementation enumerates WIA devices via COM (IWiaDevMgr) and transfers an image
        // into a new document. No COM binding is wired yet, so report zero devices with
        // `enumerated: false`: the list is empty because nothing looked, not because no device is
        // connected, and the UI must not tell the user to check a cable it never queried (#13938).
        // Real enumeration sets `enumerated: true`.
        Ok(json!({"available": true, "enumerated": false, "devices": [], "note": "No WIA device can be found yet: WIA device enumeration is not yet wired"}))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(json!({"available": false, "devices": [], "note": "WIA scanner/camera import is available on Windows only"}))
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "file.import.wiaSupport",
        label: "WIA Support…",
        menu: &["File", "Import"],
        shortcut: None,
        params: r#"{} → {available, enumerated, devices, note}: acquire from a scanner/camera (Windows only)"#,
        enabled: |_s| Ok(()),
        journal: false,
        run: |s, p| wia(s, p),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_availability() {
        let mut s = crate::session();
        let r = s.execute("file.import.wiaSupport", json!({})).unwrap();
        assert!(r["devices"].is_array());
        assert_eq!(r["available"], cfg!(target_os = "windows"));
    }

    /// #13938: on Windows the result reports no device and says that no enumeration ran, so the
    /// UI does not present the empty list as a measured "no device connected".
    #[test]
    #[cfg(target_os = "windows")]
    fn windows_reports_no_device_with_a_reason() {
        let mut s = crate::session();
        let r = s.execute("file.import.wiaSupport", json!({})).unwrap();
        assert_eq!(r["devices"].as_array().map(Vec::len), Some(0), "no device is reported");
        assert_eq!(r["enumerated"], json!(false), "the empty list says nothing looked, not that no device is connected");
    }
}
