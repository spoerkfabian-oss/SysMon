//! Shows only a part of a scan, for example only the videos.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::category::{Category, Special};
use crate::tree::{Kind, NodeId, Tree};

/// What to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// Only files of this type.
    Category(Category),
    /// Only folders of this type with everything in them.
    Special(Special),
}

/// The sizes of a tree when only the matching files count.
pub struct Selection {
    sizes: Vec<u64>,
    files: Vec<u32>,
}

impl Selection {
    /// Finds everything that matches. Must be made again after the tree has changed.
    pub fn new(tree: &Tree, filter: Filter) -> Self {
        let mut sizes = vec![0u64; tree.len()];
        let mut files = vec![0u32; tree.len()];
        // Parents come before their content.
        let mut whole = vec![false; tree.len()];
        for id in tree.ids() {
            let i = id.index();
            let around = tree.parent(id).is_some_and(|parent| whole[parent.index()]);
            let matches = match filter {
                Filter::Category(category) => {
                    tree.kind(id) == Kind::File && tree.category(id) == category
                }
                Filter::Special(special) => around || tree.special(id) == Some(special),
            };
            if matches && !tree.taken_out(id) {
                sizes[i] = tree.size(id);
                files[i] = tree.files(id);
                whole[i] = true;
            }
        }
        for id in tree.ids().rev() {
            let (Some(parent), i) = (tree.parent(id), id.index()) else {
                continue;
            };
            // A whole folder already contains the sum of its content.
            if !whole[parent.index()] && !tree.taken_out(id) {
                let parent = parent.index();
                sizes[parent] = sizes[parent].saturating_add(sizes[i]);
                files[parent] = files[parent].saturating_add(files[i]);
            }
        }
        Self { sizes, files }
    }
}

/// A tree, or the part of it that was selected.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    tree: &'a Tree,
    selection: Option<&'a Selection>,
}

impl<'a> Shown<'a> {
    /// Without a selection, everything is shown.
    pub fn new(tree: &'a Tree, selection: Option<&'a Selection>) -> Self {
        Self { tree, selection }
    }

    /// Everything, also what is not shown.
    pub fn tree(self) -> &'a Tree {
        self.tree
    }

    /// Bytes on the disk that match.
    pub fn size(self, id: NodeId) -> u64 {
        self.selection
            .map_or_else(|| self.tree.size(id), |s| s.sizes[id.index()])
    }

    /// How many files match.
    pub fn files(self, id: NodeId) -> u32 {
        self.selection
            .map_or_else(|| self.tree.files(id), |s| s.files[id.index()])
    }

    /// The content of a folder that matches, the biggest first.
    pub fn children(self, id: NodeId) -> Cow<'a, [NodeId]> {
        let all = self.tree.children(id);
        if self.selection.is_none() {
            return Cow::Borrowed(all);
        }
        let matches = |id: &NodeId| self.size(*id) > 0 || self.files(*id) > 0;
        let mut some: Vec<_> = all.iter().copied().filter(matches).collect();
        // Stable, so equal sizes stay in the order of the tree.
        some.sort_by_key(|id| Reverse(self.size(*id)));
        Cow::Owned(some)
    }

    /// The biggest files somewhere in a folder that match, at most `count`, the biggest first.
    pub fn largest(self, folder: NodeId, count: usize) -> Vec<NodeId> {
        let mut files = Vec::new();
        // No file is bigger than the folders around it. So whatever comes first here is bigger
        // than everything in all folders that were not opened yet.
        let mut next = BinaryHeap::from([(self.size(folder), Reverse(folder))]);
        while let Some((size, Reverse(node))) = next.pop() {
            if size == 0 || files.len() == count {
                break;
            }
            match self.tree.kind(node) {
                Kind::File => files.push(node),
                Kind::Folder => {
                    let children = self.children(node);
                    next.extend(children.iter().map(|id| (self.size(*id), Reverse(*id))));
                }
                Kind::Other | Kind::Foreign => {}
            }
        }
        files
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Entry, id};

    /// video (100), project/{Cargo.toml, target/{lib.rlib (50), clip.mkv (7)}, clip.mkv (30)}
    fn tree() -> Tree {
        let mut tree = Tree::new("/".into(), 0);
        let entry = |name: &str, kind, size| Entry::new(name.into(), kind, size);
        let top = vec![
            entry("video.mp4", Kind::File, 100),
            entry("project", Kind::Folder, 4),
        ];
        let project = id(tree.add_children(Tree::ROOT, top).unwrap().start + 1);
        let content = vec![
            entry("Cargo.toml", Kind::File, 1),
            entry("target", Kind::Folder, 4),
            entry("clip.mkv", Kind::File, 30),
        ];
        let target = id(tree.add_children(project, content).unwrap().start + 1);
        let content = vec![
            entry("lib.rlib", Kind::File, 50),
            entry("clip.mkv", Kind::File, 7),
        ];
        tree.add_children(target, content).unwrap();
        tree.finish();
        tree
    }

    fn lines(shown: Shown) -> Vec<(String, u64, u32)> {
        let mut lines = Vec::new();
        let mut open = vec![Tree::ROOT];
        while let Some(id) = open.pop() {
            let path = shown.tree().path(id).to_string_lossy().into_owned();
            lines.push((path, shown.size(id), shown.files(id)));
            open.extend(shown.children(id).iter().rev());
        }
        lines
    }

    fn expect(tree: &Tree, filter: Filter, expected: &[(&str, u64, u32)]) {
        let selection = Selection::new(tree, filter);
        let lines = lines(Shown::new(tree, Some(&selection)));
        let lines: Vec<_> = lines.iter().map(|(p, s, f)| (p.as_str(), *s, *f)).collect();
        assert_eq!(lines, expected);
    }

    #[test]
    fn only_files_of_a_type_count() {
        let expected = [
            ("/", 137, 3),
            ("/video.mp4", 100, 1),
            ("/project", 37, 2),
            ("/project/clip.mkv", 30, 1),
            ("/project/target", 7, 1),
            ("/project/target/clip.mkv", 7, 1),
        ];
        expect(&tree(), Filter::Category(Category::Video), &expected);
    }

    #[test]
    fn special_folders_count_with_all_content() {
        let mut tree = tree();
        let filter = Filter::Special(Special::RustTarget);
        let mut expected = vec![
            ("/", 61, 2),
            ("/project", 61, 2),
            ("/project/target", 61, 2),
            ("/project/target/lib.rlib", 50, 1),
            ("/project/target/clip.mkv", 7, 1),
        ];
        expect(&tree, filter, &expected);
        let project = tree.children(Tree::ROOT)[1];
        let target = tree.children(project)[0];
        tree.remove(tree.children(target)[0]);
        expected.remove(3);
        for line in &mut expected[..3] {
            (line.1, line.2) = (11, 1);
        }
        expect(&tree, filter, &expected);
        tree.remove(target);
        expect(&tree, filter, &[("/", 0, 0)]);
    }

    #[test]
    fn without_a_filter_everything_is_shown() {
        let tree = tree();
        let shown = Shown::new(&tree, None);
        assert_eq!(shown.size(Tree::ROOT), 196);
        assert_eq!(*shown.children(Tree::ROOT), *tree.children(Tree::ROOT));
    }

    #[test]
    fn the_largest_files_come_from_all_folders() {
        let tree = tree();
        let names = |shown: Shown, folder, count| -> Vec<_> {
            let files = shown.largest(folder, count).into_iter();
            files.map(|id| tree.name(id).to_owned()).collect()
        };
        let all = Shown::new(&tree, None);
        let largest = names(all, Tree::ROOT, 3);
        assert_eq!(largest[1..], ["lib.rlib", "clip.mkv"]);
        assert_eq!(tree.size(all.largest(Tree::ROOT, 1)[0]), 100);
        let mut inside = tree.children(Tree::ROOT).iter();
        let folder = *inside.find(|id| tree.kind(**id) == Kind::Folder).unwrap();
        assert_eq!(names(all, folder, 1), ["lib.rlib"]);
        let videos = Selection::new(&tree, Filter::Category(Category::Video));
        let videos = Shown::new(&tree, Some(&videos));
        assert_eq!(names(videos, folder, 9), ["clip.mkv", "clip.mkv"]);
    }
}
