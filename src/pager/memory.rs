use super::{PageId, PageReader, Pager};
use crate::error::{Error, Result};
use crate::node::Page;

pub struct MemoryPager {
    pages: Vec<Option<Box<Page>>>,
}

impl MemoryPager {
    pub fn new() -> MemoryPager {
        MemoryPager { pages: vec![None] }
    }

    pub fn count_live_pages(&self) -> u64 {
        self.pages.iter().filter(|page| page.is_some()).count() as u64
    }

    fn find_slot(&mut self, id: PageId) -> Result<&mut Option<Box<Page>>> {
        match self.pages.get_mut(id.raw() as usize) {
            Some(slot @ Some(_)) => Ok(slot),
            _ => Err(Error::Corrupt),
        }
    }
}

impl Default for MemoryPager {
    fn default() -> MemoryPager {
        MemoryPager::new()
    }
}

impl PageReader for MemoryPager {
    fn get(&self, id: PageId) -> Result<&Page> {
        self.pages
            .get(id.raw() as usize)
            .and_then(Option::as_deref)
            .ok_or(Error::Corrupt)
    }
}

impl Pager for MemoryPager {
    fn store(&mut self, page: &Page) -> Result<PageId> {
        self.pages.push(Some(Box::new(*page)));
        Ok(PageId::new(self.pages.len() as u64 - 1))
    }

    fn get_mut(&mut self, id: PageId) -> Result<&mut Page> {
        Ok(self.find_slot(id)?.as_deref_mut().unwrap())
    }

    fn free(&mut self, id: PageId) -> Result<()> {
        *self.find_slot(id)? = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::PAGE_SIZE;
    use crate::test_helpers::make_page;

    #[test]
    fn free_should_keep_other_pages() {
        let mut memory = MemoryPager::new();
        let first = memory.store(&make_page(0xAA)).unwrap();
        let second = memory.store(&make_page(0xBB)).unwrap();

        memory.free(first).unwrap();

        assert_eq!(memory.get(second).unwrap()[PAGE_SIZE - 1], 0xBB);
    }

    #[test]
    fn get_should_fail_for_freed_page() {
        let mut memory = MemoryPager::new();
        let id = memory.store(&make_page(0xAA)).unwrap();
        memory.free(id).unwrap();

        assert!(matches!(memory.get(id), Err(Error::Corrupt)));
    }

    #[test]
    fn get_should_return_stored_page() {
        let mut memory = MemoryPager::new();
        let page = make_page(0xAA);

        let id = memory.store(&page).unwrap();

        assert_eq!(memory.get(id).unwrap(), &page);
    }

    #[test]
    fn get_mut_should_change_stored_page() {
        let mut memory = MemoryPager::new();
        let id = memory.store(&make_page(0xAA)).unwrap();

        memory.get_mut(id).unwrap()[PAGE_SIZE - 1] = 0xBB;

        assert_eq!(memory.get(id).unwrap()[PAGE_SIZE - 1], 0xBB);
    }

    #[test]
    fn store_should_start_ids_at_one() {
        let mut memory = MemoryPager::new();
        let page = make_page(0xAA);

        let first = memory.store(&page).unwrap();
        let second = memory.store(&page).unwrap();

        assert_eq!(first, PageId::new(1));
        assert_eq!(second, PageId::new(2));
    }

    #[test]
    fn store_should_grow_past_initial_capacity() {
        let mut memory = MemoryPager::new();

        for i in 1..=100u8 {
            assert_eq!(
                memory.store(&make_page(i)).unwrap(),
                PageId::new(u64::from(i))
            );
        }

        for i in 1..=100u8 {
            assert_eq!(
                memory.get(PageId::new(u64::from(i))).unwrap()[PAGE_SIZE - 1],
                i
            );
        }
    }
}
