use std::collections::HashSet;

use super::{PageId, PageReader, Pager};
use crate::error::Result;
use crate::free_list::FreeList;
use crate::node::Page;

pub struct RecyclePager<'a, P: Pager> {
    inner: &'a mut P,
    free: &'a mut FreeList,
    allocated: &'a mut HashSet<PageId>,
}

impl<'a, P: Pager> RecyclePager<'a, P> {
    pub fn new(
        inner: &'a mut P,
        free: &'a mut FreeList,
        allocated: &'a mut HashSet<PageId>,
    ) -> RecyclePager<'a, P> {
        RecyclePager {
            inner,
            free,
            allocated,
        }
    }
}

impl<P: Pager> PageReader for RecyclePager<'_, P> {
    fn get(&self, id: PageId) -> Result<&Page> {
        self.inner.get(id)
    }
}

impl<P: Pager> Pager for RecyclePager<'_, P> {
    fn store(&mut self, page: &Page) -> Result<PageId> {
        let id = match self.free.pop(self.inner)? {
            Some(id) => {
                *self.inner.get_mut(id)? = *page;
                id
            }
            None => self.inner.store(page)?,
        };

        self.allocated.insert(id);
        Ok(id)
    }

    fn get_mut(&mut self, id: PageId) -> Result<&mut Page> {
        self.inner.get_mut(id)
    }

    fn free(&mut self, id: PageId) -> Result<()> {
        self.allocated.remove(&id);
        self.free.push(self.inner, id)
    }

    fn replace(&mut self, old_id: PageId, page: &Page) -> Result<PageId> {
        if self.allocated.contains(&old_id) {
            *self.inner.get_mut(old_id)? = *page;
            return Ok(old_id);
        }

        self.free(old_id)?;
        self.store(page)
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
        let mut allocated = HashSet::new();
        let mut recycle = RecyclePager::new(&mut memory, &mut list, &mut allocated);
        let id = recycle.store(&make_page(0xAA)).unwrap();

        recycle.free(id).unwrap();

        list.set_max_seq();
        assert_eq!(list.pop(&mut memory).unwrap(), Some(id));
    }

    #[test]
    fn replace_should_copy_page_from_earlier_transaction() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let old = memory.store(&make_page(0xAA)).unwrap();
        let mut allocated = HashSet::new();
        let mut recycle = RecyclePager::new(&mut memory, &mut list, &mut allocated);

        let replaced = recycle.replace(old, &make_page(0xBB)).unwrap();

        assert_ne!(replaced, old);
        assert_eq!(recycle.get(old).unwrap()[PAGE_SIZE - 1], 0xAA);
        assert_eq!(recycle.get(replaced).unwrap()[PAGE_SIZE - 1], 0xBB);
    }

    #[test]
    fn replace_should_overwrite_page_allocated_in_transaction() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let mut allocated = HashSet::new();
        let mut recycle = RecyclePager::new(&mut memory, &mut list, &mut allocated);
        let old = recycle.store(&make_page(0xAA)).unwrap();

        let replaced = recycle.replace(old, &make_page(0xBB)).unwrap();

        assert_eq!(replaced, old);
        assert_eq!(recycle.get(old).unwrap()[PAGE_SIZE - 1], 0xBB);
    }

    #[test]
    fn replace_should_copy_page_freed_in_transaction() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let mut allocated = HashSet::new();
        let mut recycle = RecyclePager::new(&mut memory, &mut list, &mut allocated);
        let old = recycle.store(&make_page(0xAA)).unwrap();
        recycle.free(old).unwrap();

        let replaced = recycle.replace(old, &make_page(0xBB)).unwrap();

        assert_ne!(replaced, old);
    }

    #[test]
    fn store_should_append_when_list_is_empty() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let mut allocated = HashSet::new();
        let mut recycle = RecyclePager::new(&mut memory, &mut list, &mut allocated);

        let id = recycle.store(&make_page(0xAA)).unwrap();

        assert_eq!(id, PageId::new(2));
        assert_eq!(recycle.get(id).unwrap()[PAGE_SIZE - 1], 0xAA);
    }

    #[test]
    fn store_should_reuse_free_page() {
        let mut memory = MemoryPager::new();
        let mut list = FreeList::create(&mut memory).unwrap();
        let mut allocated = HashSet::new();
        let mut recycle = RecyclePager::new(&mut memory, &mut list, &mut allocated);
        let old = recycle.store(&make_page(0xAA)).unwrap();
        recycle.free(old).unwrap();
        recycle.free.set_max_seq();

        let reused = recycle.store(&make_page(0xBB)).unwrap();

        assert_eq!(reused, old);
        assert_eq!(recycle.get(reused).unwrap()[PAGE_SIZE - 1], 0xBB);
    }
}
