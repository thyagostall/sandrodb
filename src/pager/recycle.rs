use super::{Pager, assert_fits_in_page};
use crate::free_list::FreeList;
use crate::node::PAGE_SIZE;

pub struct RecyclePager<'a, P: Pager> {
    inner: &'a mut P,
    free: &'a mut FreeList,
}

impl<'a, P: Pager> RecyclePager<'a, P> {
    pub fn new(inner: &'a mut P, free: &'a mut FreeList) -> RecyclePager<'a, P> {
        RecyclePager { inner, free }
    }
}

impl<P: Pager> Pager for RecyclePager<'_, P> {
    fn get(&self, id: u64) -> &[u8] {
        self.inner.get(id)
    }

    fn store(&mut self, page: &[u8]) -> u64 {
        assert_fits_in_page(page);

        match self.free.pop(self.inner) {
            Some(id) => {
                self.inner.get_mut(id).copy_from_slice(&page[..PAGE_SIZE]);
                id
            }
            None => self.inner.store(page),
        }
    }

    fn get_mut(&mut self, id: u64) -> &mut [u8] {
        self.inner.get_mut(id)
    }

    fn free(&mut self, id: u64) {
        self.free.push(self.inner, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pager::memory::MemoryPager;
    use crate::test_helpers::make_page;

    #[test]
    fn free_should_add_page_to_list() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory);
        let mut recycle = RecyclePager::new(&mut memory, &mut list);
        let id = recycle.store(&make_page(0xAA));

        recycle.free(id);

        list.set_max_seq();
        assert_eq!(list.pop(&mut memory), Some(id));
    }

    #[test]
    fn store_should_append_when_list_is_empty() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory);
        let head_page = list.head_page;
        let mut recycle = RecyclePager::new(&mut memory, &mut list);

        let id = recycle.store(&make_page(0xAA));

        assert_eq!(id, head_page + 1);
        assert_eq!(recycle.get(id)[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn store_should_reuse_free_page() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory);
        let mut recycle = RecyclePager::new(&mut memory, &mut list);
        let old = recycle.store(&make_page(0xAA));
        recycle.free(old);
        recycle.free.set_max_seq();

        let reused = recycle.store(&make_page(0xBB));

        assert_eq!(reused, old);
        assert_eq!(recycle.get(reused)[PAGE_SIZE - 1], 0xBB);
    }
}
