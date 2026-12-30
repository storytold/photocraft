//! A failed Linux desktop launch must not poison the next launch's graphics policy.
#![cfg(target_os = "linux")]

#[test]
fn missing_display_does_not_leave_a_gpu_crash_marker() {
    let dir = std::env::temp_dir().join(format!("photocraft-no-display-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let prefs = br#"{"performance":{"gpuBackend":"vulkan","useGpu":true}}"#;
    std::fs::write(dir.join("preferences.json"), prefs).unwrap();

    let error = launch_without_display(&dir);
    assert!(!dir.join("gpu-starting.json").exists(), "a display error is not a GPU crash: {error}");
    assert_eq!(std::fs::read(dir.join("preferences.json")).unwrap(), prefs);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn missing_display_preserves_existing_gpu_crash_evidence() {
    let dir = std::env::temp_dir().join(format!("photocraft-no-display-prior-crash-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let marker = serde_json::json!({
        "backend": "vulkan", "adapter": "Test GPU", "adapterBackend": "vulkan",
        "driver": "test", "version": "test"
    });
    std::fs::write(dir.join("gpu-starting.json"), serde_json::to_vec(&marker).unwrap()).unwrap();
    launch_without_display(&dir);
    let restored: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("gpu-starting.json")).unwrap()).unwrap();
    assert_eq!(restored, marker, "a windowing error must not erase or advance prior GPU crash evidence");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Variables an add-on left behind ask for a control server that can't start: the launch goes on to
/// the window, here to the missing display, and the log file says why. With a flag it stops (#35237).
#[test]
fn a_control_server_only_variables_ask_for_does_not_stop_the_launch() {
    let dir = std::env::temp_dir().join(format!("photocraft-stale-control-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The log file's content depends on the filter, which a developer's own `RUST_LOG` would set.
    let vars = [("PHOTOCRAFT_CONTROL_PORT", "0"), ("PHOTOCRAFT_CONTROL_TOKEN", "invalid"), ("RUST_LOG", "error")];
    let (_, error) = launch_with(&dir, &[], &vars);
    let log = std::fs::read_to_string(dir.join("logs").join("photocraft.log")).unwrap();
    let (code, with_flag) = launch_with(&dir, &["--automation-read-root", dir.to_str().unwrap()], &vars);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(error.contains("WAYLAND_DISPLAY"), "the launch must reach the window: {error}");
    assert!(log.contains("cannot configure control authentication"), "the log file must say why: {log}");
    assert_eq!(code, Some(2), "a flag's control server must stop the launch: {with_flag}");
    assert!(with_flag.contains("cannot configure control authentication"), "{with_flag}");
}

fn launch_without_display(dir: &std::path::Path) -> String {
    let (_, error) = launch_with(dir, &[], &[]);
    assert!(error.contains("WAYLAND_DISPLAY") && error.contains("DISPLAY"), "expected a display error, got: {error}");
    error
}

/// The exit status and standard error of a launch with `args` and `vars` that fails, as every one without a display does.
fn launch_with(dir: &std::path::Path, args: &[&str], vars: &[(&str, &str)]) -> (Option<i32>, String) {
    let output = std::process::Command::new(crate::binary())
        .env("PHOTOCRAFT_CONFIG_DIR", dir)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("WGPU_BACKEND")
        .env_remove("PHOTOCRAFT_GPU_STARTUP_FAILURE")
        .env_remove("PHOTOCRAFT_CONTROL_PORT")
        .env_remove("PHOTOCRAFT_CONTROL_TOKEN")
        .env_remove("PHOTOCRAFT_CONTROL_TOKEN_FILE")
        .env_remove("PHOTOCRAFT_AUTOMATION_READ_ROOT")
        .env_remove("PHOTOCRAFT_AUTOMATION_WRITE_ROOT")
        .args(args)
        .envs(vars.iter().copied())
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "a desktop cannot open without a display");
    (output.status.code(), error.into_owned())
}
