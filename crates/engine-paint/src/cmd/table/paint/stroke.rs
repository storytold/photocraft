use crate::cmd::has_brush_target;
use crate::commands::CommandSpec;

/// Painting: the stroke command.
pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "paint.stroke",
        "Brush Stroke",
        [],
        None,
        r##"{"points":[[x,y,pressure?,tiltX?,tiltY?,rotation?,timeMs?,wheel?],…],"brush":{…BrushSettings}?,"preset":name?,"size":0.5..5000 px?,"hardness":0..1?,"opacity":0..1?,"flow":0..1?,"fill":bool=false (fill the region the closed `points` enclose with the brush colour, its edge anti-aliased and softened by hardness, instead of stamping the outline; a closed gesture paints a filled dab, not a ring),"spacing":0..10?,"color":"#rrggbb"?=foreground,"mode":"normal|multiply|screen|…|clear (erases with this brush)"="normal","erase":bool?,"smoothing":0..1|false? (false: off),"zoom":number=1,"viewAngle":degrees=0 (the view's clockwise rotation: the tip keeps its angle on the screen, except a computed tip at 100 % roundness, one whose angle follows the stroke, and the Dual Brush tip; 0 keeps document angles),"seed":u64?,"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}=Channels panel target} (on a stroke layer's pixels the stroke is kept editable as its points, each with the brush's width and opacity there; Symmetry adds its mirrored strokes; the Eraser, Clear, Behind and other blend modes, Fill, Flow below 100 %, Lock Transparent Pixels, an active selection and brush settings one path can't keep (Scattering, Texture, Dual Brush, Color Dynamics, Noise, Wet Edges, Build-up, tips other than a round one, size, roundness and opacity jitter) are refused there)"##,
        has_brush_target,
        crate::brush_cmds::paint_stroke
    )]
}
