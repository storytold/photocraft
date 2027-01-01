//! The installed fonts a [`FontDb`](super::FontDb) knows by name and has not registered yet.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use craft_font_catalog::FaceInfo;

/// Installed font files by the family names in them. Files that share a family, directly or
/// through a collection holding several, form one group. A group leaves whole and in the
/// Catalog's order, so a family has the same faces in the same order as if every installed file
/// had been registered at the start: matching picks the first of two equal faces.
#[derive(Default)]
pub(super) struct WaitingFonts {
    /// Each group's files; empty once taken.
    groups: Vec<Vec<PathBuf>>,
    /// The groups of a family's lowercase name, under every name its fonts give it (legacy and
    /// other languages' too: which one the collection registers is its own choice).
    by_name: HashMap<String, usize>,
    /// Lowercase family name → (the name listed, its group).
    families: HashMap<String, (String, usize)>,
    /// How many groups are not taken.
    left: usize,
}

impl WaitingFonts {
    /// Groups `files` by the families `faces` says they hold.
    pub(super) fn new(files: Vec<PathBuf>, faces: &[FaceInfo]) -> Self {
        let index: HashMap<&Path, usize> = files.iter().enumerate().map(|(i, p)| (p.as_path(), i)).collect();
        // Disjoint sets of files; the root of a set is its first file.
        let mut parent: Vec<usize> = (0..files.len()).collect();
        let mut first_file: HashMap<String, usize> = HashMap::new();
        let mut listed: HashMap<String, (String, usize)> = HashMap::new();
        for face in faces {
            let Some(&file) = face.path.as_deref().and_then(|p| index.get(p)) else { continue };
            let family = face.family.to_lowercase();
            if listed.get(&family).is_none_or(|(_, held)| file < *held) {
                listed.insert(family.clone(), (face.family.clone(), file));
            }
            let others = face.legacy_family.iter().chain(face.localized_families.iter().map(|l| &l.name)).map(|n| n.to_lowercase());
            for name in std::iter::once(family).chain(others) {
                let other = *first_file.entry(name).or_insert(file);
                let (a, b) = (root(&mut parent, file), root(&mut parent, other));
                if let Some(p) = parent.get_mut(a.max(b)) {
                    *p = a.min(b);
                }
            }
        }
        let group_of: Vec<usize> = (0..files.len()).map(|i| root(&mut parent, i)).collect();
        let mut groups: Vec<Vec<PathBuf>> = vec![Vec::new(); files.len()];
        for (path, group) in files.into_iter().zip(&group_of) {
            if let Some(g) = groups.get_mut(*group) {
                g.push(path);
            }
        }
        let group = |file: usize| group_of.get(file).copied().unwrap_or(file);
        Self {
            by_name: first_file.into_iter().map(|(name, file)| (name, group(file))).collect(),
            families: listed.into_iter().map(|(key, (name, file))| (key, (name, group(file)))).collect(),
            left: groups.iter().filter(|g| !g.is_empty()).count(),
            groups,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.left == 0
    }

    fn waits(&self, group: usize) -> bool {
        self.groups.get(group).is_some_and(|g| !g.is_empty())
    }

    /// Whether the family listed as `name` still waits.
    pub(super) fn lists(&self, name: &str) -> bool {
        !self.is_empty() && self.families.get(&name.to_lowercase()).is_some_and(|(_, group)| self.waits(*group))
    }

    /// The files that still wait.
    pub(super) fn files(&self) -> impl Iterator<Item = &Path> {
        self.groups.iter().flatten().map(PathBuf::as_path)
    }

    /// Every file that still waits, in the Catalog's order (group by group); none are left after.
    pub(super) fn take_all(&mut self) -> Vec<PathBuf> {
        self.left = 0;
        self.groups.iter_mut().flat_map(std::mem::take).collect()
    }

    /// The groups that could supply a family in the first pass of a PostScript lookup.
    /// Include legacy and localized names, keeping the same group order as `take_all`.
    pub(super) fn take_matching(&mut self, matches: impl Fn(&str) -> bool) -> Vec<PathBuf> {
        let mut groups: Vec<_> = self.by_name.iter().filter_map(|(name, &group)| (self.waits(group) && matches(name)).then_some(group)).collect();
        groups.sort_unstable();
        groups.dedup();
        self.left -= groups.len();
        groups.into_iter().flat_map(|i| std::mem::take(&mut self.groups[i])).collect()
    }

    /// The files to register before looking up family `name`; none once they were taken.
    pub(super) fn take(&mut self, name: &str) -> Vec<PathBuf> {
        if self.is_empty() {
            return Vec::new();
        }
        let Some(files) = self.by_name.get(&name.to_lowercase()).and_then(|group| self.groups.get_mut(*group)).map(std::mem::take) else {
            return Vec::new();
        };
        self.left -= usize::from(!files.is_empty());
        files
    }
}

/// The root of `i`'s set, shortening the way there.
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while let Some(&up) = parent.get(i) {
        if up == i {
            break;
        }
        let next = parent.get(up).copied().unwrap_or(up);
        if let Some(p) = parent.get_mut(i) {
            *p = next;
        }
        i = next;
    }
    i
}
