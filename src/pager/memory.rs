use super::{Pager, assert_fits_in_page, assert_valid_id};
use crate::node::PAGE_SIZE;

pub struct MemoryPager {
    pages: Vec<Option<Vec<u8>>>,
}

impl MemoryPager {
    pub fn new() -> MemoryPager {
        MemoryPager { pages: vec![None] }
    }

    pub fn live_pages(&self) -> u64 {
        self.pages.iter().filter(|page| page.is_some()).count() as u64
    }

    fn page(&self, id: u64) -> &Vec<u8> {
        assert_valid_id(id);

        self.pages.get(id as usize).and_then(Option::as_ref).expect("page is not stored")
    }
}

impl Default for MemoryPager {
    fn default() -> MemoryPager {
        MemoryPager::new()
    }
}

impl Pager for MemoryPager {
    fn get(&self, id: u64) -> &[u8] {
        self.page(id)
    }

    fn store(&mut self, page: &[u8]) -> u64 {
        assert_fits_in_page(page);

        self.pages.push(Some(page[..PAGE_SIZE].to_vec()));
        self.pages.len() as u64 - 1
    }

    fn get_mut(&mut self, id: u64) -> &mut [u8] {
        self.page(id);

        self.pages[id as usize].as_mut().unwrap()
    }

    fn free(&mut self, id: u64) {
        self.page(id);

        self.pages[id as usize] = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

        assert_eq!(memory.get(id), page);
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

        assert_eq!(first, 1);
        assert_eq!(second, 2);
    }

    #[test]
    fn store_should_grow_past_initial_capacity() {
        let mut memory = MemoryPager::new();

        for i in 1..=100u8 {
            assert_eq!(memory.store(&make_page(i)), u64::from(i));
        }

        for i in 1..=100u8 {
            assert_eq!(memory.get(u64::from(i))[PAGE_SIZE - 1], i);
        }
    }

    #[test]
    fn store_should_copy_page() {
        let mut memory = MemoryPager::new();
        let mut page = make_page(0xAA);

        let id = memory.store(&page);
        page[PAGE_SIZE - 1] = 0xBB;

        assert_eq!(memory.get(id)[PAGE_SIZE - 1], 0xAA);
    }
}
