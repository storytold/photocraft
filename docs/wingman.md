# Wingman in PhotoCraft

Enable **Preferences → Interface → Show Wingman pane**, then select **Wingman** on the top bar. Open an image to use its document tools and previews.

From this app checkout, run `cargo build --release`. Cargo includes Wingman when `../craft-ai-integrations/integrations/wingman` is present; without it the same command builds the regular app. No feature flag, model server, or prebuilt Wingman binary is required to build.

The companion checkout contains this editor’s tool guide at `integrations/wingman/editors/photocraft/docs/wingman.md`.
