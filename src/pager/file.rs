use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::sync::Arc;

use memmap2::{Mmap, MmapOptions};

use super::{PageId, PageReader, Pager, byte_size};
use crate::error::{Error, Result};
use crate::node::{PAGE_SIZE, Page};

pub const FIRST_CHUNK_SIZE: u64 = 64 << 20;

const _: () = assert!(
    FIRST_CHUNK_SIZE.is_multiple_of(PAGE_SIZE as u64),
    "a page must never be split across two chunks"
);

pub struct FilePager {
    file: File,

    chunks: Vec<Arc<Mmap>>,
    chunks_byte_size: u64,

    flushed: u64,
    appended: u64,

    pending: Vec<PendingPage>,
}

pub struct SnapshotPager {
    chunks: Vec<Arc<Mmap>>,
    flushed: u64,
}

struct PendingPage {
    id: PageId,
    page: Box<Page>,
}

impl FilePager {
    pub fn open(file: File, flushed: u64) -> io::Result<FilePager> {
        let mut pager = FilePager {
            file,
            chunks: Vec::new(),
            chunks_byte_size: 0,
            flushed,
            appended: 0,
            pending: Vec::new(),
        };

        pager.extend_mapping(byte_size(flushed))?;
        Ok(pager)
    }

    pub fn flushed(&self) -> u64 {
        self.flushed
    }

    pub fn file(&self) -> &File {
        &self.file
    }

    pub fn capture_snapshot(&self) -> SnapshotPager {
        SnapshotPager {
            chunks: self.chunks.clone(),
            flushed: self.flushed,
        }
    }

    pub fn write(&mut self) -> io::Result<()> {
        self.extend_mapping(byte_size(self.flushed + self.appended))?;

        for pending in &self.pending {
            self.file
                .write_all_at(pending.page.as_slice(), pending.id.offset())?;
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

        // SAFETY: the file is only written through this pager, and write never overwrites a page
        // an open snapshot can read.
        let chunk = unsafe {
            MmapOptions::new()
                .offset(self.chunks_byte_size)
                .len(alloc as usize)
                .map(&self.file)?
        };

        self.chunks.push(Arc::new(chunk));
        self.chunks_byte_size += alloc;
        Ok(())
    }

    fn find_pending(&self, id: PageId) -> Option<usize> {
        self.pending.iter().position(|pending| pending.id == id)
    }

    fn free_pending_pages(&mut self) {
        self.pending.clear();
        self.appended = 0;
    }
}

impl PageReader for FilePager {
    fn get(&self, id: PageId) -> Result<&Page> {
        if let Some(index) = self.find_pending(id) {
            return Ok(&self.pending[index].page);
        }

        read_mapped_page(&self.chunks, self.flushed, id)
    }
}

impl PageReader for SnapshotPager {
    fn get(&self, id: PageId) -> Result<&Page> {
        read_mapped_page(&self.chunks, self.flushed, id)
    }
}

fn read_mapped_page(chunks: &[Arc<Mmap>], flushed: u64, id: PageId) -> Result<&Page> {
    if id.raw() >= flushed {
        return Err(Error::Corrupt);
    }

    let offset = id.offset();
    let mut chunk_start = 0;

    for chunk in chunks {
        let chunk_end = chunk_start + chunk.len() as u64;

        if offset < chunk_end {
            let start = (offset - chunk_start) as usize;

            return Ok(chunk[start..start + PAGE_SIZE].try_into().unwrap());
        }

        chunk_start = chunk_end;
    }

    unreachable!("every flushed page is mapped");
}

impl Pager for FilePager {
    fn store(&mut self, page: &Page) -> Result<PageId> {
        let id = PageId::new(self.flushed + self.appended);
        self.appended += 1;

        self.pending.push(PendingPage {
            id,
            page: Box::new(*page),
        });
        Ok(id)
    }

    fn get_mut(&mut self, id: PageId) -> Result<&mut Page> {
        let index = match self.find_pending(id) {
            Some(index) => index,
            None => {
                let page = Box::new(*self.get(id)?);

                self.pending.push(PendingPage { id, page });
                self.pending.len() - 1
            }
        };

        Ok(&mut self.pending[index].page)
    }

    fn free(&mut self, _id: PageId) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{File, OpenOptions};
    use std::os::unix::fs::FileExt;

    use super::*;
    use crate::test_helpers::{make_page, open_temp_file, temp_path};

    #[test]
    fn get_should_fail_past_flushed_pages() {
        let file = open_temp_file();
        let pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        assert!(matches!(pager.get(PageId::new(2)), Err(Error::Corrupt)));
    }

    #[test]
    fn get_should_read_pages_already_in_file() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        write_page_marker(&file, 2, 0xBB);
        write_page_marker(&file, 3, 0xCC);

        let pager = FilePager::open(file.try_clone().unwrap(), 4).unwrap();

        assert_eq!(pager.get(PageId::new(1)).unwrap()[PAGE_SIZE - 1], 0xAA);
        assert_eq!(pager.get(PageId::new(2)).unwrap()[PAGE_SIZE - 1], 0xBB);
        assert_eq!(pager.get(PageId::new(3)).unwrap()[PAGE_SIZE - 1], 0xCC);
    }

    #[test]
    fn get_should_read_new_pages_before_write() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();

        let id = pager.store(&make_page(0xAA)).unwrap();

        assert_eq!(pager.get(id).unwrap()[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn get_should_read_set_page_before_write() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        pager.get_mut(PageId::new(1)).unwrap()[PAGE_SIZE - 1] = 0xBB;

        assert_eq!(pager.get(PageId::new(1)).unwrap()[PAGE_SIZE - 1], 0xBB);
    }

    #[test]
    fn get_should_read_written_pages_through_mapping() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        let id = pager.store(&make_page(0xAA)).unwrap();

        pager.write().unwrap();

        assert_eq!(pager.get(id).unwrap()[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn get_should_read_written_pages_after_reopen() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        let id = pager.store(&make_page(0xAA)).unwrap();
        pager.write().unwrap();
        drop(pager);

        let pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        assert_eq!(pager.get(id).unwrap()[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn get_should_read_pages_past_first_chunk() {
        let last = FIRST_CHUNK_SIZE / PAGE_SIZE as u64 + 1;
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        write_page_marker(&file, last, 0xBB);

        let pager = FilePager::open(file.try_clone().unwrap(), last + 1).unwrap();

        assert_eq!(pager.get(PageId::new(1)).unwrap()[PAGE_SIZE - 1], 0xAA);
        assert_eq!(pager.get(PageId::new(last)).unwrap()[PAGE_SIZE - 1], 0xBB);
    }

    #[test]
    fn get_mut_should_leave_file_unchanged_until_write() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        pager.get_mut(PageId::new(1)).unwrap()[PAGE_SIZE - 1] = 0xBB;

        assert_eq!(marker_on_disk(&file, 1), 0xAA);
    }

    #[test]
    fn get_mut_should_reuse_pending_copy() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        let first = pager.get_mut(PageId::new(1)).unwrap().as_ptr();
        let second = pager.get_mut(PageId::new(1)).unwrap().as_ptr();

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

        let first = pager.store(&page).unwrap();
        let second = pager.store(&page).unwrap();

        assert_eq!(first, PageId::new(2));
        assert_eq!(second, PageId::new(3));
    }

    #[test]
    fn write_should_do_nothing_without_pending_pages() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();

        pager.write().unwrap();

        assert_eq!(pager.flushed, 2);
        assert_eq!(pager.get(PageId::new(1)).unwrap()[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn write_should_fail_on_read_only_file() {
        let file = open_read_only_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        pager.store(&make_page(0xAA)).unwrap();

        assert!(pager.write().is_err());
    }

    #[test]
    fn write_should_keep_pending_pages_on_failure() {
        let file = open_read_only_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        pager.store(&make_page(0xAA)).unwrap();

        let _ = pager.write();

        assert_eq!(pager.flushed, 1);
        assert_eq!(pager.pending.len(), 1);
    }

    #[test]
    fn write_should_append_new_pages_to_file() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        pager.store(&make_page(0xAA)).unwrap();
        pager.store(&make_page(0xBB)).unwrap();

        pager.write().unwrap();

        assert_eq!(marker_on_disk(&file, 1), 0xAA);
        assert_eq!(marker_on_disk(&file, 2), 0xBB);
    }

    #[test]
    fn write_should_advance_flushed_by_new_pages() {
        let file = open_temp_file();
        let mut pager = FilePager::open(file.try_clone().unwrap(), 1).unwrap();
        let page = make_page(0xAA);
        pager.store(&page).unwrap();
        pager.store(&page).unwrap();

        pager.write().unwrap();

        assert_eq!(pager.flushed, 3);
        assert!(pager.pending.is_empty());
    }

    #[test]
    fn write_should_put_set_page_at_its_offset() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();
        pager.get_mut(PageId::new(1)).unwrap()[PAGE_SIZE - 1] = 0xBB;

        pager.write().unwrap();

        assert_eq!(marker_on_disk(&file, 1), 0xBB);
    }

    #[test]
    fn write_should_not_advance_flushed_for_set_pages() {
        let file = open_temp_file();

        write_page_marker(&file, 1, 0xAA);
        let mut pager = FilePager::open(file.try_clone().unwrap(), 2).unwrap();
        pager.get_mut(PageId::new(1)).unwrap()[PAGE_SIZE - 1] = 0xBB;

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
            pager.store(&page).unwrap();
        }

        let last = pager.store(&make_page(0xBB)).unwrap().raw();

        pager.write().unwrap();

        assert_eq!(pager.chunks.len(), 2);
        assert_eq!(pager.get(PageId::new(1)).unwrap()[PAGE_SIZE - 1], 0xAA);
        assert_eq!(pager.get(PageId::new(last)).unwrap()[PAGE_SIZE - 1], 0xBB);
    }

    fn write_page_marker(file: &File, id: u64, marker: u8) {
        file.write_all_at(&make_page(marker), id * PAGE_SIZE as u64)
            .unwrap();
    }

    fn open_read_only_temp_file() -> File {
        File::open(temp_path()).unwrap()
    }

    fn marker_on_disk(file: &File, id: u64) -> u8 {
        let mut page = [0; PAGE_SIZE];

        file.read_exact_at(&mut page, id * PAGE_SIZE as u64)
            .unwrap();
        page[PAGE_SIZE - 1]
    }
}
