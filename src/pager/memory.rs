use super::{PageId, Pager};
use crate::node::Page;

pub struct MemoryPager {
    pages: Vec<Option<Box<Page>>>,
}

impl MemoryPager {
    pub fn new() -> MemoryPager {
        MemoryPager { pages: vec![None] }
    }

    pub fn live_pages(&self) -> u64 {
        self.pages.iter().filter(|page| page.is_some()).count() as u64
    }

    fn page(&self, id: PageId) -> &Page {
        self.pages.get(id.raw() as usize).and_then(Option::as_ref).expect("page is not stored")
    }
}

impl Default for MemoryPager {
    fn default() -> MemoryPager {
        MemoryPager::new()
    }
}

impl Pager for MemoryPager {
    fn get(&self, id: PageId) -> &Page {
        self.page(id)
    }

    fn store(&mut self, page: &Page) -> PageId {
        self.pages.push(Some(Box::new(*page)));
        PageId::new(self.pages.len() as u64 - 1)
    }

    fn get_mut(&mut self, id: PageId) -> &mut Page {
        self.page(id);

        self.pages[id.raw() as usize].as_mut().unwrap()
    }

    fn free(&mut self, id: PageId) {
        self.page(id);

        self.pages[id.raw() as usize] = None;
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
        let first = memory.store(&make_page(0xAA));
        let second = memory.store(&make_page(0xBB));

        memory.free(first);

        assert_eq!(memory.get(second)[PAGE_SIZE - 1], 0xBB);
    }

    #[test]
    fn get_should_return_stored_page() {
        let mut memory = MemoryPager::new();
        let page = make_page(0xAA);

        let id = memory.store(&page);

        assert_eq!(memory.get(id), &page);
    }

    #[test]
    fn get_mut_should_change_stored_page() {
        let mut memory = MemoryPager::new();
        let id = memory.store(&make_page(0xAA));

        memory.get_mut(id)[PAGE_SIZE - 1] = 0xBB;

        assert_eq!(memory.get(id)[PAGE_SIZE - 1], 0xBB);
    }

    #[test]
    fn store_should_start_ids_at_one() {
        let mut memory = MemoryPager::new();
        let page = make_page(0xAA);

        let first = memory.store(&page);
        let second = memory.store(&page);

        assert_eq!(first, PageId::new(1));
        assert_eq!(second, PageId::new(2));
    }

    #[test]
    fn store_should_grow_past_initial_capacity() {
        let mut memory = MemoryPager::new();

        for i in 1..=100u8 {
            assert_eq!(memory.store(&make_page(i)), PageId::new(u64::from(i)));
        }

        for i in 1..=100u8 {
            assert_eq!(memory.get(PageId::new(u64::from(i)))[PAGE_SIZE - 1], i);
        }
    }
}
