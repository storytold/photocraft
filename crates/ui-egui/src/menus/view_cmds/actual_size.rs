//! Physical-size viewing. Logical UI scaling is deliberately absent from the PPI calculation.

use craft::behavior::{canvas::ZoomScheme, kurbo::Size};
use serde_json::{Value, json};

use crate::PhotocraftApp;

pub(super) fn invoke(app: &mut PhotocraftApp, ctx: &egui::Context, params: &Value) -> Result<Value, String> {
    let physical_ppi = display_ppi(ctx);
    apply(app, physical_ppi, params)
}

pub(super) fn apply(app: &mut PhotocraftApp, physical_ppi: Option<f64>, params: &Value) -> Result<Value, String> {
    if !params.as_object().is_some_and(|object| object.is_empty()) {
        return Err("Actual Size takes an empty parameter object".into());
    }
    let index = app.session.active_index().ok_or("Actual Size needs an open document")?;
    let doc = &app.session.documents().get(index).ok_or("no document")?.doc;
    let document_ppi = f64::from(doc.resolution_dpi);
    if !document_ppi.is_finite() || document_ppi <= 0.0 {
        return Err("Actual Size needs a positive document resolution".into());
    }
    let physical_ppi = physical_ppi.filter(|ppi| ppi.is_finite() && *ppi >= 1.0).map(f64::floor);
    let fallback = physical_ppi.is_none();
    let preferred = app.session.prefs().units_and_rulers.screen_resolution;
    let screen_ppi = physical_ppi.unwrap_or(if preferred >= 1.0 { preferred.floor() } else { preferred });
    let zoom = screen_ppi / document_ppi;
    if !zoom.is_finite() || zoom <= 0.0 {
        return Err("Actual Size needs a positive screen resolution".into());
    }
    let size = Size::new(f64::from(doc.size.width), f64::from(doc.size.height));
    let zoom = ZoomScheme::PHOTOSHOP.clamp(zoom, size) as f32;
    app.sync_views();
    let animate = app.session.prefs().general.animated_zoom;
    let view = app.ui.views.get_mut(index).ok_or("no document view")?;
    view.request_zoom_animation(animate);
    view.clear_pending();
    view.zoom = zoom;
    let message = if fallback {
        tl!("Actual Size uses Screen Resolution because the display's physical size is unavailable").to_string()
    } else {
        tl!("Actual Size uses the display's physical resolution").to_string()
    };
    app.ui.status = message.clone();
    app.ui.status_error = false;
    crate::panels::actions::runner::journal_view(app, "view.actualSize", params.clone());
    Ok(json!({"zoom": zoom, "screenPpi": screen_ppi, "fallback": fallback, "status": message}))
}

/// Invalid or absent device metrics must use the explicit Screen Resolution fallback.
#[cfg(any(test, target_os = "windows", target_os = "macos", target_os = "linux"))]
pub(super) fn physical_ppi(pixels: f64, millimeters: f64) -> Option<f64> {
    if !pixels.is_finite() || !millimeters.is_finite() || pixels <= 0.0 || millimeters <= 0.0 {
        return None;
    }
    let ppi = pixels * 25.4 / millimeters;
    (ppi.is_finite() && (1.0..=10000.0).contains(&ppi)).then_some(ppi.floor())
}

#[cfg(target_os = "windows")]
fn display_ppi(ctx: &egui::Context) -> Option<f64> {
    use winsafe::{HWND, prelude::*};

    let rect = ctx.input(|input| input.viewport().outer_rect)?;
    let scale = f64::from(ctx.pixels_per_point());
    let window = [f64::from(rect.left()) * scale, f64::from(rect.top()) * scale, f64::from(rect.right()) * scale, f64::from(rect.bottom()) * scale];
    if !window.iter().all(|value| value.is_finite()) {
        return None;
    }
    let desktop = HWND::NULL.GetDC().ok()?;
    let mut best = (0.0, None);
    desktop
        .EnumDisplayMonitors(None, |_, device, rect| {
            let width = (window[2].min(f64::from(rect.right)) - window[0].max(f64::from(rect.left))).max(0.0);
            let height = (window[3].min(f64::from(rect.bottom)) - window[1].max(f64::from(rect.top))).max(0.0);
            let area = width * height;
            if area > best.0 {
                best = (
                    area,
                    physical_ppi(f64::from(device.GetDeviceCaps(winsafe::co::GDC::HORZRES)), f64::from(device.GetDeviceCaps(winsafe::co::GDC::HORZSIZE))),
                );
            }
            true
        })
        .ok()?;
    best.1
}

#[cfg(target_os = "macos")]
fn display_ppi(ctx: &egui::Context) -> Option<f64> {
    use core_graphics::display::CGDisplay;

    let window = ctx.input(|input| input.viewport().outer_rect)?;
    let native = ctx.native_pixels_per_point().filter(|scale| scale.is_finite() && *scale > 0.0)?;
    let factor = f64::from(ctx.pixels_per_point() / native);
    let mut best = (0.0, None);
    for id in CGDisplay::active_displays().ok()? {
        let display = CGDisplay::new(id);
        let bounds = display.bounds();
        let width = (f64::from(window.right()) * factor).min(bounds.origin.x + bounds.size.width) - (f64::from(window.left()) * factor).max(bounds.origin.x);
        let height = (f64::from(window.bottom()) * factor).min(bounds.origin.y + bounds.size.height) - (f64::from(window.top()) * factor).max(bounds.origin.y);
        let area = width.max(0.0) * height.max(0.0);
        if area > best.0 {
            best = (area, physical_ppi(display.pixels_wide() as f64, display.screen_size().width));
        }
    }
    best.1
}

#[cfg(target_os = "linux")]
fn display_ppi(ctx: &egui::Context) -> Option<f64> {
    use x11rb::{connection::Connection, protocol::randr::ConnectionExt};

    // Xwayland's virtual outputs do not describe the native Wayland display's physical size.
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return None;
    }
    let window = ctx.input(|input| input.viewport().outer_rect)?;
    let factor = f64::from(ctx.pixels_per_point());
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let resources = connection.randr_get_screen_resources_current(root).ok()?.reply().ok()?;
    let mut best = (0.0, None);
    for output in resources.outputs {
        let output = connection.randr_get_output_info(output, resources.config_timestamp).ok()?.reply().ok()?;
        if output.crtc == 0 {
            continue;
        }
        let crtc = connection.randr_get_crtc_info(output.crtc, resources.config_timestamp).ok()?.reply().ok()?;
        let x = f64::from(crtc.x);
        let y = f64::from(crtc.y);
        let width = (f64::from(window.right()) * factor).min(x + f64::from(crtc.width)) - (f64::from(window.left()) * factor).max(x);
        let height = (f64::from(window.bottom()) * factor).min(y + f64::from(crtc.height)) - (f64::from(window.top()) * factor).max(y);
        let area = width.max(0.0) * height.max(0.0);
        if area > best.0 {
            let mode = resources.modes.iter().find(|mode| mode.id == crtc.mode)?;
            best = (area, physical_ppi(f64::from(mode.width), f64::from(output.mm_width)));
        }
    }
    best.1
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn display_ppi(_ctx: &egui::Context) -> Option<f64> {
    None
}
