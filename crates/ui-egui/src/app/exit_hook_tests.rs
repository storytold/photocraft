use super::*;
use std::cell::Cell;
use std::rc::Rc;

/// Calls `on_exit` as eframe does; on macOS, where the OpenGL renderer is built in, it also takes the GL context.
fn leave(app: &mut PhotocraftApp) {
    #[cfg(target_os = "macos")]
    eframe::App::on_exit(app, None);
    #[cfg(not(target_os = "macos"))]
    eframe::App::on_exit(app);
}

/// The desktop app's exit hook runs in `on_exit`, the one exit path macOS has (its quit ends the
/// process before `run_native` returns), and only once.
#[test]
fn leaving_runs_the_exit_hook_once() {
    let runs = Rc::new(Cell::new(0));
    let counted = runs.clone();
    let services = Services { at_exit: Some(Box::new(move || counted.set(counted.get() + 1))), ..Default::default() };
    let mut app = PhotocraftApp::new(Session::new(), services);
    leave(&mut app);
    assert_eq!(runs.get(), 1);
    leave(&mut app);
    assert_eq!(runs.get(), 1, "a second exit must not run the hook again");
}
