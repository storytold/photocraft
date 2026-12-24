//! #29235: Calculations with Result: New Channel targets the new channel and shows it alone. Redo gives the same channel
//! view again, as undo already gives back the one from before the command (#14683).

use serde_json::json;

use crate::Session;
use crate::channel_cmds::{ChannelTarget, ChannelView, channels_json};

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
    s
}

fn view(s: &Session) -> ChannelView {
    s.active().unwrap().channel_view.clone()
}

fn panel(s: &Session) -> serde_json::Value {
    channels_json(s.active().unwrap())
}

/// With `first` targeted, Calculations to a new channel, then undo and redo: redo leaves the view and the Channels
/// panel as the command did, and a second undo still gives back the view from before.
fn redo_gives_the_view_back(first: Option<&str>) {
    let mut s = session();
    if let Some(channel) = first {
        s.execute("channel.target", json!({"channel": channel})).unwrap();
    }
    let before = view(&s);
    s.execute("image.calculations", json!({"result": "newChannel"})).unwrap();
    let (after, shown) = (view(&s), panel(&s));
    assert_eq!(after.target, ChannelTarget::Alpha(0), "{first:?}: the command targets the new channel");
    assert!(s.undo());
    assert_eq!(view(&s).target, before.target, "{first:?}: undo targets what was before");
    assert!(s.redo());
    assert_eq!(s.active().unwrap().doc.channels.len(), 1, "{first:?}: redo brings the channel back");
    assert_eq!(view(&s), after, "{first:?}: redo targets and shows the new channel again");
    assert_eq!(panel(&s), shown, "{first:?}: the Channels panel is as right after the command");
    assert!(s.undo());
    assert_eq!(view(&s).target, before.target, "{first:?}: undo after redo still targets what was before");
}

#[test]
fn redo_targets_the_new_channel_again_from_the_composite() {
    redo_gives_the_view_back(None);
}

#[test]
fn redo_targets_the_new_channel_again_from_a_colour_channel() {
    redo_gives_the_view_back(Some("red"));
}
