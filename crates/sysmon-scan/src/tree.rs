//! The result of a scan: all files and folders in one flat list.

use std::ffi::{OsStr, OsString};
use std::ops::Range;
use std::path::PathBuf;

/// Names one file or folder of a [`Tree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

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
}

struct Node {
    name: Box<OsStr>,
    parent: u32,
    first_child: u32,
    children: u32,
    kind: Kind,
    unreadable: bool,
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
            unreadable: false,
            size,
            files: 0,
        };
        Self {
            path,
            nodes: vec![root],
            sorted: Vec::new(),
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
            unreadable: false,
            size: entry.size,
            files: u32::from(matches!(entry.kind, Kind::File | Kind::Other)),
        }));
        Some(start..end)
    }

    /// Takes the size away from a file, because another name of it counts already.
    pub(crate) fn clear_size(&mut self, id: NodeId) {
        if let Some(node) = self.nodes.get_mut(id.0 as usize) {
            node.size = 0;
        }
    }

    /// Remembers that something in this folder could not be read.
    pub(crate) fn set_unreadable(&mut self, id: NodeId) {
        if let Some(node) = self.nodes.get_mut(id.0 as usize) {
            node.unreadable = true;
        }
    }

    /// Adds the sizes of all files to the folders around them and sorts. Call once, at the end.
    pub(crate) fn finish(&mut self) {
        for i in (1..self.nodes.len()).rev() {
            let node = &self.nodes[i];
            let (parent, size, files) = (node.parent, node.size, node.files);
            let parent = &mut self.nodes[parent as usize];
            parent.size = parent.size.saturating_add(size);
            parent.files = parent.files.saturating_add(files);
        }
        self.nodes.shrink_to_fit();
        let nodes = &self.nodes;
        self.sorted = (0..nodes.len() as u32).map(NodeId).collect();
        for folder in nodes.iter().filter(|node| node.children > 1) {
            self.sorted[folder.range()].sort_unstable_by(|a, b| {
                let (a, b) = (&nodes[a.0 as usize], &nodes[b.0 as usize]);
                b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name))
            });
        }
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

    /// Whether something directly in this folder could not be read, so that its size is too small.
    pub fn unreadable(&self, id: NodeId) -> bool {
        self.node(id).unreadable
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

/// The id for a number from [`Tree::add_children`].
pub(crate) fn id(number: u32) -> NodeId {
    NodeId(number)
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    fn entry(name: &str, kind: Kind, size: u64) -> Entry {
        Entry {
            name: name.into(),
            kind,
            size,
        }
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
    fn names_that_are_no_valid_text_give_the_exact_path() {
        let mut tree = Tree::new("/data".into(), 0);
        let name = OsString::from_vec(b"\xff\xfe".to_vec());
        let entries = vec![Entry {
            name: name.clone(),
            kind: Kind::File,
            size: 1,
        }];
        let added = tree.add_children(Tree::ROOT, entries).unwrap();
        assert_eq!(
            tree.path(id(added.start)),
            PathBuf::from("/data").join(name)
        );
    }
}
