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

    pub fn from_disk(raw: u64, page_count: u64) -> Option<PageId> {
        (raw != 0 && raw < page_count).then_some(PageId(raw))
    }

    pub fn raw(self) -> u64 {
        self.0
    }

    pub fn offset(self) -> u64 {
        self.0 * PAGE_SIZE as u64
    }
}

pub trait Pager {
    fn get(&self, id: PageId) -> &Page;
    fn store(&mut self, page: &Page) -> PageId;
    fn get_mut(&mut self, id: PageId) -> &mut Page;
    fn free(&mut self, id: PageId);
}
