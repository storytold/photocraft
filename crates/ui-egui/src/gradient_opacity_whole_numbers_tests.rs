use std::{cell::RefCell, rc::Rc, sync::Arc};

use craft::host::{AppInfo, Host};
use craft::i18n::{Format, I18n};
use craft::ui::runtime::{access::Role, env::Env};
use craft::ui::testing::Fixture;
use egui::{Key, Modifiers};
use photocraft_engine::Session;
use serde_json::json;

use crate::{PhotocraftApp, state::Tool};

#[test]
fn classic_gradient_commits_and_shows_whole_opacity_in_both_number_formats() {
    for (locale, separator) in [("en-US", "."), ("de-DE", ",")] {
        let (i18n, _) = I18n::from_owned([], &["en"]);
        i18n.set_format(Format::from_tag(locale));
        let host = Host::builder(AppInfo { id: "photocraft", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();

        let mut app = PhotocraftApp::new(Session::new(), Default::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app.ui.tool_options.fill_opacity = 50.0;
        let app = Rc::new(RefCell::new(app));
        let shown = Rc::clone(&app);
        let mut fixture = Fixture::new(move |ui| {
            assert_eq!(Env::of(ui).format().number(1.5, 1), format!("1{separator}5"));
            ui.horizontal(|ui| super::bar(shown.borrow_mut().as_mut(), ui));
        });
        fixture.host(Arc::new(host)).room(egui::vec2(1400.0, 120.0)).settle();

        for (fraction, expected) in [("0.5", 1), ("1.4", 1), ("1.5", 2), ("50.5", 51), ("51.5", 52), ("100.4", 100)] {
            let input = fraction.replace('.', separator);
            let fields = fixture.by_role(Role::SPIN_BUTTON);
            let [opacity] = fields.as_slice() else { panic!("the Classic gradient has one numeric field") };
            let before = app.borrow().ui.tool_options.fill_opacity.to_string();
            let painted_digits = fixture
                .texts()
                .iter()
                .find(|run| opacity.rect.intersects(run.rect) && run.text.trim_end_matches('%').trim() == before)
                .expect("the opacity field paints its current number")
                .rect
                .center();
            fixture.click_at(painted_digits).settle();
            assert!(fixture.focused_stop().is_some(), "clicking the painted opacity digits enters text editing in {locale}");
            fixture.key(Key::A, Modifiers::COMMAND).type_text(&input).key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(app.borrow().ui.tool_options.fill_opacity, expected as f32, "typing {input} in {locale}");
            let whole_number = expected.to_string();
            assert!(
                fixture.texts().iter().any(|run| opacity.rect.intersects(run.rect) && run.text.trim_end_matches('%').trim() == whole_number),
                "the field should show {expected}% after typing {input} in {locale}"
            );
        }
    }
}
