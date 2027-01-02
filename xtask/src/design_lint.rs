//! `cargo xtask design-lint`: sizes, spacing and colours in the UI come from the shared layout
//! components and the theme's tokens (AGENTS.md rule 14).
//!
//! The rules are craft-libs' `craft-design-lint`, at the revision the workspace pins. Findings that
//! were there when the check was added are counted per file and rule in `design-lint-baseline.toml`;
//! the check fails when a count rises.

use std::path::Path;

use craft_design_lint::{Baseline, Config, check};

const CONFIG: &str = "design-lint.toml";
const BASELINE: &str = "design-lint-baseline.toml";

const HEADER: &str = "\
# Hard-coded sizes and colours in the UI, counted per file and rule. `cargo xtask design-lint` fails when a
# count rises. After removing some, record the lower counts with `cargo xtask design-lint --write-baseline`;
# do not raise a count by hand.

";

const HINT: &str = "design-lint: new hard-coded sizes or colours (listed above).
  Lay out with craft_ui's Row, Stack and Grid, and space with .gap(Gap::Item) and .pad(Pad::Regular).
  If you think in CSS, docs/css-to-craft-ui.md in storytold/craft-libs maps flexbox and grid to them.
  If no token fits, add one in craft-libs. A size that belongs to a drawing, not to the layout, takes
  `// design: allow[rule](reason)`.";

pub fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let config = Config::load(&root.join(CONFIG)).map_err(|e| e.to_string())?;
    let report = check(&config, root).map_err(|e| e.to_string())?;
    let baseline_path = root.join(BASELINE);
    match args {
        [] => {
            let result = Baseline::load(&baseline_path).map_err(|e| e.to_string())?.check(&report);
            print!("{}", result.render());
            if result.exit_code() == 0 { Ok(()) } else { Err(HINT.to_owned()) }
        }
        ["--all"] => {
            print!("{}", report.render_with_table());
            Ok(())
        }
        ["--write-baseline"] => {
            if report.findings.iter().any(|f| f.rule == "parse") {
                print!("{}", report.render());
                return Err("design-lint: a file does not parse, so no baseline was written".to_owned());
            }
            let baseline = Baseline::from_report(&report);
            std::fs::write(&baseline_path, baseline.to_toml_with_header(HEADER)).map_err(|e| format!("{BASELINE}: {e}"))?;
            println!("design-lint: wrote {BASELINE} with {} findings", baseline.total());
            Ok(())
        }
        _ => Err("usage: cargo xtask design-lint [--all | --write-baseline]".to_owned()),
    }
}
