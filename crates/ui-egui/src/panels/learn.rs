//! Session-only Learn pane. The body reserves its column before laying out the workspace.

use craft::behavior::IconId;
use craft::ui::buttons::Button;
use craft::ui::contract::Show as _;
use craft::ui::contract::clicked;
use craft::ui::display::Icon;
use craft::ui::primitives::{AppIcons, IconSpec, register_app_icons};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::focus;
use egui::{Context, Id, Panel, ScrollArea, Ui};
use serde_json::{Value, json};

const WIDTH: f32 = 312.0;

pub(crate) fn bulb() -> IconId {
    static ICONS: AppIcons = AppIcons::new("photocraft-learn", Some(2.0), &[(
        "learn_bulb",
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18h6m-5 4h4m-5-7c0-2-4-3-4-7a7 7 0 0 1 14 0c0 4-4 5-4 7"/></svg>"#,
    )]);
    register_app_icons(&ICONS);
    IconId::new("learn_bulb")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    ForYou,
    #[default]
    Skills,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct State {
    open: bool,
    tab: Tab,
    skill: Option<usize>,
    expanded: Option<usize>,
    focus_detail: bool,
    focus_skill: Option<usize>,
    announcement: Option<String>,
}

fn key() -> Id {
    Id::unique("photocraft.learn.pane")
}

fn state(ctx: &Context) -> State {
    ctx.data(|data| data.get_temp(key()).unwrap_or_default())
}

fn save(ctx: &Context, state: State) {
    ctx.data_mut(|data| data.insert_temp(key(), state));
    ctx.request_repaint();
}

pub(crate) fn is_open(ctx: &Context) -> bool {
    state(ctx).open
}

pub(crate) fn set_open(ctx: &Context, open: bool) {
    let mut view = state(ctx);
    if view.open != open {
        view.open = open;
        go_main(&mut view);
        save(ctx, view);
    }
}

pub(crate) fn command(ctx: &Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    match id {
        "ui.learn.open" => set_open(ctx, true),
        "ui.learn.close" => set_open(ctx, false),
        "ui.learn.setTab" => {
            let tab = match params.get("tab").and_then(Value::as_str) {
                Some("forYou") => Tab::ForYou,
                Some("skills") => Tab::Skills,
                _ => return Some(Err(tl!("Learn tab must be forYou or skills").into())),
            };
            let mut view = state(ctx);
            switch_tab(&mut view, tab);
            save(ctx, view);
        }
        _ => return None,
    }
    let view = state(ctx);
    Some(Ok(json!({"open": view.open, "tab": if view.tab == Tab::Skills { "skills" } else { "forYou" }})))
}

fn switch_tab(view: &mut State, tab: Tab) {
    view.tab = tab;
    go_main(view);
}

fn go_main(view: &mut State) {
    view.skill = None;
    view.expanded = None;
    view.focus_detail = false;
    view.focus_skill = None;
    view.announcement = None;
}

pub(crate) fn show(ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let mut view = state(&ctx);
    if !view.open {
        return;
    }
    let before = view.clone();
    let width = WIDTH.min(ui.available_width() * 0.5);
    Panel::right("photocraft_learn").resizable(false).exact_size(width).show(ui, |ui| draw(ui, &mut view));
    if before != view {
        save(&ctx, view);
    }
}

fn navigation_button(ui: &mut Ui, id: &'static str, label: &str, move_focus: bool) -> (egui::Response, bool) {
    ui.push_id(id, |ui| {
        if move_focus && !ui.is_sizing_pass() {
            let ctx = ui.ctx().clone();
            focus::request_first_in(&ctx, || Button::new(label.to_owned()).show(ui).response)
        } else {
            (Button::new(label.to_owned()).show(ui).response, false)
        }
    })
    .inner
}

fn draw(ui: &mut Ui, view: &mut State) {
    if let Some(message) = &view.announcement {
        ui.label(message).widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Status, true, message));
    }
    ui.horizontal(|ui| {
        ui.heading(tl!("Learn"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(tl!("Close")).clicked() {
                view.open = false;
                go_main(view);
            }
        });
    });
    if let Some(index) = view.skill {
        let skill = &skills()[index];
        ui.horizontal(|ui| {
            let (back, focused) = navigation_button(ui, "back-to-skills", tl!("Back to Skills"), view.focus_detail);
            if focused {
                view.focus_detail = false;
                view.announcement = Some(skill.title.clone());
                announce(ui.ctx(), skill.title.as_str(), Politeness::Polite);
            }
            let home = ui.push_id("learn-home", |ui| Button::new(tl!("Learn home")).show(ui)).inner;
            if clicked(&back) || clicked(&home) {
                go_main(view);
                view.focus_skill = Some(index);
            }
        });
        if view.skill.is_some() {
            ScrollArea::vertical().id_salt(("learn_skill", index)).show(ui, |ui| detail(ui, view, skill));
        }
        return;
    }

    let tab = view.tab;
    ui.columns(2, |columns| {
        for ((column, tab_label), option) in columns.iter_mut().zip([tl!("For you"), tl!("Skills")]).zip([Tab::ForYou, Tab::Skills]) {
            let width = column.available_width();
            if column.add_sized([width, 24.0], egui::Button::selectable(option == tab, tab_label)).clicked() {
                switch_tab(view, option);
            }
        }
    });
    ui.separator();
    ScrollArea::vertical().id_salt(("learn_main", view.tab == Tab::Skills)).show(ui, |ui| match view.tab {
        Tab::ForYou => {
            ui.strong(tl!("Start with a skill"));
            ui.label(tl!("Try a short guide in a copy of your document."));
            if ui.button(tl!("Browse Skills")).clicked() {
                switch_tab(view, Tab::Skills);
            }
        }
        Tab::Skills => {
            for (index, skill) in skills().iter().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        Icon::new(IconSpec::svg(IconId::new(skill.icon))).show(ui);
                        let (card, focused) = navigation_button(ui, "skill-card", skill.title.as_str(), view.focus_skill == Some(index));
                        if focused {
                            view.focus_skill = None;
                            view.announcement = Some(tl!("Returned to Skills").into());
                            announce(ui.ctx(), tl!("Returned to Skills"), Politeness::Polite);
                        }
                        if card.clicked() {
                            view.skill = Some(index);
                            view.focus_detail = true;
                        }
                    });
                    ui.weak(skill.description.as_str());
                    ui.separator();
                });
            }
        }
    });
}

fn detail(ui: &mut Ui, view: &mut State, skill: &Skill) {
    ui.heading(skill.title.as_str());
    ui.label(skill.description.as_str());
    for (index, guide) in skill.guides.iter().enumerate() {
        let expanded = view.expanded == Some(index);
        if ui.selectable_label(expanded, guide.name.as_str()).clicked() {
            view.expanded = if expanded { None } else { Some(index) };
        }
        if view.expanded == Some(index) {
            ui.indent(index, |ui| {
                for (step, text) in guide.steps.iter().enumerate() {
                    ui.label(format!("{}. {text}", step + 1));
                }
            });
        }
    }
}

struct Skill {
    icon: &'static str,
    title: String,
    description: String,
    guides: Vec<Guide>,
}

struct Guide {
    name: String,
    steps: Vec<String>,
}

fn skills() -> Vec<Skill> {
    vec![
        Skill {
            icon: "folder",
            title: tl!("Organize Layers").into(),
            description: tl!("Keep related parts of an image together.").into(),
            guides: vec![
                Guide {
                    name: tl!("Organize layers in a group").into(),
                    steps: vec![
                        tl!("Choose Window > Layers if the Layers panel is hidden.").into(),
                        tl!("Select the layers you want to keep together.").into(),
                        tl!("Choose Layer > Group Layers. Rename the group in the Layers panel.").into(),
                    ],
                },
                Guide {
                    name: tl!("Compare a change with the original").into(),
                    steps: vec![
                        tl!("Select a layer and choose Layer > Duplicate Layer.").into(),
                        tl!("Make your change on the duplicate.").into(),
                        tl!("Click the eye beside the duplicate to alternate between the two versions.").into(),
                    ],
                },
            ],
        },
        Skill {
            icon: "app_window",
            title: tl!("Crop and straighten").into(),
            description: tl!("Reframe an image around the subject.").into(),
            guides: vec![Guide {
                name: tl!("Reframe a photograph").into(),
                steps: vec![
                    tl!("Choose the Crop tool from the toolbar.").into(),
                    tl!("Drag a crop handle to set the edge of the frame.").into(),
                    tl!("Check that the subject fits, then press Enter to apply the crop.").into(),
                ],
            }],
        },
        Skill {
            icon: "eyedropper",
            title: tl!("Paint with a sampled color").into(),
            description: tl!("Reuse a color already present in your image.").into(),
            guides: vec![Guide {
                name: tl!("Pick a color and paint on a new layer").into(),
                steps: vec![
                    tl!("Choose the Eyedropper and click the color you want to use.").into(),
                    tl!("Add an empty layer above the image in the Layers panel.").into(),
                    tl!("Choose the Brush tool and paint on the new layer.").into(),
                ],
            }],
        },
    ]
}

#[cfg(test)]
#[path = "learn_pane_tests.rs"]
mod tests;
