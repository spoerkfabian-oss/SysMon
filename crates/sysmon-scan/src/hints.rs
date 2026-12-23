//! Points out folders that take up unusually much space.

use crate::category::Special;
use crate::tree::{Kind, NodeId, Tree};

const GIB: u64 = 1 << 30;
/// Smaller folders are never pointed out.
const MIN_SIZE: u64 = GIB;
/// Files directly in a folder must take up at least one part in so many of the whole scan.
const MIN_PART: u64 = 20;
const MAX_HINTS: usize = 10;

/// Why a folder is pointed out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// A special folder has become big.
    Special(Special),
    /// The files directly in this folder are big, without the folders in it.
    Files,
}

/// A folder that takes up unusually much space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hint {
    /// The folder.
    pub folder: NodeId,
    /// Why it is here.
    pub reason: Reason,
    /// Bytes on the disk that the reason is about.
    pub size: u64,
}

/// The most important hints, the biggest first.
pub(crate) fn find(tree: &Tree) -> Vec<Hint> {
    let mut direct = vec![0u64; tree.len()];
    // Whether a folder is special or inside a special one. Parents come before their content.
    let mut special = vec![false; tree.len()];
    let mut hints = Vec::new();
    for id in tree.ids().filter(|id| !tree.taken_out(*id)) {
        let i = id.index();
        let parent = tree.parent(id).map(NodeId::index);
        if tree.kind(id) != Kind::Folder {
            if let Some(parent) = parent {
                direct[parent] = direct[parent].saturating_add(tree.size(id));
            }
            continue;
        }
        let inside = parent.is_some_and(|parent| special[parent]);
        special[i] = inside || tree.special(id).is_some();
        if let Some(kind) = tree.special(id).filter(|_| !inside)
            && tree.size(id) >= MIN_SIZE
            && !tree.removed(id)
        {
            hints.push(Hint {
                folder: id,
                reason: Reason::Special(kind),
                size: tree.size(id),
            });
        }
    }
    let enough = MIN_SIZE.max(tree.size(Tree::ROOT) / MIN_PART);
    for id in tree.ids() {
        let i = id.index();
        if direct[i] >= enough && !special[i] && !tree.removed(id) {
            hints.push(Hint {
                folder: id,
                reason: Reason::Files,
                size: direct[i],
            });
        }
    }
    hints.sort_by_key(|hint| std::cmp::Reverse(hint.size));
    hints.truncate(MAX_HINTS);
    hints
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Entry, id};

    #[test]
    fn points_at_the_folder_that_is_responsible() {
        let mut tree = Tree::new("/".into(), 0);
        let entry = |name: &str, kind, size| Entry::new(name.into(), kind, size);
        let home = tree.add_children(Tree::ROOT, vec![entry("home", Kind::Folder, 0)]);
        let home = id(home.unwrap().start);
        let folders = ["videos", ".cache", "small", "many"];
        let folders = folders.map(|name| entry(name, Kind::Folder, 0)).into();
        let start = tree.add_children(home, folders).unwrap().start;
        let [videos, cache, small, many] = [0, 1, 2, 3].map(|i| id(start + i));
        let file = |size| vec![entry("a", Kind::File, size), entry("b", Kind::File, size)];
        tree.add_children(videos, file(20 * GIB)).unwrap();
        tree.add_children(small, file(GIB / 4)).unwrap();
        // More than 1 GB, but not much compared to everything.
        tree.add_children(many, file(GIB)).unwrap();
        let inner = tree.add_children(cache, vec![entry("browser", Kind::Folder, 0)]);
        let inner = id(inner.unwrap().start);
        tree.add_children(inner, file(3 * GIB)).unwrap();
        tree.finish();
        let hint = |folder, reason, size| Hint {
            folder,
            reason,
            size,
        };
        let cache = hint(cache, Reason::Special(Special::Cache), 6 * GIB);
        assert_eq!(find(&tree), [hint(videos, Reason::Files, 40 * GIB), cache]);
        tree.remove(videos);
        let many = hint(many, Reason::Files, 2 * GIB);
        assert_eq!(find(&tree), [cache, many]);
    }
}
