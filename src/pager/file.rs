use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

use memmap2::{Mmap, MmapOptions};

use super::{Pager, assert_fits_in_page, assert_valid_id};
use crate::node::PAGE_SIZE;

pub const FIRST_CHUNK_SIZE: u64 = 64 << 20;

const _: () =
    assert!(FIRST_CHUNK_SIZE.is_multiple_of(PAGE_SIZE as u64), "a page must never be split across two chunks");

pub struct FilePager {
    file: File,

    chunks: Vec<Mmap>,
    chunks_byte_size: u64,

    pub flushed: u64,
    appended: u64,

    pending: Vec<PendingPage>,
}

struct PendingPage {
    id: u64,
    page: Vec<u8>,
}

impl FilePager {
    pub fn open(file: File, flushed: u64) -> io::Result<FilePager> {
        let mut pager =
            FilePager { file, chunks: Vec::new(), chunks_byte_size: 0, flushed, appended: 0, pending: Vec::new() };

        pager.extend_mapping(flushed * PAGE_SIZE as u64)?;
        Ok(pager)
    }

    pub fn file(&self) -> &File {
        &self.file
    }

    pub fn write(&mut self) -> io::Result<()> {
        self.extend_mapping((self.flushed + self.appended) * PAGE_SIZE as u64)?;

        for pending in &self.pending {
            self.file.write_all_at(&pending.page, pending.id * PAGE_SIZE as u64)?;
        }

        self.flushed += self.appended;
        self.free_pending_pages();
        Ok(())
    }

    pub fn discard(&mut self, flushed: u64) {
        self.free_pending_pages();
        self.flushed = flushed;
    }

    fn extend_mapping(&mut self, size: u64) -> io::Result<()> {
        if size <= self.chunks_byte_size {
            return Ok(());
        }

        let mut alloc = self.chunks_byte_size.max(FIRST_CHUNK_SIZE);

        while self.chunks_byte_size + alloc < size {
            alloc *= 2;
        }

        // SAFETY: the file is only written through this pager, and only by write, which
        // takes &mut self, so no page borrowed from the mapping can change underneath.
        let chunk = unsafe { MmapOptions::new().offset(self.chunks_byte_size).len(alloc as usize).map(&self.file)? };

        self.chunks.push(chunk);
        self.chunks_byte_size += alloc;
        Ok(())
    }

    fn find_pending(&self, id: u64) -> Option<usize> {
        self.pending.iter().position(|pending| pending.id == id)
    }

    fn free_pending_pages(&mut self) {
        self.pending.clear();
        self.appended = 0;
    }
}

impl Pager for FilePager {
    fn get(&self, id: u64) -> &[u8] {
        assert_valid_id(id);

        if let Some(index) = self.find_pending(id) {
            return &self.pending[index].page;
        }

        assert!(id < self.flushed);
        let mut start = 0;

        for chunk in &self.chunks {
            let end = start + chunk.len() as u64 / PAGE_SIZE as u64;

            if id < end {
                let offset = ((id - start) * PAGE_SIZE as u64) as usize;

                return &chunk[offset..offset + PAGE_SIZE];
            }

            start = end;
        }

        panic!("page is not mapped");
    }

    fn store(&mut self, page: &[u8]) -> u64 {
        assert_fits_in_page(page);

        let id = self.flushed + self.appended;
        self.appended += 1;

        self.pending.push(PendingPage { id, page: page[..PAGE_SIZE].to_vec() });
        id
    }

    fn get_mut(&mut self, id: u64) -> &mut [u8] {
        assert_valid_id(id);

        let index = match self.find_pending(id) {
            Some(index) => index,
            None => {
                let page = self.get(id).to_vec();

                self.pending.push(PendingPage { id, page });
                self.pending.len() - 1
            }
        };

        &mut self.pending[index].page
    }

    fn free(&mut self, _id: u64) {}
}

#[cfg(test)]
mod tests {
    use std::fs::{File, OpenOptions};
    use std::os::unix::fs::FileExt;

    use super::*;
    use crate::test_helpers::{make_page, open_temp_file, temp_path};

    #[test]
    fn get_should_read_pages_already_in_file() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        write_page_marker(&file, 2, 0xBB);
        write_page_marker(&file, 3, 0xCC);

        let pager = FilePager::open(file.try_clone().unwrap(), 4).unwrap();

        assert_eq!(pager.get(1)[PAGE_SIZE - 1], 0xAA);
        assert_eq!(pager.get(2)[PAGE_SIZE - 1], 0xBB);
        assert_eq!(pager.get(3)[PAGE_SIZE - 1], 0xCC);
    }

    #[test]
    fn get_should_read_new_pages_before_write() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();

        let id = pager.store(&make_page(0xAA));

        assert_eq!(pager.get(id)[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn get_should_read_set_page_before_write() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        pager.get_mut(1)[PAGE_SIZE - 1] = 0xBB;

        assert_eq!(pager.get(1)[PAGE_SIZE - 1], 0xBB);
    }

    #[test]
    fn get_should_read_written_pages_through_mapping() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        let id = pager.store(&make_page(0xAA));

        pager.write().unwrap();

        assert_eq!(pager.get(id)[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn get_should_read_written_pages_after_reopen() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        let id = pager.store(&make_page(0xAA));
        pager.write().unwrap();
        drop(pager);

        let pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        assert_eq!(pager.get(id)[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn get_should_read_pages_past_first_chunk() {
        let last = FIRST_CHUNK_SIZE / PAGE_SIZE as u64 + 1;
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        write_page_marker(&file, last, 0xBB);

        let pager = FilePager::open(file.try_clone().unwrap(), last + 1).unwrap();

        assert_eq!(pager.get(1)[PAGE_SIZE - 1], 0xAA);
        assert_eq!(pager.get(last)[PAGE_SIZE - 1], 0xBB);
    }

    #[test]
    fn get_mut_should_leave_file_unchanged_until_write() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        pager.get_mut(1)[PAGE_SIZE - 1] = 0xBB;

        assert_eq!(marker_on_disk(&file, 1), 0xAA);
    }

    #[test]
    fn get_mut_should_reuse_pending_copy() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        let first = pager.get_mut(1).as_ptr();
        let second = pager.get_mut(1).as_ptr();

        assert_eq!(first, second);
    }

    #[test]
    fn open_should_fail_on_write_only_file() {
        let path = temp_path();
        let file = OpenOptions::new().write(true).open(&path).unwrap();

        assert!(FilePager::open(file, 1).is_err());
    }

    #[test]
    fn store_should_give_ids_after_flushed() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();
        let page = make_page(0xBB);

        let first = pager.store(&page);
        let second = pager.store(&page);

        assert_eq!(first, 2);
        assert_eq!(second, 3);
    }

    #[test]
    fn store_should_copy_page() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        let mut page = make_page(0xAA);

        let id = pager.store(&page);
        page[PAGE_SIZE - 1] = 0xBB;

        assert_eq!(pager.get(id)[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn write_should_do_nothing_without_pending_pages() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        pager.write().unwrap();

        assert_eq!(pager.flushed, 2);
        assert_eq!(pager.get(1)[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn write_should_fail_on_read_only_file() {
        let file = open_read_only_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        pager.store(&make_page(0xAA));

        assert!(pager.write().is_err());
    }

    #[test]
    fn write_should_keep_pending_pages_on_failure() {
        let file = open_read_only_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        pager.store(&make_page(0xAA));

        let _ = pager.write();

        assert_eq!(pager.flushed, 1);
        assert_eq!(pager.pending.len(), 1);
    }

    #[test]
    fn write_should_append_new_pages_to_file() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        pager.store(&make_page(0xAA));
        pager.store(&make_page(0xBB));

        pager.write().unwrap();

        assert_eq!(marker_on_disk(&file, 1), 0xAA);
        assert_eq!(marker_on_disk(&file, 2), 0xBB);
    }

    #[test]
    fn write_should_advance_flushed_by_new_pages() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        let page = make_page(0xAA);
        pager.store(&page);
        pager.store(&page);

        pager.write().unwrap();

        assert_eq!(pager.flushed, 3);
        assert!(pager.pending.is_empty());
    }

    #[test]
    fn write_should_put_set_page_at_its_offset() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();
        pager.get_mut(1)[PAGE_SIZE - 1] = 0xBB;

        pager.write().unwrap();

        assert_eq!(marker_on_disk(&file, 1), 0xBB);
    }

    #[test]
    fn write_should_not_advance_flushed_for_set_pages() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();
        pager.get_mut(1)[PAGE_SIZE - 1] = 0xBB;

        pager.write().unwrap();

        assert_eq!(pager.flushed, 2);
    }

    #[test]
    fn write_should_add_chunk_past_first_chunk() {
        let count = FIRST_CHUNK_SIZE / PAGE_SIZE as u64;
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        let page = make_page(0xAA);

        for _ in 0..count {
            pager.store(&page);
        }

        let last = pager.store(&make_page(0xBB));

        pager.write().unwrap();

        assert_eq!(pager.chunks.len(), 2);
        assert_eq!(pager.get(1)[PAGE_SIZE - 1], 0xAA);
        assert_eq!(pager.get(last)[PAGE_SIZE - 1], 0xBB);
    }

    fn write_page_marker(file: &File, id: u64, marker: u8) {
        file.write_all_at(&make_page(marker), id * PAGE_SIZE as u64).unwrap();
    }

    fn open_read_only_temp_file() -> File {
        File::open(temp_path()).unwrap()
    }

    fn marker_on_disk(file: &File, id: u64) -> u8 {
        let mut page = vec![0; PAGE_SIZE];

        file.read_exact_at(&mut page, id * PAGE_SIZE as u64).unwrap();
        page[PAGE_SIZE - 1]
    }
}
