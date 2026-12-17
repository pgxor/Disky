//! A compact, flat file tree.
//!
//! Every file and folder is one fixed-size `Node` (48 bytes) in a single
//! array, and all names live in one shared buffer: no per-file heap
//! allocation.
//!
//! After a scan, `spill_to_disk` moves both arrays into a memory-mapped
//! temporary file. Windows then keeps them in its file cache instead of the
//! process's private memory: they stay fast to read, Windows can drop them
//! at any time without touching the page file, and the file deletes itself
//! when Disky exits.

/// "No node": used for missing parents, children and siblings.
pub const NONE: u32 = u32::MAX;
/// The root of the scanned volume is always node 0.
pub const ROOT: u32 = 0;

const DIR: u8 = 1;

/// `repr(C)` with explicit padding, so a node array can be written to disk
/// and mapped back as raw bytes.
#[repr(C)]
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
    _pad: [u8; 5],
}

const _: () = assert!(size_of::<Node>() == 48);

impl Node {
    #[inline]
    pub fn is_dir(&self) -> bool {
        self.flags & DIR != 0
    }
}

enum Store {
    /// While building, and as a fallback if the temp file can't be created.
    Owned {
        nodes: Vec<Node>,
        names: String,
    },
    Mapped(crate::mapped::MappedFile),
}

pub struct Tree {
    store: Store,
    pub total_files: u64,
    pub total_dirs: u64,
}

impl Tree {
    /// Creates a tree whose root folder is called `root_name` (for example "C:").
    pub fn new(root_name: &str) -> Self {
        Self::with_capacity(root_name, 1, root_name.len())
    }

    pub fn with_capacity(root_name: &str, nodes: usize, name_bytes: usize) -> Self {
        let mut t = Tree {
            store: Store::Owned {
                nodes: Vec::with_capacity(nodes),
                names: String::with_capacity(name_bytes),
            },
            total_files: 0,
            total_dirs: 0,
        };
        t.add(NONE, root_name, true, 0, 0, 0);
        t
    }

    fn owned(&mut self) -> (&mut Vec<Node>, &mut String) {
        match &mut self.store {
            Store::Owned { nodes, names } => (nodes, names),
            Store::Mapped(_) => panic!("a tree can't be changed after it was moved to disk"),
        }
    }

    /// Adds a node. A parent must always be added before its children.
    pub fn add(
        &mut self,
        parent: u32,
        name: &str,
        dir: bool,
        size: u64,
        logical: u64,
        mtime: u32,
    ) -> u32 {
        let (_, names) = self.owned();
        let start = names.len();
        names.push_str(name);
        self.push(parent, start, dir, size, logical, mtime)
    }

    /// Same as `add`, for a UTF-16 name straight from NTFS.
    pub fn add_utf16(
        &mut self,
        parent: u32,
        name: &[u16],
        dir: bool,
        size: u64,
        logical: u64,
        mtime: u32,
    ) -> u32 {
        let (_, names) = self.owned();
        let start = names.len();
        for c in char::decode_utf16(name.iter().copied()) {
            names.push(c.unwrap_or('\u{FFFD}'));
        }
        self.push(parent, start, dir, size, logical, mtime)
    }

    fn push(
        &mut self,
        parent: u32,
        start: usize,
        dir: bool,
        size: u64,
        logical: u64,
        mtime: u32,
    ) -> u32 {
        let (nodes, names) = self.owned();
        let idx = nodes.len() as u32;
        debug_assert!(
            parent == NONE || parent < idx,
            "parents must be added before children"
        );
        let len = (names.len() - start).min(u16::MAX as usize);
        let next_sibling = if parent != NONE {
            let p = &mut nodes[parent as usize];
            std::mem::replace(&mut p.first_child, idx)
        } else {
            NONE
        };
        nodes.push(Node {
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
            _pad: [0; 5],
        });
        idx
    }

    /// Rolls sizes, file counts and newest times up into every folder.
    /// Children always have a higher index than their parent, so one
    /// backwards pass is enough.
    pub fn finish(&mut self) {
        let (nodes, names) = self.owned();
        for i in (1..nodes.len()).rev() {
            let n = nodes[i];
            if n.parent == NONE {
                continue;
            }
            let p = &mut nodes[n.parent as usize];
            p.size += n.size;
            p.logical += n.logical;
            p.files = p.files.saturating_add(n.files);
            p.mtime = p.mtime.max(n.mtime);
        }
        nodes.shrink_to_fit();
        names.shrink_to_fit();
        let files = nodes[ROOT as usize].files as u64;
        let dirs = nodes
            .iter()
            .filter(|n| n.is_dir())
            .count()
            .saturating_sub(1) as u64;
        self.total_files = files;
        self.total_dirs = dirs;
    }

    /// Moves the node array and names into a memory-mapped temporary file and
    /// frees the private copies. On failure the tree simply stays in memory.
    pub fn spill_to_disk(&mut self) -> std::io::Result<()> {
        self.spill_to_disk_in(None)
    }

    /// Like `spill_to_disk`, putting the file in `dir` (the temp folder if None).
    pub fn spill_to_disk_in(&mut self, dir: Option<&std::path::Path>) -> std::io::Result<()> {
        let Store::Owned { nodes, names } = &self.store else {
            return Ok(());
        };
        // Safety: Node is repr(C), Copy, and every byte (padding included) is initialised.
        let node_bytes = unsafe {
            std::slice::from_raw_parts(nodes.as_ptr().cast::<u8>(), size_of_val(nodes.as_slice()))
        };
        let mapped = crate::mapped::MappedFile::create(&[node_bytes, names.as_bytes()], dir)?;
        self.store = Store::Mapped(mapped);
        Ok(())
    }

    /// True when the tree lives in the memory-mapped file.
    pub fn is_on_disk(&self) -> bool {
        matches!(self.store, Store::Mapped(_))
    }

    #[inline]
    fn nodes(&self) -> &[Node] {
        match &self.store {
            Store::Owned { nodes, .. } => nodes,
            // Safety: part 0 was written from a Node slice; the view is 64 KB aligned.
            Store::Mapped(m) => unsafe {
                let p = m.part(0);
                std::slice::from_raw_parts(p.as_ptr().cast::<Node>(), p.len() / size_of::<Node>())
            },
        }
    }

    #[inline]
    fn names(&self) -> &str {
        match &self.store {
            Store::Owned { names, .. } => names,
            // Safety: part 1 was written from a String.
            Store::Mapped(m) => unsafe { std::str::from_utf8_unchecked(m.part(1)) },
        }
    }

    /// Number of nodes, the root included.
    #[inline]
    pub fn len(&self) -> usize {
        self.nodes().len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    /// Every node, in index order (parents before their children).
    pub fn all(&self) -> &[Node] {
        self.nodes()
    }

    pub fn node(&self, i: u32) -> &Node {
        &self.nodes()[i as usize]
    }

    pub fn name(&self, i: u32) -> &str {
        let n = self.node(i);
        let s = n.name_start as usize;
        self.names().get(s..s + n.name_len as usize).unwrap_or("?")
    }

    pub fn children(&self, i: u32) -> Children<'_> {
        Children {
            nodes: self.nodes(),
            next: self.node(i).first_child,
        }
    }

    /// Children, largest first.
    pub fn sorted_children(&self, i: u32) -> Vec<u32> {
        let nodes = self.nodes();
        let mut v: Vec<u32> = self.children(i).collect();
        v.sort_unstable_by(|a, b| nodes[*b as usize].size.cmp(&nodes[*a as usize].size));
        v
    }

    /// The chain from the root down to `i`, both included.
    pub fn ancestors(&self, mut i: u32) -> Vec<u32> {
        let mut v = vec![i];
        while self.node(i).parent != NONE {
            i = self.node(i).parent;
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

    /// Bytes of the tree data (in private memory, or in the mapped file).
    pub fn memory_bytes(&self) -> usize {
        size_of_val(self.nodes()) + self.names().len()
    }
}

pub struct Children<'a> {
    nodes: &'a [Node],
    next: u32,
}

impl Iterator for Children<'_> {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.next == NONE {
            return None;
        }
        let cur = self.next;
        self.next = self.nodes[cur as usize].next_sibling;
        Some(cur)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (Tree, u32, u32) {
        let mut t = Tree::new("C:");
        let users = t.add(ROOT, "Users", true, 0, 0, 10);
        let a = t.add(users, "a.bin", false, 4096, 4000, 50);
        t.add(users, "b.bin", false, 8192, 8000, 20);
        t.add(ROOT, "pagefile.sys", false, 100, 100, 5);
        t.finish();
        (t, users, a)
    }

    #[test]
    fn aggregates_sizes_and_paths() {
        let (t, users, a) = sample();
        assert_eq!(t.node(ROOT).size, 4096 + 8192 + 100);
        assert_eq!(t.node(users).files, 2);
        assert_eq!(t.node(users).mtime, 50);
        assert_eq!(t.total_files, 3);
        assert_eq!(t.total_dirs, 1);
        assert_eq!(t.path(a), r"C:\Users\a.bin");
        assert_eq!(t.path(ROOT), r"C:\");
        assert_eq!(t.sorted_children(users)[0], a + 1);
    }

    #[cfg(windows)]
    #[test]
    fn same_answers_after_moving_to_disk() {
        let (mut t, users, a) = sample();
        t.spill_to_disk().unwrap();
        assert!(t.is_on_disk());
        assert_eq!(t.len(), 5);
        assert_eq!(t.node(ROOT).size, 4096 + 8192 + 100);
        assert_eq!(t.path(a), r"C:\Users\a.bin");
        assert_eq!(t.name(users), "Users");
        assert_eq!(t.sorted_children(users)[0], a + 1);
    }
}
