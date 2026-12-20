use super::*;
use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image};
use photocraft_engine::Session;
use photocraft_ui_egui::{PhotocraftApp, Services};
use serde_json::json;

/// A `w`×`h` PNG of one colour, as a browser hands over a copied image.
fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    png_with(w, h, rgba, &EncodeOptions::default())
}

fn png_with(w: u32, h: u32, rgba: [u8; 4], options: &EncodeOptions) -> Vec<u8> {
    let image = Image::from_u8(w, h, ChannelLayout::Rgba, rgba.repeat((w * h) as usize)).unwrap();
    photocraft_codecs::encode(&image, Format::Png, options).unwrap()
}

/// Ctrl+V with `file` on the clipboard: the keys, the paste event, then its image read.
fn paste_image(clipboard: &WebClipboard, file: Vec<u8>) {
    clipboard.key("ControlLeft", true);
    clipboard.key("KeyV", true);
    let number = clipboard.paste(true, false);
    clipboard.key("KeyV", false);
    clipboard.key("ControlLeft", false);
    clipboard.read(number, Ok(file));
}

fn size(clipboard: &WebClipboard) -> Option<(u32, u32)> {
    clipboard.image().unwrap().map(|(w, h, _)| (w, h))
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn a_pasted_image_is_what_the_clipboard_holds_once_it_has_been_read() {
    let clipboard = WebClipboard::default();
    assert_eq!(clipboard.image(), Ok(None), "nothing is known before the first paste");
    let number = clipboard.paste(true, false);
    assert!(clipboard.waiting().is_some());
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert!(clipboard.waiting().is_none());
    assert_eq!(clipboard.image(), Ok(Some((3, 2, RED.repeat(6)))));
    // Text copied since: the clipboard holds no image any more.
    clipboard.paste(false, true);
    assert_eq!(clipboard.image(), Ok(None));
}

#[test]
fn a_slower_read_does_not_replace_a_newer_paste() {
    let clipboard = WebClipboard::default();
    let older = clipboard.paste(true, false);
    clipboard.paste(false, true);
    assert!(!clipboard.newest(older), "its bytes aren't worth copying");
    clipboard.read(older, Ok(png(3, 2, RED)));
    assert_eq!(clipboard.image(), Ok(None));
    assert!(clipboard.waiting().is_none());

    let older = clipboard.paste(true, false);
    let newer = clipboard.paste(true, false);
    clipboard.read(newer, Ok(png(4, 4, BLUE)));
    assert!(clipboard.waiting().is_none(), "only the newest paste's read holds the page up");
    clipboard.read(older, Ok(png(3, 2, RED)));
    assert_eq!(size(&clipboard), Some((4, 4)));
}

#[test]
fn a_newer_ready_image_does_not_wait_for_an_older_read() {
    let clipboard = WebClipboard::default();
    let older = clipboard.paste(true, false);
    let newer = clipboard.paste(true, false);
    assert_eq!(clipboard.waiting(), Some(newer), "the newest paste is the one waiting");
    clipboard.read(newer, Ok(png(4, 4, BLUE)));
    assert!(clipboard.waiting().is_none(), "the superseded read no longer blocks");
    assert!(clipboard.take_press().is_some(), "the newer menu paste can go on");
    clipboard.read(older, Ok(png(3, 2, RED)));
    assert_eq!(size(&clipboard), Some((4, 4)));
}

#[test]
fn a_newer_paste_cancels_a_superseded_menu_press() {
    let clipboard = WebClipboard::default();
    let number = clipboard.paste(true, false);
    clipboard.paste(false, true);
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert!(clipboard.take_press().is_none(), "the text paste replaced the pending menu image paste");
    assert_eq!(clipboard.image(), Ok(None));
}

#[test]
fn a_menu_press_remembers_the_held_input_before_it() {
    let clipboard = WebClipboard::default();
    clipboard.set_held_len(2);
    let number = clipboard.paste(true, false);
    clipboard.set_held_len(3);
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert_eq!(clipboard.take_press(), Some(2), "the paste event's position, not the read's");
    clipboard.set_held_len(1);
    clipboard.unsupported("image/svg+xml", false);
    assert_eq!(clipboard.take_press(), Some(1), "an unsupported image remembers it too");
}

#[test]
fn a_read_that_lands_after_focus_loss_stays_stale() {
    let clipboard = WebClipboard::default();
    let number = clipboard.paste(true, false);
    clipboard.left();
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert_eq!(clipboard.image(), Err("Press Ctrl+V (⌘V on a Mac) to paste from the system clipboard".into()));
    assert!(clipboard.take_press().is_none(), "a menu press does not survive focus loss");
}

/// A failed read is not evidence that the clipboard image changed: a copy made here stays newer.
#[test]
fn an_unreadable_reread_keeps_a_copy_made_here() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, png(3, 2, RED));
    clipboard.copied();
    clipboard.left();
    let number = clipboard.paste(true, false);
    clipboard.read(number, Err("NotReadableError".into()));
    assert_eq!(clipboard.image(), Ok(None), "no evidence of a different image");
    let number = clipboard.paste(true, false);
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert_eq!(clipboard.image(), Ok(None), "the same image is still under the copy");
}

/// The failed reread must not lose the known image for a copy made afterwards.
#[test]
fn an_unreadable_reread_keeps_the_baseline_for_a_new_copy() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, png(3, 2, RED));
    clipboard.copied();
    clipboard.left();
    let number = clipboard.paste(true, false);
    clipboard.read(number, Err("NotReadableError".into()));
    clipboard.copied();
    clipboard.left();
    let number = clipboard.paste(true, false);
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert_eq!(clipboard.image(), Ok(None), "the newer copy still sees the unchanged image beneath it");
}

/// A successful read captured before focus loss is still the latest decoded image and becomes the
/// baseline for a copy made afterwards, although it must not become directly pasteable.
#[test]
fn a_stale_successful_read_becomes_the_baseline_for_a_later_copy() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, png(3, 2, RED));
    let number = clipboard.paste(true, false);
    clipboard.left();
    clipboard.read(number, Ok(png(4, 4, BLUE)));
    assert!(clipboard.image().is_err(), "the stale image is not pasteable");
    clipboard.copied();
    clipboard.left();
    let number = clipboard.paste(true, false);
    clipboard.read(number, Ok(png(4, 4, BLUE)));
    assert_eq!(clipboard.image(), Ok(None), "the copy still wins against the unchanged image");
}

/// A copy made while the image was being read lies over that image, also when the read lands after
/// focus loss: coming back to the same image must not bring it back over the newer copy.
#[test]
fn a_stale_read_becomes_the_baseline_of_a_copy_made_while_it_ran() {
    let clipboard = WebClipboard::default();
    let number = clipboard.paste(true, false);
    clipboard.copied();
    clipboard.left();
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert_eq!(clipboard.image(), Ok(None), "the copy is newer than the image read under it");
    paste_image(&clipboard, png(3, 2, RED));
    assert_eq!(clipboard.image(), Ok(None), "the unchanged image is still under the copy");
    clipboard.left();
    paste_image(&clipboard, png(4, 4, BLUE));
    assert_eq!(size(&clipboard), Some((4, 4)), "a different image was copied since");
}

/// A copy from before the paste keeps its own baseline: the stale read shows another image.
#[test]
fn a_stale_read_does_not_move_the_baseline_of_an_older_copy() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, png(3, 2, RED));
    clipboard.copied();
    clipboard.left();
    let number = clipboard.paste(true, false);
    clipboard.left();
    clipboard.read(number, Ok(png(4, 4, BLUE)));
    paste_image(&clipboard, png(4, 4, BLUE));
    assert_eq!(size(&clipboard), Some((4, 4)), "the image copied after it wins");
}

/// While the newest image is being read, a paste must not fall back to the image shown before it,
/// or to an older internal copy.
#[test]
fn a_paste_while_its_image_is_reading_does_not_use_older_content() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, png(3, 2, RED));
    let number = clipboard.paste(true, false);
    assert_eq!(clipboard.image(), Err("The pasted image is still being read".into()));
    assert!(clipboard.image_pending());
    clipboard.read(number, Ok(png(4, 4, BLUE)));
    assert_eq!(size(&clipboard), Some((4, 4)));

    clipboard.copied();
    let number = clipboard.paste(true, false);
    assert_eq!(clipboard.image(), Err("The pasted image is still being read".into()));
    assert!(clipboard.image_pending(), "the copy predates this paste");
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert_eq!(clipboard.image(), Ok(None));
}

/// A copy made while the newest image is still being read is newer than that image.
#[test]
fn a_copy_made_after_a_pending_paste_is_newer_than_its_image() {
    let clipboard = WebClipboard::default();
    let number = clipboard.paste(true, false);
    clipboard.copied();
    assert_eq!(clipboard.image(), Ok(None), "the copy happened after this paste");
    assert!(!clipboard.image_pending(), "no pending error hides the newer copy");
    clipboard.read(number, Ok(png(4, 4, BLUE)));
    assert_eq!(clipboard.image(), Ok(None));
}

#[test]
fn a_timed_out_hold_cancels_its_menu_press() {
    let clipboard = WebClipboard::default();
    let number = clipboard.paste(true, false);
    clipboard.hold_timed_out();
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert!(clipboard.take_press().is_none());
    assert_eq!(size(&clipboard), Some((3, 2)));
}

#[test]
fn a_changed_destination_cancels_its_menu_press() {
    let clipboard = WebClipboard::default();
    let number = clipboard.paste(true, false);
    clipboard.cancel_press();
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert!(clipboard.take_press().is_none());
    assert_eq!(size(&clipboard), Some((3, 2)));
}

#[test]
fn a_finished_read_keeps_its_paste_number_until_a_newer_paste() {
    let clipboard = WebClipboard::default();
    assert_eq!(clipboard.latest_paste(), 0);
    let number = clipboard.paste(true, false);
    assert_eq!(clipboard.latest_paste(), number);
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert_eq!(clipboard.latest_paste(), number);
    clipboard.paste(false, true);
    assert_eq!(clipboard.latest_paste(), number + 1);
}

#[test]
fn an_image_that_cannot_be_read_says_why() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, b"not an image".to_vec());
    let error = clipboard.image().unwrap_err();
    assert!(error.starts_with("Couldn't read the pasted image: "), "{error}");
    let number = clipboard.paste(true, false);
    clipboard.read(number, Err("NotReadableError".into()));
    assert_eq!(clipboard.image(), Err("Couldn't read the pasted image: NotReadableError".into()));
}

#[test]
fn a_file_too_large_to_decode_is_not_read() {
    assert_eq!(too_large(max_file_bytes() + 1).as_deref(), Some("the file is too large"));
    assert_eq!(too_large(max_file_bytes()), None);
}

/// Edit › Paste from PhotoCraft's menu has no paste event: after a trip to another app the
/// image the last Ctrl+V showed may be gone, so it asks for Ctrl+V rather than paste it again.
#[test]
fn after_leaving_the_page_the_last_pasted_image_is_unknown() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, png(3, 2, RED));
    clipboard.left();
    assert_eq!(clipboard.image(), Err("Press Ctrl+V (⌘V on a Mac) to paste from the system clipboard".into()));
    paste_image(&clipboard, png(4, 4, BLUE));
    assert_eq!(size(&clipboard), Some((4, 4)));
    // A copy made here is pasted as before.
    clipboard.copied();
    clipboard.left();
    assert_eq!(clipboard.image(), Ok(None));
}

/// The browser's Edit › Paste sends a paste event and no key press: once its image is read, the
/// shell presses ⌘V for it, once. Ctrl+V has a press of its own, and eframe makes one from text.
#[test]
fn a_paste_from_a_menu_is_pressed_once_its_image_is_read() {
    let clipboard = WebClipboard::default();
    let number = clipboard.paste(true, false);
    assert!(clipboard.take_press().is_none(), "not before the image is read");
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert!(clipboard.take_press().is_some());
    assert!(clipboard.take_press().is_none(), "once");

    paste_image(&clipboard, png(3, 2, RED));
    assert!(clipboard.take_press().is_none(), "Ctrl+V");
    let number = clipboard.paste(true, true);
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert!(clipboard.take_press().is_none(), "an image with text");

    // A key held when the page lost focus is let go elsewhere.
    clipboard.key("ShiftLeft", true);
    clipboard.left();
    let number = clipboard.paste(true, false);
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert!(clipboard.take_press().is_some());
}

/// macOS can omit the keyup of a key released while Command is held. Releasing Command clears
/// the keys still recorded, so a later image-only paste from a menu is pressed on its own.
#[test]
fn releasing_meta_clears_keys_left_held_across_cmd_v() {
    let clipboard = WebClipboard::default();
    clipboard.key("MetaLeft", true);
    clipboard.key("KeyV", true);
    let number = clipboard.paste(true, false);
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert!(clipboard.take_press().is_none(), "Command+V has its own press");
    // KeyV's keyup never arrives; Command's does.
    clipboard.key("MetaLeft", false);
    let number = clipboard.paste(true, false);
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert!(clipboard.take_press().is_some(), "a menu paste after Command was released");
}

/// A text copy replaces the system clipboard's image. The old image is gone, and an image
/// read that was still under way when the text was copied cannot bring it back.
#[test]
fn a_text_copy_clears_the_image_and_ignores_an_older_read() {
    let clipboard = WebClipboard::default();
    let number = clipboard.paste(true, false);
    clipboard.text_copied();
    clipboard.read(number, Ok(png(3, 2, RED)));
    assert_eq!(clipboard.image(), Ok(None), "the text copy replaced the image");
    assert!(clipboard.take_press().is_none(), "the copy cancels a pending menu paste");
    paste_image(&clipboard, png(4, 4, BLUE));
    assert_eq!(size(&clipboard), Some((4, 4)), "a later image is pasted again");
}

#[test]
fn a_copy_made_here_is_newer_than_the_image_the_clipboard_already_held() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, png(3, 2, RED));
    clipboard.copied();
    assert_eq!(clipboard.image(), Ok(None), "the app pastes its own copy");
    // Still the same image after a trip to another app that copied nothing.
    clipboard.left();
    paste_image(&clipboard, png(3, 2, RED));
    assert_eq!(clipboard.image(), Ok(None));
    // Another app copied a new image: it is the newer one now, and stays so.
    paste_image(&clipboard, png(4, 4, BLUE));
    assert_eq!(size(&clipboard), Some((4, 4)));
    paste_image(&clipboard, png(3, 2, RED));
    assert_eq!(size(&clipboard), Some((3, 2)), "copied again in the other app");
}

#[test]
fn an_image_first_seen_after_the_copy_is_older_while_the_page_kept_focus() {
    let clipboard = WebClipboard::default();
    clipboard.copied();
    // The screenshot was on the clipboard before the copy, never pasted until now.
    paste_image(&clipboard, png(3, 2, RED));
    assert_eq!(clipboard.image(), Ok(None));
    clipboard.left();
    paste_image(&clipboard, png(3, 2, RED));
    assert_eq!(clipboard.image(), Ok(None), "still the image that was under the copy");
    clipboard.paste(false, true);
    paste_image(&clipboard, png(3, 2, RED));
    assert_eq!(size(&clipboard), Some((3, 2)), "text came in between: the image was copied again");
}

/// Ctrl+V waits for its image, and the input behind it waits for the paste command, so the image
/// goes to the document that was active when Ctrl+V was pressed.
#[test]
fn input_waits_for_the_pasted_image_and_keeps_its_order() {
    let key = |pressed| egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    let click =
        |pressed| egui::Event::PointerButton { pos: egui::pos2(1.0, 0.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let mut held = Held::default();
    let mut events = vec![key(true), key(false), click(true)];
    assert!(held.hold_or_release(Some(1), None, 10.0, &mut events));
    assert!(events.is_empty());
    let mut events = vec![click(false)];
    assert!(held.hold_or_release(Some(1), None, 10.1, &mut events));
    assert!(events.is_empty());
    // The image is read: the press goes now, while the release and the clicks wait for its command.
    let mut events = vec![];
    assert!(!held.hold_or_release(None, None, 10.2, &mut events));
    assert_eq!(events, vec![key(true)]);
    assert!(held.just_released());
    let mut events = vec![];
    assert!(held.release_tail(&mut events));
    assert_eq!(events, vec![key(false), click(true), click(false)], "the input behind the trigger waits a frame");
    let mut events = vec![click(true)];
    assert!(!held.hold_or_release(None, None, 10.3, &mut events));
    assert_eq!(events, vec![click(true)], "released once");
}

#[test]
fn a_paste_trigger_inside_a_frame_leaves_the_input_behind_it() {
    let key = |pressed| egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    let click =
        |pressed| egui::Event::PointerButton { pos: egui::pos2(1.0, 0.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let mut held = Held::default();
    let mut events = vec![click(true), key(true), click(false)];
    assert!(held.hold_or_release(Some(1), None, 10.0, &mut events));
    assert!(events.is_empty());
    let mut events = vec![];
    assert!(!held.hold_or_release(None, None, 10.1, &mut events));
    assert_eq!(events, vec![click(true), key(true)], "the click before the paste goes with it");
    let mut events = vec![];
    assert!(held.release_tail(&mut events));
    assert_eq!(events, vec![click(false)], "the click after the paste waits for its command");
}

#[test]
fn a_browser_paste_event_is_a_trigger_like_the_key_press() {
    let click =
        |pressed| egui::Event::PointerButton { pos: egui::pos2(1.0, 0.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let mut held = Held::default();
    let mut events = vec![egui::Event::Paste("text".into()), click(true)];
    assert!(held.hold_or_release(Some(1), None, 10.0, &mut events));
    assert!(events.is_empty());
    let mut events = vec![];
    assert!(!held.hold_or_release(None, None, 10.1, &mut events));
    assert_eq!(events, vec![egui::Event::Paste("text".into())]);
    let mut events = vec![];
    assert!(held.release_tail(&mut events));
    assert_eq!(events, vec![click(true)]);
}

#[test]
fn input_that_arrives_with_the_finished_read_waits_for_the_command() {
    let key = |pressed| egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    let click =
        |pressed| egui::Event::PointerButton { pos: egui::pos2(1.0, 0.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let mut held = Held::default();
    let mut events = vec![key(true)];
    assert!(held.hold_or_release(Some(1), None, 10.0, &mut events));
    let mut events = vec![click(true)];
    assert!(!held.hold_or_release(None, None, 10.1, &mut events));
    assert_eq!(events, vec![key(true)], "the paste goes first");
    let mut events = vec![];
    assert!(held.release_tail(&mut events));
    assert_eq!(events, vec![click(true)], "input arriving with the finished read waits a frame");
}

#[test]
fn a_menu_press_goes_at_its_place_among_the_held_input() {
    let key = |pressed| egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    let click =
        |pressed| egui::Event::PointerButton { pos: egui::pos2(1.0, 0.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let mut held = Held::default();
    // A click on another document's tab is held when the menu paste arrives, and another one
    // before its image is read.
    let mut events = vec![click(true)];
    assert!(held.hold_or_release(Some(1), None, 10.0, &mut events));
    let mut events = vec![click(false)];
    assert!(held.hold_or_release(Some(1), None, 10.1, &mut events));
    let mut events = vec![];
    assert!(!held.hold_or_release(None, Some(1), 10.2, &mut events));
    assert_eq!(events, vec![click(true), key(true), key(false)]);
    let mut events = vec![];
    assert!(held.release_tail(&mut events));
    assert_eq!(events, vec![click(false)], "the click after the menu paste waits for its command");
}

#[test]
fn copy_and_cut_are_not_held_behind_an_image_read() {
    let mut held = Held::default();
    let mut events = vec![egui::Event::Copy, egui::Event::Cut, egui::Event::Text("x".into())];
    assert!(held.hold_or_release(Some(1), None, 1.0, &mut events));
    assert_eq!(events, vec![egui::Event::Copy, egui::Event::Cut], "they stay in their browser dispatch");
    assert_eq!(held.held_count(), 1, "only the other event waits");
    let mut events = vec![egui::Event::Text("y".into())];
    assert!(!held.hold_or_release(None, None, 1.1, &mut events));
    assert_eq!(events, vec![egui::Event::Text("x".into()), egui::Event::Text("y".into())]);
}

#[test]
fn document_opens_wait_through_the_trigger_frame_only() {
    let key = |pressed| egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    let mut held = Held::default();
    let mut events = vec![key(true)];
    assert!(held.hold_or_release(Some(1), None, 10.0, &mut events));
    assert!(held.holding());
    assert!(!held.just_released());
    let mut events = vec![];
    assert!(!held.hold_or_release(None, None, 10.1, &mut events));
    assert!(!held.holding());
    assert!(held.just_released(), "the trigger goes to the app this frame");
    let mut events = vec![];
    assert!(!held.release_tail(&mut events));
    let mut events = vec![];
    assert!(!held.hold_or_release(None, None, 10.2, &mut events));
    assert!(!held.just_released(), "the next frame lets document opens through again");
}

#[test]
fn a_changed_destination_drops_the_held_paste_trigger() {
    let key = |pressed| egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    let click =
        |pressed| egui::Event::PointerButton { pos: egui::pos2(1.0, 0.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let mut held = Held::default();
    let mut events = vec![key(true), click(true)];
    assert!(held.hold_or_release(Some(1), None, 10.0, &mut events));
    held.cancel_paste();
    let mut events = vec![];
    assert!(!held.hold_or_release(None, None, 10.1, &mut events));
    assert_eq!(events, vec![click(true)], "the paste no longer runs, the other input goes on");
    assert!(!held.just_released(), "no paste command is handed over");
}

#[test]
fn the_hold_limit_hands_over_through_the_paste_trigger() {
    let key = |pressed| egui::Event::Key { key: egui::Key::V, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    let click =
        |pressed| egui::Event::PointerButton { pos: egui::pos2(1.0, 0.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let mut held = Held::default();
    let mut events = vec![key(true)];
    assert!(held.hold_or_release(Some(1), None, 0.0, &mut events));
    let mut events = vec![click(true)];
    assert!(!held.hold_or_release(Some(1), None, HOLD_SECONDS, &mut events));
    assert!(held.timed_out());
    assert_eq!(events, vec![key(true)], "the trigger goes at the limit");
    assert!(held.just_released());
    assert!(!held.holding(), "input goes on after the limit");
    let mut events = vec![];
    assert!(held.release_tail(&mut events));
    assert_eq!(events, vec![click(true)], "input behind the trigger waits one frame");
}

#[test]
fn document_opens_wait_while_a_paste_keeps_its_document() {
    type Queue = std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>;
    let inbox: Queue = Default::default();
    let mut opens = DeferredOpens::default();
    inbox.lock().unwrap().push(("first.psd".into(), vec![1]));
    opens.hold(inbox.as_ref());
    assert!(inbox.lock().unwrap().is_empty(), "the file does not open while the paste is held");
    inbox.lock().unwrap().push(("second.psd".into(), vec![2]));
    opens.hold(inbox.as_ref());
    inbox.lock().unwrap().push(("third.psd".into(), vec![3]));
    opens.release(inbox.as_ref());
    let queue = inbox.lock().unwrap();
    assert_eq!(
        queue.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
        vec!["first.psd", "second.psd", "third.psd"],
        "held files open before those that arrived since, in their own order"
    );
}

/// A read that never finishes gives the input back after [`HOLD_SECONDS`], and input goes on
/// until that read is done; the next one waits again.
#[test]
fn input_waits_no_longer_than_the_hold_limit() {
    let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut held = Held::default();
    let mut events = vec![key(egui::Key::A)];
    assert!(held.hold_or_release(Some(1), None, 1.0, &mut events));
    assert!(events.is_empty());
    assert_eq!(held.remaining(1.0), Some(HOLD_SECONDS));
    assert!(!held.timed_out());
    let mut events = vec![key(egui::Key::B)];
    assert!(!held.hold_or_release(Some(1), None, 1.0 + HOLD_SECONDS, &mut events));
    assert_eq!(events, vec![key(egui::Key::A), key(egui::Key::B)], "time is up");
    assert!(held.timed_out());
    let mut events = vec![key(egui::Key::C)];
    assert!(!held.hold_or_release(Some(1), None, 9.0, &mut events));
    assert_eq!(events, vec![key(egui::Key::C)], "the same read: input goes on");
    assert!(!held.timed_out(), "the timeout is reported once");
    let mut events = vec![];
    assert!(!held.hold_or_release(None, None, 9.5, &mut events));
    let mut events = vec![key(egui::Key::D)];
    assert!(held.hold_or_release(Some(2), None, 10.0, &mut events));
    assert!(events.is_empty(), "a new read waits again");
    assert_eq!(held.remaining(10.0), Some(HOLD_SECONDS));
}

/// Once a paste's wait has timed out, a newer paste is a new read and holds input on its own,
/// even while the timed-out read is still pending.
#[test]
fn a_newer_paste_holds_input_again_after_an_older_read_gave_up() {
    let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let mut held = Held::default();
    let mut events = vec![key(egui::Key::A)];
    assert!(held.hold_or_release(Some(1), None, 0.0, &mut events));
    let mut events = vec![key(egui::Key::B)];
    assert!(!held.hold_or_release(Some(1), None, HOLD_SECONDS, &mut events));
    assert!(held.timed_out());
    assert_eq!(events, vec![key(egui::Key::A), key(egui::Key::B)]);
    let mut events = vec![key(egui::Key::C)];
    assert!(held.hold_or_release(Some(2), None, HOLD_SECONDS + 0.1, &mut events), "the newer paste waits on its own");
    assert!(events.is_empty());
    assert!(!held.timed_out());
    let mut events = vec![key(egui::Key::D)];
    assert!(!held.hold_or_release(None, None, HOLD_SECONDS + 0.2, &mut events));
    assert_eq!(events, vec![key(egui::Key::C), key(egui::Key::D)]);
}

#[test]
fn only_raster_images_are_read() {
    assert!(is_raster("image/png") && is_raster("image/jpeg") && is_raster("image/webp"));
    assert!(!is_raster("image/svg+xml") && !is_raster("text/plain") && !is_raster("text/html"));
}

/// Which of a paste's items is read: a raster image file, PNG first; an SVG alone is an image
/// that can't be pasted here; text and image strings (not files) offer nothing.
#[test]
fn a_paste_offers_its_png_first_and_names_an_unsupported_image() {
    let png = ("file", "image/png");
    let jpeg = ("file", "image/jpeg");
    let svg = ("file", "image/svg+xml");
    let text = ("string", "text/plain");
    assert_eq!(offer([text, jpeg, png]), Offer::Image(2));
    assert_eq!(offer([svg, jpeg]), Offer::Image(1));
    assert_eq!(offer([text, svg]), Offer::Unsupported("image/svg+xml".into()));
    assert_eq!(offer([text, ("string", "text/html")]), Offer::Nothing);
    assert_eq!(offer([("string", "image/png")]), Offer::Nothing);
    assert_eq!(offer([]), Offer::Nothing);
}

#[test]
fn an_unsupported_image_says_so_and_a_menu_paste_of_it_is_pressed() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, png(3, 2, RED));
    clipboard.unsupported("image/svg+xml", false);
    assert_eq!(clipboard.image(), Err("Couldn't read the pasted image: image/svg+xml isn't supported".into()));
    assert!(clipboard.take_press().is_some(), "no key held, no text: the paste is pressed so its message shows");
}

/// The browser may encode the same clipboard image differently each time: the pixels decide.
#[test]
fn the_same_pixels_in_another_encoding_are_the_same_image() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, png(3, 2, RED));
    clipboard.copied();
    clipboard.left();
    let interlaced = png_with(3, 2, RED, &EncodeOptions { png_interlaced: true, ..Default::default() });
    assert_ne!(interlaced, png(3, 2, RED));
    paste_image(&clipboard, interlaced);
    assert_eq!(clipboard.image(), Ok(None), "still the image under the copy: the copy wins");
}

/// A second copy after a trip away is newer again: an image the clipboard held before it
/// doesn't replace it.
#[test]
fn a_copy_after_coming_back_is_newer_again() {
    let clipboard = WebClipboard::default();
    paste_image(&clipboard, png(3, 2, RED));
    clipboard.copied();
    clipboard.left();
    paste_image(&clipboard, png(3, 2, RED));
    clipboard.copied();
    paste_image(&clipboard, png(3, 2, RED));
    assert_eq!(clipboard.image(), Ok(None));
}

/// The app with the browser shell's clipboard services ([`wire`], as `crate::web` wires them).
fn app(clipboard: &WebClipboard) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), wire(clipboard, Services::default()));
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app
}

fn pasted_size(app: &PhotocraftApp) -> (u32, u32) {
    let st = app.session.active().unwrap();
    let bounds = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    (bounds.width(), bounds.height())
}

/// #7842: Ctrl+V with a screenshot on the clipboard said "Paste is not available: the clipboard
/// is empty". It pastes the screenshot now, and a copy made in PhotoCraft afterwards still pastes
/// that copy rather than the screenshot.
#[test]
fn ctrl_v_pastes_an_image_from_another_app_and_copies_made_here_still_win() {
    let clipboard = WebClipboard::default();
    let mut app = app(&clipboard);
    paste_image(&clipboard, png(3, 2, RED));
    app.run("edit.paste", json!({})).unwrap();
    assert_eq!(pasted_size(&app), (3, 2));

    // The pasted layer is empty up here: copy what the document shows.
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 4})).unwrap();
    app.run("edit.copyMerged", json!({})).unwrap();
    // Ctrl+V: the paste event still shows the screenshot.
    paste_image(&clipboard, png(3, 2, RED));
    app.run("edit.paste", json!({})).unwrap();
    assert_eq!(pasted_size(&app), (8, 4));

    // Back from another app with a new image on the clipboard.
    clipboard.left();
    paste_image(&clipboard, png(5, 5, BLUE));
    app.run("edit.paste", json!({})).unwrap();
    assert_eq!(pasted_size(&app), (5, 5));
}

/// A screenshot that was on the clipboard before PhotoCraft copied, never pasted before, does not
/// replace the copy.
#[test]
fn an_older_screenshot_does_not_replace_a_copy_made_here() {
    let clipboard = WebClipboard::default();
    let mut app = app(&clipboard);
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 4})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    paste_image(&clipboard, png(3, 2, RED));
    app.run("edit.paste", json!({})).unwrap();
    assert_eq!(pasted_size(&app), (8, 4));
}

/// An image that can't be read: Paste says why, as an error.
#[test]
fn ctrl_v_with_an_unreadable_image_says_why() {
    let clipboard = WebClipboard::default();
    let mut app = app(&clipboard);
    paste_image(&clipboard, b"not an image".to_vec());
    assert!(app.run("edit.paste", json!({})).is_err());
    assert!(app.ui.status.starts_with("Couldn't read the pasted image: "), "{}", app.ui.status);
    assert!(app.ui.status_error);
}

/// Text on the clipboard and nothing copied in PhotoCraft: Paste says so quietly, not as an
/// error.
#[test]
fn ctrl_v_with_text_on_the_clipboard_has_nothing_to_paste() {
    let clipboard = WebClipboard::default();
    let mut app = app(&clipboard);
    clipboard.paste(false, true);
    assert_eq!(app.run("edit.paste", json!({})), Ok(json!({"pasted": false})));
    assert_eq!(app.ui.status, "Nothing to paste: the clipboard holds no image");
    assert!(!app.ui.status_error);
}
