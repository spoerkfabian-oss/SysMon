//! The result of a scan: all files and folders in one flat list.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::ops::Range;
use std::path::PathBuf;

use crate::category::{Category, Special};

/// Names one file or folder of a [`Tree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

impl NodeId {
    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }
}

/// What a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A folder.
    Folder,
    /// A normal file.
    File,
    /// A symbolic link, socket or device.
    Other,
    /// A folder on another file system. The scanner does not look into it.
    Foreign,
}

/// A file or folder that the scanner has found.
pub(crate) struct Entry {
    pub(crate) name: OsString,
    pub(crate) kind: Kind,
    /// Bytes on the disk, without the content of a folder.
    pub(crate) size: u64,
    category: Category,
}

impl Entry {
    pub(crate) fn new(name: OsString, kind: Kind, size: u64) -> Self {
        let category = match kind {
            Kind::File => Category::of(&name),
            Kind::Folder | Kind::Foreign | Kind::Other => Category::Other,
        };
        Self {
            name,
            kind,
            size,
            category,
        }
    }
}

struct Node {
    name: Box<OsStr>,
    parent: u32,
    first_child: u32,
    children: u32,
    kind: Kind,
    category: Category,
    special: Option<Special>,
    /// Something directly in it could not be read.
    unreadable: bool,
    /// How many things could not be read, summed up like `size`.
    problems: u32,
    removed: bool,
    /// First only the node itself, after `finish` with everything in it.
    size: u64,
    files: u32,
}

impl Node {
    fn range(&self) -> Range<usize> {
        let start = self.first_child as usize;
        start..start + self.children as usize
    }
}

/// All files and folders below one folder.
///
/// Parents always come before their children, and the children of a folder are next to each
/// other. So sums need no recursion, however deep the folders are.
pub struct Tree {
    path: PathBuf,
    nodes: Vec<Node>,
    /// The children of every folder at the same positions as in `nodes`, but the biggest first.
    sorted: Vec<NodeId>,
    /// Files with several names. The first name has the size, the others have none.
    links: Vec<Vec<NodeId>>,
}

/// How much [`Tree::remove`] has taken away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Removed {
    pub(crate) files: u64,
    pub(crate) folders: u64,
    pub(crate) unreadable: u64,
}

impl Tree {
    /// The folder where the scan started.
    pub const ROOT: NodeId = NodeId(0);

    pub(crate) fn new(path: PathBuf, size: u64) -> Self {
        let name = path.clone().into_os_string().into_boxed_os_str();
        let root = Node {
            name,
            parent: 0,
            first_child: 0,
            children: 0,
            kind: Kind::Folder,
            category: Category::Other,
            special: None,
            unreadable: false,
            problems: 0,
            removed: false,
            size,
            files: 0,
        };
        Self {
            path,
            nodes: vec![root],
            sorted: Vec::new(),
            links: Vec::new(),
        }
    }

    /// Adds the whole content of a folder. Returns the ids, in the order of `entries`, or `None`
    /// if the tree is full. Must be called at most once for each folder.
    pub(crate) fn add_children(
        &mut self,
        parent: NodeId,
        entries: Vec<Entry>,
    ) -> Option<Range<u32>> {
        let start = u32::try_from(self.nodes.len()).ok()?;
        let count = u32::try_from(entries.len()).ok()?;
        let end = start.checked_add(count)?;
        let folder = self.nodes.get_mut(parent.0 as usize)?;
        folder.first_child = start;
        folder.children = count;
        self.nodes.extend(entries.into_iter().map(|entry| Node {
            name: entry.name.into_boxed_os_str(),
            parent: parent.0,
            first_child: 0,
            children: 0,
            kind: entry.kind,
            category: entry.category,
            special: None,
            unreadable: false,
            problems: 0,
            removed: false,
            size: entry.size,
            files: u32::from(matches!(entry.kind, Kind::File | Kind::Other)),
        }));
        Some(start..end)
    }

    /// Counts a file with several names only once, at the first name.
    pub(crate) fn set_links(&mut self, names: Vec<NodeId>) {
        for id in names.iter().skip(1) {
            self.nodes[id.0 as usize].size = 0;
        }
        self.links.push(names);
    }

    /// Remembers how many things directly in this folder could not be read.
    pub(crate) fn set_unreadable(&mut self, id: NodeId, problems: u32) {
        if let Some(node) = self.nodes.get_mut(id.0 as usize) {
            node.unreadable = problems > 0;
            node.problems = problems;
        }
    }

    /// Adds the sizes of all files to the folders around them and sorts. Call once, at the end.
    pub(crate) fn finish(&mut self) {
        for i in (1..self.nodes.len()).rev() {
            let node = &self.nodes[i];
            let (parent, size, files) = (node.parent, node.size, node.files);
            let problems = node.problems;
            let parent = &mut self.nodes[parent as usize];
            parent.size = parent.size.saturating_add(size);
            parent.files = parent.files.saturating_add(files);
            parent.problems = parent.problems.saturating_add(problems);
        }
        self.nodes.shrink_to_fit();
        let nodes = &self.nodes;
        self.sorted = (0..nodes.len() as u32).map(NodeId).collect();
        for folder in nodes.iter().filter(|node| node.children > 1) {
            sort(nodes, &mut self.sorted[folder.range()]);
        }
        self.find_special_folders();
    }

    /// Marks all special folders anew. Needs the sorted children.
    fn find_special_folders(&mut self) {
        // The name of the root is its whole path.
        let root = self.path.file_name().and_then(Special::of);
        self.nodes[0].special = root;
        for i in 1..self.nodes.len() {
            let node = &self.nodes[i];
            let parent = node.parent as usize;
            match node.kind {
                Kind::Folder => {
                    // The signs in it come later in the list and are more exact.
                    let special = Special::of(&node.name);
                    self.nodes[i].special = special;
                }
                // Programs put this file into folders that need no backup.
                Kind::File if !node.removed && *node.name == *"CACHEDIR.TAG" => {
                    self.nodes[parent].special.get_or_insert(Special::Cache);
                }
                _ => {}
            }
        }
        // Rust's folder is a cache, too, so this comes afterwards.
        for i in 1..self.nodes.len() {
            let node = &self.nodes[i];
            let parent = node.parent as usize;
            if node.kind != Kind::File || node.removed {
                continue;
            }
            if *node.name == *".rustc_info.json" {
                self.nodes[parent].special = Some(Special::RustTarget);
            } else if *node.name == *"Cargo.toml" {
                let around = &self.sorted[self.nodes[parent].range()];
                let target = around.iter().find(|sibling| {
                    let sibling = self.node(**sibling);
                    sibling.kind == Kind::Folder && *sibling.name == *"target"
                });
                if let Some(target) = target.copied() {
                    self.nodes[target.0 as usize].special = Some(Special::RustTarget);
                }
            }
        }
    }

    /// Takes out a file or folder that is no longer there. All other ids stay valid.
    /// `None` for the root and for what is already gone.
    pub(crate) fn remove(&mut self, id: NodeId) -> Option<Removed> {
        let parent = self.parent(id)?;
        if self.removed(id) {
            return None;
        }
        let mut gone = Removed {
            files: self.files(id).into(),
            folders: 0,
            unreadable: self.unreadable_inside(id).into(),
        };
        let mut open = vec![id];
        while let Some(id) = open.pop() {
            let folder = matches!(self.kind(id), Kind::Folder | Kind::Foreign);
            gone.folders += u64::from(folder);
            open.extend(self.children(id));
        }
        // Sorted once at the end, because there can be many links in the same folder.
        let mut changed = HashSet::new();
        self.move_links_out_of(id, &mut changed);

        let (size, files) = (self.size(id), self.files(id));
        let problems = self.unreadable_inside(id);
        let range = self.node(parent).range();
        let place = self.sorted[range.clone()].iter().position(|c| *c == id)?;
        // The last place no longer belongs to the folder.
        self.sorted[range].get_mut(place..)?.rotate_left(1);
        self.nodes[parent.0 as usize].children -= 1;
        self.nodes[id.0 as usize].removed = true;
        self.change_sizes_around(id, &mut changed, |node| {
            node.size = node.size.saturating_sub(size);
            node.files = node.files.saturating_sub(files);
            node.problems = node.problems.saturating_sub(problems);
        });
        for folder in changed {
            let range = self.node(folder).range();
            sort(&self.nodes, &mut self.sorted[range]);
        }
        self.find_special_folders();
        Some(gone)
    }

    /// If a name with the size of a file is inside of `gone`, another name gets the size.
    fn move_links_out_of(&mut self, gone: NodeId, changed: &mut HashSet<NodeId>) {
        let mut links = std::mem::take(&mut self.links);
        for names in &mut links {
            let Some(first) = names.first().copied() else {
                continue;
            };
            names.retain(|name| !self.contains(gone, *name));
            let Some(next) = names.first().copied().filter(|next| *next != first) else {
                continue;
            };
            let size = self.size(first);
            for (name, sign) in [(first, false), (next, true)] {
                let change = |node: &mut Node| {
                    node.size = if sign {
                        node.size.saturating_add(size)
                    } else {
                        node.size.saturating_sub(size)
                    };
                };
                change(&mut self.nodes[name.0 as usize]);
                self.change_sizes_around(name, changed, change);
            }
        }
        links.retain(|names| names.len() > 1);
        self.links = links;
    }

    /// Changes all folders around a node. The content of the `changed` ones must be sorted again.
    fn change_sizes_around(
        &mut self,
        id: NodeId,
        changed: &mut HashSet<NodeId>,
        change: impl Fn(&mut Node),
    ) {
        let mut current = id;
        while let Some(parent) = self.parent(current) {
            change(&mut self.nodes[parent.0 as usize]);
            changed.insert(parent);
            current = parent;
        }
    }

    /// Whether `id` is `folder` itself or somewhere inside it.
    pub fn contains(&self, folder: NodeId, id: NodeId) -> bool {
        // Parents have smaller numbers than their content.
        let mut current = id;
        while current > folder {
            match self.parent(current) {
                Some(parent) => current = parent,
                None => return false,
            }
        }
        current == folder
    }

    /// Whether it was taken out, alone or together with a folder around it.
    pub fn removed(&self, id: NodeId) -> bool {
        let mut current = Some(id);
        while let Some(id) = current {
            if self.node(id).removed {
                return true;
            }
            current = self.parent(id);
        }
        false
    }

    // Ids only come from this tree, so they always exist.
    fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    /// The name without the path. For the root, the whole path.
    pub fn name(&self, id: NodeId) -> &OsStr {
        &self.node(id).name
    }

    /// What the node is.
    pub fn kind(&self, id: NodeId) -> Kind {
        self.node(id).kind
    }

    /// The type of a file.
    pub fn category(&self, id: NodeId) -> Category {
        self.node(id).category
    }

    /// Whether programs fill this folder by themselves.
    pub fn special(&self, id: NodeId) -> Option<Special> {
        self.node(id).special
    }

    /// All ids, also of what was removed.
    pub(crate) fn ids(&self) -> impl DoubleEndedIterator<Item = NodeId> + use<> {
        (0..self.nodes.len() as u32).map(NodeId)
    }

    /// Whether exactly this was removed. See [`Tree::removed`] for its content.
    pub(crate) fn taken_out(&self, id: NodeId) -> bool {
        self.node(id).removed
    }

    /// Whether something directly in this folder could not be read, so that its size is too small.
    pub fn unreadable(&self, id: NodeId) -> bool {
        self.node(id).unreadable
    }

    /// How many things in this folder and the folders in it could not be read.
    pub fn unreadable_inside(&self, id: NodeId) -> u32 {
        self.node(id).problems
    }

    /// Bytes on the disk, for a folder with everything in it.
    pub fn size(&self, id: NodeId) -> u64 {
        self.node(id).size
    }

    /// How many files are in it. A file counts as one.
    pub fn files(&self, id: NodeId) -> u32 {
        self.node(id).files
    }

    /// The folder around it, `None` for the root.
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        (id != Self::ROOT).then(|| NodeId(self.node(id).parent))
    }

    /// The content of a folder, the biggest first.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.sorted[self.node(id).range()]
    }

    /// The whole path.
    pub fn path(&self, id: NodeId) -> PathBuf {
        let mut names = Vec::new();
        let mut current = id;
        while let Some(parent) = self.parent(current) {
            names.push(self.name(current));
            current = parent;
        }
        let mut path = self.path.clone();
        path.extend(names.into_iter().rev());
        path
    }

    /// How many files and folders there are, with the root.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Never true, the root always exists.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

/// The biggest first.
fn sort(nodes: &[Node], ids: &mut [NodeId]) {
    ids.sort_unstable_by(|a, b| {
        let (a, b) = (&nodes[a.0 as usize], &nodes[b.0 as usize]);
        b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name))
    });
}

/// The id for a number from [`Tree::add_children`].
pub(crate) fn id(number: u32) -> NodeId {
    NodeId(number)
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    fn entry(name: &str, kind: Kind, size: u64) -> Entry {
        Entry::new(name.into(), kind, size)
    }

    #[test]
    fn folders_contain_the_sum_of_their_content() {
        let mut tree = Tree::new("/data".into(), 1);
        let entries = vec![
            entry("small", Kind::File, 10),
            entry("folder", Kind::Folder, 4),
        ];
        let top = tree.add_children(Tree::ROOT, entries).unwrap();
        let folder = id(top.start + 1);
        tree.add_children(
            folder,
            vec![entry("a", Kind::File, 100), entry("b", Kind::Other, 0)],
        );
        tree.finish();
        assert_eq!(tree.size(Tree::ROOT), 115);
        assert_eq!(tree.files(Tree::ROOT), 3);
        assert_eq!(tree.size(folder), 104);
        assert_eq!(tree.children(Tree::ROOT), [folder, id(top.start)]);
        assert_eq!(tree.parent(folder), Some(Tree::ROOT));
        assert_eq!(tree.parent(Tree::ROOT), None);
    }

    #[test]
    fn very_deep_folders_do_not_overflow_the_stack() {
        let mut tree = Tree::new("/".into(), 0);
        let mut folder = Tree::ROOT;
        for _ in 0..100_000 {
            let added = tree.add_children(folder, vec![entry("d", Kind::Folder, 1)]);
            folder = id(added.unwrap().start);
        }
        tree.finish();
        assert_eq!(tree.size(Tree::ROOT), 100_000);
        assert_eq!(tree.path(folder).components().count(), 100_001);
    }

    #[test]
    fn special_folders_are_recognised_by_their_content() {
        let mut tree = Tree::new("/".into(), 0);
        let mut add = |parent, names: &[(&str, Kind)]| {
            let entries = names.iter().map(|(name, kind)| entry(name, *kind, 0));
            let start = tree.add_children(parent, entries.collect()).unwrap().start;
            move |i| id(start + i)
        };
        let (file, folder) = (Kind::File, Kind::Folder);
        let top = add(
            Tree::ROOT,
            &[
                ("rust", folder),
                ("target", folder),
                ("other", folder),
                ("tagged", folder),
                ("node_modules", folder),
                (".Trash-1000", folder),
                ("cache", file),
            ],
        );
        let project = add(top(0), &[("target", folder), ("Cargo.toml", file)]);
        let _ = add(project(0), &[("CACHEDIR.TAG", file)]);
        let _ = add(top(2), &[(".rustc_info.json", file)]);
        let _ = add(top(3), &[("CACHEDIR.TAG", file)]);
        tree.finish();
        assert_eq!(tree.special(project(0)), Some(Special::RustTarget));
        assert_eq!(tree.special(top(1)), None, "just a folder with this name");
        assert_eq!(tree.special(top(2)), Some(Special::RustTarget));
        assert_eq!(tree.special(top(3)), Some(Special::Cache));
        assert_eq!(tree.special(top(4)), Some(Special::NodeModules));
        assert_eq!(tree.special(top(5)), Some(Special::Trash));
        assert_eq!(tree.special(top(6)), None);
    }

    #[test]
    fn names_that_are_no_valid_text_give_the_exact_path() {
        let mut tree = Tree::new("/data".into(), 0);
        let name = OsString::from_vec(b"\xff\xfe".to_vec());
        let entries = vec![Entry::new(name.clone(), Kind::File, 1)];
        let added = tree.add_children(Tree::ROOT, entries).unwrap();
        assert_eq!(
            tree.path(id(added.start)),
            PathBuf::from("/data").join(name)
        );
    }

    #[test]
    fn special_folders_are_marked_like_in_a_new_scan() {
        let mut tree = Tree::new("/home/me/.cache".into(), 0);
        let top = vec![
            entry("Cargo.toml", Kind::File, 1),
            entry("target", Kind::Folder, 0),
            entry("other", Kind::File, 1),
        ];
        let top = tree.add_children(Tree::ROOT, top).unwrap();
        tree.finish();
        let (toml, target, other) = (id(top.start), id(top.start + 1), id(top.start + 2));
        assert_eq!(tree.special(Tree::ROOT), Some(Special::Cache));
        assert_eq!(tree.special(target), Some(Special::RustTarget));
        tree.remove(other).unwrap();
        assert_eq!(tree.special(target), Some(Special::RustTarget));
        tree.remove(toml).unwrap();
        assert_eq!(tree.special(target), None);
    }
}
