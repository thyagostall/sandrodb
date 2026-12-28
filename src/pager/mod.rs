use crate::error::Result;
use crate::node::{PAGE_SIZE, Page};

pub mod file;
pub mod memory;
pub mod recycle;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PageId(u64);

impl PageId {
    pub fn new(raw: u64) -> PageId {
        assert!(raw != 0, "page 0 is the meta page");

        PageId(raw)
    }

    pub fn from_raw(raw: u64) -> Option<PageId> {
        (raw != 0).then_some(PageId(raw))
    }

    pub fn from_disk(raw: u64, page_count: u64) -> Option<PageId> {
        (raw != 0 && raw < page_count).then_some(PageId(raw))
    }

    pub fn raw(self) -> u64 {
        self.0
    }

    pub fn offset(self) -> u64 {
        byte_size(self.0)
    }
}

pub fn byte_size(page_count: u64) -> u64 {
    page_count * PAGE_SIZE as u64
}

pub trait PageReader {
    fn get(&self, id: PageId) -> Result<&Page>;
}

pub trait Pager: PageReader {
    fn store(&mut self, page: &Page) -> Result<PageId>;
    fn get_mut(&mut self, id: PageId) -> Result<&mut Page>;
    fn free(&mut self, id: PageId) -> Result<()>;

    fn replace(&mut self, old_id: PageId, page: &Page) -> Result<PageId> {
        self.free(old_id)?;
        self.store(page)
    }
}
