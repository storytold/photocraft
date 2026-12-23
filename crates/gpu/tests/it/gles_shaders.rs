//! #23355: on ARM Mali the WebGL2 backend refused to compile shaders whose GLSL holds an array type
//! (`float[6]`, `vec4[4]`), and the web build fell back to CPU rendering. The shaders keep their values in vectors
//! and fields, so the GLSL that naga writes for them has no array type.

use photocraft_testkit::gles::webgl2_array_types;

fn assert_no_arrays(name: &str, wgsl: &str) {
    let found = webgl2_array_types(wgsl).unwrap_or_else(|e| panic!("{name} does not translate to GLSL ES 3.00: {e}"));
    assert!(found.is_empty(), "{name} has array types in its WebGL2 GLSL:\n{}", found.join("\n"));
}

#[test]
fn the_compose_shader_has_no_array_types_on_webgl2() {
    assert_no_arrays("compose.wgsl", photocraft_gpu::SHADER);
}

#[test]
fn the_camera_raw_shaders_have_no_array_types_on_webgl2() {
    assert_no_arrays("camera_raw.wgsl", photocraft_gpu::CAMERA_RAW_SHADER);
    let tone = format!("{}\n{}", photocraft_gpu::CAMERA_RAW_TONE_SHADER, photocraft_gpu::CAMERA_RAW_FILTERS_SHADER);
    assert_no_arrays("camera_raw_tone.wgsl", &tone);
}

/// The check finds what Mali refuses, so the tests above can fail.
#[test]
fn the_check_finds_an_array_constructor_and_declaration() {
    let wgsl = "@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    var w = array<f32, 2>(p.x, p.y);
    return vec4(w[u32(p.z) & 1u]);
}";
    assert!(!webgl2_array_types(wgsl).unwrap_or_default().is_empty());
}
