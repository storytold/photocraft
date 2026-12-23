//! What a WGSL module becomes on the WebGL2 backend: the GLSL ES 3.00 that naga writes for each of its vertex and
//! fragment entry points, and the array types in it.
//!
//! Some GLSL ES compilers (ARM Mali, #23355) refuse an array type that carries no precision qualifier, in a
//! declaration and in a constructor such as `float[2](a, b)`, and GLSL ES allows no qualifier on a constructor. A
//! shader that the web build may run on such a GPU must therefore come out of naga without array types.

use naga::back::glsl;

/// The GLSL ES 3.00 (WebGL2) source naga writes for each vertex and fragment entry point of `wgsl`, with the entry
/// point's name. Compute entry points are skipped: WebGL2 has none.
pub fn webgl2_sources(wgsl: &str) -> Result<Vec<(String, String)>, String> {
    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.emit_to_string(wgsl))?;
    let info =
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).map_err(|e| format!("{e:?}"))?;
    let options = glsl::Options {
        version: glsl::Version::Embedded { version: 300, is_webgl: true },
        writer_flags: glsl::WriterFlags::ADJUST_COORDINATE_SPACE,
        ..glsl::Options::default()
    };
    let mut out = Vec::new();
    for ep in module.entry_points.iter().filter(|ep| ep.stage != naga::ShaderStage::Compute) {
        let pipeline = glsl::PipelineOptions { shader_stage: ep.stage, entry_point: ep.name.clone(), multiview: None };
        let mut text = String::new();
        glsl::Writer::new(&mut text, &module, &info, &options, &pipeline, naga::proc::BoundsCheckPolicies::default())
            .and_then(|mut w| w.write().map(|_| ()))
            .map_err(|e| format!("{}: {e:?}", ep.name))?;
        out.push((ep.name.clone(), text));
    }
    Ok(out)
}

/// GLSL's built-in value types, the only element types the shaders use.
fn is_glsl_type(word: &str) -> bool {
    let vector = |prefix: &str| word.strip_prefix(prefix).is_some_and(|n| matches!(n, "2" | "3" | "4"));
    let matrix = word.strip_prefix("mat").is_some_and(|n| {
        let mut parts = n.split('x');
        parts.next().is_some_and(|c| matches!(c, "2" | "3" | "4")) && parts.all(|r| matches!(r, "2" | "3" | "4"))
    });
    matches!(word, "float" | "int" | "uint" | "bool") || ["vec", "ivec", "uvec", "bvec"].iter().any(|p| vector(p)) || matrix
}

/// The word that ends at byte `end` of `line`, after any spaces.
fn word_before(line: &str, end: usize) -> &str {
    let head = line[..end].trim_end();
    let start = head.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(0, |i| i + 1);
    &head[start..]
}

/// The lines of `glsl` that hold an array type: a constructor or return type such as `float[2]`, or a declaration
/// such as `vec4 f[4]`. Indexing (`v[i]`, `m[0]`) is not an array type and is not reported.
pub fn array_type_lines(glsl: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in glsl.lines() {
        let bytes = line.as_bytes();
        let typed = bytes.iter().enumerate().filter(|(_, b)| **b == b'[').any(|(open, _)| {
            let digits = bytes[open + 1..].iter().take_while(|b| b.is_ascii_digit()).count();
            if digits == 0 || bytes.get(open + 1 + digits) != Some(&b']') {
                return false;
            }
            let name = word_before(line, open);
            if is_glsl_type(name) {
                return true;
            }
            let name_start = line[..open].trim_end().len() - name.len();
            !name.is_empty() && is_glsl_type(word_before(line, name_start))
        });
        if typed {
            found.push(line.trim().to_string());
        }
    }
    found
}

/// Every line with an array type in the WebGL2 sources of `wgsl`, with its entry point.
pub fn webgl2_array_types(wgsl: &str) -> Result<Vec<String>, String> {
    Ok(webgl2_sources(wgsl)?.into_iter().flat_map(|(ep, glsl)| array_type_lines(&glsl).into_iter().map(move |l| format!("{ep}: {l}"))).collect())
}
