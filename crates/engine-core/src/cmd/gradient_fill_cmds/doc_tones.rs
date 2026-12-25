//! The tones a Gradient Fill layer's colours take in a Grayscale document (#32934).

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Fill;
use photocraft_io::gradient_bake;

use super::source_view;
use crate::Session;
use crate::color_cmds::SwatchGray;

/// How the active document takes a gradient's colour stops. In an 8- or 16-bit Grayscale document each colour becomes
/// the gray Edit > Fill paints it with ([`crate::color_cmds::swatch_in_doc`]) before the ramp is blended, so red to blue
/// runs evenly from one tone to the other, as the reference application's does. A gray stop keeps its level. Other
/// documents, and 32-bit Grayscale (not measured), keep the stops as they are.
pub struct DocTones(Option<SwatchGray>);

impl DocTones {
    pub fn of(s: &Session) -> Self {
        let measured = s.active().is_some_and(|st| st.doc.mode == ColorMode::Grayscale && matches!(st.doc.depth, SampleType::U8 | SampleType::U16));
        Self(if measured { SwatchGray::of(s) } else { None })
    }

    /// The gray is stored as an RGB colour on an 8-bit level, the precision the stop editors show and send back:
    /// setting the stops they read changes nothing.
    fn color(&self, c: Color) -> Color {
        let Some(gray) = &self.0 else { return c };
        let [r, g, b] = c.to_rgb();
        if r == g && g == b {
            return c;
        }
        gray.convert([r, g, b, c.alpha]).map_or(c, |[g, .., a]| {
            let g = (g * 255.0).round() / 255.0;
            Color::rgba(g, g, g, a)
        })
    }

    pub fn stops(&self, stops: Vec<(f32, Color)>) -> Vec<(f32, Color)> {
        stops.into_iter().map(|(t, c)| (t, self.color(c))).collect()
    }

    /// A gradient fill with its colours converted; one that keeps its own stops ([`source_view`]) has those converted
    /// and is baked again.
    pub fn fill(&self, mut f: Fill) -> Fill {
        if self.0.is_none() {
            return f;
        }
        if let Fill::Gradient { stops, opacity_stops, interpolation, .. } = &mut f {
            if let Some(src) = interpolation {
                let baked = gradient_bake::interpolation_matches(src, stops, opacity_stops);
                src.stops = self.stops(std::mem::take(&mut src.stops));
                if baked {
                    *stops = gradient_bake::bake_interpolation(src);
                    return f;
                }
            }
            *stops = self.stops(std::mem::take(stops));
        }
        f
    }

    /// [`Self::fill`] for `new`, an edit of `old`. An edit that leaves the colour stops alone (a dragged handle, say)
    /// keeps the tones the layer has, also in a file whose stops were converted differently.
    pub fn edited(&self, new: Fill, old: &Fill) -> Fill {
        let colors = |f: &Fill| match source_view(f) {
            Fill::Gradient { stops, .. } => stops,
            _ => Vec::new(),
        };
        if self.0.is_none() || colors(&new) == colors(old) { new } else { self.fill(new) }
    }
}
