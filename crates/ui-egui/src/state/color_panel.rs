use super::{Deserialize, Serialize};

/// Color panel state: the framework panel's settings. The Color Picker's Only Web Colors is the
/// framework picker memory's `web_colors`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ColorPanelState {
    /// What the panel shows, its ramp and which colour it edits (#6000).
    #[serde(flatten)]
    pub panel: craft::color_ui::ui::ColorPanelState,
}

impl ColorPanelState {
    /// The panel's settings as it shows them: with an alpha channel targeted, one K slider over the Grayscale Ramp,
    /// as in Photoshop (#17645); otherwise the stored ones. The stored mode and ramp stay, so the composite target
    /// shows them again.
    pub fn shown(&self, alpha_target: bool) -> craft::color_ui::ui::ColorPanelState {
        self.shown_in(alpha_target, false)
    }

    /// [`Self::shown`], and in a Grayscale document (`gray_document`) a stored RGB, HSB, CMYK, Lab or Web Color
    /// Sliders view shows as Grayscale Slider, while the cubes, the wheel and the ramp show as stored (#27642). The
    /// K slider view (`k_slider`) wins over the Grayscale document.
    pub fn shown_in(&self, k_slider: bool, gray_document: bool) -> craft::color_ui::ui::ColorPanelState {
        use craft::color_ui::ui::{ColorPanelMode, ColorPanelRamp};
        let mut shown = self.panel;
        if k_slider {
            shown.mode = ColorPanelMode::GrayscaleSlider;
            shown.ramp = ColorPanelRamp::GrayscaleRamp;
        } else if gray_document && shown.mode.is_sliders() {
            shown.mode = ColorPanelMode::GrayscaleSlider;
        }
        shown
    }

    /// Takes the settings the panel reports while it shows [`Self::shown`]: with an alpha channel targeted the forced
    /// mode and ramp are not stored, every other setting is.
    pub fn take(&mut self, reported: craft::color_ui::ui::ColorPanelState, alpha_target: bool) {
        self.take_in(reported, alpha_target, false);
    }

    /// Takes the settings the panel reports while it shows [`Self::shown_in`]: a forced mode or ramp is not stored,
    /// so the stored view comes back when nothing forces it (and is never saved to the preferences); every other
    /// setting, a cube or the wheel picked in a Grayscale document included, is stored.
    pub fn take_in(&mut self, reported: craft::color_ui::ui::ColorPanelState, k_slider: bool, gray_document: bool) {
        let (mode, ramp) = (self.panel.mode, self.panel.ramp);
        self.panel = reported;
        if k_slider {
            self.panel.mode = mode;
            self.panel.ramp = ramp;
        } else if gray_document && mode.is_sliders() && reported.mode == craft::color_ui::ui::ColorPanelMode::GrayscaleSlider {
            self.panel.mode = mode;
        }
    }
}
