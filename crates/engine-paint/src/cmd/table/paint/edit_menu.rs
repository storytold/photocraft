use crate::commands::CommandSpec;

/// Edit menu: Fill.
pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "edit.fill",
        "Fill…",
        ["Edit"],
        Some("Shift+F5"),
        r##"{"contents":"foreground|background|color|contentAware|pattern|history|black|gray|white"="color","color":"#rrggbb|[r,g,b,a]"=foreground (contents=color),"colorCmyk":[c,m,y,k]? (native inks 0..1 for contents=color),"pattern":id|name (contents=pattern),"scale":%=100,"angle":deg,"state":row?,"snapshot":id? (contents=history: a History panel row as history.setSource, redo rows last, or a snapshot; default the History Brush source; not on the Quick Mask),"colorAdaptation":bool=true,"scaleAdaptation":bool=false,"mirror":bool=false,"rotationAdaptation":bool=false (contents=contentAware: enable quarter-turn source candidates within the sampling budget),"mode":"normal|multiply|…|behind|clear"="normal" (behind and clear: not on the Background layer, a mask or a channel; hue, saturation, color, luminosity, darkerColor and lighterColor: not on a mask or a channel),"opacity":0..100=100,"preserveTransparency":bool=false (true: not on a mask or a channel),"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}?}"##,
        crate::fill_cmds::enabled,
        crate::fill_cmds::fill
    )]
}
