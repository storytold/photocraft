use crate::cmd::{CommandSpec, Value, always, cmyk_param, color_param};

/// Tool state: foreground and background colors.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "tools.setColors",
            "Set Colors",
            [],
            None,
            r##"{"foreground":"#rrggbb"|[r,g,b,a?]? (components 0..1; values outside are clamped to 0..1),"background":same?,"foregroundCmyk":[c,m,y,k]? (inks 0..1 the foreground was picked as: a CMYK document is filled with exactly these),"backgroundCmyk":same?,"foregroundHsb":[h,s,b]? (H 0..360, S and B 0..100 the foreground was picked as: the Color Picker reopens on them while the colour is unchanged, so black keeps its hue),"backgroundHsb":same?}"##,
            always,
            |s, p| {
                let cmyk = |key: &str| cmyk_param("tools.setColors", p, key);
                let (fg_cmyk, bg_cmyk) = (cmyk("foregroundCmyk")?, cmyk("backgroundCmyk")?);
                let (fg_hsb, bg_hsb) = (hsb_param(p, "foregroundHsb")?, hsb_param(p, "backgroundHsb")?);
                // A sent array's components are clamped to 0..1 (#19691). Only an array of three or
                // more is read as a colour (hex is always in range); anything else falls back to the
                // stored colour, which is kept exactly.
                let unit = |key: &str, current: [f32; 4]| {
                    let sent = p.get(key).and_then(Value::as_array).is_some_and(|a| a.len() >= 3);
                    let c = color_param("tools.setColors", p, key, current)?;
                    Ok::<_, crate::EngineError>(if sent { c.map(|v| v.clamp(0.0, 1.0)) } else { c })
                };
                let foreground = unit("foreground", s.tools.foreground)?;
                let background = unit("background", s.tools.background)?;
                s.tools.foreground = foreground;
                s.tools.background = background;
                if p.get("foreground").is_some_and(|v| !v.is_null()) || fg_cmyk.is_some() || fg_hsb.is_some() {
                    s.tools.hsb_roles[0] = None;
                    if let Some(hsb) = fg_hsb {
                        s.tools.remember_role_hsb(0, hsb);
                    }
                }
                if p.get("foreground").is_some_and(|v| !v.is_null()) || fg_cmyk.is_some() {
                    s.tools.clear_role_cmyk(0);
                    if let Some(inks) = fg_cmyk {
                        s.tools.remember_role_cmyk(0, inks);
                        s.tools.remember_cmyk([foreground[0], foreground[1], foreground[2]], inks);
                    }
                }
                if p.get("background").is_some_and(|v| !v.is_null()) || bg_cmyk.is_some() || bg_hsb.is_some() {
                    s.tools.hsb_roles[1] = None;
                    if let Some(hsb) = bg_hsb {
                        s.tools.remember_role_hsb(1, hsb);
                    }
                }
                if p.get("background").is_some_and(|v| !v.is_null()) || bg_cmyk.is_some() {
                    s.tools.clear_role_cmyk(1);
                    if let Some(inks) = bg_cmyk {
                        s.tools.remember_role_cmyk(1, inks);
                        s.tools.remember_cmyk([background[0], background[1], background[2]], inks);
                    }
                }
                Ok(Value::Null)
            }
        ),
        cmd!("tools.swapColors", "Switch Foreground and Background Colors", [], Some("X"), "{}", always, |s, _| {
            std::mem::swap(&mut s.tools.foreground, &mut s.tools.background);
            s.tools.cmyk_roles[0].swap(0, 1);
            s.tools.hsb_roles.swap(0, 1);
            Ok(Value::Null)
        }),
        cmd!("tools.defaultColors", "Default Foreground and Background Colors", [], Some("D"), "{}", always, |s, _| {
            if s.tools.mask_targeted {
                s.tools.foreground = crate::ToolState::MASK_COLORS[0];
                s.tools.background = crate::ToolState::MASK_COLORS[1];
            } else {
                s.tools.foreground = [0.0, 0.0, 0.0, 1.0];
                s.tools.background = [1.0, 1.0, 1.0, 1.0];
            }
            s.tools.clear_role_cmyk(0);
            s.tools.clear_role_cmyk(1);
            s.tools.hsb_roles = [None; 2];
            Ok(Value::Null)
        }),
    ]
}

/// `key` as HSB values `[h, s, b]` (H 0..360, S and B 0..100), clamped; `None` when absent.
fn hsb_param(p: &Value, key: &str) -> crate::Result<Option<[f32; 3]>> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let values: Option<Vec<f32>> =
        v.as_array().filter(|a| a.len() == 3).and_then(|a| a.iter().map(|x| x.as_f64().filter(|x| x.is_finite()).map(|x| x as f32)).collect());
    match values.as_deref() {
        Some(&[h, s, b]) => Ok(Some([h.clamp(0.0, 360.0), s.clamp(0.0, 100.0), b.clamp(0.0, 100.0)])),
        _ => Err(crate::EngineError::BadParams { cmd: "tools.setColors".into(), msg: format!("`{key}` must be [h, s, b] numbers: H 0..360, S and B 0..100") }),
    }
}
