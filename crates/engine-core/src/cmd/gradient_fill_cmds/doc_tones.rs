//! The tones a Gradient Fill layer's colours take in a Grayscale document (#32934).

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Fill;
use photocraft_io::gradient_bake;

use super::source::converted;
use super::source_view;
use crate::Session;
use crate::color_cmds::SwatchGray;

/// How the active document takes a gradient's colour stops. In an 8- or 16-bit Grayscale document each colour becomes
/// the gray, to the nearest 8-bit level, that Edit > Fill paints it with ([`crate::color_cmds::swatch_in_doc`]) before the ramp is blended, so red to blue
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
        self.stops_except(stops, &[])
    }

    /// [`Self::stops`], with a colour the layer already has (`kept`, with its location) taking that colour's exact tone
    /// and keeping its own alpha, so moving or fading the stop still works. A colour the layer has to the last bit is
    /// matched first; [`shown`] matches only a colour parsed back from the stop editor's 8-bit value, and of the tones
    /// that display alike the one at the stop's own location wins, so a stop sent back as it was keeps its own tone.
    fn stops_except(&self, stops: Vec<(f32, Color)>, kept: &[(f32, Color)]) -> Vec<(f32, Color)> {
        let tone = |t: f32, c: Color| {
            let exact = kept.iter().find(|(_, k)| k.to_rgb() == c.to_rgb());
            let alike = || kept.iter().filter(|(_, k)| shown(k) == shown(&c));
            match exact.or_else(|| alike().find(|(kt, _)| *kt == t)).or_else(|| alike().next()) {
                Some((_, k)) => {
                    let [r, g, b] = k.to_rgb();
                    Color::rgba(r, g, b, c.alpha)
                }
                None => self.color(c),
            }
        };
        stops.into_iter().map(|(t, c)| (t, tone(t, c))).collect()
    }

    /// A gradient fill with its colours converted; one that keeps its own stops ([`source_view`]) has those converted
    /// and is baked again.
    pub fn fill(&self, f: Fill) -> Fill {
        self.fill_except(f, &[])
    }

    fn fill_except(&self, mut f: Fill, kept: &[(f32, Color)]) -> Fill {
        if self.0.is_none() {
            return f;
        }
        if let Fill::Gradient { stops, opacity_stops, interpolation, .. } = &mut f {
            if let Some(src) = interpolation {
                // Whether a save could keep the record is not the question: colour alpha that cannot round-trip
                // through PSD opacity stops still renders as the baked source.
                let baked = gradient_bake::is_baked_from(src, stops, opacity_stops);
                src.stops = self.stops_except(std::mem::take(&mut src.stops), kept);
                if baked {
                    *stops = gradient_bake::bake_interpolation(src);
                    return f;
                }
            }
            *stops = self.stops_except(std::mem::take(stops), kept);
        }
        f
    }

    /// [`Self::fill`] for `new`, an edit of `old`. The colours `old` has stay as they are: moving a stop, fading it or
    /// recolouring another one keeps its tone, also in a file whose stops were converted differently, and one colour
    /// has one tone in the whole gradient: a stop set to a colour `old` has takes that colour's exact tone, not the
    /// parsed 8-bit value, and keeps its own alpha. An edit that comes out as
    /// `old`, such as setting the colours it was made with again, is `old` itself.
    pub fn edited(&self, new: Fill, old: &Fill) -> Fill {
        let colors = |f: &Fill| -> Vec<(f32, Color)> {
            match source_view(f) {
                Fill::Gradient { stops, .. } => stops,
                _ => Vec::new(),
            }
        };
        let kept = colors(old);
        // Every new colour is one the layer has, with the tone it has: nothing to convert or restore.
        let has_tone = |c: &(f32, Color)| kept.iter().any(|k| k.1.to_rgb() == c.1.to_rgb());
        if self.0.is_none() || colors(&new).iter().all(has_tone) {
            return new;
        }
        let new = self.fill_except(new, &kept);
        if converted(new.clone(), ColorMode::Grayscale) == *old { old.clone() } else { new }
    }
}

/// A colour as the stop editors show it and send it back: its 8-bit RGB, without the alpha.
fn shown(c: &Color) -> [u8; 3] {
    let [r, g, b, _] = c.to_rgba8();
    [r, g, b]
}
