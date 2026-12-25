use crate::node::{self, PAGE_SIZE};

pub mod file;
pub mod memory;
pub mod recycle;

pub trait Pager {
    fn get(&self, id: u64) -> &[u8];
    fn store(&mut self, page: &[u8]) -> u64;
    fn get_mut(&mut self, id: u64) -> &mut [u8];
    fn free(&mut self, id: u64);
}

pub(crate) fn assert_valid_id(id: u64) {
    assert!(id != 0, "page 0 is the meta page");
}

pub(crate) fn assert_fits_in_page(page: &[u8]) {
    assert!(page.len() >= PAGE_SIZE && node::get_size(page) <= PAGE_SIZE);
}
