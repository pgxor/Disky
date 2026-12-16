//! A compact, flat file tree.
//!
//! Every file and folder is one fixed-size `Node` (48 bytes) in a single `Vec`,
//! and all names live in one shared `String`. There is no per-file heap
//! allocation, which is what keeps millions of entries cheap in memory.

/// "No node": used for missing parents, children and siblings.
pub const NONE: u32 = u32::MAX;
/// The root of the scanned volume is always node 0.
pub const ROOT: u32 = 0;

const DIR: u8 = 1;

#[derive(Clone, Copy, Debug)]
pub struct Node {
    /// Size on disk. For folders, the total of everything inside after `finish()`.
    pub size: u64,
    /// Logical size (the file length). Aggregated like `size`.
    pub logical: u64,
    pub parent: u32,
    pub first_child: u32,
    pub next_sibling: u32,
    name_start: u32,
    /// Number of files in this subtree (1 for a file).
    pub files: u32,
    /// Last modified time, Unix seconds. For folders, the newest in the subtree.
    pub mtime: u32,
    name_len: u16,
    flags: u8,
}

impl Node {
    #[inline]
    pub fn is_dir(&self) -> bool {
        self.flags & DIR != 0
    }
}

pub struct Tree {
    pub nodes: Vec<Node>,
    names: String,
    pub total_files: u64,
    pub total_dirs: u64,
}

impl Tree {
    /// Creates a tree whose root folder is called `root_name` (for example "C:").
    pub fn new(root_name: &str) -> Self {
        let mut t = Tree { nodes: Vec::new(), names: String::new(), total_files: 0, total_dirs: 0 };
        t.add(NONE, root_name, true, 0, 0, 0);
        t
    }

    pub fn with_capacity(root_name: &str, nodes: usize, name_bytes: usize) -> Self {
        let mut t = Tree {
            nodes: Vec::with_capacity(nodes),
            names: String::with_capacity(name_bytes),
            total_files: 0,
            total_dirs: 0,
        };
        t.add(NONE, root_name, true, 0, 0, 0);
        t
    }

    /// Adds a node. A parent must always be added before its children.
    pub fn add(&mut self, parent: u32, name: &str, dir: bool, size: u64, logical: u64, mtime: u32) -> u32 {
        let start = self.names.len();
        self.names.push_str(name);
        self.push(parent, start, dir, size, logical, mtime)
    }

    /// Same as `add`, for a UTF-16 name straight from NTFS.
    pub fn add_utf16(&mut self, parent: u32, name: &[u16], dir: bool, size: u64, logical: u64, mtime: u32) -> u32 {
        let start = self.names.len();
        for c in char::decode_utf16(name.iter().copied()) {
            self.names.push(c.unwrap_or('\u{FFFD}'));
        }
        self.push(parent, start, dir, size, logical, mtime)
    }

    fn push(&mut self, parent: u32, start: usize, dir: bool, size: u64, logical: u64, mtime: u32) -> u32 {
        let idx = self.nodes.len() as u32;
        debug_assert!(parent == NONE || parent < idx, "parents must be added before children");
        let len = (self.names.len() - start).min(u16::MAX as usize);
        let next_sibling = if parent != NONE {
            let p = &mut self.nodes[parent as usize];
            let old = p.first_child;
            p.first_child = idx;
            old
        } else {
            NONE
        };
        self.nodes.push(Node {
            size,
            logical,
            parent,
            first_child: NONE,
            next_sibling,
            name_start: start as u32,
            files: if dir { 0 } else { 1 },
            mtime,
            name_len: len as u16,
            flags: if dir { DIR } else { 0 },
        });
        idx
    }

    /// Rolls sizes, file counts and newest times up into every folder.
    /// Children always have a higher index than their parent, so one
    /// backwards pass is enough.
    pub fn finish(&mut self) {
        for i in (1..self.nodes.len()).rev() {
            let n = self.nodes[i];
            if n.parent == NONE {
                continue;
            }
            let p = &mut self.nodes[n.parent as usize];
            p.size += n.size;
            p.logical += n.logical;
            p.files = p.files.saturating_add(n.files);
            p.mtime = p.mtime.max(n.mtime);
        }
        self.total_files = self.nodes[ROOT as usize].files as u64;
        self.total_dirs = self.nodes.iter().filter(|n| n.is_dir()).count().saturating_sub(1) as u64;
        self.nodes.shrink_to_fit();
        self.names.shrink_to_fit();
    }

    #[inline]
    pub fn node(&self, i: u32) -> &Node {
        &self.nodes[i as usize]
    }

    pub fn name(&self, i: u32) -> &str {
        let n = &self.nodes[i as usize];
        let s = n.name_start as usize;
        self.names.get(s..s + n.name_len as usize).unwrap_or("?")
    }

    pub fn children(&self, i: u32) -> Children<'_> {
        Children { tree: self, next: self.nodes[i as usize].first_child }
    }

    /// Children, largest first.
    pub fn sorted_children(&self, i: u32) -> Vec<u32> {
        let mut v: Vec<u32> = self.children(i).collect();
        v.sort_unstable_by(|a, b| self.nodes[*b as usize].size.cmp(&self.nodes[*a as usize].size));
        v
    }

    /// The chain from the root down to `i`, both included.
    pub fn ancestors(&self, mut i: u32) -> Vec<u32> {
        let mut v = vec![i];
        while self.nodes[i as usize].parent != NONE {
            i = self.nodes[i as usize].parent;
            v.push(i);
        }
        v.reverse();
        v
    }

    /// Full Windows path, for example `C:\Users\alex`.
    pub fn path(&self, i: u32) -> String {
        let chain = self.ancestors(i);
        let mut s = String::new();
        for (k, &n) in chain.iter().enumerate() {
            if k > 0 {
                s.push('\\');
            }
            s.push_str(self.name(n));
        }
        if chain.len() == 1 {
            s.push('\\');
        }
        s
    }

    /// Approximate memory used by the tree, in bytes.
    pub fn memory_bytes(&self) -> usize {
        self.nodes.capacity() * std::mem::size_of::<Node>() + self.names.capacity()
    }
}

pub struct Children<'a> {
    tree: &'a Tree,
    next: u32,
}

impl Iterator for Children<'_> {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next == NONE {
            return None;
        }
        let cur = self.next;
        self.next = self.tree.nodes[cur as usize].next_sibling;
        Some(cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregates_sizes_and_paths() {
        let mut t = Tree::new("C:");
        let users = t.add(ROOT, "Users", true, 0, 0, 10);
        let a = t.add(users, "a.bin", false, 4096, 4000, 50);
        t.add(users, "b.bin", false, 8192, 8000, 20);
        t.add(ROOT, "pagefile.sys", false, 100, 100, 5);
        t.finish();
        assert_eq!(t.node(ROOT).size, 4096 + 8192 + 100);
        assert_eq!(t.node(users).files, 2);
        assert_eq!(t.node(users).mtime, 50);
        assert_eq!(t.total_files, 3);
        assert_eq!(t.total_dirs, 1);
        assert_eq!(t.path(a), r"C:\Users\a.bin");
        assert_eq!(t.path(ROOT), r"C:\");
        assert_eq!(t.sorted_children(users)[0], a + 1);
    }
}
