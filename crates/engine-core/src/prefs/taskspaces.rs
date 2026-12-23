//! The keys used inside the full-window workspaces (Edit › Keyboard Shortcuts › Taskspaces, #25170).
//!
//! The workspaces themselves (Select and Mask, Content-Aware Fill) live in craft-libs and declare their keys there as
//! command sets (`selectMask.*`, `maskView.*`, `fill.*`), each in the workspace's own scope; the runtime gives a saved
//! override to the command with the same id. This table names the same commands with the same default keys, so the
//! headless `edit.keyboardShortcuts` lists and changes them, a key removed from one of them is saved as removed, and a
//! key given inside one workspace takes it only from that workspace's other commands. A test in the UI crate
//! (`shortcut_taskspaces_tests`) keeps the table equal to the registered sets.

/// How a workspace key acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskspaceKind {
    /// Picks one of the workspace's tools; the tools that share a group letter cycle on it.
    Tool(Option<&'static str>),
    /// Runs a command.
    Command,
    /// Works while the key is held.
    Hold,
}

/// The two groups a workspace lists its keys under.
pub const TOOLS_SECTION: &str = "Tools";
/// The workspace's other keys: its views, brush size and modes.
pub const PROPERTIES_SECTION: &str = "Properties and Tool Options";

/// One key used inside a workspace.
#[derive(Clone, Copy, Debug)]
pub struct TaskspaceKey {
    /// The command id the workspace registers.
    pub id: &'static str,
    /// The command's name.
    pub label: &'static str,
    /// The workspace's keymap scope.
    pub scope: &'static str,
    /// [`TOOLS_SECTION`] or [`PROPERTIES_SECTION`].
    pub section: &'static str,
    /// What the key does.
    pub kind: TaskspaceKind,
    /// The default keys, the main one first.
    pub defaults: &'static [&'static str],
}

/// The workspaces with keys of their own: (scope, name), in the order the dialog lists them. The names are the menu
/// items that open them.
pub const TASKSPACES: [(&str, &str); 2] = [("selectMask", "Select and Mask"), ("fill", "Content-Aware Fill")];

const fn tool(id: &'static str, label: &'static str, scope: &'static str, group: Option<&'static str>, defaults: &'static [&'static str]) -> TaskspaceKey {
    TaskspaceKey { id, label, scope, section: TOOLS_SECTION, kind: TaskspaceKind::Tool(group), defaults }
}

const fn property(id: &'static str, label: &'static str, scope: &'static str, kind: TaskspaceKind, defaults: &'static [&'static str]) -> TaskspaceKey {
    TaskspaceKey { id, label, scope, section: PROPERTIES_SECTION, kind, defaults }
}

const CMD: TaskspaceKind = TaskspaceKind::Command;

/// Every workspace key, workspace by workspace, tools first.
pub const TASKSPACE_KEYS: &[TaskspaceKey] = &[
    tool("selectMask.quick", "Quick Selection Tool", "selectMask", Some("w"), &["W", "Shift+W"]),
    tool("selectMask.object", "Object Selection Tool", "selectMask", Some("w"), &["W", "Shift+W"]),
    tool("selectMask.refine_edge", "Refine Edge Brush Tool", "selectMask", None, &["R"]),
    tool("selectMask.brush", "Brush Tool", "selectMask", None, &["B"]),
    tool("selectMask.lasso", "Lasso Tool", "selectMask", Some("l"), &["L", "Shift+L"]),
    tool("selectMask.polygonal_lasso", "Polygonal Lasso Tool", "selectMask", Some("l"), &["L", "Shift+L"]),
    tool("selectMask.hand", "Hand Tool", "selectMask", None, &["H"]),
    tool("selectMask.zoom", "Zoom Tool", "selectMask", None, &["Z"]),
    property("selectMask.smaller", "Smaller Brush", "selectMask", CMD, &["["]),
    property("selectMask.larger", "Larger Brush", "selectMask", CMD, &["]"]),
    property("selectMask.toggle_mode", "Add or Subtract", "selectMask", CMD, &["E"]),
    property("maskView.onion_skin", "Onion Skin", "selectMask", CMD, &["O"]),
    property("maskView.marching_ants", "Marching Ants", "selectMask", CMD, &["M"]),
    property("maskView.overlay", "Overlay", "selectMask", CMD, &["V"]),
    property("maskView.on_black", "On Black", "selectMask", CMD, &["A"]),
    property("maskView.on_white", "On White", "selectMask", CMD, &["T"]),
    property("maskView.black_and_white", "Black & White", "selectMask", CMD, &["K"]),
    property("maskView.on_layers", "On Layers", "selectMask", CMD, &["Y"]),
    property("maskView.next_view", "Next View", "selectMask", CMD, &["F"]),
    property("maskView.show_edge", "Show Edge", "selectMask", CMD, &["J"]),
    property("maskView.show_original", "Show Original", "selectMask", CMD, &["P"]),
    property("maskView.hide_view", "Hide View (Hold)", "selectMask", TaskspaceKind::Hold, &["X"]),
    tool("fill.sampling_brush", "Sampling Brush Tool", "fill", None, &["B"]),
    tool("fill.lasso", "Lasso Tool", "fill", Some("l"), &["L"]),
    tool("fill.polygonal_lasso", "Polygonal Lasso Tool", "fill", Some("l"), &["L"]),
    tool("fill.hand", "Hand Tool", "fill", None, &["H"]),
    tool("fill.zoom", "Zoom Tool", "fill", None, &["Z"]),
    property("fill.smaller", "Smaller Brush", "fill", CMD, &["["]),
    property("fill.larger", "Larger Brush", "fill", CMD, &["]"]),
    property("fill.cycle_tool_mode", "Cycle Tool Mode", "fill", CMD, &["E"]),
    property("fill.hide_tint", "Hide Sampling Area", "fill", CMD, &["Cmd+H"]),
];

/// The workspace key with the id `id`.
pub fn taskspace_key(id: &str) -> Option<&'static TaskspaceKey> {
    TASKSPACE_KEYS.iter().find(|k| k.id == id)
}

/// The name of the workspace with the scope `scope`.
pub fn taskspace_name(scope: &str) -> Option<&'static str> {
    TASKSPACES.iter().find(|(s, _)| *s == scope).map(|(_, name)| *name)
}

impl TaskspaceKey {
    /// Whether the key picks a tool.
    pub fn is_tool(&self) -> bool {
        matches!(self.kind, TaskspaceKind::Tool(_))
    }

    /// Where the dialog and the warnings name the command: "Taskspaces > Select and Mask > Black & White".
    pub fn place(&self) -> String {
        format!("Taskspaces > {} > {}", taskspace_name(self.scope).unwrap_or(self.scope), self.label)
    }
}

/// The workspace tools that are the same tool as the toolbar's tool named `label` (Hand Tool, Lasso Tool, ...):
/// Apply to All Commands gives them the tool's key.
pub fn same_tool(label: &str) -> impl Iterator<Item = &'static TaskspaceKey> + '_ {
    TASKSPACE_KEYS.iter().filter(move |k| k.is_tool() && k.label == label)
}
