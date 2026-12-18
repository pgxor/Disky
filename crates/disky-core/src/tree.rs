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
//!
//! The tree can follow the disk after a scan (see `usn.rs`): `live_upsert`
//! and `live_remove` edit it in place. The mapped file is copy-on-write, so
//! an edit makes only the touched 4 KB pages private, and it has spare room
//! for new files and names. Removed items keep their slot with no parent.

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
        /// MFT record number to node, from an NTFS scan.
        records: Vec<u32>,
    },
    /// Part 0 nodes, part 1 names, part 2 records, each with spare room.
    Mapped(crate::mapped::MappedFile),
}

/// No room left for live changes: the tree needs a rescan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Full;

pub struct Tree {
    store: Store,
    pub total_files: u64,
    pub total_dirs: u64,
    /// Nodes, name bytes and records in use in the mapped file.
    mapped_len: (usize, usize, usize),
    /// Records past the end of the record table (files created after the scan).
    extra_records: std::collections::HashMap<u64, u32>,
    /// False once a live move put a node under a parent with a higher index.
    ordered: bool,
    /// Counts changes after the scan, so callers can tell a cached result
    /// (such as a map layout) is out of date.
    edits: u64,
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
                records: Vec::new(),
            },
            total_files: 0,
            total_dirs: 0,
            mapped_len: (0, 0, 0),
            extra_records: std::collections::HashMap::new(),
            ordered: true,
            edits: 0,
        };
        t.add(NONE, root_name, true, 0, 0, 0);
        t
    }

    fn owned(&mut self) -> (&mut Vec<Node>, &mut String) {
        match &mut self.store {
            Store::Owned { nodes, names, .. } => (nodes, names),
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
        let Store::Owned {
            nodes,
            names,
            records,
        } = &self.store
        else {
            return Ok(());
        };
        // Safety: Node is repr(C), Copy, and every byte (padding included) is initialised.
        let node_bytes = unsafe {
            std::slice::from_raw_parts(nodes.as_ptr().cast::<u8>(), size_of_val(nodes.as_slice()))
        };
        // Safety: u32 has no padding.
        let record_bytes = unsafe {
            std::slice::from_raw_parts(
                records.as_ptr().cast::<u8>(),
                size_of_val(records.as_slice()),
            )
        };
        // Room for live changes: new files and their names. Costs disk
        // space in the temp file, but no memory until it's used.
        let spare_nodes = (nodes.len() / 16).max(1 << 16) * size_of::<Node>();
        let spare_names = (names.len() / 16).max(1 << 20);
        let mapped = crate::mapped::MappedFile::create(
            &[
                (node_bytes, spare_nodes, 0),
                (names.as_bytes(), spare_names, 0),
                (record_bytes, 0, 0xFF),
            ],
            dir,
        )?;
        self.mapped_len = (nodes.len(), names.len(), records.len());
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
                std::slice::from_raw_parts(p.as_ptr().cast::<Node>(), self.mapped_len.0)
            },
        }
    }

    fn nodes_mut(&mut self) -> &mut [Node] {
        match &mut self.store {
            Store::Owned { nodes, .. } => nodes,
            // Safety: as in `nodes`; writes go to private copy-on-write pages.
            Store::Mapped(m) => unsafe {
                let p = m.part_mut(0);
                std::slice::from_raw_parts_mut(p.as_mut_ptr().cast::<Node>(), self.mapped_len.0)
            },
        }
    }

    #[inline]
    fn names(&self) -> &str {
        match &self.store {
            Store::Owned { names, .. } => names,
            // Safety: part 1 was written from a String, and only whole
            // UTF-8 strings are appended to it.
            Store::Mapped(m) => unsafe {
                std::str::from_utf8_unchecked(&m.part(1)[..self.mapped_len.1])
            },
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

    /// The node at a full path like `C:\Users\alex` (any case; the drive
    /// part is ignored, `C:\` is the root), if it's in the tree.
    pub fn find(&self, path: &str) -> Option<u32> {
        let rest = match path.find(':') {
            Some(i) => &path[i + 1..],
            None => path,
        };
        let mut at = ROOT;
        for part in rest
            .split(['\\', '/'])
            .filter(|p| !p.is_empty() && *p != ".")
        {
            at = self.children(at).find(|&c| {
                let n = self.name(c);
                n.eq_ignore_ascii_case(part)
                    || (!n.is_ascii() && n.to_lowercase() == part.to_lowercase())
            })?;
        }
        self.is_alive(at).then_some(at)
    }

    /// Bytes of the tree data (in private memory, or in the mapped file).
    pub fn memory_bytes(&self) -> usize {
        size_of_val(self.nodes()) + self.names().len()
    }

    // ── Live changes ────────────────────────────────────────────────────

    /// Gives an NTFS scan's MFT record numbers: `records[r]` is the node of
    /// record `r`, or NONE.
    pub fn set_records(&mut self, recs: Vec<u32>) {
        if let Store::Owned { records, .. } = &mut self.store {
            *records = recs;
        }
    }

    /// Whether this tree knows its MFT records, so it can follow the journal.
    pub fn has_records(&self) -> bool {
        match &self.store {
            Store::Owned { records, .. } => !records.is_empty(),
            Store::Mapped(_) => self.mapped_len.2 > 0,
        }
    }

    /// False once a live change broke "parents come before children"; then
    /// `below` walks folders instead of the array.
    pub fn is_ordered(&self) -> bool {
        self.ordered
    }

    /// Calls `f` for every node below `view` (not `view` itself), each
    /// parent before its children. Removed nodes are left out when the tree
    /// isn't ordered; when it is, callers skip nodes whose parent they
    /// haven't seen.
    pub fn below(&self, view: u32, mut f: impl FnMut(u32, &Node)) {
        let nodes = self.nodes();
        if self.ordered {
            for (i, n) in nodes.iter().enumerate().skip(view as usize + 1) {
                f(i as u32, n);
            }
            return;
        }
        let mut stack: Vec<u32> = self.children(view).collect();
        while let Some(i) = stack.pop() {
            let n = &nodes[i as usize];
            f(i, n);
            if n.is_dir() {
                stack.extend(self.children(i));
            }
        }
    }

    /// Whether node `i` was removed by a live change.
    pub fn is_gone(&self, i: u32) -> bool {
        i != ROOT && self.node(i).parent == NONE
    }

    /// Whether node `i` is still in the tree: neither it nor a folder above
    /// it was removed.
    pub fn is_alive(&self, mut i: u32) -> bool {
        if i as usize >= self.len() {
            return false;
        }
        while i != ROOT {
            i = self.node(i).parent;
            if i == NONE {
                return false;
            }
        }
        true
    }

    fn record_slot(&self, rec: u64) -> u32 {
        let table: &[u32] = match &self.store {
            Store::Owned { records, .. } => records,
            // Safety: part 2 was written from a u32 slice, 8-byte aligned.
            Store::Mapped(m) => unsafe {
                std::slice::from_raw_parts(m.part(2).as_ptr().cast::<u32>(), self.mapped_len.2)
            },
        };
        match table.get(rec as usize) {
            Some(&n) => n,
            None => self.extra_records.get(&rec).copied().unwrap_or(NONE),
        }
    }

    /// The live node of MFT record `rec`.
    pub fn record_node(&self, rec: u64) -> Option<u32> {
        let n = self.record_slot(rec);
        (n != NONE && self.is_alive(n)).then_some(n)
    }

    fn set_record(&mut self, rec: u64, node: u32) {
        let len = self.mapped_len.2;
        let table: &mut [u32] = match &mut self.store {
            Store::Owned { records, .. } => records,
            // Safety: as in `record_slot`.
            Store::Mapped(m) => unsafe {
                std::slice::from_raw_parts_mut(m.part_mut(2).as_mut_ptr().cast::<u32>(), len)
            },
        };
        if let Some(slot) = table.get_mut(rec as usize) {
            *slot = node;
        } else if node == NONE {
            self.extra_records.remove(&rec);
        } else {
            self.extra_records.insert(rec, node);
        }
    }

    /// Stores a name; returns (start, length).
    fn store_name(&mut self, name: &str) -> Result<(u32, u16), Full> {
        let name = &name[..name.floor_char_boundary(u16::MAX as usize)];
        match &mut self.store {
            Store::Owned { names, .. } => {
                let start = names.len();
                names.push_str(name);
                Ok((start as u32, name.len() as u16))
            }
            Store::Mapped(m) => {
                let start = self.mapped_len.1;
                let room = m.part(1).len();
                if start + name.len() > room {
                    return Err(Full);
                }
                m.part_mut(1)[start..start + name.len()].copy_from_slice(name.as_bytes());
                self.mapped_len.1 += name.len();
                Ok((start as u32, name.len() as u16))
            }
        }
    }

    fn new_slot(&mut self, node: Node) -> Result<u32, Full> {
        match &mut self.store {
            Store::Owned { nodes, .. } => {
                nodes.push(node);
                Ok(nodes.len() as u32 - 1)
            }
            Store::Mapped(m) => {
                let i = self.mapped_len.0;
                if (i + 1) * size_of::<Node>() > m.part(0).len() {
                    return Err(Full);
                }
                self.mapped_len.0 += 1;
                self.nodes_mut()[i] = node;
                Ok(i as u32)
            }
        }
    }

    /// Sets file `i`'s size on disk (after compressing it, say), and the
    /// totals of the folders above it.
    /// Changes since the scan (live updates, removals, new sizes).
    pub fn edits(&self) -> u64 {
        self.edits
    }

    pub fn set_disk_size(&mut self, i: u32, size: u64) {
        self.edits += 1;
        if !self.is_alive(i) || self.node(i).is_dir() {
            return;
        }
        let old = self.node(i).size;
        if old == size {
            return;
        }
        self.nodes_mut()[i as usize].size = size;
        let parent = self.node(i).parent;
        self.adjust(parent, size as i64 - old as i64, 0, 0, 0);
    }

    /// Adds deltas to `from` and every folder above it.
    fn adjust(&mut self, from: u32, size: i64, logical: i64, files: i64, mtime: u32) {
        let nodes = self.nodes_mut();
        let mut p = from;
        while p != NONE {
            let n = &mut nodes[p as usize];
            n.size = n.size.saturating_add_signed(size);
            n.logical = n.logical.saturating_add_signed(logical);
            n.files = (n.files as i64 + files).clamp(0, u32::MAX as i64) as u32;
            n.mtime = n.mtime.max(mtime);
            p = n.parent;
        }
    }

    fn unlink(&mut self, i: u32) {
        let nodes = self.nodes_mut();
        let p = nodes[i as usize].parent;
        if p == NONE {
            return;
        }
        let next = nodes[i as usize].next_sibling;
        if nodes[p as usize].first_child == i {
            nodes[p as usize].first_child = next;
        } else {
            let mut c = nodes[p as usize].first_child;
            while c != NONE {
                if nodes[c as usize].next_sibling == i {
                    nodes[c as usize].next_sibling = next;
                    break;
                }
                c = nodes[c as usize].next_sibling;
            }
        }
        nodes[i as usize].next_sibling = NONE;
    }

    fn link(&mut self, i: u32, parent: u32) {
        let nodes = self.nodes_mut();
        nodes[i as usize].parent = parent;
        nodes[i as usize].next_sibling =
            std::mem::replace(&mut nodes[parent as usize].first_child, i);
        if parent > i {
            self.ordered = false;
        }
    }

    /// Takes MFT record `rec` out of the tree. Returns whether it was in it.
    pub fn live_remove(&mut self, rec: u64) -> bool {
        self.edits += 1;
        let Some(i) = self.record_node(rec) else {
            return false;
        };
        if !self.remove_node(i) {
            return false;
        }
        self.set_record(rec, NONE);
        true
    }

    /// Takes node `i` and everything inside it out of the tree, after
    /// Disky deleted it, from any scan. Sizes and counts above it go down.
    /// Returns whether it was in the tree.
    pub fn remove_node(&mut self, i: u32) -> bool {
        self.edits += 1;
        if i == ROOT || !self.is_alive(i) {
            return false;
        }
        let n = *self.node(i);
        let mut dirs = 0u64;
        if n.is_dir() {
            let mut stack = vec![i];
            while let Some(d) = stack.pop() {
                dirs += 1;
                stack.extend(self.children(d).filter(|&c| self.node(c).is_dir()));
            }
        }
        self.adjust(
            n.parent,
            -(n.size as i64),
            -(n.logical as i64),
            -(n.files as i64),
            0,
        );
        self.unlink(i);
        self.nodes_mut()[i as usize].parent = NONE;
        self.total_files = self.total_files.saturating_sub(n.files as u64);
        self.total_dirs = self.total_dirs.saturating_sub(dirs);
        true
    }

    /// Adds MFT record `rec`, or updates it: its folder, name, and for a
    /// file its sizes and time. Returns whether anything changed; records
    /// whose folder isn't in the tree are ignored.
    #[allow(clippy::too_many_arguments)]
    pub fn live_upsert(
        &mut self,
        rec: u64,
        parent_rec: u64,
        name: &str,
        dir: bool,
        size: u64,
        logical: u64,
        mtime: u32,
    ) -> Result<bool, Full> {
        self.edits += 1;
        let Some(parent) = self.record_node(parent_rec) else {
            return Ok(false);
        };
        if !self.node(parent).is_dir() {
            return Ok(false);
        }
        let (size, logical) = if dir { (0, 0) } else { (size, logical) };
        let Some(i) = self.record_node(rec) else {
            // A new file or folder.
            let (start, len) = self.store_name(name)?;
            let i = self.new_slot(Node {
                size,
                logical,
                parent: NONE,
                first_child: NONE,
                next_sibling: NONE,
                name_start: start,
                files: if dir { 0 } else { 1 },
                mtime,
                name_len: len,
                flags: if dir { DIR } else { 0 },
                _pad: [0; 5],
            })?;
            self.link(i, parent);
            self.adjust(
                parent,
                size as i64,
                logical as i64,
                if dir { 0 } else { 1 },
                mtime,
            );
            self.set_record(rec, i);
            if dir {
                self.total_dirs += 1;
            } else {
                self.total_files += 1;
            }
            return Ok(true);
        };
        if i == ROOT {
            return Ok(false);
        }
        let mut changed = false;
        let n = *self.node(i);
        if n.parent != parent && !self.ancestors(parent).contains(&i) {
            // Moved to another folder.
            self.adjust(
                n.parent,
                -(n.size as i64),
                -(n.logical as i64),
                -(n.files as i64),
                0,
            );
            self.unlink(i);
            self.link(i, parent);
            self.adjust(
                parent,
                n.size as i64,
                n.logical as i64,
                n.files as i64,
                n.mtime,
            );
            changed = true;
        }
        if self.name(i) != name {
            let (start, len) = self.store_name(name)?;
            let node = &mut self.nodes_mut()[i as usize];
            node.name_start = start;
            node.name_len = len;
            changed = true;
        }
        if !dir && !n.is_dir() && (n.size != size || n.logical != logical || n.mtime != mtime) {
            self.adjust(
                i,
                size as i64 - n.size as i64,
                logical as i64 - n.logical as i64,
                0,
                mtime,
            );
            let node = &mut self.nodes_mut()[i as usize];
            node.size = size;
            node.logical = logical;
            node.mtime = mtime;
            changed = true;
        }
        Ok(changed)
    }
}

// ── Saving and loading (see cache.rs) ─────────────────────────────────

/// A tree's contents, for writing to a file.
pub(crate) struct Raw<'a> {
    pub nodes: &'a [Node],
    pub names: &'a str,
    pub records: &'a [u32],
    pub extra: &'a std::collections::HashMap<u64, u32>,
    pub ordered: bool,
}

impl Tree {
    pub(crate) fn raw(&self) -> Raw<'_> {
        let records: &[u32] = match &self.store {
            Store::Owned { records, .. } => records,
            // Safety: as in `record_slot`.
            Store::Mapped(m) => unsafe {
                std::slice::from_raw_parts(m.part(2).as_ptr().cast::<u32>(), self.mapped_len.2)
            },
        };
        Raw {
            nodes: self.nodes(),
            names: self.names(),
            records,
            extra: &self.extra_records,
            ordered: self.ordered,
        }
    }

    /// A tree over a mapped file (parts 0 nodes, 1 names, 2 records), whose
    /// used lengths are `lens`. Nothing is trusted: the names must be UTF-8,
    /// and `check` must pass, or this fails.
    pub(crate) fn from_mapped(
        m: crate::mapped::MappedFile,
        lens: (usize, usize, usize),
        extra: std::collections::HashMap<u64, u32>,
        totals: (u64, u64),
        ordered: bool,
    ) -> Option<Tree> {
        if lens.0 == 0
            || lens.0 * size_of::<Node>() > m.part(0).len()
            || lens.1 > m.part(1).len()
            || lens.2 * 4 > m.part(2).len()
            || std::str::from_utf8(&m.part(1)[..lens.1]).is_err()
        {
            return None;
        }
        let mut t = Tree {
            store: Store::Mapped(m),
            total_files: totals.0,
            total_dirs: totals.1,
            mapped_len: lens,
            extra_records: extra,
            ordered,
            edits: 0,
        };
        t.check().then_some(t)
    }

    /// Whether every link in the tree is sound, so nothing that walks it can
    /// index out of bounds or loop forever: links point inside the tree,
    /// every child list is a plain chain whose members name that parent,
    /// and following parents always ends. Clears `ordered` if it's untrue.
    fn check(&mut self) -> bool {
        let nodes = self.nodes();
        let len = nodes.len();
        let ok = |i: u32| i == NONE || (i as usize) < len;
        if len == 0 || nodes[0].parent != NONE || !nodes[0].is_dir() {
            return false;
        }
        let mut ordered = self.ordered;
        for (i, n) in nodes.iter().enumerate() {
            if !ok(n.parent) || !ok(n.first_child) || !ok(n.next_sibling) {
                return false;
            }
            if n.parent != NONE && n.parent as usize >= i {
                ordered = false;
            }
        }
        // Each node is in at most one child list, under its own parent.
        let mut listed = vec![false; len];
        for (p, n) in nodes.iter().enumerate() {
            let mut c = n.first_child;
            while c != NONE {
                let ci = c as usize;
                if listed[ci] || nodes[ci].parent != p as u32 {
                    return false;
                }
                listed[ci] = true;
                c = nodes[ci].next_sibling;
            }
        }
        // No parent loops: 0 unknown, 1 being followed, 2 known to end.
        let mut state = vec![0u8; len];
        let mut chain = Vec::new();
        for start in 0..len {
            let mut i = start;
            while state[i] == 0 {
                state[i] = 1;
                chain.push(i);
                match nodes[i].parent {
                    NONE => break,
                    p => i = p as usize,
                }
            }
            if state[i] == 1 && nodes[i].parent != NONE {
                return false;
            }
            for &c in &chain {
                state[c] = 2;
            }
            chain.clear();
        }
        let records = self.raw().records;
        if !records.iter().all(|&r| ok(r)) || !self.extra_records.values().all(|&r| ok(r)) {
            return false;
        }
        self.ordered = ordered;
        true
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
        assert_eq!(t.find(r"c:\USERS\A.BIN"), Some(a));
        assert_eq!(t.find(r"C:\Users\"), Some(users));
        assert_eq!(t.find(r"C:\"), Some(ROOT));
        assert_eq!(t.find(r"C:\Nope"), None);
    }

    fn live_changes(spill: bool) {
        // Records: 5 root, 10 Users, 11 a.bin, 12 b.bin, 13 pagefile.sys.
        let (mut t, users, a) = sample();
        let mut recs = vec![NONE; 14];
        recs[5] = ROOT;
        recs[10] = users;
        recs[11] = a;
        recs[12] = a + 1;
        recs[13] = a + 2;
        t.set_records(recs);
        if spill {
            t.spill_to_disk().unwrap();
        }
        let total = t.node(ROOT).size;
        // A new folder with a file, past the end of the record table.
        assert_eq!(t.live_upsert(20, 5, "New", true, 0, 0, 60), Ok(true));
        assert_eq!(
            t.live_upsert(21, 20, "c.bin", false, 1000, 900, 70),
            Ok(true)
        );
        let new = t.record_node(20).unwrap();
        assert_eq!(t.path(t.record_node(21).unwrap()), r"C:\New\c.bin");
        assert_eq!(t.node(ROOT).size, total + 1000);
        assert_eq!(t.node(new).files, 1);
        // Grow a file, then move Users into the new folder and rename it.
        assert_eq!(
            t.live_upsert(11, 10, "a.bin", false, 5096, 5000, 80),
            Ok(true)
        );
        assert_eq!(t.node(users).size, 5096 + 8192);
        assert_eq!(t.live_upsert(10, 20, "People", true, 0, 0, 0), Ok(true));
        assert_eq!(t.path(a), r"C:\New\People\a.bin");
        assert_eq!(t.node(new).size, 1000 + 5096 + 8192);
        assert!(!t.is_ordered());
        let mut seen = Vec::new();
        t.below(ROOT, |i, _| seen.push(i));
        assert!(seen.iter().position(|&i| i == new) < seen.iter().position(|&i| i == users));
        // Same again changes nothing; delete a file.
        assert_eq!(t.live_upsert(10, 20, "People", true, 0, 0, 0), Ok(false));
        assert!(t.live_remove(12));
        assert!(!t.live_remove(12));
        assert!(t.is_gone(a + 1));
        assert_eq!(t.node(ROOT).size, total + 1000 + 1000 - 8192);
        assert_eq!(t.node(ROOT).files, 3);
        assert_eq!(t.children(users).count(), 1);
        // Records outside the tree are ignored.
        assert_eq!(t.live_upsert(30, 99, "x", false, 1, 1, 1), Ok(false));
    }

    #[test]
    fn live_changes_in_memory() {
        live_changes(false);
    }

    #[cfg(windows)]
    #[test]
    fn live_changes_on_disk() {
        live_changes(true);
    }

    fn removes_a_folder(spill: bool) {
        let mut t = Tree::new("C:");
        let users = t.add(ROOT, "Users", true, 0, 0, 10);
        let sub = t.add(users, "Sub", true, 0, 0, 10);
        t.add(sub, "deep.bin", false, 300, 300, 10);
        t.add(users, "a.bin", false, 4096, 4000, 50);
        t.add(ROOT, "keep.bin", false, 100, 100, 5);
        t.finish();
        if spill {
            t.spill_to_disk().unwrap();
        }
        assert_eq!(t.total_dirs, 2);
        // Removing a file adjusts every folder above it.
        let deep = t.children(sub).next().unwrap();
        assert!(t.remove_node(deep));
        assert_eq!(t.node(sub).size, 0);
        assert_eq!(t.node(users).files, 1);
        assert!(!t.remove_node(deep));
        // Removing a folder takes everything inside with it.
        assert!(t.remove_node(users));
        assert_eq!(t.node(ROOT).size, 100);
        assert_eq!(t.node(ROOT).files, 1);
        assert_eq!((t.total_files, t.total_dirs), (1, 0));
        assert!(!t.is_alive(sub) && !t.is_alive(users) && t.is_alive(ROOT));
        assert!(!t.remove_node(sub));
        assert!(!t.remove_node(ROOT));
        assert_eq!(t.children(ROOT).count(), 1);
    }

    #[test]
    fn removes_a_folder_in_memory() {
        removes_a_folder(false);
    }

    #[cfg(windows)]
    #[test]
    fn removes_a_folder_on_disk() {
        removes_a_folder(true);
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
