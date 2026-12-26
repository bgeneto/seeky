//! The counts of the names and folders of single files, from what a search by
//! names read (SPEC-0006-R75).

use super::{ExtName, Found, NameForms, NameTable, components, count, name_words};
use seeky_core::{FileId, IndexError, NameCounts, NameEvidence};
use std::sync::Arc;

/// What a search by names keeps. It holds the table of its search, so a later
/// commit changes nothing of what it says. It is memory only: it holds no read
/// of the store (SPEC-0002-R31).
pub(super) struct Evidence {
    pub(super) table: Arc<NameTable>,
    pub(super) forms: NameForms,
    /// One for each interned extension of the table.
    pub(super) exts: Vec<ExtName>,
    /// The concepts that match by their start too.
    pub(super) by_start: u64,
    /// For each concept, the files whose name or folders have it.
    pub(super) with: Vec<u64>,
}

impl Evidence {
    /// Count the words and folders of the entry `at` into its rows, and give
    /// the words of its name. `buffer` is reused.
    fn count_entry(
        &self,
        at: usize,
        in_names: &mut [u32],
        in_folders: &mut [u32],
        buffer: &mut String,
    ) -> u32 {
        let entry = &self.table.entries[at];
        let ext = &self.exts[usize::from(entry.ext_id)];
        let stem = self.table.stem(at);
        // The paths first: they use the buffer for their own text.
        let mut path = Found::default();
        self.table
            .scan_paths(&self.forms, entry, ext, stem, buffer, &mut path);
        count(in_names, path.held(self.by_start) | ext.whole);

        // A form in a row can run from a word into the next ones, and into the
        // extension.
        buffer.clear();
        buffer.extend([stem, " ", &ext.marked]);
        let mut words = 0;
        for word in name_words(stem) {
            words += 1;
            // Each word is a slice of the stem.
            let start = word.as_ptr() as usize - stem.as_ptr() as usize;
            let mut found = Found::default();
            self.forms
                .inside
                .scan(&buffer[start..], word.len(), &mut found);
            count(in_names, found.held(self.by_start));
        }

        for folder in components(self.table.dirs.name(entry.dir_id as usize)) {
            let mut found = Found::default();
            self.forms.inside.scan(folder, usize::MAX, &mut found);
            count(in_folders, found.held(self.by_start));
        }
        words
    }
}

impl NameEvidence for Evidence {
    fn counts(&self, files: &[FileId]) -> Result<NameCounts, IndexError> {
        let concepts = self.with.len();
        let mut counts = NameCounts {
            files: self.table.entries.len() as u64,
            average_words: self.table.average_words,
            files_with_text: self.table.with_text,
            with: self.with.clone(),
            words: vec![0; files.len()],
            in_names: vec![0; files.len() * concepts],
            in_folders: vec![0; files.len() * concepts],
        };
        let mut buffer = String::new();
        for (asked, file) in files.iter().enumerate() {
            // The entries are in the order of the file IDs.
            let Ok(at) = self
                .table
                .entries
                .binary_search_by_key(&file.0, |entry| entry.file_id)
            else {
                continue;
            };
            let row = asked * concepts..(asked + 1) * concepts;
            counts.words[asked] = self.count_entry(
                at,
                &mut counts.in_names[row.clone()],
                &mut counts.in_folders[row],
                &mut buffer,
            );
        }
        Ok(counts)
    }
}
