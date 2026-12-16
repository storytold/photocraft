use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use craft_testkit::image::{PngLimits, Rgba8, write_png};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::TestResult;
use crate::desktop::{Desktop, Pixel, Point, canvas};
use crate::harness::{Case, Report, ensure, run};

#[derive(Deserialize)]
pub(crate) struct Marker {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) marker: [i32; 4],
    rgba: [u8; 4],
    pub(crate) horizontal_offset: i32,
}

impl Marker {
    pub(crate) fn load(case: &Case) -> TestResult<Self> {
        let fixture: Self = case.fixture()?;
        let [left, top, right, bottom] = fixture.marker;
        ensure(
            (0..right).contains(&left)
                && (0..bottom).contains(&top)
                && right <= fixture.width
                && bottom <= fixture.height
                && fixture.width <= 1024
                && fixture.height <= 1024
                && (1..fixture.width).contains(&fixture.horizontal_offset),
            "invalid geometry for the authored marker fixture",
        )?;
        Ok(fixture)
    }

    pub(crate) fn centers(&self) -> [Point; 2] {
        let [left, top, right, bottom] = self.marker;
        let x = (left + right) / 2;
        let y = (top + bottom) / 2;
        [[x, y], [x + self.horizontal_offset, y]]
    }

    pub(crate) fn size(&self) -> [i32; 2] {
        [self.width, self.height]
    }

    pub(crate) fn write(&self, path: &Path) -> TestResult<()> {
        let [left, top, right, bottom] = self.marker.map(|coordinate| coordinate as usize);
        let mut pixels = vec![[0; 4]; (self.width * self.height) as usize];
        for row in top..bottom {
            let offset = row * self.width as usize;
            pixels[offset + left..offset + right].fill(self.rgba);
        }
        write_png(path, Rgba8::new(self.width as u32, self.height as u32, pixels.as_flattened())?, PngLimits::default())?;
        Ok(())
    }

    pub(crate) fn capture<const N: usize>(&self, case: &Case, desktop: &mut Desktop, name: &str, points: [Point; N], evidence: &str) -> TestResult<[Pixel; N]> {
        let state = desktop.wait_for_document(Some(name))?;
        self.observe(case, desktop, &state, points, evidence)
    }

    pub(crate) fn observe<const N: usize>(
        &self,
        case: &Case,
        desktop: &mut Desktop,
        state: &Value,
        points: [Point; N],
        evidence: &str,
    ) -> TestResult<[Pixel; N]> {
        let pixels = desktop.sample(points)?;
        let document = &state["document"];
        let size = json!([document["width"], document["height"]]);
        case.save_json(
            evidence,
            &json!({
                "size": size,
                "sample_points": points.as_slice(),
                "rgba": pixels.as_slice(),
                "canvas": canvas(state),
                "history": document["history"]
            }),
        )?;
        ensure(size == json!(self.size()), "document size changed")?;
        Ok(pixels)
    }
}

pub(crate) fn named_layer<'a>(document: &'a Value, name: &str) -> TestResult<&'a Value> {
    let layers = document["layers"].as_array().ok_or("document did not report its layers")?;
    let mut matches = layers.iter().filter(|layer| layer["name"] == name);
    let layer = matches.next().ok_or_else(|| format!("document lost layer {name}"))?;
    ensure(matches.next().is_none(), format!("document has multiple layers named {name}"))?;
    Ok(layer)
}

pub(crate) fn expect_marker(marked: Pixel, empty: Pixel) -> TestResult<()> {
    let [red, green, blue, alpha] = marked;
    ensure(
        alpha > 0.95 && red > green + 0.4 && red > blue + 0.4 && empty[3] < 0.05,
        format!("expected an opaque red marker and transparent background, got {marked:?} and {empty:?}"),
    )
}

#[test]
fn document_save_smoke() -> TestResult<()> {
    run(exercise_save)
}

fn exercise_save(case: &Case, report: &mut Report) -> TestResult<()> {
    let marker = Marker::load(case)?;
    let documents = case.prepare_documents("")?;
    let (png, psd) = ("marker.png", "marker.psd");
    marker.write(&documents.join(png))?;
    let points = marker.centers();
    let mut desktop = Desktop::start(case, &documents, "desktop.log")?;

    report.check("packaged-image-opens", || {
        desktop.wait_for_document(None)?;
        desktop.open(png)?;
        let [marked, empty] = marker.capture(case, &mut desktop, png, points, "opened.json")?;
        expect_marker(marked, empty)
    })?;

    report.check("free-transform-moves-marker", || {
        // Start with a file-backed document, so Save targets its existing PSD path.
        desktop.save(psd)?;
        desktop.menu("file.close")?;
        desktop.wait_for_document(None)?;
        desktop.open(psd)?;
        desktop.wait_for_document(Some(psd))?;
        desktop.call("ui.set", json!({"zoom": 3.0}))?;
        desktop.menu("edit.freeTransform")?;
        let [[center_x, y], _] = points;
        // Grab the shape interior, away from the handles and reference point.
        let x = (marker.marker[0] + center_x) / 2;
        let offset = marker.horizontal_offset;
        let events = [("down", x), ("move", x + offset / 2), ("move", x + offset), ("up", x + offset)]
            .map(|(kind, x)| json!({"kind": kind, "x": x, "y": y, "wait": 0.05}));
        desktop.call("ui.pointer", json!({"events": events}))?;
        // The RPC enqueues a paced gesture. Allow it to reach the canvas before confirmation.
        thread::sleep(Duration::from_millis(350));
        let confirm = ["down", "up"].map(|kind| json!({"kind": kind, "x": -4, "y": y, "wait": 0.05}));
        desktop.call("ui.pointer", json!({"events": confirm}))?;
        wait_for_transform(&mut desktop, points)?;
        desktop.call("app.save", json!({}))?;
        let [old, new] = marker.capture(case, &mut desktop, psd, points, "transformed.json")?;
        expect_marker(new, old)
    })?;
    desktop.finish()?;
    fs::copy(documents.join(psd), case.evidence().join(psd))?;

    report.check("saved-transform-survives-reopen", || {
        let mut desktop = Desktop::start(case, &documents, "relaunch.log")?;
        desktop.open(psd)?;
        let [old, new] = marker.capture(case, &mut desktop, psd, points, "reopened.json")?;
        expect_marker(new, old)?;
        desktop.finish()
    })
}

fn wait_for_transform(desktop: &mut Desktop, points: [Point; 2]) -> TestResult<()> {
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        let [old, new] = desktop.sample(points)?;
        if old[3] < 0.05 && new[3] > 0.95 {
            return expect_marker(new, old);
        }
        thread::sleep(Duration::from_millis(40));
    }
    Err("the Free Transform job did not commit the moved marker".into())
}

#[test]
fn psd_live_shape_roundtrip() -> TestResult<()> {
    run(exercise_shape)
}

fn exercise_shape(case: &Case, report: &mut Report) -> TestResult<()> {
    let marker = Marker::load(case)?;
    let documents = case.prepare_documents("")?;
    let (png, psd) = ("shape-source.png", "live-rectangle.psd");
    marker.write(&documents.join(png))?;
    let [left, top, right, bottom] = marker.marker;
    let (width, height) = (right - left, bottom - top);
    let shape_x = left + marker.horizontal_offset;
    let y = (top + bottom) / 2;
    let points = [[shape_x + width / 4, y], [shape_x + width * 3 / 4, y]];
    let name = "Editable rectangle";

    let mut desktop = Desktop::start(case, &documents, "desktop.log")?;
    desktop.open(png)?;
    let original = marker.capture(case, &mut desktop, png, points, "before-shape.json")?;
    ensure(original.iter().all(|pixel| pixel[3] < 0.05), "the shape area must start transparent")?;
    let shape = desktop.engine("shape.create", json!({"kind": "rect", "name": name, "rect": [shape_x, top, width, height], "fill": "#14b432"}))?;
    ensure(shape["kind"] == "rect" && shape["live"]["kind"] == "rect", "fixture did not create a live rectangle")?;
    case.save_json("created-shape.json", &shape)?;
    desktop.save(psd)?;
    desktop.menu("file.close")?;
    desktop.wait_for_document(None)?;
    fs::copy(documents.join(psd), case.evidence().join(psd))?;

    let layer = report.check("psd-reopens-with-live-rectangle", || {
        desktop.open(psd)?;
        let state = desktop.wait_for_document(Some(psd))?;
        let layer = named_layer(&state["document"], name)?["id"].clone();
        let reopened = desktop.engine("shape.info", json!({"layer": layer}))?;
        case.save_json("reopened-shape.json", &reopened)?;
        ensure(reopened["kind"] == "rect" && reopened["live"] == shape["live"] && reopened["bounds"] == shape["bounds"], "PSD did not preserve live geometry")?;
        for pixel in marker.observe(case, &mut desktop, &state, points, "reopened-pixels.json")? {
            expect_green(pixel)?;
        }
        Ok(layer)
    })?;

    report.check("reopened-rectangle-remains-editable", || {
        desktop.engine("shape.edit", json!({"layer": layer, "rect": [shape_x, top, width / 2, height]}))?;
        let [inside, outside] = marker.capture(case, &mut desktop, psd, points, "resized-pixels.json")?;
        expect_green(inside)?;
        ensure(outside[3] < 0.05, format!("resize left pixels inside the old rectangle: {outside:?}"))
    })?;
    desktop.finish()
}

fn expect_green(pixel: Pixel) -> TestResult<()> {
    let [red, green, blue, alpha] = pixel;
    ensure(alpha > 0.95 && green > red + 0.4 && green > blue + 0.4, format!("expected the live shape's green fill, got {pixel:?}"))
}
