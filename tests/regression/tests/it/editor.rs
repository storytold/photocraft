use serde_json::{Value, json};

use crate::TestResult;
use crate::desktop::{Desktop, Pixel};
use crate::document::{Marker, named_layer};
use crate::harness::{Case, Report, ensure, run};

#[test]
fn desktop_pixels_and_masks() -> TestResult<()> {
    run(|case, report| {
        let marker = Marker::load(case)?;
        let documents = case.prepare_documents("")?;
        for name in ["composite.png", "selection.png", "symmetry.png"] {
            marker.write(&documents.join(name))?;
        }
        let mut desktop = Desktop::start(case, &documents, "editor.log")?;
        compositing(case, report, &marker, &mut desktop)?;
        selection(case, report, &marker, &mut desktop)?;
        symmetry(case, report, &marker, &mut desktop)?;
        desktop.finish()
    })
}

fn compositing(case: &Case, report: &mut Report, marker: &Marker, desktop: &mut Desktop) -> TestResult<()> {
    let name = "composite.png";
    let [left, top, right, bottom] = marker.marker;
    let [[x, y], _] = marker.centers();
    let points = [[x, y], [right + 8, y]];
    desktop.open(name)?;
    let [base, _] = marker.capture(case, desktop, name, points, "base-composite.json")?;
    let layer = desktop
        .engine("shape.create", json!({"kind": "rect", "rect": [left, top, right - left + 16, bottom - top], "name": "Shading", "fill": "#808080"}))?["layer"]
        .clone();

    let shaded = report.check("multiply-darkens-the-underlying-color", || {
        desktop.engine("layer.setProps", json!({"layer": layer, "blend": "Multiply"}))?;
        let [shaded, outside] = marker.capture(case, desktop, name, points, "multiply.json")?;
        opaque(shaded, 0)?;
        ensure(shaded[0] < base[0] - 0.15 && outside[3] > 0.95, format!("Multiply failed to darken the red base: {base:?} -> {shaded:?}"))?;
        Ok(shaded)
    })?;

    report.check("clipping-confines-composite-to-base", || {
        desktop.engine("layer.createClippingMask", json!({"layer": layer}))?;
        let [clipped, outside] = marker.capture(case, desktop, name, points, "clipped.json")?;
        ensure(clipped == shaded, "clipping changed the blend inside the base")?;
        transparent(outside)
    })?;

    let softened = report.check("clipped-fill-opacity-exposes-the-base", || {
        desktop.engine("layer.setProps", json!({"layer": layer, "fill": 0.4}))?;
        let [softened, outside] = marker.capture(case, desktop, name, points, "clipped-fill.json")?;
        ensure(shaded[0] < softened[0] && softened[0] < base[0], "reducing fill did not expose the base color")?;
        transparent(outside)?;
        Ok(softened)
    })?;

    report.check("clipped-multiply-survives-psd-reload", || {
        let psd = "clipped-multiply.psd";
        desktop.save(psd)?;
        desktop.menu("file.close")?;
        desktop.wait_for_document(None)?;
        desktop.open(psd)?;
        let state = desktop.wait_for_document(Some(psd))?;
        let layer = named_layer(&state["document"], "Shading")?;
        ensure(layer["clipped"] == true && layer["blend"] == "Multiply", "PSD lost the shading layer's clipping or blend mode")?;
        let [reopened, outside] = marker.observe(case, desktop, &state, points, "clipped-reopened.json")?;
        ensure(reopened == softened, "PSD changed the clipped composite")?;
        transparent(outside)?;
        desktop.menu("file.close")?;
        desktop.wait_for_document(None)?;
        Ok(())
    })
}

fn selection(case: &Case, report: &mut Report, marker: &Marker, desktop: &mut Desktop) -> TestResult<()> {
    let name = "selection.png";
    let [left, top, _, bottom] = marker.marker;
    let [[x, y], _] = marker.centers();
    let points = [[x - 8, y], [x + 8, y]];
    desktop.open(name)?;
    desktop.wait_for_document(Some(name))?;
    desktop.engine("select.rect", json!({"x": left, "y": top, "width": x - left, "height": bottom - top}))?;

    let [inside, outside] = report.check("fill-respects-marquee-boundary", || {
        desktop.engine("edit.fill", json!({"contents": "color", "color": "#2040e0"}))?;
        let [inside, outside] = marker.capture(case, desktop, name, points, "selection-fill.json")?;
        opaque(inside, 2)?;
        opaque(outside, 0)?;
        Ok([inside, outside])
    })?;

    report.check("undo-redo-restores-selected-pixels", || {
        desktop.engine("edit.undo", json!({}))?;
        let undone = marker.capture(case, desktop, name, points, "selection-undo.json")?;
        ensure(undone == [outside, outside], "undo changed the unselected region")?;
        desktop.engine("edit.redo", json!({}))?;
        let restored = marker.capture(case, desktop, name, points, "selection-redo.json")?;
        ensure(restored == [inside, outside], "redo did not restore the selective fill")
    })?;

    report.check("selection-mask-preserves-pixels-underneath", || {
        desktop.engine("layer.layerMask.revealSelection", json!({}))?;
        let [masked, hidden] = marker.capture(case, desktop, name, points, "selection-mask.json")?;
        ensure(masked == inside, "mask changed the selected pixels")?;
        transparent(hidden)?;
        desktop.engine("layer.layerMask.enabled", json!({"enabled": false}))?;
        let revealed = marker.capture(case, desktop, name, points, "mask-disabled.json")?;
        ensure(revealed == [inside, outside], "disabling the mask did not reveal the intact pixels")?;

        // Undo the toggle before undoing the original Reveal Selection command.
        desktop.engine("edit.undo", json!({}))?;
        let remasked = marker.capture(case, desktop, name, points, "mask-reenabled.json")?;
        ensure(remasked == [masked, hidden], "undoing the disable did not restore the mask")?;
        desktop.engine("edit.undo", json!({}))?;
        let restored = marker.capture(case, desktop, name, points, "mask-undo.json")?;
        ensure(restored == [inside, outside], "removing the mask did not reveal the original pixels")
    })?;

    report.check("select-and-mask-previews-at-both-qualities", || {
        desktop.menu("select.selectAndMask")?;
        refine(desktop, json!({"refine": {"feather": 2.0, "output": "selection"}, "highQuality": false}))?;
        let fast = refine(desktop, json!({"waitPreview": true}))?;
        refine(desktop, json!({"highQuality": true}))?;
        let detailed = refine(desktop, json!({"waitPreview": true}))?;
        case.save_json("mask-previews.json", &json!({"fast": fast, "detailed": detailed}))?;
        ensure(
            fast["previewReady"] == true && detailed["previewReady"] == true && fast["highQuality"] == false && detailed["highQuality"] == true,
            "Select and Mask did not finish both previews",
        )
    })?;

    report.check("select-and-mask-commits-a-feathered-selection", || {
        refine(desktop, json!({"commit": true}))?;
        desktop.engine("edit.fill", json!({"contents": "color", "color": "#14b432"}))?;
        let [selected, edge, untouched] = marker.capture(case, desktop, name, [[x - 8, y], [x, y], [x + 8, y]], "mask-feather.json")?;
        opaque(selected, 1)?;
        ensure(
            untouched == outside && untouched[1] < edge[1] && edge[1] < selected[1],
            format!("committed feather did not blend the boundary: {selected:?}, {edge:?}, {untouched:?}"),
        )
    })
}

fn refine(desktop: &mut Desktop, options: Value) -> TestResult<Value> {
    desktop.call("ui.menu.invoke", json!({"id": "select.selectAndMask", "params": {"ui": options}}))
}

fn symmetry(case: &Case, report: &mut Report, marker: &Marker, desktop: &mut Desktop) -> TestResult<()> {
    let name = "symmetry.png";
    let [left, top, _, _] = marker.marker;
    let axis = marker.width / 2;
    let x = left - 8;
    let y = top - 12;
    let reflection = 2 * axis - x;
    desktop.open(name)?;
    desktop.wait_for_document(Some(name))?;
    desktop.engine("layer.new.layer", json!({"name": "Symmetry ink"}))?;

    report.check("symmetry-renders-both-brush-strokes", || {
        desktop.engine("paint.setSymmetry", json!({"mode": "vertical", "center": [axis, y]}))?;
        green_stroke(desktop, x, y)?;
        let [primary, mirrored] = marker.capture(case, desktop, name, [[x, y], [reflection, y]], "symmetric-stroke.json")?;
        opaque(primary, 1)?;
        opaque(mirrored, 1)?;
        ensure(primary == mirrored, "the mirrored stroke differs from the original")
    })?;

    report.check("disabling-symmetry-stops-mirroring", || {
        desktop.engine("paint.symmetryDisable", json!({}))?;
        let shifted = y + 56;
        green_stroke(desktop, x, shifted)?;
        let [primary, other] = marker.capture(case, desktop, name, [[x, shifted], [reflection, shifted]], "asymmetric-stroke.json")?;
        opaque(primary, 1)?;
        transparent(other)
    })
}

fn green_stroke(desktop: &mut Desktop, x: i32, y: i32) -> TestResult<()> {
    let points: Vec<_> = (y - 8..=y + 8).step_by(4).map(|y| json!([x, y, 1.0])).collect();
    desktop.engine("paint.stroke", json!({"points": points, "size": 8, "color": "#20b440"}))?;
    Ok(())
}

fn opaque(pixel: Pixel, channel: usize) -> TestResult<()> {
    let dominates = pixel[..3].iter().enumerate().all(|(index, component)| index == channel || pixel[channel] > component + 0.15);
    ensure(pixel[3] > 0.95 && dominates, format!("expected opaque channel {channel} to dominate: {pixel:?}"))
}

fn transparent(pixel: Pixel) -> TestResult<()> {
    ensure(pixel[3] < 0.05, format!("expected transparent pixels: {pixel:?}"))
}
