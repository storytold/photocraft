//! Shared, library-wide name collision policy for preset pickers.
//!
//! Picker commands address most presets by name, so item names must be unique across groups.
//! Keep the first occurrence and suffix later collisions case-insensitively. Original names are
//! reserved before repairing a library so generated names cannot steal a later entry's name.

use super::{Group, Named};

pub(crate) fn unique_name_from_names(names: &[String], base: &str) -> String {
    let used = |candidate: &str| names.iter().any(|name| name.eq_ignore_ascii_case(candidate));
    if !used(base) {
        return base.to_string();
    }
    (1..).map(|index| format!("{base}_{index}")).find(|candidate| !used(candidate)).unwrap_or_else(|| base.to_string())
}

pub(crate) fn unique_name<T: Named>(groups: &[Group<T>], base: &str) -> String {
    let names = groups.iter().flat_map(|group| group.items.iter().map(|item| item.name().to_string())).collect::<Vec<_>>();
    unique_name_from_names(&names, base)
}

pub(crate) fn unique_group_name<T>(groups: &[Group<T>], base: &str) -> String {
    let names = groups.iter().map(|group| group.name.clone()).collect::<Vec<_>>();
    unique_group_name_from_names(&names, base)
}

pub(crate) fn unique_group_name_from_names(names: &[String], base: &str) -> String {
    let used = |candidate: &str| names.iter().any(|name| name.eq_ignore_ascii_case(candidate));
    if !used(base) {
        return base.to_string();
    }
    (1..).map(|index| format!("{base} {index}")).find(|candidate| !used(candidate)).unwrap_or_else(|| base.to_string())
}

pub(crate) fn make_group_item_names_unique<T: Named>(groups: &mut [Group<T>]) -> bool {
    let reserved = groups.iter().flat_map(|group| group.items.iter().map(|item| item.name().to_string())).collect::<Vec<_>>();
    let mut taken = Vec::<String>::new();
    let mut changed = false;
    for group in groups {
        for item in &mut group.items {
            let name = item.name().to_string();
            if taken.iter().any(|existing| existing.eq_ignore_ascii_case(&name)) {
                item.set_name(next_available(&taken, &reserved, &name));
                changed = true;
            }
            taken.push(item.name().to_string());
        }
    }
    changed
}

pub(crate) fn make_flat_item_names_unique<T: Named>(items: &mut [T]) -> bool {
    let reserved = items.iter().map(|item| item.name().to_string()).collect::<Vec<_>>();
    let mut taken = Vec::<String>::new();
    let mut changed = false;
    for item in items {
        let name = item.name().to_string();
        if taken.iter().any(|existing| existing.eq_ignore_ascii_case(&name)) {
            item.set_name(next_available(&taken, &reserved, &name));
            changed = true;
        }
        taken.push(item.name().to_string());
    }
    changed
}

pub(crate) fn make_pattern_names_unique(items: &mut [photocraft_doc::Pattern]) -> bool {
    let reserved = items.iter().map(|item| item.name.clone()).collect::<Vec<_>>();
    let mut taken = Vec::<String>::new();
    let mut changed = false;
    for item in items {
        if taken.iter().any(|name| name.eq_ignore_ascii_case(&item.name)) {
            item.name = next_available(&taken, &reserved, &item.name);
            changed = true;
        }
        taken.push(item.name.clone());
    }
    changed
}

pub(crate) fn make_group_names_unique<T>(groups: &mut [Group<T>]) -> bool {
    let reserved = groups.iter().map(|group| group.name.clone()).collect::<Vec<_>>();
    let mut taken = Vec::<String>::new();
    let mut changed = false;
    for group in groups {
        if taken.iter().any(|existing| existing.eq_ignore_ascii_case(&group.name)) {
            let base = group.name.clone();
            group.name = (1..)
                .map(|index| format!("{base} {index}"))
                .find(|candidate| {
                    !taken.iter().any(|name| name.eq_ignore_ascii_case(candidate)) && !reserved.iter().any(|name| name.eq_ignore_ascii_case(candidate))
                })
                .unwrap_or(base);
            changed = true;
        }
        taken.push(group.name.clone());
    }
    changed
}

pub(crate) fn append_groups_unique<T: Named>(groups: &mut Vec<Group<T>>, defaults: Vec<Group<T>>) {
    groups.extend(defaults);
    make_group_item_names_unique(groups);
    make_group_names_unique(groups);
}

pub(crate) fn make_swatches_unique(groups: &mut [super::swatches::SwatchGroup]) -> bool {
    let reserved = groups.iter().flat_map(|group| group.entries.iter().map(|item| item.name.clone())).collect::<Vec<_>>();
    let mut taken = Vec::<String>::new();
    let mut changed = false;
    for group in groups.iter_mut() {
        for item in &mut group.entries {
            if taken.iter().any(|name| name.eq_ignore_ascii_case(&item.name)) {
                item.name = next_available(&taken, &reserved, &item.name);
                changed = true;
            }
            taken.push(item.name.clone());
        }
    }
    let reserved_groups = groups.iter().map(|group| group.name.clone()).collect::<Vec<_>>();
    let mut taken_groups = Vec::<String>::new();
    for group in groups {
        if taken_groups.iter().any(|name| name.eq_ignore_ascii_case(&group.name)) {
            let base = group.name.clone();
            group.name = (1..)
                .map(|index| format!("{base} {index}"))
                .find(|candidate| {
                    !taken_groups.iter().any(|name| name.eq_ignore_ascii_case(candidate))
                        && !reserved_groups.iter().any(|name| name.eq_ignore_ascii_case(candidate))
                })
                .unwrap_or(base);
            changed = true;
        }
        taken_groups.push(group.name.clone());
    }
    changed
}

fn next_available(taken: &[String], reserved: &[String], base: &str) -> String {
    (1..)
        .map(|index| format!("{base}_{index}"))
        .find(|candidate| !taken.iter().any(|name| name.eq_ignore_ascii_case(candidate)) && !reserved.iter().any(|name| name.eq_ignore_ascii_case(candidate)))
        .unwrap_or_else(|| base.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct Item(String);

    impl Named for Item {
        fn name(&self) -> &str {
            &self.0
        }
        fn set_name(&mut self, name: String) {
            self.0 = name;
        }
    }

    #[test]
    fn repairs_case_insensitive_item_collisions_without_stealing_reserved_names() {
        let mut groups = vec![
            Group::new("First", vec![Item("Paper".into())]),
            Group::new("Second", vec![Item("paper".into()), Item("PAPER".into()), Item("Paper_1".into())]),
        ];
        assert!(make_group_item_names_unique(&mut groups));
        assert_eq!(
            groups.iter().flat_map(|group| group.items.iter().map(|item| item.0.as_str())).collect::<Vec<_>>(),
            ["Paper", "paper_2", "PAPER_3", "Paper_1"]
        );
        assert!(!make_group_item_names_unique(&mut groups));
    }

    #[test]
    fn repairs_case_insensitive_group_collisions_without_stealing_reserved_names() {
        let mut groups = vec![Group::<String>::new("Textures", vec![]), Group::new("textures", vec![]), Group::new("Textures 1", vec![])];
        assert!(make_group_names_unique(&mut groups));
        assert_eq!(groups.iter().map(|group| group.name.as_str()).collect::<Vec<_>>(), ["Textures", "textures 2", "Textures 1"]);
    }
}
