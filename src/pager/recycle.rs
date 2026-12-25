use super::{PageId, Pager};
use crate::error::Result;
use crate::free_list::FreeList;
use crate::node::Page;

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
    fn get(&self, id: PageId) -> Result<&Page> {
        self.inner.get(id)
    }

    fn store(&mut self, page: &Page) -> Result<PageId> {
        match self.free.pop(self.inner)? {
            Some(id) => {
                *self.inner.get_mut(id)? = *page;
                Ok(id)
            }
            None => self.inner.store(page),
        }
    }

    fn get_mut(&mut self, id: PageId) -> Result<&mut Page> {
        self.inner.get_mut(id)
    }

    fn free(&mut self, id: PageId) -> Result<()> {
        self.free.push(self.inner, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::PAGE_SIZE;
    use crate::pager::memory::MemoryPager;
    use crate::test_helpers::make_page;

    #[test]
    fn free_should_add_page_to_list() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let mut recycle = RecyclePager::new(&mut memory, &mut list);
        let id = recycle.store(&make_page(0xAA)).unwrap();

        recycle.free(id).unwrap();

        list.set_max_seq();
        assert_eq!(list.pop(&mut memory).unwrap(), Some(id));
    }

    #[test]
    fn store_should_append_when_list_is_empty() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let mut recycle = RecyclePager::new(&mut memory, &mut list);

        let id = recycle.store(&make_page(0xAA)).unwrap();

        assert_eq!(id, PageId::new(2));
        assert_eq!(recycle.get(id).unwrap()[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn store_should_reuse_free_page() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let mut recycle = RecyclePager::new(&mut memory, &mut list);
        let old = recycle.store(&make_page(0xAA)).unwrap();
        recycle.free(old).unwrap();
        recycle.free.set_max_seq();

        let reused = recycle.store(&make_page(0xBB)).unwrap();

        assert_eq!(reused, old);
        assert_eq!(recycle.get(reused).unwrap()[PAGE_SIZE - 1], 0xBB);
    }
}
