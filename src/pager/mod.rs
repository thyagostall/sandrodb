use crate::node::Page;

pub mod file;
pub mod memory;
pub mod recycle;

pub trait Pager {
    fn get(&self, id: u64) -> &Page;
    fn store(&mut self, page: &Page) -> u64;
    fn get_mut(&mut self, id: u64) -> &mut Page;
    fn free(&mut self, id: u64);
}

pub(crate) fn assert_valid_id(id: u64) {
    assert!(id != 0, "page 0 is the meta page");
}
