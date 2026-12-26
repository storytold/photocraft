//! The numbers (`TextIndex`) type layers get when the document's `Txt2` block is written.

use photocraft_doc::TextLayer;

use super::{is_incomplete_own_txt2, needs_txt2, parse_txt2};

/// The first text-object number a save should hand out without holes, for `layers` (their numbers
/// so far) and the file's `Txt2` block `previous`; `None` leaves the numbers alone.
///
/// [`super::build_txt2`] fills a number no layer has with an empty dictionary, and the author of
/// #29964 reports that Photoshop 2020 refuses a file with such an object. The numbers a block
/// written from scratch uses therefore start at 0, and those added to the file's own objects (if it
/// has any) right after them.
///
/// Numbers that name one of the file's objects never move, nor do the numbers of a file that gets
/// no block at all, or whose block can't be read (it is written back as it is) or lists its objects
/// by name (`/DocumentObjects`, older Photoshop). A block the save replaces
/// ([`is_incomplete_own_txt2`]) counts as none.
pub fn first_new_text_index(layers: &[(i32, &TextLayer)], previous: Option<&[u8]>) -> Option<i32> {
    let Some(previous) = previous.filter(|d| !is_incomplete_own_txt2(d)) else { return needs_txt2(layers).then_some(0) };
    let block = parse_txt2(previous)?;
    if block.get("DocumentObjects").is_some() {
        return None;
    }
    i32::try_from(super::edit::text_objects(&block).len()).ok()
}
