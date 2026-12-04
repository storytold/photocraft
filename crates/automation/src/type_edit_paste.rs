//! Type-edit paste over the control channel (#18254).
//!
//! `edit.paste` while editing type inserts clipboard text in memory. It never opens a path, so
//! the automation authorize policy treats it like other in-document Edit commands.

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::workspace::{authorize_desktop_engine_command, authorize_engine_command};

    #[test]
    fn edit_paste_is_allowed_over_the_control_channel() {
        assert!(authorize_engine_command("edit.paste", &json!({})).is_ok());
        assert!(authorize_desktop_engine_command("edit.paste", &json!({})).is_ok());
        assert!(authorize_engine_command("edit.paste", &json!({"center": [0.0, 0.0]})).is_ok());
    }
}
