use serde_json::json;

use super::authorize_engine_command;

#[test]
fn metadata_templates_allow_packets_but_never_grant_ambient_file_access() {
    for operation in [json!({"action":"export","base":"packet","fields":{"title":"draft"}}), json!({"action":"apply","packet":"packet","mode":"append"})] {
        assert!(authorize_engine_command("file.fileInfo", &json!({"template":operation})).is_ok());
    }
    for operation in [
        json!({"action":"list","folder":"outside"}),
        json!({"action":"list"}),
        json!({"action":"export","path":"outside.xmp"}),
        json!({"action":"apply","packet":"packet","path":"outside.xmp"}),
    ] {
        assert!(authorize_engine_command("file.fileInfo", &json!({"template":operation})).is_err());
    }
}
